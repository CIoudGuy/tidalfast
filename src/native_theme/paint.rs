//! Cached GPU canvas background, wallpaper, and frosted-glass region painter.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Read as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use egui::{Color32, ColorImage, CornerRadius, Rect, Stroke, TextureHandle, TextureOptions};

use crate::images::ArtLoader;
use crate::ui::backdrop;

pub use super::edge::{RegionEdge, edge_shape};
use super::resolve::{RegionKind, ResolvedRegion, ResolvedTheme, composite_over};
use super::schema::{
    BackgroundLayer, BackgroundSpec, DataUriPayload, MAX_BLUR_PX, MAX_DOTS_SPACING,
    MAX_GRADIENT_STOPS, MAX_WALLPAPER_BYTES, WallpaperSource, finite_angle, finite_clamp,
};

const BAKE_W: usize = 320;
const BAKE_H: usize = 180;
const BAKE_ASPECT: f32 = BAKE_W as f32 / BAKE_H as f32;
const MAX_WP_DIM: u32 = 1920;
const MAX_CANVAS_SLOTS: usize = 8;
const MAX_WALLPAPER_SLOTS: usize = 8;
const MAX_DOT_TILE_SLOTS: usize = 16;
const MAX_DIRECT_DOTS: usize = 512;
/// Backoff before re-querying `ArtLoader` after a remote wallpaper load error,
/// avoiding per-frame lock/clone churn while still letting transient/offline
/// failures recover once `ArtLoader::evict()` clears them.
const REMOTE_RETRY_BACKOFF: Duration = Duration::from_secs(5);

struct BakedCanvas {
    key: u64,
    texture: TextureHandle,
}

struct WallpaperSlot {
    key: u64,
    texture: Option<TextureHandle>,
    pending: Arc<Mutex<Option<Result<ColorImage, String>>>>,
    loading: bool,
    failed: bool,
    retry_after: Option<Instant>,
}

struct DotTile {
    key: (u16, u16, u16, [u8; 4]),
    texture: TextureHandle,
}

thread_local! {
    static CANVAS_CACHE: RefCell<Vec<BakedCanvas>> = const { RefCell::new(Vec::new()) };
    static WALLPAPER_CACHE: RefCell<Vec<WallpaperSlot>> = const { RefCell::new(Vec::new()) };
    static DOT_TILE_CACHE: RefCell<Vec<DotTile>> = const { RefCell::new(Vec::new()) };
}

/// Drops cached GPU canvas, dot-tile, and wallpaper textures (called on theme reset).
pub fn invalidate_caches() {
    CANVAS_CACHE.with(|c| c.borrow_mut().clear());
    WALLPAPER_CACHE.with(|c| c.borrow_mut().clear());
    DOT_TILE_CACHE.with(|c| c.borrow_mut().clear());
}

/// Optional crisp/subtle/accent border stroke for native themed regions.
#[inline]
pub fn region_stroke(resolved: &ResolvedTheme) -> Option<Stroke> {
    resolved.border.map(|b| Stroke::new(b.width, b.color))
}

/// Paints a themed chrome region's frosted glass backdrop + translucent fill +
/// optional border. Returns `true` when the region's fill was painted.
pub fn paint_region_bg(
    ui: &egui::Ui,
    rect: Rect,
    corners: CornerRadius,
    kind: RegionKind,
    resolved: &ResolvedTheme,
) -> bool {
    let edge = resolved.edge_of(kind);
    paint_region(ui, rect, corners, kind, resolved.region(kind), edge)
}

/// [`paint_region_bg`] with the region and its line given, as a plugin's
/// rules leave them.
pub fn paint_region(
    ui: &egui::Ui,
    rect: Rect,
    corners: CornerRadius,
    kind: RegionKind,
    reg: &ResolvedRegion,
    edge: RegionEdge,
) -> bool {
    if !reg.has_fill {
        return false;
    }
    let painter = ui.painter();
    let gpu_glass = reg.backdrop.is_some() && backdrop::available();
    if let (true, Some(bd)) = (gpu_glass, reg.backdrop.as_ref()) {
        backdrop::paint(painter, rect, corners, bd);
    }
    let fill = if reg.has_glass && !gpu_glass {
        let base = if reg.fill.a() < 24 {
            reg.fallback_fill.unwrap_or(reg.fill)
        } else {
            reg.fill
        };
        let [r, g, b, a] = base.to_srgba_unmultiplied();
        Color32::from_rgba_unmultiplied(r, g, b, a.max(235))
    } else {
        reg.fill
    };
    if fill.a() > 0 {
        painter.rect_filled(rect, corners, fill);
    }
    match edge {
        RegionEdge::Line(border)
            if kind == RegionKind::Topbar
                && fill.a() < 250
                && border.sides == super::resolve::ALL_SIDES =>
        {
            let y = rect.bottom() - border.width * 0.5;
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                Stroke::new(border.width, border.color),
            );
        }
        edge => edge.paint(painter, rect, corners),
    }
    true
}

/// Paints the active native theme's full-window canvas background as cached
/// GPU quads (or solid rect), with async bounded wallpaper decoding.
pub fn paint_canvas(ui: &egui::Ui, rect: Rect, resolved: &ResolvedTheme, art: Option<&ArtLoader>) {
    paint_background(ui, rect, &resolved.background, resolved.palette.window, art);
}

/// True when `bg` covers every pixel opaquely (so painting TIDAL's blurred
/// album cover underneath would not show through).
pub fn background_is_opaque(bg: &BackgroundSpec) -> bool {
    match bg {
        BackgroundSpec::Solid(c) => c.a() >= 250,
        BackgroundSpec::LinearGradient { stops, .. }
        | BackgroundSpec::RadialGradient { stops, .. } => {
            !stops.is_empty() && stops.iter().all(|(_, c)| c.a() >= 250)
        }
        BackgroundSpec::Wallpaper { .. } => true,
        BackgroundSpec::Layered { base, layers } => {
            base.a() >= 250
                || layers.iter().any(|l| match l {
                    BackgroundLayer::Linear { stops, .. }
                    | BackgroundLayer::Radial { stops, .. } => {
                        !stops.is_empty() && stops.iter().all(|(_, c)| c.a() >= 250)
                    }
                    BackgroundLayer::Wallpaper { opacity, .. } => *opacity >= 0.98,
                    BackgroundLayer::Dots { .. } => false,
                })
        }
    }
}

