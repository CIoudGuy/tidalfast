//! Multi-layer canvas background extraction & strict wallpaper URI validation.

use egui::Color32;

use crate::ui::plugin_slots::css;
use crate::ui::theme_gradient;

use super::super::resolve::relative_luminance;
use super::super::schema::{
    BackgroundLayer, BackgroundSpec, MAX_GRADIENT_STOPS, WallpaperSource, thin_stops,
};
use super::extract::{Vars, resolve_color, resolve_expr, resolve_image_expr};
use super::looks::Looks;
use super::page::View;
use super::parse::{REF_VIEWPORT, words};
use super::targets::{Cascade, ParsedPass, Pseudo, Target};
use super::{blend, opaque_over};

const MAX_DATA_URI_BYTES: usize = 2 * 1024 * 1024;
pub(super) const IMPORTER_MAX_BG_LAYERS: usize = 16;
/// How many of a background's images are read, from the top.
const MAX_IMAGES: usize = 64;
/// How long the text of a gradient may be.
const MAX_GRADIENT_TEXT: usize = 64 * 1024;
const MAX_DOTS_SPACING: f32 = 2048.0;
const EM: f32 = 14.0;

pub(super) fn extract_background_layers(
    pass: &ParsedPass,
    vars: &Vars,
    light: bool,
    warnings: &mut Vec<String>,
) -> (Option<Color32>, Vec<BackgroundLayer>, bool, bool) {
    let mut base_fill: Option<Color32> = None;
    let mut layers: Vec<BackgroundLayer> = Vec::new();
    let mut explicit = false;
    let mut main_has_bg_image = false;

    for target in [Target::Root, Target::Container, Target::Main] {
        let (added_bg, added_layer) = collect_target_bg(
            pass,
            target,
            vars,
            light,
            &mut base_fill,
            &mut layers,
            warnings,
        );
        if added_bg {
            explicit = true;
        }
        if target == Target::Main && added_layer {
            main_has_bg_image = true;
        }
    }
    (base_fill, layers, explicit, main_has_bg_image)
}

/// Extracts Now Playing canvas overrides (`._background_42cea4e`, `#nowPlaying`,
/// `.now-playing-background-container`, etc.) when explicitly styled by CSS.
pub(super) fn extract_now_playing_bg(
    pass: &ParsedPass,
    looks: &Looks,
    vars: &Vars,
    light: bool,
) -> (bool, Option<BackgroundSpec>) {
    let mut base_fill = None;
    let mut layers = Vec::new();
    let mut warnings = Vec::new();
    let mut hides_stock = false;
    for target in [Target::NowPlayingBg, Target::NowPlaying] {
        for pseudo in [Pseudo::Base, Pseudo::Before, Pseudo::After] {
            if let Some(casc) = pass.get(target, pseudo)
                && casc
                    .get("display")
                    .is_some_and(|d| resolve_expr(d, vars, light).eq_ignore_ascii_case("none"))
            {
                hides_stock = true;
            }
        }
    }
    let boxes: Vec<usize> = ["now-playing-background", "now-playing-background:scrim"]
        .into_iter()
        .filter_map(|k| looks.element(View::NowPlaying, k))
        .collect();
    let page = super::parts::canvas(
        looks,
        View::NowPlaying,
        &boxes,
        Color32::BLACK,
        &mut warnings,
    );
    if page.explicit {
        let base = page.base.unwrap_or(Color32::TRANSPARENT);
        return (true, Some(build_background_spec(base, page.layers, false)));
    }
    let (mut has_bg, _) = collect_target_bg(
        pass,
        Target::NowPlayingBg,
        vars,
        light,
        &mut base_fill,
        &mut layers,
        &mut warnings,
    );
    // Only fall back to `#nowPlaying` when the theme explicitly hides TIDAL's
    // stock cover layer (e.g. `.now-playing-background-image { display: none }`).
    // Styling `#nowPlaying { background-color: ... }` alone sits behind TIDAL's
    // blurred cover in CSS and must not replace Player Background.
    if hides_stock && layers.is_empty() {
        let (fb_bg, _) = collect_target_bg(
            pass,
            Target::NowPlaying,
            vars,
            light,
            &mut base_fill,
            &mut layers,
            &mut warnings,
        );
        has_bg |= fb_bg;
    }
    if !has_bg && layers.is_empty() && base_fill.is_none() {
        return (hides_stock, None);
    }
    let spec = build_background_spec(base_fill.unwrap_or(Color32::TRANSPARENT), layers, false);
    (true, Some(spec))
}

