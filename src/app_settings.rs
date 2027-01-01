use super::*;

impl App {
    pub(crate) fn settings_state(&self) -> Value {
        let home_start = self.home == START_URL;
        let home_url = if home_start { "" } else { self.home.as_str() };
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "theme": self.theme,
            "accent": self.accent,
            "engine": self.engine,
            "homeStart": home_start,
            "homeUrl": home_url,
            "restore": self.restore,
            "ua": self.db.get("ua").unwrap_or_else(|| "default".to_string()),
            "adblock": self.adblock,
            "gestures": self.gestures,
            "autoupdate": self.autoupdate,
            "sleep": self.sleep_minutes,
            "mem": self.mem_text,
            "autoinstall": self.autoinstall,
            "sidebar": self.side_on,
            "updateReady": self.update_ready,
            "bypass": self.bypass_mode,
            "bypassProxy": self.bypass_proxy,
            "bypassHosts": self.bypass_hosts,
            "bypassDirty": self.bypass_dirty,
            "warpOn": self.db.get("warp").as_deref() == Some("1") && self.bypass_proxy == "socks5://127.0.0.1:25344",
            "warpBusy": self.warp_busy,
            "update": self.update_version,
            "status": self.update_status,
        })
    }

    /// The page of the settings tab, if it is open and awake.
    pub(crate) fn settings_view(&self) -> Option<&WebView> {
        self.tabs.iter().find(|t| t.url == SETTINGS_URL).and_then(|t| t.view.as_ref())
    }

    pub(crate) fn push_settings(&self) {
        if let Some(p) = self.settings_view() {
            let _ = p.evaluate_script(&format!("setState({})", self.settings_state()));
        }
    }

    /// The settings tab is an ordinary tab with a local page; it is built like any other tab view.
    pub(crate) fn open_settings_view(&self, bounds: Rect) -> Option<WebView> {
        let p = self.proxy.clone();
        new_builder()
            .with_bounds(bounds)
            .with_background_color(BG)
            .with_initialization_script(&hotkeys())
            .with_html(ui_html(SETTINGS_HTML))
            // Web pages must never get this message channel.
            .with_navigation_handler(|u| u.starts_with("data:") || u.starts_with("about:"))
            .with_ipc_handler(move |req| {
                let body = req.body().to_string();
                if let Some(k) = hotkey(&body) {
                    if hotkey_ok(k) {
                        let _ = p.send_event(UserEvent::Key(k.to_string()));
                    }
                } else {
                    let _ = p.send_event(UserEvent::Settings(body));
                }
            })
            .build_as_child(&self.window)
            .ok()
    }

    pub(crate) fn set_setting(&mut self, key: &str, value: &str) {
        let on = value == "on";
        match key {
            "theme" if matches!(value, "auto" | "dark" | "light") => {
                self.theme = value.to_string();
                self.db.set("theme", value);
                self.apply_theme();
            }
            "accent" if accent_hex(value).is_some() => {
                self.accent = value.to_string();
                self.db.set("accent", value);
                self.apply_accent();
            }
            "engine" if matches!(value, "duckduckgo" | "google") => {
                self.engine = value.to_string();
                self.db.set("engine", value);
            }
            "home" => {
                let home = if value == "start" || value.trim().is_empty() {
                    START_URL.to_string()
                } else {
                    normalize(value, &self.engine)
                };
                self.db.set("home", &home);
                self.home = home;
            }
            "restore" => {
                self.restore = on;
                self.db.set("restore", value);
            }
            "adblock" => {
                self.adblock = on;
                self.db.set("adblock", value);
                self.pending_refresh = true;
            }
            "ua" if matches!(value, "default" | "chrome" | "firefox" | "safari" | "android" | "iphone") => {
                self.db.set("ua", value);
                self.pending_refresh = true;
            }
            "gestures" => {
                self.gestures = on;
                self.db.set("gestures", value);
                self.pending_refresh = true;
            }
            "sleep" if matches!(value, "0" | "5" | "15" | "30") => {
                self.sleep_minutes = value.parse().unwrap_or(15);
                self.db.set("sleep", value);
            }
            "autoupdate" => {
                self.autoupdate = on;
                self.db.set("autoupdate", value);
            }
            "autoinstall" => {
                self.autoinstall = on;
                self.db.set("autoinstall", value);
            }
            "sidebar" => {
                self.set_side(on);
            }
            "bypass" if matches!(value, "off" | "list" | "all") => {
                self.bypass_mode = value.to_string();
                self.db.set("bypass", value);
            }
            "bypassproxy" => {
                self.bypass_proxy = value.trim().to_string();
                self.db.set("bypass_proxy", value.trim());
            }
            "bypasshosts" => {
                self.bypass_hosts = value.trim().to_string();
                self.db.set("bypass_hosts", value.trim());
            }
            _ => {}
        }
        if key.starts_with("bypass") {
            self.bypass_dirty = false;
            bypass::configure(&self.bypass_mode, &self.bypass_proxy, &self.bypass_hosts);
        }
        self.push_settings();
    }
}
