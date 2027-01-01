//! Tab preview shown under a tab on hover. Pictures live only in memory.
use std::{cell::RefCell, collections::HashMap};
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows::core::HSTRING;
use wry::{raw_window_handle::HasWindowHandle, Rect, WebView, WebViewExtWindows};

thread_local! {
    static SHOTS: RefCell<HashMap<usize, String>> = Default::default();
    static POPUP: RefCell<Option<WebView>> = Default::default();
}

/// Remembers how a tab looks; call while it is still on screen.
pub fn capture(id: usize, view: &WebView) {
    unsafe {
        let Ok(core) = view.controller().CoreWebView2() else { return };
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |res, json: String| {
            let data = serde_json::from_str::<serde_json::Value>(&json).ok();
            if let Some(d) = data.as_ref().filter(|_| res.is_ok()).and_then(|v| v["data"].as_str()) {
                SHOTS.with(|s| s.borrow_mut().insert(id, d.to_string()));
            }
            Ok(())
        }));
        let _ = core.CallDevToolsProtocolMethod(
            &HSTRING::from("Page.captureScreenshot"),
            &HSTRING::from(r#"{"format":"jpeg","quality":35}"#),
            &handler,
        );
    }
}

pub fn forget(id: usize) {
    SHOTS.with(|s| s.borrow_mut().remove(&id));
}

pub fn hide() {
    POPUP.with(|p| p.borrow_mut().take());
}

pub fn show(window: &impl HasWindowHandle, bounds: Rect, id: usize, title: &str) {
    hide();
    let safe = title.replace('&', "&amp;").replace('<', "&lt;");
    let img = SHOTS.with(|s| s.borrow().get(&id).map(|d| format!("<img src=\"data:image/jpeg;base64,{d}\">"))).unwrap_or_default();
    let html = format!(
        "<meta charset=utf-8><style>body{{margin:0;background:#1d1d22;color:#eee;font:12px 'Segoe UI';overflow:hidden}}p{{margin:8px 10px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}img{{width:100%;height:150px;object-fit:cover;object-position:top}}</style><p>{safe}</p>{img}"
    );
    let height = if img.is_empty() { 32.0 } else { 182.0 };
    let bounds = Rect { size: wry::dpi::LogicalSize::new(260.0, height).into(), ..bounds };
    let view = crate::new_builder().with_bounds(bounds).with_focused(false).with_html(html).build_as_child(window).ok();
    if let Some(v) = &view {
        crate::extras::round(v);
    }
    POPUP.with(|p| *p.borrow_mut() = view);
}