/// Paints any [`BackgroundSpec`] into `rect` in strict bottom-to-top z-order.
pub fn paint_background(
    ui: &egui::Ui,
    rect: Rect,
    bg: &BackgroundSpec,
    fallback: Color32,
    art: Option<&ArtLoader>,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    match bg {
        BackgroundSpec::Solid(color) => {
            let shown = composite_over_rgba(*color, fallback);
            if shown.a() > 0 {
                ui.painter().rect_filled(rect, 0.0, shown);
            }
        }
        BackgroundSpec::LinearGradient { .. } | BackgroundSpec::RadialGradient { .. } => {
            let tex = cached_spec_texture(ui.ctx(), bg, fallback, rect.width() / rect.height());
            paint_full_texture(ui, rect, &tex, Color32::WHITE);
        }
        BackgroundSpec::Wallpaper {
            source,
            dim,
            tint,
            blur_px,
        } => {
            ui.painter().rect_filled(rect, 0.0, fallback);
            if let Some(tex) = cached_wallpaper(ui.ctx(), source, *blur_px, art) {
                paint_cover_texture(ui, rect, &tex, Color32::WHITE);
            }
            if *dim > 0.005 {
                let alpha = (dim.clamp(0.0, 0.95) * 255.0).round() as u8;
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(alpha));
            }
            if let Some(t) = tint
                && t.a() > 0
            {
                ui.painter().rect_filled(rect, 0.0, *t);
            }
        }
        BackgroundSpec::Layered { base, layers } => {
            // Keeps its alpha over a see-through fallback: a wash over the
            // blurred cover must not turn into a sheet on black.
            let base_col = composite_over_rgba(*base, fallback);
            let mut idx = 0usize;
            let mut painted_base = false;
            while idx < layers.len() {
                if matches!(
                    layers[idx],
                    BackgroundLayer::Linear { .. } | BackgroundLayer::Radial { .. }
                ) {
                    let start = idx;
                    while idx < layers.len()
                        && matches!(
                            layers[idx],
                            BackgroundLayer::Linear { .. } | BackgroundLayer::Radial { .. }
                        )
                    {
                        idx += 1;
                    }
                    let run_base = if !painted_base {
                        painted_base = true;
                        base_col
                    } else {
                        Color32::TRANSPARENT
                    };
                    let aspect = rect.width() / rect.height();
                    let tex =
                        cached_layers_texture(ui.ctx(), run_base, &layers[start..idx], aspect);
                    paint_full_texture(ui, rect, &tex, Color32::WHITE);
                } else {
                    if !painted_base {
                        painted_base = true;
                        if base_col.a() > 0 {
                            ui.painter().rect_filled(rect, 0.0, base_col);
                        }
                    }
                    match &layers[idx] {
                        BackgroundLayer::Wallpaper {
                            source,
                            opacity,
                            blur_px,
                        } => {
                            if let Some(wp) = cached_wallpaper(ui.ctx(), source, *blur_px, art) {
                                let a =
                                    (finite_clamp(*opacity, 1.0, 0.0, 1.0) * 255.0).round() as u8;
                                paint_cover_texture(ui, rect, &wp, Color32::from_white_alpha(a));
                            }
                        }
                        BackgroundLayer::Dots {
                            spacing,
                            spacing_y,
                            radius,
                            color,
                            offset,
                        } => {
                            paint_dots_layer(
                                ui, rect, *spacing, *spacing_y, *radius, *color, *offset,
                            );
                        }
                        BackgroundLayer::Linear { .. } | BackgroundLayer::Radial { .. } => {}
                    }
                    idx += 1;
                }
            }
            if !painted_base && base_col.a() > 0 {
                ui.painter().rect_filled(rect, 0.0, base_col);
            }
        }
    }
}

fn paint_full_texture(ui: &egui::Ui, rect: Rect, tex: &TextureHandle, tint: Color32) {
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    ui.painter().image(tex.id(), rect, uv, tint);
}

fn paint_cover_texture(ui: &egui::Ui, rect: Rect, tex: &TextureHandle, tint: Color32) {
    let size = tex.size_vec2();
    if size.x <= 0.0 || size.y <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let tex_aspect = size.x / size.y;
    let rect_aspect = rect.width() / rect.height();
    let uv = if tex_aspect > rect_aspect {
        let keep = rect_aspect / tex_aspect;
        let pad = (1.0 - keep) * 0.5;
        Rect::from_min_max(egui::pos2(pad, 0.0), egui::pos2(1.0 - pad, 1.0))
    } else {
        let keep = tex_aspect / rect_aspect;
        let pad = (1.0 - keep) * 0.5;
        Rect::from_min_max(egui::pos2(0.0, pad), egui::pos2(1.0, 1.0 - pad))
    };
    ui.painter().image(tex.id(), rect, uv, tint);
}

fn hash_stops(h: &mut impl Hasher, stops: &[(f32, Color32)]) {
    stops.len().hash(h);
    for &(p, c) in stops.iter().take(MAX_GRADIENT_STOPS) {
        p.to_bits().hash(h);
        c.to_array().hash(h);
    }
}

fn hash_layer(h: &mut impl Hasher, layer: &BackgroundLayer) {
    match layer {
        BackgroundLayer::Linear {
            angle_deg,
            stops,
            oklab,
        } => {
            1u8.hash(h);
            angle_deg.to_bits().hash(h);
            oklab.hash(h);
            hash_stops(h, stops);
        }
        BackgroundLayer::Radial {
            center,
            radius,
            stops,
            is_circle,
        } => {
            2u8.hash(h);
            center[0].to_bits().hash(h);
            center[1].to_bits().hash(h);
            radius[0].to_bits().hash(h);
            radius[1].to_bits().hash(h);
            is_circle.hash(h);
            hash_stops(h, stops);
        }
        BackgroundLayer::Dots { .. } | BackgroundLayer::Wallpaper { .. } => {}
    }
}

fn spec_key(bg: &BackgroundSpec, fallback: Color32) -> u64 {
    let mut h = DefaultHasher::new();
    fallback.to_array().hash(&mut h);
    match bg {
        BackgroundSpec::Solid(c) => {
            0u8.hash(&mut h);
            c.to_array().hash(&mut h);
        }
        BackgroundSpec::LinearGradient {
            angle_deg,
            stops,
            oklab,
        } => {
            1u8.hash(&mut h);
            angle_deg.to_bits().hash(&mut h);
            oklab.hash(&mut h);
            hash_stops(&mut h, stops);
        }
        BackgroundSpec::RadialGradient {
            center,
            radius,
            stops,
        } => {
            2u8.hash(&mut h);
            center[0].to_bits().hash(&mut h);
            center[1].to_bits().hash(&mut h);
            radius.to_bits().hash(&mut h);
            hash_stops(&mut h, stops);
        }
        BackgroundSpec::Layered { base, layers } => {
            3u8.hash(&mut h);
            base.to_array().hash(&mut h);
            for l in layers {
                hash_layer(&mut h, l);
            }
        }
        BackgroundSpec::Wallpaper { .. } => 4u8.hash(&mut h),
    }
    h.finish()
}

fn layers_key(base: Color32, layers: &[BackgroundLayer]) -> u64 {
    let mut h = DefaultHasher::new();
    9u8.hash(&mut h);
    base.to_array().hash(&mut h);
    layers.len().hash(&mut h);
    for l in layers {
        hash_layer(&mut h, l);
    }
    h.finish()
}

fn cached_canvas_or_bake(
    ctx: &egui::Context,
    key: u64,
    bake: impl FnOnce() -> ColorImage,
) -> TextureHandle {
    CANVAS_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(pos) = cache.iter().position(|e| e.key == key) {
            if pos + 1 < cache.len() {
                let item = cache.remove(pos);
                cache.push(item);
            }
            return cache.last().unwrap().texture.clone();
        }
        let img = bake();
        let tex = ctx.load_texture(
            format!("native-theme-canvas-{key:016x}"),
            img,
            TextureOptions::LINEAR,
        );
        if cache.len() >= MAX_CANVAS_SLOTS {
            cache.remove(0);
        }
        cache.push(BakedCanvas {
            key,
            texture: tex.clone(),
        });
        tex
    })
}

