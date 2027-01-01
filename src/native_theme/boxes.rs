//! Boxes a theme draws round parts of the window that have none of their own:
//! the song list, the search field, the two ends of the player bar, Home's
//! tiles and the sidebar's entries.

use egui::Color32;
use serde::{Deserialize, Serialize};

use crate::theme::Palette;

use super::ramp::{Ramp, STEPS};
use super::resolve::{
    clamp_translucent_card, composite_over, contrast_ratio, ensure_contrast, lerp_rgb,
};
use super::schema::{BorderStyle, CornerStyle, EdgeSpec, color_hex, finite_clamp, opt_hex};

const MAX_BORDER: f32 = 4.0;
const MAX_PADDING: f32 = 32.0;
const MAX_RADIUS: f32 = 28.0;
const MAX_SHADOW: f32 = 64.0;
const MAX_GAP: f32 = 16.0;
/// The contrast words need to be read on a box with a look of its own.
pub const LEAST: f32 = 3.0;

/// One `box-shadow`, outside a box or inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxShadowSpec {
    pub offset: [f32; 2],
    pub blur: f32,
    pub spread: f32,
    #[serde(with = "color_hex")]
    pub color: Color32,
}

/// One box. What is unset stays as the window has it without the theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxSpec {
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub fill: Option<Color32>,
    /// Drawn in the place of `fill`, which it is on average.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ramp: Option<Ramp>,
    /// The words in it.
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub ink: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    /// A width of 0 is a box without a border.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<EdgeSpec>,
    /// From the box's edge to what it holds: top, right, bottom, left.
    pub padding: [f32; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<BoxShadowSpec>,
    /// A shadow inside the box.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glow: Option<BoxShadowSpec>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxesSpec {
    /// The styles the theme had when its boxes were read. Once another is
    /// chosen, the boxes' own borders or corners no longer count.
    pub border: BorderStyle,
    pub corners: CornerStyle,
    /// The palette's border colour they were read beside. Another one
    /// recolours their borders.
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub hairline: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub songs: Option<BoxSpec>,
    /// The line along each song's row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub song_line: Option<EdgeSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<BoxSpec>,
    /// Round the playing song in the player bar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<BoxSpec>,
    /// Round the player bar's buttons on the right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buttons: Option<BoxSpec>,
    /// The tiles on top of Home.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tiles: Option<BoxSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries: Option<EntriesSpec>,
    /// What a song's row and a card turn into under the pointer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub song_hover: Option<BoxSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_hover: Option<BoxSpec>,
    /// Across menus, whose fill is this on average.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub menu: Option<Ramp>,
}

/// The sidebar's entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EntriesSpec {
    pub idle: BoxSpec,
    /// Under the pointer.
    pub hover: BoxSpec,
    /// That of the page that is open.
    pub open: BoxSpec,
    /// The room between two of them.
    pub gap: f32,
}

/// What the boxes lie on, and the words that have to read on them.
pub(super) struct Around {
    pub text: Color32,
    pub page: Color32,
    pub topbar: Color32,
    /// What shows behind the player bar's boxes, and the words & anchor there.
    pub player_bar: (Color32, Color32, Color32),
    /// What shows behind the sidebar's words, and the palette there.
    pub sidebar: (Color32, Palette),
    /// The words on cards and menus.
    pub cards: Color32,
    pub menu: Color32,
    /// The search field's fill without the theme's.
    pub field: Color32,
    /// Where a fill too close to the words is moved.
    pub anchor: Color32,
    /// The palette's border colour, and the one lines are drawn in.
    pub hairline: Option<Color32>,
    pub line: Color32,
}

impl BoxShadowSpec {
    fn sanitize(&mut self) {
        for v in &mut self.offset {
            *v = finite_clamp(*v, 0.0, -MAX_SHADOW, MAX_SHADOW);
        }
        self.blur = finite_clamp(self.blur, 0.0, 0.0, MAX_SHADOW);
        self.spread = finite_clamp(self.spread, 0.0, -MAX_SHADOW, MAX_SHADOW);
    }
}

impl BoxSpec {
    /// Whether any of the box shows.
    pub fn shows(&self) -> bool {
        self.fill.is_some_and(|c| c.a() > 4)
            || self.ramp.is_some()
            || self
                .border
                .is_some_and(|e| e.width > 0.0 && e.color.a() > 4)
            || self.shadow.is_some()
            || self.glow.is_some()
    }

