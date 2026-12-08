//! Linear gradients a theme writes that the plain top-to-bottom and
//! left-to-right ramps cannot say: an angle (`120deg`, `to top`), colour
//! stops at positions (`#fff 0%, #f0f 40%`), a gradient image longer than its
//! box (`background-size: 350%`), and an angle an animation turns
//! (`linear-gradient(var(--rotate), ...)` with `@keyframes` that move
//! `--rotate`: the cotton candy family's page and its pills).
//!
//! Parsed once per overlay change (the angle of a turning gradient is read
//! each frame by [`super::theme_motion::angle`]); painted as bands of the
//! box cut perpendicular to the gradient line, each coloured at its
//! vertices, so a rounded box keeps its corners.

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, vec2};

use super::plugin_slots::css;

/// The text a theme's `var(--name)` angle is kept as (instead of the empty
/// string an unknown variable resolves to), so the name survives to the
/// painter: `__spin(--rotate)`.
const SPIN: &str = "__spin(";

/// A linear gradient with an angle, stop positions, a length of its own, or
/// a turning angle.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Angled {
    /// Colour stops at positions along the gradient line (0 start, 1 end).
    pub stops: Vec<(f32, Color32)>,
    /// The CSS angle in degrees: 0 points up, 90 right, 180 down.
    pub angle: f32,
    /// The custom property an animation turns the angle by (`--rotate`).
    pub spin: Option<String>,
    /// How many times the box the gradient image is (`background-size`).
    pub size: [f32; 2],
    /// `background-position` as fractions of the room the image leaves.
    pub position: [f32; 2],
    /// The stops as written when one of them sits at a length (`#0000 1em`,
    /// `calc(100% - 1.5em)`: the cotton candy family's row lines): each
    /// position as a fraction of the gradient line plus points, worked out
    /// once the line's length is known ([`for_line`]). `stops` holds them
    /// with the points left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lengths: Option<Vec<(Option<[f32; 2]>, Color32)>>,
    /// The stops are interpolated in Oklab (`in_oklab`): one of them is
    /// not a legacy sRGB colour.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oklab: bool,
}

/// Whether a stop's colour is written in a modern colour syntax (not a hex,
/// name, `rgb()`, `hsl()` or `hwb()` colour). CSS interpolates a gradient
/// with such a stop in Oklab, where one of legacy colours only goes
/// through sRGB: Chromium's `linear-gradient(color-mix(in srgb, ...),
/// ...)` (the cotton candy family's menus) is lighter half way than the
/// sRGB ramp between the same two colours.
fn modern_color(word: &str) -> bool {
    ["color-mix(", "color(", "lab(", "lch(", "oklab(", "oklch("]
        .iter()
        .any(|f| css::starts_with_ignore_ascii_case(word, f))
}

/// How many pieces a stop pair is cut into to lay an Oklab ramp as sRGB
/// ones: the largest step off the curve is then under a point.
const OKLAB_STEPS: usize = 8;

/// `stops` with the colours between each pair worked out in Oklab and laid
/// as stops of their own, which the painter then ramps between in sRGB.
fn in_oklab(stops: &[(f32, Color32)]) -> Vec<(f32, Color32)> {
    let mut out = Vec::with_capacity(stops.len() * OKLAB_STEPS);
    for pair in stops.windows(2) {
        let ((a, ca), (b, cb)) = (pair[0], pair[1]);
        out.push((a, ca));
        if b > a && ca != cb {
            for k in 1..OKLAB_STEPS {
                let t = k as f32 / OKLAB_STEPS as f32;
                out.push((a + (b - a) * t, css::oklab_between(ca, cb, t)));
            }
        }
    }
    out.extend(stops.last().copied());
    out
}

