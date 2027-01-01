#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bypass;
mod db;
#[cfg(feature = "chrome-ext")]
mod ext_host;
mod exts;
mod app_downloads;
mod app_settings;
mod app_extensions;
mod app_layout;
#[cfg(any(feature = "chrome-ext", feature = "netblock"))]
mod extras;
#[cfg(feature = "warp")]
mod warp;
#[cfg(feature = "netblock")]
mod netblock;
mod agent;
mod ai;
mod private;
mod vtabs;
#[cfg(any(feature = "chrome-ext", feature = "netblock"))]
mod preview;
mod updater;

use db::Db;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant},
};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use tao::platform::windows::WindowBuilderExtWindows;
use tao::{
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, Event, MouseButton, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{CursorIcon, Icon, ResizeDirection, Window, WindowBuilder},
};
use wry::{
    dpi::{LogicalPosition, LogicalSize as WSize},
    PageLoadEvent, Rect, WebView, WebViewBuilder,
};
#[cfg(windows)]
use wry::WebViewBuilderExtWindows;

/// Thin frame around the window: it is also the grab zone for resizing.
const BORDER: f64 = 3.0;
/// Tab strip (40) + floating toolbar card (52).
const CHROME_H: f64 = 92.0;
const PALETTE_W: f64 = 600.0;
const PALETTE_H: f64 = 400.0;
const BG: (u8, u8, u8, u8) = (14, 14, 16, 255);

// Internal address of the built-in start page (rendered from ui/start.html).
const START_URL: &str = "oxide://start";
const SETTINGS_URL: &str = "oxide://settings";
const DEFAULT_HOME: &str = START_URL;

const START_HTML: &str = include_str!("../ui/start.html");
const CHROME_HTML: &str = include_str!("../ui/chrome.html");
const PALETTE_HTML: &str = include_str!("../ui/palette.html");
const SETTINGS_HTML: &str = include_str!("../ui/settings.html");
const TOAST_HTML: &str = include_str!("../ui/toast.html");
const SUGGEST_HTML: &str = include_str!("../ui/suggest.html");
const DOWNLOADS_HTML: &str = include_str!("../ui/downloads.html");
const FIND_JS: &str = include_str!("../ui/find.js");
const PIP_JS: &str = include_str!("../ui/pip.js");
const SIDE_HTML: &str = include_str!("../ui/side.html");
const APPS_HTML: &str = include_str!("../ui/apps.html");
const COLLECTIONS_HTML: &str = include_str!("../ui/collections.html");

/// Width of the left strip with app icons, and of the opened app panel.
const STRIP_W: f64 = 56.0;
const PANEL_W: f64 = 420.0;
const ACCENTS: [&str; 5] = ["#8b7cf6", "#4f9cf9", "#f472b6", "#34d399", "#fb923c"];
const MOBILE_UA: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Mobile Safari/537.36";
const EXT_HTML: &str = include_str!("../ui/extensions.html");

// Inter (SIL OFL), subset: Latin + Cyrillic + common symbols.
const INTER_400: &[u8] = include_bytes!("../assets/inter-400.woff");
const INTER_500: &[u8] = include_bytes!("../assets/inter-500.woff");
const INTER_600: &[u8] = include_bytes!("../assets/inter-600.woff");

// Asked of a sleep candidate: true if it should stay awake (playing media or typed text).
const SLEEP_CHECK_JS: &str = r##"(() => { try { const media = [...document.querySelectorAll('video,audio')].some(m => !m.paused && !m.ended); const typed = [...document.querySelectorAll('textarea')].some(t => t.value && t.value.length > 0); return media || typed; } catch (e) { return false; } })()"##;

const ZOOM_STEPS: &[f64] = &[0.5, 0.67, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

// Injected into every page: keyboard focus lives inside webviews,
// so the window itself never sees these key presses.
/// Random per run; only our own scripts know it.
fn hk_token() -> &'static str {
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
        format!("{:016x}{:016x}", part(), part())
    })
}

fn hotkeys() -> String {
    HOTKEYS_JS.replace("TOKEN", hk_token())
}

fn hotkey(body: &str) -> Option<&str> {
    body.strip_prefix("hk:")?.strip_prefix(hk_token())?.strip_prefix(':')
}

const HOTKEYS_JS: &str = r#"
(() => {
// Taken before any page script runs, so a page can neither read the token nor intercept it.
const post = window.ipc.postMessage.bind(window.ipc);
const send = (k) => post('hk:TOKEN:' + k);
window.addEventListener('keydown', e => {
  if (!e.isTrusted || !e.ctrlKey || e.altKey) return;
  const k = e.key.toLowerCase();
  if (k === 'f' && !e.shiftKey) {
    e.preventDefault();
    if (window.__rbFind) window.__rbFind();
    return;
  }
  let a = null;
  if (k === 't') a = e.shiftKey ? 'reopen' : 'new';
  else if (k === 'tab') a = e.shiftKey ? 'prev' : 'next';
  else if (k === 'f' && e.shiftKey) a = 'zen';
  else if (k === 'e' && e.shiftKey) a = 'reader';
  else if (k === 'b' && e.shiftKey) a = 'sidebar';
  else if (k === '=' || k === '+') a = 'zoomin';
  else if (k === '-') a = 'zoomout';
  else if (k === '0') a = 'zoomreset';
  else a = { w: 'close', l: 'focus', r: 'reload', k: 'palette', d: 'bookmark', j: 'dlpanel', ',': 'settings', '\\': 'split' }[k];
  if (a) { e.preventDefault(); send(a); }
}, true);
window.addEventListener('wheel', e => {
  if (!e.isTrusted || !e.ctrlKey) return;
  e.preventDefault();
  send(e.deltaY < 0 ? 'zoomin' : 'zoomout');
}, { passive: false, capture: true });
// tells the browser which pane (split view) the user is working in
(() => {
  let last = 0;
  const ping = () => { const t = Date.now(); if (t - last > 400) { last = t; send('pane'); } };
  window.addEventListener('focus', ping);
  window.addEventListener('mousedown', ping, true);
})();
})();
"#;

// Right mouse button drag: left = back, right = forward, up = top, down = bottom.
const GESTURES_JS: &str = r##"
(() => {
  if (window.__rbGestures === false) return;
  let down = false, sx = 0, sy = 0, moved = false, suppress = false;
  window.addEventListener('mousedown', e => {
    if (e.button === 2) { down = true; sx = e.clientX; sy = e.clientY; moved = false; }
  }, true);
  window.addEventListener('mousemove', e => {
    if (down && Math.abs(e.clientX - sx) + Math.abs(e.clientY - sy) > 12) moved = true;
  }, true);
  window.addEventListener('mouseup', e => {
    if (e.button !== 2 || !down) return;
    down = false;
    const dx = e.clientX - sx, dy = e.clientY - sy;
    if (moved && Math.abs(dx) > 80 && Math.abs(dx) > Math.abs(dy) * 2) {
      suppress = true;
      if (dx < 0) history.back(); else history.forward();
    } else if (moved && Math.abs(dy) > 80 && Math.abs(dy) > Math.abs(dx) * 2) {
      suppress = true;
      window.scrollTo({ top: dy < 0 ? 0 : document.documentElement.scrollHeight, behavior: 'smooth' });
    }
  }, true);
  window.addEventListener('contextmenu', e => {
    if (suppress) { e.preventDefault(); suppress = false; }
  }, true);
})();
"##;

// Lightweight ad blocker: hides common ad containers and drops known ad scripts/frames.
// It cannot block network requests (wry does not expose that).
const ADBLOCK_JS: &str = r##"
(() => {
  if (!window.__rbAdblock) return;
  const host = location.hostname.replace(/^www\./, '');
  if ((window.__rbAdblockOff || []).includes(host)) return;

  const BAD = [
    'doubleclick.net', 'googlesyndication.com', 'googleadservices.com', 'adservice.google.com',
    'googletagservices.com', 'google-analytics.com', 'adnxs.com', 'adsrvr.org',
    'taboola.com', 'outbrain.com', 'criteo.com', 'criteo.net', 'pubmatic.com', 'rubiconproject.com', 'openx.net',
    'casalemedia.com', 'moatads.com', 'amazon-adsystem.com', 'scorecardresearch.com', 'quantserve.com',
    'adform.net', 'smartadserver.com', '33across.com', 'advertising.com', 'yieldmo.com', 'teads.tv', 'mgid.com',
    'revcontent.com', 'zedo.com', 'popads.net', 'propellerads.com', 'adcolony.com', 'applovin.com', 'mopub.com',
    'inmobi.com', 'bidswitch.net', 'lijit.com', 'sharethrough.com', 'triplelift.com', 'ads-twitter.com',
    'bat.bing.com', 'clarity.ms', 'hotjar.com', 'mixpanel.com', 'segment.io', 'adroll.com', 'bluekai.com',
    'demdex.net', 'everesttech.net', 'serving-sys.com', 'tapad.com', 'rlcdn.com', 'contextweb.com',
    'an.yandex.ru', 'yabs.yandex.ru', 'awaps.yandex.net', 'adfox.yandex.ru', 'mc.yandex.ru', 'yandexadexchange.net',
    'adfox.ru', 'adriver.ru', 'tns-counter.ru', 'ad.mail.ru', 'top-fwz1.mail.ru', 'mediametrics.ru',
    'exoclick.com', 'juicyads.com', 'trafficjunky.net', 'adsterra.com', 'hilltopads.net', 'onclickads.net'
  ];
  const isBad = u => {
    try {
      const h = new URL(u, location.href).hostname;
      return BAD.some(d => h === d || h.endsWith('.' + d));
    } catch (e) { return false; }
  };

  // ---- counter, reported to the browser (shown on the extensions button) ----
  let n = 0, timer = 0;
  const hit = () => {
    n++;
    clearTimeout(timer);
    timer = setTimeout(() => { try { window.ipc.postMessage('adb:' + n); } catch (e) {} }, 500);
  };

  // ---- 1. network calls made from scripts ----
  if (window.fetch) {
    const f = window.fetch;
    window.fetch = function (input) {
      const u = typeof input === 'string' ? input : (input && input.url);
      if (u && isBad(u)) { hit(); return Promise.reject(new TypeError('blocked')); }
      return f.apply(this, arguments);
    };
  }
  const xo = XMLHttpRequest.prototype.open, xs = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function (m, u) {
    if (u && isBad(String(u))) { this.__rbBlocked = true; hit(); }
    return xo.apply(this, arguments);
  };
  XMLHttpRequest.prototype.send = function () {
    if (this.__rbBlocked) { setTimeout(() => this.dispatchEvent(new Event('error')), 0); return; }
    return xs.apply(this, arguments);
  };
  if (navigator.sendBeacon) {
    const sb = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = (u, d) => { if (isBad(String(u))) { hit(); return false; } return sb(u, d); };
  }

  // ---- 2. scripts, frames and images created by the page ----
  for (const C of [HTMLScriptElement, HTMLIFrameElement, HTMLImageElement]) {
    const d = Object.getOwnPropertyDescriptor(C.prototype, 'src');
    if (!d || !d.set) continue;
    Object.defineProperty(C.prototype, 'src', {
      configurable: true, enumerable: d.enumerable, get: d.get,
      set(v) { if (isBad(String(v))) { hit(); return; } d.set.call(this, v); }
    });
  }
  const sa = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function (k, v) {
    if (k === 'src' && /^(SCRIPT|IFRAME|IMG)$/.test(this.tagName) && isBad(String(v))) { hit(); return; }
    return sa.apply(this, arguments);
  };
  new MutationObserver(list => {
    for (const m of list) for (const node of m.addedNodes) {
      if ((node.tagName === 'SCRIPT' || node.tagName === 'IFRAME' || node.tagName === 'IMG') && node.src && isBad(node.src)) {
        node.remove(); hit();
      }
    }
  }).observe(document, { childList: true, subtree: true });

  // ---- 3. cosmetic filters ----
  const css = [
    'ins.adsbygoogle', '[id^="google_ads"]', '[id^="div-gpt-ad"]', '[data-ad-slot]', '[data-google-query-id]',
    '[class*="adsbygoogle"]', 'iframe[src*="doubleclick"]', 'iframe[src*="googlesyndication"]', 'iframe[src*="adservice"]',
    '.ad-banner', '.adsbox', '.ad-container', '.ad-slot', '.advertisement', '#ad-wrapper', '.sponsored-ad',
    '[aria-label="Advertisement"]', '[aria-label="Реклама"]', '[id^="yandex_rtb"]', '[id^="adfox"]', '.adfox-banner'
  ];
  const addStyle = text => {
    const st = document.createElement('style');
    st.textContent = text;
    const put = () => { const p = document.head || document.documentElement; if (p) { p.appendChild(st); return true; } return false; };
    if (!put()) { const mo = new MutationObserver(() => { if (put()) mo.disconnect(); }); mo.observe(document, { childList: true }); }
  };
  addStyle(css.join(',') + '{display:none!important}');

  // ---- 4. YouTube: skip video ads, hide ad slots ----
  if (/(^|\.)youtube\.com$/.test(location.hostname)) {
    addStyle('#player-ads,#masthead-ad,ytd-ad-slot-renderer,ytd-display-ad-renderer,ytd-promoted-sparkles-web-renderer,' +
             'ytd-in-feed-ad-layout-renderer,ytd-banner-promo-renderer,.ytp-ad-overlay-container,.ytp-ad-text-overlay{display:none!important}');
    setInterval(() => {
      const p = document.querySelector('.html5-video-player.ad-showing');
      if (!p) return;
      const skip = p.querySelector('.ytp-ad-skip-button, .ytp-ad-skip-button-modern, .ytp-skip-ad-button');
      if (skip) skip.click();
      const v = p.querySelector('video');
      if (v && isFinite(v.duration) && v.duration > 0) {
        v.muted = true; v.currentTime = v.duration;
        if (!p.__rbCounted) { p.__rbCounted = true; hit(); }
      }
    }, 400);
  }
})();
"##;

