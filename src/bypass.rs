//! Built-in helper for sites that are blocked by DNS or DPI filters.
//!
//! It is a tiny local HTTP CONNECT proxy. Host names are resolved over DNS-over-HTTPS (so a poisoned
//! system DNS does not matter), and the first TLS record (the ClientHello) is split into two records
//! sent as two TCP segments, so simple SNI-based filters no longer recognise the site.
//! The browser reaches it through a PAC script that lists which sites should use it.
//! This does not defeat every kind of blocking: for strong filters use a real proxy or VPN instead.

use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    sync::{Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

/// Sites routed through the helper in "list" mode.
pub const DEFAULT_HOSTS: &[&str] = &[
    "youtube.com", "youtu.be", "youtube-nocookie.com", "ytimg.com", "googlevideo.com", "ggpht.com",
    "youtubei.googleapis.com", "discord.com", "discord.gg", "discordapp.com", "discordapp.net", "discord.media",
    "instagram.com", "cdninstagram.com", "facebook.com", "fbcdn.net", "twitter.com", "x.com", "twimg.com",
    "linkedin.com", "soundcloud.com", "telegram.org", "t.me", "web.telegram.org", "medium.com", "twitch.tv",
    "ttvnw.net", "reddit.com", "redd.it", "redditstatic.com", "patreon.com", "notion.so", "chatgpt.com", "openai.com",
];

type DnsCache = Mutex<HashMap<String, (Instant, Vec<IpAddr>)>>;
static CACHE: OnceLock<DnsCache> = OnceLock::new();

/// Starts the local proxy on a free port and returns the port.
pub fn start() -> Option<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    thread::Builder::new()
        .name("oxide-bypass".into())
        .spawn(move || {
            for conn in listener.incoming() {
                if let Ok(c) = conn {
                    let _ = thread::Builder::new()
                        .stack_size(256 * 1024)
                        .spawn(move || {
                            let _ = handle(c);
                        });
                }
            }
        })
        .ok()?;
    Some(port)
}

/// Live settings: (mode, user's proxy, extra hosts). Changing them needs no restart.
static CFG: std::sync::RwLock<(String, String, String)> =
    std::sync::RwLock::new((String::new(), String::new(), String::new()));

pub fn configure(mode: &str, proxy: &str, extra: &str) {
    if let Ok(mut c) = CFG.write() {
        *c = (mode.into(), proxy.trim().into(), extra.into());
    }
}

fn config() -> (String, String, String) {
    CFG.read().map(|c| c.clone()).unwrap_or_default()
}

/// Every https request goes to the local helper, which decides what to do with it.
pub fn pac_url(port: u16) -> String {
    let pac = format!(
        "function FindProxyForURL(url,host){{if(url.substring(0,6)!=='https:'||host==='localhost'||host==='127.0.0.1')return 'DIRECT';return 'PROXY 127.0.0.1:{port}; DIRECT';}}"
    );
    format!("data:application/x-ns-proxy-autoconfig;base64,{}", crate::base64(pac.as_bytes()))
}

fn selected(host: &str, mode: &str, extra: &str) -> bool {
    let host = host.to_lowercase();
    let is = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    mode == "all"
        || mode == "list"
            && (DEFAULT_HOSTS.iter().any(|d| is(d))
                || extra.split(',').map(|d| d.trim().trim_start_matches("www.").to_lowercase()).any(|d| !d.is_empty() && is(&d)))
}

/// Connects through the user's SOCKS5 or HTTP proxy.
fn via(proxy: &str, host: &str, port: u16) -> Option<TcpStream> {
    let (scheme, addr) = proxy.split_once("://").unwrap_or(("http", proxy));
    let mut s = TcpStream::connect(addr.trim_end_matches('/')).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    if scheme.starts_with("socks") {
        s.write_all(&[5, 1, 0]).ok()?;
        let mut hello = [0u8; 2];
        s.read_exact(&mut hello).ok()?;
        let mut req = vec![5, 1, 0, 3, u8::try_from(host.len()).ok()?];
        req.extend_from_slice(host.as_bytes());
        req.extend_from_slice(&port.to_be_bytes());
        s.write_all(&req).ok()?;
        let mut head = [0u8; 4];
        s.read_exact(&mut head).ok()?;
        if head[1] != 0 {
            return None;
        }
        let rest = match head[3] {
            1 => 6,
            4 => 18,
            _ => {
                let mut n = [0u8; 1];
                s.read_exact(&mut n).ok()?;
                n[0] as usize + 2
            }
        };
        s.read_exact(&mut vec![0u8; rest]).ok()?;
    } else {
        write!(s, "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n").ok()?;
        let mut reply = Vec::new();
        let mut b = [0u8; 1];
        while !reply.ends_with(b"\r\n\r\n") && reply.len() < 8192 {
            s.read_exact(&mut b).ok()?;
            reply.push(b[0]);
        }
        if reply.split(|c| *c == b' ').nth(1) != Some(b"200".as_slice()) {
            return None;
        }
    }
    s.set_read_timeout(None).ok()?;
    Some(s)
}

