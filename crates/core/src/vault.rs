//! Passwort-Tresor.
//!
//! * Master-Passwort → Argon2id → KEK; die KEK verschlüsselt nur einen zufälligen 256-Bit-Datenschlüssel.
//! * Jeder Eintrag (inklusive Adresse und Benutzername) ist einzeln mit XChaCha20-Poly1305
//!   versiegelt; die Eintrags-ID geht als AAD ein, damit Einträge nicht vertauschbar sind.
//! * Der Datenschlüssel liegt nur im entsperrten Zustand im Speicher und wird beim Sperren genullt.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::prelude::*;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::{rngs::OsRng, Rng, RngCore};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const MIN_PASSWORD: usize = 8;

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

type Key = Zeroizing<[u8; 32]>;

#[derive(Default)]
pub struct Vault {
    key: Option<Key>,
    failures: u32,
    blocked_until: Option<Instant>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn derive(password: &str, salt: &[u8], kdf: Kdf) -> Result<Key, String> {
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
    )
}

impl Vault {
    pub fn exists(db: &Connection) -> bool {
        db.query_row("SELECT 1 FROM vault_meta", [], |_| Ok(())).optional().ok().flatten().is_some()
    }

    pub fn unlocked(&self) -> bool {
        self.key.is_some()
    }

    fn key(&self) -> Result<&Key, String> {
        self.key.as_ref().ok_or_else(|| "vault_locked".into())
    }

    fn write_meta(db: &Connection, password: &str, dek: &Key) -> Result<(), String> {
        if password.chars().count() < MIN_PASSWORD {
            return Err("password_too_short".into());
        }
        let mut salt = [0u8; 16];
        OsRng.fill_bytes(&mut salt);
        let kek = derive(password, &salt, KDF)?;
        let wrapped = seal(&kek, b"oxide-dek-v1", dek.as_ref())?;
        db.execute(
            "INSERT OR REPLACE INTO vault_meta(id,kdf,salt,dek) VALUES(1,?,?,?)",
            params![serde_json::to_string(&KDF).map_err(err)?, salt, wrapped],
        )
        .map_err(err)?;
        Ok(())
    }

    pub fn create(&mut self, db: &Connection, password: &str) -> Result<(), String> {
        if Self::exists(db) {
            return Err("vault_exists".into());
        }
        let dek = random_key();
        Self::write_meta(db, password, &dek)?;
        self.key = Some(dek);
        Ok(())
    }

    fn check_password(db: &Connection, password: &str) -> Result<Option<Key>, String> {
        let (kdf, salt, dek): (String, Vec<u8>, Vec<u8>) = db
            .query_row("SELECT kdf,salt,dek FROM vault_meta", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|_| "vault_missing")?;
        let kek = derive(password, &salt, serde_json::from_str(&kdf).map_err(err)?)?;
        Ok(open(&kek, b"oxide-dek-v1", &dek).and_then(|k| Some(Zeroizing::new(k.as_slice().try_into().ok()?))))
    }

    pub fn unlock(&mut self, db: &Connection, password: &str) -> Result<(), String> {
        if self.blocked_until.is_some_and(|t| t > Instant::now()) {
            return Err("too_many_attempts".into());
        }
        match Self::check_password(db, password)? {
            Some(key) => {
                *self = Vault { key: Some(key), ..Default::default() };
                Ok(())
            }
            None => {
                self.failures += 1;
                if self.failures >= 5 {
                    let secs = 1u64 << (self.failures - 1).min(9);
                    self.blocked_until = Some(Instant::now() + Duration::from_secs(secs));
                }
                Err("wrong_password".into())
            }
        }
    }

    pub fn lock(&mut self) {
        self.key = None;
    }

    pub fn change_password(&mut self, db: &Connection, old: &str, new: &str) -> Result<(), String> {
        let dek = Self::check_password(db, old)?.ok_or("wrong_password")?;
        Self::write_meta(db, new, &dek)
    }

    /// Datenschlüssel für die Biometrie-Freischaltung; der Host muss ihn mit einem
    /// hardwaregebundenen Schlüssel (Android Keystore) verschlüsseln.
    pub fn export_key(&self) -> Result<String, String> {
        Ok(BASE64_STANDARD.encode(self.key()?.as_ref()))
    }

