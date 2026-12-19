#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod db;
mod updater;

use db::Db;
use serde_json::{json, Value};
use std::path::PathBuf;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Icon, Window, WindowBuilder},
};
use wry::{
    dpi::{LogicalPosition, LogicalSize as WSize},
    PageLoadEvent, Rect, WebView, WebViewBuilder,
};

const SIDEBAR_FULL: f64 = 240.0;
const SIDEBAR_COMPACT: f64 = 64.0;
const TOOLBAR_H: f64 = 56.0;
const PALETTE_W: f64 = 600.0;
const PALETTE_H: f64 = 400.0;
const BG: (u8, u8, u8, u8) = (14, 14, 16, 255);
// Internal address of the built-in start page (rendered from ui/start.html).
const START_URL: &str = "oxide://start";
const DEFAULT_HOME: &str = START_URL;
const START_HTML: &str = include_str!("../ui/start.html");

// Right mouse button drag: left = back, right = forward, up = top, down = bottom.
const GESTURES_JS: &str = r##"
(() => {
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
  const css = [
    'ins.adsbygoogle', '[id^="google_ads"]', '[data-ad-slot]', '[data-google-query-id]',
    'iframe[src*="doubleclick"]', 'iframe[src*="googlesyndication"]', 'iframe[src*="adservice"]',
    '.ad-banner', '.adsbox', '.ad-container', '.advertisement', '#ad-wrapper'
  ].join(',');
  const style = document.createElement('style');
  style.textContent = css + '{display:none!important}';
  (document.head || document.documentElement).appendChild(style);
  const bad = /doubleclick\.net|googlesyndication|googleadservices|adservice\.google|taboola|outbrain|adnxs|criteo|pubmatic|rubiconproject|moatads|amazon-adsystem/i;
  new MutationObserver(list => {
    for (const m of list) for (const n of m.addedNodes) {
      if ((n.tagName === 'SCRIPT' || n.tagName === 'IFRAME') && bad.test(n.src || '')) n.remove();
    }
  }).observe(document.documentElement, { childList: true, subtree: true });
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

const SIDEBAR_HTML: &str = include_str!("../ui/sidebar.html");
const TOOLBAR_HTML: &str = include_str!("../ui/toolbar.html");
const PALETTE_HTML: &str = include_str!("../ui/palette.html");

// Injected into every page: keyboard focus lives inside webviews,
// so the window itself never sees these key presses.
const HOTKEYS_JS: &str = r#"
window.addEventListener('keydown', e => {
  if (!e.ctrlKey || e.altKey) return;
  const k = e.key.toLowerCase();
  let a = null;
  if (k === 't') a = e.shiftKey ? 'reopen' : 'new';
  else if (k === 'tab') a = e.shiftKey ? 'prev' : 'next';
  else if (k === 'f' && e.shiftKey) a = 'zen';
  else if (k === 'e' && e.shiftKey) a = 'reader';
  else a = { w: 'close', l: 'focus', r: 'reload', k: 'palette', d: 'bookmark', b: 'sidebar' }[k];
  if (a) { e.preventDefault(); window.ipc.postMessage('hk:' + a); }
}, true);
"#;

// (id, label) shown in the command palette
const COMMANDS: &[(&str, &str)] = &[
    ("new", "Новая вкладка"),
    ("reopen", "Вернуть закрытую вкладку"),
    ("bookmark", "Добавить или убрать закладку"),
    ("sidebar", "Свернуть или развернуть панель"),
    ("downloads", "Открыть папку загрузок"),
    ("checkupdate", "Проверить обновления"),
    ("homestart", "Домашняя страница: стартовая"),
    ("home", "Сделать эту страницу домашней"),
    ("clearhistory", "Очистить историю"),
    ("engine:duckduckgo", "Поисковик: DuckDuckGo"),
    ("engine:google", "Поисковик: Google"),
    ("engine:yandex", "Поисковик: Яндекс"),
    ("engine:bing", "Поисковик: Bing"),
    ("reader", "Режим чтения"),
    ("zen", "Режим фокуса (Ctrl+Shift+F)"),
    ("adblock", "Блокировка рекламы: вкл или выкл"),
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
    Sidebar(String),
    Toolbar(String),
    Palette(String),
    Key(String),
    Title(usize, String),
    Url(usize, String),
    Loading(usize, bool),
    Toast(String),
    UpdateAvailable(String),
    UpdateReady(String),
}

struct Tab {
    id: usize,
    /// None until the tab is first selected (lazy loading saves memory).
    view: Option<WebView>,
    title: String,
    url: String,
    loading: bool,
}

impl Tab {
    fn show(&self, on: bool) {
        if let Some(v) = &self.view {
            let _ = v.set_visible(on);
        }
    }
    fn display_title(&self) -> String {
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
        "yandex" => "https://yandex.ru/search/?text=",
        "bing" => "https://www.bing.com/search?q=",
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

fn open_tab(
    window: &Window,
    proxy: &EventLoopProxy<UserEvent>,
    id: usize,
    url: &str,
    bounds: Rect,
    adblock: bool,
    start: &str,
) -> wry::Result<WebView> {
    let (p1, p2, p3, p4, p5, p6) = (
        proxy.clone(),
        proxy.clone(),
        proxy.clone(),
        proxy.clone(),
        proxy.clone(),
        proxy.clone(),
    );
    let script = format!("window.__rbAdblock={adblock};\nwindow.__rbStart={start};\n{HOTKEYS_JS}\n{GESTURES_JS}\n{ADBLOCK_JS}");
    let builder = WebViewBuilder::new()
        .with_bounds(bounds)
        .with_background_color(BG)
        .with_initialization_script(&script)
        // Web pages can call ipc too, so accept only a fixed set of hotkey actions.
        .with_ipc_handler(move |req| {
            if let Some(k) = req.body().strip_prefix("hk:") {
                if matches!(
                    k,
                    "new" | "close" | "focus" | "reload" | "next" | "prev" | "palette" | "bookmark"
                        | "sidebar" | "reopen" | "zen" | "reader"
                ) {
                    let _ = p1.send_event(UserEvent::Key(k.to_string()));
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
        .with_download_started_handler(move |_url, _path| {
            let _ = p5.send_event(UserEvent::Toast("Скачивание началось".to_string()));
            true
        })
        .with_download_completed_handler(move |_url, path, ok| {
            let name = path
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .unwrap_or_default();
            let msg = if ok {
                format!("Скачано: {name}")
            } else {
                "Не удалось скачать файл".to_string()
            };
            let _ = p6.send_event(UserEvent::Toast(msg));
        });
    let builder = if url == START_URL {
        builder.with_html(START_HTML)
    } else {
        builder.with_url(url)
    };
    builder.build_as_child(window)
}

// ---------- app state ----------

struct App {
    window: Window,
    proxy: EventLoopProxy<UserEvent>,
    sidebar: WebView,
    toolbar: WebView,
    palette: Option<WebView>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    closed: Vec<String>,
    sw: f64,
    accent: String,
    engine: String,
    home: String,
    db: Db,
    theme: String,
    adblock: bool,
    zen: bool,
    update_version: Option<String>,
}

impl App {
    fn size(&self) -> (f64, f64) {
        let s = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        (s.width, s.height)
    }

    /// (sidebar width, toolbar height) currently taken by the browser chrome.
    fn chrome(&self) -> (f64, f64) {
        if self.zen {
            (0.0, 0.0)
        } else {
            (self.sw, TOOLBAR_H)
        }
    }

    fn content_rect(&self) -> Rect {
        let (w, h) = self.size();
        let (sw, th) = self.chrome();
        rect(sw, th, (w - sw).max(0.0), (h - th).max(0.0))
    }

    fn palette_rect(&self) -> Rect {
        let (w, h) = self.size();
        let (sw, th) = self.chrome();
        let rest = (w - sw).max(0.0);
        let pw = PALETTE_W.min(rest - 40.0).max(300.0);
        let ph = PALETTE_H.min(h - th - 60.0).max(200.0);
        rect(sw + (rest - pw) / 2.0, th + 36.0, pw, ph)
    }

    fn relayout(&self) {
        let (w, h) = self.size();
        let rest = (w - self.sw).max(0.0);
        let _ = self.sidebar.set_bounds(rect(0.0, 0.0, self.sw, h));
        let _ = self.toolbar.set_bounds(rect(self.sw, 0.0, rest, TOOLBAR_H));
        let c = self.content_rect();
        for t in &self.tabs {
            if let Some(v) = &t.view {
                let _ = v.set_bounds(c);
            }
        }
        if let Some(p) = &self.palette {
            let _ = p.set_bounds(self.palette_rect());
        }
    }

    // ----- tabs -----

    fn tab_index(&self, id: usize) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    fn show_active(&self) {
        for t in &self.tabs {
            t.show(t.id == self.active);
        }
    }

    fn ensure_view(&mut self, id: usize) {
        let Some(i) = self.tab_index(id) else { return };
        if self.tabs[i].view.is_some() {
            return;
        }
        let bounds = self.content_rect();
        let url = self.tabs[i].url.clone();
        let start = if url == START_URL {
            json!({
                "search": search_url(&self.engine, ""),
                "sites": self.db.top_sites(12),
                "accent": accent_hex(&self.accent).unwrap_or("#8b7cf6"),
                "theme": self.theme,
            })
            .to_string()
        } else {
            "null".to_string()
        };
        if let Ok(v) = open_tab(&self.window, &self.proxy, id, &url, bounds, self.adblock, &start) {
            self.tabs[i].view = Some(v);
        }
    }

    fn new_tab(&mut self, url: &str) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            view: None,
            title: String::new(),
            url: url.to_string(),
            loading: false,
        });
        self.active = id;
        self.ensure_view(id);
        self.show_active();
    }

    fn close_tab(&mut self, id: usize) {
        let Some(pos) = self.tab_index(id) else { return };
        let t = self.tabs.remove(pos);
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
        }
    }

    fn select(&mut self, id: usize) {
        if self.tab_index(id).is_some() {
            self.active = id;
            self.ensure_view(id);
            self.show_active();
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
        let loaded = match self.active_tab().and_then(|t| t.view.as_ref()) {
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
            .map(|t| {
                let title = t.display_title();
                json!({ "id": t.id, "title": title, "url": t.url, "loading": t.loading })
            })
            .collect();
        let _ = self
            .sidebar
            .evaluate_script(&format!("setTabs({}, {})", json!(list), self.active));
        if let Some(t) = self.active_tab() {
            let _ = self.toolbar.evaluate_script(&format!("setUrl({})", json!(if t.url == START_URL { "" } else { t.url.as_str() })));
            let _ = self.toolbar.evaluate_script(&format!("setLoading({})", t.loading));
            let _ = self
                .toolbar
                .evaluate_script(&format!("setStarred({})", self.db.is_bookmarked(&t.url)));
        }
    }

    fn apply_accent(&self) {
        let Some(hex) = accent_hex(&self.accent) else { return };
        let js = format!("setAccent('{hex}')");
        let _ = self.sidebar.evaluate_script(&js);
        let _ = self.toolbar.evaluate_script(&js);
        if let Some(p) = &self.palette {
            let _ = p.evaluate_script(&js);
        }
    }

    fn apply_theme(&self) {
        let js = format!("setTheme('{}')", self.theme);
        let _ = self.sidebar.evaluate_script(&js);
        let _ = self.toolbar.evaluate_script(&js);
        if let Some(p) = &self.palette {
            let _ = p.evaluate_script(&js);
        }
    }

    fn apply_look(&self) {
        self.apply_accent();
        self.apply_theme();
    }

    fn apply_compact(&self) {
        let _ = self
            .sidebar
            .evaluate_script(&format!("setCompact({})", self.sw < SIDEBAR_FULL));
    }

    fn toast(&self, msg: &str) {
        let _ = self.sidebar.evaluate_script(&format!("toast({})", json!(msg)));
    }

    fn save_session(&self) {
        let urls: Vec<String> = self.tabs.iter().map(|t| t.url.clone()).collect();
        let idx = self.tab_index(self.active).unwrap_or(0);
        self.db.save_session(&urls, idx);
    }

    // ----- bookmarks -----

    fn toggle_bookmark(&self) {
        let Some(t) = self.active_tab() else { return };
        if !t.url.starts_with("http") {
            return;
        }
        let title = t.display_title();
        let on = self.db.toggle_bookmark(&t.url, &title);
        let _ = self.toolbar.evaluate_script(&format!("setStarred({on})"));
        self.toast(if on { "Закладка добавлена" } else { "Закладка удалена" });
    }

    // ----- palette -----

    fn show_palette(&mut self) {
        if self.palette.is_some() {
            return;
        }
        let p = self.proxy.clone();
        let bounds = self.palette_rect();
        // Created on demand so it is always on top of the page views.
        self.palette = WebViewBuilder::new()
            .with_bounds(bounds)
            .with_background_color(BG)
            .with_html(PALETTE_HTML)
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
        if let Some(v) = &self.update_version {
            let label = format!("Обновить Oxide до {v}");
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
            "sidebar" => {
                self.sw = if self.sw >= SIDEBAR_FULL { SIDEBAR_COMPACT } else { SIDEBAR_FULL };
                self.relayout();
                self.apply_compact();
            }
            "downloads" => {
                let _ = std::process::Command::new("explorer").arg(downloads_dir()).spawn();
            }
            "home" => {
                if let Some(t) = self.active_tab() {
                    if t.url.starts_with("http") {
                        let u = t.url.clone();
                        self.db.set("home", &u);
                        self.home = u;
                        self.toast("Домашняя страница сохранена");
                    }
                }
            }
            "checkupdate" => {
                self.toast("Проверяю обновления…");
                let p = self.proxy.clone();
                std::thread::spawn(move || match updater::latest_version() {
                    Some(v) => {
                        let _ = p.send_event(UserEvent::UpdateAvailable(v));
                    }
                    None => {
                        let _ = p.send_event(UserEvent::Toast(updater::no_update_message()));
                    }
                });
            }
            "update" => {
                self.toast("Скачиваю обновление…");
                let p = self.proxy.clone();
                std::thread::spawn(move || match updater::apply() {
                    Ok(v) => {
                        let _ = p.send_event(UserEvent::UpdateReady(v));
                    }
                    Err(e) => {
                        let _ = p.send_event(UserEvent::Toast(format!("Не удалось обновить: {e}")));
                    }
                });
            }
            "reader" => {
                if let Some(t) = self.active_tab() {
                    t.eval(READER_JS);
                }
            }
            "zen" => {
                self.zen = !self.zen;
                let _ = self.sidebar.set_visible(!self.zen);
                let _ = self.toolbar.set_visible(!self.zen);
                self.relayout();
            }
            "adblock" => {
                self.adblock = !self.adblock;
                self.db.set("adblock", if self.adblock { "on" } else { "off" });
                self.toast(if self.adblock {
                    "Блокировка включена в новых вкладках"
                } else {
                    "Блокировка выключена в новых вкладках"
                });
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
            other => {
                if let Some(e) = other.strip_prefix("engine:") {
                    self.engine = e.to_string();
                    self.db.set("engine", e);
                    self.toast("Поисковик изменён");
                } else if let Some(t) = other.strip_prefix("theme:") {
                    if matches!(t, "auto" | "dark" | "light") {
                        self.theme = t.to_string();
                        self.db.set("theme", t);
                        self.apply_theme();
                    }
                } else if let Some(a) = other.strip_prefix("accent:") {
                    if accent_hex(a).is_some() {
                        self.accent = a.to_string();
                        self.db.set("accent", a);
                        self.apply_accent();
                    }
                }
            }
        }
    }
}

fn main() -> wry::Result<()> {
    let db = Db::open().expect("cannot open database");
    let engine = db.get("engine").unwrap_or_else(|| "duckduckgo".to_string());
    let home = db.get("home").unwrap_or_else(|| DEFAULT_HOME.to_string());
    let accent = db.get("accent").unwrap_or_else(|| "violet".to_string());
    let theme = db.get("theme").unwrap_or_else(|| "auto".to_string());
    let adblock = db.get("adblock").as_deref() != Some("off");
    let (saved_urls, saved_active) = db.load_session();

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let icon = Icon::from_rgba(include_bytes!("../assets/icon_64.rgba").to_vec(), 64, 64).ok();
    let window = WindowBuilder::new()
        .with_title("Oxide")
        .with_window_icon(icon)
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .build(&event_loop)
        .unwrap();

    let p = proxy.clone();
    let sidebar = WebViewBuilder::new()
        .with_bounds(rect(0.0, 0.0, SIDEBAR_FULL, 800.0))
        .with_background_color(BG)
        .with_html(SIDEBAR_HTML)
        .with_initialization_script(HOTKEYS_JS)
        .with_ipc_handler(move |req| {
            let body = req.body().to_string();
            let ev = if body.starts_with("hk:") {
                UserEvent::Key(body[3..].to_string())
            } else {
                UserEvent::Sidebar(body)
            };
            let _ = p.send_event(ev);
        })
        .build_as_child(&window)?;

    let p = proxy.clone();
    let toolbar = WebViewBuilder::new()
        .with_bounds(rect(SIDEBAR_FULL, 0.0, 800.0, TOOLBAR_H))
        .with_background_color(BG)
        .with_html(TOOLBAR_HTML)
        .with_initialization_script(HOTKEYS_JS)
        .with_ipc_handler(move |req| {
            let body = req.body().to_string();
            let ev = if body.starts_with("hk:") {
                UserEvent::Key(body[3..].to_string())
            } else {
                UserEvent::Toolbar(body)
            };
            let _ = p.send_event(ev);
        })
        .build_as_child(&window)?;

    let mut app = App {
        window,
        proxy,
        sidebar,
        toolbar,
        palette: None,
        tabs: Vec::new(),
        active: 0,
        next_id: 1,
        closed: Vec::new(),
        sw: SIDEBAR_FULL,
        accent,
        engine,
        home,
        db,
        theme,
        adblock,
        zen: false,
        update_version: None,
    };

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
        });
        if i == idx {
            app.active = id;
        }
    }
    let a = app.active;
    app.ensure_view(a);
    app.show_active();
    app.relayout();

    // Quiet update check a few seconds after start.
    {
        let p = app.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(6));
            if let Some(v) = updater::latest_version() {
                let _ = p.send_event(UserEvent::UpdateAvailable(v));
            }
        });
    }

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Sidebar(msg)) => {
                if msg == "new" {
                    app.run_command("new");
                } else if let Some(id) = msg.strip_prefix("select:").and_then(|s| s.parse::<usize>().ok()) {
                    app.select(id);
                } else if let Some(id) = msg.strip_prefix("close:").and_then(|s| s.parse::<usize>().ok()) {
                    app.close_tab(id);
                } else if msg == "ready" {
                    app.apply_look();
                    app.apply_compact();
                }
                app.sync();
                app.save_session();
            }
            Event::UserEvent(UserEvent::Toolbar(msg)) => {
                match msg.as_str() {
                    "back" => {
                        if let Some(t) = app.active_tab() {
                            t.eval("history.back()");
                        }
                    }
                    "forward" => {
                        if let Some(t) = app.active_tab() {
                            t.eval("history.forward()");
                        }
                    }
                    "reload" => {
                        if let Some(t) = app.active_tab() {
                            t.eval("location.reload()");
                        }
                    }
                    "bookmark" => app.toggle_bookmark(),
                    "ready" => {
                        app.apply_look();
                        app.sync();
                    }
                    m if m.starts_with("go:") => app.navigate(&m[3..]),
                    _ => {}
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
            Event::UserEvent(UserEvent::Key(k)) => {
                match k.as_str() {
                    "new" | "reopen" | "sidebar" | "bookmark" | "zen" | "reader" => app.run_command(&k),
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
                        let _ = app.toolbar.focus();
                        let _ = app.toolbar.evaluate_script("document.getElementById('url').focus()");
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
                }
                app.sync();
            }
            Event::UserEvent(UserEvent::UpdateAvailable(v)) => {
                app.toast(&format!("Доступна версия {v}. Ctrl+K, затем «Обновить Oxide»"));
                app.update_version = Some(v);
            }
            Event::UserEvent(UserEvent::UpdateReady(_)) => {
                // The new executable is already in place: save state and start it.
                app.save_session();
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Toast(msg)) => app.toast(&msg),
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => app.relayout(),
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                app.save_session();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}
