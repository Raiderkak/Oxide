//! Cancels requests to ad and tracker hosts before they leave the machine (WebView2 only).
//! Compiled with the `netblock` cargo feature.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Settings4, ICoreWebView2_2, COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
};
use webview2_com::{take_pwstr, WebResourceRequestedEventHandler};
use windows::core::{w, Interface, PWSTR};
use wry::WebViewExtWindows;

/// A host is blocked if it equals one of these or is a subdomain of it.
const HOSTS: &[&str] = &[
    "doubleclick.net", "googlesyndication.com", "googleadservices.com", "googletagservices.com",
    "googletagmanager.com", "google-analytics.com", "adservice.google.com", "amazon-adsystem.com",
    "adnxs.com", "adsrvr.org", "criteo.com", "criteo.net", "taboola.com", "outbrain.com",
    "pubmatic.com", "rubiconproject.com", "openx.net", "casalemedia.com", "indexww.com",
    "smartadserver.com", "adform.net", "bidswitch.net", "sharethrough.com", "3lift.com",
    "teads.tv", "moatads.com", "adsafeprotected.com", "doubleverify.com", "scorecardresearch.com",
    "quantserve.com", "hotjar.com", "mc.yandex.ru", "an.yandex.ru", "adfox.ru", "adriver.ru",
    "top-fwz1.mail.ru", "ad.mail.ru", "mytarget.ru", "popads.net", "popcash.net",
    "propellerads.com", "onclickads.net", "exoclick.com", "juicyads.com", "mgid.com",
    "revcontent.com", "adroll.com", "serving-sys.com", "zedo.com", "yieldmo.com",
];

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(|c| matches!(c, '/' | '?' | '#')).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?;
    Some(host.to_ascii_lowercase())
}

const LIST_URL: &str = "https://easylist.to/easylist/easylist.txt";

fn list_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var("APPDATA").ok()?).join("Oxide").join("easylist.txt"))
}

/// Only plain `||domain^` rules are used; path and cosmetic rules are skipped.
fn parse(text: &str) -> HashSet<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("||")?.strip_suffix('^'))
        .filter(|d| d.contains('.') && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        .map(|d| d.to_ascii_lowercase())
        .collect()
}

/// The cached copy of EasyList. A copy older than three days is refreshed in the background
/// and used from the next start.
fn easylist() -> &'static HashSet<String> {
    static LIST: OnceLock<HashSet<String>> = OnceLock::new();
    LIST.get_or_init(|| {
        let Some(path) = list_path() else { return HashSet::new() };
        let list = std::fs::read_to_string(&path).map(|t| parse(&t)).unwrap_or_default();
        let fresh = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map_or(false, |age| age < Duration::from_secs(3 * 24 * 3600));
        if !fresh {
            std::thread::spawn(move || {
                let Ok(response) = ureq::get(LIST_URL).timeout(Duration::from_secs(60)).call() else { return };
                let Ok(text) = response.into_string() else { return };
                if !parse(&text).is_empty() {
                    let _ = std::fs::write(path, text);
                }
            });
        }
        list
    })
}

fn is_ad(host: &str) -> bool {
    let list = easylist();
    let mut rest = host;
    loop {
        if HOSTS.contains(&rest) || list.contains(rest) {
            return true;
        }
        match rest.split_once('.') {
            Some((_, tail)) => rest = tail,
            None => return false,
        }
    }
}

/// Turns on the password manager and form autofill built into the engine.
pub fn enable_passwords(view: &wry::WebView) -> windows::core::Result<()> {
    unsafe {
        let settings = view.controller().CoreWebView2()?.Settings()?.cast::<ICoreWebView2Settings4>()?;
        settings.SetIsPasswordAutosaveEnabled(true)?;
        settings.SetIsGeneralAutofillEnabled(true)?;
    }
    Ok(())
}

/// Installs the request filter. `off` lists the sites where the user disabled blocking.
pub fn attach(
    view: &wry::WebView,
    off: Vec<String>,
    on_block: Box<dyn Fn()>,
) -> windows::core::Result<()> {
    unsafe {
        let core = view.controller().CoreWebView2()?;
        let env = core.cast::<ICoreWebView2_2>()?.Environment()?;
        core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
            let Some(args) = args else { return Ok(()) };
            // The page the user opened is never blocked, only what it loads.
            let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
            args.ResourceContext(&mut context)?;
            if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
                return Ok(());
            }
            let mut uri = PWSTR::null();
            args.Request()?.Uri(&mut uri)?;
            if !host_of(&take_pwstr(uri)).map_or(false, |h| is_ad(&h)) {
                return Ok(());
            }
            if let Some(page) = sender {
                let mut source = PWSTR::null();
                page.Source(&mut source)?;
                if let Some(h) = host_of(&take_pwstr(source)) {
                    // The list holds hosts as the page script reports them, with or without "www.".
                    let bare = h.trim_start_matches("www.");
                    if off.iter().any(|o| o.trim_start_matches("www.") == bare) {
                        return Ok(());
                    }
                }
            }
            let response = env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?;
            args.SetResponse(&response)?;
            on_block();
            Ok(())
        }));
        let mut token = Default::default();
        core.add_WebResourceRequested(&handler, &mut token)?;
    }
    Ok(())
}
