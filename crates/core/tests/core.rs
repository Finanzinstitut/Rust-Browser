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
    let js = core.fill_script(id, "https://shop.example.com/").unwrap();
    assert!(js.trim_end().ends_with(r#"("__PASS__", "__USER__'\"\\")"#), "{js}");
    for bad in ["https://example.com.evil.net/", "https://example-com.de/", "http://example.com/", "https://evil.com/?example.com", "file:///example.com"] {
        assert!(core.fill_script(id, bad).is_err(), "{bad}");
    }
    // github.io ist ein öffentliches Suffix: Nachbarseiten sind fremd.
    let id = core.call("vault_save", &json!({"login": {"url": "https://a.github.io", "username": "u", "password": "p"}})).unwrap();
    assert!(core.fill_script(id.as_str().unwrap(), "https://b.github.io/").is_err());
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
    db.execute_batch("CREATE TABLE moz_places(id INT,url TEXT,title TEXT,visit_count INT,last_visit_date INT);
        CREATE TABLE moz_bookmarks(id INT,type INT,fk INT,parent INT,title TEXT,guid TEXT);
        INSERT INTO moz_places VALUES(1,'https://f.de/','F',3,1700000000000000);
        INSERT INTO moz_bookmarks VALUES(1,2,NULL,0,'','root________'),(2,2,NULL,1,'menu','menu________'),(3,2,NULL,2,'Rezepte','abc'),(4,1,1,3,'Kuchen','def');").unwrap();
    drop(db);
    let f = import::parse(&std::fs::read(&ff).unwrap()).unwrap();
    assert_eq!(f.history[0].last, 1_700_000_000_000);
    assert_eq!((f.bookmarks[0].title.as_str(), f.bookmarks[0].folder.as_str()), ("Kuchen", "Rezepte"));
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
