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

/// PAC script (as a data: URL) that sends the chosen https sites to the proxy.
/// `custom` is the user's own proxy (socks5://host:port, http://host:port); if empty the local helper is used.
pub fn pac_url(mode: &str, custom: &str, extra: &str, local: Option<u16>) -> Option<String> {
    let target = directive(custom, local)?;
    let mut hosts: Vec<String> = DEFAULT_HOSTS.iter().map(|h| h.to_string()).collect();
    hosts.extend(
        extra
            .split(',')
            .map(|h| h.trim().trim_start_matches("www.").to_lowercase())
            .filter(|h| !h.is_empty()),
    );
    let list = serde_json::to_string(&hosts).ok()?;
    let all = mode == "all";
    let pac = format!(
        "var H={list};var ALL={all};function FindProxyForURL(url,host){{\
         if(url.substring(0,6)!=='https:')return 'DIRECT';\
         host=host.toLowerCase();\
         if(host==='localhost'||host==='127.0.0.1')return 'DIRECT';\
         if(ALL)return '{target}; DIRECT';\
         for(var i=0;i<H.length;i++){{var d=H[i];if(host===d||host.slice(-d.length-1)==='.'+d)return '{target}; DIRECT';}}\
         return 'DIRECT';}}"
    );
    Some(format!(
        "data:application/x-ns-proxy-autoconfig;base64,{}",
        crate::base64(pac.as_bytes())
    ))
}

fn directive(custom: &str, local: Option<u16>) -> Option<String> {
    let c = custom.trim();
    if !c.is_empty() {
        let (scheme, rest) = c.split_once("://").unwrap_or(("http", c));
        let rest = rest.trim_end_matches('/');
        return Some(match scheme.to_lowercase().as_str() {
            "socks5" | "socks5h" | "socks" => format!("SOCKS5 {rest}"),
            "socks4" => format!("SOCKS {rest}"),
            "https" => format!("HTTPS {rest}"),
            _ => format!("PROXY {rest}"),
        });
    }
    local.map(|p| format!("PROXY 127.0.0.1:{p}"))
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

    let server = match connect(&host, port) {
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
    if port == 443 {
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