pub(super) fn layer_matches_opaque_base(layer: &BackgroundLayer, base: Color32) -> bool {
    if base.a() < 240 {
        return false;
    }
    match layer {
        BackgroundLayer::Linear { stops, .. } | BackgroundLayer::Radial { stops, .. } => {
            !stops.is_empty() && stops.iter().all(|(_, c)| c.a() == 255 && *c == base)
        }
        BackgroundLayer::Dots { .. } | BackgroundLayer::Wallpaper { .. } => false,
    }
}

fn collect_target_bg(
    pass: &ParsedPass,
    target: Target,
    vars: &Vars,
    light: bool,
    base_fill: &mut Option<Color32>,
    layers: &mut Vec<BackgroundLayer>,
    warnings: &mut Vec<String>,
) -> (bool, bool) {
    let mut explicit = false;
    let mut has_layer = false;
    for pseudo in [Pseudo::Base, Pseudo::Before, Pseudo::After] {
        let Some(casc) = pass.get(target, pseudo) else {
            continue;
        };
        let mut casc_has_base = false;
        if let Some(raw_bg) = casc.get("background-color")
            && let Some(c) = resolve_color(raw_bg, vars, light)
            && c.a() > 0
        {
            explicit = true;
            casc_has_base = true;
            let same_pol = base_fill
                .is_none_or(|bf| (relative_luminance(bf) < 0.22) == (relative_luminance(c) < 0.22));
            let occluded = layers.iter().any(layer_occludes_base);
            if target == Target::Main
                && !layers.is_empty()
                && c.a() < 240
                && (!occluded || same_pol)
            {
                let veil = BackgroundLayer::Linear {
                    angle_deg: 180.0,
                    stops: vec![(0.0, c), (1.0, c)],
                    oklab: false,
                };
                if layers.len() < IMPORTER_MAX_BG_LAYERS && !layers.contains(&veil) {
                    layers.push(veil);
                    has_layer = true;
                }
            } else {
                *base_fill = Some(match *base_fill {
                    Some(prev) => opaque_over(c, prev),
                    None => c,
                });
            }
        }
        let Some((raw_img, from_shorthand)) = active_bg_image(casc) else {
            continue;
        };
        let bg_size = casc
            .get("background-size")
            .map(|v| resolve_expr(v, vars, light));
        let resolved_layers = expand_bg_layers(raw_img, from_shorthand, vars, light);
        if from_shorthand && !casc_has_base {
            for item in &resolved_layers {
                if let Some(c) = shorthand_solid_color(item) {
                    explicit = true;
                    *base_fill = Some(match *base_fill {
                        Some(prev) => opaque_over(c, prev),
                        None => c,
                    });
                    break;
                }
            }
        }
        let total = resolved_layers.len();
        // CSS lists topmost layer first; reverse so bottom layers paint first.
        for (rev_idx, item) in resolved_layers.iter().rev().enumerate() {
            let css_idx = total - 1 - rev_idx;
            let size_entry = bg_size.as_deref().and_then(|s| {
                let list: Vec<&str> = css::split_top_iter(s, ',').collect();
                list.get(css_idx % list.len().max(1)).map(|v| v.trim())
            });
            if let Some(layer) = parse_bg_layer(item, size_entry, warnings) {
                explicit = true;
                // Cull redundant opaque no-op layers identical to base_fill.
                if layers.is_empty()
                    && base_fill.is_some_and(|bf| layer_matches_opaque_base(&layer, bf))
                {
                    continue;
                }
                has_layer = true;
                if layers.len() < IMPORTER_MAX_BG_LAYERS && !layers.contains(&layer) {
                    layers.push(layer);
                }
            }
        }
    }
    (explicit, has_layer)
}

/// Extracts an average tint + alpha from a region's `background-image`
/// gradient when its `background-color` is transparent (e.g. gradient cards).
pub(super) fn region_gradient_tint(casc: &Cascade, vars: &Vars, light: bool) -> Option<Color32> {
    let (raw_img, from_shorthand) = active_bg_image(casc)?;
    let mut warnings = Vec::new();
    let resolved = expand_bg_layers(raw_img, from_shorthand, vars, light);
    let mut parsed = Vec::new();
    for item in resolved.iter().rev().take(4) {
        if let Some(layer) = parse_bg_layer(item, None, &mut warnings) {
            parsed.push(layer);
        }
    }
    let (mut w_sum, mut r, mut g, mut b, mut a_sum, mut count) =
        (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0usize);
    for layer in &parsed {
        let stops = match layer {
            BackgroundLayer::Linear { stops, .. } | BackgroundLayer::Radial { stops, .. } => stops,
            _ => continue,
        };
        let (avg, alpha) = average_stops(stops, 1.0);
        if alpha <= 0.01 {
            continue;
        }
        let [cr, cg, cb, _] = avg.to_srgba_unmultiplied();
        r += f32::from(cr) * alpha;
        g += f32::from(cg) * alpha;
        b += f32::from(cb) * alpha;
        w_sum += alpha;
        a_sum += alpha;
        count += 1;
    }
    if count == 0 || w_sum <= 0.01 {
        return None;
    }
    let a = ((a_sum / count as f32).clamp(0.0, 1.0) * 255.0).round() as u8;
    if a == 0 {
        return None;
    }
    Some(Color32::from_rgba_unmultiplied(
        (r / w_sum).round() as u8,
        (g / w_sum).round() as u8,
        (b / w_sum).round() as u8,
        a,
    ))
}