    fn sanitize(&mut self) {
        if let Some(r) = &mut self.radius {
            *r = finite_clamp(*r, 8.0, 0.0, MAX_RADIUS);
        }
        if let Some(e) = &mut self.border {
            e.width = finite_clamp(e.width, 1.0, 0.0, MAX_BORDER);
        }
        for v in &mut self.padding {
            *v = finite_clamp(*v, 0.0, 0.0, MAX_PADDING);
        }
        for s in [&mut self.shadow, &mut self.glow].into_iter().flatten() {
            s.sanitize();
        }
        if let Some(r) = &mut self.ramp {
            r.sanitize();
        }
    }

    /// Gives the box, which lies on `under`, the first of `inks` that can be
    /// read all over it: else black or white.
    fn write(&mut self, under: Color32, inks: [Option<Color32>; 2]) {
        let fill = composite_over(self.fill.unwrap_or_default(), under);
        let least = |ink: Color32| match self.ramp {
            Some(r) => r.contrast(ink, under),
            None => contrast_ratio(composite_over(ink, fill), fill),
        };
        let own = inks.into_iter().flatten().find(|c| least(*c) >= LEAST);
        let ink = own.unwrap_or_else(|| {
            if least(Color32::WHITE) >= least(Color32::BLACK) {
                Color32::WHITE
            } else {
                Color32::BLACK
            }
        });
        self.ramp = self.ramp.map(|r| r.readable(ink, under, LEAST));
        self.ink = Some(ink);
    }

    /// The box `t` of the way to another.
    pub fn towards(self, to: Self, t: f32) -> Self {
        if t <= 0.0 {
            return self;
        } else if t >= 1.0 {
            return to;
        }
        let mix = |a: Option<Color32>, b: Option<Color32>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(
                a.unwrap_or_default()
                    .lerp_to_gamma(b.unwrap_or_default(), t),
            ),
        };
        let shadow = |a: Option<BoxShadowSpec>, b: Option<BoxShadowSpec>| {
            let faded = |s: BoxShadowSpec, share: f32| BoxShadowSpec {
                color: s.color.gamma_multiply(share),
                ..s
            };
            match (a, b) {
                (a, Some(b)) if a == Some(b) => a,
                (a, Some(b)) if a.is_none() || t >= 0.5 => Some(faded(b, t)),
                (a, _) => a.map(|a| faded(a, 1.0 - t)),
            }
        };
        let near = if t < 0.5 { self } else { to };
        let ramp = self.ramp.or(to.ramp).map(|any| {
            let colors = |b: &Self| {
                b.ramp
                    .map_or([b.fill.unwrap_or_default(); STEPS], |r| r.colors)
            };
            let (from, to) = (colors(&self), colors(&to));
            Ramp {
                angle: near.ramp.unwrap_or(any).angle,
                colors: std::array::from_fn(|i| from[i].lerp_to_gamma(to[i], t)),
            }
        });
        Self {
            fill: mix(self.fill, to.fill),
            ramp,
            ink: mix(self.ink.or(to.ink), to.ink.or(self.ink)),
            shadow: shadow(self.shadow, to.shadow),
            glow: shadow(self.glow, to.glow),
            ..near
        }
    }
}

/// The words of the sidebar's entries on a theme's sidebar that shows `under`:
/// of an idle one, of one under the pointer and of the open page's.
pub fn entry_inks(page: &Palette, under: Color32) -> [Color32; 3] {
    let idle = if page.secondary == page.text {
        lerp_rgb(page.text, under, 0.28)
    } else {
        page.secondary
    };
    let open = composite_over(page.nav_selected(), under);
    [
        ensure_contrast(idle, under, 4.5),
        ensure_contrast(page.text, under, 4.5),
        ensure_contrast(page.text, open, 4.5),
    ]
}

impl EntriesSpec {
    pub(super) fn each(&mut self) -> [&mut BoxSpec; 3] {
        [&mut self.idle, &mut self.hover, &mut self.open]
    }

    /// Leaves their shape alone.
    pub(super) fn clear_colours(&mut self) {
        for b in self.each() {
            *b = BoxSpec {
                radius: b.radius,
                ..BoxSpec::default()
            };
        }
    }

