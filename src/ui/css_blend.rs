//! W3C CSS Compositing and Blending Level 1 support for all 16 blend modes
//! (`normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`,
//! `color-dodge`, `color-burn`, `hard-light`, `soft-light`, `difference`,
//! `exclusion`, `hue`, `saturation`, `color`, `luminosity`), used by both
//! `mix-blend-mode` and multi-layer `background-blend-mode`.

use egui::Color32;

use super::{PageLayer, css, strip_important};

/// Splits a comma-separated `background-blend-mode` declaration into lowercase
/// mode tokens (stripping `!important`).
pub(super) fn parse_blend_modes(raw: &str) -> Vec<String> {
    let clean = strip_important(raw);
    if clean.is_empty() {
        return Vec::new();
    }
    css::split_top(clean, ',')
        .into_iter()
        .map(|entry| strip_important(entry).to_ascii_lowercase())
        .collect()
}

/// Whether `mode` is a no-op (`normal` or empty).
#[inline]
pub(super) fn is_normal(mode: &str) -> bool {
    let m = mode.trim();
    m.is_empty() || m.eq_ignore_ascii_case("normal")
}

#[inline]
fn screen_ch(cb: f32, cs: f32) -> f32 {
    cb + cs - cb * cs
}

#[inline]
fn hard_light_ch(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb * (2.0 * cs)
    } else {
        screen_ch(cb, 2.0 * cs - 1.0)
    }
}

#[inline]
fn soft_light_ch(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
    } else {
        let d = if cb <= 0.25 {
            ((16.0 * cb - 12.0) * cb + 4.0) * cb
        } else {
            cb.sqrt()
        };
        cb + (2.0 * cs - 1.0) * (d - cb)
    }
}

#[inline]
fn color_dodge_ch(cb: f32, cs: f32) -> f32 {
    if cb <= 0.0 {
        0.0
    } else if cs >= 1.0 {
        1.0
    } else {
        (cb / (1.0 - cs)).min(1.0)
    }
}

#[inline]
fn color_burn_ch(cb: f32, cs: f32) -> f32 {
    if cb >= 1.0 {
        1.0
    } else if cs <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - cb) / cs).min(1.0)
    }
}

#[inline]
fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn clip_color(mut c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 && (l - n).abs() > 1e-6 {
        let inv = l / (l - n);
        for ch in &mut c {
            *ch = l + (*ch - l) * inv;
        }
    }
    if x > 1.0 && (x - l).abs() > 1e-6 {
        let inv = (1.0 - l) / (x - l);
        for ch in &mut c {
            *ch = l + (*ch - l) * inv;
        }
    }
    [
        c[0].clamp(0.0, 1.0),
        c[1].clamp(0.0, 1.0),
        c[2].clamp(0.0, 1.0),
    ]
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

#[inline]
fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
    let [lo, mid, hi] = idx;
    let mut out = [0.0f32; 3];
    if c[hi] > c[lo] {
        out[mid] = ((c[mid] - c[lo]) * s) / (c[hi] - c[lo]);
        out[hi] = s;
    }
    out
}

/// Evaluates W3C CSS blend function `B(Cb, Cs)` on normalized sRGB triples.
pub(super) fn blend_rgb_f32(mode: &str, cs: [f32; 3], cb: [f32; 3]) -> [f32; 3] {
    let sep = |f: fn(f32, f32) -> f32| [f(cb[0], cs[0]), f(cb[1], cs[1]), f(cb[2], cs[2])];
    match mode.trim().to_ascii_lowercase().as_str() {
        "multiply" => sep(|b, s| b * s),
        "screen" => sep(screen_ch),
        "overlay" => sep(|b, s| hard_light_ch(s, b)),
        "darken" => sep(f32::min),
        "lighten" => sep(f32::max),
        "color-dodge" => sep(color_dodge_ch),
        "color-burn" => sep(color_burn_ch),
        "hard-light" => sep(hard_light_ch),
        "soft-light" => sep(soft_light_ch),
        "difference" => sep(|b, s| (b - s).abs()),
        "exclusion" => sep(|b, s| b + s - 2.0 * b * s),
        "hue" => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        "saturation" => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        "color" => set_lum(cs, lum(cb)),
        "luminosity" => set_lum(cb, lum(cs)),
        _ => cs,
    }
}