/// Keeps the name of a `var(--x)` angle that nothing declares: the first
/// argument of a gradient (including `conic-gradient(from var(--x), ...)`),
/// so it is not lost when unknown variables resolve to nothing, borrowing
/// `value` when no replacement is needed.
pub fn keep_spin_cow<'a>(
    value: &'a str,
    vars: &std::collections::BTreeMap<String, String>,
) -> Cow<'a, str> {
    if !value.contains("gradient(") || !value.contains("var(--") {
        return Cow::Borrowed(value);
    }
    let mut out: Option<String> = None;
    let mut from = 0;
    loop {
        let hay = out.as_deref().unwrap_or(value);
        let Some(at) = hay[from..].find("gradient(") else {
            break;
        };
        let mut cursor = from + at + "gradient(".len();
        while hay
            .as_bytes()
            .get(cursor)
            .is_some_and(u8::is_ascii_whitespace)
        {
            cursor += 1;
        }
        // `conic-gradient(from var(--spin), ...)`
        if hay[cursor..].len() >= 5
            && hay[cursor..cursor + 4].eq_ignore_ascii_case("from")
            && hay.as_bytes()[cursor + 4].is_ascii_whitespace()
        {
            cursor += 5;
            while hay
                .as_bytes()
                .get(cursor)
                .is_some_and(u8::is_ascii_whitespace)
            {
                cursor += 1;
            }
        }
        if !hay[cursor..].starts_with("var(--") {
            from = cursor;
            continue;
        }
        let start = cursor;
        let name_start = start + "var(".len();
        let Some(end) = hay[name_start..].find([')', ',']) else {
            break;
        };
        let close = name_start + end;
        let name = hay[name_start..close].trim();
        // `var(--x, fallback)` has a fallback of its own: left alone.
        if hay.as_bytes()[close] == b')' && !vars.contains_key(name) {
            let name_owned = name.to_string();
            let buf = out.get_or_insert_with(|| value.to_string());
            let mut rep = String::with_capacity(SPIN.len() + name_owned.len() + 1);
            rep.push_str(SPIN);
            rep.push_str(&name_owned);
            rep.push(')');
            buf.replace_range(start..=close, &rep);
            from = start + SPIN.len();
        } else {
            from = close;
        }
    }
    match out {
        Some(s) => Cow::Owned(s),
        None => Cow::Borrowed(value),
    }
}

/// Keeps the name of a `var(--x)` angle that nothing declares: the first
/// argument of a gradient, so it is not lost when unknown variables resolve
/// to nothing.
pub fn keep_spin(value: &str, vars: &std::collections::BTreeMap<String, String>) -> String {
    keep_spin_cow(value, vars).into_owned()
}

const GRADIENT_CACHE_CAP: usize = 64;

thread_local! {
    static PARSE_CACHE: RefCell<Vec<(String, Option<Arc<Angled>>)>> =
        const { RefCell::new(Vec::new()) };
    static PARSE_ANY_CACHE: RefCell<Vec<(String, Option<Arc<Angled>>)>> =
        const { RefCell::new(Vec::new()) };
}

/// Cached [`parse`], returning a shared `Arc<Angled>` on hit without
/// re-parsing or cloning stops.
pub fn parse_cached(layer: &str) -> Option<Arc<Angled>> {
    let trimmed = layer.trim();
    css::func_ci(trimmed, "linear-gradient")?;
    PARSE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, entry)) = cache.iter().find(|(k, _)| k.as_str() == trimmed) {
            return entry.clone();
        }
        let parsed = parse_uncached(trimmed).map(Arc::new);
        if cache.len() >= GRADIENT_CACHE_CAP {
            cache.drain(..GRADIENT_CACHE_CAP / 2);
        }
        cache.push((trimmed.to_string(), parsed.clone()));
        parsed
    })
}

/// The gradient in `layer` if it needs this module's painter; `None` for
/// the plain vertical and horizontal ramps (and anything else).
pub fn parse(layer: &str) -> Option<Angled> {
    parse_cached(layer).map(|g| (*g).clone())
}

