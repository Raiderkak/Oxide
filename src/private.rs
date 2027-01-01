//! Private window (a separate process with a throwaway profile) and bookmark import.
use crate::db::Db;
use std::path::PathBuf;

fn root() -> PathBuf {
    std::env::temp_dir().join("oxide-private")
}

pub fn is_private() -> bool {
    std::env::var_os("OXIDE_PRIVATE_DIR").is_some()
}

pub fn spawn() -> bool {
    std::env::current_exe().and_then(|e| std::process::Command::new(e).arg("--private").spawn()).is_ok()
}

/// Call first in main. Keeps the look and bypass settings, but no history or cookies.
pub fn setup() {
    if !std::env::args().any(|a| a == "--private") {
        // A profile still in use cannot be renamed, so only closed ones are removed.
        for e in std::fs::read_dir(root()).into_iter().flatten().flatten() {
            let old = e.path().with_extension("old");
            if std::fs::rename(e.path(), &old).is_ok() {
                let _ = std::fs::remove_dir_all(old);
            }
        }
        return;
    }
    let keys = ["theme", "accent", "engine", "bypass", "bypassproxy", "bypass_proxy", "bypass_hosts", "adblock"];
    let saved: Vec<(&str, String)> = Db::open()
        .map(|db| keys.iter().filter_map(|k| db.get(k).map(|v| (*k, v))).collect())
        .unwrap_or_default();
    let dir = root().join(std::process::id().to_string());
    if std::fs::create_dir_all(&dir).is_err() {
        std::process::exit(1); // never fall back to the normal profile
    }
    std::env::set_var("OXIDE_PRIVATE_DIR", &dir);
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir.join("web"));
    if let Ok(db) = Db::open() {
        saved.iter().for_each(|(k, v)| db.set(k, v));
    }
}

static SAFE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn is_safe() -> bool {
    SAFE.load(std::sync::atomic::Ordering::Relaxed)
}

/// On with --safe, or after two starts in a row that never reached the event loop.
pub fn check_safe(db: &Db) -> bool {
    let failed: u32 = db.get("boots").and_then(|v| v.parse().ok()).unwrap_or(0);
    db.set("boots", &(failed + 1).to_string());
    let safe = failed >= 2 || std::env::args().any(|a| a == "--safe");
    SAFE.store(safe, std::sync::atomic::Ordering::Relaxed);
    safe
}

/// Reads bookmarks of every Chrome and Edge profile; returns how many were new.
pub fn import_bookmarks(db: &Db) -> usize {
    fn walk(node: &serde_json::Value, db: &Db, count: &mut usize) {
        if let Some(url) = node["url"].as_str().filter(|u| u.starts_with("http")) {
            *count += db.add_bookmark(url, node["name"].as_str().unwrap_or_default()) as usize;
        }
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, db, count);
        }
    }
    let local = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default());
    let mut count = 0;
    for browser in ["Google/Chrome/User Data", "Microsoft/Edge/User Data"] {
        for profile in std::fs::read_dir(local.join(browser)).into_iter().flatten().flatten() {
            let Ok(text) = std::fs::read_to_string(profile.path().join("Bookmarks")) else { continue };
            let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
            for root in json["roots"].as_object().into_iter().flat_map(|r| r.values()) {
                walk(root, db, &mut count);
            }
        }
    }
    count
}