    /// With what the theme leaves out, on a sidebar that shows `under` behind
    /// the words of `page`.
    pub fn settled(mut self, under: Color32, page: &Palette) -> Self {
        let fills = [Color32::TRANSPARENT, page.nav_hover(), page.nav_selected()];
        let inks = entry_inks(page, under);
        for ((b, fill), ink) in self.each().into_iter().zip(fills).zip(inks) {
            let shown = composite_over(*b.fill.get_or_insert(fill), under);
            let own = b.ink.map(|c| ensure_contrast(c, shown, LEAST));
            b.write(under, [own, Some(ink)]);
        }
        self
    }
}

impl BoxesSpec {
    pub fn is_unset(&self) -> bool {
        let read_beside = Self {
            border: self.border,
            corners: self.corners,
            hairline: self.hairline,
            ..Self::default()
        };
        *self == read_beside
    }

    /// Those filled as the palette's surfaces are.
    pub(super) fn raised(&mut self) -> impl Iterator<Item = &mut BoxSpec> {
        [
            &mut self.songs,
            &mut self.search,
            &mut self.track,
            &mut self.buttons,
            &mut self.tiles,
        ]
        .into_iter()
        .flatten()
    }

    /// Whether a part has a line of its own.
    pub(super) fn has_lines(mut self) -> bool {
        let song_line = self.song_line;
        let mut lines = self.each().filter_map(|b| b.border).chain(song_line);
        lines.any(|e| e.is_drawn())
    }

    pub(super) fn clear_lines(&mut self) {
        let bare = |line: Option<EdgeSpec>| line.filter(|e| !e.is_drawn());
        self.each().for_each(|b| b.border = bare(b.border));
        self.song_line = bare(self.song_line);
    }

    pub(super) fn each(&mut self) -> impl Iterator<Item = &mut BoxSpec> {
        [
            &mut self.songs,
            &mut self.search,
            &mut self.track,
            &mut self.buttons,
            &mut self.tiles,
            &mut self.song_hover,
            &mut self.card_hover,
        ]
        .into_iter()
        .flatten()
        .chain(self.entries.iter_mut().flat_map(EntriesSpec::each))
    }

    pub(super) fn sanitize(&mut self) {
        self.each().for_each(BoxSpec::sanitize);
        if let Some(e) = &mut self.entries {
            e.gap = finite_clamp(e.gap, 0.0, 0.0, MAX_GAP);
        }
        if let Some(r) = &mut self.menu {
            r.sanitize();
        }
        if let Some(e) = &mut self.song_line {
            e.width = finite_clamp(e.width, 1.0, 0.0, MAX_BORDER);
        }
    }