fn parse_uncached(layer: &str) -> Option<Angled> {
    let inner = css::func_ci(layer.trim(), "linear-gradient")?;
    let mut parts = css::split_top_iter(inner, ',');
    let first = parts.next()?;
    let mut angle_val = 180.0;
    let mut spin = None;
    let mut picked: Vec<(Option<f32>, Color32)> = Vec::new();
    let mut written: Vec<(Option<[f32; 2]>, Color32)> = Vec::new();
    let mut oklab = false;

    let mut parse_stop = |stop: &str| {
        let mut words = css::words_iter(stop.trim());
        let first_word = words.next()?;
        let color = css::color(first_word)?;
        oklab |= modern_color(first_word);
        let mut last_word = None;
        for w in words {
            last_word = Some(w);
        }
        let at = last_word.and_then(stop_position);
        picked.push((at.map(|[fraction, _]| fraction), color));
        written.push((at, color));
        Some(())
    };

    match direction(first) {
        Some((a, s)) => {
            angle_val = a;
            spin = s;
        }
        None => {
            let _ = parse_stop(first);
        }
    }
    for stop in parts {
        let _ = parse_stop(stop);
    }
    if picked.len() < 2 {
        return None;
    }
    let lengths = written
        .iter()
        .any(|(at, _)| at.is_some_and(|[_, points]| points != 0.0))
        .then_some(written);
    let stops = place(&picked);
    // Positions that spread the stops evenly (`0%` ... `100%` or none) are
    // the plain ramp's own.
    let last = (stops.len() - 1) as f32;
    let even = stops
        .iter()
        .enumerate()
        .all(|(i, (at, _))| (at - i as f32 / last).abs() < 1e-3);
    let plain_angle = [90.0, 180.0].iter().any(|a| (angle_val - a).abs() < 0.01);
    if spin.is_none() && plain_angle && even && lengths.is_none() && !oklab {
        return None;
    }
    Some(Angled {
        stops: if oklab { in_oklab(&stops) } else { stops },
        angle: angle_val,
        spin,
        size: [1.0, 1.0],
        position: [0.0, 0.0],
        lengths,
        oklab,
    })
}

/// A colour stop's position: a percentage, a length (`112px`, `1em` of
/// TIDAL's 14-point words) or both in `calc()`, as [fraction of the
/// gradient line, points].
fn stop_position(word: &str) -> Option<[f32; 2]> {
    // `%` against two references gives the fraction and the points apart.
    let at = |reference: f32| css::length(word, 14.0, reference, [0.0, 0.0]);
    let points = at(0.0)?;
    let fraction = (at(100.0)? - points) / 100.0;
    (points.is_finite() && fraction.is_finite()).then_some([fraction, points])
}

/// `g` with its stops at their places along a gradient line `line` points
/// long (a stop at a length among them); `g` itself otherwise.
pub fn for_line(g: &Angled, line: f32) -> std::borrow::Cow<'_, Angled> {
    let Some(written) = g.lengths.as_ref().filter(|_| line > 0.0) else {
        return std::borrow::Cow::Borrowed(g);
    };
    let picked: Vec<(Option<f32>, Color32)> = written
        .iter()
        .map(|(at, color)| {
            (
                at.map(|[fraction, points]| fraction + points / line),
                *color,
            )
        })
        .collect();
    let stops = place(&picked);
    std::borrow::Cow::Owned(Angled {
        stops: if g.oklab { in_oklab(&stops) } else { stops },
        lengths: None,
        ..g.clone()
    })
}

/// The length of `g`'s gradient line in a box `size` points large at its
/// own angle: CSS's, from corner to corner along the angle.
pub fn line_length(g: &Angled, size: egui::Vec2) -> f32 {
    let radians = g.angle.to_radians();
    (size.x * g.size[0] * radians.sin()).abs() + (size.y * g.size[1] * radians.cos()).abs()
}

/// Cached [`parse_any`], returning a shared `Arc<Angled>` on hit.
pub fn parse_any_cached(value: &str) -> Option<Arc<Angled>> {
    let trimmed = value.trim();
    css::find_ignore_ascii_case(trimmed, "linear-gradient(")?;
    PARSE_ANY_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, entry)) = cache.iter().find(|(k, _)| k.as_str() == trimmed) {
            return entry.clone();
        }
        let parsed = parse_any_uncached(trimmed).map(Arc::new);
        if cache.len() >= GRADIENT_CACHE_CAP {
            cache.drain(..GRADIENT_CACHE_CAP / 2);
        }
        cache.push((trimmed.to_string(), parsed.clone()));
        parsed
    })
}

