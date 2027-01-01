use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("OXIDE_PRIVATE_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var("APPDATA")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    let dir = base.join("Oxide");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open() -> rusqlite::Result<Self> {
        let conn = Connection::open(data_dir().join("browser.db"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS history(
                 url TEXT PRIMARY KEY,
                 title TEXT NOT NULL DEFAULT '',
                 visits INTEGER NOT NULL DEFAULT 1,
                 last INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS bookmarks(
                 url TEXT PRIMARY KEY,
                 title TEXT NOT NULL DEFAULT '',
                 added INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS settings(
                 k TEXT PRIMARY KEY,
                 v TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS session(
                 pos INTEGER PRIMARY KEY,
                 url TEXT NOT NULL,
                 active INTEGER NOT NULL);",
        )?;
        Ok(Self { conn })
    }

    // ---- settings ----
    pub fn get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT v FROM settings WHERE k = ?1", params![key], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn set(&self, key: &str, value: &str) {
        let _ = self.conn.execute(
            "INSERT INTO settings(k, v) VALUES(?1, ?2)
             ON CONFLICT(k) DO UPDATE SET v = ?2",
            params![key, value],
        );
    }

    // ---- history ----
    pub fn add_visit(&self, url: &str, title: &str) {
        let _ = self.conn.execute(
            "INSERT INTO history(url, title, visits, last) VALUES(?1, ?2, 1, ?3)
             ON CONFLICT(url) DO UPDATE SET
                 visits = visits + 1,
                 last = ?3,
                 title = CASE WHEN ?2 <> '' THEN ?2 ELSE title END",
            params![url, title, now()],
        );
    }

    pub fn set_title(&self, url: &str, title: &str) {
        let _ = self.conn.execute(
            "UPDATE history SET title = ?2 WHERE url = ?1",
            params![url, title],
        );
    }

    pub fn clear_history(&self) {
        let _ = self.conn.execute("DELETE FROM history", []);
    }

    // ---- bookmarks ----
    pub fn add_bookmark(&self, url: &str, title: &str) -> bool {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO bookmarks(url, title, added) VALUES(?1, ?2, strftime('%s','now'))",
                params![url, title],
            )
            .is_ok_and(|n| n > 0)
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM bookmarks WHERE url = ?1",
                params![url],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    /// Returns true if the page is bookmarked after the call.
    pub fn toggle_bookmark(&self, url: &str, title: &str) -> bool {
        if self.is_bookmarked(url) {
            let _ = self
                .conn
                .execute("DELETE FROM bookmarks WHERE url = ?1", params![url]);
            false
        } else {
            let _ = self.conn.execute(
                "INSERT INTO bookmarks(url, title, added) VALUES(?1, ?2, ?3)",
                params![url, title, now()],
            );
            true
        }
    }

    // ---- search over bookmarks and history ----
    pub fn recent(&self, limit: usize) -> Vec<Value> {
        let mut out = Vec::new();
        if let Ok(mut st) = self.conn.prepare("SELECT url, title FROM history ORDER BY last DESC LIMIT ?1") {
            if let Ok(rows) = st.query_map(params![limit as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))
            }) {
                for (url, title) in rows.flatten() {
                    out.push(json!({ "url": url, "title": title }));
                }
            }
        }
        out
    }

    pub fn search(&self, q: &str, limit: usize) -> Vec<Value> {
        let pat = format!("%{}%", q.trim());
        let mut out = Vec::new();
        let mut run = |sql: &str, kind: &str| {
            if let Ok(mut st) = self.conn.prepare(sql) {
                if let Ok(rows) = st.query_map(params![pat, limit as i64], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                }) {
                    for (url, title) in rows.flatten() {
                        out.push(json!({ "kind": kind, "url": url, "title": title }));
                    }
                }
            }
        };
        run(
            "SELECT url, title FROM bookmarks
             WHERE url LIKE ?1 OR title LIKE ?1 ORDER BY added DESC LIMIT ?2",
            "bookmark",
        );
        run(
            "SELECT url, title FROM history
             WHERE url LIKE ?1 OR title LIKE ?1 ORDER BY visits DESC, last DESC LIMIT ?2",
            "history",
        );
        out
    }

    /// Bookmarks first, then most visited pages (for the start page).
    pub fn top_sites(&self, limit: usize) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let queries = [
            "SELECT url, title FROM bookmarks ORDER BY added DESC LIMIT ?1",
            "SELECT url, title FROM history ORDER BY visits DESC, last DESC LIMIT ?1",
        ];
        for sql in queries {
            if let Ok(mut st) = self.conn.prepare(sql) {
                if let Ok(rows) = st.query_map(params![limit as i64], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                }) {
                    for (url, title) in rows.flatten() {
                        if out.len() >= limit {
                            break;
                        }
                        if seen.insert(url.clone()) {
                            out.push(json!({ "url": url, "title": title }));
                        }
                    }
                }
            }
        }
        out
    }

    // ---- session ----
    pub fn save_session(&self, urls: &[String], active: usize) {
        let _ = self.conn.execute("DELETE FROM session", []);
        for (i, u) in urls.iter().enumerate() {
            let _ = self.conn.execute(
                "INSERT INTO session(pos, url, active) VALUES(?1, ?2, ?3)",
                params![i as i64, u, (i == active) as i64],
            );
        }
    }

    pub fn load_session(&self) -> (Vec<String>, usize) {
        let mut urls = Vec::new();
        let mut active = 0usize;
        if let Ok(mut st) = self
            .conn
            .prepare("SELECT url, active FROM session ORDER BY pos")
        {
            if let Ok(rows) = st.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            }) {
                for (i, (u, a)) in rows.flatten().enumerate() {
                    if a == 1 {
                        active = i;
                    }
                    urls.push(u);
                }
            }
        }
        (urls, active)
    }
}
