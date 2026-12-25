//! Passwort-Tresor.
//!
//! * Master-Passwort → Argon2id → KEK; die KEK verschlüsselt nur einen zufälligen 256-Bit-Datenschlüssel.
//! * Jeder Eintrag (inklusive Adresse und Benutzername) ist einzeln mit XChaCha20-Poly1305
//!   versiegelt; die Eintrags-ID geht als AAD ein, damit Einträge nicht vertauschbar sind.
//! * Fehlversuche stehen in der Datenbank, damit ein Neustart die Wartezeit nicht aufhebt.
//! * Der Datenschlüssel liegt nur im entsperrten Zustand im Speicher und wird beim Sperren genullt.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::prelude::*;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::{rngs::OsRng, Rng, RngCore};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const MIN_PASSWORD: usize = 8;
const MAX_WAIT_MS: i64 = 512_000;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Zeroize, ZeroizeOnDrop)]
pub struct Login {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub updated: i64,
    /// Zuletzt vom Nutzer zum Anmelden gewählt.
    #[serde(default)]
    pub used: i64,
}

impl Login {
    pub fn new(url: String, username: String, password: String) -> Self {
        let mut l = Login::default();
        l.url = url;
        l.username = username;
        l.password = password;
        l
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
struct Kdf {
    m: u32,
    t: u32,
    p: u32,
}

const KDF: Kdf = Kdf { m: 64 * 1024, t: 3, p: 1 };

/// AAD des Prüfwerts, mit dem sich ein Datenschlüssel auch bei leerem Tresor erkennen lässt.
const CHECK: &[u8] = b"oxide-check-v1";

type Key = Zeroizing<[u8; 32]>;

#[derive(Default)]
pub struct Vault {
    key: Option<Key>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn derive(password: &str, salt: &[u8], kdf: Kdf) -> Result<Key, String> {
    // Eine beschädigte Datenbank darf keine Terabytes anfordern (Abbruch statt Fehler).
    if kdf.m > 1024 * 1024 || kdf.t > 100 || kdf.p > 16 {
        return Err("corrupt".into());
    }
    let params = Params::new(kdf.m, kdf.t, kdf.p, Some(32)).map_err(err)?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, out.as_mut())
        .map_err(err)?;
    Ok(out)
}

fn seal(key: &Key, aad: &[u8], msg: &[u8]) -> Result<Vec<u8>, String> {
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let cipher = XChaCha20Poly1305::new(key.as_ref().into());
    let mut out = nonce.to_vec();
    out.extend(cipher.encrypt(XNonce::from_slice(&nonce), Payload { msg, aad }).map_err(err)?);
    Ok(out)
}

fn open(key: &Key, aad: &[u8], data: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if data.len() < 24 {
        return None;
    }
    let (nonce, msg) = data.split_at(24);
    XChaCha20Poly1305::new(key.as_ref().into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg, aad })
        .ok()
        .map(Zeroizing::new)
}

fn random_key() -> Key {
    let mut k = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(k.as_mut());
    k
}

pub fn create_tables(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS vault_meta(id INTEGER PRIMARY KEY CHECK(id=1), kdf TEXT NOT NULL, salt BLOB NOT NULL, dek BLOB NOT NULL);
         CREATE TABLE IF NOT EXISTS vault(id TEXT PRIMARY KEY, data BLOB NOT NULL);",
    )?;
    // Später hinzugekommen: Prüfwert des Datenschlüssels, Fehlversuche, Sperre bis (ms seit 1970).
    if db.prepare("SELECT chk FROM vault_meta").is_err() {
        db.execute_batch(
            "ALTER TABLE vault_meta ADD COLUMN failures INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE vault_meta ADD COLUMN blocked INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE vault_meta ADD COLUMN chk BLOB;",
        )?;
    }
    Ok(())
}

/// Herkunft (Host und Port) einer Webadresse; App-Einträge (`android://`) haben keine.
fn origin(url: &str) -> Option<(String, Option<u16>)> {
    let u = parse(url).filter(|u| matches!(u.scheme(), "http" | "https"))?;
    Some((u.host_str()?.to_string(), u.port()))
}

/// Registrierbare Domain. IP-Adressen haben keine: sonst wären 10.0.0.1 und 192.168.0.1 beide „0.1“.
fn site(host: &str) -> String {
    if host.starts_with('[') || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return host.into();
    }
    crate::adblock::registrable(host)
}

