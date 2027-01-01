//! Reads a theme's look off the parts of TIDAL's page its rules reach.

use std::collections::BTreeMap;

use egui::Color32;

use crate::theme::PLAYER_BAR_HEIGHT;
use crate::ui::plugin_slots::css;

use super::super::schema::{
    BackgroundLayer, BorderStyle, ButtonSpec, CornerStyle, EdgeSpec, EdgesSpec, MAX_BORDER_WIDTH,
    MAX_CORNER_RADIUS, RadiiSpec, TitlesSpec,
};
use super::super::words::{RegionWords, WordsSpec};
use super::background::{IMPORTER_MAX_BG_LAYERS, layer_matches_opaque_base, layers_of};
use super::looks::{Ink, Looks, Say, Surface};
use super::opaque_over;
use super::page::View;
use super::parse::REF_VIEWPORT;
use super::selector::{Part, State};
use super::targets::{ParsedPass, Pseudo, Target};

const PARTS: [(Pseudo, Part); 3] = [
    (Pseudo::Base, Part::Own),
    (Pseudo::Before, Part::Before),
    (Pseudo::After, Part::After),
];

/// The elements each target stands for, the outermost first.
const TARGETS: &[(Target, View, &[&str])] = &[
    (Target::Root, View::Browse, &["html", "body", "wimp"]),
    (
        Target::Container,
        View::Browse,
        &[
            "market-theme",
            "shell",
            "main-container",
            "container-row",
            "content-area",
            "main-slot",
        ],
    ),
    (Target::Main, View::Browse, &["main"]),
    (Target::Sidebar, View::Browse, &["sidebar"]),
    (
        Target::SidebarInner,
        View::Browse,
        &["sidebar-nav", "sidebar-content"],
    ),
    (Target::Footer, View::Browse, &["footer-player"]),
    (Target::Topbar, View::Browse, &["main-header"]),
    (Target::Titlebar, View::Browse, &["bar"]),
    (
        Target::Queue,
        View::Browse,
        &["queue-wrapper", "queue-panel"],
    ),
    (Target::Cards, View::Browse, &["card-box:0", "card:0"]),
    (
        Target::CardImage,
        View::Browse,
        &["card-cover-wrapper:0", "card-cover-img:0"],
    ),
    (
        Target::Menu,
        View::Browse,
        &["contextmenu-box", "contextmenu"],
    ),
    (Target::Text, View::Browse, &["theme-roles:text"]),
    (Target::Secondary, View::Browse, &["theme-roles:secondary"]),
    (Target::ProgressFill, View::Browse, &["progress-indicator"]),
    (Target::PrimaryButton, View::Browse, &["page-play-button"]),
    (
        Target::NowPlayingBg,
        View::NowPlaying,
        &["now-playing-background"],
    ),
    (Target::NowPlaying, View::NowPlaying, &["now-playing"]),
];

/// The boxes a region's surface is made of, the outermost first.
const SURFACES: &[(Target, &[&str])] = &[
    (
        Target::Sidebar,
        &["sidebar", "sidebar-nav", "sidebar-content"],
    ),
    (Target::Footer, &["footer-player"]),
    (Target::Topbar, &["main-header"]),
    (Target::Titlebar, &["bar"]),
    (Target::Queue, &["queue-wrapper", "queue-panel"]),
    (Target::Cards, &["card-box:0", "card:0"]),
    (Target::Cards, &["tile:0", "tile-item:0"]),
    (Target::Menu, &["contextmenu-box", "contextmenu"]),
];

