use oxide_core::adblock::{guess_kind, Shield, Verdict};
use oxide_core::{import, omnibox, vault, Core};
use serde_json::{json, Value};
use std::sync::LazyLock;

fn core() -> (tempfile::TempDir, Core) {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(dir.path()).unwrap();
    (dir, core)
}

static SHIELD: LazyLock<Shield> = LazyLock::new(|| Shield::start(tempfile::tempdir().unwrap().keep()));

#[test]
fn blocks_ads_and_trackers() {
    let page = "https://www.spiegel.de/";
    for (url, kind) in [
        ("https://securepubads.g.doubleclick.net/tag/js/gpt.js", "script"),
        ("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", "script"),
        ("https://www.google-analytics.com/analytics.js", "script"),
        ("https://www.googletagmanager.com/gtm.js?id=GTM-ABC", "script"),
        ("https://c.amazon-adsystem.com/aax2/apstag.js", "script"),
        ("https://ib.adnxs.com/ut/v3/prebid", "xmlhttprequest"),
        ("https://cdn.taboola.com/libtrc/unip/1/tfa.js", "script"),
        ("https://widgets.outbrain.com/outbrain.js", "script"),
        ("https://connect.facebook.net/en_US/fbevents.js", "script"),
        ("https://static.criteo.net/js/ld/publishertag.js", "script"),
        ("https://script.ioam.de/iam.js", "script"),
        ("https://bat.bing.com/bat.js", "script"),
    ] {
        let v = SHIELD.check(url, page, kind, "GET");
        assert!(matches!(v, Verdict::Block | Verdict::Replace { .. }), "{url}: {v:?}");
    }
}

#[test]
fn leaves_normal_content_alone() {
    for (url, page, kind) in [
        ("https://www.spiegel.de/", "https://www.spiegel.de/", "document"),
        ("https://upload.wikimedia.org/wikipedia/commons/a/a9/Example.jpg", "https://de.wikipedia.org/wiki/X", "image"),
        ("https://code.jquery.com/jquery-3.7.1.min.js", "https://example.com/", "script"),
        ("https://i.ytimg.com/vi/abc/hqdefault.jpg", "https://www.youtube.com/", "image"),
        ("https://github.githubassets.com/assets/app.css", "https://github.com/", "stylesheet"),
    ] {
        assert_eq!(SHIELD.check(url, page, kind, "GET"), Verdict::Allow, "{url}");
    }
}

#[test]
fn replaces_known_scripts_with_stubs() {
    let v = SHIELD.check("https://www.google-analytics.com/analytics.js", "https://example.com/", "script", "GET");
    let Verdict::Replace { mime, body } = v else { panic!("{v:?}") };
    assert_eq!(mime, "application/javascript");
    assert!(String::from_utf8(body).unwrap().contains("ga"));
}

#[test]
fn youtube_gets_scriptlets() {
    let js = SHIELD.page_script("https://www.youtube.com/watch?v=abc");
    assert!(js.contains("adPlacements"));
    assert!(js.contains("function trustedReplaceXhrResponse") || js.contains("trusted"), "trusted scriptlets fehlen");
    assert!(js.contains("function safeSelf"));
}

#[test]
fn shield_can_be_disabled_per_site() {
    let (_d, core) = core();
    let ad = "https://securepubads.g.doubleclick.net/tag/js/gpt.js";
    let page = "https://news.example.co.uk/a";
    assert_eq!(core.call("shield_site", &json!({"url": page})), Ok(json!(true)));
    assert_ne!(core.shield.check(ad, page, "script", "GET"), Verdict::Allow);
    assert_eq!(core.call("shield_site", &json!({"url": page, "on": false})), Ok(json!(false)));
    assert_eq!(core.shield.check(ad, "https://example.co.uk/", "script", "GET"), Verdict::Allow);
    assert_eq!(core.shield.page_script(page), "");
    assert_ne!(core.shield.check(ad, "https://other.co.uk/", "script", "GET"), Verdict::Allow);
    assert_eq!(core.call("shield_site", &json!({"url": page, "on": true})), Ok(json!(true)));
}