/// Dienst, zu dem ein Eintrag gehört, nur für die Mehrfach-Prüfung: `com.paypal.android` zählt
/// wie paypal.com. Fürs Ausfüllen ungeeignet, denn Paketnamen darf jeder frei wählen.
fn service(l: &Login) -> String {
    match (origin(&l.url), host(&l.url)) {
        (Some((h, _)), _) => site(&h),
        (None, Some(package)) => site(&package.split('.').rev().collect::<Vec<_>>().join(".")),
        (None, None) => l.id.clone(),
    }
}

impl Vault {
    pub fn exists(db: &Connection) -> bool {
        db.query_row("SELECT 1 FROM vault_meta", [], |_| Ok(())).is_ok()
    }

    pub fn unlocked(&self) -> bool {
        self.key.is_some()
    }

    fn key(&self) -> Result<&Key, String> {
        self.key.as_ref().ok_or_else(|| "vault_locked".into())
    }

    /// KDF-Parameter, Salz und verpackter Datenschlüssel für ein (neues) Master-Passwort.
    fn wrap(password: &str, dek: &Key) -> Result<(String, [u8; 16], Vec<u8>), String> {
        if password.chars().count() < MIN_PASSWORD {
            return Err("password_too_short".into());
        }
        let mut salt = [0u8; 16];
        OsRng.fill_bytes(&mut salt);
        let kek = derive(password, &salt, KDF)?;
        Ok((serde_json::to_string(&KDF).map_err(err)?, salt, seal(&kek, b"oxide-dek-v1", dek.as_ref())?))
    }

    pub fn create(&mut self, db: &Connection, password: &str) -> Result<(), String> {
        if Self::exists(db) {
            return Err("vault_exists".into());
        }
        let dek = random_key();
        let (kdf, salt, wrapped) = Self::wrap(password, &dek)?;
        // Bewusst kein REPLACE: Ein vorhandener Datenschlüssel darf nie überschrieben werden.
        db.execute(
            "INSERT INTO vault_meta(id,kdf,salt,dek,chk) VALUES(1,?,?,?,?)",
            params![kdf, salt, wrapped, seal(&dek, CHECK, b"")?],
        )
        .map_err(err)?;
        self.key = Some(dek);
        Ok(())
    }