/// The colour a background image leaves on a region on average.
pub(super) fn gradient_tint(item: &str) -> Option<Color32> {
    if !item.to_ascii_lowercase().contains("gradient(") {
        return None;
    }
    let (BackgroundLayer::Linear { stops, .. } | BackgroundLayer::Radial { stops, .. }) =
        parse_bg_layer(item.trim(), None, &mut Vec::new())?
    else {
        return None;
    };
    const STEPS: usize = 16;
    let mut sum = [0.0f32; 4];
    for i in 0..STEPS {
        let c = stop_color(&stops, (i as f32 + 0.5) / STEPS as f32);
        for (s, v) in sum.iter_mut().zip(c) {
            *s += v;
        }
    }
    if sum[3] <= 0.5 {
        return None;
    }
    let ch = |i: usize| (sum[i] / sum[3] * 255.0).round() as u8;
    Some(Color32::from_rgba_unmultiplied(
        ch(0),
        ch(1),
        ch(2),
        (sum[3] / STEPS as f32).round() as u8,
    ))
}

/// The colour at `t`, its channels weighted by alpha.
fn stop_color(stops: &[(f32, Color32)], t: f32) -> [f32; 4] {
    let ink = |c: Color32| {
        let [r, g, b, a] = c.to_srgba_unmultiplied().map(f32::from);
        [r * a / 255.0, g * a / 255.0, b * a / 255.0, a]
    };
    let Some(&(first, c)) = stops.first() else {
        return [0.0; 4];
    };
    let mut prev = (first, ink(c));
    for &(p, c) in stops {
        let c = ink(c);
        if t <= p {
            let k = if p > prev.0 {
                (t - prev.0) / (p - prev.0)
            } else {
                1.0
            };
            let k = k.clamp(0.0, 1.0);
            return std::array::from_fn(|i| prev.1[i] + (c[i] - prev.1[i]) * k);
        }
        prev = (p, c);
    }
    prev.1
}

/// The images of a `background-image`, the top one first.
pub(super) fn images(list: &str) -> Vec<&str> {
    css::split_top_iter(list, ',').take(MAX_IMAGES).collect()
}

/// The layers of a `background-image`, the bottom one first, faded and
/// blurred with the box that carries them.
pub(super) fn layers_of(
    list: &str,
    size: Option<&str>,
    opacity: f32,
    blur: f32,
    warnings: &mut Vec<String>,
) -> Vec<BackgroundLayer> {
    let sizes: Vec<&str> = size.map(|s| css::split_top(s, ',')).unwrap_or_default();
    let mut out = Vec::new();
    for (i, item) in images(list).into_iter().enumerate() {
        let item = item.trim();
        if item.is_empty() || item.eq_ignore_ascii_case("none") {
            continue;
        }
        let size = (!sizes.is_empty()).then(|| sizes[i % sizes.len()].trim());
        let Some(mut layer) = parse_bg_layer(item, size, warnings) else {
            continue;
        };
        let fade = |c: &mut Color32| {
            let [r, g, b, a] = c.to_srgba_unmultiplied();
            *c = Color32::from_rgba_unmultiplied(r, g, b, (f32::from(a) * opacity).round() as u8);
        };
        match &mut layer {
            BackgroundLayer::Linear { stops, .. } | BackgroundLayer::Radial { stops, .. } => {
                if opacity < 1.0 {
                    stops.iter_mut().for_each(|(_, c)| fade(c));
                }
                if stops.iter().all(|(_, c)| c.a() == 0) {
                    continue;
                }
            }
            BackgroundLayer::Dots { color, .. } => {
                if opacity < 1.0 {
                    fade(color);
                }
            }
            BackgroundLayer::Wallpaper {
                opacity: o,
                blur_px,
                ..
            } => {
                *o *= opacity;
                *blur_px = blur;
            }
        }
        out.push(layer);
    }
    out.reverse();
    out
}

