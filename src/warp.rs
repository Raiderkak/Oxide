//! Bypass through Cloudflare WARP with AmneziaWG obfuscation. A bundled userspace client
//! (wireproxy-awg) offers it as a local SOCKS5 proxy, so no administrator rights are needed.

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const CLIENT: &[u8] = include_bytes!("../assets/wireproxy.exe");
const EXE: &str = "oxide-wireproxy.exe";
const PORT: u16 = 25344;
const NO_WINDOW: u32 = 0x0800_0000;
pub const PROXY: &str = "socks5://127.0.0.1:25344";

fn dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Oxide").join("warp")
}

pub fn stop() {
    let _ = Command::new("taskkill").args(["/F", "/IM", EXE]).creation_flags(NO_WINDOW).status();
}

/// Starts the client with the saved config, if there is one.
pub fn start() -> Result<(), String> {
    let (exe, conf) = (dir().join(EXE), dir().join("warp.conf"));
    if !conf.exists() {
        return Err("конфиг ещё не создан".into());
    }
    stop();
    // Rewritten on each start so that an update replaces the old client.
    std::fs::write(&exe, CLIENT).map_err(|e| e.to_string())?;
    Command::new(exe).arg("-c").arg(conf).creation_flags(NO_WINDOW).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// Starts the saved config and checks it; makes a new one only if there is none yet.
pub fn connect() -> Result<(), String> {
    if !dir().join("warp.conf").exists() {
        return regenerate();
    }
    start()?;
    std::thread::sleep(Duration::from_millis(1500));
    if works() {
        return Ok(());
    }
    stop();
    Err("сохранённый конфиг не подключается, сгенерируйте новый".into())
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}

/// Registers a new WARP key and returns (private key, addresses, server key).
fn register() -> Result<(String, String, String), String> {
    let secret = x25519_dalek::StaticSecret::from(random::<32>()?);
    let public = x25519_dalek::PublicKey::from(&secret);
    let body = json!({ "key": B64.encode(public.as_bytes()), "tos": "2026-01-01T00:00:00.000Z",
        "type": "Android", "locale": "en_US" });
    let text = ureq::post("https://api.cloudflareclient.com/v0a2158/reg")
        .set("User-Agent", "okhttp/3.12.1")
        .set("CF-Client-Version", "a-6.10-2158")
        .set("Content-Type", "application/json")
        .timeout(Duration::from_secs(20))
        .send_string(&body.to_string())
        .map_err(|e| format!("регистрация WARP не прошла: {e}"))?
        .into_string()
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let get = |p: &str| v.pointer(p).and_then(Value::as_str).ok_or("неожиданный ответ WARP".to_string());
    let address = format!("{}/32, {}/128", get("/config/interface/addresses/v4")?, get("/config/interface/addresses/v6")?);
    Ok((B64.encode(secret.to_bytes()), address, get("/config/peers/0/public_key")?.to_string()))
}

/// Checks that a site can be reached through the proxy.
pub fn works() -> bool {
    let attempt = || -> std::io::Result<bool> {
        let mut s = TcpStream::connect(("127.0.0.1", PORT))?;
        s.set_read_timeout(Some(Duration::from_secs(8)))?;
        s.write_all(&[5, 1, 0])?;
        let mut hello = [0u8; 2];
        s.read_exact(&mut hello)?;
        let host = b"www.youtube.com";
        let mut req = vec![5, 1, 0, 3, host.len() as u8];
        req.extend_from_slice(host);
        req.extend_from_slice(&443u16.to_be_bytes());
        s.write_all(&req)?;
        let mut reply = [0u8; 2];
        s.read_exact(&mut reply)?;
        Ok(reply[1] == 0)
    };
    attempt().unwrap_or(false)
}

/// Makes a new key and tries several disguises until one connects. Blocks, so call it from a thread.
pub fn regenerate() -> Result<(), String> {
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = BUSY.lock().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let (key, address, peer) = register()?;
    let endpoints = ["162.159.192.1:500", "engage.cloudflareclient.com:4500", "162.159.195.1:1701",
        "engage.cloudflareclient.com:2408", "188.114.97.1:500"];
    for (n, endpoint) in endpoints.iter().enumerate() {
        let r = random::<64>()?;
        // Every other attempt also sends a random signature packet before the handshake.
        let i1 = if n % 2 == 0 {
            let hex: String = r.iter().map(|b| format!("{b:02x}")).collect();
            format!("I1 = <b 0x{hex}>\n")
        } else {
            String::new()
        };
        let conf = format!(
            "[Interface]\nPrivateKey = {key}\nAddress = {address}\nDNS = 1.1.1.1\nMTU = 1280\n\
             Jc = {}\nJmin = 40\nJmax = 70\nS1 = 0\nS2 = 0\nH1 = 1\nH2 = 2\nH3 = 3\nH4 = 4\n{i1}\n\
             [Peer]\nPublicKey = {peer}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = {endpoint}\n\
             PersistentKeepalive = 25\n\n[Socks5]\nBindAddress = 127.0.0.1:{PORT}\n",
            3 + r[0] % 6
        );
        std::fs::write(dir().join("warp.conf"), conf).map_err(|e| e.to_string())?;
        start()?;
        std::thread::sleep(Duration::from_millis(1200));
        if works() {
            return Ok(());
        }
    }
    stop();
    Err("ни один вариант не подключился".into())
}
