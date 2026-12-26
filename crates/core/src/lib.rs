//! Oxide-Kern: alles, was nicht Oberfläche ist. Beide Apps (Android über JNI, Windows direkt)
//! sprechen über [`Core::call`] mit derselben Implementierung.

pub mod adblock;
pub mod import;
pub mod omnibox;
pub mod store;
pub mod vault;

use adblock::Shield;
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};
use vault::{Login, Vault};

pub static FORMS_JS: &str = include_str!("../assets/forms.js");
static FILL_JS: &str = include_str!("../assets/fill.js");

pub struct Core {
    pub shield: Shield,
    db: Mutex<Connection>,
    vault: Mutex<Vault>,
}

fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null)).map_err(|e| format!("{name}: {e}"))
}

fn text(args: &Value, name: &str) -> String {
    args.get(name).and_then(Value::as_str).unwrap_or("").to_string()
}

fn js(s: &str) -> String {
    serde_json::to_string(s).expect("string")
}

/// Neues Master-Passwort; allzu leicht zu erratende werden abgelehnt.
fn new_master(a: &Value, key: &str) -> Result<String, String> {
    let password = text(a, key);
    if password.chars().count() >= 8 && vault::strength(&password) < 2 {
        return Err("password_weak".into());
    }
    Ok(password)
}

impl Core {
    pub fn open(dir: &Path) -> Result<Core, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let db = store::open(&dir.join("oxide.db"))?;
        let core = Core { shield: Shield::start(dir.into()), db: Mutex::new(db), vault: Mutex::default() };
        core.apply_settings()?;
        Ok(core)
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn vault(&self) -> MutexGuard<'_, Vault> {
        self.vault.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sperrt immer erst die Datenbank, dann den Tresor; die umgekehrte Reihenfolge könnte zwei
    /// gleichzeitige Aufrufe gegenseitig blockieren.
    fn with_vault<T>(&self, work: impl FnOnce(&mut Vault, &Connection) -> T) -> T {
        let db = self.db();
        work(&mut self.vault(), &db)
    }

