//! The colours of the words on each region of the window.
//!
//! A region keeps the fill its theme gives it. The words on it are those the
//! theme writes there, or else those of the page; where neither can be read
//! on the fill they are black or white.

use egui::Color32;
use serde::{Deserialize, Serialize};

use crate::theme::Palette;

use super::resolve::{
    RegionKind, clamp_translucent_card, composite_over, contrast_ratio, ensure_contrast, lerp_rgb,
    relative_luminance, shift_surface,
};
use super::schema::opt_hex;

/// The words a theme writes in other colours on one region than on the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WordsSpec {
    #[serde(with = "opt_hex", skip_serializing_if = "Option::is_none")]
    pub text: Option<Color32>,
    #[serde(with = "opt_hex", skip_serializing_if = "Option::is_none")]
    pub secondary: Option<Color32>,
    /// What plays: a song, or the playlist it is from.
    #[serde(with = "opt_hex", skip_serializing_if = "Option::is_none")]
    pub playing: Option<Color32>,
}

impl WordsSpec {
    pub fn is_unset(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionWords {
    #[serde(skip_serializing_if = "WordsSpec::is_unset")]
    pub sidebar: WordsSpec,
    #[serde(skip_serializing_if = "WordsSpec::is_unset")]
    pub player_bar: WordsSpec,
    #[serde(skip_serializing_if = "WordsSpec::is_unset")]
    pub queue: WordsSpec,
    #[serde(skip_serializing_if = "WordsSpec::is_unset")]
    pub cards: WordsSpec,
    #[serde(skip_serializing_if = "WordsSpec::is_unset")]
    pub menu: WordsSpec,
    #[serde(skip_serializing_if = "WordsSpec::is_unset")]
    pub dialog: WordsSpec,
}

impl RegionWords {
    pub fn is_unset(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn each(&mut self) -> [&mut WordsSpec; 6] {
        [
            &mut self.sidebar,
            &mut self.player_bar,
            &mut self.queue,
            &mut self.cards,
            &mut self.menu,
            &mut self.dialog,
        ]
    }

    pub(super) fn of(&self, kind: RegionKind) -> WordsSpec {
        match kind {
            RegionKind::Sidebar => self.sidebar,
            RegionKind::PlayerBar => self.player_bar,
            RegionKind::Queue => self.queue,
            RegionKind::Cards => self.cards,
            RegionKind::Menu => self.menu,
            RegionKind::Dialog => self.dialog,
            RegionKind::Topbar | RegionKind::Titlebar => WordsSpec::default(),
        }
    }
}

/// The contrast words of each rank need to be read.
const TEXT: f32 = 4.5;
const SECONDARY: f32 = 3.0;
const DIM: f32 = 2.6;
/// Words of a contrast from here to [`TEXT`] stay, on a fill moved a little.
const NEARLY: f32 = 3.0;

fn brighter(a: Color32, b: Color32) -> bool {
    relative_luminance(a) > relative_luminance(b)
}

/// The first of `inks` that can be read on `shown`, or nearly.
fn ink_on(shown: Color32, inks: [Option<Color32>; 2]) -> Color32 {
    let (white, black) = (Color32::WHITE, Color32::BLACK);
    let pole = if contrast_ratio(white, shown) >= contrast_ratio(black, shown) {
        white
    } else {
        black
    };
    inks.into_iter()
        .flatten()
        .map(|c| composite_over(c, shown))
        .find(|&c| contrast_ratio(c, shown) >= NEARLY)
        .unwrap_or(pole)
}

/// Moves `fill`, which lies over `under`, as little as it takes for its words
/// to be read on it: the first of `inks` that nearly can.
pub(super) fn settle(fill: &mut Color32, under: Color32, inks: [Option<Color32>; 2]) {
    let shown = composite_over(*fill, under);
    let ink = ink_on(shown, inks);
    let away = if brighter(ink, shown) {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    *fill = clamp_translucent_card(*fill, ink, under, away, TEXT);
}

/// Moves `fill`, which lies over `under`, towards `anchor` until the words of
/// `page` can be read on it.
pub(super) fn settle_for_page(fill: &mut Color32, under: Color32, anchor: Color32, page: &Palette) {
    for (ink, least) in [
        (page.text, TEXT),
        (page.secondary, SECONDARY),
        (page.dim, DIM),
    ] {
        let shown = composite_over(*fill, under);
        *fill = clamp_translucent_card(*fill, composite_over(ink, shown), under, anchor, least);
    }
}

/// What the words of a region lie on, and those the theme writes there.
#[derive(Clone, Copy, Debug)]
pub struct RegionInk {
    pub shown: Color32,
    pub own: WordsSpec,
}

impl RegionInk {
    /// `page`, the page's palette, as it is on this region.
    pub fn palette(&self, page: &Palette) -> Palette {
        let Self { shown, own } = *self;
        let over = |c: Color32| composite_over(c, shown);
        let reads = |c: Color32, least: f32| contrast_ratio(over(c), shown) >= least;
        let text = ink_on(shown, [own.text, Some(page.text)]);
        let text = if text == over(page.text) && reads(text, TEXT) {
            page.text
        } else {
            ensure_contrast(text, shown, TEXT)
        };
        let dark = brighter(text, shown);
        // The page's surfaces suit a region that looks like one of them. On
        // any other they are steps from its own fill.
        let near = |a: Color32, b: Color32| (0..3).all(|i| a[i].abs_diff(b[i]) <= 20);
        let alike = |c: Color32| near(over(c), shown);
        let homely = dark == page.dark
            && [page.window, page.panel, page.surface, page.menu_bg()]
                .into_iter()
                .any(alike);
        let surface = |c: Color32, step: f32| {
            if homely && contrast_ratio(text, over(c)) >= TEXT {
                return c;
            }
            let lifted = shift_surface(shown, dark, step);
            if contrast_ratio(text, lifted) >= TEXT {
                lifted
            } else {
                shift_surface(shown, !dark, step)
            }
        };
        let surface_hover = surface(page.surface_hover, 0.12);
        // Words are to be read on the region and on a row under the pointer.
        let lit = over(surface_hover);
        let least_on = |c: Color32| {
            contrast_ratio(over(c), shown).min(contrast_ratio(composite_over(c, lit), lit))
        };
        // Others go towards the text, which reads on both, as far as it takes.
        let raised = |c: Color32, least: f32| {
            if least_on(c) >= least {
                return c;
            }
            let (from, to) = (over(c), over(text));
            let (mut short, mut enough) = (0.0, 1.0);
            for _ in 0..10 {
                let mid = (short + enough) * 0.5;
                if least_on(lerp_rgb(from, to, mid)) >= least {
                    enough = mid;
                } else {
                    short = mid;
                }
            }
            lerp_rgb(from, to, enough)
        };
        // Words of a lower rank lie between the text and the fill.
        let quiet = |own: Option<Color32>, page: Color32, least: f32, share: f32| {
            let ink = own.unwrap_or(page);
            if brighter(over(ink), shown) == dark {
                raised(ink, least)
            } else {
                raised(lerp_rgb(text, shown, share), least)
            }
        };
        let signal = |c: Color32| raised(c, SECONDARY);
        // A theme that writes what plays like the other words does so on any
        // fill, and for songs of any quality.
        let words = own.text.unwrap_or(page.text);
        let plain = own.playing.is_some_and(|c| near(over(c), over(words)));
        let accent = if plain {
            text
        } else {
            signal(own.playing.unwrap_or(page.accent))
        };
        let kept = accent == page.accent;
        let turned = dark != page.dark;
        Palette {
            dark,
            window: if contrast_ratio(text, page.window) >= TEXT {
                page.window
            } else {
                shown
            },
            panel: surface(page.panel, 0.04),
            surface: surface(page.surface, 0.07),
            surface_hover,
            surface_active: surface(page.surface_active, 0.18),
            overlay: surface(page.overlay, 0.05),
            outline: if homely {
                page.outline
            } else {
                shift_surface(shown, dark, 0.2)
            },
            text,
            secondary: quiet(own.secondary, page.secondary, SECONDARY, 0.3),
            dim: quiet(None, page.dim, DIM, 0.45),
            accent,
            accent_hover: if kept {
                page.accent_hover
            } else {
                shift_surface(accent, dark, 0.14)
            },
            on_accent: if kept {
                page.on_accent
            } else {
                ink_on(accent, [None, None])
            },
            danger: signal(page.danger),
            warning: signal(if plain { accent } else { page.warning }),
            // TIDAL's fixed shades suit its own surfaces.
            themed: page.themed || turned || !homely,
            own_surfaces: page.own_surfaces && !turned && homely,
            ..*page
        }
    }

    /// [`Self::palette`] on region `kind`. What a menu or a dialog looks like
    /// is one of a palette's colours, here the region's.
    pub(super) fn palette_of(&self, kind: RegionKind, page: &Palette) -> Palette {
        let mut on = self.palette(page);
        match kind {
            RegionKind::Menu if on.menu_bg() != self.shown => {
                on.overlay = self.shown;
                on.own_menu = true;
                on.themed = true;
                on.own_surfaces = false;
            }
            RegionKind::Dialog => on.overlay = self.shown,
            _ => {}
        }
        on
    }
}

/// What the app paints a region with that its theme gives no fill, on a page
/// whose words lie on `ground`.
pub(super) fn plain_fill(kind: RegionKind, page: &Palette, ground: Color32) -> Color32 {
    match kind {
        RegionKind::Sidebar => page.window,
        RegionKind::PlayerBar if page.tidal_dark() => Color32::from_gray(30),
        RegionKind::Queue if page.dark => crate::ui::queue::dark_fill(page),
        RegionKind::PlayerBar | RegionKind::Queue => page.panel,
        RegionKind::Topbar | RegionKind::Titlebar | RegionKind::Cards => ground,
        RegionKind::Menu => page.menu_bg(),
        RegionKind::Dialog => page.overlay,
    }
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
