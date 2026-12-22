//! Loads unpacked extensions into the WebView2 profile (Chrome extensions and compatible ones).
//! Compiled only with the `chrome-ext` cargo feature, because it talks to WebView2 directly.

use std::path::PathBuf;
use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Profile7, ICoreWebView2_13};
use webview2_com::{
    BrowserExtensionRemoveCompletedHandler, ProfileAddBrowserExtensionCompletedHandler,
    ProfileGetBrowserExtensionsCompletedHandler,
};
use windows::core::{Interface, HSTRING};
use wry::WebViewExtWindows;

/// Makes the profile contain exactly the given extensions: removes what is installed, adds the enabled ones.
pub fn sync(view: &wry::WebView, enabled: Vec<PathBuf>) {
    unsafe {
        let Ok(core) = (unsafe { view.controller().CoreWebView2() }) else { return };
        let Ok(core13) = core.cast::<ICoreWebView2_13>() else { return };
        let Ok(profile) = core13.Profile() else { return };
        let Ok(p7) = profile.cast::<ICoreWebView2Profile7>() else { return };
        let adder = p7.clone();
        let get = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_res, list| {
            if let Some(list) = list {
                let mut count = 0u32;
                list.Count(&mut count)?;
                for i in 0..count {
                    let ext = list.GetValueAtIndex(i)?;
                    let done = BrowserExtensionRemoveCompletedHandler::create(Box::new(|_| Ok(())));
                    let _ = ext.Remove(&done);
                }
            }
            for p in &enabled {
                let h = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(|_res, _ext| Ok(())));
                let _ = adder.AddBrowserExtension(&HSTRING::from(p.to_string_lossy().as_ref()), &h);
            }
            Ok(())
        }));
        let _ = p7.GetBrowserExtensions(&get);
    }
}
