//! CSS Masking Level 1 support for `mask-image` (`linear-gradient()`,
//! `radial-gradient()`, and `url(...)` alpha textures), `mask-size`,
//! `mask-position`, `mask-repeat`, and `mask-composite` (`add`, `subtract`,
//! `intersect`, `exclude`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use egui::{CornerRadius, Pos2, Rect, Vec2};

use super::{LinearMask, RadialMask, css, resolve_vars_cow, strip_important};

/// CSS `mask-composite` / `-webkit-mask-composite` operator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum MaskComposite {
    #[default]
    Add,
    Subtract,
    Intersect,
    Exclude,
}

impl MaskComposite {
    pub(super) fn parse(raw: Option<&str>) -> Self {
        let Some(clean) = raw.map(strip_important).filter(|s| !s.is_empty()) else {
            return Self::Add;
        };
        match clean.to_ascii_lowercase().as_str() {
            "subtract" | "source-out" | "destination-out" => Self::Subtract,
            "intersect" | "source-in" | "destination-in" => Self::Intersect,
            "exclude" | "xor" => Self::Exclude,
            _ => Self::Add,
        }
    }

    /// Combines an upper (`src`) mask alpha onto a lower (`dst`) mask alpha.
    #[inline]
    pub(super) fn combine(self, src: f32, dst: f32) -> f32 {
        let s = src.clamp(0.0, 1.0);
        let d = dst.clamp(0.0, 1.0);
        match self {
            Self::Add => (s + d * (1.0 - s)).clamp(0.0, 1.0),
            Self::Subtract => (s * (1.0 - d)).clamp(0.0, 1.0),
            Self::Intersect => (s * d).clamp(0.0, 1.0),
            Self::Exclude => (s * (1.0 - d) + d * (1.0 - s)).clamp(0.0, 1.0),
        }
    }
}

/// Decoded alpha channel grid for a `mask-image: url(...)` texture.
#[derive(Clone, Debug)]
pub(super) struct UrlMask {
    pub width: usize,
    pub height: usize,
    pub alpha: Arc<[u8]>,
}

impl UrlMask {
    /// Bilinearly samples mask alpha at normalized tile coordinates `(u, v)` in `[0, 1]`.
    pub(super) fn sample_uv(&self, u: f32, v: f32) -> f32 {
        if self.width == 0 || self.height == 0 || self.alpha.len() < self.width * self.height {
            return 1.0;
        }
        let fx = (u.clamp(0.0, 1.0) * (self.width - 1) as f32).clamp(0.0, (self.width - 1) as f32);
        let fy =
            (v.clamp(0.0, 1.0) * (self.height - 1) as f32).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let at = |x: usize, y: usize| f32::from(self.alpha[y * self.width + x]) / 255.0;
        let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
        let bot = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
        (top * (1.0 - ty) + bot * ty).clamp(0.0, 1.0)
    }
}

/// Per-layer mask geometry and tiling metadata.
#[derive(Clone, Debug)]
pub(super) struct MaskPlacement {
    pub tile: Rect,
    pub repeat: [bool; 2],
    pub composite: MaskComposite,
}

impl MaskPlacement {
    /// Maps a screen coordinate `p` into the single tile's coordinate space,
    /// returning `None` when `p` falls outside a non-repeating mask tile.
    #[inline]
    fn map_point(&self, p: Pos2) -> Option<Pos2> {
        let w = self.tile.width();
        let h = self.tile.height();
        if w <= 1e-4 || h <= 1e-4 {
            return None;
        }
        let mut dx = p.x - self.tile.min.x;
        let mut dy = p.y - self.tile.min.y;
        if self.repeat[0] {
            dx = dx.rem_euclid(w);
        } else if dx < 0.0 || dx > w {
            return None;
        }
        if self.repeat[1] {
            dy = dy.rem_euclid(h);
        } else if dy < 0.0 || dy > h {
            return None;
        }
        Some(Pos2::new(self.tile.min.x + dx, self.tile.min.y + dy))
    }
}

pub(super) enum MaskLayer {
    Linear(LinearMask),
    Radial(RadialMask),
    Url(UrlMask),
}