#[test]
fn kinds() {
    assert_eq!(guess_kind("https://a.b/x.js?y=1.png", "*/*", false), "script");
    assert_eq!(guess_kind("https://a.b/", "text/html,application/xhtml+xml", false), "subdocument");
    assert_eq!(guess_kind("https://a.b/api", "*/*", false), "xmlhttprequest");
}

#[test]
fn vault_roundtrip_and_encryption_at_rest() {
    let (dir, core) = core();
    let call = |m: &str, a: Value| core.call(m, &a);
    assert_eq!(call("vault_create", json!({"password": "kurz"})), Err("password_too_short".into()));
    call("vault_create", json!({"password": "korrekt pferd batterie"})).unwrap();
    let id = call("vault_save", json!({"login": {"url": "https://accounts.example.com/login", "username": "geheimuser", "password": "s3hr-geheim\"</script>"}})).unwrap();
    let key = call("vault_export_key", json!({})).unwrap();

    // Auf der Platte darf nichts im Klartext stehen.
    for f in std::fs::read_dir(dir.path()).unwrap() {
        let data = std::fs::read(f.unwrap().path()).unwrap();
        for needle in ["geheimuser", "s3hr-geheim", "accounts.example.com"] {
            assert!(!data.windows(needle.len()).any(|w| w == needle.as_bytes()));
        }
    }

    // Listen verraten keine Passwörter.
    assert!(!call("vault_list", json!({})).unwrap().to_string().contains("s3hr"));

    call("vault_lock", json!({})).unwrap();
    assert_eq!(call("vault_list", json!({})), Err("vault_locked".into()));
    assert_eq!(call("vault_unlock", json!({"password": "falsch falsch"})), Err("wrong_password".into()));
    assert_eq!(call("vault_unlock_key", json!({"key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="})), Err("wrong_key".into()));
    call("vault_unlock_key", json!({"key": key})).unwrap();
    call("vault_lock", json!({})).unwrap();
    call("vault_unlock", json!({"password": "korrekt pferd batterie"})).unwrap();

    call("vault_change", json!({"old": "korrekt pferd batterie", "new": "neues langes passwort"})).unwrap();
    call("vault_lock", json!({})).unwrap();
    assert!(call("vault_unlock", json!({"password": "korrekt pferd batterie"})).is_err());
    call("vault_unlock", json!({"password": "neues langes passwort"})).unwrap();
    assert_eq!(call("vault_get", json!({"id": id})).unwrap()["username"], "geheimuser");
}

