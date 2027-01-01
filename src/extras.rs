//! Rounded popup corners and full-page screenshots (both need direct WebView2 access).
use std::ffi::c_void;
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows::core::HSTRING;
use wry::{WebView, WebViewExtWindows};

#[link(name = "gdi32")]
extern "system" {
    fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> *mut c_void;
    fn CreateRectRgn(l: i32, t: i32, r: i32, b: i32) -> *mut c_void;
    fn GetRgnBox(rgn: *mut c_void, rect: *mut [i32; 4]) -> i32;
    fn DeleteObject(o: *mut c_void) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn GetClientRect(hwnd: *mut c_void, rect: *mut [i32; 4]) -> i32;
    fn GetWindowRgn(hwnd: *mut c_void, rgn: *mut c_void) -> i32;
    fn SetWindowRgn(hwnd: *mut c_void, rgn: *mut c_void, redraw: i32) -> i32;
}

/// Clips the popup to a rounded rectangle; does nothing while its size is unchanged.
pub fn round(view: &WebView) {
    unsafe {
        let mut parent = Default::default();
        if view.controller().ParentWindow(&mut parent).is_err() {
            return;
        }
        let hwnd = parent.0 as *mut c_void;
        let mut size = [0i32; 4];
        if GetClientRect(hwnd, &mut size) == 0 {
            return;
        }
        let current = CreateRectRgn(0, 0, 0, 0);
        let mut old = [0i32; 4];
        let has = GetWindowRgn(hwnd, current) != 0 && GetRgnBox(current, &mut old) != 0;
        DeleteObject(current);
        if has && (old[2] - size[2]).abs() <= 1 && (old[3] - size[3]).abs() <= 1 {
            return;
        }
        // The system owns the region after this call.
        SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, size[2] + 1, size[3] + 1, 24, 24), 1);
    }
}

/// Puts a child webview above its siblings without focusing it.
pub fn raise(view: &WebView) {
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowPos(h: *mut c_void, after: *mut c_void, x: i32, y: i32, w: i32, height: i32, flags: u32) -> i32;
    }
    unsafe {
        let mut parent = Default::default();
        if view.controller().ParentWindow(&mut parent).is_ok() {
            SetWindowPos(parent.0 as *mut c_void, std::ptr::null_mut(), 0, 0, 0, 0, 0x13);
        }
    }
}

fn decode(text: &str) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(text.len() / 4 * 3), 0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Saves the whole page as a PNG in Downloads and reports the result.
pub fn screenshot(view: &WebView, done: impl Fn(&str) + 'static) {
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let path = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default())
        .join("Downloads")
        .join(format!("oxide-{time}.png"));
    unsafe {
        let Ok(core) = view.controller().CoreWebView2() else { return };
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |res, json: String| {
            let data = serde_json::from_str::<serde_json::Value>(&json).ok();
            let saved = res.is_ok()
                && data
                    .as_ref()
                    .and_then(|v| v["data"].as_str())
                    .is_some_and(|d| std::fs::write(&path, decode(d)).is_ok());
            done(if saved { "Снимок сохранён в «Загрузки»" } else { "Не удалось снять страницу" });
            Ok(())
        }));
        let _ = core.CallDevToolsProtocolMethod(
            &HSTRING::from("Page.captureScreenshot"),
            &HSTRING::from(r#"{"format":"png","captureBeyondViewport":true}"#),
            &handler,
        );
    }
}

// ---------- download progress, pause, cancel ----------
use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2DownloadOperation, ICoreWebView2_4};
use webview2_com::{BytesReceivedChangedEventHandler, DownloadStartingEventHandler};
use windows::core::{Interface, PWSTR};

struct Op {
    url: String,
    op: ICoreWebView2DownloadOperation,
    paused: bool,
    shown: i64,
}

thread_local!(static OPS: std::cell::RefCell<Vec<Op>> = Default::default());

fn bytes(op: &ICoreWebView2DownloadOperation) -> (i64, i64) {
    let (mut got, mut total) = (0i64, 0i64);
    unsafe {
        let _ = op.BytesReceived(&mut got);
        let _ = op.TotalBytesToReceive(&mut total);
    }
    (got, total)
}

/// Watches the downloads of a tab next to wry's own handlers.
pub fn watch_downloads(view: &WebView, changed: impl Fn() + Clone + 'static) {
    unsafe {
        let Ok(core) = view.controller().CoreWebView2().and_then(|c| c.cast::<ICoreWebView2_4>()) else { return };
        let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let op = args.DownloadOperation()?;
            let mut uri = PWSTR::null();
            op.Uri(&mut uri)?;
            let url = webview2_com::take_pwstr(uri);
            let (changed, key) = (changed.clone(), url.clone());
            let progress = BytesReceivedChangedEventHandler::create(Box::new(move |op, _| {
                let Some(op) = op else { return Ok(()) };
                let (got, total) = bytes(&op);
                // Redraw once per percent, or per megabyte when the size is unknown.
                let step = if total > 0 { got * 100 / total } else { got >> 20 };
                let fresh = OPS.with(|o| {
                    o.borrow_mut().iter_mut().rev().find(|d| d.url == key).is_some_and(|d| std::mem::replace(&mut d.shown, step) != step)
                });
                if fresh {
                    changed();
                }
                Ok(())
            }));
            let mut token = Default::default();
            op.add_BytesReceivedChanged(&progress, &mut token)?;
            OPS.with(|o| o.borrow_mut().push(Op { url, op, paused: false, shown: -1 }));
            Ok(())
        }));
        let mut token = Default::default();
        let _ = core.add_DownloadStarting(&handler, &mut token);
    }
}

/// (percent or -1, received megabytes, paused)
pub fn download_status(url: &str) -> Option<(i64, f64, bool)> {
    OPS.with(|o| {
        o.borrow().iter().rev().find(|d| d.url == url).map(|d| {
            let (got, total) = bytes(&d.op);
            (if total > 0 { got * 100 / total } else { -1 }, got as f64 / 1_048_576.0, d.paused)
        })
    })
}

pub fn download_control(url: &str, cancel: bool) {
    OPS.with(|o| {
        if let Some(d) = o.borrow_mut().iter_mut().rev().find(|d| d.url == url) {
            unsafe {
                if cancel {
                    let _ = d.op.Cancel();
                } else if d.paused {
                    d.paused = d.op.Resume().is_err();
                } else {
                    d.paused = d.op.Pause().is_ok();
                }
            }
        }
    });
}

/// Clears cookies, site storage, cache and history. Saved passwords are kept.
pub fn wipe(view: &WebView, done: impl Fn(&str) + 'static) -> bool {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS(
        COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0
            | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0
            | COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY.0,
    );
    let handler = webview2_com::ClearBrowsingDataCompletedHandler::create(Box::new(move |res| {
        done(if res.is_ok() { "Следы очищены, пароли сохранены" } else { "Не всё удалось очистить" });
        Ok(())
    }));
    unsafe {
        view.controller()
            .CoreWebView2()
            .and_then(|c| c.cast::<ICoreWebView2_13>())
            .and_then(|c| c.Profile())
            .and_then(|p| p.cast::<ICoreWebView2Profile2>())
            .and_then(|p| p.ClearBrowsingData(kinds, &handler))
            .is_ok()
    }
}