// Reader mode: shows the main text of the page on a clean overlay. Run again or press Esc to close.
const READER_JS: &str = r##"
(() => {
  const old = document.getElementById('__rb_reader');
  if (old) { old.remove(); return; }
  const root = document.querySelector('article') || document.querySelector('main') || document.body;
  const clone = root.cloneNode(true);
  clone.querySelectorAll('script,style,nav,aside,footer,form,iframe,noscript,button,svg,header').forEach(n => n.remove());
  clone.querySelectorAll('*').forEach(e => { e.removeAttribute('style'); e.removeAttribute('class'); });
  clone.querySelectorAll('img,video').forEach(e => { e.style.maxWidth = '100%'; e.style.height = 'auto'; });
  const dark = window.matchMedia('(prefers-color-scheme: dark)').matches;
  const box = document.createElement('div');
  box.id = '__rb_reader';
  box.style.cssText = 'position:fixed;inset:0;z-index:2147483647;overflow:auto;background:' +
    (dark ? '#131316;color:#d9d9df' : '#fbfbfd;color:#1c1c22');
  const inner = document.createElement('div');
  inner.style.cssText = 'max-width:720px;margin:0 auto;padding:56px 24px 120px;font:19px/1.75 Georgia,serif;';
  const h = document.createElement('h1');
  h.textContent = document.title;
  h.style.cssText = 'font:700 34px/1.25 system-ui,sans-serif;margin:0 0 28px;';
  inner.append(h, clone);
  box.append(inner);
  document.documentElement.append(box);
  const esc = e => {
    if (e.key === 'Escape') { box.remove(); window.removeEventListener('keydown', esc, true); }
  };
  window.addEventListener('keydown', esc, true);
})();
"##;

// (id, label) shown in the command palette
const COMMANDS: &[(&str, &str)] = &[
    ("new", "Новая вкладка"),
    ("reopen", "Вернуть закрытую вкладку"),
    ("bookmark", "Добавить или убрать закладку"),
    ("settings", "Открыть настройки"),
    ("downloads", "Открыть папку загрузок"),
    ("checkupdate", "Проверить обновления"),
    ("homestart", "Домашняя страница: стартовая"),
    ("homecurrent", "Сделать эту страницу домашней"),
    ("clearhistory", "Очистить историю"),
    ("sidebar", "Боковая панель: показать или скрыть"),
    ("split", "Разделить экран (Ctrl+\\)"),
    ("collections", "Коллекции"),
    ("apps", "Приложения боковой панели"),
    ("extensions", "Расширения"),
    ("restart", "Перезапустить Oxide"),
    ("sleepnow", "Освободить память (усыпить вкладки)"),
    ("find", "Найти на странице (Ctrl+F)"),
    ("dlpanel", "Загрузки (Ctrl+J)"),
    ("zoomreset", "Масштаб: сбросить (Ctrl+0)"),
    ("shot", "Снимок всей страницы"),
    ("private", "Приватное окно"),
    ("translate", "Перевести страницу на русский"),
    ("import", "Импорт закладок из Chrome и Edge"),
    ("vtabs", "Вертикальные вкладки: показать или скрыть"),
    ("ai", "ИИ-помощник"),
    ("wipe", "Очистить следы: история, cookie, кэш"),
    ("reader", "Режим чтения"),
    ("zen", "Режим фокуса (Ctrl+Shift+F)"),
    ("adblock", "Блокировка рекламы: вкл или выкл"),
    ("engine:duckduckgo", "Поисковик: DuckDuckGo"),
    ("engine:google", "Поисковик: Google"),
    ("theme:auto", "Тема: как в Windows"),
    ("theme:dark", "Тема: тёмная"),
    ("theme:light", "Тема: светлая"),
    ("accent:violet", "Акцент: фиолетовый"),
    ("accent:blue", "Акцент: синий"),
    ("accent:pink", "Акцент: розовый"),
    ("accent:green", "Акцент: зелёный"),
    ("accent:orange", "Акцент: оранжевый"),
];

enum UserEvent {
    Chrome(String),
    Palette(String),
    Settings(String),
    Key(String),
    Title(usize, String),
    Url(usize, String),
    Loading(usize, bool),
    Toast(String),
    ToastExpire(u64),
    UpdateAvailable(String),
    UpdateInfo(String, bool),
    UpdateFailed(String),
    UpdateReady(String),
    Restart,
    ExtDone(Result<String, String>),
    /// «Добавить в Oxide» was pressed on a Chrome Web Store page.
    StoreInstall(String),
    DlProgress,
    Ai(String),
    AiPage(serde_json::Value, String),
    AiReply(String),
    Wallpaper(usize, String),
    Sugg(String),
    Downloads(String),
    DlStart(String, String),
    WarpDone(Result<(), String>),
    BypassState(&'static str),
    /// Playback state of a tab: id, state ('1' playing, '0' paused, 'x' ended), title.
    Media(usize, char, String),
    DlDone(String, Option<String>, bool),
    Extensions(String),
    AdCount(usize, u32),
    /// A request was cancelled by the network filter of this tab.
    NetBlocked(usize),
    Tick,
    SleepVerdict(usize, bool),
    MemInfo(String),
    Side(String),
    Apps(String),
    Collections(String),
    PaneFocus(usize),
}

struct Tab {
    id: usize,
    /// None until the tab is first selected (lazy loading saves memory).
    view: Option<WebView>,
    title: String,
    url: String,
    loading: bool,
    /// True while the page view is dropped to save memory; it is rebuilt when the tab is selected.
    asleep: bool,
    /// Ads blocked on the current page (reported by the page script).
    blocked: u32,
    /// Requests cancelled by the network filter on the current page.
    net_blocked: u32,
    last_active: Instant,
}

impl Tab {
    fn show(&self, on: bool) {
        if let Some(v) = &self.view {
            let _ = v.set_visible(on);
        }
    }

    fn display_title(&self) -> String {
        if self.url == SETTINGS_URL {
            return "Настройки".to_string();
        }
        if !self.title.is_empty() {
            self.title.clone()
        } else if self.url == START_URL {
            "Новая вкладка".to_string()
        } else {
            self.url.clone()
        }
    }

    fn eval(&self, js: &str) {
        if let Some(v) = &self.view {
            let _ = v.evaluate_script(js);
        }
    }
}

// ---------- helpers ----------

/// WebView2 start-up arguments; they must be identical for every webview of the process.
static BROWSER_ARGS: OnceLock<String> = OnceLock::new();

fn new_builder<'a>() -> WebViewBuilder<'a> {
    let b = WebViewBuilder::new();
    #[cfg(windows)]
    {
        let args = BROWSER_ARGS
            .get()
            .map(|s| s.as_str())
            .unwrap_or("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection");
        let b = b.with_additional_browser_args(args);
        #[cfg(feature = "chrome-ext")]
        let b = b.with_browser_extensions_enabled(true);
        return b;
    }
    #[cfg(not(windows))]
    b
}

/// Colour of the window frame, so no white edge shows around the content.
fn win_color(theme: &str, system: tao::window::Theme) -> (u8, u8, u8, u8) {
    let light = match theme {
        "light" => true,
        "dark" => false,
        _ => matches!(system, tao::window::Theme::Light),
    };
    if light {
        (232, 232, 237, 255)
    } else {
        (12, 12, 15, 255)
    }
}

/// Starts a fresh copy of the app after a short pause (so the old WebView2 processes can close).
fn relaunch() {
    if let Ok(exe) = std::env::current_exe() {
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("cmd")
                .raw_arg(format!("/C ping -n 3 127.0.0.1 >nul & start \"\" \"{}\"", exe.display()))
                .creation_flags(0x0800_0000)
                .spawn();
        }
        #[cfg(not(windows))]
        {
            let _ = std::process::Command::new(exe).spawn();
        }
    }
}

fn default_apps() -> Vec<Value> {
    vec![
        json!({ "id": "youtube", "name": "YouTube", "url": "https://m.youtube.com", "color": "#ff3b30", "mobile": true }),
        json!({ "id": "telegram", "name": "Telegram", "url": "https://web.telegram.org/k/", "color": "#2aabee", "mobile": false }),
        json!({ "id": "discord", "name": "Discord", "url": "https://discord.com/app", "color": "#5865f2", "mobile": false }),
    ]
}

/// A web app shown in the side panel (not a tab).
fn open_panel(
    window: &Window,
    proxy: &EventLoopProxy<UserEvent>,
    url: &str,
    bounds: Rect,
    mobile: bool,
    preamble: &str,
) -> wry::Result<WebView> {
    let p = proxy.clone();
    let hk = hotkeys();
    let script = format!("{preamble}\n{hk}\n{ADBLOCK_JS}");
    let mut b = new_builder()
        .with_bounds(bounds)
        .with_background_color(BG)
        .with_initialization_script(&script)
        .with_ipc_handler(move |req| {
            if let Some(k) = hotkey(req.body()) {
                if hotkey_ok(k) {
                    let _ = p.send_event(UserEvent::Key(k.to_string()));
                }
            }
        })
        .with_url(url);
    if mobile {
        b = b.with_user_agent(MOBILE_UA);
    }
    b.build_as_child(window)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        position: LogicalPosition::new(x, y).into(),
        size: WSize::new(w, h).into(),
    }
}

fn urlenc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{:02X}", b)),
        }
    }
    o
}

fn search_url(engine: &str, q: &str) -> String {
    let base = match engine {
        "google" => "https://www.google.com/search?q=",
        _ => "https://duckduckgo.com/?q=",
    };
    format!("{base}{}", urlenc(q))
}

fn normalize(input: &str, engine: &str) -> String {
    let s = input.trim();
    if s.contains("://") {
        s.to_string()
    } else if (s.contains('.') && !s.contains(' ')) || s.starts_with("localhost") {
        format!("https://{s}")
    } else {
        search_url(engine, s)
    }
}

fn accent_hex(name: &str) -> Option<&'static str> {
    Some(match name {
        "violet" => "#8b7cf6",
        "blue" => "#4f9cf9",
        "pink" => "#f472b6",
        "green" => "#34d399",
        "orange" => "#fb923c",
        _ => return None,
    })
}

fn downloads_dir() -> PathBuf {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(|p| PathBuf::from(p).join("Downloads"))
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn hotkey_ok(k: &str) -> bool {
    matches!(
        k,
        "new" | "close" | "focus" | "reload" | "next" | "prev" | "palette" | "bookmark" | "settings"
            | "reopen" | "zen" | "reader" | "dlpanel" | "zoomin" | "zoomout" | "zoomreset" | "sidebar" | "split"
    )
}

fn cursor_for(dir: Option<ResizeDirection>) -> CursorIcon {
    match dir {
        Some(ResizeDirection::North) | Some(ResizeDirection::South) => CursorIcon::NsResize,
        Some(ResizeDirection::East) | Some(ResizeDirection::West) => CursorIcon::EwResize,
        Some(ResizeDirection::NorthWest) | Some(ResizeDirection::SouthEast) => CursorIcon::NwseResize,
        Some(ResizeDirection::NorthEast) | Some(ResizeDirection::SouthWest) => CursorIcon::NeswResize,
        None => CursorIcon::Default,
    }
}

/// The string sites see for each choice in the settings; `None` keeps the engine's own.
fn user_agent(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "chrome" => "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
        "firefox" => "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:143.0) Gecko/20100101 Firefox/143.0",
        "safari" => "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15",
        "android" => "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
        "iphone" => "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
        _ => return None,
    })
}