/// Any `linear-gradient(...)` in `value` as an angled gradient, the plain
/// ramps too (a border image's: the cotton candy family's row lines, `to
/// right` fading in and out).
pub fn parse_any(value: &str) -> Option<Angled> {
    parse_any_cached(value).map(|g| (*g).clone())
}

fn parse_any_uncached(value: &str) -> Option<Angled> {
    let trimmed = value.trim();
    let at = css::find_ignore_ascii_case(trimmed, "linear-gradient(")?;
    let rest = &trimmed[at..];
    let mut depth = 0;
    let end = rest.char_indices().find_map(|(i, c)| {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        None
    })?;
    let layer = &rest[..=end];
    if let Some(g) = parse_uncached(layer) {
        return Some(g);
    }
    let inner = css::func_ci(layer, "linear-gradient")?;
    let mut parts = css::split_top_iter(inner, ',');
    let first = parts.next()?;
    let mut angle_val = 180.0;
    let mut colors = Vec::new();
    match direction(first) {
        Some((a, _)) => angle_val = a,
        None => {
            if let Some(c) = css::words_iter(first.trim()).next().and_then(css::color) {
                colors.push(c);
            }
        }
    }
    for s in parts {
        if let Some(c) = css::words_iter(s.trim()).next().and_then(css::color) {
            colors.push(c);
        }
    }
    if colors.len() < 2 {
        return None;
    }
    let last = (colors.len() - 1) as f32;
    Some(Angled {
        lengths: None,
        stops: colors
            .iter()
            .enumerate()
            .map(|(i, c)| (i as f32 / last, *c))
            .collect(),
        angle: angle_val,
        spin: None,
        size: [1.0, 1.0],
        position: [0.0, 0.0],
        oklab: false,
    })
}

/// The colour `g` has at `t` along its line (0 start, 1 end).
pub fn color_at(g: &Angled, t: f32) -> Color32 {
    let Some(first) = g.stops.first() else {
        return Color32::TRANSPARENT;
    };
    if t <= first.0 {
        return first.1;
    }
    for pair in g.stops.windows(2) {
        let ((a, ca), (b, cb)) = (pair[0], pair[1]);
        if t <= b {
            let k = if b > a { (t - a) / (b - a) } else { 1.0 };
            return ca.lerp_to_gamma(cb, k);
        }
    }
    g.stops.last().map_or(Color32::TRANSPARENT, |s| s.1)
}

/// CSS's rules for stops without a position: the first is at 0, the last at
/// 1, none goes before the one ahead of it, and a run of them is spread
/// evenly between its neighbours.
fn place(picked: &[(Option<f32>, Color32)]) -> Vec<(f32, Color32)> {
    let last = picked.len() - 1;
    let mut at: Vec<Option<f32>> = picked.iter().map(|(at, _)| *at).collect();
    at[0] = Some(at[0].unwrap_or(0.0));
    at[last] = Some(at[last].unwrap_or(1.0));
    let mut high = f32::MIN;
    for slot in at.iter_mut().flatten() {
        *slot = slot.max(high);
        high = *slot;
    }
    let mut i = 0;
    while i < at.len() {
        if at[i].is_some() {
            i += 1;
            continue;
        }
        let start = i - 1;
        let mut end = i;
        while at[end].is_none() {
            end += 1;
        }
        let (a, b) = (at[start].unwrap_or(0.0), at[end].unwrap_or(1.0));
        for (k, slot) in at.iter_mut().enumerate().take(end).skip(start + 1) {
            *slot = Some(a + (b - a) * (k - start) as f32 / (end - start) as f32);
        }
        i = end;
    }
    picked
        .iter()
        .zip(at)
        .map(|((_, color), at)| (at.unwrap_or(0.0), *color))
        .collect()
}