impl MaskLayer {
    fn alpha_at(&self, p: Pos2, placement: &MaskPlacement) -> f32 {
        let Some(tp) = placement.map_point(p) else {
            return 0.0;
        };
        match self {
            Self::Linear(lm) => lm.alpha_at(tp),
            Self::Radial(rm) => {
                let d = tp - rm.center;
                let rx = rm.radii.x.max(0.5);
                let ry = rm.radii.y.max(0.5);
                let t = ((d.x / rx).powi(2) + (d.y / ry).powi(2)).sqrt();
                rm.alpha_at_t(t).clamp(0.0, 1.0)
            }
            Self::Url(um) => {
                let u = (tp.x - placement.tile.min.x) / placement.tile.width().max(1e-4);
                let v = (tp.y - placement.tile.min.y) / placement.tile.height().max(1e-4);
                um.sample_uv(u, v)
            }
        }
    }
}

/// Multi-layer resolved CSS mask ready for per-vertex alpha evaluation.
pub(super) struct CompositeMask {
    /// Stored top-to-bottom as written in CSS (`layers[0]` is topmost).
    pub layers: Vec<(MaskLayer, MaskPlacement)>,
}

impl CompositeMask {
    /// Evaluates the composited mask alpha in `0..=1` at screen point `p`.
    pub(super) fn alpha_at(&self, p: Pos2) -> f32 {
        let Some((bottom_layer, bottom_place)) = self.layers.last() else {
            return 1.0;
        };
        let mut acc = bottom_layer.alpha_at(p, bottom_place);
        for (layer, place) in self.layers[..self.layers.len() - 1].iter().rev() {
            let src = layer.alpha_at(p, place);
            acc = place.composite.combine(src, acc);
        }
        acc.clamp(0.0, 1.0)
    }

    /// True if this mask is a single full-box, non-tiling linear gradient mask
    /// that can take the fast plane-slicing linear mask path.
    pub(super) fn single_full_linear(&self, host: Rect) -> Option<&LinearMask> {
        if self.layers.len() != 1 {
            return None;
        }
        let (MaskLayer::Linear(lm), place) = &self.layers[0] else {
            return None;
        };
        let same_rect = (place.tile.min - host.min).length_sq() < 0.25
            && (place.tile.max - host.max).length_sq() < 0.25;
        same_rect.then_some(lm)
    }

    /// True if this mask is a single full-box, non-tiling radial gradient mask.
    pub(super) fn single_full_radial(&self, host: Rect) -> Option<&RadialMask> {
        if self.layers.len() != 1 {
            return None;
        }
        let (MaskLayer::Radial(rm), place) = &self.layers[0] else {
            return None;
        };
        let same_rect = (place.tile.min - host.min).length_sq() < 0.25
            && (place.tile.max - host.max).length_sq() < 0.25;
        same_rect.then_some(rm)
    }
}

/// Whether `resolved_mask_image` contains at least one supported mask layer
/// (`linear-gradient`, `radial-gradient`, or `url(...)`).
pub(super) fn has_supported_mask(resolved: &str) -> bool {
    let clean = strip_important(resolved);
    if clean.is_empty() || clean.eq_ignore_ascii_case("none") {
        return false;
    }
    css::split_top(clean, ',').into_iter().any(|entry| {
        let e = strip_important(entry);
        super::is_linear_mask(e) || super::is_radial_mask(e) || extract_url(e).is_some()
    })
}

fn extract_url(entry: &str) -> Option<&str> {
    let inner = css::func_ci(entry.trim(), "url")?.trim();
    let trimmed = inner.trim_matches(|c| c == '"' || c == '\'').trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn split_list(raw: Option<&str>, vars: &BTreeMap<String, String>) -> Vec<String> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    let resolved = resolve_vars_cow(raw, vars);
    let clean = strip_important(&resolved);
    if clean.is_empty() {
        return Vec::new();
    }
    css::split_top(clean, ',')
        .into_iter()
        .map(|s| strip_important(s).to_string())
        .collect()
}