fn open_tab(
    window: &Window,
    proxy: &EventLoopProxy<UserEvent>,
    id: usize,
    url: &str,
    bounds: Rect,
    preamble: &str,
    ua: Option<&str>,
) -> wry::Result<WebView> {
    let (p1, p2, p3, p4, p5, p6) = (
        proxy.clone(),
        proxy.clone(),
        proxy.clone(),
        proxy.clone(),
        proxy.clone(),
        proxy.clone(),
    );
    let hk = hotkeys();
    let script = format!("{preamble}\n{hk}\n{GESTURES_JS}\n{ADBLOCK_JS}\n{FIND_JS}\n{PIP_JS}\n{}", include_str!("../ui/media.js"));
    // Without extension support the button would install something that never runs.
    let script = if cfg!(feature = "chrome-ext") {
        format!("{script}\n{}", include_str!("../ui/store.js"))
    } else {
        script
    };
    let mut base = new_builder();
    if let Some(ua) = ua {
        base = base.with_user_agent(ua);
    }
    let builder = base
        .with_bounds(bounds)
        .with_background_color(BG)
        .with_initialization_script(&script)
        // Web pages can call ipc too, so accept only a fixed set of hotkey actions.
        .with_ipc_handler(move |req| {
            let body = req.body();
            if let Some(k) = hotkey(body) {
                if k == "pane" {
                    let _ = p1.send_event(UserEvent::PaneFocus(id));
                } else if hotkey_ok(k) {
                    let _ = p1.send_event(UserEvent::Key(k.to_string()));
                }
            } else if let Some(n) = body.strip_prefix("adb:").and_then(|v| v.parse::<u32>().ok()) {
                let _ = p1.send_event(UserEvent::AdCount(id, n.min(99_999)));
            } else if let Some(m) = body.strip_prefix("med:") {
                if let Some((state, title)) = m.split_once(':') {
                    let title = title.chars().take(120).collect();
                    let _ = p1.send_event(UserEvent::Media(id, state.chars().next().unwrap_or('x'), title));
                }
            } else if let Some(w) = body.strip_prefix("wall:") {
                if w.is_empty() || w.starts_with("data:image/jpeg;base64,") && w.len() < 3_000_000 {
                    let _ = p1.send_event(UserEvent::Wallpaper(id, w.to_string()));
                }
            } else if let Some(ext) = body.strip_prefix("store:") {
                // Only the store itself may ask for an installation, and only by extension ID.
                let from_store = req.uri().scheme_str() == Some("https")
                    && req.uri().host() == Some("chromewebstore.google.com");
                if from_store && ext.len() == 32 && ext.bytes().all(|c| (b'a'..=b'p').contains(&c)) {
                    let _ = p1.send_event(UserEvent::StoreInstall(ext.to_string()));
                }
            }
        })
        .with_navigation_handler(move |u| {
            // with_html pages navigate to data:/about: addresses, keep the tab address as is.
            if !(u.starts_with("data:") || u.starts_with("about:")) {
                let _ = p2.send_event(UserEvent::Url(id, u));
            }
            true
        })
        .with_document_title_changed_handler(move |t| {
            let _ = p3.send_event(UserEvent::Title(id, t));
        })
        .with_on_page_load_handler(move |ev, _| {
            let _ = p4.send_event(UserEvent::Loading(id, matches!(ev, PageLoadEvent::Started)));
        })
        .with_download_started_handler(move |url, path| {
            let _ = p5.send_event(UserEvent::DlStart(url, path.to_string_lossy().to_string()));
            true
        })
        .with_download_completed_handler(move |url, path, ok| {
            let _ = p6.send_event(UserEvent::DlDone(
                url,
                path.map(|p| p.to_string_lossy().to_string()),
                ok,
            ));
        });
    let builder = if url == START_URL {
        builder.with_html(ui_html(START_HTML))
    } else {
        builder.with_url(url)
    };
    builder.build_as_child(window)
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// @font-face rules with Inter embedded as data URLs (built once).
fn font_css() -> &'static str {
    static CSS: OnceLock<String> = OnceLock::new();
    CSS.get_or_init(|| {
        let mut css = String::new();
        for (weight, data) in [(400, INTER_400), (500, INTER_500), (600, INTER_600)] {
            css.push_str(&format!(
                "@font-face{{font-family:'Inter';font-weight:{weight};font-display:block;\
                 src:url(data:font/woff;base64,{}) format('woff');}}",
                base64(data)
            ));
        }
        css
    })
}

/// Our own UI pages get the embedded font injected at the /*OXIDE_FONT*/ marker.
fn ui_html(html: &str) -> String {
    html.replace("/*OXIDE_FONT*/", font_css())
}