/// The shape to bake `layers` for. A canvas is stretched over its box, so a
/// slanted gradient's angle and a circle need the box's, in steps: a window
/// being resized does not bake a new one every frame. Other layers look the
/// same in every shape.
fn bake_aspect<'a>(aspect: f32, layers: impl IntoIterator<Item = &'a BackgroundLayer>) -> f32 {
    let (mut slanted, mut round) = (false, false);
    for layer in layers {
        match layer {
            BackgroundLayer::Linear { angle_deg, .. } => slanted |= is_slanted(*angle_deg),
            BackgroundLayer::Radial { is_circle, .. } => round |= is_circle,
            _ => {}
        }
    }
    let aspect = finite_clamp(aspect, BAKE_ASPECT, 0.1, 10.0);
    if round {
        (aspect * 32.0).round() / 32.0
    } else if slanted {
        slant_aspect(aspect)
    } else {
        BAKE_ASPECT
    }
}

fn is_slanted(angle_deg: f32) -> bool {
    angle_deg.rem_euclid(90.0) != 0.0
}

/// Steps of a tenth: a gradient's angle is told apart no finer.
fn slant_aspect(aspect: f32) -> f32 {
    let aspect = finite_clamp(aspect, BAKE_ASPECT, 0.1, 10.0);
    let step = 1.1f32.ln();
    BAKE_ASPECT * (((aspect / BAKE_ASPECT).ln() / step).round() * step).exp()
}

fn shaped_key(key: u64, shape: f32) -> u64 {
    let mut h = DefaultHasher::new();
    (key, shape.to_bits()).hash(&mut h);
    h.finish()
}

fn cached_spec_texture(
    ctx: &egui::Context,
    bg: &BackgroundSpec,
    fallback: Color32,
    aspect: f32,
) -> TextureHandle {
    let shape = match bg {
        BackgroundSpec::LinearGradient { angle_deg, .. } if is_slanted(*angle_deg) => {
            slant_aspect(aspect)
        }
        BackgroundSpec::Layered { layers, .. } => bake_aspect(aspect, layers),
        _ => BAKE_ASPECT,
    };
    let key = shaped_key(spec_key(bg, fallback), shape);
    cached_canvas_or_bake(ctx, key, || bake_canvas(bg, fallback, shape))
}

fn cached_layers_texture(
    ctx: &egui::Context,
    base: Color32,
    layers: &[BackgroundLayer],
    aspect: f32,
) -> TextureHandle {
    let shape = bake_aspect(aspect, layers.iter());
    let key = shaped_key(layers_key(base, layers), shape);
    cached_canvas_or_bake(ctx, key, || bake_layers_run(base, layers, shape))
}

