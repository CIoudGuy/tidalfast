//! The boxes a theme draws round the song list, the search field, the two ends
//! of the player bar, Home's tiles and the sidebar's entries, the line along
//! each song's row, and what becomes of rows and cards under the pointer.

use std::collections::BTreeMap;

use egui::Color32;

use crate::ui::plugin_slots::css;
use crate::ui::theme_gradient;
use crate::ui::theme_layout::box_shadows;

use super::super::boxes::{BoxShadowSpec, BoxSpec, BoxesSpec, EntriesSpec};
use super::super::ramp::Ramp;
use super::super::schema::{BorderStyle, CornerStyle, EdgeSpec, RadiiSpec};
use super::background::images;
use super::looks::{Ink, Looks, SIDES};
use super::page::View;
use super::parse::REF_VIEWPORT;
use super::selector::{Part, State};

const EM: f32 = 14.0;
/// A row of the song list.
const SONG: &str = "row:album:55:2";

pub(super) fn boxes(
    looks: &Looks,
    border: BorderStyle,
    hairline: Option<Color32>,
    corners: CornerStyle,
    radii: Option<&RadiiSpec>,
) -> BoxesSpec {
    let drawn = |key, size| round(looks, key, size, State::Rest).filter(BoxSpec::shows);
    let own_corners = corners != CornerStyle::Default || radii.is_some_and(|r| r.button.is_some());
    BoxesSpec {
        border,
        corners,
        hairline,
        songs: drawn("list-panel", 800.0),
        song_line: edge(looks, SONG).filter(|e| e.width > 0.0),
        search: search(looks, border != BorderStyle::None, own_corners),
        track: drawn("track-content", 48.0),
        buttons: drawn("utility-buttons", 32.0),
        tiles: drawn("tile-item:0", 60.0).map(|b| BoxSpec {
            ink: ink(looks, "tile-text:0:title", State::Rest),
            padding: [0.0; 4],
            ..b
        }),
        entries: entries(looks),
        song_hover: lit(looks, &[SONG]).map(|fill| BoxSpec {
            fill: Some(fill),
            radius: radius(looks, SONG, 55.0, State::Hover),
            ..BoxSpec::default()
        }),
        card_hover: lit(looks, &["card-box:0", "card:0"]).map(|fill| BoxSpec {
            fill: Some(fill),
            ramp: ramp(looks, "card:0", State::Hover),
            ink: ink(looks, "card-title-text:0", State::Hover),
            ..BoxSpec::default()
        }),
        menu: ramp(looks, "contextmenu", State::Rest),
    }
}

/// The sidebar's entries: one that rests, the same under the pointer and that
/// of the open page.
fn entries(looks: &Looks) -> Option<EntriesSpec> {
    const IDLE: &str = "sidebar:sidebar-explore";
    const OPEN: &str = "sidebar:sidebar-music";
    let entry = |key: &str, state| {
        let words = format!("{key}:label");
        round(looks, key, 40.0, state).map(|b| BoxSpec {
            ink: ink(looks, &words, state),
            padding: [0.0; 4],
            ..b
        })
    };
    let idle = (View::Browse, looks.element(View::Browse, IDLE)?);
    let margin = |side: &str| {
        let v = looks.own(idle, Part::Own, side).filter(|v| v.themed)?;
        css::length(v.text.trim(), EM, 0.0, REF_VIEWPORT).filter(|n| n.is_finite())
    };
    let found = EntriesSpec {
        idle: entry(IDLE, State::Rest)?,
        hover: entry(IDLE, State::Hover)?,
        open: entry(OPEN, State::Rest)?,
        gap: ["margin-top", "margin-bottom"]
            .into_iter()
            .filter_map(margin)
            .sum::<f32>()
            .max(0.0),
    };
    (found != EntriesSpec::default()).then_some(found)
}

/// The words of `key`, where the theme colours them.
fn ink(looks: &Looks, key: &str, state: State) -> Option<Color32> {
    let el = looks.element(View::Browse, key)?;
    let v = looks.ink(View::Browse, el, Part::Own, state)?;
    css::color(&v.text).filter(|c| v.themed && c.a() > 24)
}

/// What the boxes of `keys` turn into under the pointer.
fn lit(looks: &Looks, keys: &[&str]) -> Option<Color32> {
    let fill = |state| looks.surface(View::Browse, keys, state).map(|s| s.fill);
    fill(State::Hover).filter(|c| c.a() > 4 && fill(State::Rest) != Some(*c))
}

