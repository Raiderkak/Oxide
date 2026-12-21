//! Installing and listing browser extensions.
//!
//! Sources: a Chrome Web Store link or extension ID (downloaded as .crx), a .crx/.zip/.xpi file,
//! or an unpacked folder. Extensions are unpacked into `%APPDATA%\Oxide\extensions\<id>`.
//! Loading them into the browser engine happens in `ext_host` (needs the `chrome-ext` feature).

use serde_json::Value;
use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    time::Duration,
};

pub struct ExtInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
}

pub fn dir() -> PathBuf {
    let d = crate::db::data_dir().join("extensions");
    let _ = fs::create_dir_all(&d);
    d
}

pub fn list() -> Vec<ExtInfo> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir()) {
        for e in rd.flatten() {
            let p = e.path();
            let id = e.file_name().to_string_lossy().to_string();
            if !p.is_dir() || id.starts_with('.') {
                continue;
            }
            if let Some((name, version, description)) = read_manifest(&p) {
                out.push(ExtInfo { id, name, version, description });
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// Folders of all extensions that are not switched off.
pub fn enabled_paths(disabled: &[String]) -> Vec<PathBuf> {
    list()
        .into_iter()
        .filter(|e| !disabled.contains(&e.id))
        .map(|e| dir().join(e.id))
        .collect()
}

pub fn remove(id: &str) {
    if id.is_empty() || id.starts_with('.') || id.contains(['/', '\\', ':']) {
        return;
    }
    let _ = fs::remove_dir_all(dir().join(id));
}

/// Installs from a store link / ID / file / folder. Returns the extension name.
pub fn install(source: &str) -> Result<String, String> {
    let s = source.trim().trim_matches('"');
    if s.is_empty() {
        return Err("укажите ссылку, ID или путь".to_string());
    }
    let path = Path::new(s);
    if path.is_dir() {
        return install_folder(path);
    }
    if path.is_file() {
        let data = fs::read(path).map_err(|e| e.to_string())?;
        let stem = path
            .file_stem()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_else(|| "extension".to_string());
        return install_bytes(&data, &stem);
    }
    if let Some(id) = store_id(s) {
        let data = download_crx(&id)?;
        return install_bytes(&data, &id);
    }
    Err("не нашёл файл, папку или ID расширения".to_string())
}

fn store_id(s: &str) -> Option<String> {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .find(|t| t.len() == 32 && t.bytes().all(|c| (b'a'..=b'p').contains(&c)))
        .map(|t| t.to_string())
}

fn download_crx(id: &str) -> Result<Vec<u8>, String> {
    let url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=131.0.0.0&acceptformat=crx2,crx3&x=id%3D{id}%26uc"
    );
    let resp = ureq::get(&url)
        .timeout(Duration::from_secs(60))
        .call()
        .map_err(|e| format!("не удалось скачать: {e}"))?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(150 * 1024 * 1024)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() < 100 {
        return Err("магазин не вернул файл (расширение недоступно?)".to_string());
    }
    Ok(buf)
}

/// Strips the CRX header; plain zip data is returned unchanged.
fn crx_to_zip(data: &[u8]) -> Result<&[u8], String> {
    if data.len() < 16 || &data[..4] != b"Cr24" {
        return Ok(data);
    }
    let le = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
    let start = match le(4) {
        2 => 16 + le(8) + le(12),
        3 => 12 + le(8),
        v => return Err(format!("неизвестная версия CRX: {v}")),
    };
    data.get(start..).ok_or_else(|| "повреждённый файл CRX".to_string())
}

fn sanitize(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    let t = t.trim_matches('.').to_string();
    if t.is_empty() {
        "extension".to_string()
    } else {
        t
    }
}

fn install_bytes(data: &[u8], stem: &str) -> Result<String, String> {
    let zip_bytes = crx_to_zip(data)?;
    let name = sanitize(stem);
    let tmp = dir().join(format!(".tmp-{name}"));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let result = extract(zip_bytes, &tmp).and_then(|_| finish(&tmp, &name));
    let _ = fs::remove_dir_all(&tmp);
    result
}

fn extract(zip_bytes: &[u8], to: &Path) -> Result<(), String> {
    let mut ar = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| format!("не удалось прочитать архив: {e}"))?;
    for i in 0..ar.len() {
        let mut f = ar.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = f.enclosed_name() else { continue };
        let out = to.join(rel);
        if f.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = out.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut file = fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut f, &mut file).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Finds manifest.json (in the folder or in a single sub-folder) and moves the result into place.
fn finish(tmp: &Path, name: &str) -> Result<String, String> {
    let mut root = tmp.to_path_buf();
    if !root.join("manifest.json").is_file() {
        let sub = fs::read_dir(tmp)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.is_dir() && p.join("manifest.json").is_file());
        root = sub.ok_or_else(|| "в архиве нет manifest.json".to_string())?;
    }
    let (title, _, _) = read_manifest(&root).ok_or_else(|| "не удалось прочитать manifest.json".to_string())?;
    let dest = dir().join(name);
    let _ = fs::remove_dir_all(&dest);
    fs::rename(&root, &dest).or_else(|_| copy_dir(&root, &dest)).map_err(|e| e.to_string())?;
    Ok(title)
}

fn install_folder(src: &Path) -> Result<String, String> {
    if !src.join("manifest.json").is_file() {
        return Err("в папке нет manifest.json".to_string());
    }
    let name = sanitize(&src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let dest = dir().join(&name);
    let _ = fs::remove_dir_all(&dest);
    copy_dir(src, &dest).map_err(|e| e.to_string())?;
    read_manifest(&dest)
        .map(|(n, _, _)| n)
        .ok_or_else(|| "не удалось прочитать manifest.json".to_string())
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &to)?;
        } else {
            fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

fn read_manifest(folder: &Path) -> Option<(String, String, String)> {
    let text = fs::read_to_string(folder.join("manifest.json")).ok()?;
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let name = localize(folder, &v, v["name"].as_str().unwrap_or("Расширение"));
    let version = v["version"].as_str().unwrap_or("").to_string();
    let desc = localize(folder, &v, v["description"].as_str().unwrap_or(""));
    Some((name, version, desc))
}

/// Resolves "__MSG_key__" placeholders from _locales/<default>/messages.json.
fn localize(folder: &Path, manifest: &Value, s: &str) -> String {
    let Some(key) = s.strip_prefix("__MSG_").and_then(|k| k.strip_suffix("__")) else {
        return s.to_string();
    };
    let loc = manifest["default_locale"].as_str().unwrap_or("en");
    let path = folder.join("_locales").join(loc).join("messages.json");
    if let Ok(text) = fs::read_to_string(path) {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
            for (k, v) in map {
                if k.eq_ignore_ascii_case(key) {
                    if let Some(m) = v["message"].as_str() {
                        return m.to_string();
                    }
                }
            }
        }
    }
    s.to_string()
}