/// Approximate RAM used by Oxide and its WebView2 processes, in MB.
fn memory_mb() -> Option<u64> {
    #[cfg(windows)]
    {
        let script = format!(
            "$p = Get-CimInstance Win32_Process | Where-Object {{ $_.ProcessId -eq {} -or ($_.Name -eq 'msedgewebview2.exe' -and $_.CommandLine -like '*oxide*') }}; \
             [math]::Round((($p | Measure-Object WorkingSetSize -Sum).Sum) / 1MB)",
            std::process::id()
        );
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn host_of(url: &str) -> String {
    url.split("://")
        .nth(1)
        .and_then(|r| r.split(['/', '?', '#']).next())
        .map(|h| h.trim_start_matches("www.").to_string())
        .unwrap_or_default()
}

fn reveal_in_folder(path: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{path}\""))
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

fn open_path(path: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!("\"{path}\""))
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

/// True when the point lies on one of the connected monitors (guards against restoring off-screen).
fn on_screen(el: &tao::event_loop::EventLoopWindowTarget<UserEvent>, x: f64, y: f64) -> bool {
    el.available_monitors().any(|m| {
        let p = m.position();
        let sz = m.size();
        let (px, py) = (p.x as f64, p.y as f64);
        x + 80.0 >= px
            && x + 80.0 <= px + sz.width as f64
            && y >= py - 10.0
            && y <= py + sz.height as f64 - 80.0
    })
}

struct DlItem {
    id: usize,
    name: String,
    path: String,
    url: String,
    done: bool,
    ok: bool,
}

// ---------- app state ----------

struct App {
    window: Window,
    proxy: EventLoopProxy<UserEvent>,
    chrome: WebView,
    palette: Option<WebView>,
    toast_view: RefCell<Option<WebView>>,
    toast_gen: Cell<u64>,
    sugg: Option<WebView>,
    sugg_items: Vec<Value>,
    sugg_sel: usize,
    sugg_query: String,
    downloads: Option<WebView>,
    downloads_closed_at: Option<Instant>,
    dl_items: Vec<DlItem>,
    dl_next: usize,
    /// The tab shown in the island as playing or paused.
    media: Option<usize>,
    extensions: Option<WebView>,
    extensions_closed_at: Option<Instant>,
    adblock_off: Vec<String>,
    sleep_minutes: u32,
    /// A WARP connection attempt is running.
    warp_busy: bool,
    pending_refresh: bool,
    mem_text: String,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    closed: Vec<String>,
    accent: String,
    engine: String,
    home: String,
    theme: String,
    adblock: bool,
    gestures: bool,
    restore: bool,
    autoupdate: bool,
    zen: bool,
    update_version: Option<String>,
    update_status: String,
    update_ready: Option<String>,
    restart_after: bool,
    installing: bool,
    autoinstall: bool,
    bypass_mode: String,
    bypass_proxy: String,
    bypass_hosts: String,
    bypass_dirty: bool,
    ext_off: Vec<String>,
    ext_restart: bool,
    ext_busy: bool,
    ext_synced: bool,
    side: Option<WebView>,
    side_on: bool,
    apps: Vec<Value>,
    app_views: HashMap<String, WebView>,
    app_open: Option<String>,
    apps_panel: Option<WebView>,
    apps_closed_at: Option<Instant>,
    collections: Vec<Value>,
    col_panel: Option<WebView>,
    col_closed_at: Option<Instant>,
    split: Option<(usize, usize)>,
    db: Db,
}

impl App {
    // ----- geometry -----

    fn size(&self) -> (f64, f64) {
        let s = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        (s.width, s.height)
    }

    fn border(&self) -> f64 {
        if self.window.is_maximized() {
            0.0
        } else {
            BORDER
        }
    }

    fn chrome_h(&self) -> f64 {
        if self.zen {
            0.0
        } else {
            CHROME_H
        }
    }

    fn strip_w(&self) -> f64 {
        if self.side_on && !self.zen {
            STRIP_W
        } else {
            0.0
        }
    }

    fn panel_w(&self) -> f64 {
        if self.app_open.is_some() && self.side_on && !self.zen {
            let (w, _) = self.size();
            PANEL_W.min(w * 0.5)
        } else {
            0.0
        }
    }

    /// Left edge of the page area: after the app strip and the opened app panel.
    fn ai_rect(&self) -> Rect {
        let (w, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        rect(w - b - ai::width(), b + ch, ai::width(), (h - 2.0 * b - ch).max(0.0))
    }

    fn ai_send(&self, m: serde_json::Value, page: String) {
        let p = self.proxy.clone();
        ai::handle(m, page, &self.db, move |out| {
            let _ = p.send_event(UserEvent::AiReply(out));
        });
    }

    fn ai_request(&mut self, body: &str) {
        let Ok(m) = serde_json::from_str::<serde_json::Value>(body) else { return };
        if m["a"] == "open" {
            let url = if m["url"] == "ollama" { "https://ollama.com/download" } else { "https://lmstudio.ai/download" };
            self.new_tab(url);
            self.sync();
        } else if m["a"] == "link" {
            let url = m["url"].as_str().unwrap_or_default().to_string();
            if url.starts_with("http") {
                self.new_tab(&url);
                self.sync();
            }
        } else if m["page"] == true {
            // Page text is read only when the user presses a page button.
            let p = self.proxy.clone();
            let tab = self.active_tab().filter(|t| t.url.starts_with("http"));
            match tab.and_then(|t| t.view.as_ref()) {
                Some(v) => {
                    let _ = v.evaluate_script_with_callback("document.body.innerText", move |text| {
                        let text = serde_json::from_str::<String>(&text).unwrap_or_default();
                        let _ = p.send_event(UserEvent::AiPage(m.clone(), text));
                    });
                }
                None => ai::reply(&serde_json::json!({ "t": "error", "text": "Нет открытой веб-страницы", "seq": m["seq"] }).to_string()),
            }
        } else {
            self.ai_send(m, String::new());
        }
    }

    fn vtabs_rect(&self) -> Rect {
        let (_, h) = self.size();
        let (b, ch, w) = (self.border(), self.chrome_h(), vtabs::width());
        rect(self.content_x() - w, b + ch, w, (h - 2.0 * b - ch).max(0.0))
    }

    fn content_x(&self) -> f64 {
        self.border() + self.strip_w() + self.panel_w() + vtabs::width()
    }

    /// Page area of one tab: half of the window in split view, otherwise all of it.
    fn rect_for_tab(&self, id: usize) -> Rect {
        if let Some((l, r)) = self.split {
            let (w, h) = self.size();
            let (b, ch) = (self.border(), self.chrome_h());
            let x = self.content_x();
            let total = (w - b - x).max(0.0);
            let half = ((total - 4.0) / 2.0).max(0.0);
            let (y, hh) = (b + ch, (h - 2.0 * b - ch).max(0.0));
            if id == l {
                return rect(x, y, half, hh);
            }
            if id == r {
                return rect(x + half + 4.0, y, half, hh);
            }
        }
        self.content_rect()
    }

    fn relayout(&self) {
        let (w, _) = self.size();
        let b = self.border();
        let _ = self.chrome.set_bounds(rect(b, b, (w - 2.0 * b).max(0.0), CHROME_H));
        vtabs::set_bounds(self.vtabs_rect());
        ai::set_bounds(self.ai_rect());
        for t in &self.tabs {
            if let Some(v) = &t.view {
                let _ = v.set_bounds(self.rect_for_tab(t.id));
            }
        }
        if let Some(s) = &self.side {
            let _ = s.set_bounds(self.side_rect());
            let _ = s.set_visible(self.side_on && !self.zen);
        }
        for (id, v) in &self.app_views {
            let _ = v.set_bounds(self.app_panel_rect());
            let shown = self.app_open.as_deref() == Some(id.as_str()) && self.side_on && !self.zen;
            let _ = v.set_visible(shown);
        }
        if let Some(p) = &self.apps_panel {
            let _ = p.set_bounds(self.apps_rect());
        }
        if let Some(p) = &self.col_panel {
            let _ = p.set_bounds(self.col_rect());
        }
        if let Some(p) = &self.palette {
            let _ = p.set_bounds(self.palette_rect());
        }
        if let Some(p) = &self.downloads {
            let _ = p.set_bounds(self.downloads_rect());
        }
        if let Some(p) = &self.extensions {
            let _ = p.set_bounds(self.extensions_rect());
        }
        if let Some(p) = self.toast_view.borrow().as_ref() {
            let _ = p.set_bounds(self.toast_rect());
        }
        let _ = self
            .chrome
            .evaluate_script(&format!("setMaximized({})", self.window.is_maximized()));
    }

    /// Which window edge (if any) the cursor is over; the frame around the content is the grab zone.
    fn edge_at(&self, p: PhysicalPosition<f64>) -> Option<ResizeDirection> {
        if self.window.is_maximized() {
            return None;
        }
        let s = self.window.inner_size();
        let m = (BORDER * self.window.scale_factor()).max(4.0) + 2.0;
        let (w, h) = (s.width as f64, s.height as f64);
        let (left, right, top, bottom) = (p.x < m, p.x >= w - m, p.y < m, p.y >= h - m);
        match (left, right, top, bottom) {
            (true, _, true, _) => Some(ResizeDirection::NorthWest),
            (_, true, true, _) => Some(ResizeDirection::NorthEast),
            (true, _, _, true) => Some(ResizeDirection::SouthWest),
            (_, true, _, true) => Some(ResizeDirection::SouthEast),
            (true, _, _, _) => Some(ResizeDirection::West),
            (_, true, _, _) => Some(ResizeDirection::East),
            (_, _, true, _) => Some(ResizeDirection::North),
            (_, _, _, true) => Some(ResizeDirection::South),
            _ => None,
        }
    }

    // ----- tabs -----

    fn tab_index(&self, id: usize) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    #[cfg(feature = "warp")]
    fn warp_off(&mut self) {
        warp::stop();
        self.db.set("warp", "0");
        if self.bypass_proxy == warp::PROXY {
            self.set_setting("bypassproxy", "");
        }
        self.push_settings();
    }

    fn on_settings_tab(&self) -> bool {
        self.active_tab().is_some_and(|t| t.url == SETTINGS_URL)
    }

    fn open_settings_tab(&mut self) {
        match self.tabs.iter().find(|t| t.url == SETTINGS_URL).map(|t| t.id) {
            Some(id) => self.select(id),
            None => self.new_tab(SETTINGS_URL),
        }
        self.sync();
    }

    /// Keeps the small video window in step with the active tab.
    fn overlays(&mut self) {
        let Some(id) = extras_mini() else { return };
        let bounds = match self.tab_index(id) {
            Some(i) if id != self.active => {
                let (w, _) = self.size();
                if let Some(v) = &self.tabs[i].view {
                    let _ = v.set_visible(true);
                    let _ = v.set_bounds(rect(((w - 360.0) / 2.0).max(0.0), self.border() + self.chrome_h(), 360.0, 203.0));
                    raise(v);
                }
                return;
            }
            _ => self.rect_for_tab(id),
        };
        if let Some(t) = self.tab_index(id).map(|i| &self.tabs[i]) {
            t.eval(VIDEO_OFF);
            if let Some(v) = &t.view {
                let _ = v.set_bounds(bounds);
            }
        }
        MINI.set(None);
    }

    fn show_active(&self) {
        for t in &self.tabs {
            let in_split = self.split.map_or(false, |(l, r)| t.id == l || t.id == r);
            t.show(t.id == self.active || in_split);
        }
    }

    fn ensure_view(&mut self, id: usize) {
        let Some(i) = self.tab_index(id) else { return };
        if self.tabs[i].view.is_some() {
            return;
        }
        let bounds = self.rect_for_tab(id);
        if self.tabs[i].url == SETTINGS_URL {
            self.tabs[i].view = self.open_settings_view(bounds);
            self.tabs[i].asleep = false;
            self.tabs[i].last_active = Instant::now();
            if self.tabs[i].view.is_none() {
                self.toast("Не удалось открыть настройки");
            }
            return;
        }
        let url = self.tabs[i].url.clone();
        let start = if url == START_URL {
            json!({
                "search": search_url(&self.engine, ""),
                "sites": self.db.top_sites(12),
                "wall": self.db.get("wallpaper").unwrap_or_default(),
                "accent": accent_hex(&self.accent).unwrap_or("#8b7cf6"),
                "theme": self.theme,
            })
            .to_string()
        } else {
            "null".to_string()
        };
        let preamble = format!(
            "window.__rbAdblock={};window.__rbAdblockOff={};window.__rbGestures={};window.__rbStart={};",
            self.adblock,
            json!(self.adblock_off),
            self.gestures,
            start
        );
        let ua = self.db.get("ua").and_then(|k| user_agent(&k));
        if let Ok(v) = open_tab(&self.window, &self.proxy, id, &url, bounds, &preamble, ua) {
            // Settings changes rebuild the page views, so the values can be captured here.
            #[cfg(feature = "netblock")]
            {
                let p = self.proxy.clone();
                extras::watch_downloads(&v, move || {
                    let _ = p.send_event(UserEvent::DlProgress);
                });
                let _ = netblock::enable_passwords(&v);
                if self.adblock {
                    let p = self.proxy.clone();
                    let count = Box::new(move || {
                        let _ = p.send_event(UserEvent::NetBlocked(id));
                    });
                    let _ = netblock::attach(&v, self.adblock_off.clone(), count);
                }
            }
            self.tabs[i].view = Some(v);
            self.tabs[i].asleep = false;
            self.tabs[i].last_active = Instant::now();
            // The first page view loads the installed extensions into the engine profile.
            #[cfg(feature = "chrome-ext")]
            {
                if !self.ext_synced {
                    self.ext_synced = true;
                    if let Some(view) = &self.tabs[i].view {
                        if !private::is_safe() {
                            ext_host::sync(view, exts::enabled_paths(&self.ext_off));
                        }
                    }
                }
            }
        }
    }

    fn new_tab(&mut self, url: &str) {
        self.touch_active();
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            view: None,
            title: String::new(),
            url: url.to_string(),
            loading: false,
            asleep: false,
            blocked: 0,
            net_blocked: 0,
            last_active: Instant::now(),
        });
        self.active = id;
        self.ensure_view(id);
        self.show_active();
        self.apply_pending();
    }

    fn close_tab(&mut self, id: usize) {
        let Some(pos) = self.tab_index(id) else { return };
        let t = self.tabs.remove(pos);
        #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
        {
            preview::hide();
            preview::forget(id);
        }
        if self.split.map_or(false, |(l, r)| l == id || r == id) {
            self.split = None;
        }
        if t.url.starts_with("http") {
            self.closed.push(t.url.clone());
            if self.closed.len() > 20 {
                self.closed.remove(0);
            }
        }
        if self.tabs.is_empty() {
            let home = self.home.clone();
            self.new_tab(&home);
        } else if self.active == id {
            self.active = self.tabs[pos.min(self.tabs.len() - 1)].id;
            let a = self.active;
            self.ensure_view(a);
            self.show_active();
            self.apply_pending();
        }
    }

    fn select(&mut self, id: usize) {
        if self.tab_index(id).is_some() {
            self.touch_active();
            #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
            {
                preview::hide();
                let old = self.active;
                if let Some(v) = self.active_tab().and_then(|t| t.view.as_ref()).filter(|_| old != id) {
                    preview::capture(old, v);
                }
            }
            if let Some((l, r)) = self.split {
                if id != l && id != r {
                    // in split view the chosen tab replaces the tab of the active pane
                    self.split = Some(if self.active == r { (l, id) } else { (id, r) });
                }
            }
            self.active = id;
            self.ensure_view(id);
            self.show_active();
            self.relayout();
            self.apply_pending();
        }
    }

    fn cycle(&mut self, delta: isize) {
        let n = self.tabs.len();
        if n == 0 {
            return;
        }
        let Some(pos) = self.tab_index(self.active) else { return };
        let target = (pos as isize + delta).rem_euclid(n as isize) as usize;
        let id = self.tabs[target].id;
        self.select(id);
    }

    fn navigate_url(&mut self, url: &str) {
        let loaded = match self.active_tab().filter(|t| t.url != SETTINGS_URL).and_then(|t| t.view.as_ref()) {
            Some(v) => {
                let _ = v.load_url(url);
                true
            }
            None => false,
        };
        if !loaded {
            self.new_tab(url);
        }
    }

    fn navigate(&mut self, text: &str) {
        let url = normalize(text, &self.engine);
        self.navigate_url(&url);
    }

    // ----- UI sync -----

    fn sync(&self) {
        let list: Vec<Value> = self
            .tabs
            .iter()
            .map(|t| json!({ "id": t.id, "title": t.display_title(), "url": t.url, "loading": t.loading, "asleep": t.asleep, "pair": self.split.map_or(false, |(l, r)| t.id == l || t.id == r) }))
            .collect();
        vtabs::update(&json!(list), self.active);
        let _ = self
            .chrome
            .evaluate_script(&format!("setTabs({}, {})", json!(list), self.active));
        if let Some(t) = self.active_tab() {
            let shown = if t.url == START_URL { "" } else { t.url.as_str() };
            let _ = self.chrome.evaluate_script(&format!("setUrl({})", json!(shown)));
            let _ = self.chrome.evaluate_script(&format!("setLoading({})", t.loading));
            let _ = self
                .chrome
                .evaluate_script(&format!("setStarred({})", self.db.is_bookmarked(&t.url)));
            let _ = self.chrome.evaluate_script(&format!("setBlocked({})", t.blocked + t.net_blocked));
        }
        let gone = self.media.map_or(false, |id| {
            self.tab_index(id).map_or(true, |i| self.tabs[i].view.is_none())
        });
        if gone {
            let _ = self.chrome.evaluate_script("setMedia(null)");
        }
        let _ = self
            .chrome
            .evaluate_script(&format!("setUpdate({})", self.update_version.is_some() || self.update_ready.is_some()));
        let (pill, pill_v) = self.pill_state();
        let _ = self
            .chrome
            .evaluate_script(&format!("setUpdatePill('{pill}', {})", json!(pill_v)));
        let _ = self
            .chrome
            .evaluate_script(&format!("setDownloads({}, {})", self.dl_items.len(), self.dl_active()));
    }

    fn eval_all_ui(&self, js: &str) {
        let _ = self.chrome.evaluate_script(js);
        if let Some(p) = &self.palette {
            let _ = p.evaluate_script(js);
        }
        if let Some(p) = self.settings_view() {
            let _ = p.evaluate_script(js);
        }
        if let Some(p) = &self.downloads {
            let _ = p.evaluate_script(js);
        }
        if let Some(p) = &self.extensions {
            let _ = p.evaluate_script(js);
        }
        if let Some(p) = &self.side {
            let _ = p.evaluate_script(js);
        }
        if let Some(p) = &self.apps_panel {
            let _ = p.evaluate_script(js);
        }
        if let Some(p) = &self.col_panel {
            let _ = p.evaluate_script(js);
        }
    }

    fn apply_accent(&self) {
        if let Some(hex) = accent_hex(&self.accent) {
            self.eval_all_ui(&format!("setAccent('{hex}')"));
        }
    }

    fn apply_theme(&self) {
        self.eval_all_ui(&format!("setTheme('{}')", self.theme));
        self.window
            .set_background_color(Some(win_color(&self.theme, self.window.theme())));
    }

    fn apply_look(&self) {
        self.apply_accent();
        self.apply_theme();
    }

    fn save_session(&self) {
        let urls: Vec<String> = self.tabs.iter().map(|t| t.url.clone()).collect();
        let idx = self.tab_index(self.active).unwrap_or(0);
        self.db.save_session(&urls, idx);
    }

    // ----- toast -----

    #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
    fn round_popups(&self) {
        let toast = self.toast_view.borrow();
        [&self.palette, &self.sugg, &self.downloads, &self.extensions, &self.apps_panel, &self.col_panel, &*toast]
            .into_iter()
            .flatten()
            .for_each(extras::round);
    }

    fn toast(&self, msg: &str) {
        let gen = self.toast_gen.get() + 1;
        self.toast_gen.set(gen);

        let exists = self.toast_view.borrow().is_some();
        if exists {
            if let Some(v) = self.toast_view.borrow().as_ref() {
                let _ = v.evaluate_script(&format!("show({})", json!(msg)));
            }
        } else {
            let look = json!({
                "msg": msg,
                "theme": self.theme,
                "accent": accent_hex(&self.accent).unwrap_or("#8b7cf6"),
            });
            // Created on demand so it is always on top of the page views.
            let view = new_builder()
                .with_bounds(self.toast_rect())
                .with_background_color(BG)
                .with_focused(false)
                .with_initialization_script(&format!("window.__look={look};"))
                .with_html(ui_html(TOAST_HTML))
                .build_as_child(&self.window)
                .ok();
            *self.toast_view.borrow_mut() = view;
        }

        let p = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2600));
            let _ = p.send_event(UserEvent::ToastExpire(gen));
        });
    }

    // ----- bookmarks -----

    fn toggle_bookmark(&self) {
        let Some(t) = self.active_tab() else { return };
        if !t.url.starts_with("http") {
            return;
        }
        let on = self.db.toggle_bookmark(&t.url, &t.display_title());
        let _ = self.chrome.evaluate_script(&format!("setStarred({on})"));
        self.toast(if on { "Закладка добавлена" } else { "Закладка удалена" });
    }

    // ----- palette -----

    fn show_palette(&mut self) {
        if self.palette.is_some() {
            return;
        }
        self.hide_downloads();
        self.hide_extensions();
        self.hide_sugg();
        self.hide_apps();
        self.hide_collections();
        let p = self.proxy.clone();
        let bounds = self.palette_rect();
        // Created on demand so it is always on top of the page views.
        self.palette = new_builder()
            .with_bounds(bounds)
            .with_background_color(BG)
            .with_html(ui_html(PALETTE_HTML))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::Palette(req.body().to_string()));
            })
            .build_as_child(&self.window)
            .ok();
    }

    fn hide_palette(&mut self) {
        if self.palette.take().is_some() {
            if let Some(v) = self.active_tab().and_then(|t| t.view.as_ref()) {
                let _ = v.focus();
            }
        }
    }

    fn palette_query(&self, q: &str) {
        let Some(p) = &self.palette else { return };
        let ql = q.trim().to_lowercase();
        let mut items: Vec<Value> = Vec::new();

        // open tabs
        let mut n = 0;
        for t in &self.tabs {
            let title = t.display_title();
            if n < 4
                && (ql.is_empty()
                    || title.to_lowercase().contains(&ql)
                    || t.url.to_lowercase().contains(&ql))
            {
                items.push(json!({ "kind": "tab", "title": title, "sub": t.url, "act": format!("tab:{}", t.id) }));
                n += 1;
            }
        }

        // bookmarks and history
        let mut seen: Vec<String> = Vec::new();
        let (mut nb, mut nh) = (0, 0);
        for r in self.db.search(&ql, 4) {
            let kind = r["kind"].as_str().unwrap_or("history").to_string();
            let url = r["url"].as_str().unwrap_or("").to_string();
            if seen.contains(&url) {
                continue;
            }
            let counter = if kind == "bookmark" { &mut nb } else { &mut nh };
            if *counter >= 4 {
                continue;
            }
            *counter += 1;
            seen.push(url.clone());
            let title = r["title"].as_str().unwrap_or("").to_string();
            items.push(json!({ "kind": kind, "title": title, "sub": url, "act": format!("open:{url}") }));
        }

        // update offer (only when a newer version was found)
        let update_label = if let Some(v) = &self.update_ready {
            Some(format!("Перезапустить и обновить до {v}"))
        } else if let Some(v) = &self.update_version {
            Some(if self.installing {
                "Скачиваю обновление…".to_string()
            } else {
                format!("Обновить Oxide до {v}")
            })
        } else {
            None
        };
        if let Some(label) = update_label {
            if ql.is_empty() || label.to_lowercase().contains(&ql) {
                items.push(json!({ "kind": "cmd", "title": label, "sub": "", "act": "cmd:update" }));
            }
        }

        // commands
        let limit = if ql.is_empty() { 5 } else { 6 };
        let mut nc = 0;
        for (id, label) in COMMANDS {
            if nc < limit && (ql.is_empty() || label.to_lowercase().contains(&ql)) {
                items.push(json!({ "kind": "cmd", "title": label, "sub": "", "act": format!("cmd:{id}") }));
                nc += 1;
            }
        }

        let _ = p.evaluate_script(&format!("setItems({})", json!(items)));
    }

    fn act(&mut self, a: &str) {
        if let Some(u) = a.strip_prefix("open:") {
            let u = u.to_string();
            self.navigate_url(&u);
        } else if let Some(id) = a.strip_prefix("tab:").and_then(|s| s.parse::<usize>().ok()) {
            self.select(id);
        } else if let Some(c) = a.strip_prefix("cmd:") {
            let c = c.to_string();
            self.run_command(&c);
        }
        self.sync();
        self.save_session();
    }

    // ----- settings panel -----

    // ----- address bar suggestions -----

    fn handle_sug(&mut self, rest: &str) {
        if let Some(js) = rest.strip_prefix("q:") {
            let v: Value = serde_json::from_str(js).unwrap_or(Value::Null);
            let q = v["q"].as_str().unwrap_or("").to_string();
            if q.trim().is_empty() {
                self.hide_sugg();
                return;
            }
            let x = v["x"].as_f64().unwrap_or(0.0);
            let y = v["y"].as_f64().unwrap_or(0.0);
            let w = v["w"].as_f64().unwrap_or(400.0);
            self.show_sugg(&q, x, y, w);
        } else if rest == "down" {
            self.sugg_move(1);
        } else if rest == "up" {
            self.sugg_move(-1);
        } else if rest == "close" {
            self.hide_sugg();
        } else if let Some(text) = rest.strip_prefix("enter:") {
            let text = text.to_string();
            if self.sugg.is_some() && !self.sugg_items.is_empty() {
                let i = self.sugg_sel;
                self.sugg_pick(i, Some(text.as_str()));
            } else {
                self.hide_sugg();
                self.navigate(&text);
            }
        }
    }

    fn show_sugg(&mut self, q: &str, x: f64, y: f64, w: f64) {
        let mut items: Vec<Value> = vec![json!({ "kind": "go", "title": q, "sub": "", "url": "" })];
        let mut seen: Vec<String> = Vec::new();
        for r in self.db.search(q.trim(), 5) {
            let url = r["url"].as_str().unwrap_or("").to_string();
            if url.is_empty() || seen.contains(&url) {
                continue;
            }
            seen.push(url);
            items.push(r);
            if items.len() >= 7 {
                break;
            }
        }
        self.sugg_items = items;
        self.sugg_sel = 0;
        self.sugg_query = q.to_string();

        let b = self.border();
        let h = 12.0 + 44.0 * self.sugg_items.len() as f64;
        let bounds = rect(b + x, b + y + 4.0, w.max(240.0), h);
        if let Some(v) = &self.sugg {
            let _ = v.set_bounds(bounds);
            self.push_sugg();
        } else {
            let p = self.proxy.clone();
            let look = json!({
                "theme": self.theme,
                "accent": accent_hex(&self.accent).unwrap_or("#8b7cf6"),
            });
            // Created on demand (always on top) and never takes focus from the address bar.
            self.sugg = new_builder()
                .with_bounds(bounds)
                .with_background_color(BG)
                .with_focused(false)
                .with_initialization_script(&format!("window.__look={look};"))
                .with_html(ui_html(SUGGEST_HTML))
                .with_ipc_handler(move |req| {
                    let _ = p.send_event(UserEvent::Sugg(req.body().to_string()));
                })
                .build_as_child(&self.window)
                .ok();
        }
    }

    fn push_sugg(&self) {
        if let Some(v) = &self.sugg {
            let _ = v.evaluate_script(&format!(
                "setItems({}, {}, {})",
                json!(self.sugg_items),
                self.sugg_sel,
                json!(self.sugg_query)
            ));
        }
    }

    fn sugg_move(&mut self, delta: i32) {
        let n = self.sugg_items.len();
        if n == 0 || self.sugg.is_none() {
            return;
        }
        self.sugg_sel = (self.sugg_sel as i32 + delta).clamp(0, n as i32 - 1) as usize;
        if let Some(v) = &self.sugg {
            let _ = v.evaluate_script(&format!("setSel({})", self.sugg_sel));
        }
    }

    fn sugg_pick(&mut self, i: usize, typed: Option<&str>) {
        let item = self.sugg_items.get(i).cloned();
        let q = typed.map(|t| t.to_string()).unwrap_or_else(|| self.sugg_query.clone());
        self.hide_sugg();
        let _ = self.chrome.evaluate_script("document.getElementById('url').blur()");
        if let Some(it) = item {
            if it["kind"] == "go" {
                self.navigate(&q);
            } else if let Some(u) = it["url"].as_str() {
                let u = u.to_string();
                self.navigate_url(&u);
            }
        }
    }

    fn hide_sugg(&mut self) {
        self.sugg = None;
        self.sugg_items.clear();
    }

    // ----- downloads -----

    // ----- zoom (remembered per site) -----

    fn zoom_for(&self, url: &str) -> f64 {
        let host = host_of(url);
        if host.is_empty() {
            return 1.0;
        }
        self.db
            .get(&format!("zoom:{host}"))
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(1.0)
    }

    fn apply_zoom(&self, id: usize) {
        if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
            if let Some(v) = &t.view {
                let _ = v.zoom(self.zoom_for(&t.url));
            }
        }
    }

    /// dir: 1 = zoom in, -1 = zoom out, 0 = reset.
    fn zoom_step(&self, dir: i32) {
        let Some(t) = self.active_tab() else { return };
        let url = t.url.clone();
        let cur = self.zoom_for(&url);
        let new = if dir == 0 {
            1.0
        } else {
            let i = ZOOM_STEPS.iter().position(|z| (z - cur).abs() < 0.01).unwrap_or(4) as i32;
            ZOOM_STEPS[(i + dir).clamp(0, ZOOM_STEPS.len() as i32 - 1) as usize]
        };
        let host = host_of(&url);
        if !host.is_empty() {
            self.db.set(&format!("zoom:{host}"), &new.to_string());
        }
        if let Some(v) = self.active_tab().and_then(|t| t.view.as_ref()) {
            let _ = v.zoom(new);
        }
        self.toast(&format!("Масштаб {}%", (new * 100.0).round() as i32));
    }

    // ----- window state -----

    fn save_window(&self) {
        let maxed = self.window.is_maximized();
        self.db.set("win_max", if maxed { "on" } else { "off" });
        if !maxed {
            if let Ok(pos) = self.window.outer_position() {
                let s = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
                self.db.set(
                    "win",
                    &format!("{},{},{},{}", pos.x, pos.y, s.width.round(), s.height.round()),
                );
            }
        }
    }

    // ----- tabs: sleeping, refreshing -----

    fn touch_active(&mut self) {
        if let Some(i) = self.tab_index(self.active) {
            self.tabs[i].last_active = Instant::now();
        }
    }

    /// Drops every page view and rebuilds the active one (applies ad blocker and gesture changes).
    /// Other tabs are rebuilt lazily when selected.
    fn refresh_tabs(&mut self) {
        let a = self.active;
        for t in &mut self.tabs {
            t.view = None;
            t.asleep = t.id != a;
        }
        self.ensure_view(a);
        self.show_active();
        self.sync();
    }

    fn apply_pending(&mut self) {
        if self.pending_refresh && !self.on_settings_tab() && self.extensions.is_none() {
            self.pending_refresh = false;
            self.refresh_tabs();
        }
    }

    fn sleep_now(&mut self) {
        let a = self.active;
        for t in &mut self.tabs {
            if t.id != a && t.view.is_some() {
                t.view = None;
                t.asleep = true;
            }
        }
        self.sync();
        self.toast("Неактивные вкладки усыплены");
    }

    /// Called once a minute: asks long-idle tabs whether they may sleep.
    fn tick(&mut self) {
        let now = Instant::now();
        self.touch_active();
        if self.sleep_minutes == 0 {
            return;
        }
        let limit = Duration::from_secs(self.sleep_minutes as u64 * 60);
        for t in &self.tabs {
            if t.id == self.active || t.loading || now.duration_since(t.last_active) < limit {
                continue;
            }
            if let Some(v) = &t.view {
                let p = self.proxy.clone();
                let id = t.id;
                let _ = v.evaluate_script_with_callback(SLEEP_CHECK_JS, move |res| {
                    let _ = p.send_event(UserEvent::SleepVerdict(id, res.contains("true")));
                });
            }
        }
    }

    // ----- extensions panel -----

    fn ext_state(&self) -> Value {
        let (host, blocked, http) = match self.active_tab() {
            Some(t) => (host_of(&t.url), t.blocked + t.net_blocked, t.url.starts_with("http")),
            None => (String::new(), 0, false),
        };
        json!({
            "enabled": self.adblock,
            "host": host,
            "siteEnabled": !self.adblock_off.contains(&host),
            "blocked": blocked,
            "canSite": http && !host.is_empty(),
            "exts": exts::list()
                .into_iter()
                .map(|e| json!({
                    "id": e.id,
                    "name": e.name,
                    "version": e.version,
                    "desc": e.description,
                    "enabled": !self.ext_off.contains(&e.id),
                }))
                .collect::<Vec<Value>>(),
            "chromeExt": cfg!(feature = "chrome-ext"),
            "restart": self.ext_restart,
            "busy": self.ext_busy,
        })
    }

    // ----- side strip, app panel, split view, collections -----

    fn create_side(&mut self) {
        if self.side.is_some() {
            return;
        }
        let p = self.proxy.clone();
        let bounds = self.side_rect();
        self.side = new_builder()
            .with_bounds(bounds)
            .with_background_color(BG)
            .with_html(ui_html(SIDE_HTML))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::Side(req.body().to_string()));
            })
            .build_as_child(&self.window)
            .ok();
    }

    fn push_side(&self) {
        if let Some(s) = &self.side {
            let _ = s.evaluate_script(&format!(
                "setApps({}, {}, {})",
                json!(self.apps),
                json!(self.app_open),
                self.split.is_some()
            ));
        }
    }

    fn set_side(&mut self, on: bool) {
        self.side_on = on;
        self.db.set("sidebar", if on { "on" } else { "off" });
        if on {
            self.create_side();
        } else {
            self.side = None;
            self.app_open = None;
        }
        self.relayout();
        self.push_side();
    }

    fn save_apps(&self) {
        self.db.set("sidebar_apps", &Value::Array(self.apps.clone()).to_string());
    }

    fn toggle_app(&mut self, id: &str) {
        if self.app_open.as_deref() == Some(id) {
            self.app_open = None;
        } else if self.app_views.contains_key(id) {
            self.app_open = Some(id.to_string());
        } else if let Some(app) = self.apps.iter().find(|a| a["id"] == id).cloned() {
            let url = app["url"].as_str().unwrap_or("").to_string();
            let mobile = app["mobile"].as_bool().unwrap_or(false);
            let pre = format!(
                "window.__rbAdblock={};window.__rbAdblockOff={};",
                self.adblock,
                json!(self.adblock_off)
            );
            // set first: the panel width (and so its rectangle) depends on it
            self.app_open = Some(id.to_string());
            let bounds = self.app_panel_rect();
            match open_panel(&self.window, &self.proxy, &url, bounds, mobile, &pre) {
                Ok(v) => {
                    #[cfg(feature = "netblock")]
                    {
                        let p = self.proxy.clone();
                        extras::watch_downloads(&v, move || {
                            let _ = p.send_event(UserEvent::DlProgress);
                        });
                        let _ = netblock::enable_passwords(&v);
                        if self.adblock {
                            let _ = netblock::attach(&v, self.adblock_off.clone(), Box::new(|| {}));
                        }
                    }
                    self.app_views.insert(id.to_string(), v);
                }
                Err(_) => self.app_open = None,
            }
        }
        self.relayout();
        self.push_side();
        self.sync();
    }

    fn toggle_split(&mut self) {
        if self.split.is_some() {
            self.split = None;
        } else {
            let a = self.active;
            let partner = self
                .tabs
                .iter()
                .filter(|t| t.id != a)
                .max_by_key(|t| t.last_active)
                .map(|t| t.id);
            let partner = match partner {
                Some(id) => id,
                None => {
                    let home = self.home.clone();
                    self.new_tab(&home);
                    let pid = self.active;
                    self.active = a;
                    pid
                }
            };
            self.split = Some((a, partner));
            self.ensure_view(a);
            self.ensure_view(partner);
        }
        self.show_active();
        self.relayout();
        self.sync();
        self.push_side();
    }

    /// Opens several pages as tabs; only the first one is loaded right away.
    fn open_urls(&mut self, urls: &[String]) {
        if urls.is_empty() {
            return;
        }
        self.touch_active();
        let mut first = None;
        for u in urls.iter().take(30) {
            let id = self.next_id;
            self.next_id += 1;
            self.tabs.push(Tab {
                id,
                view: None,
                title: String::new(),
                url: u.clone(),
                loading: false,
                asleep: true,
                blocked: 0,
                net_blocked: 0,
                last_active: Instant::now(),
            });
            if first.is_none() {
                first = Some(id);
            }
        }
        if let Some(id) = first {
            self.select(id);
        }
    }

    // ----- apps manager panel -----

    fn push_apps(&self) {
        if let Some(p) = &self.apps_panel {
            let _ = p.evaluate_script(&format!("setState({})", json!({ "apps": self.apps })));
        }
    }

    fn toggle_apps(&mut self) {
        if self.apps_panel.is_some() {
            self.hide_apps();
            return;
        }
        if let Some(t) = self.apps_closed_at {
            if t.elapsed() < Duration::from_millis(300) {
                return;
            }
        }
        self.hide_palette();
        self.hide_downloads();
        self.hide_extensions();
        self.hide_collections();
        self.hide_sugg();
        let p = self.proxy.clone();
        let bounds = self.apps_rect();
        self.apps_panel = new_builder()
            .with_bounds(bounds)
            .with_background_color(BG)
            .with_html(ui_html(APPS_HTML))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::Apps(req.body().to_string()));
            })
            .build_as_child(&self.window)
            .ok();
    }

    fn hide_apps(&mut self) {
        if self.apps_panel.take().is_some() {
            self.apps_closed_at = Some(Instant::now());
            if let Some(v) = self.active_tab().and_then(|t| t.view.as_ref()) {
                let _ = v.focus();
            }
        }
    }

    fn apps_action(&mut self, msg: &str) {
        if msg == "close" {
            self.hide_apps();
            return;
        }
        if msg == "ready" {
            self.apply_look();
        } else if let Some(js) = msg.strip_prefix("add:") {
            let v: Value = serde_json::from_str(js).unwrap_or(Value::Null);
            let name = v["name"].as_str().unwrap_or("").trim().to_string();
            let mut url = v["url"].as_str().unwrap_or("").trim().to_string();
            if !name.is_empty() && !url.is_empty() {
                if !url.contains("://") {
                    url = format!("https://{url}");
                }
                let n = self
                    .apps
                    .iter()
                    .filter_map(|a| {
                        a["id"]
                            .as_str()
                            .and_then(|s| s.strip_prefix('a'))
                            .and_then(|s| s.parse::<u32>().ok())
                    })
                    .max()
                    .unwrap_or(0)
                    + 1;
                let color = ACCENTS[self.apps.len() % ACCENTS.len()];
                self.apps.push(json!({
                    "id": format!("a{n}"),
                    "name": name,
                    "url": url,
                    "color": color,
                    "mobile": v["mobile"].as_bool().unwrap_or(false),
                }));
                self.save_apps();
            }
        } else if let Some(id) = msg.strip_prefix("remove:") {
            self.apps.retain(|a| a["id"] != id);
            self.app_views.remove(id);
            if self.app_open.as_deref() == Some(id) {
                self.app_open = None;
            }
            self.save_apps();
            self.relayout();
        } else if msg == "reset" {
            self.apps = default_apps();
            self.app_views.clear();
            self.app_open = None;
            self.save_apps();
            self.relayout();
        }
        self.push_apps();
        self.push_side();
        self.sync();
    }

    // ----- collections panel -----

    fn save_collections(&self) {
        self.db
            .set("collections", &Value::Array(self.collections.clone()).to_string());
    }

    fn push_collections(&self) {
        if let Some(p) = &self.col_panel {
            let has_page = self.active_tab().map(|t| t.url.starts_with("http")).unwrap_or(false);
            let _ = p.evaluate_script(&format!(
                "setState({})",
                json!({ "cols": self.collections, "hasPage": has_page })
            ));
        }
    }

    fn toggle_collections(&mut self) {
        if self.col_panel.is_some() {
            self.hide_collections();
            return;
        }
        if let Some(t) = self.col_closed_at {
            if t.elapsed() < Duration::from_millis(300) {
                return;
            }
        }
        self.hide_palette();
        self.hide_downloads();
        self.hide_extensions();
        self.hide_apps();
        self.hide_sugg();
        let p = self.proxy.clone();
        let bounds = self.col_rect();
        self.col_panel = new_builder()
            .with_bounds(bounds)
            .with_background_color(BG)
            .with_html(ui_html(COLLECTIONS_HTML))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::Collections(req.body().to_string()));
            })
            .build_as_child(&self.window)
            .ok();
    }

    fn hide_collections(&mut self) {
        if self.col_panel.take().is_some() {
            self.col_closed_at = Some(Instant::now());
            if let Some(v) = self.active_tab().and_then(|t| t.view.as_ref()) {
                let _ = v.focus();
            }
        }
    }

    fn col_action(&mut self, msg: &str) {
        if msg == "close" {
            self.hide_collections();
            return;
        }
        if msg == "ready" {
            self.apply_look();
        } else if let Some(name) = msg.strip_prefix("new:") {
            let items: Vec<Value> = self
                .tabs
                .iter()
                .filter(|t| t.url.starts_with("http"))
                .map(|t| json!({ "url": t.url, "title": t.display_title() }))
                .collect();
            if items.is_empty() {
                self.toast("Нет открытых страниц для сохранения");
                return;
            }
            let id = self.collections.iter().filter_map(|c| c["id"].as_u64()).max().unwrap_or(0) + 1;
            let name = if name.trim().is_empty() {
                format!("Коллекция {id}")
            } else {
                name.trim().to_string()
            };
            let color = ACCENTS[(id as usize) % ACCENTS.len()];
            self.collections
                .push(json!({ "id": id, "name": name, "color": color, "items": items }));
            self.save_collections();
            self.toast("Коллекция сохранена");
        } else if let Some(id) = msg.strip_prefix("addpage:").and_then(|s| s.parse::<u64>().ok()) {
            let page = self
                .active_tab()
                .filter(|t| t.url.starts_with("http"))
                .map(|t| (t.url.clone(), t.display_title()));
            if let Some((url, title)) = page {
                if let Some(c) = self.collections.iter_mut().find(|c| c["id"] == id) {
                    if let Some(items) = c["items"].as_array_mut() {
                        if !items.iter().any(|i| i["url"] == url.as_str()) {
                            items.push(json!({ "url": url, "title": title }));
                        }
                    }
                }
                self.save_collections();
                self.toast("Страница добавлена");
            }
        } else if let Some(id) = msg.strip_prefix("openall:").and_then(|s| s.parse::<u64>().ok()) {
            let urls: Vec<String> = self
                .collections
                .iter()
                .find(|c| c["id"] == id)
                .and_then(|c| c["items"].as_array())
                .map(|a| a.iter().filter_map(|i| i["url"].as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            self.hide_collections();
            self.open_urls(&urls);
            self.sync();
            self.save_session();
            return;
        } else if let Some(rest) = msg.strip_prefix("open:") {
            let mut it = rest.splitn(2, ':');
            let id = it.next().and_then(|s| s.parse::<u64>().ok());
            let idx = it.next().and_then(|s| s.parse::<usize>().ok());
            if let (Some(id), Some(idx)) = (id, idx) {
                let url = self
                    .collections
                    .iter()
                    .find(|c| c["id"] == id)
                    .and_then(|c| c["items"].get(idx))
                    .and_then(|i| i["url"].as_str())
                    .map(|s| s.to_string());
                if let Some(u) = url {
                    self.hide_collections();
                    self.new_tab(&u);
                    self.sync();
                    self.save_session();
                    return;
                }
            }
        } else if let Some(rest) = msg.strip_prefix("delitem:") {
            let mut it = rest.splitn(2, ':');
            let id = it.next().and_then(|s| s.parse::<u64>().ok());
            let idx = it.next().and_then(|s| s.parse::<usize>().ok());
            if let (Some(id), Some(idx)) = (id, idx) {
                if let Some(c) = self.collections.iter_mut().find(|c| c["id"] == id) {
                    if let Some(items) = c["items"].as_array_mut() {
                        if idx < items.len() {
                            items.remove(idx);
                        }
                    }
                }
                self.save_collections();
            }
        } else if let Some(id) = msg.strip_prefix("delete:").and_then(|s| s.parse::<u64>().ok()) {
            self.collections.retain(|c| c["id"] != id);
            self.save_collections();
        }
        self.push_collections();
    }

    // ----- updates -----

    fn pill_state(&self) -> (&'static str, String) {
        if let Some(v) = &self.update_ready {
            ("ready", v.clone())
        } else if self.installing {
            ("busy", String::new())
        } else if let Some(v) = &self.update_version {
            ("available", v.clone())
        } else {
            ("none", String::new())
        }
    }

    fn start_install(&mut self) {
        if self.installing {
            return;
        }
        self.installing = true;
        self.update_status = "Скачиваю обновление…".to_string();
        let p = self.proxy.clone();
        std::thread::spawn(move || match updater::apply() {
            Ok(v) => {
                let _ = p.send_event(UserEvent::UpdateReady(v));
            }
            Err(e) => {
                let _ = p.send_event(UserEvent::UpdateFailed(format!("Не удалось обновить: {e}")));
            }
        });
        self.push_settings();
        self.sync();
    }

    fn check_updates(&mut self, loud: bool) {
        self.update_status = "Проверяю…".to_string();
        self.push_settings();
        let p = self.proxy.clone();
        std::thread::spawn(move || match updater::check() {
            Ok(Some(v)) => {
                let _ = p.send_event(UserEvent::UpdateAvailable(v));
            }
            Ok(None) => {
                let _ = p.send_event(UserEvent::UpdateInfo(
                    format!("У вас последняя версия ({})", updater::current()),
                    loud,
                ));
            }
            Err(e) => {
                let _ = p.send_event(UserEvent::UpdateInfo(format!("Не удалось проверить: {e}"), loud));
            }
        });
    }

    // ----- commands -----

    fn run_command(&mut self, cmd: &str) {
        match cmd {
            "new" => {
                let home = self.home.clone();
                self.new_tab(&home);
            }
            "reopen" => {
                if let Some(u) = self.closed.pop() {
                    self.new_tab(&u);
                }
            }
            "bookmark" => self.toggle_bookmark(),
            "settings" => self.open_settings_tab(),
            "close" => {
                let id = self.active;
                self.close_tab(id);
                self.sync();
            }
            "bypasstoggle" => {
                if self.bypass_mode == "off" {
                    let last = self.db.get("bypass_last").unwrap_or_else(|| "list".to_string());
                    self.set_setting("bypass", &last);
                } else {
                    self.db.set("bypass_last", &self.bypass_mode);
                    self.set_setting("bypass", "off");
                }
            }
            "warp" | "warpnew" | "warpon" => {
                #[cfg(feature = "warp")]
                {
                    if self.warp_busy {
                        return;
                    }
                    self.warp_busy = true;
                    let reuse = cmd == "warpon";
                    self.toast(if reuse { "Подключаю WARP…" } else { "Подбираю конфиг WARP, это до минуты…" });
                    self.push_settings();
                    let p = self.proxy.clone();
                    std::thread::spawn(move || {
                        let res = if reuse { warp::connect() } else { warp::regenerate() };
                        let _ = p.send_event(UserEvent::WarpDone(res));
                    });
                }
                #[cfg(not(feature = "warp"))]
                self.toast("В этой сборке нет WARP");
            }
            "warpoff" => {
                #[cfg(feature = "warp")]
                if !self.warp_busy {
                    self.warp_off();
                    self.toast("WARP отключён");
                }
            }
            "downloads" => {
                let _ = std::process::Command::new("explorer").arg(downloads_dir()).spawn();
            }
            "homecurrent" => {
                if let Some(t) = self.active_tab() {
                    if t.url.starts_with("http") {
                        let u = t.url.clone();
                        self.db.set("home", &u);
                        self.home = u;
                        self.toast("Домашняя страница сохранена");
                    }
                }
            }
            "homestart" => {
                self.home = START_URL.to_string();
                self.db.set("home", START_URL);
                self.toast("Домашняя страница: стартовая");
            }
            "clearhistory" => {
                self.db.clear_history();
                self.toast("История очищена");
            }
            "checkupdate" => self.check_updates(true),
            "update" => {
                if self.update_ready.is_some() {
                    let _ = self.proxy.send_event(UserEvent::Restart);
                } else if self.update_version.is_some() {
                    self.restart_after = true;
                    self.start_install();
                } else {
                    self.check_updates(true);
                }
            }
            "restart" => {
                let _ = self.proxy.send_event(UserEvent::Restart);
            }
            "sidebar" => {
                let on = !self.side_on;
                self.set_side(on);
            }
            "split" => self.toggle_split(),
            "collections" => self.toggle_collections(),
            "apps" => self.toggle_apps(),
            "extensions" => self.toggle_extensions(),
            "sleepnow" => self.sleep_now(),
            "mem" => {
                let p = self.proxy.clone();
                std::thread::spawn(move || {
                    let text = match memory_mb() {
                        Some(mb) => format!("{mb} МБ"),
                        None => "н/д".to_string(),
                    };
                    let _ = p.send_event(UserEvent::MemInfo(text));
                });
            }
            "find" => {
                if let Some(t) = self.active_tab() {
                    t.eval("window.__rbFind && window.__rbFind()");
                }
            }
            "dlpanel" => self.toggle_downloads(),
            "zoomin" => self.zoom_step(1),
            "zoomout" => self.zoom_step(-1),
            "zoomreset" => self.zoom_step(0),
            "shot" => {
                #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
                if let Some(v) = self.active_tab().and_then(|t| t.view.as_ref()) {
                    let p = self.proxy.clone();
                    extras::screenshot(v, move |msg| {
                        let _ = p.send_event(UserEvent::Toast(msg.to_string()));
                    });
                }
                #[cfg(not(any(feature = "chrome-ext", feature = "netblock")))]
                self.toast("В этой сборке нет снимков");
            }
            "private" => {
                if !private::spawn() {
                    self.toast("Не удалось открыть приватное окно");
                }
            }
            "translate" => {
                let url = self.active_tab().map(|t| t.url.clone()).unwrap_or_default();
                if url.starts_with("http") {
                    let enc: String = url.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                    self.navigate_url(&format!("https://translate.google.com/translate?sl=auto&tl=ru&u={enc}"));
                }
            }
            "import" => {
                let n = private::import_bookmarks(&self.db);
                self.toast(&format!("Импортировано закладок: {n}"));
            }
            "vtabs" => {
                let p = self.proxy.clone();
                // relayout() below gives the panel its real size.
                vtabs::toggle(&self.window, self.vtabs_rect(), move |body| {
                    let _ = p.send_event(match body.as_str() {
                        "new" => UserEvent::Key(body),
                        _ => UserEvent::Chrome(body),
                    });
                });
                self.relayout();
                self.sync();
            }
            "ai" => {
                let p = self.proxy.clone();
                ai::toggle(&self.window, self.ai_rect(), move |body| {
                    let _ = p.send_event(UserEvent::Ai(body));
                });
                self.relayout();
            }
            "wipe" => {
                thread_local!(static ASKED: std::cell::Cell<Option<std::time::Instant>> = Default::default());
                if ASKED.replace(Some(std::time::Instant::now())).is_none_or(|t| t.elapsed().as_secs() > 15) {
                    self.toast("Выйдет из всех сайтов. Для подтверждения выберите ещё раз");
                    return;
                }
                ASKED.set(None);
                #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
                {
                    let p = self.proxy.clone();
                    let done = move |m: &str| {
                        let _ = p.send_event(UserEvent::Toast(m.to_string()));
                    };
                    if self.active_tab().and_then(|t| t.view.as_ref()).is_some_and(|v| extras::wipe(v, done)) {
                        self.db.clear_history();
                        self.closed.clear();
                    } else {
                        self.toast("Откройте обычную вкладку и повторите");
                    }
                }
            }
            "reader" => {
                if let Some(t) = self.active_tab() {
                    t.eval(READER_JS);
                }
            }
            "zen" => {
                self.zen = !self.zen;
                let _ = self.chrome.set_visible(!self.zen);
                self.relayout();
            }
            "adblock" => {
                let next = if self.adblock { "off" } else { "on" };
                self.set_setting("adblock", next);
                self.toast(if self.adblock {
                    "Блокировщик рекламы включён"
                } else {
                    "Блокировщик рекламы выключен"
                });
            }
            other => {
                if let Some(v) = other.strip_prefix("engine:") {
                    self.set_setting("engine", v);
                    self.toast("Поисковик изменён");
                } else if let Some(v) = other.strip_prefix("theme:") {
                    self.set_setting("theme", v);
                } else if let Some(v) = other.strip_prefix("accent:") {
                    self.set_setting("accent", v);
                }
            }
        }
        self.apply_pending();
        self.push_settings();
    }
}

fn main() -> wry::Result<()> {
    private::setup();
    let db = Db::open().expect("cannot open database");
    let on = |key: &str| db.get(key).as_deref() != Some("off");
    let engine = match db.get("engine").as_deref() {
        Some("google") => "google".to_string(),
        _ => "duckduckgo".to_string(),
    };
    let home = db.get("home").unwrap_or_else(|| DEFAULT_HOME.to_string());
    let accent = db.get("accent").unwrap_or_else(|| "violet".to_string());
    let theme = db.get("theme").unwrap_or_else(|| "auto".to_string());
    let adblock_off: Vec<String> = db
        .get("adblock_off")
        .map(|s| s.split(',').filter(|h| !h.is_empty()).map(|h| h.to_string()).collect())
        .unwrap_or_default();
    let sleep_minutes: u32 = db.get("sleep").and_then(|s| s.parse().ok()).unwrap_or(15);
    let (adblock, gestures, restore, autoupdate) = (on("adblock"), on("gestures"), on("restore"), on("autoupdate"));
    let autoinstall = on("autoinstall");
    let safe = private::check_safe(&db);
    let bypass_mode = if safe { "off".to_string() } else { db.get("bypass").unwrap_or_else(|| "list".to_string()) };
    let bypass_proxy = db.get("bypass_proxy").unwrap_or_default();
    let bypass_hosts = db.get("bypass_hosts").unwrap_or_default();
    #[cfg(feature = "warp")]
    // A private window uses the WARP client of the main one.
    if !safe && !private::is_private() && db.get("warp").as_deref() == Some("1") && bypass_proxy == warp::PROXY {
        let _ = warp::start();
    }
    let ext_off: Vec<String> = db
        .get("ext_off")
        .map(|s| s.split('|').filter(|h| !h.is_empty()).map(|h| h.to_string()).collect())
        .unwrap_or_default();

    let side_on = on("sidebar");
    let apps: Vec<Value> = db
        .get("sidebar_apps")
        .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(default_apps);
    let collections: Vec<Value> = db
        .get("collections")
        .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
        .unwrap_or_default();

    // Network options are WebView2 start-up arguments: they must be fixed before the first webview exists.
    {
        let mut args = String::from("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection");
        bypass::configure(&bypass_mode, &bypass_proxy, &bypass_hosts);
        if let Some(port) = bypass::start().filter(|_| !safe) {
            args.push_str(&format!(" --proxy-pac-url={}", bypass::pac_url(port)));
        }
        let _ = BROWSER_ARGS.set(args);
    }
    let (saved_urls, saved_active) = if restore { db.load_session() } else { (Vec::new(), 0) };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    {
        let p = proxy.clone();
        bypass::monitor(move |st| {
            let _ = p.send_event(UserEvent::BypassState(st));
        });
    }

    let icon = Icon::from_rgba(include_bytes!("../assets/icon_64.rgba").to_vec(), 64, 64).ok();
    // x, y, width, height saved on the previous run
    let saved_win = db.get("win").and_then(|s| {
        let v: Vec<f64> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if v.len() == 4 {
            Some((v[0], v[1], v[2], v[3]))
        } else {
            None
        }
    });
    let (w0, h0) = saved_win
        .map(|(_, _, w, h)| (w.clamp(720.0, 7680.0), h.clamp(480.0, 4320.0)))
        .unwrap_or((1280.0, 800.0));
    let mut builder = WindowBuilder::new()
        .with_title(if private::is_private() { "Oxide — приватное окно" } else { "Oxide" })
        .with_window_icon(icon)
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(w0, h0))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0));
    if let Some((x, y, _, _)) = saved_win {
        if on_screen(&event_loop, x, y) {
            builder = builder.with_position(PhysicalPosition::new(x, y));
        }
    }
    if db.get("win_max").as_deref() == Some("on") {
        builder = builder.with_maximized(true);
    }
    #[cfg(windows)]
    let builder = builder.with_undecorated_shadow(true);
    let window = builder.build(&event_loop).unwrap();
    window.set_background_color(Some(win_color(&theme, window.theme())));

    let p = proxy.clone();
    let chrome = new_builder()
        .with_bounds(rect(BORDER, BORDER, 1200.0, CHROME_H))
        .with_background_color(BG)
        .with_html(ui_html(CHROME_HTML))
        .with_initialization_script(HOTKEYS_JS)
        .with_ipc_handler(move |req| {
            let body = req.body().to_string();
            let ev = if body.starts_with("hk:") {
                UserEvent::Key(body[3..].to_string())
            } else {
                UserEvent::Chrome(body)
            };
            let _ = p.send_event(ev);
        })
        .build_as_child(&window)?;

    let mut app = App {
        window,
        proxy,
        chrome,
        palette: None,
        toast_view: RefCell::new(None),
        toast_gen: Cell::new(0),
        sugg: None,
        sugg_items: Vec::new(),
        sugg_sel: 0,
        sugg_query: String::new(),
        downloads: None,
        downloads_closed_at: None,
        dl_items: Vec::new(),
        dl_next: 1,
        media: None,
        extensions: None,
        extensions_closed_at: None,
        adblock_off,
        sleep_minutes,
        warp_busy: false,
        pending_refresh: false,
        mem_text: String::new(),
        tabs: Vec::new(),
        active: 0,
        next_id: 1,
        closed: Vec::new(),
        accent,
        engine,
        home,
        theme,
        adblock,
        gestures,
        restore,
        autoupdate,
        zen: false,
        update_version: None,
        update_status: String::new(),
        update_ready: None,
        restart_after: false,
        installing: false,
        autoinstall,
        bypass_mode,
        bypass_proxy,
        bypass_hosts,
        bypass_dirty: false,
        ext_off,
        ext_restart: false,
        ext_busy: false,
        ext_synced: false,
        side: None,
        side_on,
        apps,
        app_views: HashMap::new(),
        app_open: None,
        apps_panel: None,
        apps_closed_at: None,
        collections,
        col_panel: None,
        col_closed_at: None,
        split: None,
        db,
    };

    if app.side_on {
        app.create_side();
    }

    // Restore the previous session (only the active tab is loaded right away).
    let urls = if saved_urls.is_empty() { vec![app.home.clone()] } else { saved_urls };
    let idx = saved_active.min(urls.len() - 1);
    for (i, u) in urls.iter().enumerate() {
        let id = app.next_id;
        app.next_id += 1;
        app.tabs.push(Tab {
            id,
            view: None,
            title: String::new(),
            url: u.clone(),
            loading: false,
            asleep: false,
            blocked: 0,
            net_blocked: 0,
            last_active: Instant::now(),
        });
        if i == idx {
            app.active = id;
        }
    }
    let a = app.active;
    app.ensure_view(a);
    app.show_active();
    app.relayout();

    // Quiet update check a few seconds after start (installs by itself if that option is on).
    if app.autoupdate {
        let p = app.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(6));
            match updater::check() {
                Ok(Some(v)) => {
                    let _ = p.send_event(UserEvent::UpdateAvailable(v));
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = p.send_event(UserEvent::UpdateInfo(format!("Не удалось проверить: {e}"), false));
                }
            }
        });
    }

    // Once a minute: lets idle tabs fall asleep.
    {
        let p = app.proxy.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(60));
            if p.send_event(UserEvent::Tick).is_err() {
                break;
            }
        });
    }

    let mut edge: Option<ResizeDirection> = None;

    event_loop.run(move |event, _, flow| {
        if let Event::MainEventsCleared = event {
            app.overlays();
        }
        #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
        if let Event::MainEventsCleared = event {
            app.round_popups();
        }
        #[cfg(feature = "warp")]
        if let Event::LoopDestroyed = event {
            warp::stop();
        }
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Chrome(msg)) => {
                // true when the tab list or its state changed
                let changed = match msg.as_str() {
                    "ready" => {
                        app.apply_look();
                        true
                    }
                    "media:toggle" => {
                        if let Some(i) = app.media.and_then(|id| app.tab_index(id)) {
                            if let Some(v) = &app.tabs[i].view {
                                let _ = v.evaluate_script("window.__oxMedia && window.__oxMedia()");
                            }
                        }
                        false
                    }
                    "new" => {
                        app.run_command("new");
                        true
                    }
                    "back" => {
                        if let Some(t) = app.active_tab() {
                            t.eval("history.back()");
                        }
                        false
                    }
                    "forward" => {
                        if let Some(t) = app.active_tab() {
                            t.eval("history.forward()");
                        }
                        false
                    }
                    "reload" => {
                        if let Some(t) = app.active_tab() {
                            t.eval("location.reload()");
                        }
                        false
                    }
                    "bookmark" => {
                        app.toggle_bookmark();
                        false
                    }
                    "settings" => {
                        app.open_settings_tab();
                        false
                    }
                    "dlpanel" => {
                        app.toggle_downloads();
                        false
                    }
                    "extensions" => {
                        app.toggle_extensions();
                        false
                    }
                    "ai" | "bypasstoggle" => {
                        app.run_command(&msg);
                        false
                    }
                    "updatenow" => {
                        app.run_command("update");
                        false
                    }
                    "drag" => {
                        let _ = app.window.drag_window();
                        false
                    }
                    "maxtoggle" => {
                        let m = app.window.is_maximized();
                        app.window.set_maximized(!m);
                        false
                    }
                    "min" => {
                        app.window.set_minimized(true);
                        false
                    }
                    "closewin" => {
                        app.save_session();
                        app.save_window();
                        *flow = ControlFlow::Exit;
                        false
                    }
                    m if m.starts_with("sug:") => {
                        app.handle_sug(&m[4..]);
                        false
                    }
                    m => {
                        if let Some(video) = m.strip_prefix("mini:").and_then(|s| s.parse::<usize>().ok()) {
                            let old = MINI.replace(None);
                            if let Some(i) = old.and_then(|o| app.tab_index(o)) {
                                app.tabs[i].eval(VIDEO_OFF);
                                app.show_active();
                                app.relayout();
                            }
                            if old != Some(video) && video != app.active {
                                if let Some(i) = app.tab_index(video) {
                                    app.tabs[i].eval(VIDEO_ON);
                                    MINI.set(Some(video));
                                }
                            }
                        } else if let Some(peek) = m.strip_prefix("peek:") {
                            #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
                            match peek.split_once(':').and_then(|(i, x)| Some((i.parse::<usize>().ok()?, x.parse::<f64>().ok()?))) {
                                Some((id, x)) => {
                                    if let Some(i) = app.tab_index(id).filter(|_| id != app.active) {
                                        let (b, top) = (app.border(), app.chrome_h());
                                        let left = (b + x).min(app.size().0 - 264.0).max(b);
                                        let bounds = wry::Rect {
                                            position: wry::dpi::LogicalPosition::new(left, b + top).into(),
                                            size: wry::dpi::LogicalSize::new(260.0, 182.0).into(),
                                        };
                                        preview::show(&app.window, bounds, id, &app.tabs[i].title);
                                    }
                                }
                                None => preview::hide(),
                            }
                            let _ = peek;
                        } else if let Some(id) = m.strip_prefix("select:").and_then(|s| s.parse::<usize>().ok()) {
                            app.select(id);
                        } else if let Some(id) = m.strip_prefix("close:").and_then(|s| s.parse::<usize>().ok()) {
                            app.close_tab(id);
                        } else if let Some(t) = m.strip_prefix("go:") {
                            app.navigate(t);
                        }
                        true
                    }
                };
                if changed {
                    app.sync();
                    app.save_session();
                }
            }
            Event::UserEvent(UserEvent::Palette(msg)) => {
                if let Some(q) = msg.strip_prefix("q:") {
                    app.palette_query(q);
                } else if let Some(a) = msg.strip_prefix("act:") {
                    app.hide_palette();
                    app.act(a);
                } else if let Some(t) = msg.strip_prefix("go:") {
                    app.hide_palette();
                    app.navigate(t);
                    app.sync();
                    app.save_session();
                } else if msg == "close" {
                    app.hide_palette();
                } else if msg == "ready" {
                    if let Some(p) = &app.palette {
                        let _ = p.focus();
                        let _ = p.evaluate_script("openPalette()");
                    }
                    app.apply_look();
                    app.palette_query("");
                }
            }
            Event::UserEvent(UserEvent::Settings(msg)) => {
                if let Some(kv) = msg.strip_prefix("set:") {
                    if let Some((k, v)) = kv.split_once('=') {
                        app.set_setting(k, v);
                    }
                } else if let Some(c) = msg.strip_prefix("act:") {
                    app.run_command(c);
                    app.sync();
                } else if msg == "ready" {
                    app.apply_look();
                    app.push_settings();
                    app.run_command("mem");
                }
            }
            Event::UserEvent(UserEvent::Key(k)) => {
                match k.as_str() {
                    "new" | "reopen" | "bookmark" | "settings" | "zen" | "reader" | "dlpanel" | "zoomin" | "zoomout"
                    | "zoomreset" | "sidebar" | "split" => app.run_command(&k),
                    "close" => {
                        let id = app.active;
                        app.close_tab(id);
                    }
                    "reload" => {
                        if let Some(t) = app.active_tab() {
                            t.eval("location.reload()");
                        }
                    }
                    "focus" => {
                        let _ = app.chrome.focus();
                        let _ = app.chrome.evaluate_script("document.getElementById('url').focus()");
                    }
                    "next" => app.cycle(1),
                    "prev" => app.cycle(-1),
                    "palette" => app.show_palette(),
                    _ => {}
                }
                app.sync();
                app.save_session();
            }
            Event::UserEvent(UserEvent::Loading(id, on)) => {
                if let Some(i) = app.tab_index(id) {
                    app.tabs[i].loading = on;
                    if !on && app.tabs[i].url.starts_with("http") {
                        app.db.add_visit(&app.tabs[i].url, &app.tabs[i].title);
                    }
                }
                app.sync();
            }
            Event::UserEvent(UserEvent::Title(id, title)) => {
                if let Some(i) = app.tab_index(id) {
                    app.tabs[i].title = title;
                    if app.tabs[i].url.starts_with("http") {
                        app.db.set_title(&app.tabs[i].url, &app.tabs[i].title);
                    }
                }
                app.sync();
            }
            Event::UserEvent(UserEvent::Url(id, url)) => {
                if let Some(i) = app.tab_index(id) {
                    app.tabs[i].url = url;
                    app.tabs[i].title.clear();
                    app.tabs[i].blocked = 0;
                    app.tabs[i].net_blocked = 0;
                    if app.media == Some(app.tabs[i].id) {
                        app.media = None;
                        let _ = app.chrome.evaluate_script("setMedia(null)");
                    }
                }
                app.apply_zoom(id);
                app.sync();
            }
            Event::UserEvent(UserEvent::Wallpaper(id, data)) => {
                // Only the built-in start page may change the wallpaper.
                if app.tab_index(id).is_some_and(|i| app.tabs[i].url == START_URL) {
                    app.db.set("wallpaper", &data);
                }
            }
            Event::UserEvent(UserEvent::Ai(body)) => app.ai_request(&body),
            Event::UserEvent(UserEvent::AiPage(m, text)) => app.ai_send(m, text),
            Event::UserEvent(UserEvent::AiReply(out)) => ai::reply(&out),
            Event::UserEvent(UserEvent::DlProgress) => app.push_downloads(),
            Event::UserEvent(UserEvent::StoreInstall(id)) => {
                app.ext_action(&format!("install:{id}"));
            }
            Event::UserEvent(UserEvent::ExtDone(res)) => {
                app.ext_busy = false;
                match res {
                    Ok(name) => {
                        app.ext_restart = true;
                        app.toast(&format!("Установлено: {name}. Перезапустите Oxide"));
                    }
                    Err(e) => app.toast(&format!("Не удалось установить: {e}")),
                }
                app.push_extensions();
            }
            Event::UserEvent(UserEvent::Side(msg)) => {
                if msg == "ready" {
                    app.apply_look();
                    app.push_side();
                } else if let Some(id) = msg.strip_prefix("app:") {
                    app.toggle_app(id);
                } else if msg == "manage" {
                    app.toggle_apps();
                } else if msg == "collections" {
                    app.toggle_collections();
                } else if msg == "split" {
                    app.toggle_split();
                }
            }
            Event::UserEvent(UserEvent::Apps(msg)) => app.apps_action(&msg),
            Event::UserEvent(UserEvent::Collections(msg)) => app.col_action(&msg),
            Event::UserEvent(UserEvent::PaneFocus(id)) => {
                if let Some((l, r)) = app.split {
                    if (id == l || id == r) && id != app.active {
                        app.touch_active();
                        app.active = id;
                        app.sync();
                        app.save_session();
                    }
                }
            }
            Event::UserEvent(UserEvent::Extensions(msg)) => app.ext_action(&msg),
            Event::UserEvent(UserEvent::NetBlocked(id)) => {
                if let Some(i) = app.tab_index(id) {
                    app.tabs[i].net_blocked += 1;
                    if id == app.active {
                        let total = app.tabs[i].blocked + app.tabs[i].net_blocked;
                        let _ = app.chrome.evaluate_script(&format!("setBlocked({total})"));
                    }
                }
            }
            Event::UserEvent(UserEvent::AdCount(id, n)) => {
                if let Some(i) = app.tab_index(id) {
                    app.tabs[i].blocked = n;
                    if id == app.active {
                        let total = n + app.tabs[i].net_blocked;
                        let _ = app.chrome.evaluate_script(&format!("setBlocked({total})"));
                        app.push_extensions();
                    }
                }
            }
            Event::UserEvent(UserEvent::Tick) => app.tick(),
            Event::UserEvent(UserEvent::SleepVerdict(id, keep)) => {
                if !keep && id != app.active {
                    if let Some(i) = app.tab_index(id) {
                        app.tabs[i].view = None;
                        app.tabs[i].asleep = true;
                    }
                    app.sync();
                }
            }
            Event::UserEvent(UserEvent::MemInfo(text)) => {
                app.mem_text = text;
                app.push_settings();
            }
            Event::UserEvent(UserEvent::Sugg(msg)) => {
                if msg == "ready" {
                    app.push_sugg();
                } else if let Some(i) = msg.strip_prefix("pick:").and_then(|s| s.parse::<usize>().ok()) {
                    app.sugg_pick(i, None);
                } else if let Some(i) = msg.strip_prefix("hover:").and_then(|s| s.parse::<usize>().ok()) {
                    app.sugg_sel = i;
                }
            }
            Event::UserEvent(UserEvent::Downloads(msg)) => app.dl_action(&msg),
            Event::UserEvent(UserEvent::Media(id, state, title)) => {
                if state == 'x' {
                    if app.media == Some(id) {
                        app.media = None;
                        let _ = app.chrome.evaluate_script("setMedia(null)");
                    }
                } else {
                    app.media = Some(id);
                    let _ = app
                        .chrome
                        .evaluate_script(&format!("setMedia({}, {}, {})", id, json!(title), state == '1'));
                }
            }
            Event::UserEvent(UserEvent::BypassState(st)) => {
                // The window is up and running, so this start succeeded.
                app.db.set("boots", "0");
                if private::is_safe() {
                    app.window.set_title("Oxide — безопасный режим");
                }
                let _ = app.chrome.evaluate_script(&format!("setBypass('{st}')"));
            }
            Event::UserEvent(UserEvent::WarpDone(res)) => match res {
                Ok(()) => {
                    app.warp_busy = false;
                    #[cfg(feature = "warp")]
                    {
                        let restart = false;
                        app.db.set("warp", "1");
                        app.set_setting("bypassproxy", warp::PROXY);
                        if app.bypass_mode == "off" {
                            app.set_setting("bypass", "list");
                        }
                        app.bypass_dirty = restart;
                        app.push_settings();
                        app.toast(if restart { "WARP подключён. Перезапустите Oxide" } else { "WARP подключён" });
                    }
                }
                Err(e) => {
                    app.warp_busy = false;
                    // The client is stopped: do not leave sites pointed at a dead proxy.
                    #[cfg(feature = "warp")]
                    app.warp_off();
                    app.toast(&format!("WARP: {e}"));
                }
            },
            Event::UserEvent(UserEvent::DlStart(url, path)) => {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let id = app.dl_next;
                app.dl_next += 1;
                app.dl_items.push(DlItem { id, name: name.clone(), path, url, done: false, ok: false });
                let _ = app.chrome.evaluate_script(&format!("islandDl({}, 'run')", json!(name)));
                app.push_downloads();
            }
            Event::UserEvent(UserEvent::DlDone(url, path, ok)) => {
                let mut name = String::new();
                if let Some(d) = app.dl_items.iter_mut().rev().find(|d| d.url == url && !d.done) {
                    d.done = true;
                    d.ok = ok;
                    if let Some(p) = path {
                        d.name = std::path::Path::new(&p)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        d.path = p;
                    }
                    name = d.name.clone();
                }
                let state = if ok { "ok" } else { "fail" };
                let _ = app.chrome.evaluate_script(&format!("islandDl({}, '{state}')", json!(name)));
                app.push_downloads();
            }
            Event::UserEvent(UserEvent::Toast(msg)) => app.toast(&msg),
            Event::UserEvent(UserEvent::ToastExpire(g)) => {
                if g == app.toast_gen.get() {
                    *app.toast_view.borrow_mut() = None;
                }
            }
            Event::UserEvent(UserEvent::UpdateAvailable(v)) => {
                app.update_status = format!("Доступна версия {v}");
                app.update_version = Some(v.clone());
                if app.update_ready.is_none() && !app.installing && app.autoinstall {
                    app.toast(&format!("Доступна версия {v}. Скачиваю…"));
                    app.start_install();
                } else {
                    app.toast(&format!("Доступна версия {v}"));
                }
                app.push_settings();
                app.sync();
            }
            Event::UserEvent(UserEvent::UpdateInfo(msg, loud)) => {
                app.update_status = msg.clone();
                if loud {
                    app.toast(&msg);
                }
                app.push_settings();
            }
            Event::UserEvent(UserEvent::UpdateFailed(msg)) => {
                app.installing = false;
                app.restart_after = false;
                app.update_status = msg.clone();
                app.toast(&msg);
                app.push_settings();
                app.sync();
            }
            Event::UserEvent(UserEvent::UpdateReady(v)) => {
                // The new executable is already in place; it starts after a restart.
                app.installing = false;
                app.update_status = format!("Версия {v} установлена. Перезапустите Oxide");
                app.update_ready = Some(v);
                if app.restart_after {
                    let _ = app.proxy.send_event(UserEvent::Restart);
                } else {
                    app.toast("Обновление установлено. Нажмите «Перезапустить» вверху");
                }
                app.push_settings();
                app.sync();
            }
            Event::UserEvent(UserEvent::Restart) => {
                app.save_session();
                app.save_window();
                relaunch();
                *flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => app.relayout(),
            Event::WindowEvent { event: WindowEvent::CursorMoved { position, .. }, .. } => {
                edge = app.edge_at(position);
                app.window.set_cursor_icon(cursor_for(edge));
            }
            Event::WindowEvent {
                event: WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. },
                ..
            } => {
                if let Some(d) = edge {
                    let _ = app.window.drag_resize_window(d);
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                app.save_session();
                app.save_window();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

// ---------- small video window under the island ----------
thread_local!(static MINI: std::cell::Cell<Option<usize>> = Default::default());

fn extras_mini() -> Option<usize> {
    MINI.get()
}

fn raise(_view: &WebView) {
    #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
    extras::raise(_view);
}

const VIDEO_ON: &str = "(()=>{const v=[...document.querySelectorAll('video')].sort((a,b)=>b.clientWidth*b.clientHeight-a.clientWidth*a.clientHeight)[0];if(!v)return;v.dataset.rbMini=v.getAttribute('style')||'';v.style.cssText='position:fixed!important;left:0!important;top:0!important;width:100vw!important;height:100vh!important;z-index:2147483647!important;background:#000;object-fit:contain'})()";
const VIDEO_OFF: &str = "(()=>{const v=document.querySelector('video[data-rb-mini]');if(!v)return;v.setAttribute('style',v.dataset.rbMini);delete v.dataset.rbMini})()";