/// `pass` with the rules that reach TIDAL's page weighed as a browser does;
/// what was guessed from a selector's name only fills the gaps.
pub(super) fn weighed(pass: &ParsedPass, looks: &Looks) -> ParsedPass {
    let mut out = pass.clone();
    for &(target, view, keys) in TARGETS {
        for (pseudo, part) in PARTS {
            let mut own = looks.cascade(view, keys, part);
            if let Some(guess) = pass.get(target, pseudo) {
                own.fill_from(guess);
            }
            if !own.is_empty() {
                out.targets.insert((target, pseudo), own);
            }
        }
    }
    // Tokens a theme sets on TIDAL's theme box are the page's as much as
    // those on the root.
    let inner = looks.cascade(
        View::Browse,
        &["market-theme", "shell", "main-container"],
        Part::Own,
    );
    let root = out.targets.entry((Target::Root, Pseudo::Base)).or_default();
    for (k, v) in inner.vars() {
        root.add(k, v, true);
    }
    // `scrollbar-color` is inherited, `scrollbar-width` is not.
    let chain = looks.chain(View::Browse, "main");
    let own = |els: &[usize], prop: &str| {
        els.iter().rev().find_map(|&el| {
            looks
                .get((View::Browse, el), Part::Own, State::Rest, prop)
                .filter(|v| v.themed && !matches!(v.text.as_str(), "unset" | "inherit"))
                .map(|v| v.text)
        })
    };
    if let Some(v) = own(&chain[chain.len().saturating_sub(1)..], "scrollbar-width") {
        out.main_scrollbar_width = Some(v);
    }
    if let Some(v) = own(&chain, "scrollbar-color") {
        out.main_scrollbar_color = Some(v);
    }
    out
}

pub(super) type Surfaces = BTreeMap<Target, Surface>;

/// The surfaces of the regions the theme's rules reach; those that keep the
/// colour of TIDAL's page without them, `tidal`, say nothing of it. On a `bare`
/// page, the app's own light one, TIDAL's dark paint has no place.
pub(super) fn surfaces(looks: &Looks, tidal: &Looks, bare: bool) -> Surfaces {
    let mut out = Surfaces::new();
    for &(target, keys) in SURFACES {
        let stacked = |l: &Looks, stock| l.stacked(View::Browse, keys, State::Rest, stock);
        let (mut s, themed) = stacked(looks, true);
        if !themed || out.contains_key(&target) {
            continue;
        }
        let mut say = s.say;
        if s.fill.a() == 0 {
            // Neither a rule against glass a part has not got nor a clear link
            // makes a box of it.
            if s.glass.is_none() && (say == Say::Nothing || keys[0].starts_with("tile")) {
                continue;
            }
            say = Say::Clear;
        } else if say == Say::Clear && s.fill == stacked(tidal, true).0.fill {
            say = Say::Nothing;
        }
        if bare {
            s = stacked(looks, false).0;
        }
        out.insert(target, Surface { say, ..s });
    }
    out
}

/// The surface TIDAL gives a region no rule of the theme's reaches.
pub(super) fn stock_surface(looks: &Looks, target: Target) -> Option<Surface> {
    SURFACES
        .iter()
        .find(|(t, _)| *t == target)
        .map(|(_, keys)| looks.stacked(View::Browse, keys, State::Rest, true).0)
}

pub(super) fn stock_dialog(looks: &Looks) -> Surface {
    let keys = ["confirm-modal"];
    looks.stacked(View::Browse, &keys, State::Rest, true).0
}

/// The page's backdrop as the theme leaves it.
#[derive(Debug, Default)]
pub(super) struct Canvas {
    pub base: Option<Color32>,
    pub layers: Vec<BackgroundLayer>,
    pub explicit: bool,
    /// An image on `#main` itself or on what it holds.
    pub on_main: bool,
}