fn resolve_mask_size(
    size_entry: Option<&str>,
    host: Rect,
    intrinsic: Option<[usize; 2]>,
    em: f32,
    viewport: [f32; 2],
) -> Vec2 {
    let Some(raw) = size_entry.map(strip_important).filter(|s| !s.is_empty()) else {
        return host.size();
    };
    if raw.eq_ignore_ascii_case("auto") {
        return match intrinsic {
            Some([iw, ih]) if iw > 0 && ih > 0 => Vec2::new(iw as f32, ih as f32),
            _ => host.size(),
        };
    }
    if raw.eq_ignore_ascii_case("cover") || raw.eq_ignore_ascii_case("contain") {
        let Some([iw, ih]) = intrinsic.filter(|[w, h]| *w > 0 && *h > 0) else {
            return host.size();
        };
        let (iw, ih) = (iw as f32, ih as f32);
        let sx = host.width() / iw;
        let sy = host.height() / ih;
        let scale = if raw.eq_ignore_ascii_case("cover") {
            sx.max(sy)
        } else {
            sx.min(sy)
        };
        return Vec2::new((iw * scale).max(1.0), (ih * scale).max(1.0));
    }
    let toks: Vec<&str> = css::words_iter(raw).collect();
    let parse_dim = |tok: &str, span: f32| -> Option<f32> {
        if tok.eq_ignore_ascii_case("auto") {
            None
        } else {
            css::length(tok, em, span, viewport).filter(|v| v.is_finite() && *v > 0.0)
        }
    };
    let aspect = intrinsic
        .filter(|[w, h]| *w > 0 && *h > 0)
        .map(|[w, h]| w as f32 / h as f32);
    match toks.as_slice() {
        [tw] => match parse_dim(tw, host.width()) {
            Some(w) => {
                let h = aspect.map_or(host.height(), |a| (w / a).max(1.0));
                Vec2::new(w, h)
            }
            None => host.size(),
        },
        [tw, th, ..] => {
            let w = parse_dim(tw, host.width());
            let h = parse_dim(th, host.height());
            match (w, h) {
                (Some(w), Some(h)) => Vec2::new(w, h),
                (Some(w), None) => Vec2::new(w, aspect.map_or(host.height(), |a| (w / a).max(1.0))),
                (None, Some(h)) => Vec2::new(aspect.map_or(host.width(), |a| (h * a).max(1.0)), h),
                (None, None) => host.size(),
            }
        }
        _ => host.size(),
    }
}

/// Bounded LRU cache for decoded `mask-image: url(...)` alpha grids.
const URL_MASK_CACHE_CAP: usize = 32;
const URL_MASK_MAX_DIM: u32 = 256;

thread_local! {
    static URL_MASK_CACHE: RefCell<Vec<(String, Option<UrlMask>)>> =
        const { RefCell::new(Vec::new()) };
}

fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            };
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = std::str::from_utf8(&bytes[..bytes.len().min(256)])
        .unwrap_or("")
        .trim_start_matches('\u{feff}')
        .trim_start();
    head.starts_with("<svg") || head.starts_with("<?xml")
}

fn decode_url_mask_bytes(mime_svg: bool, bytes: &[u8]) -> Option<UrlMask> {
    if mime_svg || looks_like_svg(bytes) {
        let color_img = egui_extras::image::load_svg_bytes_with_size(
            bytes,
            egui::SizeHint::Size {
                width: URL_MASK_MAX_DIM,
                height: URL_MASK_MAX_DIM,
                maintain_aspect_ratio: true,
            },
            &Default::default(),
        )
        .ok()?;
        let [w, h] = color_img.size;
        if w == 0 || h == 0 {
            return None;
        }
        let alpha: Vec<u8> = color_img.pixels.iter().map(|c| c.a()).collect();
        return Some(UrlMask {
            width: w,
            height: h,
            alpha: Arc::from(alpha),
        });
    }
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = (img.width().max(1), img.height().max(1));
    let rgba = if w > URL_MASK_MAX_DIM || h > URL_MASK_MAX_DIM {
        let scale = URL_MASK_MAX_DIM as f32 / w.max(h) as f32;
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        img.resize_exact(nw, nh, image::imageops::FilterType::Triangle)
            .to_rgba8()
    } else {
        img.to_rgba8()
    };
    let (rw, rh) = (rgba.width() as usize, rgba.height() as usize);
    let raw = rgba.as_raw();
    let mut alpha = Vec::with_capacity(rw * rh);
    for px in raw.chunks_exact(4) {
        alpha.push(px[3]);
    }
    Some(UrlMask {
        width: rw,
        height: rh,
        alpha: Arc::from(alpha),
    })
}

