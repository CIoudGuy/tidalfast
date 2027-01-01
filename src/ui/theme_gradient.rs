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
use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, vec2};

use super::plugin_slots::css;

/// The text a theme's `var(--name)` angle is kept as (instead of the empty
/// string an unknown variable resolves to), so the name survives to the
/// painter: `__spin(--rotate)`.
const SPIN: &str = "__spin(";

/// Leading marker stored in [`Angled::lengths`] for `repeating-linear-gradient`
/// and `-webkit-repeating-linear-gradient` so `Angled` keeps its exact struct
/// layout while preserving repeating stop semantics across line lengths.
const REPEAT_MARKER: (Option<[f32; 2]>, Color32) = (None, Color32::PLACEHOLDER);

/// Maximum number of repeated cycles expanded into bands for a single
/// `repeating-linear-gradient` paint.
const MAX_REPEAT_CYCLES: i32 = 256;

/// How many colour stops of one gradient are read: far more than a drawing has,
/// and few enough to repeat [`MAX_REPEAT_CYCLES`] times.
pub(crate) const MAX_STOPS: usize = 256;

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
        if hay
            .as_bytes()
            .get(cursor..cursor + 4)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"from"))
            && hay
                .as_bytes()
                .get(cursor + 4)
                .is_some_and(u8::is_ascii_whitespace)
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
const MESH_CACHE_CAP: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
struct AngledMeshKey {
    size: [u32; 2],
    corners: Option<CornerRadius>,
    angle: u32,
    position: [u32; 2],
    grad_hash: u64,
}

fn size_key(rect: Rect) -> [u32; 2] {
    let q = |v: f32| (v.max(0.0) * 16.0).round().min(u32::MAX as f32) as u32;
    [q(rect.width()), q(rect.height())]
}

fn hash_angled(g: &Angled) -> u64 {
    let mut h = DefaultHasher::new();
    g.size[0].to_bits().hash(&mut h);
    g.size[1].to_bits().hash(&mut h);
    g.oklab.hash(&mut h);
    g.stops.len().hash(&mut h);
    for (at, c) in &g.stops {
        at.to_bits().hash(&mut h);
        c.to_array().hash(&mut h);
    }
    if let Some(lengths) = &g.lengths {
        lengths.len().hash(&mut h);
        for (at, c) in lengths {
            at.map(|[a, b]| [a.to_bits(), b.to_bits()]).hash(&mut h);
            c.to_array().hash(&mut h);
        }
    }
    h.finish()
}

type AngledMeshEntry = (AngledMeshKey, Angled, Pos2, Arc<egui::Mesh>);

thread_local! {
    static PARSE_CACHE: RefCell<Vec<(String, Option<Arc<Angled>>)>> =
        const { RefCell::new(Vec::new()) };
    static PARSE_ANY_CACHE: RefCell<Vec<(String, Option<Arc<Angled>>)>> =
        const { RefCell::new(Vec::new()) };
    static MESH_SCRATCH: RefCell<(Vec<Pos2>, Vec<Pos2>, Vec<f32>)> =
        const { RefCell::new((Vec::new(), Vec::new(), Vec::new())) };
    static ANGLED_MESH_CACHE: RefCell<Vec<AngledMeshEntry>> =
        const { RefCell::new(Vec::new()) };
    static BYPASS_MESH_CACHE: Cell<bool> = const { Cell::new(false) };
}

/// Drops cached static angled-gradient meshes when the active theme/overlay resets.
pub fn clear_mesh_cache() {
    ANGLED_MESH_CACHE.with(|c| c.borrow_mut().clear());
}

/// Runs `f` with `ANGLED_MESH_CACHE` bypassed so transient animated gradient
/// frames (such as hover/open transitions) never allocate or evict cached
/// static meshes.
pub(super) fn without_mesh_cache<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            BYPASS_MESH_CACHE.with(|b| b.set(self.0));
        }
    }
    let prev = BYPASS_MESH_CACHE.with(|b| b.replace(true));
    let _reset = Reset(prev);
    f()
}

#[cfg(test)]
pub(super) fn mesh_cache_len() -> usize {
    ANGLED_MESH_CACHE.with(|c| c.borrow().len())
}

