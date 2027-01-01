//! A theme's colours changed by hand, in Customize. A theme may colour single
//! parts of the window: those a picked colour stands for take it too, or they
//! would stay in the old one.

use egui::Color32;

use super::boxes::BoxesSpec;
use super::schema::{
    BackgroundSpec, BorderStyle, PaletteSpec, ScrollbarSpec, ThemeVariant, TitlesSpec,
};
use super::words::RegionWords;

/// `to`, as see-through as `old`.
fn tinted(to: Color32, old: Color32) -> Color32 {
    let [r, g, b, _] = to.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, old.a())
}

/// Gives a part that had the `old` colour the new one.
fn follow(part: &mut Option<Color32>, old: Option<Color32>, to: Color32) {
    if part.is_some() && *part == old {
        *part = Some(to);
    }
}

impl ThemeVariant {
    /// The page.
    pub fn recolour_window(&mut self, to: Color32) {
        let old = self.palette.window.replace(to);
        self.palette.main = self.palette.main.map(|c| tinted(to, c));
        follow(&mut self.regions.titlebar.fill, old, to);
        match &mut self.background {
            BackgroundSpec::Solid(c) => *c = to,
            BackgroundSpec::Layered { base, .. } => *base = to,
            _ => {}
        }
    }

    /// The sidebar, the player bar and the queue.
    pub fn recolour_panels(&mut self, to: Color32) {
        let old = self.palette.panel.or(self.palette.sidebar);
        self.palette.panel = Some(to);
        self.palette.sidebar = Some(to);
        self.palette.player_bar = Some(to);
        let regions = &mut self.regions;
        for reg in [
            &mut regions.sidebar,
            &mut regions.player_bar,
            &mut regions.topbar,
            &mut regions.queue,
        ] {
            if reg.blur_px > 0.0 || reg.opacity < 0.99 || reg.fill.is_some() {
                reg.fill = Some(to);
            }
        }
        if old != self.palette.window {
            follow(&mut regions.titlebar.fill, old, to);
        }
        if let Some(entries) = &mut self.boxes.entries {
            entries.clear_colours();
        }
    }

    /// Cards, fields and other raised parts.
    pub fn recolour_surfaces(&mut self, to: Color32) {
        self.palette.surface = Some(to);
        self.palette.card = Some(to);
        // Under the pointer they are a shade of it again.
        self.palette.surface_hover = None;
        self.palette.surface_active = None;
        self.regions.cards.fill = self.regions.cards.fill.map(|_| to);
        for b in self.boxes.raised() {
            b.fill = b.fill.map(|c| tinted(to, c));
            b.ramp = None;
            b.ink = None;
        }
        self.boxes.song_hover = None;
        self.boxes.card_hover = None;
    }

    /// Menus and dialogs.
    pub fn recolour_menus(&mut self, to: Color32) {
        self.palette.overlay = Some(to);
        self.regions.dialog = None;
        self.regions.menu.fill = self.regions.menu.fill.map(|_| to);
        self.boxes.menu = None;
    }

    pub fn recolour_accent(&mut self, to: Color32) {
        let old = self.palette.accent.replace(to);
        follow(&mut self.progress, old, to);
        if let (Some(tint), Some(old)) = (&mut self.progress_tint, old) {
            let theirs = tinted(old, *tint).to_array();
            let near = |(a, b): (&u8, u8)| a.abs_diff(b) <= 1;
            if tint.to_array().iter().zip(theirs).all(near) {
                *tint = tinted(to, *tint);
            }
        }
        follow(&mut self.palette.playing_lossless, old, to);
        follow(&mut self.palette.playing_max, old, to);
        for words in self.words.each() {
            words.playing = None;
        }
        if let Some(b) = &mut self.button
            && Some(b.fill) == old
        {
            b.fill = to;
        }
    }

    pub fn recolour_text(&mut self, to: Color32) {
        let old = self.palette.text.replace(to);
        for b in self.boxes.each() {
            follow(&mut b.ink, old, to);
        }
    }

    /// Borders. Those of single parts are recoloured as they are drawn, by
    /// the colour they were read beside.
    pub fn recolour_lines(&mut self, to: Color32) {
        self.palette.hairline = Some(to);
        if let BorderStyle::Accent { color, .. } = &mut self.border {
            *color = Some(to);
        }
    }

    /// All of them, for a palette picked as a whole. A gradient or a picture
    /// behind the page stays, and stays in sight.
    pub fn repaint(&mut self, colours: PaletteSpec) {
        type Recolour = fn(&mut ThemeVariant, Color32);
        let parts: [(Option<Color32>, Recolour); 5] = [
            (colours.window, Self::recolour_window),
            (colours.panel, Self::recolour_panels),
            (colours.surface, Self::recolour_surfaces),
            (colours.overlay, Self::recolour_menus),
            (colours.hairline, Self::recolour_lines),
        ];
        for (colour, recolour) in parts {
            if let Some(colour) = colour {
                recolour(self, colour);
            }
        }
        self.regions.titlebar.fill = self.regions.titlebar.fill.and(colours.window);
        self.palette = PaletteSpec {
            sidebar: colours.panel,
            player_bar: colours.panel,
            card: colours.surface,
            ..colours
        };
        self.boxes.menu = None;
        if let Some(entries) = &mut self.boxes.entries {
            entries.clear_colours();
        }
        self.boxes.clear_shadow_tints();
        self.scrollbar.thumb = None;
        self.scrollbar.thumb_hover = None;
        self.scrollbar.track = None;
        self.button = None;
        self.progress = None;
        self.progress_tint = self
            .progress_tint
            .and_then(|tint| Some(tinted(colours.accent?, tint)));
        self.titles = TitlesSpec::default();
        self.words = RegionWords::default();
        self.read_text = None;
    }

    /// The same shapes on a plain `page`, with no colour of its own.
    pub fn plain(&self, page: Color32) -> Self {
        Self {
            background: BackgroundSpec::Solid(page),
            player_bar: self.player_bar,
            sidebar: self.sidebar,
            sidebar_flush_left: self.sidebar_flush_left,
            corners: self.corners,
            radii: self.radii,
            border: match self.border {
                BorderStyle::Accent { width, .. } => BorderStyle::Accent { width, color: None },
                border => border,
            },
            scrollbar: ScrollbarSpec {
                thumb: None,
                thumb_hover: None,
                track: None,
                ..self.scrollbar
            },
            font: self.font,
            font_family: self.font_family.clone(),
            web_fonts: self.web_fonts.clone(),
            header_art: self.header_art,
            ..Self::default()
        }
    }
}

impl BoxesSpec {
    fn clear_shadow_tints(&mut self) {
        for b in self.each() {
            for s in [&mut b.shadow, &mut b.glow].into_iter().flatten() {
                s.color = Color32::from_black_alpha(s.color.a());
            }
        }
    }
}

#[cfg(test)]
#[path = "recolour_tests.rs"]
mod tests;