    fn apply_settings(&self) -> Result<(), String> {
        let s = store::settings(&self.db())?;
        self.shield.set_enabled(s.get("adblock").and_then(Value::as_bool).unwrap_or(true));
        self.shield.set_disabled_sites(
            s.get("shield_off").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(Into::into)),
        );
        Ok(())
    }

    fn search_engine(&self) -> Result<String, String> {
        let s = store::settings(&self.db())?;
        Ok(s.get("engine").and_then(Value::as_str).unwrap_or("duckduckgo").into())
    }

    /// Speichert Importiertes. Enthält der Import Passwörter und ist der Tresor zu, wird gar
    /// nichts übernommen, damit der Host erst entsperren und dann wiederholen kann.
    pub fn store_import(&self, found: import::Found) -> Result<Value, String> {
        if found.is_empty() {
            return Err("nothing_found".into());
        }
        let db = self.db();
        if !found.logins.is_empty() && !self.vault().unlocked() {
            return Err(if Vault::exists(&db) { "vault_locked" } else { "vault_missing" }.into());
        }
        let passwords = if found.logins.is_empty() { 0 } else { self.vault().merge(&db, found.logins)? };
        Ok(json!({
            "passwords": passwords,
            "history": store::merge_history(&db, &found.history)?,
            "bookmarks": store::merge_bookmarks(&db, &found.bookmarks)?,
        }))
    }

    pub fn import_bytes(&self, data: &[u8]) -> Result<Value, String> {
        self.store_import(import::parse(data)?)
    }

    pub fn call(&self, method: &str, a: &Value) -> Result<Value, String> {
        let ok = |_| Value::Null;
        match method {
            // Adressleiste
            "resolve" => Ok(json!(omnibox::resolve(&text(a, "input"), &self.search_engine()?))),
            "suggest" => {
                let q = text(a, "query");
                let (marks, visits) = {
                    let db = self.db();
                    (store::bookmarks(&db, &q)?, store::history(&db, &q, 40, 0)?)
                };
                let mut seen = std::collections::HashSet::new();
                let mut pages: Vec<Value> = marks
                    .iter()
                    .map(|b| ("bookmark", &b.url, &b.title, 1_000))
                    .chain(visits.iter().map(|v| ("history", &v.url, &v.title, v.visits)))
                    .filter(|p| seen.insert(p.1.clone()))
                    .map(|(k, u, t, n)| json!({"kind": k, "url": u, "title": t, "n": n}))
                    .collect();
                pages.sort_by_key(|p| -p["n"].as_i64().unwrap_or(0));
                pages.truncate(5);
                Ok(json!(pages))
            }
            "suggest_remote" => {
                let on = store::settings(&self.db())?.get("suggestions").and_then(Value::as_bool).unwrap_or(true);
                let q = text(a, "query");
                // Adressen und Passwortähnliches nicht an die Suchmaschine schicken.
                if !on || q.trim().len() < 2 || q.contains("://") {
                    return Ok(json!([]));
                }
                Ok(json!(omnibox::remote_suggestions(&q, &self.search_engine()?)))
            }
            "engines" => {
                Ok(omnibox::ENGINES.iter().map(|e| json!({"id": e.id, "name": e.name})).collect::<Vec<_>>().into())
            }

            // Verlauf & Lesezeichen
            "visit" => store::visit(&self.db(), &text(a, "url"), &text(a, "title")).map(ok),
            "title" => store::set_title(&self.db(), &text(a, "url"), &text(a, "title")).map(ok),
            "history" => Ok(json!(store::history(
                &self.db(),
                &text(a, "query"),
                a["limit"].as_i64().unwrap_or(200),
                a["offset"].as_i64().unwrap_or(0)
            )?)),
            "history_delete" => store::delete_history(&self.db(), a["url"].as_str(), a["since"].as_i64()).map(ok),
            "top_sites" => Ok(json!(store::top_sites(&self.db(), a["limit"].as_u64().unwrap_or(8) as usize)?)),
            "bookmarks" => Ok(json!(store::bookmarks(&self.db(), &text(a, "query"))?)),
            "bookmark_toggle" => {
                Ok(json!(store::toggle_bookmark(&self.db(), &text(a, "url"), &text(a, "title"))?))
            }
            "bookmarked" => Ok(json!(store::is_bookmarked(&self.db(), &text(a, "url")))),

            // Einstellungen
            "settings" => Ok(Value::Object(store::settings(&self.db())?)),
            "set" => {
                store::set_setting(&self.db(), &text(a, "key"), &a["value"])?;
                self.apply_settings().map(ok)
            }

            // Werbeblocker
            "shield_site" => {
                // Ohne "on" nur abfragen, mit "on" umschalten.
                let url = text(a, "url");
                if let (Some(on), Some(site)) = (a["on"].as_bool(), adblock::site_of(&url)) {
                    {
                        let db = self.db();
                        let settings = store::settings(&db)?;
                        let mut off: Vec<String> = settings
                            .get("shield_off")
                            .and_then(|v| serde_json::from_value(v.clone()).ok())
                            .unwrap_or_default();
                        off.retain(|s| *s != site);
                        if !on {
                            off.push(site);
                        }
                        store::set_setting(&db, "shield_off", &json!(off))?;
                    }
                    self.apply_settings()?;
                }
                Ok(json!(self.shield.active_on(&url)))
            }
            "filters_update" => {
                let max_age = Duration::from_secs(a["max_age_hours"].as_u64().unwrap_or(0) * 3600);
                let fresh = self.shield.last_update().and_then(|t| t.elapsed().ok()).is_some_and(|e| e < max_age);
                if !fresh {
                    self.shield.update()?;
                }
                self.call("filters_info", a)
            }
            "filters_info" => Ok(json!({
                "lists": adblock::LISTS.iter().map(|l| l.name).collect::<Vec<_>>(),
                "updated": self.shield.last_update()
                    .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64),
            })),

            // Tresor
            "vault_state" => Ok(json!({"exists": Vault::exists(&self.db()), "unlocked": self.vault().unlocked()})),
            "vault_create" => new_master(a, "password").and_then(|p| self.with_vault(|v, db| v.create(db, &p))).map(ok),
            "vault_unlock" => self.with_vault(|v, db| v.unlock(db, &text(a, "password"))).map(ok),
            "vault_unlock_key" => self.with_vault(|v, db| v.unlock_with_key(db, &text(a, "key"))).map(ok),
            "vault_export_key" => Ok(json!(self.vault().export_key()?)),
            "vault_lock" => {
                self.vault().lock();
                Ok(Value::Null)
            }
            "vault_change" => new_master(a, "new").and_then(|p| self.with_vault(|v, db| v.change_password(db, &text(a, "old"), &p))).map(ok),
            // Listen enthalten nie Passwörter; die gibt es nur einzeln über vault_get.
            "vault_list" => redacted(self.with_vault(|v, db| v.list(db))?),
            "vault_matches" => {
                let page = text(a, "url");
                let found = self.with_vault(|v, db| v.matches(db, &page))?;
                let auto: Vec<bool> = found.iter().map(|l| Vault::same_host(l, &page)).collect();
                let mut rows = redacted(found)?;
                for (row, auto) in rows.as_array_mut().into_iter().flatten().zip(auto) {
                    row["auto"] = auto.into();
                }
                Ok(rows)
            }
            "vault_get" => Ok(json!(self.with_vault(|v, db| v.get(db, &text(a, "id")))?)),
            "vault_save" => {
                let login = arg(a, "login")?;
                Ok(json!(self.with_vault(|v, db| v.save(db, login))?))
            }
            "vault_delete" => self.with_vault(|v, db| v.delete(db, &text(a, "id"))).map(ok),
            "vault_audit" => Ok(json!(self.with_vault(|v, db| v.audit(db))?)),
            "vault_should_save" => self.should_save(&text(a, "url"), &text(a, "username"), &text(a, "password")),
            "vault_store" => {
                let mut login = Login::new(text(a, "url"), text(a, "username"), text(a, "password"));
                login.title = vault::host(&login.url).unwrap_or_default();
                Ok(json!(self.with_vault(|v, db| v.merge(db, vec![login]))?))
            }
            "password_generate" => Ok(json!(vault::generate(
                a["length"].as_u64().unwrap_or(20) as usize,
                a["symbols"].as_bool().unwrap_or(true)
            ))),
            "password_strength" => Ok(json!(vault::strength(&text(a, "password")))),

            // Import
            "import_detect" => Ok(json!(import::detect())),
            "import_profile" => {
                let path = text(a, "path");
                // Nur selbst erkannte Profile lesen, keine beliebigen Pfade.
                let p = import::detect().into_iter().find(|p| p.path.as_os_str() == path.as_str()).ok_or("not_found")?;
                self.store_import(import::read_profile(&p)?)
            }
            _ => Err(format!("unknown method: {method}")),
        }
    }

    /// "new", "update" oder null, je nachdem ob ein gerade benutztes Login gespeichert werden sollte.
    fn should_save(&self, url: &str, user: &str, pass: &str) -> Result<Value, String> {
        if pass.is_empty() || !url.starts_with("http") {
            return Ok(Value::Null);
        }
        let db = self.db();
        let vault = self.vault();
        if !vault.unlocked() {
            return Ok(if Vault::exists(&db) { json!("locked") } else { Value::Null });
        }
        let known = vault.matches(&db, url)?;
        Ok(match known.iter().find(|l| l.username == user) {
            Some(l) if l.password == pass => Value::Null,
            Some(_) => json!("update"),
            None => json!("new"),
        })
    }

    /// Gibt ein Login heraus, sofern der Eintrag wirklich zur Seite gehört. `auto`: ohne Klick des
    /// Nutzers; dann gelten strengere Regeln.
    pub fn login_for(&self, id: &str, page: &str, auto: bool) -> Result<Login, String> {
        let db = self.db();
        let vault = self.vault();
        let l = vault.matches(&db, page)?.into_iter().find(|l| l.id == id).filter(|l| !auto || Vault::same_host(l, page)).ok_or("wrong_site")?;
        if !auto {
            // Nur eine Sortierhilfe; ausfüllen geht auch ohne.
            let _ = vault.chosen(&db, id);
        }
        Ok(l)
    }

    /// Skript zum Ausfüllen eines Logins.
    pub fn fill_script(&self, id: &str, page: &str, auto: bool) -> Result<String, String> {
        let l = self.login_for(id, page, auto)?;
        // Benutzername zuletzt einsetzen, damit ein Passwort mit "__USER__" nichts verschiebt.
        let (head, tail) = FILL_JS.split_once("__USER__").expect("template");
        let tail = tail.replacen("__PASS__", &js(&l.password), 1);
        let head = head.replacen("__AUTO__", if auto { "true" } else { "false" }, 1);
        Ok(format!("{head}{}{tail}", js(&l.username)))
    }
}

fn redacted(logins: Vec<Login>) -> Result<Value, String> {
    Ok(logins
        .iter()
        .map(|l| json!({"id": l.id, "url": l.url, "title": l.title, "username": l.username, "updated": l.updated}))
        .collect::<Vec<_>>()
        .into())
}
