//! Verlauf, Lesezeichen und Einstellungen in SQLite.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub type R<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Visit {
    pub url: String,
    #[serde(default)]
    pub title: String,
    /// Millisekunden seit 1970.
    #[serde(default)]
    pub last: i64,
    #[serde(default)]
    pub visits: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Bookmark {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub folder: String,
}

pub fn open(path: &Path) -> R<Connection> {
    let db = Connection::open(path).map_err(err)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA secure_delete=ON;
         CREATE TABLE IF NOT EXISTS history(url TEXT PRIMARY KEY, title TEXT NOT NULL, last INTEGER NOT NULL, visits INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS history_last ON history(last DESC);
         CREATE TABLE IF NOT EXISTS bookmarks(url TEXT PRIMARY KEY, title TEXT NOT NULL, folder TEXT NOT NULL, created INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS settings(k TEXT PRIMARY KEY, v TEXT NOT NULL);",
    )
    .map_err(err)?;
    crate::vault::create_tables(&db).map_err(err)?;
    Ok(db)
}

fn storable(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

pub fn visit(db: &Connection, url: &str, title: &str) -> R<()> {
    if !storable(url) {
        return Ok(());
    }
    db.execute(
        "INSERT INTO history(url,title,last,visits) VALUES(?1,?2,?3,1)
         ON CONFLICT(url) DO UPDATE SET last=?3, visits=visits+1, title=CASE WHEN ?2='' THEN title ELSE ?2 END",
        params![url, title, now()],
    )
    .map_err(err)?;
    Ok(())
}

pub fn set_title(db: &Connection, url: &str, title: &str) -> R<()> {
    db.execute("UPDATE history SET title=? WHERE url=?", params![title, url]).map_err(err)?;
    Ok(())
}

pub fn merge_history(db: &Connection, items: &[Visit]) -> R<usize> {
    let tx = db.unchecked_transaction().map_err(err)?;
    let mut n = 0;
    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO history(url,title,last,visits) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(url) DO UPDATE SET last=MAX(last,?3), visits=MAX(visits,?4), title=CASE WHEN title='' THEN ?2 ELSE title END",
            )
            .map_err(err)?;
        for v in items.iter().filter(|v| storable(&v.url)) {
            n += stmt.execute(params![v.url, v.title, v.last, v.visits.max(1)]).map_err(err)?;
        }
    }
    tx.commit().map_err(err)?;
    Ok(n)
}

pub fn merge_bookmarks(db: &Connection, items: &[Bookmark]) -> R<usize> {
    let tx = db.unchecked_transaction().map_err(err)?;
    let mut n = 0;
    {
        let mut stmt = tx
            .prepare("INSERT OR IGNORE INTO bookmarks(url,title,folder,created) VALUES(?,?,?,?)")
            .map_err(err)?;
        for b in items.iter().filter(|b| storable(&b.url)) {
            n += stmt.execute(params![b.url, b.title, b.folder, now()]).map_err(err)?;
        }
    }
    tx.commit().map_err(err)?;
    Ok(n)
}

fn like(query: &str) -> String {
    let q = query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{q}%")
}

pub fn history(db: &Connection, query: &str, limit: i64, offset: i64) -> R<Vec<Visit>> {
    query_visits(
        db,
        "SELECT url,title,last,visits FROM history WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
         ORDER BY last DESC LIMIT ?2 OFFSET ?3",
        params![like(query), limit, offset],
    )
}

/// Häufig und kürzlich besuchte Seiten, höchstens eine je Host.
pub fn top_sites(db: &Connection, limit: usize) -> R<Vec<Visit>> {
    let all = query_visits(
        db,
        "SELECT url,title,last,visits FROM history ORDER BY visits*1.0/(1+(?1-last)/604800000.0) DESC LIMIT 200",
        params![now()],
    )?;
    let mut seen = std::collections::HashSet::new();
    Ok(all.into_iter().filter(|v| seen.insert(crate::vault::host(&v.url))).take(limit).collect())
}

fn query_visits(db: &Connection, sql: &str, p: impl rusqlite::Params) -> R<Vec<Visit>> {
    let mut stmt = db.prepare_cached(sql).map_err(err)?;
    let rows = stmt
        .query_map(p, |r| Ok(Visit { url: r.get(0)?, title: r.get(1)?, last: r.get(2)?, visits: r.get(3)? }))
        .map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

pub fn delete_history(db: &Connection, url: Option<&str>, since: Option<i64>) -> R<()> {
    match (url, since) {
        (Some(u), _) => db.execute("DELETE FROM history WHERE url=?", [u]),
        (None, Some(t)) => db.execute("DELETE FROM history WHERE last>=?", [t]),
        (None, None) => db.execute("DELETE FROM history", []),
    }
    .map_err(err)?;
    Ok(())
}

pub fn bookmarks(db: &Connection, query: &str) -> R<Vec<Bookmark>> {
    let mut stmt = db
        .prepare_cached(
            "SELECT url,title,folder FROM bookmarks WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
             ORDER BY folder, created DESC, rowid",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map([like(query)], |r| Ok(Bookmark { url: r.get(0)?, title: r.get(1)?, folder: r.get(2)? }))
        .map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

/// Schaltet das Lesezeichen um und liefert den neuen Zustand.
pub fn toggle_bookmark(db: &Connection, url: &str, title: &str) -> R<bool> {
    if db.execute("DELETE FROM bookmarks WHERE url=?", [url]).map_err(err)? > 0 {
        return Ok(false);
    }
    let b = Bookmark { url: url.into(), title: title.into(), folder: String::new() };
    Ok(merge_bookmarks(db, &[b])? > 0)
}

pub fn is_bookmarked(db: &Connection, url: &str) -> bool {
    db.query_row("SELECT 1 FROM bookmarks WHERE url=?", [url], |_| Ok(())).is_ok()
}

pub fn settings(db: &Connection) -> R<Map<String, Value>> {
    let mut stmt = db.prepare("SELECT k,v FROM settings").map_err(err)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(err)?;
    let mut map = Map::new();
    for row in rows {
        let (k, v) = row.map_err(err)?;
        map.insert(k, serde_json::from_str(&v).unwrap_or(Value::Null));
    }
    Ok(map)
}

pub fn set_setting(db: &Connection, key: &str, value: &Value) -> R<()> {
    db.execute("INSERT OR REPLACE INTO settings(k,v) VALUES(?,?)", params![key, value.to_string()]).map_err(err)?;
    Ok(())
}