/// Reports "off", "on", "wait" or "fail" and replaces a dead WARP config.
pub fn monitor(report: impl Fn(&'static str) + Send + 'static) {
    thread::spawn(move || {
        let (mut tick, mut fails, mut state) = (0u32, 0u32, "on");
        let mut last = String::new();
        let mut sent = "";
        loop {
            let (mode, proxy, _) = config();
            let key = format!("{mode}|{proxy}");
            if key != last {
                (last, tick, fails, state) = (key, 0, 0, "on");
            }
            if mode == "off" {
                state = "off";
            } else if !proxy.is_empty() && tick % 15 == 0 {
                #[cfg(feature = "warp")]
                let ok = if proxy == crate::warp::PROXY {
                    crate::warp::works()
                } else {
                    via(&proxy, "www.youtube.com", 443).is_some()
                };
                #[cfg(not(feature = "warp"))]
                let ok = via(&proxy, "www.youtube.com", 443).is_some();
                fails = if ok { 0 } else { fails + 1 };
                state = if ok { "on" } else { "fail" };
                // Second failure in a row, then at most about every 5 minutes.
                #[cfg(feature = "warp")]
                if proxy == crate::warp::PROXY && fails % 10 == 2 && !crate::private::is_private() {
                    report("wait");
                    state = if crate::warp::regenerate().is_ok() { "on" } else { "fail" };
                }
            }
            // Wake the window only for news (and a few times while it is still loading).
            if state != sent || tick < 5 || tick % 15 == 0 {
                report(state);
                sent = state;
            }
            tick = tick.wrapping_add(1);
            thread::sleep(Duration::from_secs(2));
        }
    });
}

fn handle(mut client: TcpStream) -> std::io::Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut head: Vec<u8> = Vec::with_capacity(512);
    let mut tmp = [0u8; 1024];
    loop {
        let n = client.read(&mut tmp)?;
        if n == 0 {
            return Ok(());
        }
        head.extend_from_slice(&tmp[..n]);
        if head.windows(4).any(|w| w == b"\r\n\r\n") || head.len() > 16384 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&head).to_string();
    let first = text.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if !method.eq_ignore_ascii_case("CONNECT") {
        client.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n")?;
        return Ok(());
    }
    let (host, port) = match target.rsplit_once(':') {
        Some((h, p)) => (h.trim_matches(['[', ']']).to_string(), p.parse::<u16>().unwrap_or(443)),
        None => (target.to_string(), 443),
    };

    let (mode, proxy, extra) = config();
    let chosen = selected(&host, &mode, &extra);
    let upstream = if chosen && !proxy.is_empty() { via(&proxy, &host, port) } else { None };
    // Without an upstream the chosen sites get the split handshake; the rest go untouched.
    let split = chosen && upstream.is_none() && port == 443;
    let direct = || {
        if chosen { connect(&host, port) } else { TcpStream::connect((host.as_str(), port)).ok() }
    };
    let server = match upstream.or_else(direct) {
        Some(s) => s,
        None => {
            client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")?;
            return Ok(());
        }
    };
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    client.set_read_timeout(None)?;
    client.set_nodelay(true)?;
    server.set_nodelay(true)?;

    let mut server_w = server.try_clone()?;
    if split {
        first_flight(&mut client, &mut server_w)?;
    }
    let mut client_w = client.try_clone()?;
    let mut server_r = server;
    let up = thread::spawn(move || {
        let mut client_r = client;
        let _ = std::io::copy(&mut client_r, &mut server_w);
        let _ = server_w.shutdown(Shutdown::Write);
    });
    let _ = std::io::copy(&mut server_r, &mut client_w);
    let _ = client_w.shutdown(Shutdown::Write);
    let _ = up.join();
    Ok(())
}

