//! Dauerhafter Speicher der Webseiten (`localStorage`), getrennt nach Herkunft.

use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::Mutex;

pub struct Store(Mutex<Connection>);

impl Store {
    pub fn open(file: &Path) -> Result<Store, String> {
        let open = |c: rusqlite::Result<Connection>| -> rusqlite::Result<Connection> {
            let c = c?;
            c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=OFF; CREATE TABLE IF NOT EXISTS speicher(ort TEXT, name TEXT, wert TEXT, PRIMARY KEY(ort,name)) WITHOUT ROWID;")?;
            Ok(c)
        };
        // Lieber ohne Speicher weiterlaufen als gar nicht.
        open(Connection::open(file)).or_else(|_| open(Connection::open_in_memory())).map(|c| Store(Mutex::new(c))).map_err(|e| e.to_string())
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn load(&self, place: &str) -> Vec<(String, String)> {
        let db = self.db();
        let Ok(mut q) = db.prepare_cached("SELECT name,wert FROM speicher WHERE ort=?") else { return Vec::new() };
        q.query_map([place], |r| Ok((r.get(0)?, r.get(1)?))).map_or_else(|_| Vec::new(), |r| r.flatten().collect())
    }

    /// Ohne Namen: alles löschen; ohne Wert: diesen Eintrag löschen.
    pub fn save(&self, place: &str, name: Option<&str>, value: Option<&str>) {
        let db = self.db();
        let _ = match (name, value) {
            (None, _) => db.execute("DELETE FROM speicher WHERE ort=?", [place]),
            (Some(n), None) => db.execute("DELETE FROM speicher WHERE ort=? AND name=?", [place, n]),
            (Some(n), Some(v)) => db.execute("INSERT OR REPLACE INTO speicher VALUES(?,?,?)", params![place, n, v]),
        };
    }

    pub fn clear(&self) {
        let _ = self.db().execute("DELETE FROM speicher", []);
    }
}