fn active_bg_image(casc: &Cascade) -> Option<(&str, bool)> {
    if let Some(img) = casc.get("background-image")
        && !img.trim().is_empty()
        && !img.trim().eq_ignore_ascii_case("none")
    {
        return Some((img, false));
    }
    if let Some(sh) = casc.get("background-shorthand")
        && !sh.trim().is_empty()
        && !sh.trim().eq_ignore_ascii_case("none")
    {
        return Some((sh, true));
    }
    None
}

/// Splits comma-separated `background-image` layers BEFORE resolving `var()`
/// so 9–16 layer rules never exhaust `css::resolve_vars_cow`'s replacement cap.
fn expand_bg_layers(raw_img: &str, from_shorthand: bool, vars: &Vars, light: bool) -> Vec<String> {
    let mut out = Vec::new();
    // Room for a picture or two, which may stand in a variable.
    let mut text_left = 3 * MAX_DATA_URI_BYTES;
    for raw_item in images(raw_img) {
        let trimmed = raw_item.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            continue;
        }
        let kept = theme_gradient::keep_spin_cow(trimmed, vars.as_map());
        let resolved = resolve_image_expr(&kept, vars, light);
        if resolved.is_empty() || resolved.eq_ignore_ascii_case("none") {
            continue;
        }
        let Some(left) = text_left.checked_sub(resolved.len()) else {
            break;
        };
        text_left = left;
        for sub in images(&resolved) {
            let item = sub.trim();
            if item.is_empty() || item.eq_ignore_ascii_case("none") {
                continue;
            }
            let lower = item.to_ascii_lowercase();
            if from_shorthand && !lower.contains("gradient(") && !lower.contains("url(") {
                continue;
            }
            out.push(item.to_string());
        }
    }
    out
}

fn shorthand_solid_color(item: &str) -> Option<Color32> {
    for tok in words(item) {
        let tl = tok.to_ascii_lowercase();
        if tl.contains("gradient(") || tl.contains("url(") {
            continue;
        }
        if let Some(c) = css::color(tok)
            && c.a() > 0
        {
            return Some(c);
        }
    }
    None
}

/// Inserts a space between `)` and an immediately glued stop length/percent
/// token (e.g. `rgb(10, 20, 30)70%` -> `rgb(10, 20, 30) 70%`).
fn separate_glued_stops(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    let mut prev_close = false;
    for ch in input.chars() {
        if prev_close && (ch.is_ascii_digit() || matches!(ch, '.' | '+' | '-')) {
            out.push(' ');
        }
        out.push(ch);
        prev_close = ch == ')';
    }
    out
}

fn parse_bg_layer(
    item: &str,
    size_entry: Option<&str>,
    warnings: &mut Vec<String>,
) -> Option<BackgroundLayer> {
    let raw_lower = item.to_ascii_lowercase();
    if let Some(idx) = raw_lower.find("url(") {
        let rest = &item[idx + 4..];
        let close = rest.find(')')?;
        let raw_url = rest[..close].trim().trim_matches(['"', '\'']).trim();
        return parse_safe_wallpaper(raw_url, warnings).map(|source| BackgroundLayer::Wallpaper {
            source,
            opacity: 1.0,
            blur_px: 0.0,
        });
    }
    if item.len() > MAX_GRADIENT_TEXT {
        return None;
    }
    let normalized = separate_glued_stops(item);
    let item = normalized.as_str();
    let lower = item.to_ascii_lowercase();
    if lower.starts_with("radial-gradient(")
        || lower.starts_with("-webkit-radial-gradient(")
        || lower.starts_with("repeating-radial-gradient(")
    {
        if let Some(dot) = parse_dot_layer(item, size_entry) {
            return Some(dot);
        }
        return parse_radial_layer(item);
    }
    let gradient = theme_gradient::parse_any_cached(item).or_else(|| {
        let patched = replace_unresolved_var_angle(item)?;
        theme_gradient::parse_any_cached(&patched)
    });
    if let Some(g) = gradient {
        // Stops at lengths, and lines that repeat, need the canvas's size.
        let line = theme_gradient::line_length(&g, REF_VIEWPORT.into());
        let repeats = theme_gradient::repeats(&g);
        let g = theme_gradient::for_line(&g, line);
        let mut stops = g.stops.clone();
        thin_stops(&mut stops);
        return Some(BackgroundLayer::Linear {
            angle_deg: g.angle,
            stops: fit_stops(stops, repeats),
            oklab: g.oklab,
        });
    }
    parse_linear_fallback(item, &lower)
}