fn load_url_mask(ctx: Option<&egui::Context>, url: &str) -> Option<UrlMask> {
    if !css::safe_uri(url) {
        return None;
    }
    let cached = URL_MASK_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(pos) = cache.iter().position(|(k, _)| k == url) {
            let entry = cache.remove(pos);
            let val = entry.1.clone();
            cache.push(entry);
            Some(val)
        } else {
            None
        }
    });
    if let Some(hit) = cached {
        return hit;
    }
    let (decoded, cache_result) = if let Some(rest) = url.strip_prefix("data:") {
        let parsed = (|| -> Option<UrlMask> {
            let (meta, payload) = rest.split_once(',')?;
            let meta_low = meta.to_ascii_lowercase();
            let is_svg = meta_low.contains("image/svg+xml");
            let bytes = if meta_low.ends_with(";base64") {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD
                    .decode(payload.trim())
                    .ok()?
            } else {
                percent_decode(payload)
            };
            decode_url_mask_bytes(is_svg, &bytes)
        })();
        (parsed, true)
    } else if let Some(ctx) = ctx {
        match ctx.try_load_bytes(url) {
            Ok(egui::load::BytesPoll::Ready { bytes, .. }) => {
                let is_svg = url.to_ascii_lowercase().ends_with(".svg");
                (decode_url_mask_bytes(is_svg, &bytes), true)
            }
            _ => (None, false),
        }
    } else {
        (None, false)
    };
    if cache_result {
        URL_MASK_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= URL_MASK_CACHE_CAP {
                cache.remove(0);
            }
            cache.push((url.to_string(), decoded.clone()));
        });
    }
    decoded
}

/// Parses `mask-image` together with `mask-size`, `mask-position`,
/// `mask-repeat`, and `mask-composite` into a [`CompositeMask`].
#[allow(clippy::too_many_arguments)]
pub(super) fn parse_mask(
    ctx: Option<&egui::Context>,
    host: Rect,
    resolved_image: &str,
    mask_size: Option<&str>,
    mask_position: Option<&str>,
    mask_repeat: Option<&str>,
    mask_composite: Option<&str>,
    vars: &BTreeMap<String, String>,
    em: f32,
    viewport: [f32; 2],
) -> Option<CompositeMask> {
    if !host.is_positive() {
        return None;
    }
    let raw_layers = css::split_top(strip_important(resolved_image), ',');
    if raw_layers.is_empty() {
        return None;
    }
    let sizes = split_list(mask_size, vars);
    let positions = split_list(mask_position, vars);
    let repeats = split_list(mask_repeat, vars);
    let composites = split_list(mask_composite, vars);
    let cyclic = |list: &[String], i: usize| -> Option<&str> {
        (!list.is_empty())
            .then(|| list[i % list.len()].as_str())
            .filter(|s| !s.is_empty())
    };
    let mut layers = Vec::with_capacity(raw_layers.len());
    for (idx, raw) in raw_layers.iter().enumerate() {
        let entry = strip_important(raw);
        if entry.is_empty() || entry.eq_ignore_ascii_case("none") {
            continue;
        }
        let sz_str = cyclic(&sizes, idx);
        let pos_str = cyclic(&positions, idx);
        let rep_str = cyclic(&repeats, idx);
        let comp = MaskComposite::parse(cyclic(&composites, idx));
        let (rx, ry) = super::super::plugin_slots::parse_bg_repeat(rep_str);

        if let Some(url) = extract_url(entry) {
            let Some(um) = load_url_mask(ctx, url) else {
                continue;
            };
            let tile_size =
                resolve_mask_size(sz_str, host, Some([um.width, um.height]), em, viewport);
            let offset = super::super::plugin_slots::resolve_bg_position(
                pos_str,
                host.size(),
                tile_size,
                em,
                viewport,
            );
            let tile = Rect::from_min_size(host.min + offset, tile_size);
            layers.push((
                MaskLayer::Url(um),
                MaskPlacement {
                    tile,
                    repeat: [rx, ry],
                    composite: comp,
                },
            ));
            continue;
        }

        let tile_size = resolve_mask_size(sz_str, host, None, em, viewport);
        let offset = super::super::plugin_slots::resolve_bg_position(
            pos_str,
            host.size(),
            tile_size,
            em,
            viewport,
        );
        let tile = Rect::from_min_size(host.min + offset, tile_size);
        if let Some(lm) = super::parse_linear_mask(entry, tile) {
            layers.push((
                MaskLayer::Linear(lm),
                MaskPlacement {
                    tile,
                    repeat: [rx, ry],
                    composite: comp,
                },
            ));
        } else if let Some(rm) = super::parse_radial_mask(entry, tile, em, viewport) {
            layers.push((
                MaskLayer::Radial(rm),
                MaskPlacement {
                    tile,
                    repeat: [rx, ry],
                    composite: comp,
                },
            ));
        }
    }
    (!layers.is_empty()).then_some(CompositeMask { layers })
}