/// The gradient across `key`'s box, where it has a straight one alone.
fn ramp(looks: &Looks, key: &str, state: State) -> Option<Ramp> {
    let at = (View::Browse, looks.element(View::Browse, key)?);
    let own = |prop: &str| looks.get(at, Part::Own, state, prop);
    let image = own("background-image").filter(|v| v.themed)?;
    let [image] = images(&image.text)[..] else {
        return None;
    };
    let whole = |v: &str| {
        matches!(
            v,
            "auto" | "100%" | "100% 100%" | "cover" | "unset" | "initial"
        )
    };
    if !image.trim_start().starts_with("linear-gradient(")
        || own("background-size").is_some_and(|v| !whole(v.text.trim()))
    {
        return None;
    }
    let line = theme_gradient::parse_any_cached(image).filter(|g| g.spin.is_none())?;
    let under = looks
        .color(at, Part::Own, state, "background-color")
        .map_or(Color32::TRANSPARENT, |(c, _)| c);
    let (opacity, _) = looks.opacity(at, Part::Own);
    Ramp::sampled(line.angle, |t| {
        let c = Ink::new(theme_gradient::color_at(&line, t));
        c.over(Ink::new(under)).fade(opacity).color()
    })
}

/// The theme's box round `key`, whose shorter side is `size` points.
fn round(looks: &Looks, key: &str, size: f32, state: State) -> Option<BoxSpec> {
    let at = (View::Browse, looks.element(View::Browse, key)?);
    let padding = |side| {
        let v = looks.own(at, Part::Own, &format!("padding-{side}"))?;
        css::length(v.text.trim(), EM, size, REF_VIEWPORT).filter(|n| v.themed && n.is_finite())
    };
    let [shadow, glow] = shadows(looks, at, state);
    Some(BoxSpec {
        fill: looks.surface(View::Browse, &[key], state).map(|s| s.fill),
        ramp: ramp(looks, key, state),
        ink: None,
        radius: radius(looks, key, size, state),
        border: edge(looks, key),
        padding: SIDES.map(|side| padding(side).unwrap_or(0.0)),
        shadow,
        glow,
    })
}

/// The corners the theme gives `key`.
fn radius(looks: &Looks, key: &str, size: f32, state: State) -> Option<f32> {
    let (radius, themed) = looks.radius(View::Browse, key, size, state)?;
    themed.then_some(radius)
}

/// The header's search field. TIDAL's is a pill without an outline, which it
/// stays under a theme that gives the page's buttons other corners
/// (`own_corners`) or its panels a border (`outlined`) and not the field.
fn search(looks: &Looks, outlined: bool, own_corners: bool) -> Option<BoxSpec> {
    const KEY: &str = "search-field";
    let mut found = round(looks, KEY, 36.0, State::Rest)?;
    found.padding = [0.0; 4];
    if outlined {
        found.border.get_or_insert_default();
    }
    if own_corners && found.radius.is_none() {
        let own = looks.radius(View::Browse, KEY, 36.0, State::Rest);
        found.radius = own.map(|(r, _)| r);
    }
    let input = looks.element(View::Browse, "search-input")?;
    found.ink = looks
        .color((View::Browse, input), Part::Own, State::Rest, "color")
        .and_then(|(c, themed)| (themed && c.a() > 24).then_some(c));
    (found != BoxSpec::default()).then_some(found)
}

/// The border a theme gives `key`: a width of 0 where it takes it off.
fn edge(looks: &Looks, key: &str) -> Option<EdgeSpec> {
    let found = looks.border(View::Browse, key)?;
    Some(
        found.map_or_else(EdgeSpec::default, |(width, color, sides)| EdgeSpec {
            width,
            color,
            sides,
        }),
    )
}

/// The first shadow a theme lays outside the box, and the first inside it.
fn shadows(looks: &Looks, at: (View, usize), state: State) -> [Option<BoxShadowSpec>; 2] {
    let layers = looks
        .get(at, Part::Own, state, "box-shadow")
        .filter(|v| v.themed)
        .map(|v| box_shadows(Some(&v.text), &BTreeMap::new(), REF_VIEWPORT, EM))
        .unwrap_or_default();
    [false, true].map(|inset| {
        let layer = layers
            .iter()
            .find(|l| l.inset == inset && l.color.a() > 4)?;
        Some(BoxShadowSpec {
            offset: [layer.offset_x, layer.offset_y],
            blur: layer.blur,
            spread: layer.spread,
            color: layer.color,
        })
    })
}
