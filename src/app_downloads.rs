use super::*;

impl App {
    pub(crate) fn dl_active(&self) -> usize {
        self.dl_items.iter().filter(|d| !d.done).count()
    }

    pub(crate) fn push_downloads(&self) {
        let items: Vec<Value> = self
            .dl_items
            .iter()
            .rev()
            .map(|d| {
                #[allow(unused_mut)]
                let mut v = json!({ "id": d.id, "name": d.name, "path": d.path, "done": d.done, "ok": d.ok });
                #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
                if let Some((pct, mb, paused)) = crate::extras::download_status(&d.url).filter(|_| !d.done) {
                    v["pct"] = json!(pct);
                    v["mb"] = json!(mb);
                    v["paused"] = json!(paused);
                }
                v
            })
            .collect();
        if let Some(p) = &self.downloads {
            let _ = p.evaluate_script(&format!("setState({})", json!(items)));
        }
        let _ = self
            .chrome
            .evaluate_script(&format!("setDownloads({}, {})", self.dl_items.len(), self.dl_active()));
    }

    pub(crate) fn toggle_downloads(&mut self) {
        if self.downloads.is_some() {
            self.hide_downloads();
            return;
        }
        if let Some(t) = self.downloads_closed_at {
            if t.elapsed() < Duration::from_millis(300) {
                return;
            }
        }
        self.hide_palette();
        self.hide_settings();
        self.hide_extensions();
        self.hide_sugg();
        self.hide_apps();
        self.hide_collections();
        let p = self.proxy.clone();
        let bounds = self.downloads_rect();
        self.downloads = new_builder()
            .with_bounds(bounds)
            .with_background_color(BG)
            .with_html(ui_html(DOWNLOADS_HTML))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::Downloads(req.body().to_string()));
            })
            .build_as_child(&self.window)
            .ok();
    }

    pub(crate) fn hide_downloads(&mut self) {
        if self.downloads.take().is_some() {
            self.downloads_closed_at = Some(Instant::now());
            if let Some(v) = self.active_tab().and_then(|t| t.view.as_ref()) {
                let _ = v.focus();
            }
        }
    }

    pub(crate) fn push_history(&self) {
        if let Some(p) = &self.downloads {
            let _ = p.evaluate_script(&format!("setHistory({})", json!(self.db.recent(200))));
        }
    }

    pub(crate) fn dl_action(&mut self, msg: &str) {
        if msg == "close" {
            self.hide_downloads();
        } else if msg == "ready" {
            self.apply_look();
            self.push_downloads();
            self.push_history();
        } else if msg == "histclear" {
            self.db.clear_history();
            self.push_history();
        } else if msg == "settings" {
            self.hide_downloads();
            self.run_command("settings");
        } else if let Some(url) = msg.strip_prefix("visit:") {
            if url.starts_with("https://") || url.starts_with("http://") {
                self.hide_downloads();
                self.new_tab(url);
                self.sync();
            }
        } else if msg == "clear" {
            self.dl_items.retain(|d| !d.done);
            self.push_downloads();
        } else if msg == "folder" {
            self.run_command("downloads");
        } else if let Some(id) = msg.strip_prefix("open:").and_then(|s| s.parse::<usize>().ok()) {
            if let Some(d) = self.dl_items.iter().find(|d| d.id == id && d.done && d.ok) {
                open_path(&d.path);
            }
        } else if let Some((cmd, id)) = msg.split_once(':').filter(|(c, _)| *c == "pause" || *c == "cancel") {
            #[cfg(any(feature = "chrome-ext", feature = "netblock"))]
            if let Some(d) = self.dl_items.iter().find(|d| Ok(d.id) == id.parse() && !d.done) {
                crate::extras::download_control(&d.url, cmd == "cancel");
            }
            let _ = (cmd, id);
            self.push_downloads();
        } else if let Some(id) = msg.strip_prefix("show:").and_then(|s| s.parse::<usize>().ok()) {
            if let Some(d) = self.dl_items.iter().find(|d| d.id == id && d.done && d.ok) {
                reveal_in_folder(&d.path);
            }
        }
    }
}