/// Extracts `(inner_args, repeating, webkit)` from a linear gradient function.
fn strip_linear_func(layer: &str) -> Option<(&str, bool, bool)> {
    let trimmed = layer.trim();
    if let Some(inner) = css::func_ci(trimmed, "linear-gradient") {
        Some((inner, false, false))
    } else if let Some(inner) = css::func_ci(trimmed, "repeating-linear-gradient") {
        Some((inner, true, false))
    } else if let Some(inner) = css::func_ci(trimmed, "-webkit-linear-gradient") {
        Some((inner, false, true))
    } else if let Some(inner) = css::func_ci(trimmed, "-webkit-repeating-linear-gradient") {
        Some((inner, true, true))
    } else {
        None
    }
}

/// Finds the start index of the earliest linear-gradient function (including
/// `repeating-` and `-webkit-` prefixes) in `value`.
fn find_linear_gradient(value: &str) -> Option<usize> {
    [
        "-webkit-repeating-linear-gradient(",
        "repeating-linear-gradient(",
        "-webkit-linear-gradient(",
        "linear-gradient(",
    ]
    .into_iter()
    .filter_map(|prefix| css::find_ignore_ascii_case(value, prefix))
    .min()
}

/// Cached [`parse`], returning a shared `Arc<Angled>` on hit without
/// re-parsing or cloning stops.
pub fn parse_cached(layer: &str) -> Option<Arc<Angled>> {
    let trimmed = layer.trim();
    strip_linear_func(trimmed)?;
    PARSE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, entry)) = cache.iter().find(|(k, _)| k.as_str() == trimmed) {
            return entry.clone();
        }
        let parsed = parse_linear_internal(trimmed, false).map(Arc::new);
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

fn parse_linear_internal(layer: &str, allow_plain: bool) -> Option<Angled> {
    let (inner, repeating, webkit) = strip_linear_func(layer)?;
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
        // CSS Images 4 double-position color stops: `color p1 p2` emits two
        // stops with the same colour at `p1` and `p2`.
        let mut positions: [Option<[f32; 2]>; 2] = [None, None];
        let mut pos_count = 0usize;
        for w in words {
            if let Some(pos) = stop_position(w) {
                if pos_count < 2 {
                    positions[pos_count] = Some(pos);
                    pos_count += 1;
                } else {
                    positions[1] = Some(pos);
                }
            }
        }
        if pos_count == 0 {
            picked.push((None, color));
            written.push((None, color));
        } else {
            for at in positions.into_iter().take(pos_count) {
                picked.push((at.map(|[fraction, _]| fraction), color));
                written.push((at, color));
            }
        }
        Some(())
    };

    let dir = if webkit {
        webkit_direction(first)
    } else {
        direction(first)
    };
    match dir {
        Some((a, s)) => {
            angle_val = a;
            spin = s;
        }
        None => {
            let _ = parse_stop(first);
        }
    }
    for stop in parts.take(MAX_STOPS) {
        let _ = parse_stop(stop);
    }
    if picked.len() < 2 {
        return None;
    }
    let has_lengths = written
        .iter()
        .any(|(at, _)| at.is_some_and(|[_, points]| points != 0.0));
    if repeating {
        let base_picked: Vec<(Option<f32>, Color32)> = if has_lengths {
            // Fallback preview stops over a 100-point reference line until
            // `for_line` resolves against the actual box gradient line.
            written
                .iter()
                .map(|(at, c)| (at.map(|[f, pts]| f + pts / 100.0), *c))
                .collect()
        } else {
            picked
        };
        let placed = place(&base_picked);
        let stops = tile_repeating(&placed, 0.0, 1.0, oklab);
        let mut marked = Vec::with_capacity(written.len() + 1);
        marked.push(REPEAT_MARKER);
        marked.extend(written);
        return Some(Angled {
            stops,
            angle: angle_val,
            spin,
            size: [1.0, 1.0],
            position: [0.0, 0.0],
            lengths: Some(marked),
            oklab,
        });
    }
    let lengths = has_lengths.then_some(written);
    let stops = place(&picked);
    if !allow_plain && !webkit {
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

/// Tiles one placed cycle of a repeating linear gradient across `[lo, hi]`.
fn tile_repeating(placed: &[(f32, Color32)], lo: f32, hi: f32, oklab: bool) -> Vec<(f32, Color32)> {
    let base: Vec<(f32, Color32)> = if oklab {
        in_oklab(placed)
    } else {
        placed.to_vec()
    };
    let (Some(first), Some(last)) = (base.first(), base.last()) else {
        return base;
    };
    let period = last.0 - first.0;
    if !period.is_finite() || period <= 1e-5 {
        return vec![(lo, first.1), (hi, last.1)];
    }
    let k_start = ((lo - first.0) / period).floor() as i32;
    let raw_end = ((hi - first.0) / period).ceil() as i32;
    let k_end = raw_end.max(k_start + 1).min(k_start + MAX_REPEAT_CYCLES);
    let mut out = Vec::with_capacity(((k_end - k_start) as usize) * base.len());
    for k in k_start..k_end {
        let shift = k as f32 * period;
        for &(at, col) in &base {
            out.push((at + shift, col));
        }
    }
    out
}

/// A colour stop's position: a percentage, a length (`112px`, `1em` of
/// TIDAL's 14-point words) or both in `calc()`, as [fraction of the
/// gradient line, points].
fn stop_position(word: &str) -> Option<[f32; 2]> {
    let w = word.trim();
    if w == "0" || w == "+0" || w == "-0" {
        return Some([0.0, 0.0]);
    }
    // `%` against two references gives the fraction and the points apart.
    let at = |reference: f32| css::length(w, 14.0, reference, [0.0, 0.0]);
    let points = at(0.0)?;
    let fraction = (at(100.0)? - points) / 100.0;
    (points.is_finite() && fraction.is_finite()).then_some([fraction, points])
}

/// `g` with its stops at their places along a gradient line `line` points
/// long (a stop at a length among them, or a repeating gradient); `g` itself
/// otherwise.
pub fn for_line(g: &Angled, line: f32) -> std::borrow::Cow<'_, Angled> {
    for_line_range(g, line, 0.0, 1.0)
}

