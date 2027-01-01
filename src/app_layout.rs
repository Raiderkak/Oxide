use super::*;

impl App {
    pub(crate) fn content_rect(&self) -> Rect {
        let (w, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        let x = self.content_x();
        rect(x, b + ch, (w - b - x - crate::ai::width()).max(0.0), (h - 2.0 * b - ch).max(0.0))
    }

    pub(crate) fn side_rect(&self) -> Rect {
        let (_, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        rect(b, b + ch, STRIP_W, (h - 2.0 * b - ch).max(0.0))
    }

    pub(crate) fn app_panel_rect(&self) -> Rect {
        let (_, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        rect(b + STRIP_W, b + ch, self.panel_w(), (h - 2.0 * b - ch).max(0.0))
    }

    /// Panels that open next to the left strip (apps manager, collections).
    pub(crate) fn left_panel_rect(&self, width: f64, max_h: f64) -> Rect {
        let (w, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        let strip = if self.side_on && !self.zen { STRIP_W } else { 0.0 };
        let x = b + strip + 8.0;
        let pw = width.min(w - x - 10.0).max(280.0);
        let ph = (h - b - ch - 20.0).min(max_h).max(240.0);
        rect(x, b + ch + 4.0, pw, ph)
    }

    pub(crate) fn apps_rect(&self) -> Rect {
        self.left_panel_rect(360.0, 520.0)
    }

    pub(crate) fn col_rect(&self) -> Rect {
        self.left_panel_rect(380.0, 560.0)
    }

    pub(crate) fn palette_rect(&self) -> Rect {
        let (w, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        let pw = PALETTE_W.min(w - 40.0).max(300.0);
        let ph = PALETTE_H.min(h - b - ch - 60.0).max(200.0);
        rect((w - pw) / 2.0, b + ch + 36.0, pw, ph)
    }

    pub(crate) fn settings_rect(&self) -> Rect {
        let (w, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        let sw = (w - b * 2.0).max(300.0);
        let sh = (h - 2.0 * b - ch).max(240.0);
        rect(b, b + ch, sw, sh)
    }

    pub(crate) fn toast_rect(&self) -> Rect {
        let (w, h) = self.size();
        let b = self.border();
        let tw = 340.0_f64.min(w - 40.0).max(200.0);
        rect((w - tw) / 2.0, h - b - 76.0, tw, 44.0)
    }

    pub(crate) fn downloads_rect(&self) -> Rect {
        let (w, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        let pw = 380.0_f64.min(w - 20.0).max(300.0);
        let ph = (h - b - ch - 20.0).min(460.0).max(200.0);
        rect(w - b - pw - 10.0, b + ch + 4.0, pw, ph)
    }

    pub(crate) fn extensions_rect(&self) -> Rect {
        let (w, h) = self.size();
        let (b, ch) = (self.border(), self.chrome_h());
        let pw = 340.0_f64.min(w - 20.0).max(280.0);
        let ph = (h - b - ch - 20.0).min(560.0).max(240.0);
        rect(w - b - pw - 10.0, b + ch + 4.0, pw, ph)
    }
}