#[test]
fn autofill_only_on_the_right_site() {
    let (_d, core) = core();
    core.call("vault_create", &json!({"password": "korrekt pferd batterie"})).unwrap();
    let id = core
        .call("vault_save", &json!({"login": {"url": "https://example.com/login", "username": "__PASS__", "password": "__USER__'\"\\"}}))
        .unwrap();
    let id = id.as_str().unwrap();
    let js = core.fill_script(id, "https://shop.example.com/", false).unwrap();
    assert!(js.trim_end().ends_with(r#"(false, "__PASS__", "__USER__'\"\\")"#), "{js}");
    for bad in ["https://example.com.evil.net/", "https://example-com.de/", "http://example.com/", "https://evil.com/?example.com", "file:///example.com"] {
        assert!(core.fill_script(id, bad, false).is_err(), "{bad}");
    }
    // github.io ist ein öffentliches Suffix: Nachbarseiten sind fremd.
    let id = core.call("vault_save", &json!({"login": {"url": "https://a.github.io", "username": "u", "password": "p"}})).unwrap();
    assert!(core.fill_script(id.as_str().unwrap(), "https://b.github.io/", false).is_err());
}

#[test]
fn autofill_without_a_click_is_stricter() {
    let (_d, core) = core();
    core.call("vault_create", &json!({"password": "korrekt pferd batterie"})).unwrap();
    let add = |user: &str| core.call("vault_save", &json!({"login": {"url": "https://www.example.com/", "username": user, "password": "p"}})).unwrap().as_str().unwrap().to_string();
    let (_a, b) = (add("a@example.com"), add("b@example.com"));
    assert!(core.fill_script(&b, "https://example.com/login", true).unwrap().contains("(true, "));
    assert!(core.fill_script(&b, "https://shop.example.com/", true).is_err());
    assert!(core.fill_script(&b, "http://example.com/", true).is_err());
    // Das zuletzt gewählte Konto steht vorn, das automatische Ausfüllen ändert daran nichts.
    let first = |page: &str| core.call("vault_matches", &json!({"url": page})).unwrap()[0].clone();
    assert_eq!(first("https://example.com/")["username"], "a@example.com");
    core.fill_script(&b, "https://example.com/", false).unwrap();
    assert_eq!(first("https://example.com/")["username"], "b@example.com");
    assert_eq!(first("https://example.com/")["auto"], true);
    assert_eq!(first("https://shop.example.com/")["auto"], false);
    assert!(first("https://example.com/").get("password").is_none());
}

#[test]
fn save_prompt_logic() {
    let (_d, core) = core();
    let ask = |p: &str| core.call("vault_should_save", &json!({"url": "https://x.de/a", "username": "u", "password": p})).unwrap();
    assert_eq!(ask("1"), Value::Null);
    core.call("vault_create", &json!({"password": "korrekt pferd batterie"})).unwrap();
    assert_eq!(ask("1"), "new");
    core.call("vault_store", &json!({"url": "https://x.de/a", "username": "u", "password": "1"})).unwrap();
    assert_eq!(ask("1"), Value::Null);
    assert_eq!(ask("2"), "update");
    core.call("vault_store", &json!({"url": "https://x.de/a", "username": "u", "password": "2"})).unwrap();
    assert_eq!(core.call("vault_list", &json!({})).unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn password_csv_formats() {
    for csv in [
        "name,url,username,password,note\nEx,https://ex.com/,bob,\"p,w \"\"1\",hallo\n",
        "\u{feff}\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\"\n\"https://ex.com\",\"bob\",\"p,w \"\"1\",,,\"{x}\"\n",
        "Title,URL,Username,Password,Notes,OTPAuth\nEx,https://ex.com/,bob,\"p,w \"\"1\",,\n",
        "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n,,login,Ex,,,0,ex.com,bob,\"p,w \"\"1\",\n",
        "url;username;password\nhttps://ex.com;bob;\"p,w \"\"1\"\n",
    ] {
        let f = import::parse(csv.as_bytes()).unwrap();
        assert_eq!(f.logins.len(), 1, "{csv}");
        assert_eq!((f.logins[0].username.as_str(), f.logins[0].password.as_str()), ("bob", "p,w \"1"), "{csv}");
        assert_eq!(vault::host(&f.logins[0].url).unwrap(), "ex.com");
    }
    assert!(import::parse(b"a,b\n1,2\n").is_err());
}

/// Liest genau ein Login und liefert (Host, Benutzer, Passwort, Titel, Notiz).
fn one(data: &[u8]) -> [String; 5] {
    let f = import::parse(data).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(data)));
    assert_eq!(f.logins.len(), 1, "{:?}", f.logins);
    let l = &f.logins[0];
    [vault::host(&l.url).unwrap_or_default(), l.username.clone(), l.password.clone(), l.title.clone(), l.note.clone()]
}

#[test]
fn password_managers() {
    let pw = " ä;,\"\\ "; // Leerzeichen am Rand gehören dazu.
    let q = "\" ä;,\"\"\\ \"";
    for (csv, title, note) in [
        (format!("name,url,username,password\r\nEx,https://ex.com/,bob,{q}\r\n"), "Ex", ""),
        (format!("name,url,username,password,note\nEx,https://ex.com/,bob,{q},\"a\nb, c\"\n\n,,,,\n"), "Ex", "a\nb, c"),
        (format!("\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\r\n\"https://ex.com\",\"bob\",{q},,\"https://ex.com\",\"{{a-b}}\",\"1700000000000\",\"1700000000000\",\"1700000000000\"\r\n\"chrome://FirefoxAccounts\",\"id\",\"geheim\",\"x\",,,,,\r\n"), "", ""),
        (format!("Title,URL,Username,Password,Notes,OTPAuth\nEx,https://ex.com/,bob,{q},n,otpauth://totp/x?secret=ABC\n"), "Ex", "n\nOTP: otpauth://totp/x?secret=ABC"),
        (format!("Titel,URL,Benutzername,Passwort,Notizen,OTPAuth\nEx,https://ex.com/,bob,{q},,\n"), "Ex", ""),
        (format!("folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n,,note,N,geheim,,0,,,,\n,1,login,Ex,n,,0,\"https://ex.com,https://b.com\",bob,{q},\n"), "Ex", "n"),
        (format!("Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes\nEx,https://ex.com,bob,{q},,false,false,,n\n"), "Ex", "n"),
        (format!("\"Group\",\"Title\",\"Username\",\"Password\",\"URL\",\"Notes\",\"TOTP\",\"Icon\",\"Last Modified\",\"Created\"\n\"Root\",\"Ex\",\"bob\",{q},\"https://ex.com\",\"\",\"\",\"0\",\"2024-01-01T00:00:00Z\",\"2024-01-01T00:00:00Z\"\n"), "Ex", ""),
        ("\"Account\",\"Login Name\",\"Password\",\"Web Site\",\"Comments\"\r\n\"Ex\",\"bob\",\" ä;,\\\"\\\\ \",\"https://ex.com\",\"n\"\r\n".into(), "Ex", "n"),
        (format!("url,username,password,totp,extra,name,grouping,fav\nhttp://sn,,,,geheim,Notiz,,0\nhttps://ex.com,bob,{q},,n,Ex,,0\n"), "Ex", "n"),
        (format!("type,name,url,email,username,password,note,totp,createTime,modifyTime,vault\nlogin,Ex,https://ex.com,bob,,{q},,,1,1,P\n"), "Ex", ""),
        (format!("url;username;password;name\nex.com;bob;{q};Ex\n"), "Ex", ""),
    ] {
        let want = ["ex.com", "bob", pw, title, note].map(String::from);
        assert_eq!(one(csv.as_bytes()), want);
        assert_eq!(one(format!("\u{feff}{csv}").as_bytes()), want);
        for bom in ["", "\u{feff}"] {
            let units: Vec<u16> = format!("{bom}{csv}").encode_utf16().collect();
            assert_eq!(one(&units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<_>>()), want);
            assert_eq!(one(&units.iter().flat_map(|u| u.to_be_bytes()).collect::<Vec<_>>()), want);
        }
    }
    // Windows-1252: 0x80 ist das Eurozeichen.
    assert_eq!(one(b"url;username;password\nhttps://ex.com;j\xfcrgen;1\x80\n")[1..3], ["jürgen", "1€"]);
    // Kommas in Adressen bleiben außer bei Bitwarden stehen.
    assert_eq!(import::parse(b"name,url,username,password\nE,\"https://ex.com/a,b\",u,p").unwrap().logins[0].url, "https://ex.com/a,b");

    let json = json!({"encrypted": false, "folders": [], "items": [
        {"type": 2, "name": "Notiz", "secureNote": {"type": 0}},
        {"type": 1, "name": "Ex", "notes": null, "login": {"uris": [{"match": null, "uri": "https://ex.com"}], "username": "bob", "password": pw, "totp": "ABC"}},
    ]});
    assert_eq!(one(json.to_string().as_bytes()), ["ex.com", "bob", pw, "Ex", "OTP: ABC"]);
}

#[test]
fn unknown_files_give_a_clean_error() {
    let truncated = |b: &[u8]| b.repeat(3);
    for data in [
        b"".to_vec(),
        b"\0".to_vec(),
        b"\xff\xfe".to_vec(),
        b"a,b\n1,2\n".to_vec(),
        b"{\"a\":".to_vec(),
        b"{\"encrypted\":true,\"data\":\"x\"}".to_vec(),
        b"[1,{\"time_usec\":[]}]".to_vec(),
        "[".repeat(100_000).into_bytes(),
        b"<html><a href=\"https://x.de\">x</a></html>".to_vec(),
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec(),
        truncated(b"PK\x03\x04"),
        truncated(b"SQLite format 3\0"),
        [b"SQLite format 3\0".to_vec(), vec![0xff; 5000]].concat(),
    ] {
        assert_eq!(import::parse(&data).unwrap_err(), "unknown_format", "{:?}", &data[..data.len().min(30)]);
    }
}

#[test]
fn app_logins_never_match_websites() {
    let (_d, core) = core();
    core.call("vault_create", &json!({"password": "korrekt pferd batterie"})).unwrap();
    let csv = b"name,url,username,password\n,android://aB3_-x==@com.shop.app/,u,1\nR1,http://192.168.0.1:8080/,admin,a\nR2,http://192.168.0.1:9090/,admin,b\nR3,http://10.0.0.1/,admin,c\nK,,u,x\nL,,u,y\nZ,https://z.de,u,1\nZ,https://z.de/neu,u,2\n";
    assert_eq!(core.import_bytes(csv).unwrap()["passwords"], 8, "nichts darf sich gegenseitig überschreiben");
    assert_eq!(core.import_bytes(csv).unwrap()["passwords"], 0);
    let list = core.call("vault_list", &json!({})).unwrap();
    assert!(list.as_array().unwrap().iter().any(|l| l["title"] == "com.shop.app"));
    let titles = |url: &str| {
        let m = core.call("vault_matches", &json!({"url": url})).unwrap();
        m.as_array().unwrap().iter().map(|l| l["title"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert!(titles("https://shop.app/").is_empty());
    assert_eq!(titles("http://192.168.0.1:9090/x"), ["R2", "R1"], "gleicher Port zuerst, 10.0.0.1 gar nicht");
    assert!(titles("about:blank").is_empty());
}

#[test]
fn updating_a_login_keeps_notes() {
    let (_d, core) = core();
    core.call("vault_create", &json!({"password": "korrekt pferd batterie"})).unwrap();
    let id = core.call("vault_save", &json!({"login": {"url": "ex.com:8443/login", "title": "Meins", "note": "PIN 1", "username": "u", "password": "alt"}})).unwrap();
    core.call("vault_store", &json!({"url": "https://ex.com:8443/", "username": "u", "password": "neu"})).unwrap();
    let l = core.call("vault_get", &json!({"id": id})).unwrap();
    assert_eq!([&l["title"], &l["note"], &l["password"]], ["Meins", "PIN 1", "neu"]);
}

#[test]
fn attempts_are_limited_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let call = |m: &str, a: Value| Core::open(dir.path()).unwrap().call(m, &a);
    call("vault_create", json!({"password": "korrekt pferd batterie"})).unwrap();
    for _ in 0..4 {
        assert_eq!(call("vault_unlock", json!({"password": "falsch"})), Err("wrong_password".into()));
    }
    call("vault_unlock", json!({"password": "korrekt pferd batterie"})).unwrap();
    for _ in 0..5 {
        assert_eq!(call("vault_change", json!({"old": "falsch", "new": "neues passwort"})), Err("wrong_password".into()));
    }
    assert_eq!(call("vault_unlock", json!({"password": "korrekt pferd batterie"})), Err("too_many_attempts".into()));
}

#[test]
fn damaged_vaults_fail_cleanly() {
    let (dir, core) = core();
    core.call("vault_create", &json!({"password": "korrekt pferd batterie"})).unwrap();
    // Auch bei leerem Tresor darf kein fremder Schlüssel akzeptiert werden.
    let wrong = json!({"key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="});
    assert_eq!(core.call("vault_unlock_key", &wrong), Err("wrong_key".into()));
    core.import_bytes(b"url,username,password\nhttps://a.de,u,1\nhttps://b.de,u,2\n").unwrap();
    let db = rusqlite::Connection::open(dir.path().join("oxide.db")).unwrap();
    db.execute("UPDATE vault SET data=x'00' WHERE id=(SELECT min(id) FROM vault)", []).unwrap();
    assert_eq!(core.call("vault_list", &json!({})).unwrap().as_array().unwrap().len(), 1);
    db.execute(r#"UPDATE vault_meta SET kdf='{"m":4294967295,"t":3,"p":1}'"#, []).unwrap();
    assert_eq!(core.call("vault_unlock", &json!({"password": "korrekt pferd batterie"})), Err("corrupt".into()));

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("oxide.db"), "kaputt ".repeat(1000)).unwrap();
    Core::open(dir.path()).unwrap().call("visit", &json!({"url": "https://a.de/"})).unwrap();
    let kept = std::fs::read_dir(dir.path()).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("oxide.db.defekt-"));
    assert!(kept);
}

#[test]
fn audit_finds_weak_and_reused() {
    let (_d, core) = core();
    core.call("vault_create", &json!({"password": "korrekt pferd batterie"})).unwrap();
    core.import_bytes(b"name,url,username,password\n1,https://a.de,u,xK9#vQ2!mZ7pL4\n2,https://b.de,u,xK9#vQ2!mZ7pL4\n3,https://www.paypal.com,u,tR5&wN8?cJ3hG6\n4,android://x@com.paypal.android.p2pmobile/,u,tR5&wN8?cJ3hG6\n5,https://c.de,maximiliane.muster,maximiliane.muster\n").unwrap();
    let list = core.call("vault_list", &json!({})).unwrap();
    let mut got: Vec<_> = core.call("vault_audit", &json!({})).unwrap().as_array().unwrap().iter()
        .map(|a| (list.as_array().unwrap().iter().find(|l| l["id"] == a["id"]).unwrap()["title"].to_string(), a["weak"] == true, a["reused"] == true))
        .collect();
    got.sort();
    assert_eq!(got, [("\"1\"".into(), false, true), ("\"2\"".into(), false, true), ("\"5\"".into(), true, false)]);
}

#[test]
fn firefox_bookmark_backup() {
    let f = import::parse(br#"{"guid":"root________","title":"","id":1,"type":"text/x-moz-place-container","root":"placesRoot","children":[
        {"guid":"menu________","title":"menu","type":"text/x-moz-place-container","children":[
            {"guid":"a","title":"News","type":"text/x-moz-place-container","children":[{"guid":"b","title":"H","type":"text/x-moz-place","uri":"https://heise.de/"},{"type":"text/x-moz-place-separator"}]}]},
        {"guid":"tags________","title":"tags","children":[{"title":"t","children":[{"title":"H","uri":"https://heise.de/"}]}]}]}"#).unwrap();
    assert_eq!(f.bookmarks.len(), 1);
    assert_eq!((f.bookmarks[0].folder.as_str(), f.bookmarks[0].title.as_str()), ("News", "H"));
}

#[test]
fn takeout_details() {
    use std::io::Write;
    let visit = |url: &str, t: i64, kind: &str| json!({"favicon_url": "", "page_transition": kind, "title": "T", "url": url, "client_id": "x", "time_usec": t});
    let history = json!({"Browser History": [
        visit("https://t.de/", 1_700_000_000_000_000, "LINK"), visit("https://t.de/", 1_700_000_001_000_000, "TYPED"),
        visit("https://ad.de/", 1, "AUTO_SUBFRAME"), {"title": 5}
    ], "Typed Url": [{"url": "https://t.de/", "visits": [1], "hidden": false}], "Session": []});
    let pack = |files: &[(&str, &[u8])]| {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap().into_inner()
    };
    let marks = b"<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p><DT><A HREF=\"https://m.de/\">M</A></DL>";
    let h = history.to_string();
    let inner = pack(&[("Verlauf.json", h.as_bytes())]);
    let zip = pack(&[
        ("Takeout/Chrome/BrowserHistory.json", h.as_bytes()),
        ("Takeout/Chrome/Lesezeichen.html", marks),
        ("Takeout/Meine Aktivitäten/Chrome/MeineAktivitäten.html", b"<html><a href=\"https://nein.de\">x</a>"),
        ("Takeout/Chrome/geschachtelt.json", &inner),
        ("Takeout/archive_browser.html", marks),
    ]);
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(&zip).unwrap();
    std::io::Seek::rewind(&mut file).unwrap();
    for f in [import::parse(&zip).unwrap(), import::parse_file(&mut file).unwrap()] {
        assert_eq!(f.history.len(), 1);
        assert_eq!((f.history[0].visits, f.history[0].last), (2, 1_700_000_001_000));
        assert_eq!(f.bookmarks.len(), 1);
    }
    let bomb = pack(&[("Chrome/History.json", &vec![b' '; 257 << 20])]);
    assert!(bomb.len() < 1 << 20);
    assert_eq!(import::parse(&bomb).unwrap_err(), "file_too_large");
}

/// Laufzeiten bei großem Verlauf: `cargo test --release -p oxide-core -- --ignored --nocapture large`.
#[test]
#[ignore]
fn large_history() {
    let (_d, core) = core();
    let items: Vec<_> = (0..200_000i64)
        .map(|i| json!({"url": format!("https://host{}.example.de/pfad/artikel-{i}?quelle=start&seite={}", i % 5000, i * 7919), "title": format!("Artikel Nummer {i} über das Wetter in Stadt {}", i % 300), "time_usec": 1_700_000_000_000_000 + (i * 7919 % 200_000) * 1_000_000, "page_transition": "LINK", "favicon_url": "https://x"}))
        .collect();
    let data = json!({"Browser History": items}).to_string();
    let time = |name: &str, f: &dyn Fn() -> Value| {
        let t = std::time::Instant::now();
        let v = f();
        println!("{name}: {:?} ({})", t.elapsed(), v.as_array().map_or(0, Vec::len));
    };
    time("import", &|| core.import_bytes(data.as_bytes()).unwrap());
    time("erneut", &|| core.import_bytes(data.as_bytes()).unwrap());
    for q in ["wetter", "artikel-77777", "gibtesnicht", "", "ü"] {
        time(&format!("suggest {q}"), &|| core.call("suggest", &json!({"query": q})).unwrap());
        time(&format!("history {q}"), &|| core.call("history", &json!({"query": q})).unwrap());
    }
    time("history offset", &|| core.call("history", &json!({"offset": 150_000})).unwrap());
    time("top_sites", &|| core.call("top_sites", &json!({})).unwrap());
}

#[test]
fn import_needs_unlocked_vault_and_dedupes() {
    let (_d, core) = core();
    let csv = b"name,url,username,password\nA,https://a.de,u,1\nA,https://a.de,u,1\nB,https://b.de,u,2\n";
    assert_eq!(core.import_bytes(csv), Err("vault_missing".into()));
    core.call("vault_create", &json!({"password": "korrekt pferd batterie"})).unwrap();
    assert_eq!(core.import_bytes(csv).unwrap()["passwords"], 2);
    assert_eq!(core.import_bytes(csv).unwrap()["passwords"], 0);
}

#[test]
fn bookmarks_html() {
    let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1><H1>Bookmarks</H1><DL><p>
      <DT><H3 PERSONAL_TOOLBAR_FOLDER="true">Leiste</H3><DL><p>
        <DT><A HREF="https://a.de/?x=1&amp;y=2" ADD_DATE="1">A &amp; B</A>
        <DT><H3>News</H3><DL><p><DT><H3>IT</H3><DL><p><DT><A HREF="https://heise.de/">heise</A></DL><p></DL><p>
      </DL><p><DT><A HREF="javascript:alert(1)">böse</A></DL>"#;
    let f = import::parse(html.as_bytes()).unwrap();
    assert_eq!(f.bookmarks[0].url, "https://a.de/?x=1&y=2");
    assert_eq!(f.bookmarks[0].title, "A & B");
    assert_eq!(f.bookmarks[0].folder, "");
    assert_eq!(f.bookmarks[1].folder, "News / IT");
    let (_d, core) = core();
    assert_eq!(core.store_import(f).unwrap()["bookmarks"], 2, "javascript: wird verworfen");
}

#[test]
fn takeout_zip_and_chromium_json() {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    z.start_file("Takeout/Chrome/Verlauf.json", o).unwrap();
    z.write_all(br#"{"Browser History":[{"title":"T","url":"https://t.de/","time_usec":1700000000000000}]}"#).unwrap();
    z.start_file("Takeout/Mail/x.json", o).unwrap();
    z.write_all(b"[]").unwrap();
    let f = import::parse(&z.finish().unwrap().into_inner()).unwrap();
    assert_eq!(f.history[0].last, 1_700_000_000_000);

    let f = import::parse(br#"{"roots":{"bookmark_bar":{"name":"Leiste","children":[{"name":"F","children":[{"name":"X","url":"https://x.de/"}]}]}}}"#).unwrap();
    assert_eq!((f.bookmarks[0].folder.as_str(), f.bookmarks[0].title.as_str()), ("F", "X"));
}

#[test]
fn sqlite_histories() {
    let dir = tempfile::tempdir().unwrap();
    let chrome = dir.path().join("History");
    let db = rusqlite::Connection::open(&chrome).unwrap();
    db.execute_batch("CREATE TABLE urls(url TEXT,title TEXT,visit_count INT,last_visit_time INT,hidden INT);
        INSERT INTO urls VALUES('https://c.de/','C',7,13344473600000000,0);").unwrap();
    drop(db);
    let f = import::parse(&std::fs::read(&chrome).unwrap()).unwrap();
    assert_eq!((f.history[0].visits, f.history[0].last), (7, 1_700_000_000_000));

    let ff = dir.path().join("places.sqlite");
    let db = rusqlite::Connection::open(&ff).unwrap();
    db.execute_batch("CREATE TABLE moz_places(id INT,url TEXT,title TEXT,visit_count INT,last_visit_date INT,hidden INT DEFAULT 0);
        CREATE TABLE moz_bookmarks(id INT,type INT,fk INT,parent INT,title TEXT,guid TEXT,position INT DEFAULT 0);
        INSERT INTO moz_places VALUES(1,'https://f.de/','F',3,1700000000000000,0);
        INSERT INTO moz_bookmarks(id,type,fk,parent,title,guid) VALUES(1,2,NULL,0,'','root________'),(2,2,NULL,1,'menu','menu________'),(3,2,NULL,2,'Essen','abc'),(5,2,NULL,3,'Rezepte','ghi'),(4,1,1,5,'Kuchen','def'),(6,2,NULL,1,'tags','tags________'),(7,2,NULL,6,'lecker','jkl'),(8,1,1,7,NULL,'mno');").unwrap();
    // Firefox hinterlässt die Datei im WAL-Modus.
    db.execute_batch("PRAGMA journal_mode=WAL").unwrap();
    drop(db);
    let f = import::parse(&std::fs::read(&ff).unwrap()).unwrap();
    assert_eq!(f.bookmarks.len(), 1);
    assert_eq!(f.history[0].last, 1_700_000_000_000);
    assert_eq!((f.bookmarks[0].title.as_str(), f.bookmarks[0].folder.as_str()), ("Kuchen", "Essen / Rezepte"));
}

#[test]
fn omnibox_resolution() {
    let r = |s: &str| omnibox::resolve(s, "google");
    assert_eq!(r("example.com"), "https://example.com/");
    assert_eq!(r("heise.de/news?a=b"), "https://heise.de/news?a=b");
    assert_eq!(r("http://x.y/"), "http://x.y/");
    assert_eq!(r("localhost:8080/a"), "http://localhost:8080/a");
    assert_eq!(r("192.168.0.1"), "http://192.168.0.1/");
    for search in ["wetter berlin", "rust", "main.nixda", "3.5", "c++", "a@b.de", "javascript:alert(1)", "file:///etc/passwd", "was ist x.de?", "foo.."] {
        assert!(r(search).starts_with("https://www.google.com/search?q="), "{search} -> {}", r(search));
    }
    assert_eq!(r("a&b c"), "https://www.google.com/search?q=a%26b+c");
}

#[test]
fn history_and_suggestions() {
    let (_d, core) = core();
    for _ in 0..3 {
        core.call("visit", &json!({"url": "https://rust-lang.org/", "title": "Rust"})).unwrap();
    }
    core.call("visit", &json!({"url": "about:blank"})).unwrap();
    core.call("bookmark_toggle", &json!({"url": "https://crates.io/", "title": "Rust Crates"})).unwrap();
    let s = core.call("suggest", &json!({"query": "rust"})).unwrap();
    assert_eq!(s[0]["url"], "https://crates.io/");
    assert_eq!(s[1]["n"], 3);
    assert_eq!(core.call("history", &json!({"query": "100%"})).unwrap(), json!([]));
    core.call("visit", &json!({"url": "https://a.de/50%_x\\y"})).unwrap();
    for (q, n) in [("50%_x", 1), ("5_%", 0), ("_x\\y", 1), ("A.DE", 1)] {
        assert_eq!(core.call("history", &json!({"query": q})).unwrap().as_array().unwrap().len(), n, "{q}");
    }
    core.call("history_delete", &json!({})).unwrap();
    assert_eq!(core.call("history", &json!({})).unwrap(), json!([]));
}

#[test]
fn generated_passwords_are_strong() {
    let p = vault::generate(20, true);
    assert_eq!(p.len(), 20);
    assert_eq!(vault::strength(&p), 4);
    assert_ne!(p, vault::generate(20, true));
    assert!(vault::strength("passwort") < 2);
}