    pub fn unlock_with_key(&mut self, db: &Connection, key: &str) -> Result<(), String> {
        let raw = Zeroizing::new(BASE64_STANDARD.decode(key).map_err(err)?);
        let key: Key = Zeroizing::new(raw.as_slice().try_into().map_err(|_| "wrong_key")?);
        let sample: Option<(String, Vec<u8>)> = db
            .query_row("SELECT id,data FROM vault LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(err)?;
        if let Some((id, data)) = sample {
            open(&key, id.as_bytes(), &data).ok_or("wrong_key")?;
        }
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
            let Some(plain) = open(key, id.as_bytes(), &data) else { continue };
            let mut login: Login = serde_json::from_slice(&plain).map_err(err)?;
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
        let key = self.key()?;
        if login.id.is_empty() {
            let mut id = [0u8; 16];
            OsRng.fill_bytes(&mut id);
            login.id = BASE64_URL_SAFE_NO_PAD.encode(id);
        }
        login.updated = crate::store::now();
        let id = login.id.clone();
        let plain = Zeroizing::new(serde_json::to_vec(&login).map_err(err)?);
        let data = seal(key, id.as_bytes(), &plain)?;
        db.execute("INSERT OR REPLACE INTO vault(id,data) VALUES(?,?)", params![id, data]).map_err(err)?;
        Ok(id)
    }

    /// Fügt importierte Logins hinzu; gleiche Seite + gleicher Benutzer aktualisiert das Passwort.
    pub fn merge(&self, db: &Connection, logins: Vec<Login>) -> Result<usize, String> {
        let ident = |l: &Login| (host(&l.url).unwrap_or_else(|| l.url.clone()), l.username.clone());
        let mut known: HashMap<_, (String, String)> =
            self.list(db)?.iter().map(|l| (ident(l), (l.id.clone(), l.password.clone()))).collect();
        let tx = db.unchecked_transaction().map_err(err)?;
        let mut count = 0;
        for mut login in logins {
            let k = ident(&login);
            if let Some((id, password)) = known.get(&k) {
                if *password == login.password {
                    continue;
                }
                login.id = id.clone();
            }
            let password = login.password.clone();
            let id = self.save(&tx, login)?;
            known.insert(k, (id, password));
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
    /// https-Login auf einer unverschlüsselten Seite. Exakter Host zuerst.
    pub fn matches(&self, db: &Connection, page: &str) -> Result<Vec<Login>, String> {
        let page = url::Url::parse(page).map_err(err)?;
        let page_host = page.host_str().unwrap_or_default().to_string();
        let site = crate::adblock::registrable(&page_host);
        let mut found: Vec<Login> = self
            .list(db)?
            .into_iter()
            .filter(|l| {
                let Some(h) = host(&l.url) else { return false };
                crate::adblock::registrable(&h) == site
                    && (page.scheme() == "https" || (page.scheme() == "http" && l.url.starts_with("http://")))
            })
            .collect();
        found.sort_by_key(|l| host(&l.url).as_deref() != Some(&page_host));
        Ok(found)
    }

    /// Schwache und mehrfach verwendete Passwörter.
    pub fn audit(&self, db: &Connection) -> Result<Vec<serde_json::Value>, String> {
        let all = self.list(db)?;
        let mut uses: HashMap<&str, usize> = HashMap::new();
        for l in &all {
            *uses.entry(&l.password).or_default() += 1;
        }
        Ok(all
            .iter()
            .filter_map(|l| {
                let score = strength(&l.password);
                let reused = uses[l.password.as_str()] > 1;
                (score < 3 || reused)
                    .then(|| serde_json::json!({"id": l.id, "weak": score < 3, "reused": reused}))
            })
            .collect())
    }
}

pub fn host(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).or_else(|_| url::Url::parse(&format!("https://{url}"))).ok()?;
    Some(parsed.host_str()?.to_ascii_lowercase())
}

/// 0 (trivial) bis 4 (sehr stark).
pub fn strength(password: &str) -> u8 {
    if password.is_empty() {
        return 0;
    }
    // zxcvbn wird bei sehr langen Eingaben langsam; 64 Zeichen reichen zur Einstufung.
    let head: String = password.chars().take(64).collect();
    zxcvbn::zxcvbn(&head, &[]).score().into()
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