/// Applies CSS blend function `B(Cb, Cs)` to `fg` over `bg`, preserving `fg`'s alpha.
pub(super) fn blend_rgb(mode: &str, fg: Color32, bg: Color32) -> Color32 {
    if is_normal(mode) {
        return fg;
    }
    let [sr, sg, sb, sa] = fg.to_srgba_unmultiplied();
    let [dr, dg, db, _] = bg.to_srgba_unmultiplied();
    let cs = [
        f32::from(sr) / 255.0,
        f32::from(sg) / 255.0,
        f32::from(sb) / 255.0,
    ];
    let cb = [
        f32::from(dr) / 255.0,
        f32::from(dg) / 255.0,
        f32::from(db) / 255.0,
    ];
    let out = blend_rgb_f32(mode, cs, cb);
    Color32::from_rgba_unmultiplied(
        (out[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (out[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (out[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        sa,
    )
}

/// Computes the effective source colour to paint with standard source-over alpha
/// blending on top of `backdrop` so the visual result matches CSS Compositing L1
/// `mode`: `C_eff = (1 - ab) * Cs + ab * B(Cb, Cs)` with alpha `as`.
pub(super) fn blend_source_over_backdrop(mode: &str, src: Color32, backdrop: Color32) -> Color32 {
    if is_normal(mode) || src.a() == 0 || backdrop.a() == 0 {
        return src;
    }
    let [sr, sg, sb, sa] = src.to_srgba_unmultiplied();
    let [dr, dg, db, da] = backdrop.to_srgba_unmultiplied();
    let ab = f32::from(da) / 255.0;
    let cs = [
        f32::from(sr) / 255.0,
        f32::from(sg) / 255.0,
        f32::from(sb) / 255.0,
    ];
    let cb = [
        f32::from(dr) / 255.0,
        f32::from(dg) / 255.0,
        f32::from(db) / 255.0,
    ];
    let blended = blend_rgb_f32(mode, cs, cb);
    let mix = |i: usize| {
        let v = (1.0 - ab) * cs[i] + ab * blended[i];
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    Color32::from_rgba_unmultiplied(mix(0), mix(1), mix(2), sa)
}

/// Full CSS Compositing L1 Porter-Duff source-over composite of `src` over `dst`
/// with blend mode `mode`.
pub(super) fn composite_over(mode: &str, src: Color32, dst: Color32) -> Color32 {
    if src.a() == 0 {
        return dst;
    }
    if dst.a() == 0 {
        return src;
    }
    let [sr, sg, sb, sa] = src.to_srgba_unmultiplied();
    let [dr, dg, db, da] = dst.to_srgba_unmultiplied();
    let a_s = f32::from(sa) / 255.0;
    let a_b = f32::from(da) / 255.0;
    let a_r = a_s + a_b * (1.0 - a_s);
    if a_r <= 1e-6 {
        return Color32::TRANSPARENT;
    }
    let cs = [
        f32::from(sr) / 255.0,
        f32::from(sg) / 255.0,
        f32::from(sb) / 255.0,
    ];
    let cb = [
        f32::from(dr) / 255.0,
        f32::from(dg) / 255.0,
        f32::from(db) / 255.0,
    ];
    let b = if is_normal(mode) {
        cs
    } else {
        blend_rgb_f32(mode, cs, cb)
    };
    let ch = |i: usize| {
        let premul = (1.0 - a_b) * a_s * cs[i] + (1.0 - a_s) * a_b * cb[i] + a_s * a_b * b[i];
        ((premul / a_r).clamp(0.0, 1.0) * 255.0).round() as u8
    };
    Color32::from_rgba_unmultiplied(
        ch(0),
        ch(1),
        ch(2),
        (a_r.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// Applies `background-blend-mode` to every stop/colour in a `PageLayer`
/// against the known underlying `backdrop` colour.
pub(super) fn blend_page_layer(layer: &mut PageLayer, mode: &str, backdrop: Color32) {
    if is_normal(mode) || backdrop.a() == 0 {
        return;
    }
    let apply = |c: &mut Color32| {
        if *c != Color32::PLACEHOLDER {
            *c = blend_source_over_backdrop(mode, *c, backdrop);
        }
    };
    match layer {
        PageLayer::Color(c) => apply(c),
        PageLayer::Linear { stops, .. } | PageLayer::Radial { stops, .. } => {
            for c in stops {
                apply(c);
            }
        }
        PageLayer::Angled(g) => {
            for (_, c) in &mut g.stops {
                apply(c);
            }
            if let Some(lengths) = &mut g.lengths {
                for (_, c) in lengths {
                    apply(c);
                }
            }
        }
        PageLayer::Conic(c) => {
            for (_, col) in &mut c.stops {
                apply(col);
            }
        }
        PageLayer::Dot { color, .. } => apply(color),
        PageLayer::Url(_) => {}
    }
}

/// Representative average colour of a `PageLayer`, used to track the running
/// backdrop across stacked `background-image` layers with `background-blend-mode`.
pub(super) fn layer_representative_color(layer: &PageLayer) -> Option<Color32> {
    let avg = |stops: &[Color32]| -> Option<Color32> {
        if stops.is_empty() {
            return None;
        }
        let n = stops.len() as f32;
        let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for c in stops {
            let [cr, cg, cb, ca] = c.to_srgba_unmultiplied();
            r += f32::from(cr);
            g += f32::from(cg);
            b += f32::from(cb);
            a += f32::from(ca);
        }
        Some(Color32::from_rgba_unmultiplied(
            (r / n).round() as u8,
            (g / n).round() as u8,
            (b / n).round() as u8,
            (a / n).round() as u8,
        ))
    };
    match layer {
        PageLayer::Color(c) => Some(*c),
        PageLayer::Linear { stops, .. } | PageLayer::Radial { stops, .. } => avg(stops),
        PageLayer::Angled(g) => {
            let cols: Vec<Color32> = g.stops.iter().map(|(_, c)| *c).collect();
            avg(&cols)
        }
        PageLayer::Conic(c) => {
            let cols: Vec<Color32> = c.stops.iter().map(|(_, col)| *col).collect();
            avg(&cols)
        }
        PageLayer::Dot { color, .. } => Some(*color),
        PageLayer::Url(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_rgb(a: Color32, b: [u8; 3], tol: u8) {
        let [ar, ag, ab, _] = a.to_srgba_unmultiplied();
        assert!(
            ar.abs_diff(b[0]) <= tol && ag.abs_diff(b[1]) <= tol && ab.abs_diff(b[2]) <= tol,
            "got [{ar}, {ag}, {ab}], expected {b:?} (tol {tol})"
        );
    }

    #[test]
    fn separable_blend_modes_match_w3c_spec() {
        let fg = Color32::from_rgb(204, 102, 51); // [0.8, 0.4, 0.2]
        let bg = Color32::from_rgb(51, 153, 204); // [0.2, 0.6, 0.8]

        approx_rgb(blend_rgb("normal", fg, bg), [204, 102, 51], 1);
        approx_rgb(blend_rgb("multiply", fg, bg), [41, 61, 41], 1);
        approx_rgb(blend_rgb("screen", fg, bg), [214, 194, 214], 1);
        approx_rgb(blend_rgb("darken", fg, bg), [51, 102, 51], 1);
        approx_rgb(blend_rgb("lighten", fg, bg), [204, 153, 204], 1);
        approx_rgb(blend_rgb("difference", fg, bg), [153, 51, 153], 1);
        approx_rgb(blend_rgb("exclusion", fg, bg), [173, 133, 173], 1);

        // overlay: b <= 0.5 -> 2*b*s = 0.32 (82); b > 0.5 -> 1 - 2*(1-b)*(1-s)
        approx_rgb(blend_rgb("overlay", fg, bg), [82, 133, 173], 1);
        // hard-light: s <= 0.5 -> 2*b*s; s > 0.5 -> 1 - 2*(1-b)*(1-s)
        approx_rgb(blend_rgb("hard-light", fg, bg), [173, 122, 82], 1);
        // color-dodge: b / (1 - s): 0.2/0.2=1.0 (255), 0.6/0.6=1.0 (255), 0.8/0.8=1.0 (255)
        approx_rgb(blend_rgb("color-dodge", fg, bg), [255, 255, 255], 1);
        // color-burn: 1 - (1 - b) / s: 1 - 0.8/0.8=0, 1 - 0.4/0.4=0, 1 - 0.2/0.2=0
        approx_rgb(blend_rgb("color-burn", fg, bg), [0, 0, 0], 1);
        // soft-light must stay bounded and darken when s < 0.5, brighten when s > 0.5
        let sl = blend_rgb("soft-light", fg, bg).to_srgba_unmultiplied();
        assert!(sl[0] > 51, "s=0.8 > 0.5 must lighten r=51, got {}", sl[0]);
        assert!(sl[1] < 153, "s=0.4 < 0.5 must darken g=153, got {}", sl[1]);
        assert!(sl[2] < 204, "s=0.2 < 0.5 must darken b=204, got {}", sl[2]);
    }

    #[test]
    fn non_separable_hsl_blend_modes_preserve_target_luma_and_chroma() {
        let red = Color32::from_rgb(220, 40, 40);
        let gray = Color32::from_rgb(128, 128, 128);
        let teal = Color32::from_rgb(20, 180, 170);

        // `color` applies fg hue+sat onto bg luminance (gray -> stays mid-luma red).
        let colored = blend_rgb("color", red, gray);
        let [cr, cg, cb, _] = colored.to_srgba_unmultiplied();
        assert!(cr > cg && cr > cb, "color mode should carry red hue");
        let l_col = lum([
            f32::from(cr) / 255.0,
            f32::from(cg) / 255.0,
            f32::from(cb) / 255.0,
        ]);
        assert!((l_col - 128.0 / 255.0).abs() < 0.03);

        // `luminosity` keeps bg hue+sat (teal) with fg luminance.
        let lum_out = blend_rgb("luminosity", gray, teal);
        let [lr, lg, lb, _] = lum_out.to_srgba_unmultiplied();
        assert!(lg > lr && lb > lr, "luminosity must preserve bg teal hue");

        // `hue` onto desaturated gray keeps gray (zero saturation in bg).
        approx_rgb(blend_rgb("hue", red, gray), [128, 128, 128], 1);

        // `saturation` of gray (0 sat) onto teal removes chroma while keeping teal's luminance.
        let desat = blend_rgb("saturation", gray, teal);
        let [dr, dg, db, _] = desat.to_srgba_unmultiplied();
        assert_eq!(dr, dg);
        assert_eq!(dg, db);
    }

    #[test]
    fn parse_blend_modes_splits_comma_lists_and_strips_important() {
        let modes = parse_blend_modes("multiply, soft-light !important , Luminosity");
        assert_eq!(modes, vec!["multiply", "soft-light", "luminosity"]);
    }

    #[test]
    fn composite_over_blends_translucent_layers_accurately() {
        let src = Color32::from_rgba_unmultiplied(255, 0, 0, 128);
        let dst = Color32::from_rgb(0, 255, 0);
        // multiply(red, green) = black; at 50% alpha over green -> ~50% green.
        let out = composite_over("multiply", src, dst);
        approx_rgb(out, [0, 127, 0], 2);
        assert_eq!(out.a(), 255);
    }
}