    /// Prüft das Master-Passwort. Der Versuch wird vorab als Fehlschlag verbucht, damit auch
    /// ein Abschuss der App während der Prüfung zählt.
    fn check_password(db: &Connection, password: &str) -> Result<Key, String> {
        let (kdf, salt, dek, failures, blocked): (String, Vec<u8>, Vec<u8>, i64, i64) = db
            .query_row("SELECT kdf,salt,dek,failures,blocked FROM vault_meta", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(|_| "vault_missing")?;
        let now = crate::store::now();
        // Liegt die Sperre weiter weg als erlaubt, wurde die Uhr zurückgestellt.
        if (1..=MAX_WAIT_MS).contains(&(blocked - now)) {
            return Err("too_many_attempts".into());
        }
        let failures = failures.max(0) + 1;
        let wait = if failures >= 5 { (1000 << (failures - 1).min(9)).min(MAX_WAIT_MS) } else { 0 };
        db.execute("UPDATE vault_meta SET failures=?, blocked=?", [failures, now + wait]).map_err(err)?;
        let kek = derive(password, &salt, serde_json::from_str(&kdf).map_err(|_| "corrupt")?)?;
        let raw = open(&kek, b"oxide-dek-v1", &dek).ok_or("wrong_password")?;
        let key: Key = Zeroizing::new(raw.as_slice().try_into().map_err(|_| "corrupt")?);
        db.execute(
            "UPDATE vault_meta SET failures=0, blocked=0, chk=COALESCE(chk,?)",
            [seal(&key, CHECK, b"")?],
        )
        .map_err(err)?;
        Ok(key)
    }

    pub fn unlock(&mut self, db: &Connection, password: &str) -> Result<(), String> {
        self.key = Some(Self::check_password(db, password)?);
        Ok(())
    }

    pub fn lock(&mut self) {
        self.key = None;
    }

    pub fn change_password(&mut self, db: &Connection, old: &str, new: &str) -> Result<(), String> {
        let dek = Self::check_password(db, old)?;
        let (kdf, salt, wrapped) = Self::wrap(new, &dek)?;
        db.execute("UPDATE vault_meta SET kdf=?, salt=?, dek=?", params![kdf, salt, wrapped]).map_err(err)?;
        // Mit dem alten Passwort verpackter Schlüssel soll auch aus dem WAL verschwinden.
        crate::store::checkpoint(db);
        Ok(())
    }

    /// Datenschlüssel für die Biometrie-Freischaltung; der Host muss ihn mit einem
    /// hardwaregebundenen Schlüssel (Android Keystore) verschlüsseln.
    pub fn export_key(&self) -> Result<String, String> {
        Ok(BASE64_STANDARD.encode(self.key()?.as_ref()))
    }

    pub fn unlock_with_key(&mut self, db: &Connection, key: &str) -> Result<(), String> {
        let raw = Zeroizing::new(BASE64_STANDARD.decode(key).map_err(err)?);
        let key: Key = Zeroizing::new(raw.as_slice().try_into().map_err(|_| "wrong_key")?);
        let chk: Option<Vec<u8>> =
            db.query_row("SELECT chk FROM vault_meta", [], |r| r.get(0)).map_err(|_| "vault_missing")?;
        chk.and_then(|c| open(&key, CHECK, &c)).ok_or("wrong_key")?;
        self.key = Some(key);
        Ok(())
    }

    pub fn list(&self, db: &Connection) -> Result<Vec<Login>, String> {
        let key = self.key()?;
        let mut stmt = db.prepare("SELECT id,data FROM vault").map_err(err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .map_err(err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, data) = row.map_err(err)?;
            // Ein beschädigter Eintrag darf die übrigen nicht unzugänglich machen.
            let Some(plain) = open(key, id.as_bytes(), &data) else { continue };
            let Ok(mut login) = serde_json::from_slice::<Login>(&plain) else { continue };
            login.id = id;
            out.push(login);
        }
        out.sort_by_key(|l| (host(&l.url).unwrap_or_default(), l.username.to_lowercase()));
        Ok(out)
    }

    pub fn get(&self, db: &Connection, id: &str) -> Result<Login, String> {
        let data: Vec<u8> =
            db.query_row("SELECT data FROM vault WHERE id=?", [id], |r| r.get(0)).map_err(|_| "not_found")?;
        let plain = open(self.key()?, id.as_bytes(), &data).ok_or("corrupt")?;
        let mut login: Login = serde_json::from_slice(&plain).map_err(err)?;
        login.id = id.into();
        Ok(login)
    }

    pub fn save(&self, db: &Connection, mut login: Login) -> Result<String, String> {
        self.key()?;
        if login.id.is_empty() {
            let mut id = [0u8; 16];
            OsRng.fill_bytes(&mut id);
            login.id = BASE64_URL_SAFE_NO_PAD.encode(id);
        }
        login.updated = crate::store::now();
        self.write(db, &login)?;
        Ok(login.id.clone())
    }

    /// Merkt sich die Wahl; bei mehreren Konten kommt dieses beim nächsten Mal zuerst.
    pub fn chosen(&self, db: &Connection, id: &str) -> Result<(), String> {
        let mut login = self.get(db, id)?;
        login.used = crate::store::now();
        self.write(db, &login)
    }

    fn write(&self, db: &Connection, login: &Login) -> Result<(), String> {
        let (key, id) = (self.key()?, &login.id);
        let plain = Zeroizing::new(serde_json::to_vec(login).map_err(err)?);
        let data = seal(key, id.as_bytes(), &plain)?;
        db.execute("INSERT OR REPLACE INTO vault(id,data) VALUES(?,?)", params![id, data]).map_err(err)?;
        Ok(())
    }

    /// Fügt Logins hinzu; gleiche Seite + gleicher Benutzer aktualisiert das Passwort. Stehen in
    /// `logins` selbst mehrere Passwörter für dasselbe Konto, bleiben alle erhalten.
    pub fn merge(&self, db: &Connection, logins: Vec<Login>) -> Result<usize, String> {
        // Ohne Webadresse unterscheidet nur der Titel (bzw. die App) die Einträge.
        let ident = |l: &Login| {
            let place = match origin(&l.url) {
                Some((host, port)) => format!("{host}:{}", port.unwrap_or(0)),
                None => format!("{}\0{}", l.url, if l.url.is_empty() { l.title.as_str() } else { "" }),
            };
            (place, l.username.clone())
        };
        let mut known: HashMap<_, Vec<Login>> = HashMap::new();
        for l in self.list(db)? {
            known.entry(ident(&l)).or_default().push(l);
        }
        let mut fresh = std::collections::HashSet::new();
        let tx = db.unchecked_transaction().map_err(err)?;
        let mut count = 0;
        for mut login in logins {
            let same = known.entry(ident(&login)).or_default();
            if same.iter().any(|l| l.password == login.password) {
                continue;
            }
            let old = same.iter().position(|l| !fresh.contains(&l.id));
            if let Some(i) = old {
                // Nur das Passwort ist neu: eigene Notizen und eine https-Adresse behalten.
                let mut l = same.remove(i);
                std::mem::swap(&mut l.password, &mut login.password);
                if l.url.starts_with("http://") && login.url.starts_with("https://") {
                    std::mem::swap(&mut l.url, &mut login.url);
                }
                if l.note.is_empty() {
                    std::mem::swap(&mut l.note, &mut login.note);
                }
                login = l;
            }
            login.id = self.save(&tx, login.clone())?;
            fresh.insert(login.id.clone());
            same.push(login);
            count += 1;
        }
        tx.commit().map_err(err)?;
        Ok(count)
    }

    pub fn delete(&self, db: &Connection, id: &str) -> Result<(), String> {
        self.key()?;
        db.execute("DELETE FROM vault WHERE id=?", [id]).map_err(err)?;
        Ok(())
    }

    /// Passende Logins für eine Seite. Nur gleiche registrierbare Domain, und nie ein
    /// https-Login auf einer unverschlüsselten Seite. Exakter Host (und Port) zuerst.
    pub fn matches(&self, db: &Connection, page: &str) -> Result<Vec<Login>, String> {
        let https = |url: &str| parse(url).is_some_and(|u| u.scheme() == "https");
        let Some(here) = origin(page) else { return Ok(Vec::new()) };
        let secure = https(page);
        let domain = site(&here.0);
        let mut found: Vec<Login> = self
            .list(db)?
            .into_iter()
            .filter(|l| {
                origin(&l.url).is_some_and(|(h, _)| site(&h) == domain) && (secure || !https(&l.url))
            })
            .collect();
        found.sort_by_key(|l| {
            let o = origin(&l.url);
            (o.as_ref().map(|o| &o.0) != Some(&here.0), o.as_ref() != Some(&here), std::cmp::Reverse(l.used))
        });
        Ok(found)
    }

    /// Ungefragt ausgefüllt wird nur auf genau der gespeicherten Adresse (mit oder ohne „www.“);
    /// Nachbarseiten derselben Domain brauchen einen Klick.
    pub fn same_host(login: &Login, page: &str) -> bool {
        let bare = |url: &str| host(url).map(|h| h.strip_prefix("www.").unwrap_or(&h).to_string());
        let here = bare(page);
        here.is_some() && bare(&login.url) == here
    }

    /// Schwache und für mehrere Dienste verwendete Passwörter.
    pub fn audit(&self, db: &Connection) -> Result<Vec<serde_json::Value>, String> {
        let all = self.list(db)?;
        let mut uses: HashMap<&str, std::collections::HashSet<String>> = HashMap::new();
        for l in all.iter().filter(|l| !l.password.is_empty()) {
            uses.entry(&l.password).or_default().insert(service(l));
        }
        Ok(all
            .iter()
            .filter_map(|l| {
                // Benutzername und Seitenname im Passwort sind leicht zu erraten.
                let place = service(l);
                let name = place.split('.').next().unwrap_or("");
                let weak = score(&l.password, &[&l.username, &l.title, name]) < 3;
                let reused = uses.get(l.password.as_str()).is_some_and(|s| s.len() > 1);
                (weak || reused).then(|| serde_json::json!({"id": l.id, "weak": weak, "reused": reused}))
            })
            .collect())
    }
}

fn parse(url: &str) -> Option<url::Url> {
    // „host:8080“ gälte sonst als Schema „host“.
    if url.contains("://") { url::Url::parse(url) } else { url::Url::parse(&format!("https://{url}")) }.ok()
}

pub fn host(url: &str) -> Option<String> {
    Some(parse(url)?.host_str()?.to_ascii_lowercase())
}

/// 0 (trivial) bis 4 (sehr stark).
pub fn strength(password: &str) -> u8 {
    score(password, &[])
}

fn score(password: &str, known: &[&str]) -> u8 {
    if password.is_empty() {
        return 0;
    }
    // zxcvbn wird bei sehr langen Eingaben langsam; 64 Zeichen reichen zur Einstufung.
    let head: String = password.chars().take(64).collect();
    zxcvbn::zxcvbn(&head, known).score().into()
}

pub fn generate(len: usize, symbols: bool) -> String {
    let len = len.clamp(8, 128);
    let mut sets: Vec<&[u8]> = vec![b"abcdefghijkmnopqrstuvwxyz", b"ABCDEFGHJKLMNPQRSTUVWXYZ", b"23456789"];
    if symbols {
        sets.push(b"!#$%&*+-=?@_");
    }
    let all = sets.concat();
    loop {
        let pw: Vec<u8> = (0..len).map(|_| all[OsRng.gen_range(0..all.len())]).collect();
        // Verwerfen statt Zeichen zu erzwingen, damit die Verteilung gleichmäßig bleibt.
        if sets.iter().all(|s| pw.iter().any(|c| s.contains(c))) {
            return String::from_utf8(pw).expect("ascii");
        }
    }
}