/// `stops` as no more than a theme holds. Where there are more, each of those
/// left is the gradient's colour around it on average, so a long ramp keeps its
/// shape. Stripes that repeat so often are too fine to tell apart, and come out
/// as their mix.
fn fit_stops(stops: Vec<(f32, Color32)>, repeats: bool) -> Vec<(f32, Color32)> {
    const N: usize = MAX_GRADIENT_STOPS;
    let (first, last) = match (stops.first(), stops.last()) {
        (Some((first, _)), Some((last, _))) if stops.len() > N => (*first, *last),
        _ => return stops,
    };
    let ink = |i: usize| stops[i].1.to_array().map(f64::from);
    // What the colours come to from the first stop up to each one.
    let mut sums = vec![[0.0f64; 4]];
    for i in 1..stops.len() {
        let (a, b, so_far) = (ink(i - 1), ink(i), sums[i - 1]);
        let half = f64::from(stops[i].0 - stops[i - 1].0) / 2.0;
        sums.push(std::array::from_fn(|k| so_far[k] + (a[k] + b[k]) * half));
    }
    let up_to = |t: f32| -> [f64; 4] {
        let i = stops.partition_point(|(p, _)| *p <= t).saturating_sub(1);
        let (a, past) = (ink(i), f64::from(t - stops[i].0));
        let slope = match stops.get(i + 1) {
            Some((next, _)) if past > 0.0 && (*next - stops[i].0).abs() > 1e-6 => {
                past / f64::from(next - stops[i].0)
            }
            _ => 0.0,
        };
        let b = ink((i + 1).min(stops.len() - 1));
        std::array::from_fn(|k| {
            let there = a[k] + (b[k] - a[k]) * slope;
            sums[i][k] + (a[k] + there) / 2.0 * past
        })
    };
    let mean = |from: f32, to: f32| {
        if (to - from).abs() <= 1e-6 {
            let i = stops.partition_point(|(p, _)| *p <= from).saturating_sub(1);
            return stops[i].1;
        }
        let (a, b) = (up_to(from), up_to(to));
        let [r, g, b, a] = std::array::from_fn(|k| {
            ((b[k] - a[k]) / f64::from(to - from))
                .round()
                .clamp(0.0, 255.0) as u8
        });
        Color32::from_rgba_premultiplied(r, g, b, a)
    };
    if repeats {
        let c = mean(first, last);
        return vec![(0.0, c), (1.0, c)];
    }
    let end = last.max(1.0);
    let step = end / (N - 1) as f32;
    (0..N)
        .map(|i| {
            let at = i as f32 * step;
            let around = ((at - step / 2.0).max(0.0), (at + step / 2.0).min(end));
            (at, mean(around.0, around.1))
        })
        .collect()
}

fn replace_unresolved_var_angle(item: &str) -> Option<String> {
    let open = item.find('(')?;
    let prefix = item[..open].trim().to_ascii_lowercase();
    if !matches!(
        prefix.as_str(),
        "linear-gradient" | "repeating-linear-gradient" | "-webkit-linear-gradient"
    ) {
        return None;
    }
    let close = css::matching_paren(item, open)?;
    let inner = &item[open + 1..close];
    let mut parts = css::split_top_iter(inner, ',');
    let first = parts.next()?.trim();
    let fl = first.to_ascii_lowercase();
    if !(fl.contains("var(--") || fl.contains("__spin(")) || !css::colors_in(first).is_empty() {
        return None;
    }
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return None;
    }
    Some(format!("{}(180deg, {})", &item[..open], rest.join(",")))
}

fn parse_linear_fallback(item: &str, lower: &str) -> Option<BackgroundLayer> {
    let colors = css::colors_in(item);
    let angle_deg = if lower.contains("to right") || lower.contains("90deg") {
        90.0
    } else {
        180.0
    };
    if colors.len() == 1 && lower.contains("linear-gradient(") {
        let c = colors[0];
        return Some(BackgroundLayer::Linear {
            angle_deg,
            stops: vec![(0.0, c), (1.0, c)],
            oklab: false,
        });
    }
    if colors.len() >= 2 {
        let last = (colors.len() - 1) as f32;
        let stops = colors
            .into_iter()
            .enumerate()
            .map(|(i, c)| (i as f32 / last, c))
            .collect();
        return Some(BackgroundLayer::Linear {
            angle_deg,
            stops: fit_stops(stops, false),
            oklab: false,
        });
    }
    None
}