fn mid_vertex(a: egui::epaint::Vertex, b: egui::epaint::Vertex) -> egui::epaint::Vertex {
    egui::epaint::Vertex {
        pos: a.pos.lerp(b.pos, 0.5),
        uv: a.uv.lerp(b.uv, 0.5),
        color: a.color.lerp_to_gamma(b.color, 0.5),
    }
}

fn subdivide_tri(
    tri: [egui::epaint::Vertex; 3],
    depth: u8,
    max_edge_sq: f32,
    out: &mut Vec<[egui::epaint::Vertex; 3]>,
) {
    let d01 = tri[0].pos.distance_sq(tri[1].pos);
    let d12 = tri[1].pos.distance_sq(tri[2].pos);
    let d20 = tri[2].pos.distance_sq(tri[0].pos);
    if depth == 0 || (d01 <= max_edge_sq && d12 <= max_edge_sq && d20 <= max_edge_sq) {
        out.push(tri);
        return;
    }
    let m01 = mid_vertex(tri[0], tri[1]);
    let m12 = mid_vertex(tri[1], tri[2]);
    let m20 = mid_vertex(tri[2], tri[0]);
    subdivide_tri([tri[0], m01, m20], depth - 1, max_edge_sq, out);
    subdivide_tri([m01, tri[1], m12], depth - 1, max_edge_sq, out);
    subdivide_tri([m20, m12, tri[2]], depth - 1, max_edge_sq, out);
    subdivide_tri([m01, m12, m20], depth - 1, max_edge_sq, out);
}

fn mask_mesh_composite(mesh: &egui::Mesh, mask: &CompositeMask) -> egui::Mesh {
    const MAX_EDGE_SQ: f32 = 12.0 * 12.0;
    let mut tris = Vec::with_capacity(mesh.indices.len() / 3);
    for c in mesh.indices.as_chunks::<3>().0 {
        let (Some(&a), Some(&b), Some(&d)) = (
            mesh.vertices.get(c[0] as usize),
            mesh.vertices.get(c[1] as usize),
            mesh.vertices.get(c[2] as usize),
        ) else {
            continue;
        };
        subdivide_tri([a, b, d], 4, MAX_EDGE_SQ, &mut tris);
    }
    let mut out = egui::Mesh::with_texture(mesh.texture_id);
    out.vertices.reserve(tris.len() * 3);
    out.indices.reserve(tris.len() * 3);
    for tri in tris {
        let mut a = tri[0];
        let mut b = tri[1];
        let mut c = tri[2];
        let aa = mask.alpha_at(a.pos);
        let ab = mask.alpha_at(b.pos);
        let ac = mask.alpha_at(c.pos);
        if aa <= 0.001 && ab <= 0.001 && ac <= 0.001 {
            continue;
        }
        a.color = a.color.gamma_multiply(aa);
        b.color = b.color.gamma_multiply(ab);
        c.color = c.color.gamma_multiply(ac);
        let base = out.vertices.len() as u32;
        out.vertices.extend_from_slice(&[a, b, c]);
        out.add_triangle(base, base + 1, base + 2);
    }
    out
}