/// Lays the backgrounds of `keys` over each other. An opaque colour hides
/// everything under it, a translucent one veils it.
pub(super) fn canvas(
    looks: &Looks,
    view: View,
    keys: &[usize],
    under: Color32,
    warnings: &mut Vec<String>,
) -> Canvas {
    let mut out = Canvas::default();
    for &el in keys {
        let at = (view, el);
        let inside_main = matches!(looks.key(view, el), "main" | "main-content" | "page");
        for part in [Part::Own, Part::Before, Part::After] {
            if !looks.drawn(at, part) || !looks.covers_box(at, part) {
                continue;
            }
            let (opacity, _) = looks.opacity(at, part);
            if let Some((c, true)) = looks.color(at, part, State::Rest, "background-color") {
                let c = Ink::new(c).fade(opacity).color();
                if c.a() >= 250 {
                    out.layers.clear();
                    out.base = Some(c);
                    out.explicit = true;
                } else if c.a() > 0 {
                    out.explicit = true;
                    if out.layers.is_empty() {
                        out.base = Some(opaque_over(c, out.base.unwrap_or(under)));
                    } else if out.layers.len() < IMPORTER_MAX_BG_LAYERS {
                        out.layers.push(BackgroundLayer::Linear {
                            angle_deg: 180.0,
                            stops: vec![(0.0, c), (1.0, c)],
                            oklab: false,
                        });
                    }
                }
            }
            let Some(img) = looks
                .get(at, part, State::Rest, "background-image")
                // TIDAL darkens the now-playing backdrop, a theme's too, for
                // the white words on it.
                .filter(|v| v.themed || (view == View::NowPlaying && out.explicit))
            else {
                continue;
            };
            let size = looks.get(at, part, State::Rest, "background-size");
            let blur = looks
                .get(at, part, State::Rest, "filter")
                .and_then(|v| {
                    let at = v.text.find("blur(")?;
                    css::length(
                        css::func(&v.text[at..], "blur")?,
                        14.0,
                        0.0,
                        super::parse::REF_VIEWPORT,
                    )
                })
                .unwrap_or(0.0);
            for layer in layers_of(
                &img.text,
                size.as_ref().map(|s| s.text.as_str()),
                opacity,
                blur,
                warnings,
            ) {
                out.explicit = true;
                if out.layers.is_empty()
                    && out
                        .base
                        .is_some_and(|b| layer_matches_opaque_base(&layer, b))
                {
                    continue;
                }
                out.on_main |= inside_main;
                if out.layers.len() < IMPORTER_MAX_BG_LAYERS && !out.layers.contains(&layer) {
                    out.layers.push(layer);
                }
            }
        }
    }
    out
}

/// The words of the first rank, then those of the second.
const TEXTS: &[&str] = &[
    "row:album:55:1:title-text",
    "theme-roles:text",
    "card-title-text:0",
    "tile-text:0:title",
];
const SECONDARY_TEXTS: &[&str] = &[
    "theme-roles:secondary",
    "card-subtitle:0",
    "tile-text:0:subtitle",
];
/// Cells of a row that TIDAL and the app write like its title.
const ROW_CELLS: &[&str] = &["row:album:55:1:artist:0", "row:album:55:1:duration-time"];

/// The colours `keys` write their words in, where the theme recolours them.
fn inks(looks: &Looks, keys: &[&str]) -> Vec<Color32> {
    keys.iter()
        .filter_map(|k| {
            let el = looks.element(View::Browse, k)?;
            let v = looks.ink(View::Browse, el, Part::Own, State::Rest)?;
            css::color(&v.text).filter(|c| v.themed && c.a() > 0)
        })
        .collect()
}

/// The colour most of `inks` share, the first of them on a tie. One that is
/// `plain` says less than one the theme picks for these words.
fn shared_ink(mut inks: Vec<Color32>, plain: impl Fn(&Color32) -> bool) -> Option<Color32> {
    if inks.iter().any(|c| !plain(c)) {
        inks.retain(|c| !plain(c));
    }
    let mut best: Option<(usize, Color32)> = None;
    for c in &inks {
        let n = inks.iter().filter(|o| *o == c).count();
        if best.is_none_or(|(b, _)| n > b) {
            best = Some((n, *c));
        }
    }
    best.map(|(_, c)| c)
}

pub(super) fn text_ink(looks: &Looks) -> Option<Color32> {
    // A colour only a heading or a card's title has is not that of every word.
    if inks(looks, &TEXTS[..2]).is_empty() {
        return None;
    }
    // TIDAL's own words are white.
    shared_ink(inks(looks, TEXTS), |c| super::opaque(*c) == Color32::WHITE)
}