fn composite_over_rgba(src: Color32, dst: Color32) -> Color32 {
    let [sr, sg, sb, sa] = src.to_srgba_unmultiplied();
    if sa == 0 {
        return dst;
    }
    if sa == 255 {
        return src;
    }
    let [dr, dg, db, da] = dst.to_srgba_unmultiplied();
    if da == 0 {
        return src;
    }
    let fs = f32::from(sa) / 255.0;
    let fd = f32::from(da) / 255.0;
    let out_a = fs + fd * (1.0 - fs);
    if out_a <= 1e-4 {
        return Color32::TRANSPARENT;
    }
    let mix = |s: u8, d: u8| {
        ((f32::from(s) * fs + f32::from(d) * fd * (1.0 - fs)) / out_a)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        mix(sr, dr),
        mix(sg, dg),
        mix(sb, db),
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn bake_layers_run(base: Color32, layers: &[BackgroundLayer], aspect: f32) -> ColorImage {
    let mut pixels = vec![base; BAKE_W * BAKE_H];
    for layer in layers {
        match layer {
            BackgroundLayer::Linear {
                angle_deg,
                stops,
                oklab,
            } => paint_linear_pixels(&mut pixels, *angle_deg, stops, *oklab, aspect),
            BackgroundLayer::Radial {
                center,
                radius,
                stops,
                is_circle,
            } => paint_radial_pixels(&mut pixels, *center, *radius, stops, *is_circle, aspect),
            BackgroundLayer::Dots { .. } | BackgroundLayer::Wallpaper { .. } => {}
        }
    }
    ColorImage::new([BAKE_W, BAKE_H], pixels)
}

pub(super) fn bake_canvas(bg: &BackgroundSpec, fallback: Color32, aspect: f32) -> ColorImage {
    let mut pixels = vec![fallback; BAKE_W * BAKE_H];
    match bg {
        BackgroundSpec::Solid(c) => {
            let col = composite_over(*c, fallback);
            pixels.fill(col);
        }
        BackgroundSpec::LinearGradient {
            angle_deg,
            stops,
            oklab,
        } => {
            paint_linear_pixels(&mut pixels, *angle_deg, stops, *oklab, aspect);
        }
        BackgroundSpec::RadialGradient {
            center,
            radius,
            stops,
        } => {
            let radius = [*radius, *radius];
            paint_radial_pixels(&mut pixels, *center, radius, stops, false, aspect);
        }
        BackgroundSpec::Layered { base, layers } => {
            let col = composite_over(*base, fallback);
            return bake_layers_run(col, layers, aspect);
        }
        BackgroundSpec::Wallpaper { .. } => {}
    }
    ColorImage::new([BAKE_W, BAKE_H], pixels)
}

fn sample_stops(stops: &[(f32, Color32)], t: f32, oklab: bool) -> Color32 {
    let stops = &stops[..stops.len().min(MAX_GRADIENT_STOPS)];
    if stops.is_empty() {
        return Color32::TRANSPARENT;
    }
    let t = if t.is_finite() { t } else { 0.0 };
    let first_p = finite_clamp(stops[0].0, 0.0, -2.0, 4.0);
    if t <= first_p {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let ((p0, c0), (p1, c1)) = (pair[0], pair[1]);
        let p0 = finite_clamp(p0, 0.0, -2.0, 4.0);
        let p1 = finite_clamp(p1, p0, p0, 4.0);
        if t <= p1 {
            let span = (p1 - p0).max(1e-5);
            let k = ((t - p0) / span).clamp(0.0, 1.0);
            return if oklab {
                lerp_oklab(c0, c1, k)
            } else {
                lerp_srgba_premul(c0, c1, k)
            };
        }
    }
    stops.last().map_or(Color32::TRANSPARENT, |s| s.1)
}

fn lerp_srgba_premul(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let [ar, ag, ab, aa] = a.to_srgba_unmultiplied();
    let [br, bg, bb, ba] = b.to_srgba_unmultiplied();
    let fa = f32::from(aa) / 255.0;
    let fb = f32::from(ba) / 255.0;
    let alpha = fa * inv + fb * t;
    if alpha <= 1e-4 {
        return Color32::TRANSPARENT;
    }
    let mix = |x: u8, y: u8| {
        ((f32::from(x) * fa * inv + f32::from(y) * fb * t) / alpha)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        mix(ar, br),
        mix(ag, bg),
        mix(ab, bb),
        (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn srgb_u8_to_lin(u: u8) -> f32 {
    let s = f32::from(u) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb_u8(v: f32) -> u8 {
    let c = v.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn srgb_to_oklab(c: Color32) -> ([f32; 3], f32) {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let (lr, lg, lb) = (srgb_u8_to_lin(r), srgb_u8_to_lin(g), srgb_u8_to_lin(b));
    let l = (0.41222147 * lr + 0.53633254 * lg + 0.05144599 * lb).cbrt();
    let m = (0.2119035 * lr + 0.680_699_5 * lg + 0.10739696 * lb).cbrt();
    let s = (0.08830246 * lr + 0.28171884 * lg + 0.6299787 * lb).cbrt();
    let big_l = 0.21045426 * l + 0.7936178 * m - 0.00407205 * s;
    let big_a = 1.9779985 * l - 2.4285922 * m + 0.4505937 * s;
    let big_b = 0.02590404 * l + 0.78277177 * m - 0.80867577 * s;
    ([big_l, big_a, big_b], f32::from(a) / 255.0)
}

fn lerp_oklab(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let ([l0, a0, b0], al0) = srgb_to_oklab(a);
    let ([l1, a1, b1], al1) = srgb_to_oklab(b);
    let alpha_f = al0 * inv + al1 * t;
    if alpha_f <= 1e-4 {
        return Color32::TRANSPARENT;
    }
    let big_l = (l0 * al0 * inv + l1 * al1 * t) / alpha_f;
    let big_a = (a0 * al0 * inv + a1 * al1 * t) / alpha_f;
    let big_b = (b0 * al0 * inv + b1 * al1 * t) / alpha_f;
    let l_ = big_l + 0.39633778 * big_a + 0.21580376 * big_b;
    let m_ = big_l - 0.10556135 * big_a - 0.06385417 * big_b;
    let s_ = big_l - 0.08948418 * big_a - 1.2914855 * big_b;
    let (l, m, s) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.0767417 * l - 3.3077116 * m + 0.23096993 * s;
    let g = -1.268438 * l + 2.6097574 * m - 0.3413194 * s;
    let bl = -0.00419609 * l - 0.7034186 * m + 1.7076147 * s;
    let alpha = (alpha_f * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(
        lin_to_srgb_u8(r),
        lin_to_srgb_u8(g),
        lin_to_srgb_u8(bl),
        alpha,
    )
}

pub(crate) fn eval_linear_at(
    nx: f32,
    ny: f32,
    angle_deg: f32,
    stops: &[(f32, Color32)],
    oklab: bool,
    aspect: f32,
) -> Color32 {
    if stops.is_empty() {
        return Color32::TRANSPARENT;
    }
    let rad = finite_angle(angle_deg).to_radians();
    let dx = rad.sin();
    let dy = -rad.cos();
    // CSS measures the angle in the box itself, so one that is wider than high
    // has its bands steeper than a square stretched to fit would.
    let wide = finite_clamp(aspect, BAKE_ASPECT, 0.1, 10.0);
    let span = (wide * dx.abs() + dy.abs()).max(1e-4);
    let t = (((nx - 0.5) * wide * dx + (ny - 0.5) * dy) / span + 0.5).clamp(0.0, 1.0);
    sample_stops(stops, t, oklab)
}

pub(crate) fn eval_radial_at(
    nx: f32,
    ny: f32,
    center: [f32; 2],
    radius: [f32; 2],
    stops: &[(f32, Color32)],
    is_circle: bool,
    aspect: f32,
) -> Color32 {
    if stops.is_empty() {
        return Color32::TRANSPARENT;
    }
    let cx = finite_clamp(center[0], 0.5, -2.0, 3.0);
    let cy = finite_clamp(center[1], 0.5, -2.0, 3.0);
    let rx = finite_clamp(radius[0], 0.5, 0.02, 4.0);
    let ry = finite_clamp(radius[1], 0.5, 0.02, 4.0);
    let d = if is_circle {
        let a = finite_clamp(aspect, BAKE_ASPECT, 0.1, 10.0);
        let dx = (nx - cx) * a;
        let dy = ny - cy;
        let r = (rx * a).hypot(ry) * std::f32::consts::FRAC_1_SQRT_2;
        dx.hypot(dy) / r.max(1e-4)
    } else {
        let dx = (nx - cx) / rx;
        let dy = (ny - cy) / ry;
        dx.hypot(dy)
    };
    sample_stops(stops, d, false)
}

fn paint_linear_pixels(
    pixels: &mut [Color32],
    angle_deg: f32,
    stops: &[(f32, Color32)],
    oklab: bool,
    aspect: f32,
) {
    if stops.is_empty() {
        return;
    }
    let angle = finite_angle(angle_deg);
    for y in 0..BAKE_H {
        let ny = y as f32 / (BAKE_H - 1) as f32;
        for x in 0..BAKE_W {
            let nx = x as f32 / (BAKE_W - 1) as f32;
            let sample = eval_linear_at(nx, ny, angle, stops, oklab, aspect);
            let idx = y * BAKE_W + x;
            pixels[idx] = composite_over_rgba(sample, pixels[idx]);
        }
    }
}

fn paint_radial_pixels(
    pixels: &mut [Color32],
    center: [f32; 2],
    radius: [f32; 2],
    stops: &[(f32, Color32)],
    is_circle: bool,
    aspect: f32,
) {
    if stops.is_empty() {
        return;
    }
    for y in 0..BAKE_H {
        let ny = y as f32 / (BAKE_H - 1) as f32;
        for x in 0..BAKE_W {
            let nx = x as f32 / (BAKE_W - 1) as f32;
            let sample = eval_radial_at(nx, ny, center, radius, stops, is_circle, aspect);
            if sample.a() > 0 {
                let idx = y * BAKE_W + x;
                pixels[idx] = composite_over_rgba(sample, pixels[idx]);
            }
        }
    }
}

fn paint_dots_layer(
    ui: &egui::Ui,
    rect: Rect,
    spacing: f32,
    spacing_y: Option<f32>,
    radius: f32,
    color: Color32,
    offset: [f32; 2],
) {
    if color.a() == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let step_x = finite_clamp(spacing, 32.0, 2.0, MAX_DOTS_SPACING);
    let step_y = spacing_y.map_or(step_x, |sy| finite_clamp(sy, step_x, 2.0, MAX_DOTS_SPACING));
    let r = finite_clamp(radius, 1.0, 0.5, 16.0);
    let ox = finite_clamp(offset[0], 0.0, -4096.0, 4096.0);
    let oy = finite_clamp(offset[1], 0.0, -4096.0, 4096.0);

    if step_x >= 64.0 || step_y >= 64.0 {
        let cols = ((rect.width() / step_x).ceil() as usize).saturating_add(2);
        let rows = ((rect.height() / step_y).ceil() as usize).saturating_add(2);
        if cols.saturating_mul(rows) <= MAX_DIRECT_DOTS {
            let painter = ui.painter().with_clip_rect(rect);
            let mut sx = rect.min.x + ox.rem_euclid(step_x);
            if sx - step_x >= rect.min.x - r {
                sx -= step_x;
            }
            let mut sy = rect.min.y + oy.rem_euclid(step_y);
            if sy - step_y >= rect.min.y - r {
                sy -= step_y;
            }
            let mut y = sy;
            while y <= rect.max.y + r {
                let mut x = sx;
                while x <= rect.max.x + r {
                    painter.circle_filled(egui::pos2(x, y), r, color);
                    x += step_x;
                }
                y += step_y;
            }
            return;
        }
    }

    let tile_w = step_x.round().clamp(2.0, 128.0) as u16;
    let tile_h = step_y.round().clamp(2.0, 128.0) as u16;
    let tex = cached_dot_tile(ui.ctx(), tile_w, tile_h, r, color);
    let tw = f32::from(tile_w);
    let th = f32::from(tile_h);
    let u0 = 0.5 - ox / tw;
    let v0 = 0.5 - oy / th;
    let uv = Rect::from_min_max(
        egui::pos2(u0, v0),
        egui::pos2(u0 + rect.width() / tw, v0 + rect.height() / th),
    );
    ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
}

fn cached_dot_tile(
    ctx: &egui::Context,
    tile_w: u16,
    tile_h: u16,
    radius: f32,
    color: Color32,
) -> TextureHandle {
    let r_q = (radius * 4.0).round().clamp(2.0, 64.0) as u16;
    let key = (tile_w, tile_h, r_q, color.to_srgba_unmultiplied());
    DOT_TILE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(pos) = cache.iter().position(|entry| entry.key == key) {
            let len = cache.len();
            if pos + 1 < len {
                let item = cache.remove(pos);
                cache.push(item);
            }
            return cache.last().unwrap().texture.clone();
        }
        let w = usize::from(tile_w);
        let h = usize::from(tile_h);
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        let [cr, cg, cb, ca] = color.to_srgba_unmultiplied();
        let mut pixels = vec![Color32::TRANSPARENT; w * h];
        for y in 0..h {
            let dy = (y as f32 + 0.5) - cy;
            for x in 0..w {
                let dx = (x as f32 + 0.5) - cx;
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = (f32::from(ca) * cov).round() as u8;
                    pixels[y * w + x] = Color32::from_rgba_unmultiplied(cr, cg, cb, a);
                }
            }
        }
        let img = ColorImage::new([w, h], pixels);
        let tex = ctx.load_texture("native-theme-dots", img, TextureOptions::LINEAR_REPEAT);
        if cache.len() >= MAX_DOT_TILE_SLOTS {
            cache.remove(0);
        }
        cache.push(DotTile {
            key,
            texture: tex.clone(),
        });
        tex
    })
}

fn wallpaper_key(source: &WallpaperSource, blur_px: f32) -> u64 {
    let mut h = DefaultHasher::new();
    match source {
        WallpaperSource::Url(u) => (0u8, u.trim().as_bytes()).hash(&mut h),
        WallpaperSource::File(p) => (1u8, p).hash(&mut h),
        WallpaperSource::DataUri(d) => (2u8, d.len(), d.content_hash()).hash(&mut h),
    }
    ((finite_clamp(blur_px, 0.0, 0.0, MAX_BLUR_PX) * 2.0).round() as u16).hash(&mut h);
    h.finish()
}

fn touch_wallpaper_slot(slots: &mut Vec<WallpaperSlot>, key: u64) -> &mut WallpaperSlot {
    if let Some(pos) = slots.iter().position(|s| s.key == key) {
        if pos + 1 < slots.len() {
            let item = slots.remove(pos);
            slots.push(item);
        }
    } else {
        if slots.len() >= MAX_WALLPAPER_SLOTS {
            slots.remove(0);
        }
        slots.push(WallpaperSlot {
            key,
            texture: None,
            pending: Arc::new(Mutex::new(None)),
            loading: false,
            failed: false,
            retry_after: None,
        });
    }
    slots.last_mut().unwrap()
}

fn cached_wallpaper(
    ctx: &egui::Context,
    source: &WallpaperSource,
    blur_px: f32,
    art: Option<&ArtLoader>,
) -> Option<TextureHandle> {
    if !source.is_safe() {
        return None;
    }
    let blur = finite_clamp(blur_px, 0.0, 0.0, MAX_BLUR_PX);
    let key = wallpaper_key(source, blur);
    WALLPAPER_CACHE.with(|cell| {
        let mut slots = cell.borrow_mut();
        let slot = touch_wallpaper_slot(&mut slots, key);
        if let Some(tex) = &slot.texture {
            return Some(tex.clone());
        }
        if slot.failed {
            return None;
        }
        if let Some(res) = slot
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            slot.loading = false;
            match res {
                Ok(img) => {
                    let tex =
                        ctx.load_texture("native-theme-wallpaper", img, TextureOptions::LINEAR);
                    slot.texture = Some(tex.clone());
                    return Some(tex);
                }
                Err(_) => {
                    slot.failed = true;
                    return None;
                }
            }
        }
        if !slot.loading {
            match source {
                WallpaperSource::Url(url) => {
                    let url = url.trim();
                    if !crate::luna::themes::is_safe_remote_https_url(url) {
                        slot.failed = true;
                        return None;
                    }
                    if slot.retry_after.is_some_and(|at| Instant::now() < at) {
                        return None;
                    }
                    let loader = art?;
                    match egui::load::BytesLoader::load(loader, ctx, url) {
                        Ok(egui::load::BytesPoll::Ready { bytes, .. }) => {
                            slot.retry_after = None;
                            loader.release_bytes(url);
                            slot.loading = true;
                            spawn_decode_bytes(ctx.clone(), Arc::clone(&slot.pending), bytes, blur);
                        }
                        Ok(egui::load::BytesPoll::Pending { .. }) => {
                            slot.retry_after = None;
                        }
                        Err(egui::load::LoadError::Loading(_)) => {
                            slot.retry_after = Some(Instant::now() + REMOTE_RETRY_BACKOFF);
                        }
                        Err(_) => {
                            slot.failed = true;
                        }
                    }
                }
                WallpaperSource::File(path) => {
                    slot.loading = true;
                    spawn_decode_file(ctx.clone(), Arc::clone(&slot.pending), path.clone(), blur);
                }
                WallpaperSource::DataUri(uri) => {
                    slot.loading = true;
                    spawn_decode_data_uri(
                        ctx.clone(),
                        Arc::clone(&slot.pending),
                        uri.clone(),
                        blur,
                    );
                }
            }
        }
        None
    })
}

fn read_bounded_file(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Wallpaper path is not a regular file".into());
    }
    if meta.len() > max_bytes as u64 {
        return Err("Wallpaper exceeds 8 MB limit".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let fmeta = file.metadata().map_err(|e| e.to_string())?;
    if !fmeta.is_file() {
        return Err("Wallpaper path is not a regular file".into());
    }
    let mut bytes = Vec::with_capacity(fmeta.len().min(max_bytes as u64) as usize);
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max_bytes {
        return Err("Wallpaper exceeds 8 MB limit".into());
    }
    Ok(bytes)
}

fn spawn_decode_bytes(
    ctx: egui::Context,
    slot: Arc<Mutex<Option<Result<ColorImage, String>>>>,
    bytes: egui::load::Bytes,
    blur_px: f32,
) {
    let _ = std::thread::Builder::new()
        .name("native-theme-wp".into())
        .spawn(move || {
            let res = if bytes.len() > MAX_WALLPAPER_BYTES {
                Err("Wallpaper exceeds 8 MB limit".into())
            } else {
                decode_wallpaper_bytes(&bytes, blur_px)
            };
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(res);
            ctx.request_repaint();
        });
}

fn spawn_decode_file(
    ctx: egui::Context,
    slot: Arc<Mutex<Option<Result<ColorImage, String>>>>,
    path: std::path::PathBuf,
    blur_px: f32,
) {
    let _ = std::thread::Builder::new()
        .name("native-theme-wp".into())
        .spawn(move || {
            let res = read_bounded_file(&path, MAX_WALLPAPER_BYTES)
                .and_then(|bytes| decode_wallpaper_bytes(&bytes, blur_px));
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(res);
            ctx.request_repaint();
        });
}

fn spawn_decode_data_uri(
    ctx: egui::Context,
    slot: Arc<Mutex<Option<Result<ColorImage, String>>>>,
    uri: DataUriPayload,
    blur_px: f32,
) {
    let _ = std::thread::Builder::new()
        .name("native-theme-wp".into())
        .spawn(move || {
            let res = uri
                .split_once(",")
                .ok_or_else(|| "Malformed data URI".to_string())
                .and_then(|(_, b64)| {
                    base64::engine::general_purpose::STANDARD
                        .decode(b64.trim())
                        .map_err(|e| e.to_string())
                })
                .and_then(|bytes| {
                    if bytes.len() > MAX_WALLPAPER_BYTES {
                        Err("Wallpaper exceeds 8 MB limit".into())
                    } else {
                        decode_wallpaper_bytes(&bytes, blur_px)
                    }
                });
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(res);
            ctx.request_repaint();
        });
}

fn decode_wallpaper_bytes(bytes: &[u8], blur_px: f32) -> Result<ColorImage, String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let mut dyn_img = reader.decode().map_err(|e| e.to_string())?;
    if dyn_img.width() > MAX_WP_DIM || dyn_img.height() > MAX_WP_DIM {
        dyn_img = dyn_img.resize(
            MAX_WP_DIM,
            MAX_WP_DIM,
            image::imageops::FilterType::Triangle,
        );
    }
    let blur = finite_clamp(blur_px, 0.0, 0.0, MAX_BLUR_PX);
    if blur >= 0.5 {
        dyn_img = dyn_img.blur((blur * 0.5).min(14.0));
    }
    let rgba = dyn_img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_theme::resolve::resolve_variant;
    use crate::native_theme::schema::{BorderStyle, ThemeVariant};

    #[test]
    fn wallpaper_key_handles_multibyte_utf8_across_byte_96() {
        let mut s = "data:image/png;base64,".to_string();
        s.push_str(&"a".repeat(73));
        s.push('é');
        s.push_str("AAAA");
        let k1 = wallpaper_key(&WallpaperSource::DataUri(s.clone().into()), 4.0);
        let k2 = wallpaper_key(&WallpaperSource::DataUri(format!("{s}B").into()), 4.0);
        assert_ne!(k1, k2);
    }

    #[test]
    fn wallpaper_lru_retains_multiple_layers_without_eviction_thrash() {
        let mut slots = Vec::new();
        for key in 1..=MAX_WALLPAPER_SLOTS as u64 {
            touch_wallpaper_slot(&mut slots, key).loading = true;
        }
        assert_eq!(slots.len(), MAX_WALLPAPER_SLOTS);
        assert!(touch_wallpaper_slot(&mut slots, 1).loading);
        assert!(touch_wallpaper_slot(&mut slots, 2).loading);
        touch_wallpaper_slot(&mut slots, 99);
        assert_eq!(slots.len(), MAX_WALLPAPER_SLOTS);
        assert!(slots.iter().any(|s| s.key == 1));
        assert!(!slots.iter().any(|s| s.key == 3));
    }

    #[test]
    fn decode_wallpaper_bytes_rejects_png_dimension_bomb() {
        // Valid PNG signature + IHDR chunk declaring 10000x10000 RGB (valid CRC32).
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&10_000u32.to_be_bytes());
        png.extend_from_slice(&10_000u32.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0]);
        png.extend_from_slice(&0x352c_f570u32.to_be_bytes());
        let err = decode_wallpaper_bytes(&png, 0.0).unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn read_bounded_file_rejects_directories_and_oversized_files() {
        let dir = crate::paths::unique_test_dir("native-theme-paint-io");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_bounded_file(&dir, 64).is_err());
        let big = dir.join("big.bin");
        std::fs::write(&big, vec![1u8; 128]).unwrap();
        assert!(read_bounded_file(&big, 64).is_err());
        assert_eq!(read_bounded_file(&big, 128).unwrap().len(), 128);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paint_region_bg_skips_stroke_when_region_has_no_fill() {
        let v = ThemeVariant {
            border: BorderStyle::Crisp,
            ..ThemeVariant::default()
        };
        let resolved = resolve_variant("test:border".into(), &v, true, 1);
        assert!(!resolved.region(RegionKind::Sidebar).has_fill);
        let ctx = egui::Context::default();
        let mut painted = true;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 200.0));
            painted = paint_region_bg(ui, rect, CornerRadius::ZERO, RegionKind::Sidebar, &resolved);
        });
        out.textures_delta.clear();
        assert!(!painted);
        assert!(out.shapes.is_empty());

        let mut filled = v;
        filled.regions.sidebar.fill = Some(Color32::from_rgb(20, 20, 24));
        let resolved_filled = resolve_variant("test:border-fill".into(), &filled, true, 1);
        let mut painted2 = false;
        let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 200.0));
            painted2 = paint_region_bg(
                ui,
                rect,
                CornerRadius::ZERO,
                RegionKind::Sidebar,
                &resolved_filled,
            );
        });
        out2.textures_delta.clear();
        assert!(painted2);
        assert!(!out2.shapes.is_empty());
    }

    #[test]
    fn premultiplied_alpha_lerp_avoids_muddy_midpoints() {
        let vivid = Color32::from_rgb(255, 64, 128);
        let clear = Color32::from_rgba_unmultiplied(0, 128, 0, 0);
        let mid = lerp_srgba_premul(vivid, clear, 0.5);
        assert_eq!(mid.to_srgba_unmultiplied(), [255, 64, 128, 128]);

        let mid_ok = lerp_oklab(vivid, clear, 0.5);
        let [r, g, b, a] = mid_ok.to_srgba_unmultiplied();
        assert_eq!(a, 128);
        assert!(r >= 250 && (g as i16 - 64).abs() <= 3 && (b as i16 - 128).abs() <= 3);
    }

    #[test]
    fn sample_stops_preserves_over_100_percent_positions() {
        let stops = [
            (0.0, Color32::from_rgb(255, 0, 0)),
            (1.1, Color32::from_rgb(0, 0, 255)),
        ];
        let at_one = sample_stops(&stops, 1.0, false).to_srgba_unmultiplied();
        assert!(
            at_one[0] >= 18,
            "stop at 110% should keep red at t=1.0: {at_one:?}"
        );
        assert!(
            at_one[2] <= 240,
            "stop at 110% should not clamp to 1.0: {at_one:?}"
        );
        let at_end = sample_stops(&stops, 1.1, false).to_srgba_unmultiplied();
        assert_eq!(at_end, [0, 0, 255, 255]);
    }

    #[test]
    fn radial_circle_is_isotropic_on_widescreen_canvas() {
        let stops = [
            (0.0, Color32::from_rgb(255, 255, 255)),
            (1.0, Color32::from_rgb(0, 0, 0)),
        ];
        let aspect = 16.0 / 9.0;
        let center = [0.5, 0.5];
        let radius = [0.5, 0.5];
        let c_x = eval_radial_at(
            0.5 + 0.2 / aspect,
            0.5,
            center,
            radius,
            &stops,
            true,
            aspect,
        );
        let c_y = eval_radial_at(0.5, 0.5 + 0.2, center, radius, &stops, true, aspect);
        assert_eq!(c_x, c_y);

        let e_x = eval_radial_at(
            0.5 + 0.2 / aspect,
            0.5,
            center,
            radius,
            &stops,
            false,
            aspect,
        );
        let e_y = eval_radial_at(0.5, 0.5 + 0.2, center, radius, &stops, false, aspect);
        assert_ne!(e_x, e_y);
    }

    #[test]
    fn layered_background_paints_gradients_and_2d_dots_in_z_order() {
        fn collect(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, out);
                    }
                }
                other => out.push(other.clone()),
            }
        }

        let bg = BackgroundSpec::Layered {
            base: Color32::from_rgb(8, 10, 20),
            layers: vec![
                BackgroundLayer::Linear {
                    angle_deg: 180.0,
                    stops: vec![
                        (0.0, Color32::from_rgb(10, 12, 24)),
                        (1.0, Color32::from_rgb(20, 24, 40)),
                    ],
                    oklab: false,
                },
                BackgroundLayer::Dots {
                    spacing: 120.0,
                    spacing_y: Some(180.0),
                    radius: 2.0,
                    color: Color32::WHITE,
                    offset: [20.0, 30.0],
                },
                BackgroundLayer::Linear {
                    angle_deg: 0.0,
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(120, 80, 255, 64)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    oklab: false,
                },
            ],
        };
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 300.0));
            paint_background(ui, rect, &bg, Color32::BLACK, None);
        });
        out.textures_delta.clear();

        let mut flat = Vec::new();
        for c in &out.shapes {
            collect(&c.shape, &mut flat);
        }
        let first_mesh = flat.iter().position(|s| matches!(s, egui::Shape::Mesh(_)));
        let last_mesh = flat.iter().rposition(|s| matches!(s, egui::Shape::Mesh(_)));
        let circles: Vec<(usize, egui::Pos2)> = flat
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                egui::Shape::Circle(c) => Some((i, c.center)),
                _ => None,
            })
            .collect();
        assert!(!circles.is_empty());
        assert!(first_mesh.unwrap() < circles.first().unwrap().0);
        assert!(circles.last().unwrap().0 < last_mesh.unwrap());
        assert!(
            circles
                .iter()
                .any(|(_, p)| (p.x - 20.0).abs() < 0.5 && (p.y - 30.0).abs() < 0.5),
            "dots should paint at exact offset without +step/2 shift: {circles:?}"
        );
        assert!(
            circles
                .iter()
                .any(|(_, p)| (p.x - 20.0).abs() < 0.5 && (p.y - 210.0).abs() < 0.5),
            "dots should honor distinct spacing_y=180: {circles:?}"
        );
    }

    #[test]
    fn a_translucent_wash_stays_see_through_without_an_opaque_fallback() {
        let wash = BackgroundLayer::Linear {
            angle_deg: 135.0,
            stops: vec![
                (0.0, Color32::from_rgba_unmultiplied(255, 143, 220, 173)),
                (1.0, Color32::from_rgba_unmultiplied(143, 210, 255, 173)),
            ],
            oklab: false,
        };
        // Every pixel baked for a canvas, and every solid rect painted.
        let paint = |bg: &BackgroundSpec, fallback: Color32| {
            invalidate_caches();
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 300.0));
                paint_background(ui, rect, bg, fallback, None);
            });
            let manager = ctx.tex_manager();
            let mut alphas = Vec::new();
            for (id, deltas) in &out.textures_delta.set {
                let canvas = manager
                    .read()
                    .meta(*id)
                    .is_some_and(|meta| meta.name.starts_with("native-theme-canvas-"));
                if canvas {
                    for delta in deltas {
                        let egui::ImageData::Color(image) = &delta.image;
                        alphas.extend(image.pixels.iter().map(Color32::a));
                    }
                }
            }
            alphas.extend(out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) => Some(r.fill.a()),
                _ => None,
            }));
            out.textures_delta.clear();
            alphas
        };
        let layered = |layers: Vec<BackgroundLayer>| BackgroundSpec::Layered {
            base: Color32::TRANSPARENT,
            layers,
        };

        let washed = paint(&layered(vec![wash.clone()]), Color32::TRANSPARENT);
        assert!(!washed.is_empty());
        assert!(
            washed.iter().all(|a| *a < 255),
            "the wash must leave what is under it showing: {:?}",
            washed.iter().max()
        );

        let dots = BackgroundLayer::Dots {
            spacing: 120.0,
            spacing_y: None,
            radius: 2.0,
            color: Color32::WHITE,
            offset: [0.0, 0.0],
        };
        let dotted = paint(&layered(vec![dots]), Color32::TRANSPARENT);
        assert!(
            dotted.iter().all(|a| *a < 255),
            "dots alone must not paint a black sheet under themselves"
        );

        // Over an opaque fallback the same wash is flattened onto it.
        let flat = paint(&layered(vec![wash]), Color32::BLACK);
        assert!(!flat.is_empty() && flat.iter().all(|a| *a == 255));
    }

    #[test]
    fn translucent_topbar_paints_bottom_hairline_only() {
        let mut v = ThemeVariant {
            border: BorderStyle::Subtle,
            ..ThemeVariant::default()
        };
        v.regions.topbar.fill = Some(Color32::from_rgb(16, 20, 32));
        v.regions.topbar.opacity = 0.6;
        let resolved = resolve_variant("test:topbar-hairline".into(), &v, true, 1);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 48.0));
            let painted =
                paint_region_bg(ui, rect, CornerRadius::ZERO, RegionKind::Topbar, &resolved);
            assert!(painted);
        });
        out.textures_delta.clear();
        let has_line = out
            .shapes
            .iter()
            .any(|c| matches!(c.shape, egui::Shape::LineSegment { .. }));
        let has_stroked_rect = out
            .shapes
            .iter()
            .any(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.stroke.width > 0.0));
        assert!(has_line, "translucent topbar should emit a bottom hairline");
        assert!(
            !has_stroked_rect,
            "translucent topbar should not draw a 4-sided box stroke"
        );
    }

    #[test]
    fn a_long_oklab_gradient_keeps_its_last_colour() {
        let colors = [
            "#ff0000", "#ff8800", "#ffff00", "#00ff00", "#00ffff", "#0000ff",
        ];
        let stops: Vec<String> = colors
            .iter()
            .map(|c| format!("color-mix(in srgb, {c} 100%, black)"))
            .collect();
        let css = format!(
            "body {{ background-image: linear-gradient(90deg, {}); }}",
            stops.join(", ")
        );
        let (theme, _) = crate::native_theme::importer::import_css(
            "luna:long".into(),
            "Long".into(),
            None,
            None,
            &css,
        );
        let theme = theme.sanitized();
        let bg = theme.dark.or(theme.light).expect("a side").background;
        let stops = match &bg {
            BackgroundSpec::LinearGradient { stops, .. } => stops.clone(),
            BackgroundSpec::Layered { layers, .. } => match &layers[0] {
                BackgroundLayer::Linear { stops, .. } => stops.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        assert!(stops.len() <= MAX_GRADIENT_STOPS);
        assert_eq!(stops.first(), Some(&(0.0, Color32::from_rgb(255, 0, 0))));
        assert_eq!(stops.last(), Some(&(1.0, Color32::from_rgb(0, 0, 255))));
        // Every colour written is still at its place on the line.
        for (i, hex) in [(1, (255, 136, 0)), (2, (255, 255, 0)), (4, (0, 255, 255))] {
            let shown = sample_stops(&stops, i as f32 / 5.0, true);
            let want = [hex.0, hex.1, hex.2];
            assert!(
                (0..3).all(|k| shown[k].abs_diff(want[k]) <= 6),
                "stop {i}: {shown:?} instead of {want:?}"
            );
        }
    }

    #[test]
    fn a_circle_gradient_is_round_in_a_window_of_any_shape() {
        let bg = BackgroundSpec::Layered {
            base: Color32::BLACK,
            layers: vec![BackgroundLayer::Radial {
                center: [0.5, 0.5],
                radius: [0.2, 0.2],
                stops: vec![
                    (0.0, Color32::WHITE),
                    (0.99, Color32::WHITE),
                    (1.0, Color32::BLACK),
                ],
                is_circle: true,
            }],
        };
        for size in [egui::vec2(640.0, 480.0), egui::vec2(1000.0, 400.0)] {
            invalidate_caches();
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let rect = Rect::from_min_size(egui::Pos2::ZERO, size);
                paint_background(ui, rect, &bg, Color32::BLACK, None);
            });
            let manager = ctx.tex_manager();
            let mut image = None;
            for (id, deltas) in &out.textures_delta.set {
                let canvas = manager
                    .read()
                    .meta(*id)
                    .is_some_and(|meta| meta.name.starts_with("native-theme-canvas-"));
                if canvas {
                    for delta in deltas {
                        let egui::ImageData::Color(data) = &delta.image;
                        image = Some(data.clone());
                    }
                }
            }
            out.textures_delta.clear();
            let image = image.expect("a canvas");
            let [w, h] = image.size;
            let lit = |x: usize, y: usize| image.pixels[y * w + x].r() > 127;
            let across = (0..w).filter(|x| lit(*x, h / 2)).count() as f32 * size.x / w as f32;
            let down = (0..h).filter(|y| lit(w / 2, *y)).count() as f32 * size.y / h as f32;
            assert!(
                (across - down).abs() < 0.04 * down,
                "a circle in {size:?} is {across} wide and {down} high"
            );
        }
        invalidate_caches();
    }

    #[test]
    fn a_diagonal_gradient_keeps_its_angle_in_a_wide_window() {
        // 135deg in a 1600x900 box: from CSS, t at the top right corner is
        // 1600 / (1600 + 900).
        let stops = [(0.0, Color32::BLACK), (1.0, Color32::WHITE)];
        let bg = BackgroundSpec::LinearGradient {
            angle_deg: 135.0,
            stops: stops.to_vec(),
            oklab: false,
        };
        let img = bake_canvas(&bg, Color32::BLACK, 16.0 / 9.0);
        let corner = img.pixels[BAKE_W - 1].r();
        assert!(corner.abs_diff(163) <= 2, "corner {corner}");
    }

    #[test]
    fn data_uri_wallpaper_key_caches_full_hash_and_detects_distinct_payloads() {
        invalidate_caches();
        let mut big = "data:image/png;base64,".to_string();
        big.push_str(&"A".repeat(12_000));
        let src = WallpaperSource::DataUri(big.clone().into());
        let k1 = wallpaper_key(&src, 0.0);
        // Repeated calls and O(1) clones reuse the cached full hash.
        assert_eq!(k1, wallpaper_key(&src, 0.0));
        assert_eq!(k1, wallpaper_key(&src.clone(), 0.0));
        // An identical payload in a separate allocation computes the same key.
        let separate = WallpaperSource::DataUri(big.clone().into());
        assert_eq!(k1, wallpaper_key(&separate, 0.0));
        // JSON wire format stays a plain string value.
        let json = serde_json::to_string(&src).unwrap();
        assert_eq!(serde_json::from_str::<WallpaperSource>(&json).unwrap(), src);
        // Drop originals first so the allocator may reuse the same address, then
        // mutate a single byte deep inside the payload: no ABA or partial-sample
        // collision can occur.
        drop(src);
        drop(separate);
        let mut mutated = big.into_bytes();
        mutated[6_000] = b'B';
        let diff = WallpaperSource::DataUri(String::from_utf8(mutated).unwrap().into());
        assert_ne!(k1, wallpaper_key(&diff, 0.0));
        invalidate_caches();
    }

    #[test]
    fn remote_wallpaper_backs_off_transient_failures_and_recovers() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};

        invalidate_caches();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock proxy");
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let srv = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let mut req = [0u8; 256];
                    let _ = stream.read(&mut req);
                    let _ =
                        stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
                }
            }
        });

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let dir = crate::paths::unique_test_dir("native-theme-paint-fail");
        let client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(format!("http://{addr}")).unwrap())
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let loader = ArtLoader::new(client, rt.handle().clone(), dir.clone());
        let ctx = egui::Context::default();
        let url = "https://cdn.example/missing-wallpaper.png";
        let src = WallpaperSource::Url(url.into());

        // Frame 1 initiates the fetch; wait for the 502 failure.
        assert!(cached_wallpaper(&ctx, &src, 0.0, Some(&loader)).is_none());
        loader.wait_idle();
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Frame 2 observes ArtLoader's failure: backs off without permanent lockout.
        assert!(cached_wallpaper(&ctx, &src, 0.0, Some(&loader)).is_none());
        let key = wallpaper_key(&src, 0.0);
        let (failed, has_backoff) = WALLPAPER_CACHE.with(|cell| {
            let slot = cell
                .borrow()
                .iter()
                .find(|s| s.key == key)
                .map(|s| (s.failed, s.retry_after.is_some()));
            slot.expect("wallpaper slot exists")
        });
        assert!(
            !failed && has_backoff,
            "transient/remote failure must use backoff rather than permanent lockout"
        );

        // Even if ArtLoader evicts the transient failure right away, the per-slot
        // backoff avoids immediate per-frame re-requests.
        egui::load::BytesLoader::forget(&loader, url);
        assert!(cached_wallpaper(&ctx, &src, 0.0, Some(&loader)).is_none());
        loader.wait_idle();
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Once the backoff elapses, a subsequent frame retries and can recover.
        WALLPAPER_CACHE.with(|cell| {
            for slot in cell.borrow_mut().iter_mut() {
                if slot.key == key {
                    slot.retry_after = Some(Instant::now() - Duration::from_secs(1));
                }
            }
        });
        assert!(cached_wallpaper(&ctx, &src, 0.0, Some(&loader)).is_none());
        loader.wait_idle();
        let _ = srv.join();
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        invalidate_caches();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