/// The gradient's first argument when it is a direction: the angle in
/// degrees and, for a turning one, the custom property's name.
fn direction(head: &str) -> Option<(f32, Option<String>)> {
    let head = head.trim();
    if let Some(name) =
        css::strip_prefix_ignore_ascii_case(head, SPIN).and_then(|r| r.strip_suffix(')'))
    {
        return Some((0.0, Some(name.trim().to_string())));
    }
    if let Some(to) = css::strip_prefix_ignore_ascii_case(head, "to ") {
        let (mut x, mut y) = (0, 0);
        for word in to.split_whitespace() {
            if word.eq_ignore_ascii_case("top") {
                y = -1;
            } else if word.eq_ignore_ascii_case("bottom") {
                y = 1;
            } else if word.eq_ignore_ascii_case("left") {
                x = -1;
            } else if word.eq_ignore_ascii_case("right") {
                x = 1;
            } else {
                return None;
            }
        }
        // A corner's angle depends on the box's shape; the square's
        // diagonal stands in.
        let angle = match (x, y) {
            (0, -1) => 0.0,
            (1, -1) => 45.0,
            (1, 0) => 90.0,
            (1, 1) => 135.0,
            (0, 1) => 180.0,
            (-1, 1) => 225.0,
            (-1, 0) => 270.0,
            (-1, -1) => 315.0,
            _ => return None,
        };
        return Some((angle, None));
    }
    angle(head).map(|a| (a, None))
}

/// A CSS angle (`120deg`, `.5turn`, `1.5rad`, `100grad`) in degrees.
pub fn angle(value: &str) -> Option<f32> {
    let v = value.trim();
    for (unit, scale) in [
        ("deg", 1.0),
        ("grad", 0.9),
        ("rad", 180.0 / std::f32::consts::PI),
        ("turn", 360.0),
    ] {
        if let Some(n) = css::strip_suffix_ignore_ascii_case(v, unit) {
            return n.trim().parse::<f32>().ok().map(|n| n * scale);
        }
    }
    None
}

/// `background-size` of `350% 355%` as factors of the box (one value is
/// both; anything else is the box's own size).
pub fn size_of(value: Option<&str>) -> [f32; 2] {
    let mut parts = value.unwrap_or("").split_whitespace().map(|p| {
        p.strip_suffix('%')
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(1.0, |v| (v / 100.0).clamp(0.01, 50.0))
    });
    let first = parts.next().unwrap_or(1.0);
    [first, parts.next().unwrap_or(first)]
}

/// Paints `g` in `rect` (inside its rounded `corners` when it has them)
/// at `angle` degrees, its image placed by `position`.
pub fn paint(
    painter: &Painter,
    rect: Rect,
    corners: Option<CornerRadius>,
    g: &Angled,
    angle: f32,
    position: [f32; 2],
) {
    if let Some(mesh) = mesh(rect, corners, g, angle, position) {
        painter.add(mesh);
    }
}