/// Strictly validates wallpaper URIs: allows only `https://` and base64 raster
/// `data:image/*` within 2 MiB; rejects `http://`, `file://`, UNC paths, and fonts.
pub(super) fn parse_safe_wallpaper(
    raw: &str,
    warnings: &mut Vec<String>,
) -> Option<WallpaperSource> {
    let u = raw.trim();
    if u.is_empty() {
        return None;
    }
    let lower = u.to_ascii_lowercase();
    if [".woff2", ".woff", ".ttf", ".otf", ".eot"]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        return None;
    }
    if css::starts_with_ignore_ascii_case(u, "data:") {
        if u.len() > MAX_DATA_URI_BYTES {
            warnings.push("Ignored oversized data: wallpaper (> 2 MiB)".into());
            return None;
        }
        let src = WallpaperSource::DataUri(u.into());
        if src.is_safe() {
            return Some(src);
        }
        warnings.push("Ignored unsupported data: URI in background".into());
        return None;
    }
    if let Some(rest) = css::strip_prefix_ignore_ascii_case(u, "https://")
        && !rest.is_empty()
        && !rest.starts_with(['/', '\\'])
        && !rest.contains('\\')
        && css::safe_uri(u)
    {
        let src = WallpaperSource::Url(u.to_string());
        if src.is_safe() {
            return Some(src);
        }
    }
    let preview: String = u.chars().take(32).collect();
    warnings.push(format!("Blocked unsafe wallpaper URL scheme: {preview}"));
    None
}

fn parse_dot_layer(item: &str, size_entry: Option<&str>) -> Option<BackgroundLayer> {
    let open = item.find('(')?;
    let close = css::matching_paren(item, open)?;
    let inner = &item[open + 1..close];
    let parts: Vec<&str> = css::split_top_iter(inner, ',').collect();
    let (head, stops) = match parts.first() {
        Some(first) if css::colors_in(first).is_empty() => (Some(first.trim()), &parts[1..]),
        _ => (None, &parts[..]),
    };
    let [first, rest @ ..] = stops else {
        return None;
    };
    let mut words = css::words_iter(first.trim());
    let col_part = words.next()?;
    let stop_radius = words
        .next()
        .filter(|w| !w.ends_with('%'))
        .and_then(|w| css::length(w, EM, 0.0, REF_VIEWPORT))
        .filter(|r| r.is_finite() && (0.1..=12.0).contains(r));
    let head_radius = head.and_then(|h| {
        let hl = h.to_ascii_lowercase();
        let before_at = hl.find("at ").map_or(hl.as_str(), |p| &hl[..p]);
        let mut r_sum = 0.0f32;
        let mut n = 0usize;
        for tok in before_at.split_whitespace() {
            if tok.ends_with('%') {
                return None;
            }
            if let Some(px) = css::length(tok, EM, 0.0, REF_VIEWPORT)
                && px.is_finite()
                && (0.1..=12.0).contains(&px)
            {
                r_sum += px;
                n += 1;
            }
        }
        (n > 0).then_some(r_sum / n as f32)
    });
    let radius = stop_radius.or(head_radius)?;
    let color = css::color(col_part.trim())?;
    if color.a() == 0
        || rest.is_empty()
        || !rest
            .iter()
            .all(|s| css::colors_in(s).iter().all(|c| c.a() == 0))
    {
        return None;
    }
    let (sx, sy) = parse_dot_spacing(size_entry);
    let spacing_y = sy.filter(|y| (*y - sx).abs() > 0.5);
    let eff_sy = spacing_y.unwrap_or(sx);
    let offset = head
        .and_then(|h| {
            let hl = h.to_ascii_lowercase();
            hl.find("at ").map(|p| h[p + 3..].trim())
        })
        .map(|at_str| parse_dot_offset(at_str, sx, eff_sy))
        .unwrap_or([0.5 * sx, 0.5 * eff_sy]);
    Some(BackgroundLayer::Dots {
        spacing: sx,
        spacing_y,
        radius: radius.clamp(0.5, 6.0),
        color,
        offset,
    })
}

fn parse_dot_spacing(size_entry: Option<&str>) -> (f32, Option<f32>) {
    let mut vals = size_entry
        .into_iter()
        .flat_map(str::split_whitespace)
        .filter_map(|w| {
            if w.ends_with('%') {
                return None;
            }
            css::length(w, EM, REF_VIEWPORT[0], REF_VIEWPORT)
                .filter(|s| s.is_finite() && *s >= 2.0)
                .map(|s| s.clamp(2.0, MAX_DOTS_SPACING))
        });
    let sx = vals.next().unwrap_or(96.0);
    let sy = vals.next();
    (sx, sy)
}