fn for_line_range(g: &Angled, line: f32, lo: f32, hi: f32) -> std::borrow::Cow<'_, Angled> {
    let Some(written) = g.lengths.as_ref().filter(|_| line > 0.0) else {
        return std::borrow::Cow::Borrowed(g);
    };
    let (repeating, entries) = if written.first() == Some(&REPEAT_MARKER) {
        (true, &written[1..])
    } else {
        (false, written.as_slice())
    };
    if entries.len() < 2 {
        return std::borrow::Cow::Borrowed(g);
    }
    let picked: Vec<(Option<f32>, Color32)> = entries
        .iter()
        .map(|(at, color)| {
            (
                at.map(|[fraction, points]| fraction + points / line),
                *color,
            )
        })
        .collect();
    let placed = place(&picked);
    let stops = if repeating {
        tile_repeating(&placed, lo, hi, g.oklab)
    } else if g.oklab {
        in_oklab(&placed)
    } else {
        placed
    };
    std::borrow::Cow::Owned(Angled {
        stops,
        lengths: None,
        ..g.clone()
    })
}

/// Whether `g` is a repeating gradient.
pub(crate) fn repeats(g: &Angled) -> bool {
    let first = g.lengths.as_ref().and_then(|l| l.first());
    first == Some(&REPEAT_MARKER)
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
    find_linear_gradient(trimmed)?;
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

/// Any `linear-gradient(...)` (including `repeating-linear-gradient` and
/// `-webkit-linear-gradient`) in `value` as an angled gradient, the plain
/// ramps too (a border image's: the cotton candy family's row lines, `to
/// right` fading in and out).
pub fn parse_any(value: &str) -> Option<Angled> {
    parse_any_cached(value).map(|g| (*g).clone())
}

fn parse_any_uncached(value: &str) -> Option<Angled> {
    let trimmed = value.trim();
    let at = find_linear_gradient(trimmed)?;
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
    parse_linear_internal(&rest[..=end], true)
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
pub(crate) fn place(picked: &[(Option<f32>, Color32)]) -> Vec<(f32, Color32)> {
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

/// Legacy `-webkit-linear-gradient` direction argument: converts polar angles
/// (`0deg` = right, counter-clockwise) via `90deg - angle` into standard CSS
/// compass angles, and maps legacy starting-edge keywords (`left`, `top left`)
/// to their opposing target directions.
fn webkit_direction(head: &str) -> Option<(f32, Option<String>)> {
    let head = head.trim();
    if let Some(name) =
        css::strip_prefix_ignore_ascii_case(head, SPIN).and_then(|r| r.strip_suffix(')'))
    {
        return Some((0.0, Some(name.trim().to_string())));
    }
    if css::starts_with_ignore_ascii_case(head, "to ") {
        return direction(head);
    }
    if let Some(a) = angle(head) {
        return Some(((90.0 - a).rem_euclid(360.0), None));
    }
    let (mut x, mut y) = (0, 0);
    let mut any = false;
    for word in head.split_whitespace() {
        any = true;
        if word.eq_ignore_ascii_case("top") {
            y = 1;
        } else if word.eq_ignore_ascii_case("bottom") {
            y = -1;
        } else if word.eq_ignore_ascii_case("left") {
            x = 1;
        } else if word.eq_ignore_ascii_case("right") {
            x = -1;
        } else {
            return None;
        }
    }
    if !any {
        return None;
    }
    let css_angle = match (x, y) {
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
    Some((css_angle, None))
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

/// `background-size` of `350% 355%` as factors of the box. One value is the
/// width alone: the height is `auto`, which for a gradient, with no shape of
/// its own, is the box's. Anything else is the box's own size too.
pub fn size_of(value: Option<&str>) -> [f32; 2] {
    let mut parts = value.unwrap_or("").split_whitespace().map(|p| {
        p.strip_suffix('%')
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(1.0, |v| (v / 100.0).clamp(0.01, 50.0))
    });
    let first = parts.next().unwrap_or(1.0);
    [first, parts.next().unwrap_or(1.0)]
}

/// Paints `g` in `rect` (inside its rounded `corners` when it has them)
/// at `angle` degrees, its image placed by `position`.
///
/// Static gradients (not actively spinning or drifting) reuse a bounded
/// `Arc<egui::Mesh>` cache so animated theme repaints skip redundant
/// polygon clipping and vertex allocation on unchanged boxes.
pub fn paint(
    painter: &Painter,
    rect: Rect,
    corners: Option<CornerRadius>,
    g: &Angled,
    angle: f32,
    position: [f32; 2],
) {
    let bypass = BYPASS_MESH_CACHE.with(Cell::get);
    let static_grad = !bypass
        && g.spin.is_none()
        && (angle - g.angle).abs() < 1e-4
        && (position[0] - g.position[0]).abs() < 1e-4
        && (position[1] - g.position[1]).abs() < 1e-4;
    if static_grad {
        let key = AngledMeshKey {
            size: size_key(rect),
            corners,
            angle: angle.to_bits(),
            position: [position[0].to_bits(), position[1].to_bits()],
            grad_hash: hash_angled(g),
        };
        let hit = ANGLED_MESH_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some(idx) = cache.iter().position(|(k, cached_g, _, _)| {
                *k == key
                    && cached_g.size == g.size
                    && cached_g.oklab == g.oklab
                    && cached_g.stops == g.stops
                    && cached_g.lengths == g.lengths
            }) {
                let entry = cache.remove(idx);
                let origin = entry.2;
                let mesh = Arc::clone(&entry.3);
                cache.push(entry);
                return Some((origin, mesh));
            }
            None
        });
        if let Some((origin, cached)) = hit {
            let delta = rect.min - origin;
            if delta == egui::Vec2::ZERO {
                painter.add(egui::Shape::Mesh(cached));
            } else {
                let mut moved = (*cached).clone();
                for v in &mut moved.vertices {
                    v.pos += delta;
                }
                painter.add(egui::Shape::mesh(moved));
            }
            return;
        }
        if let Some(built) = mesh(rect, corners, g, angle, position) {
            let arc = Arc::new(built);
            ANGLED_MESH_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if cache.len() >= MESH_CACHE_CAP {
                    cache.remove(0);
                }
                cache.push((key, g.clone(), rect.min, Arc::clone(&arc)));
            });
            painter.add(egui::Shape::Mesh(arc));
        }
        return;
    }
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
    let along = |p: Pos2| (p - image.center()).dot(dir) / line + 0.5;
    let rounded = corners.filter(|c| *c != CornerRadius::ZERO);
    let half_aa = if rounded.is_some() {
        0.5_f32.min(rect.width() * 0.25).min(rect.height() * 0.25)
    } else {
        0.0
    };
    let quad;
    let poly_outline;
    let outline: &[Pos2] = match rounded {
        Some(c) => {
            poly_outline = super::plugin_dom::rounded_outline_inset(rect, c, half_aa);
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
    let g = &*for_line_range(g, line, lo, hi);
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
    // using thread-local scratch buffers to avoid per-box heap allocations.
    let mut mesh = egui::Mesh::default();
    let (mut scratch, mut poly, mut splits) =
        MESH_SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    {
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
    }
    if half_aa > 0.0 && outline.len() >= 3 {
        let offsets = super::plugin_dom::outward_feather_offsets(outline, half_aa * 2.0);
        let n = outline.len();
        for i in 0..n {
            let j = (i + 1) % n;
            let (p0, p1) = (outline[i], outline[j]);
            let (o0, o1) = (offsets[i], offsets[j]);
            let (t0, t1) = (along(p0), along(p1));
            let dt = t1 - t0;
            splits.clear();
            splits.push(0.0);
            if dt.abs() > 1e-6 {
                let (tmin, tmax) = (t0.min(t1), t0.max(t1));
                for &(at, _) in &g.stops {
                    if at > tmin && at < tmax {
                        let u = (at - t0) / dt;
                        if u > 1e-5 && u < 1.0 - 1e-5 {
                            splits.push(u);
                        }
                    }
                }
            }
            splits.push(1.0);
            splits.sort_by(f32::total_cmp);
            for pair in splits.windows(2) {
                let (ua, ub) = (pair[0], pair[1]);
                if ub - ua < 1e-6 {
                    continue;
                }
                let pa = p0.lerp(p1, ua);
                let pb = p0.lerp(p1, ub);
                let oa = o0 + (o1 - o0) * ua;
                let ob = o0 + (o1 - o0) * ub;
                let ta = t0 + dt * ua;
                let tb = t0 + dt * ub;
                let mid = 0.5 * (ta + tb);
                let ca = colour(ta, mid);
                let cb = colour(tb, mid);
                let base = mesh.vertices.len() as u32;
                mesh.colored_vertex(pa, ca);
                mesh.colored_vertex(pb, cb);
                mesh.colored_vertex(pb + ob, Color32::TRANSPARENT);
                mesh.colored_vertex(pa + oa, Color32::TRANSPARENT);
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
            }
        }
    }
    scratch.clear();
    poly.clear();
    splits.clear();
    MESH_SCRATCH.with(|s| *s.borrow_mut() = (scratch, poly, splits));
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

    #[test]
    fn keep_spin_cow_handles_multibyte_utf8_without_panicking() {
        let empty = std::collections::BTreeMap::new();
        let degree_css = "linear-gradient(180°, var(--accent))";
        let kept = keep_spin_cow(degree_css, &empty);
        assert!(matches!(kept, Cow::Borrowed(_)));
        assert_eq!(kept, degree_css);

        let mixed = "linear-gradient(180°, var(--accent)), linear-gradient(var(--rot), red, blue)";
        assert_eq!(
            keep_spin_cow(mixed, &empty),
            "linear-gradient(180°, var(--accent)), linear-gradient(__spin(--rot), red, blue)"
        );
    }

    #[test]
    fn double_position_stops_webkit_angles_and_repeating_linear_gradients_work() {
        // CSS Images 4 double-position color stops.
        let dbl = parse("linear-gradient(to right, #ff0000 0% 25%, #0000ff 25% 100%)").unwrap();
        assert_eq!(dbl.stops.len(), 4);
        assert_eq!(dbl.stops[0], (0.0, RED));
        assert_eq!(dbl.stops[1], (0.25, RED));
        assert_eq!(dbl.stops[2], (0.25, BLUE));
        assert_eq!(dbl.stops[3], (1.0, BLUE));

        // Legacy -webkit-linear-gradient angle conversion: 90deg - angle.
        let wk0 = parse("-webkit-linear-gradient(0deg, #ff0000 0%, #0000ff 50%)").unwrap();
        assert!((wk0.angle - 90.0).abs() < 1e-3, "{}", wk0.angle);
        let wk90 = parse("-webkit-linear-gradient(90deg, #ff0000, #0000ff)").unwrap();
        assert!((wk90.angle - 0.0).abs() < 1e-3, "{}", wk90.angle);
        let wk180 = parse("-webkit-linear-gradient(180deg, #ff0000, #0000ff)").unwrap();
        assert!((wk180.angle - 270.0).abs() < 1e-3, "{}", wk180.angle);
        let wk_left = parse_any("-webkit-linear-gradient(left, #ff0000, #0000ff)").unwrap();
        assert!((wk_left.angle - 90.0).abs() < 1e-3, "{}", wk_left.angle);
        let wk_top_left = parse("-webkit-linear-gradient(top left, #ff0000, #0000ff)").unwrap();
        assert!(
            (wk_top_left.angle - 135.0).abs() < 1e-3,
            "{}",
            wk_top_left.angle
        );

        // Repeating linear gradient with double-position length stops tiles across the box.
        let rep = parse("repeating-linear-gradient(to right, #ff0000 0px 10px, #0000ff 10px 20px)")
            .expect("repeating linear gradient");
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 10.0));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), rect, None, &rep, rep.angle, rep.position);
        });
        out.textures_delta.clear();
        let at = |x: f32| {
            crate::ui::plugin_dom::test_colour_at(&out.shapes, pos2(x, 5.0), Color32::BLACK)
        };
        assert_eq!(at(5.0), RED);
        assert_eq!(at(15.0), BLUE);
        assert_eq!(at(25.0), RED);
        assert_eq!(at(35.0), BLUE);
        assert_eq!(at(85.0), RED);
        assert_eq!(at(95.0), BLUE);
    }

    #[test]
    fn a_repeating_gradient_of_thousands_of_stops_stays_small() {
        let stops = ", #000, #fff".repeat(5_000);
        let css = format!("repeating-linear-gradient(red 0{stops}, blue 2px)");
        let g = parse_any(&css).unwrap();
        let laid = for_line(&g, 10_000.0).stops.len();
        assert!(
            laid <= (MAX_STOPS + 1) * MAX_REPEAT_CYCLES as usize,
            "{laid}"
        );
    }

    #[test]
    fn rounded_angled_gradient_emits_smooth_aa_outer_fringe() {
        let g = parse("linear-gradient(135deg, #ff0000, #0000ff)").unwrap();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(120.0, 60.0));
        let m = mesh(rect, Some(CornerRadius::same(24)), &g, g.angle, g.position)
            .expect("rounded gradient mesh");
        let transparent_verts = m
            .vertices
            .iter()
            .filter(|v| v.color == Color32::TRANSPARENT)
            .count();
        let opaque_verts = m.vertices.iter().filter(|v| v.color.a() == 255).count();
        assert!(
            transparent_verts >= 48,
            "expected AA fringe vertices, got {transparent_verts}"
        );
        assert!(
            opaque_verts >= 48,
            "expected smooth rounded interior, got {opaque_verts}"
        );
    }

    #[test]
    fn angled_mesh_cache_reuses_arc_and_clears() {
        clear_mesh_cache();
        let g = parse("linear-gradient(125deg, #ff0000 0%, #0000ff 100%)").unwrap();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(160.0, 90.0));
        let ctx = egui::Context::default();
        let paint_once = || {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                paint(
                    ui.painter(),
                    rect,
                    Some(CornerRadius::same(12)),
                    &g,
                    g.angle,
                    g.position,
                );
            });
            out.textures_delta.clear();
            out.shapes
                .into_iter()
                .find_map(|s| match s.shape {
                    egui::Shape::Mesh(m) => Some(m),
                    _ => None,
                })
                .expect("painted angled mesh")
        };
        let m1 = paint_once();
        let m2 = paint_once();
        assert!(Arc::ptr_eq(&m1, &m2), "static angled mesh must reuse Arc");
        clear_mesh_cache();
        let m3 = paint_once();
        assert!(
            !Arc::ptr_eq(&m2, &m3),
            "clear_mesh_cache must evict entries"
        );
    }

    #[test]
    fn angled_mesh_cache_translates_same_size_rects_without_thrashing() {
        clear_mesh_cache();
        let g = parse("linear-gradient(125deg, #ff0000 0%, #0000ff 100%)").unwrap();
        let ctx = egui::Context::default();
        let size = vec2(220.0, 64.0);
        for i in 0..160 {
            let rect = Rect::from_min_size(
                pos2(24.0 + (i % 4) as f32 * 236.0, 10.3 + i as f32 * 7.13),
                size,
            );
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                paint(
                    ui.painter(),
                    rect,
                    Some(CornerRadius::same(8)),
                    &g,
                    g.angle,
                    g.position,
                );
            });
            out.textures_delta.clear();
            let bounds = out
                .shapes
                .into_iter()
                .find_map(|s| match s.shape {
                    egui::Shape::Mesh(m) => Some(m.calc_bounds()),
                    _ => None,
                })
                .expect("painted translated mesh");
            assert!(
                (bounds.min - rect.min).length() < 1.0 && (bounds.max - rect.max).length() < 1.0,
                "translated bounds {bounds:?} must match target {rect:?}"
            );
        }
        assert_eq!(
            mesh_cache_len(),
            1,
            "scrolling/repeating same-size gradient rects must reuse 1 cache entry"
        );
    }

    #[test]
    fn without_mesh_cache_bypasses_and_preserves_static_entries() {
        clear_mesh_cache();
        let static_g = parse("linear-gradient(125deg, #ff0000 0%, #0000ff 100%)").unwrap();
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(160.0, 90.0));
        let ctx = egui::Context::default();
        let paint_static = || {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                paint(
                    ui.painter(),
                    rect,
                    Some(CornerRadius::same(10)),
                    &static_g,
                    static_g.angle,
                    static_g.position,
                );
            });
            out.textures_delta.clear();
            out.shapes
                .into_iter()
                .find_map(|s| match s.shape {
                    egui::Shape::Mesh(m) => Some(m),
                    _ => None,
                })
                .expect("static mesh")
        };
        let first = paint_static();
        assert_eq!(mesh_cache_len(), 1);
        without_mesh_cache(|| {
            for i in 0..160u8 {
                let transient = Angled {
                    stops: vec![(0.0, Color32::from_rgb(i, 40, 200)), (1.0, BLUE)],
                    angle: 125.0,
                    spin: None,
                    size: [1.0, 1.0],
                    position: [0.0, 0.0],
                    lengths: None,
                    oklab: false,
                };
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    paint(
                        ui.painter(),
                        rect,
                        Some(CornerRadius::same(10)),
                        &transient,
                        transient.angle,
                        transient.position,
                    );
                });
                out.textures_delta.clear();
            }
        });
        assert_eq!(
            mesh_cache_len(),
            1,
            "without_mesh_cache must not insert transient entries"
        );
        let second = paint_static();
        assert!(
            Arc::ptr_eq(&first, &second),
            "static mesh entry must survive transient animated paints"
        );
    }

    #[test]
    fn one_background_size_value_is_the_width_only() {
        // A gradient has no shape of its own: `auto` high is the box's height.
        assert_eq!(size_of(Some("200%")), [2.0, 1.0]);
        assert_eq!(size_of(Some("200% auto")), [2.0, 1.0]);
        assert_eq!(size_of(Some("350% 355%")), [3.5, 3.55]);
        let diagonal =
            parse_any("linear-gradient(135deg, #000 0%, #fff 100%)").expect("a gradient");
        let sized = Angled {
            size: size_of(Some("400%")),
            ..diagonal
        };
        assert_eq!(line_length(&sized, vec2(100.0, 100.0)).round(), 354.0);
    }
}
