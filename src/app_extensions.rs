use super::*;

impl App {
    pub(crate) fn push_extensions(&self) {
        if let Some(p) = &self.extensions {
            let _ = p.evaluate_script(&format!("setState({})", self.ext_state()));
        }
    }

    pub(crate) fn toggle_extensions(&mut self) {
        if self.extensions.is_some() {
            self.hide_extensions();
            return;
        }
        if let Some(t) = self.extensions_closed_at {
            if t.elapsed() < Duration::from_millis(300) {
                return;
            }
        }
        self.hide_palette();
        self.hide_settings();
        self.hide_downloads();
        self.hide_sugg();
        self.hide_apps();
        self.hide_collections();
        let p = self.proxy.clone();
        let bounds = self.extensions_rect();
        self.extensions = new_builder()
            .with_bounds(bounds)
            .with_background_color(BG)
            .with_html(ui_html(EXT_HTML))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::Extensions(req.body().to_string()));
            })
            .build_as_child(&self.window)
            .ok();
    }

    pub(crate) fn hide_extensions(&mut self) {
        if self.extensions.take().is_some() {
            self.extensions_closed_at = Some(Instant::now());
            self.apply_pending();
            if let Some(v) = self.active_tab().and_then(|t| t.view.as_ref()) {
                let _ = v.focus();
            }
        }
    }

    pub(crate) fn ext_action(&mut self, msg: &str) {
        if msg == "close" {
            self.hide_extensions();
        } else if msg == "ready" {
            self.apply_look();
            self.push_extensions();
        } else if let Some(src) = msg.strip_prefix("install:") {
            if !self.ext_busy {
                self.ext_busy = true;
                let src = src.to_string();
                let p = self.proxy.clone();
                std::thread::spawn(move || {
                    let _ = p.send_event(UserEvent::ExtDone(exts::install(&src)));
                });
                self.toast("Устанавливаю расширение…");
            }
            self.push_extensions();
        } else if let Some(rest) = msg.strip_prefix("toggle:") {
            if let Some((id, v)) = rest.rsplit_once(':') {
                self.ext_off.retain(|x| x != id);
                if v != "on" {
                    self.ext_off.push(id.to_string());
                }
                self.db.set("ext_off", &self.ext_off.join("|"));
                self.ext_restart = true;
            }
            self.push_extensions();
        } else if let Some(id) = msg.strip_prefix("remove:") {
            exts::remove(id);
            self.ext_off.retain(|x| x != id);
            self.db.set("ext_off", &self.ext_off.join("|"));
            self.ext_restart = true;
            self.push_extensions();
        } else if msg == "restart" {
            let _ = self.proxy.send_event(UserEvent::Restart);
        } else if let Some(v) = msg.strip_prefix("set:adblock=") {
            self.set_setting("adblock", v);
            self.push_extensions();
        } else if let Some(v) = msg.strip_prefix("set:site=") {
            let host = self.active_tab().map(|t| host_of(&t.url)).unwrap_or_default();
            if !host.is_empty() {
                self.adblock_off.retain(|h| h != &host);
                if v != "on" {
                    self.adblock_off.push(host);
                }
                self.db.set("adblock_off", &self.adblock_off.join(","));
                self.pending_refresh = true;
            }
            self.push_extensions();
        }
    }
}