fn parse_dot_offset(at_str: &str, sx: f32, sy: f32) -> [f32; 2] {
    if let Some((ax, ay)) = crate::ui::theme_motion::parse_position(at_str) {
        return [ax * sx, ay * sy];
    }
    let mut toks = at_str.split_whitespace();
    let px_x = toks
        .next()
        .and_then(|w| css::length(w, EM, sx, REF_VIEWPORT))
        .filter(|v| v.is_finite())
        .map(|v| v.rem_euclid(sx));
    let px_y = toks
        .next()
        .and_then(|w| css::length(w, EM, sy, REF_VIEWPORT))
        .filter(|v| v.is_finite())
        .map(|v| v.rem_euclid(sy));
    [px_x.unwrap_or(0.5 * sx), px_y.unwrap_or(0.5 * sy)]
}

fn parse_radial_layer(item: &str) -> Option<BackgroundLayer> {
    let open = item.find('(')?;
    let close = css::matching_paren(item, open)?;
    let inner = &item[open + 1..close];
    let parts: Vec<&str> = css::split_top_iter(inner, ',').collect();
    let (head, stops_raw) = match parts.first() {
        Some(first) if css::colors_in(first).is_empty() => (first.trim(), &parts[1..]),
        _ => ("", &parts[..]),
    };
    let hl = head.to_ascii_lowercase();
    let (shape_str, at_str) = match hl.find("at ") {
        Some(p) => (&hl[..p], &head[p + 3..]),
        None => (hl.as_str(), ""),
    };
    let (cx, cy) = crate::ui::theme_motion::parse_position(at_str).unwrap_or((0.5, 0.5));
    let center = [cx.clamp(-2.0, 3.0), cy.clamp(-2.0, 3.0)];
    let (rx, ry, is_circle) = parse_radial_radii(shape_str, center);

    let mut placed: Vec<(Option<f32>, Color32)> = Vec::new();
    for s in stops_raw.iter().take(theme_gradient::MAX_STOPS) {
        let Some(col) = css::colors_in(s).first().copied() else {
            continue;
        };
        let mut spots = css::words_iter(s.trim())
            .skip(1)
            .filter_map(|w| parse_stop_fraction(w, rx * REF_VIEWPORT[0]))
            .peekable();
        if spots.peek().is_none() {
            placed.push((None, col));
        }
        // `#fff 10% 20%` is the colour at both places.
        placed.extend(spots.take(2).map(|p| (Some(p), col)));
    }
    if placed.len() < 2 {
        return None;
    }
    Some(BackgroundLayer::Radial {
        center,
        radius: [rx, ry],
        stops: fit_stops(theme_gradient::place(&placed), false),
        is_circle,
    })
}

/// A stop's place as a fraction of the gradient's ray of `ray` points.
fn parse_stop_fraction(tok: &str, ray: f32) -> Option<f32> {
    let w = tok.trim();
    if let Some(n) = w.strip_suffix('%') {
        return n
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| (v / 100.0).clamp(0.0, 2.0));
    }
    css::length(w, EM, ray, REF_VIEWPORT)
        .filter(|px| px.is_finite())
        .map(|px| (px / ray.max(1.0)).clamp(0.0, 2.0))
}

fn parse_radial_radii(shape: &str, center: [f32; 2]) -> (f32, f32, bool) {
    let mut vals = Vec::new();
    let mut has_circle = false;
    let mut has_ellipse = false;
    let mut px_radius = None;
    for tok in shape.split_whitespace() {
        if tok == "circle" {
            has_circle = true;
        } else if tok == "ellipse" {
            has_ellipse = true;
        } else if let Some(p) = tok.strip_suffix('%')
            && let Ok(n) = p.parse::<f32>()
            && n.is_finite()
        {
            vals.push((n / 100.0).clamp(0.02, 4.0));
        } else if let Some(px) = css::length(tok, EM, 0.0, REF_VIEWPORT)
            && px.is_finite()
            && px > 0.0
        {
            // The second length of an ellipse is up and down.
            let side = REF_VIEWPORT[vals.len().min(1)];
            px_radius = vals.is_empty().then_some(px);
            vals.push((px / side).clamp(0.02, 4.0));
        }
    }
    let is_circle = has_circle || (!has_ellipse && vals.len() == 1);
    let dx_far = center[0].max(1.0 - center[0]);
    let dy_far = center[1].max(1.0 - center[1]);
    let dx_near = center[0].min(1.0 - center[0]);
    let dy_near = center[1].min(1.0 - center[1]);
    let s2 = std::f32::consts::SQRT_2;
    let (rx, ry) = match vals.as_slice() {
        [x, y, ..] => (*x, *y),
        [r] => match px_radius {
            Some(px) => (*r, (px / REF_VIEWPORT[1]).clamp(0.02, 4.0)),
            None => (*r, *r),
        },
        [] if shape.contains("closest-side") => (dx_near.clamp(0.1, 2.0), dy_near.clamp(0.1, 2.0)),
        [] if shape.contains("closest-corner") => (
            (dx_near * s2).clamp(0.1, 2.0),
            (dy_near * s2).clamp(0.1, 2.0),
        ),
        [] if shape.contains("farthest-side") => (dx_far.clamp(0.1, 2.0), dy_far.clamp(0.1, 2.0)),
        // CSS Images 3 default extent keyword is `farthest-corner`.
        [] => ((dx_far * s2).clamp(0.1, 2.0), (dy_far * s2).clamp(0.1, 2.0)),
    };
    (rx, ry, is_circle)
}