/// [`paint`]'s shape, for a caller that places it under what it draws
/// next (a plugin box's gradient under its words).
pub fn mesh(
    rect: Rect,
    corners: Option<CornerRadius>,
    g: &Angled,
    angle: f32,
    position: [f32; 2],
) -> Option<egui::Mesh> {
    if g.stops.len() < 2 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return None;
    }
    let (gw, gh) = (rect.width() * g.size[0], rect.height() * g.size[1]);
    let image = Rect::from_min_size(
        rect.min
            - vec2(
                (gw - rect.width()) * position[0],
                (gh - rect.height()) * position[1],
            ),
        vec2(gw, gh),
    );
    let radians = angle.to_radians();
    let dir = vec2(radians.sin(), -radians.cos());
    // The gradient line reaches the corners the angle points to.
    let line = (gw * dir.x).abs() + (gh * dir.y).abs();
    if line < 1e-3 {
        return None;
    }
    let g = &*for_line(g, line);
    let along = |p: Pos2| (p - image.center()).dot(dir) / line + 0.5;
    let quad;
    let poly_outline;
    let outline: &[Pos2] = match corners {
        Some(c) => {
            poly_outline = super::plugin_dom::rounded_outline(rect, c);
            &poly_outline
        }
        None => {
            quad = [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
            ];
            &quad
        }
    };
    let ts = outline.iter().map(|p| along(*p));
    let (lo, hi) = ts.fold((f32::MAX, f32::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
    // The colour at `t` inside the band whose middle is `mid`: the band
    // lies between two stops, and its edges take that stretch's colours, so
    // two stops at one place (a hard stop: HorizontalVolumeSlider's fill
    // ending at the volume) change colour at once instead of blending
    // across the next band.
    let colour = |t: f32, mid: f32| {
        let first = g.stops[0];
        let last = g.stops[g.stops.len() - 1];
        if mid <= first.0 {
            return first.1;
        }
        if mid >= last.0 {
            return last.1;
        }
        let i = g.stops.iter().rposition(|(at, _)| *at <= mid).unwrap_or(0);
        let (a, b) = (g.stops[i], g.stops[(i + 1).min(g.stops.len() - 1)]);
        let span = (b.0 - a.0).max(1e-5);
        a.1.lerp_to_gamma(b.1, ((t - a.0) / span).clamp(0.0, 1.0))
    };
    // Band edges: the box's own extent and every stop inside it, iterated
    // without allocating a temporary `Vec<f32>` or per-band clip buffers.
    let mut mesh = egui::Mesh::default();
    let mut scratch = Vec::with_capacity(outline.len() + 4);
    let mut poly = Vec::with_capacity(outline.len() + 4);
    let mut emit_band = |a: f32, b: f32| {
        if b - a < 1e-6 {
            return;
        }
        super::plugin_dom::clip_band_into(outline, along, a, b, &mut scratch, &mut poly);
        if poly.len() < 3 {
            return;
        }
        let first = mesh.vertices.len() as u32;
        for p in &poly {
            mesh.colored_vertex(*p, colour(along(*p).clamp(a, b), (a + b) / 2.0));
        }
        for i in 1..poly.len() as u32 - 1 {
            mesh.add_triangle(first, first + i, first + i + 1);
        }
    };
    let mut prev = lo;
    for &(at, _) in &g.stops {
        if at > lo && at < hi {
            emit_band(prev, at);
            prev = at;
        }
    }
    emit_band(prev, hi);
    Some(mesh)
}

#[cfg(test)]
mod tests {
    use egui::pos2;

    use super::*;

    const RED: Color32 = Color32::from_rgb(255, 0, 0);
    const BLUE: Color32 = Color32::from_rgb(0, 0, 255);

    #[test]
    fn a_gradients_angle_and_stop_positions_are_read() {
        let g = parse("linear-gradient(120deg, #ff0000 0%, #00ff00 40%, #0000ff)").unwrap();
        assert_eq!(g.angle, 120.0);
        let at: Vec<f32> = g.stops.iter().map(|s| s.0).collect();
        assert_eq!(at, vec![0.0, 0.4, 1.0]);
        assert_eq!(
            parse("linear-gradient(to left, red, blue)").unwrap().angle,
            270.0
        );
        assert_eq!(
            parse("linear-gradient(.25turn, red, blue)"),
            None,
            "a quarter turn is 90deg: plain"
        );
        assert_eq!(
            parse("linear-gradient(.125turn, red, blue)").unwrap().angle,
            45.0
        );
        // The plain ramps keep their own, cheaper path.
        assert_eq!(parse("linear-gradient(180deg, red, blue)"), None);
        assert_eq!(parse("linear-gradient(to right, red, blue)"), None);
        assert_eq!(parse("linear-gradient(red, blue)"), None);
        assert_eq!(
            parse("linear-gradient(to bottom, red 0%, blue 100%)"),
            None,
            "positions that are the even ones change nothing"
        );
        assert!(parse("linear-gradient(to bottom, red 0%, blue 60%)").is_some());
    }

    #[test]
    fn stops_without_a_position_are_spread_between_their_neighbours() {
        let g = parse("linear-gradient(45deg, red, #00ff00, #0000ff 80%, #ffffff)").unwrap();
        let at: Vec<f32> = g.stops.iter().map(|s| s.0).collect();
        assert!((at[1] - 0.4).abs() < 1e-5, "{at:?}");
        assert_eq!((at[0], at[2], at[3]), (0.0, 0.8, 1.0));
    }

    #[test]
    fn a_turning_angle_keeps_its_variable_and_a_declared_one_is_left_alone() {
        let none = std::collections::BTreeMap::new();
        let kept = keep_spin("linear-gradient(var(--rotate), red, blue)", &none);
        assert_eq!(kept, "linear-gradient(__spin(--rotate), red, blue)");
        let g = parse(&kept).unwrap();
        assert_eq!(g.spin.as_deref(), Some("--rotate"));
        let known =
            std::collections::BTreeMap::from([("--rotate".to_string(), "45deg".to_string())]);
        let value = "linear-gradient(var(--rotate), red, blue)";
        assert_eq!(keep_spin(value, &known), value);
        let fallback = "linear-gradient(var(--rotate, 10deg), red, blue)";
        assert_eq!(keep_spin(fallback, &none), fallback);
    }

    fn painted(g: &Angled, angle: f32, rect: Rect) -> Vec<(Pos2, Color32)> {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), rect, None, g, angle, g.position);
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Mesh(m) => Some(m.vertices.iter().map(|v| (v.pos, v.color))),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// The cotton candy family's row line, `border-image: linear-gradient(to
    /// right, #0000 1em, #0000 2%, ... 80%, #ffffff00 calc(100% - 1.5em),
    /// #0000 100%)`: a stop at a length sits that far along the line
    /// (Chromium: the fade ends 21 points from a 1451-point row's end, at
    /// 98.6 %). The length was dropped and the stop spread half way between
    /// its neighbours (90 %), so the line faded out over half the distance.
    #[test]
    fn a_stop_at_a_length_sits_that_far_along_the_line() {
        let g = parse(
            "linear-gradient(to right, #0000 1em, #0000 2%, #ff0000 20%, #ff0000 80%,              #ff000000 calc(100% - 1.5em), #0000 100%)",
        )
        .expect("an angled gradient");
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1451.0, 2.0));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), rect, None, &g, g.angle, g.position);
        });
        out.textures_delta.clear();
        let at = |x: f32| {
            crate::ui::plugin_dom::test_colour_at(&out.shapes, pos2(x, 1.0), Color32::BLACK).r()
        };
        // 90 % along: about half way through the fade (Chromium 46 % red).
        let red = at(1451.0 * 0.9);
        assert!((100..=140).contains(&red), "90 % along: {red}");
        // Nothing past 1451 - 21.
        assert!(at(1440.0) <= 3, "near the end: {}", at(1440.0));
        assert!(at(1451.0 * 0.5) >= 250, "the middle is the line's colour");
    }

    #[test]
    fn a_diagonal_gradient_runs_from_one_corner_to_the_other() {
        let g = Angled {
            stops: vec![(0.0, RED), (1.0, BLUE)],
            angle: 135.0,
            spin: None,
            size: [1.0, 1.0],
            position: [0.0, 0.0],
            lengths: None,
            oklab: false,
        };
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let v = painted(&g, 135.0, rect);
        let near = |p: Pos2| v.iter().find(|(q, _)| (*q - p).length() < 0.5).unwrap().1;
        assert_eq!(near(pos2(0.0, 0.0)), RED, "starts red at the top left");
        assert_eq!(
            near(pos2(100.0, 100.0)),
            BLUE,
            "ends blue at the bottom right"
        );
        // The other two corners are the middle of the line.
        let mid = near(pos2(100.0, 0.0));
        assert!(
            (i32::from(mid.r()) - 128).abs() < 4 && (i32::from(mid.b()) - 128).abs() < 4,
            "{mid:?}"
        );
        // Turned half a turn, it runs the other way.
        let v = painted(&g, 315.0, rect);
        let near = |p: Pos2| v.iter().find(|(q, _)| (*q - p).length() < 0.5).unwrap().1;
        assert_eq!(near(pos2(0.0, 0.0)), BLUE);
    }

    /// Two stops at one place change colour there at once: red up to 60 %,
    /// blue after it (HorizontalVolumeSlider's fill). The band after the
    /// stop blended from red to blue across the rest of the box.
    #[test]
    fn a_hard_stop_changes_colour_at_once() {
        let g = parse("linear-gradient(to right, #ff0000 60%, #0000ff 60%)").unwrap();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 10.0));
        let v = painted(&g, g.angle, rect);
        for (p, c) in &v {
            if p.x < 59.5 {
                assert_eq!(*c, RED, "{p:?}");
            } else if p.x > 60.5 {
                assert_eq!(*c, BLUE, "{p:?}");
            }
        }
        // The vertices on the stop belong to both bands, one of each colour.
        let on: Vec<Color32> = v
            .iter()
            .filter(|(p, _)| (p.x - 60.0).abs() < 0.5)
            .map(|(_, c)| *c)
            .collect();
        assert!(on.contains(&RED) && on.contains(&BLUE), "{on:?}");
    }

    #[test]
    fn an_oversized_image_shows_the_part_its_position_names() {
        let g = Angled {
            stops: vec![(0.0, RED), (1.0, BLUE)],
            angle: 90.0,
            spin: None,
            size: [4.0, 4.0],
            position: [0.0, 0.0],
            lengths: None,
            oklab: false,
        };
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let start = painted(&g, 90.0, rect);
        let end_of_box = start.iter().find(|(p, _)| p.x > 99.0).unwrap().1;
        assert!(
            end_of_box.b() < 80,
            "a quarter of the way: mostly red, {end_of_box:?}"
        );
        let far = painted(&g, 90.0, rect)
            .iter()
            .map(|(_, c)| c.b())
            .max()
            .unwrap();
        assert!(far < 80);
        let moved = {
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                paint(ui.painter(), rect, None, &g, 90.0, [1.0, 1.0]);
            });
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Mesh(m) => Some(m.vertices.iter().map(|v| v.color.b())),
                    _ => None,
                })
                .flatten()
                .max()
                .unwrap()
        };
        assert!(
            moved > 200,
            "at the far position the last quarter shows: {moved}"
        );
    }

    #[test]
    fn gradient_parse_cache_and_keep_spin_cow_fast_paths() {
        let empty = std::collections::BTreeMap::new();
        let kept = keep_spin_cow("linear-gradient(120deg, red, blue)", &empty);
        assert!(matches!(kept, Cow::Borrowed(_)));
        let css = "linear-gradient(120deg, #ff0000 0%, #00ff00 40%, #0000ff)";
        let plain = "linear-gradient(to right, red, blue)";
        let a = parse_cached(css).expect("cached gradient");
        let b = parse_cached(css).expect("cached gradient hit");
        assert!(Arc::ptr_eq(&a, &b));
        assert!(parse_cached(plain).is_none());

        #[cfg(feature = "demo")]
        {
            let before = crate::bench::thread_allocations();
            let _ = std::hint::black_box(keep_spin_cow(css, &empty));
            let _ = std::hint::black_box(parse_cached(css));
            let _ = std::hint::black_box(parse_cached(plain));
            let _ = std::hint::black_box(angle("120DEG"));
            let after = crate::bench::thread_allocations();
            assert_eq!(
                after - before,
                0,
                "expected zero heap allocs on cached/plain gradient fast paths"
            );
        }
    }

    #[test]
    fn keep_spin_cow_preserves_conic_from_var_angle() {
        let empty = std::collections::BTreeMap::new();
        let css = "conic-gradient(from var(--spin), #33ffee 0%, #ff4499 50%, #33ffee 100%)";
        assert_eq!(
            keep_spin_cow(css, &empty),
            "conic-gradient(from __spin(--spin), #33ffee 0%, #ff4499 50%, #33ffee 100%)"
        );
        // Registered @property defaults live under "@property --spin", so --spin is
        // preserved as __spin(--spin) for live animation rather than frozen at 0deg.
        let mut with_prop = std::collections::BTreeMap::new();
        with_prop.insert("@property --spin".into(), "0deg".into());
        assert_eq!(
            keep_spin_cow(css, &with_prop),
            "conic-gradient(from __spin(--spin), #33ffee 0%, #ff4499 50%, #33ffee 100%)"
        );
    }
}