/// Forwards the first TLS record, split in two so that the server name is cut in half.
fn first_flight(client: &mut TcpStream, server: &mut TcpStream) -> std::io::Result<()> {
    let mut header = [0u8; 5];
    client.read_exact(&mut header)?;
    if header[0] != 0x16 {
        // not a TLS handshake: pass it through unchanged
        server.write_all(&header)?;
        return Ok(());
    }
    let len = u16::from_be_bytes([header[3], header[4]]) as usize;
    let mut body = vec![0u8; len];
    client.read_exact(&mut body)?;
    match sni_split(&body) {
        Some(k) if k > 0 && k < body.len() => {
            let (a, b) = body.split_at(k);
            for (i, part) in [a, b].into_iter().enumerate() {
                let mut rec = vec![0x16, header[1], header[2]];
                rec.extend_from_slice(&(part.len() as u16).to_be_bytes());
                rec.extend_from_slice(part);
                server.write_all(&rec)?;
                server.flush()?;
                if i == 0 {
                    thread::sleep(Duration::from_millis(8));
                }
            }
        }
        _ => {
            server.write_all(&header)?;
            server.write_all(&body)?;
        }
    }
    Ok(())
}

/// Offset (inside the ClientHello handshake message) at which to cut: the middle of the server name.
fn sni_split(p: &[u8]) -> Option<usize> {
    if p.len() < 43 || p[0] != 1 {
        return None;
    }
    let mut i = 4 + 2 + 32; // handshake header, version, random
    let sid = *p.get(i)? as usize;
    i += 1 + sid;
    let cs = u16::from_be_bytes([*p.get(i)?, *p.get(i + 1)?]) as usize;
    i += 2 + cs;
    let cm = *p.get(i)? as usize;
    i += 1 + cm;
    let ext_len = u16::from_be_bytes([*p.get(i)?, *p.get(i + 1)?]) as usize;
    i += 2;
    let end = (i + ext_len).min(p.len());
    while i + 4 <= end {
        let t = u16::from_be_bytes([p[i], p[i + 1]]);
        let l = u16::from_be_bytes([p[i + 2], p[i + 3]]) as usize;
        if t == 0 {
            // server_name: list length (2), type (1), name length (2), name
            let name_len = u16::from_be_bytes([*p.get(i + 7)?, *p.get(i + 8)?]) as usize;
            let name_start = i + 9;
            if name_len >= 2 && name_start + name_len <= p.len() {
                return Some(name_start + name_len / 2);
            }
            return None;
        }
        i += 4 + l;
    }
    None
}

fn connect(host: &str, port: u16) -> Option<TcpStream> {
    let mut addrs = resolve(host);
    addrs.sort_by_key(|a| a.is_ipv6()); // IPv4 first
    for ip in addrs.into_iter().take(6) {
        if let Ok(s) = TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(6)) {
            return Some(s);
        }
    }
    None
}

fn resolve(host: &str) -> Vec<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![ip];
    }
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some((t, v)) = map.get(host) {
            if t.elapsed() < Duration::from_secs(300) {
                return v.clone();
            }
        }
    }
    let mut ips = doh(host).unwrap_or_default();
    if ips.is_empty() {
        ips = (host, 443u16)
            .to_socket_addrs()
            .map(|it| it.map(|a| a.ip()).collect())
            .unwrap_or_default();
    }
    if !ips.is_empty() {
        if let Ok(mut map) = cache.lock() {
            map.insert(host.to_string(), (Instant::now(), ips.clone()));
        }
    }
    ips
}

/// DNS-over-HTTPS lookup (JSON API); tries several public resolvers.
fn doh(host: &str) -> Option<Vec<IpAddr>> {
    const SERVERS: [&str; 3] = [
        "https://cloudflare-dns.com/dns-query",
        "https://dns.google/resolve",
        "https://1.1.1.1/dns-query",
    ];
    for base in SERVERS {
        let url = format!("{base}?name={host}&type=A");
        let Ok(resp) = ureq::get(&url)
            .set("accept", "application/dns-json")
            .timeout(Duration::from_secs(4))
            .call()
        else {
            continue;
        };
        let Ok(text) = resp.into_string() else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let ips: Vec<IpAddr> = v["Answer"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|r| r["type"] == 1)
                    .filter_map(|r| r["data"].as_str()?.parse().ok())
                    .collect()
            })
            .unwrap_or_default();
        if !ips.is_empty() {
            return Some(ips);
        }
    }
    None
}