    /// The boxes as they are drawn: in the border and corner style chosen
    /// since they were read, and with words that read on them.
    pub(super) fn resolved(
        mut self,
        border: BorderStyle,
        corners: CornerStyle,
        around: &Around,
    ) -> Self {
        if !self.border.same_lines(border) {
            self.each().for_each(|b| b.border = None);
            self.song_line = None;
        } else if self.border != border || self.hairline != around.hairline {
            let line = self.song_line.take();
            let own = self.each().filter_map(|b| b.border.as_mut());
            own.for_each(|e| e.color = around.line);
            self.song_line = line.map(|e| EdgeSpec {
                color: around.line,
                ..e
            });
        }
        if self.corners != corners {
            self.each().for_each(|b| b.radius = None);
        }
        let (pb_under, pb_text, pb_anchor) = around.player_bar;
        for (b, ink, under, anchor) in [
            (&mut self.songs, around.text, around.page, around.anchor),
            (&mut self.track, pb_text, pb_under, pb_anchor),
            (&mut self.buttons, pb_text, pb_under, pb_anchor),
        ] {
            if let Some(b) = b {
                let read = |c| clamp_translucent_card(c, ink, under, anchor, 4.5);
                b.fill = b.fill.map(read);
                b.ramp = b.ramp.map(|r| r.each(read));
            }
        }
        // A light field in a dark theme has dark words.
        if let Some(b) = &mut self.search {
            let field = composite_over(b.fill.unwrap_or(around.field), around.topbar);
            let ink = ensure_contrast(b.ink.unwrap_or(around.text), field, 4.5);
            b.ink = Some(ink);
            b.ramp = b.ramp.map(|r| r.readable(ink, around.topbar, LEAST));
        }
        if let Some(b) = &mut self.song_hover {
            let list = self.songs.and_then(|b| b.fill).unwrap_or_default();
            let under = composite_over(list, around.page);
            let read = |c| clamp_translucent_card(c, around.text, under, around.anchor, LEAST);
            b.fill = b.fill.map(read);
        }
        for (b, ink) in [
            (&mut self.tiles, around.text),
            (&mut self.card_hover, around.cards),
        ] {
            if let Some(b) = b {
                b.write(around.page, [b.ink, Some(ink)]);
            }
        }
        let (under, page) = &around.sidebar;
        self.entries = self.entries.map(|e| e.settled(*under, page));
        self.menu = self
            .menu
            .map(|r| r.readable(around.menu, around.page, LEAST));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_theme::ThemeVariant;
    use crate::native_theme::resolve::{ResolvedTheme, contrast_ratio, resolve_variant};

    fn resolved(boxes: BoxesSpec) -> ResolvedTheme {
        let variant = ThemeVariant {
            boxes,
            ..ThemeVariant::default()
        };
        resolve_variant("t".into(), &variant, true, 1)
    }

    fn filled(c: Color32) -> Option<BoxSpec> {
        Some(BoxSpec {
            fill: Some(c),
            radius: Some(12.0),
            border: Some(EdgeSpec {
                width: 2.0,
                color: Color32::RED,
                sides: 15,
            }),
            ..BoxSpec::default()
        })
    }

    #[test]
    fn words_read_on_every_box() {
        let light = Color32::from_rgba_unmultiplied(255, 241, 199, 180);
        let t = resolved(BoxesSpec {
            songs: filled(light),
            search: filled(light),
            track: filled(light),
            ..BoxesSpec::default()
        });
        let over = |b: Option<BoxSpec>| composite_over(b.unwrap().fill.unwrap(), t.palette.window);
        for b in [t.boxes.songs, t.boxes.track] {
            assert!(contrast_ratio(t.palette.text, over(b)) >= 4.4, "{b:?}");
        }
        // The search field stays light, with dark words.
        let field = over(t.boxes.search);
        assert_eq!(t.boxes.search.unwrap().fill, Some(light));
        assert!(contrast_ratio(t.boxes.search.unwrap().ink.unwrap(), field) >= 4.4);
    }

    #[test]
    fn a_box_fades_into_the_one_under_the_pointer() {
        let red = Color32::from_rgb(200, 0, 0);
        let rest = BoxSpec {
            ink: Some(Color32::WHITE),
            radius: Some(4.0),
            ..BoxSpec::default()
        };
        let lit = BoxSpec {
            fill: Some(red),
            glow: Some(BoxShadowSpec {
                blur: 10.0,
                color: red,
                ..BoxShadowSpec::default()
            }),
            radius: Some(20.0),
            ..BoxSpec::default()
        };
        assert_eq!(rest.towards(lit, 0.0), rest);
        assert_eq!(rest.towards(lit, 1.0), lit);
        let half = rest.towards(lit, 0.5);
        for c in [half.fill.unwrap(), half.glow.unwrap().color] {
            assert!((126..=129).contains(&c.a()), "{half:?}");
        }
        assert_eq!(half.ink, Some(Color32::WHITE), "words keep a colour");
        // A gradient grows out of one colour.
        let black = BoxSpec {
            fill: Some(Color32::BLACK),
            ..BoxSpec::default()
        };
        let ramp = BoxSpec {
            fill: Some(red),
            ramp: Some(Ramp {
                angle: 90.0,
                colors: [red; STEPS],
            }),
            ..BoxSpec::default()
        };
        let half = black.towards(ramp, 0.5).ramp.unwrap();
        assert_eq!(half.angle, 90.0);
        assert!(half.colors.iter().all(|c| (98..=102).contains(&c.r())));
    }

    /// What a theme leaves out of the sidebar's entries is the page's, and
    /// the words read on what is then there.
    #[test]
    fn a_sidebars_entries_are_whole_and_read() {
        let sidebar = Color32::from_rgb(250, 160, 240);
        let page = Palette::light();
        let pale = Color32::from_rgb(254, 219, 255);
        let pink = Color32::from_rgb(255, 110, 236);
        let mut entries = EntriesSpec {
            open: BoxSpec {
                fill: Some(pale),
                ink: Some(pink),
                ..BoxSpec::default()
            },
            gap: 8.0,
            ..EntriesSpec::default()
        }
        .settled(sidebar, &page);
        assert_eq!(entries.gap, 8.0);
        assert_eq!(entries.idle.fill, Some(Color32::TRANSPARENT));
        assert_eq!(entries.hover.fill, Some(page.nav_hover()));
        assert_eq!(entries.open.fill, Some(pale));
        for b in entries.each() {
            let shown = composite_over(b.fill.unwrap(), sidebar);
            let contrast = contrast_ratio(b.ink.unwrap(), shown);
            assert!(contrast >= LEAST, "{contrast} {b:?}");
        }
        let ink = entries.open.ink.unwrap();
        assert!(ink.r() > ink.g() + 60 && ink.b() > ink.g() + 60, "{ink:?}");
    }

    #[test]
    fn another_border_or_corner_style_counts_for_the_boxes_too() {
        let boxes = BoxesSpec {
            border: BorderStyle::Crisp,
            corners: CornerStyle::Default,
            songs: filled(Color32::BLACK),
            song_line: Some(EdgeSpec::default()),
            ..BoxesSpec::default()
        };
        let songs = |border, corners| {
            let variant = ThemeVariant {
                border,
                corners,
                boxes,
                ..ThemeVariant::default()
            };
            let b = resolve_variant("t".into(), &variant, true, 1).boxes;
            let s = b.songs.unwrap();
            (
                s.border.is_some(),
                s.radius.is_some(),
                b.song_line.is_some(),
            )
        };
        use {BorderStyle as B, CornerStyle as C};
        assert_eq!(songs(B::Crisp, C::Default), (true, true, true));
        assert_eq!(songs(B::None, C::Default), (false, true, false));
        assert_eq!(songs(B::Crisp, C::Sharp), (true, false, true));
    }

    #[test]
    fn sizes_from_a_file_stay_in_range() {
        let mut b = BoxesSpec {
            songs: Some(BoxSpec {
                radius: Some(f32::NAN),
                border: Some(EdgeSpec {
                    width: 900.0,
                    ..EdgeSpec::default()
                }),
                padding: [f32::INFINITY, -3.0, 900.0, 4.0],
                shadow: Some(BoxShadowSpec {
                    offset: [f32::NAN, 1e9],
                    blur: 1e9,
                    spread: -1e9,
                    color: Color32::RED,
                }),
                ..BoxSpec::default()
            }),
            ..BoxesSpec::default()
        };
        b.sanitize();
        let songs = b.songs.unwrap();
        assert_eq!(songs.radius, Some(8.0));
        assert_eq!(songs.border.unwrap().width, MAX_BORDER);
        assert_eq!(songs.padding, [0.0, 0.0, MAX_PADDING, 4.0]);
        let s = songs.shadow.unwrap();
        assert_eq!((s.offset, s.blur), ([0.0, MAX_SHADOW], MAX_SHADOW));
        assert_eq!(s.spread, -MAX_SHADOW);
    }

    #[test]
    fn split_polarity_player_bar_boxes_clamp_for_player_bar_ink_not_page_ink() {
        use crate::native_theme::resolve::RegionKind;

        let mut v = ThemeVariant::default();
        let dark_bg = Color32::from_rgb(0x0B, 0x0B, 0x0E);
        v.palette.window = Some(dark_bg);
        v.palette.text = Some(Color32::WHITE);
        v.background = crate::native_theme::BackgroundSpec::Solid(dark_bg);
        // Split-polarity light player bar on dark page.
        v.regions.player_bar.fill = Some(Color32::from_rgb(0xEE, 0xEC, 0xF4));
        v.regions.player_bar.opacity = 1.0;
        let pill = Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 200);
        v.boxes.track = filled(pill);
        v.boxes.buttons = filled(pill);

        let r = resolve_variant("test:split-pb-boxes".into(), &v, true, 1);
        assert!(r.dark);
        let pb_ink = r.ink_of(RegionKind::PlayerBar);
        let pb_text = pb_ink.palette(&r.palette).text;
        for b in [r.boxes.track.unwrap(), r.boxes.buttons.unwrap()] {
            let shown = composite_over(b.fill.unwrap(), pb_ink.shown);
            assert!(
                contrast_ratio(pb_text, shown) >= 4.5,
                "player-bar pill must read under PlayerBar ink {pb_text:?}, got {shown:?}"
            );
            assert!(
                crate::native_theme::resolve::relative_luminance(shown) > 0.5,
                "light pill on light player bar must not be darkened for page white text: {shown:?}"
            );
        }
    }
}