pub(super) fn secondary_ink(looks: &Looks) -> Option<Color32> {
    let texts = inks(looks, TEXTS);
    let plain = |c: &Color32| *c == Color32::WHITE || texts.contains(c);
    // Many a theme gives a whole row one colour, which says nothing of the
    // second rank; a cell the theme sets apart from the title does.
    let mut found = inks(looks, SECONDARY_TEXTS);
    found.extend(inks(looks, ROW_CELLS).into_iter().filter(|c| !plain(c)));
    shared_ink(found, plain)
}

/// The titles in another colour than `text`, that of the other words.
pub(super) fn titles(looks: &Looks, text: Color32) -> TitlesSpec {
    let own = |key: &str| {
        let ink = *inks(looks, &[key]).first()?;
        let off: u32 = (0..3).map(|i| u32::from(ink[i].abs_diff(text[i]))).sum();
        (off > 24).then_some(ink)
    };
    TitlesSpec {
        page: own("theme-roles:headline"),
        header: own("page-title"),
        artist: own("theme-roles:artist-name"),
        section: own("theme-roles:subheadline"),
    }
}

/// The words of the regions that the theme writes in other colours than the
/// page's: `text`, `secondary` and `accent`, that of what plays.
pub(super) fn words(
    looks: &Looks,
    text: Color32,
    secondary: Color32,
    accent: Color32,
) -> RegionWords {
    let own = |keys: &[&str], page: Color32| {
        inks(looks, keys)
            .into_iter()
            .find(|ink| differs(*ink, page))
    };
    let on = |texts: &[&str], seconds: &[&str], playing: &[&str]| WordsSpec {
        text: own(texts, text),
        secondary: own(seconds, secondary),
        playing: own(playing, accent),
    };
    RegionWords {
        sidebar: on(
            &["lib-row:0:title"],
            &["lib-row:0:subtitle"],
            &["lib-row:1:title"],
        ),
        player_bar: on(&["footer-track-link:span"], &["footer-artist-name"], &[]),
        queue: on(
            &["queue-item:next:0:title"],
            &["queue-item:next:0:artists"],
            &["queue-roles:playing"],
        ),
        cards: on(
            &["card-title-text:0", "tile-text:0:title"],
            &["card-subtitle:0", "tile-text:0:subtitle"],
            &[],
        ),
        menu: on(&["contextmenu:0:label"], &[], &[]),
        dialog: on(&["confirm-modal:title"], &[], &[]),
    }
}

/// Whether the eye tells the ink from the `page`'s.
fn differs(ink: Color32, page: Color32) -> bool {
    let (ink, page) = (ink.to_srgba_unmultiplied(), page.to_srgba_unmultiplied());
    let off: u32 = (0..3).map(|i| u32::from(ink[i].abs_diff(page[i]))).sum();
    off > 24 || ink[3].abs_diff(page[3]) > 24
}

/// What a row turns into under the pointer (or pressed), over `window`.
pub(super) fn row_fill(looks: &Looks, state: State, window: Color32) -> Option<Color32> {
    let row = ["row:album:55:2"];
    let rest = looks.surface(View::Browse, &row, State::Rest);
    let fill = looks.surface(View::Browse, &row, state)?.fill;
    (fill.a() > 0 && rest.is_none_or(|r| r.fill != fill)).then(|| opaque_over(fill, window))
}

pub(super) fn play_button(looks: &Looks) -> Option<ButtonSpec> {
    const KEY: &str = "page-play-button";
    let fill = looks.surface(View::Browse, &[KEY], State::Rest)?.fill;
    let el = looks.element(View::Browse, KEY)?;
    // The pill's own colour is the app's, so a rule for its glass or its
    // opacity alone says nothing of the fill.
    let own = looks.color(
        (View::Browse, el),
        Part::Own,
        State::Rest,
        "background-color",
    );
    if fill.a() < 128 && !own.is_some_and(|(_, themed)| themed) {
        return None;
    }
    // Themes colour the label apart from the button, whose own colour is then
    // the icon's: the words are what has to be read.
    let words = looks
        .element(View::Browse, "page-play-button:label")
        .unwrap_or(el);
    let ink = looks
        .ink(View::Browse, words, Part::Own, State::Rest)
        .and_then(|v| css::color(&v.text))
        .filter(|c| c.a() > 0)
        .unwrap_or(Color32::WHITE);
    Some(ButtonSpec { fill, ink })
}