/// Applies a [`CompositeMask`] in-place to `shape`.
pub(super) fn mask_shape_composite_in_place(shape: &mut egui::Shape, mask: &CompositeMask) {
    match shape {
        egui::Shape::Noop | egui::Shape::Callback(_) => {}
        egui::Shape::Mesh(m) => {
            let masked = mask_mesh_composite(m, mask);
            if masked.vertices.is_empty() {
                *shape = egui::Shape::Noop;
            } else {
                *shape = egui::Shape::mesh(masked);
            }
        }
        egui::Shape::Rect(rs)
            if rs.fill.a() > 0 && rs.stroke.width <= 0.0 && rs.brush.is_none() =>
        {
            let mut base = egui::Mesh::default();
            base.add_colored_rect(rs.rect, rs.fill);
            let mut masked = mask_mesh_composite(&base, mask);
            if rs.corner_radius != CornerRadius::ZERO && !masked.vertices.is_empty() {
                masked = super::clip_mesh_rounded(&masked, rs.rect, rs.corner_radius);
            }
            if masked.vertices.is_empty() {
                *shape = egui::Shape::Noop;
            } else {
                *shape = egui::Shape::mesh(masked);
            }
        }
        egui::Shape::Vec(all) => {
            for s in all {
                mask_shape_composite_in_place(s, mask);
            }
        }
        other => {
            let bounds = other.visual_bounding_rect();
            if bounds.is_positive() {
                let a = mask.alpha_at(bounds.center());
                if a <= 0.001 {
                    *other = egui::Shape::Noop;
                } else if a < 0.999 {
                    match other {
                        egui::Shape::Text(t) => t.opacity_factor *= a,
                        _ => egui::epaint::shape_transform::adjust_colors(other, move |c| {
                            if *c != egui::Color32::PLACEHOLDER {
                                *c = c.gamma_multiply(a);
                            }
                        }),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_composite_operators_match_css_masking_spec() {
        assert!((MaskComposite::Add.combine(0.5, 0.5) - 0.75).abs() < 1e-4);
        assert!((MaskComposite::Subtract.combine(1.0, 0.6) - 0.4).abs() < 1e-4);
        assert!((MaskComposite::Intersect.combine(0.5, 0.4) - 0.2).abs() < 1e-4);
        assert!((MaskComposite::Exclude.combine(1.0, 1.0) - 0.0).abs() < 1e-4);
        assert!((MaskComposite::Exclude.combine(1.0, 0.0) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn mask_size_position_and_repeat_transform_gradient_and_tile() {
        let host = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 100.0));
        let vars = BTreeMap::new();
        let vp = [1280.0, 800.0];

        // 50x100 no-repeat positioned at right -> left half masked out (alpha 0), right half fades.
        let m = parse_mask(
            None,
            host,
            "linear-gradient(to right, rgba(0,0,0,0), rgba(0,0,0,1))",
            Some("50px 100px"),
            Some("right top"),
            Some("no-repeat"),
            None,
            &vars,
            14.0,
            vp,
        )
        .unwrap();
        assert_eq!(m.alpha_at(Pos2::new(25.0, 50.0)), 0.0);
        assert!(m.alpha_at(Pos2::new(99.0, 50.0)) > 0.9);
        assert!(m.single_full_linear(host).is_none());

        // Same gradient with repeat-x repeats in the left half too.
        let m_rep = parse_mask(
            None,
            host,
            "linear-gradient(to right, rgba(0,0,0,0), rgba(0,0,0,1))",
            Some("50px 100px"),
            Some("left top"),
            Some("repeat-x"),
            None,
            &vars,
            14.0,
            vp,
        )
        .unwrap();
        assert!(m_rep.alpha_at(Pos2::new(49.0, 50.0)) > 0.9);
        assert!(m_rep.alpha_at(Pos2::new(99.0, 50.0)) > 0.9);
    }

    #[test]
    fn mask_composite_intersect_combines_two_gradients() {
        let host = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 100.0));
        let vars = BTreeMap::new();
        let m = parse_mask(
            None,
            host,
            "linear-gradient(to right, rgba(0,0,0,0), rgba(0,0,0,1)), \
             linear-gradient(to bottom, rgba(0,0,0,0), rgba(0,0,0,1))",
            None,
            None,
            None,
            Some("intersect"),
            &vars,
            14.0,
            [1280.0, 800.0],
        )
        .unwrap();
        assert!(m.alpha_at(Pos2::new(1.0, 99.0)) < 0.05);
        assert!(m.alpha_at(Pos2::new(99.0, 1.0)) < 0.05);
        assert!(m.alpha_at(Pos2::new(99.0, 99.0)) > 0.9);
    }

    #[test]
    fn data_svg_url_mask_decodes_and_samples_alpha() {
        let host = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 100.0));
        let vars = BTreeMap::new();
        // Left half opaque white rect, right half transparent.
        let svg = r#"url("data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100'><rect x='0' y='0' width='50' height='100' fill='black'/></svg>")"#;
        let m = parse_mask(
            None,
            host,
            svg,
            Some("100% 100%"),
            Some("0 0"),
            Some("no-repeat"),
            None,
            &vars,
            14.0,
            [1280.0, 800.0],
        )
        .expect("SVG data URL mask must decode");
        assert!(m.alpha_at(Pos2::new(20.0, 50.0)) > 0.9);
        assert!(m.alpha_at(Pos2::new(80.0, 50.0)) < 0.1);
    }
}