pub(super) fn build_background_spec(
    base: Color32,
    layers: Vec<BackgroundLayer>,
    pure_glass: bool,
) -> BackgroundSpec {
    if pure_glass {
        return BackgroundSpec::Solid(Color32::TRANSPARENT);
    }
    if layers.is_empty() {
        return BackgroundSpec::Solid(base);
    }
    if layers.len() == 1 {
        match layers.into_iter().next().expect("single layer") {
            BackgroundLayer::Linear {
                angle_deg,
                stops,
                oklab,
            } if stops.iter().all(|(_, c)| c.a() == 255) => {
                if let Some(&(_, first)) = stops.first()
                    && stops.iter().all(|(_, c)| *c == first)
                {
                    return BackgroundSpec::Solid(first);
                }
                return BackgroundSpec::LinearGradient {
                    angle_deg,
                    stops,
                    oklab,
                };
            }
            BackgroundLayer::Radial {
                center,
                radius,
                stops,
                is_circle,
            } if !is_circle
                && stops.iter().all(|(_, c)| c.a() == 255)
                && (radius[0] - radius[1]).abs() <= 0.01 =>
            {
                if let Some(&(_, first)) = stops.first()
                    && stops.iter().all(|(_, c)| *c == first)
                {
                    return BackgroundSpec::Solid(first);
                }
                return BackgroundSpec::RadialGradient {
                    center,
                    radius: (radius[0] + radius[1]) * 0.5,
                    stops,
                };
            }
            BackgroundLayer::Wallpaper {
                source, blur_px, ..
            } => {
                return BackgroundSpec::Wallpaper {
                    source,
                    dim: 0.25,
                    tint: None,
                    blur_px,
                };
            }
            other => {
                return BackgroundSpec::Layered {
                    base,
                    layers: vec![other],
                };
            }
        }
    }
    BackgroundSpec::Layered { base, layers }
}

pub(super) fn layer_occludes_base(layer: &BackgroundLayer) -> bool {
    match layer {
        BackgroundLayer::Linear { stops, .. } | BackgroundLayer::Radial { stops, .. } => {
            !stops.is_empty() && stops.iter().all(|(_, c)| c.a() >= 240)
        }
        BackgroundLayer::Dots { .. } | BackgroundLayer::Wallpaper { .. } => false,
    }
}

pub(super) fn composite_canvas(mut cur: Color32, layers: &[BackgroundLayer]) -> Color32 {
    for layer in layers {
        let (avg, strength) = match layer {
            BackgroundLayer::Linear { stops, .. } => average_stops(stops, 1.0),
            BackgroundLayer::Radial { stops, .. } => {
                let opaque_radial = !stops.is_empty() && stops.iter().all(|(_, c)| c.a() >= 240);
                average_stops(stops, if opaque_radial { 1.0 } else { 0.5 })
            }
            BackgroundLayer::Dots { .. } | BackgroundLayer::Wallpaper { .. } => continue,
        };
        if strength > 0.01 {
            cur = blend(cur, avg, strength.clamp(0.0, 1.0));
        }
    }
    cur
}

fn average_stops(stops: &[(f32, Color32)], weight_mul: f32) -> (Color32, f32) {
    if stops.is_empty() {
        return (Color32::TRANSPARENT, 0.0);
    }
    let (mut w_sum, mut r, mut g, mut b) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for &(_, c) in stops {
        let [cr, cg, cb, ca] = c.to_srgba_unmultiplied();
        let a = f32::from(ca);
        r += f32::from(cr) * a;
        g += f32::from(cg) * a;
        b += f32::from(cb) * a;
        w_sum += a;
    }
    if w_sum <= 1.0 {
        return (Color32::TRANSPARENT, 0.0);
    }
    let avg = Color32::from_rgb(
        (r / w_sum).round() as u8,
        (g / w_sum).round() as u8,
        (b / w_sum).round() as u8,
    );
    let alpha = (w_sum / (stops.len() as f32 * 255.0)) * weight_mul;
    (avg, alpha)
}