pub(super) fn progress_fill(looks: &Looks) -> Option<Color32> {
    let el = looks.element(View::Browse, "progress-indicator")?;
    let (c, themed) = looks.color(
        (View::Browse, el),
        Part::Own,
        State::Rest,
        "background-color",
    )?;
    // A theme that stretches the line over the whole bar gives it a faint
    // tint, in which the app's thin line would not be seen.
    (themed && c.a() >= FAINT).then_some(c)
}

const FAINT: u8 = 64;

/// The tint of a line that a theme takes out of its row and stretches over
/// the whole player bar.
pub(super) fn progress_tint(looks: &Looks) -> Option<Color32> {
    let bar = (View::Browse, looks.element(View::Browse, "progress-bar")?);
    let own = |prop: &str| {
        let v = looks.own(bar, Part::Own, prop).filter(|v| v.themed)?;
        Some(v.text.trim().to_ascii_lowercase())
    };
    if !matches!(own("position")?.as_str(), "fixed" | "absolute") {
        return None;
    }
    let size = |prop| css::length(&own(prop)?, 14.0, PLAYER_BAR_HEIGHT, REF_VIEWPORT);
    let tall = size("height").is_some_and(|h| h >= PLAYER_BAR_HEIGHT * 0.6)
        || size("top")
            .zip(size("bottom"))
            .is_some_and(|(top, bottom)| top + bottom <= PLAYER_BAR_HEIGHT * 0.4);
    let line = looks.element(View::Browse, "progress-indicator")?;
    let (c, themed) = looks.color(
        (View::Browse, line),
        Part::Own,
        State::Rest,
        "background-color",
    )?;
    (tall && themed && (1..FAINT).contains(&c.a())).then_some(c)
}

pub(super) fn radii(looks: &Looks, style: CornerStyle) -> Option<RadiiSpec> {
    let largest = |keys: &[(&str, f32)]| {
        keys.iter()
            .filter_map(|(k, size)| looks.radius(View::Browse, k, *size, State::Rest))
            .filter(|(_, themed)| *themed)
            .map(|(r, _)| r.min(MAX_CORNER_RADIUS))
            .reduce(f32::max)
    };
    let spec = RadiiSpec {
        style,
        card: largest(&[
            ("card:0", 180.0),
            ("card-cover-wrapper:0", 180.0),
            ("card-cover-img:0", 180.0),
            ("tile-item:0", 60.0),
        ]),
        button: largest(&[("page-play-button", 48.0)]),
        panel: largest(&[("queue-panel", 330.0)]),
        popup: largest(&[("contextmenu", 240.0), ("contextmenu-box", 240.0)]),
    };
    let any = spec
        .card
        .or(spec.button)
        .or(spec.panel)
        .or(spec.popup)
        .is_some();
    any.then_some(spec)
}

/// Each region's own outline. `None` when no rule that reaches the page
/// draws or removes one, so the theme's general border stands.
pub(super) fn edges(
    looks: &Looks,
    style: BorderStyle,
    hairline: Option<Color32>,
) -> Option<EdgesSpec> {
    let mut any = false;
    let mut edge = |keys: &[&str]| {
        let mut found = EdgeSpec::default();
        for own in keys.iter().filter_map(|k| looks.border(View::Browse, k)) {
            any = true;
            if let Some((width, color, sides)) = own
                && found.width <= 0.0
            {
                found = EdgeSpec {
                    width: width.clamp(0.5, MAX_BORDER_WIDTH),
                    color,
                    sides,
                };
            }
        }
        Some(found)
    };
    let spec = EdgesSpec {
        style,
        hairline,
        sidebar: edge(&["sidebar", "sidebar-nav"]),
        player_bar: edge(&["footer-player"]),
        topbar: edge(&["main-header"]),
        queue: edge(&["queue-panel"]),
        cards: edge(&["card:0", "card-box:0", "tile-item:0"]),
        menu: edge(&["contextmenu", "contextmenu-box"]),
    };
    any.then_some(spec)
}
