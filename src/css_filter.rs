//! CSS filter functions that recolour a picture (`sepia`, `hue-rotate`,
//! `brightness`, `contrast`, `saturate`, `grayscale`, `invert`), as a theme
//! writes them on `img` (the cotton candy family tints a profile picture
//! with `sepia(.95) hue-rotate(256deg)`). A browser runs each function as
//! one pass over the pixels, clamping in between; so does [`ColorFilter::apply`].
//! `blur()` is applied too, to the scaled copy, as a Gaussian of the given
//! radius (transparent outside the picture, as a browser blurs it).
//! `opacity()` is the box's opacity and `drop-shadow()` is a soft shadow
//! behind the box ([`drop_shadows`]), so they are left to their own handling.

use std::fmt::Write as _;

/// One colour function with its amount: percentages are already fractions,
/// angles are in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    Sepia(f32),
    Saturate(f32),
    HueRotate(f32),
    Invert(f32),
    /// A blur with this standard deviation, in the pixels of the picture
    /// it is applied to (CSS points until [`ColorFilter::at_scale`]).
    Blur(f32),
}

/// The colour functions of a `filter` value, in order, together with
/// pre-multiplied colour matrices so [`ColorFilter::apply_color`] performs zero
/// heap allocations per vertex/pixel.
#[derive(Clone, Debug)]
pub struct ColorFilter {
    steps: Vec<Step>,
    /// Pre-composed affine colour matrices (`[r0,g0,b0,d0, r1,g1,b1,d1, r2,g2,b2,d2]`)
    /// for all non-blur steps. Adjacent matrices are multiplied once at parse
    /// time whenever the preceding matrix maps `[0, 1]^3` into `[0, 1]^3` (so
    /// intermediate clamping is a no-op); clamping boundaries are preserved
    /// whenever a step can exceed `[0, 1]` (e.g. `brightness(2) contrast(.5)`).
    fused: Vec<[f32; 12]>,
}

impl PartialEq for ColorFilter {
    fn eq(&self, other: &Self) -> bool {
        self.steps == other.steps
    }
}

/// Byte offset of the closing `)` matching the opening `(` at `s[0]`,
/// supporting nested function calls such as `drop-shadow(0 0 4px rgb(0, 0, 0))`.
fn matching_paren(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether affine matrix `m` maps every point in `[0, 1]^3` inside `[0, 1]^3`,
/// meaning CSS's per-step clamping after `m` can never alter any channel.
fn maps_unit_cube_inside(m: &[f32; 12]) -> bool {
    for row in 0..3 {
        let base = row * 4;
        let (a, b, c, d) = (m[base], m[base + 1], m[base + 2], m[base + 3]);
        let lo = a.min(0.0) + b.min(0.0) + c.min(0.0) + d;
        let hi = a.max(0.0) + b.max(0.0) + c.max(0.0) + d;
        if lo < -1e-5 || hi > 1.0 + 1e-5 {
            return false;
        }
    }
    true
}

/// Compose `next(prev(c))` into a single 3x4 affine colour matrix.
fn compose_matrix(next: &[f32; 12], prev: &[f32; 12]) -> [f32; 12] {
    let mut out = [0.0f32; 12];
    for r in 0..3 {
        let nr = r * 4;
        let (n0, n1, n2, nd) = (next[nr], next[nr + 1], next[nr + 2], next[nr + 3]);
        for c in 0..4 {
            out[nr + c] = n0 * prev[c] + n1 * prev[4 + c] + n2 * prev[8 + c];
        }
        out[nr + 3] += nd;
    }
    out
}

fn fuse_color_steps(steps: &[Step]) -> Vec<[f32; 12]> {
    let mut fused: Vec<[f32; 12]> = Vec::new();
    for step in steps {
        if matches!(step, Step::Blur(_)) {
            continue;
        }
        let m = step.matrix();
        if let Some(prev) = fused.last_mut()
            && maps_unit_cube_inside(prev)
        {
            *prev = compose_matrix(&m, prev);
        } else {
            fused.push(m);
        }
    }
    fused
}

impl ColorFilter {
    fn from_steps(steps: Vec<Step>) -> Option<Self> {
        if steps.is_empty() {
            return None;
        }
        let fused = fuse_color_steps(&steps);
        Some(Self { steps, fused })
    }

    /// The colour functions and `blur()` in `value`, or `None` when it has
    /// none that change a pixel (`none`, `opacity(.5)`, `blur(0)`,
    /// `brightness(1)`).
    pub fn parse(value: &str) -> Option<Self> {
        let lower = value.to_ascii_lowercase();
        let mut steps = Vec::new();
        let mut rest = lower.trim();
        while let Some(open) = rest.find('(') {
            let name = rest[..open].trim();
            let Some(close) = matching_paren(&rest[open..]) else {
                break;
            };
            let arg = rest[open + 1..open + close].trim();
            rest = rest[open + close + 1..].trim_start();
            let step = match name {
                "brightness" => amount(arg).map(|a| Step::Brightness(a.max(0.0))),
                "contrast" => amount(arg).map(|a| Step::Contrast(a.max(0.0))),
                "grayscale" => amount(arg).map(|a| Step::Grayscale(a.clamp(0.0, 1.0))),
                "sepia" => amount(arg).map(|a| Step::Sepia(a.clamp(0.0, 1.0))),
                "saturate" => amount(arg).map(|a| Step::Saturate(a.max(0.0))),
                "invert" => amount(arg).map(|a| Step::Invert(a.clamp(0.0, 1.0))),
                "hue-rotate" => angle(arg).map(Step::HueRotate),
                "blur" => blur_length(arg).map(Step::Blur),
                _ => None,
            };
            // A function that changes nothing is dropped, so the picture is
            // left as it is (and not copied).
            if let Some(step) = step.filter(|s| !s.is_identity()) {
                steps.push(step);
            }
        }
        Self::from_steps(steps)
    }

    /// The filter as CSS again: it parses back to the same filter, and
    /// names a picture's filtered copy.
    pub fn css(&self) -> String {
        let mut out = String::new();
        for step in &self.steps {
            if !out.is_empty() {
                out.push(' ');
            }
            let _ = match *step {
                Step::Brightness(a) => write!(out, "brightness({a})"),
                Step::Contrast(a) => write!(out, "contrast({a})"),
                Step::Grayscale(a) => write!(out, "grayscale({a})"),
                Step::Sepia(a) => write!(out, "sepia({a})"),
                Step::Saturate(a) => write!(out, "saturate({a})"),
                Step::HueRotate(r) => write!(out, "hue-rotate({r}rad)"),
                Step::Invert(a) => write!(out, "invert({a})"),
                Step::Blur(a) => write!(out, "blur({a}px)"),
            };
        }
        out
    }

    /// The same filter for a picture drawn at `k` pixels per point: a blur
    /// is in the picture's own pixels from here on (to a tenth of one).
    pub fn at_scale(&self, k: f32) -> Option<Self> {
        let steps: Vec<Step> = self
            .steps
            .iter()
            .filter_map(|step| match *step {
                Step::Blur(r) => {
                    let r = (r * k * 10.0).round() / 10.0;
                    (r >= 0.3).then_some(Step::Blur(r))
                }
                other => Some(other),
            })
            .collect();
        Self::from_steps(steps)
    }

    /// What the colour functions make of one opaque colour (a blur leaves a
    /// flat colour as it is). Uses pre-multiplied matrices with zero heap
    /// allocation.
    pub fn apply_color(&self, rgb: [u8; 3]) -> [u8; 3] {
        if self.fused.is_empty() {
            return rgb;
        }
        let mut px = [rgb[0], rgb[1], rgb[2], 255];
        recolour(&mut px, &self.fused);
        [px[0], px[1], px[2]]
    }

    /// Whether the filter blurs.
    pub fn blurs(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Blur(_)))
    }

    /// The standard deviation of the filter's blur (the sum of their
    /// variances when it has several), in its units; `None` without one.
    pub fn blur_sigma(&self) -> Option<f32> {
        let variance: f32 = self
            .steps
            .iter()
            .filter_map(|s| match *s {
                Step::Blur(r) => Some(r * r),
                _ => None,
            })
            .sum();
        (variance > 0.0).then(|| variance.sqrt())
    }

    /// The colour functions in order, each as three rows of `[r, g, b,
    /// offset]` on colours from 0 to 1, clamped after each (the blur left
    /// out).
    pub fn color_rows(&self) -> Vec<[f32; 12]> {
        self.steps
            .iter()
            .filter(|s| !matches!(s, Step::Blur(_)))
            .map(Step::matrix)
            .collect()
    }

    /// Filters straight (not premultiplied) RGBA pixels of a `width` by
    /// `height` picture, function by function.
    pub fn apply(&self, rgba: &mut [u8], width: usize, height: usize) {
        let mut run: Vec<[f32; 12]> = Vec::new();
        for step in &self.steps {
            match *step {
                Step::Blur(sigma) => {
                    recolour(rgba, &run);
                    run.clear();
                    blur(rgba, width, height, sigma);
                }
                other => run.push(other.matrix()),
            }
        }
        recolour(rgba, &run);
    }
}

/// Runs colour matrices over straight RGBA pixels, clamping in between.
fn recolour(rgba: &mut [u8], matrices: &[[f32; 12]]) {
    if matrices.is_empty() {
        return;
    }
    for px in rgba.as_chunks_mut::<4>().0 {
        let mut c = [
            f32::from(px[0]) / 255.0,
            f32::from(px[1]) / 255.0,
            f32::from(px[2]) / 255.0,
        ];
        for m in matrices {
            c = [
                (m[0] * c[0] + m[1] * c[1] + m[2] * c[2] + m[3]).clamp(0.0, 1.0),
                (m[4] * c[0] + m[5] * c[1] + m[6] * c[2] + m[7]).clamp(0.0, 1.0),
                (m[8] * c[0] + m[9] * c[1] + m[10] * c[2] + m[11]).clamp(0.0, 1.0),
            ];
        }
        for (out, v) in px.iter_mut().zip(c) {
            *out = (v * 255.0).round() as u8;
        }
    }
}

/// A Gaussian blur of standard deviation `sigma` pixels (three box blurs,
/// as browsers do), on premultiplied colour with nothing beyond the edges:
/// a picture's border fades out as a blurred one does.
fn blur(rgba: &mut [u8], width: usize, height: usize, sigma: f32) {
    if sigma < 0.3 || width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return;
    }
    let mut buf: Vec<[f32; 4]> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .take(width * height)
        .map(|px| {
            let a = f32::from(px[3]) / 255.0;
            [
                f32::from(px[0]) / 255.0 * a,
                f32::from(px[1]) / 255.0 * a,
                f32::from(px[2]) / 255.0 * a,
                a,
            ]
        })
        .collect();
    // Box sizes whose three passes make the Gaussian.
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut lower = ideal.floor() as usize;
    if lower.is_multiple_of(2) {
        lower = lower.saturating_sub(1);
    }
    let lower = lower.max(1);
    let upper = lower + 2;
    let (l, ll) = (lower as f32, (lower * lower) as f32);
    let wide = ((12.0 * sigma * sigma - 3.0 * ll - 12.0 * l - 9.0) / (-4.0 * l - 4.0))
        .round()
        .clamp(0.0, 3.0) as usize;
    for pass in 0..3 {
        let size = if pass < wide { lower } else { upper };
        let radius = (size - 1) / 2;
        box_pass(&mut buf, width, height, radius, true);
        box_pass(&mut buf, width, height, radius, false);
    }
    for (px, c) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(buf) {
        let a = c[3].clamp(0.0, 1.0);
        for i in 0..3 {
            let v = if a > 1e-4 { c[i] / a } else { 0.0 };
            px[i] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        px[3] = (a * 255.0).round() as u8;
    }
}

/// One box blur of `radius` along rows or columns, zero beyond the edges.
fn box_pass(buf: &mut [[f32; 4]], width: usize, height: usize, radius: usize, rows: bool) {
    let (len, lines, step, line_step) = if rows {
        (width, height, 1, width)
    } else {
        (height, width, width, 1)
    };
    let size = (2 * radius + 1) as f32;
    let mut line = vec![[0.0f32; 4]; len];
    for l in 0..lines {
        let base = l * line_step;
        for (i, slot) in line.iter_mut().enumerate() {
            *slot = buf[base + i * step];
        }
        let mut sum = [0.0f32; 4];
        for v in line.iter().take(radius + 1) {
            for (s, c) in sum.iter_mut().zip(v) {
                *s += c;
            }
        }
        for i in 0..len {
            buf[base + i * step] = sum.map(|s| s / size);
            if let Some(add) = line.get(i + radius + 1) {
                for (s, c) in sum.iter_mut().zip(add) {
                    *s += c;
                }
            }
            if i >= radius {
                for (s, c) in sum.iter_mut().zip(&line[i - radius]) {
                    *s -= c;
                }
            }
        }
    }
}

/// The arguments of each `drop-shadow(...)` in a `filter` value, as a
/// `box-shadow` would write them (`0 0 .3em rgba(...)`): a soft shadow of
/// the picture's shape behind it.
pub fn drop_shadows(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = value;
    while let Some(at) = rest.to_ascii_lowercase().find("drop-shadow(") {
        let open = at + "drop-shadow(".len();
        let mut depth = 1;
        let mut end = None;
        for (i, c) in rest[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            break;
        };
        out.push(rest[open..end].trim());
        rest = &rest[end + 1..];
    }
    out
}

impl Step {
    fn is_identity(&self) -> bool {
        match *self {
            Step::Brightness(a) | Step::Contrast(a) | Step::Saturate(a) => (a - 1.0).abs() < 1e-4,
            Step::Grayscale(a) | Step::Sepia(a) | Step::Invert(a) => a < 1e-4,
            Step::HueRotate(r) => r.rem_euclid(std::f32::consts::TAU) < 1e-4,
            Step::Blur(r) => r < 0.05,
        }
    }

    /// The step as three rows of `[r, g, b, offset]`, the matrices of the
    /// Filter Effects specification.
    fn matrix(&self) -> [f32; 12] {
        match *self {
            Step::Blur(_) => [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            Step::Brightness(b) => [b, 0.0, 0.0, 0.0, 0.0, b, 0.0, 0.0, 0.0, 0.0, b, 0.0],
            Step::Contrast(c) => {
                let o = -0.5 * c + 0.5;
                [c, 0.0, 0.0, o, 0.0, c, 0.0, o, 0.0, 0.0, c, o]
            }
            Step::Invert(a) => {
                let (s, o) = (1.0 - 2.0 * a, a);
                [s, 0.0, 0.0, o, 0.0, s, 0.0, o, 0.0, 0.0, s, o]
            }
            Step::Grayscale(a) => {
                let k = 1.0 - a;
                [
                    0.2126 + 0.7874 * k,
                    0.7152 - 0.7152 * k,
                    0.0722 - 0.0722 * k,
                    0.0,
                    0.2126 - 0.2126 * k,
                    0.7152 + 0.2848 * k,
                    0.0722 - 0.0722 * k,
                    0.0,
                    0.2126 - 0.2126 * k,
                    0.7152 - 0.7152 * k,
                    0.0722 + 0.9278 * k,
                    0.0,
                ]
            }
            Step::Sepia(a) => {
                let k = 1.0 - a;
                [
                    0.393 + 0.607 * k,
                    0.769 - 0.769 * k,
                    0.189 - 0.189 * k,
                    0.0,
                    0.349 - 0.349 * k,
                    0.686 + 0.314 * k,
                    0.168 - 0.168 * k,
                    0.0,
                    0.272 - 0.272 * k,
                    0.534 - 0.534 * k,
                    0.131 + 0.869 * k,
                    0.0,
                ]
            }
            Step::Saturate(s) => [
                0.213 + 0.787 * s,
                0.715 - 0.715 * s,
                0.072 - 0.072 * s,
                0.0,
                0.213 - 0.213 * s,
                0.715 + 0.285 * s,
                0.072 - 0.072 * s,
                0.0,
                0.213 - 0.213 * s,
                0.715 - 0.715 * s,
                0.072 + 0.928 * s,
                0.0,
            ],
            Step::HueRotate(r) => {
                let (s, c) = r.sin_cos();
                [
                    0.213 + c * 0.787 - s * 0.213,
                    0.715 - c * 0.715 - s * 0.715,
                    0.072 - c * 0.072 + s * 0.928,
                    0.0,
                    0.213 - c * 0.213 + s * 0.143,
                    0.715 + c * 0.285 + s * 0.140,
                    0.072 - c * 0.072 - s * 0.283,
                    0.0,
                    0.213 - c * 0.213 - s * 0.787,
                    0.715 - c * 0.715 + s * 0.715,
                    0.072 + c * 0.928 + s * 0.072,
                    0.0,
                ]
            }
        }
    }
}

/// A number or a percentage as a fraction (`.5`, `50%`). Per CSS Filter
/// Effects Level 1, an empty argument defaults to `1.0` (`100%`).
fn amount(arg: &str) -> Option<f32> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return Some(1.0);
    }
    let n = match trimmed.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
        None => trimmed.parse::<f32>().ok()?,
    };
    n.is_finite().then_some(n)
}

/// Normalizes empty CSS filter function calls to their CSS Filter Effects
/// Level 1 default arguments (`brightness()` -> `brightness(1)`,
/// `blur()` -> `blur(0px)`, `hue-rotate()` -> `hue-rotate(0deg)`, etc.).
pub fn normalize_empty_functions(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(open) = rest.find('(') {
        let Some(close) = matching_paren(&rest[open..]) else {
            out.push_str(rest);
            return out;
        };
        let prefix = &rest[..open];
        let arg = &rest[open + 1..open + close];
        let tail = &rest[open + close + 1..];
        let name_start = prefix
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .map_or(0, |i| i + 1);
        let name = &prefix[name_start..];
        if arg.trim().is_empty() {
            let default_arg = match name.to_ascii_lowercase().as_str() {
                "brightness" | "contrast" | "saturate" | "opacity" | "sepia" | "grayscale"
                | "invert" => Some("1"),
                "blur" => Some("0px"),
                "hue-rotate" => Some("0deg"),
                _ => None,
            };
            if let Some(def) = default_arg {
                out.push_str(&prefix[..name_start]);
                out.push_str(&name.to_ascii_lowercase());
                out.push('(');
                out.push_str(def);
                out.push(')');
                rest = tail;
                continue;
            }
        }
        out.push_str(&rest[..open + close + 1]);
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// A blur radius in points: `4px`, `.2em` and `1rem` (TIDAL's text and
/// its root font are both 14 points, measured in TIDAL 2.46.0), or a bare
/// `0`. Per CSS Filter Effects Level 1, an empty argument defaults to `0px`.
fn blur_length(arg: &str) -> Option<f32> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    let number = |suffix: &str| trimmed.strip_suffix(suffix)?.trim().parse::<f32>().ok();
    let r = number("px")
        .or_else(|| number("rem").map(|v| v * 14.0))
        .or_else(|| number("em").map(|v| v * 14.0))
        .or_else(|| trimmed.parse::<f32>().ok().filter(|v| *v == 0.0))?;
    (r.is_finite() && r >= 0.0).then_some(r)
}

/// An angle in radians (`256deg`, `.5turn`, `1rad`, `100grad`; a bare `0`).
/// Per CSS Filter Effects Level 1, an empty argument defaults to `0deg`.
fn angle(arg: &str) -> Option<f32> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    let number = |suffix: &str| trimmed.strip_suffix(suffix)?.trim().parse::<f32>().ok();
    let r = if let Some(v) = number("deg") {
        v.to_radians()
    } else if let Some(v) = number("grad") {
        v * std::f32::consts::PI / 200.0
    } else if let Some(v) = number("rad") {
        v
    } else if let Some(v) = number("turn") {
        v * std::f32::consts::TAU
    } else {
        trimmed.parse::<f32>().ok().filter(|v| *v == 0.0)?
    };
    r.is_finite().then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(css: &str, px: [u8; 3]) -> [u8; 3] {
        let mut data = [px[0], px[1], px[2], 255];
        ColorFilter::parse(css)
            .expect("a colour filter")
            .apply(&mut data, 1, 1);
        [data[0], data[1], data[2]]
    }

    #[test]
    fn filters_that_change_no_pixel_are_none() {
        for css in [
            "none",
            "opacity(50%)",
            "blur(0)",
            "blur(0px)",
            "brightness(1)",
            "grayscale(0%) opacity(50%)",
            "hue-rotate(0deg)",
            "hue-rotate(360deg)",
            "",
        ] {
            assert_eq!(ColorFilter::parse(css), None, "{css}");
        }
    }

    #[test]
    fn grayscale_and_invert_follow_the_specification() {
        // Full grayscale of pure red is its luma, 0.2126.
        assert_eq!(run("grayscale(1)", [255, 0, 0]), [54, 54, 54]);
        assert_eq!(run("invert(100%)", [10, 200, 255]), [245, 55, 0]);
        // Half way keeps half of the colour.
        let half = run("grayscale(.5)", [255, 0, 0]);
        assert!(half[0] > half[1] && half[1] > 0, "{half:?}");
    }

    #[test]
    fn brightness_contrast_and_saturate_clamp_between_functions() {
        assert_eq!(run("brightness(.5)", [200, 100, 50]), [100, 50, 25]);
        // brightness(2) clips white at 1 before contrast(.5) reads it.
        assert_eq!(
            run("brightness(2) contrast(.5)", [200, 0, 0]),
            [191, 64, 64]
        );
        // saturate(0) is the grayscale of the luma weights.
        let gray = run("saturate(0)", [255, 0, 0]);
        assert_eq!(gray[0], gray[1]);
        assert_eq!(gray[1], gray[2]);
    }

    #[test]
    fn sepia_and_hue_rotate_recolour() {
        let sepia = run("sepia(1)", [128, 128, 128]);
        assert!(sepia[0] > sepia[1] && sepia[1] > sepia[2], "{sepia:?}");
        // A half turn moves red to a cyan-ish colour.
        let turned = run("hue-rotate(180deg)", [255, 0, 0]);
        assert!(turned[0] < turned[2], "{turned:?}");
        // The turn and degree units agree.
        assert_eq!(run("hue-rotate(.5turn)", [255, 0, 0]), turned);
    }

    #[test]
    fn the_css_form_parses_back_to_the_same_filter() {
        let filter = ColorFilter::parse(
            "sepia(.95) hue-rotate(256deg) contrast(.9) brightness(1) saturate(2.4) opacity(.8)",
        )
        .expect("a filter");
        // Functions that change nothing or are not recolouring are not kept.
        assert_eq!(filter.css().matches('(').count(), 4);
        assert_eq!(ColorFilter::parse(&filter.css()), Some(filter));
    }

    #[test]
    fn a_blur_softens_an_edge_and_fades_the_border() {
        // Left half black, right half white, 16 by 4, fully opaque.
        let (w, h) = (16usize, 4usize);
        let mut data = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let v = if x < w / 2 { 0 } else { 255 };
                data.extend([v, v, v, 255]);
            }
        }
        let filter = ColorFilter::parse("blur(2px)").expect("a blur is a filter");
        filter.apply(&mut data, w, h);
        let px = |x: usize, y: usize| data[(y * w + x) * 4];
        assert!(
            px(7, 2) > 20 && px(7, 2) < 140,
            "the edge is soft: {}",
            px(7, 2)
        );
        assert!(px(8, 2) > 110 && px(8, 2) < 235, "{}", px(8, 2));
        assert!(
            px(0, 2) < 20 && px(15, 2) > 200,
            "far from the edge it holds"
        );
        let alpha = |x: usize, y: usize| data[(y * w + x) * 4 + 3];
        assert!(
            alpha(0, 0) < 255,
            "the corner fades into nothing: {}",
            alpha(0, 0)
        );
        assert_eq!(
            ColorFilter::parse("blur(4px)").expect("filter").css(),
            "blur(4px)"
        );
    }

    #[test]
    fn a_blur_is_in_points_until_the_picture_is_drawn_at_a_scale() {
        let filter = ColorFilter::parse("sepia(1) blur(.5em)").expect("filter");
        assert!(filter.blurs());
        // .5em of 14 points = 7 points; at 2 pixels per point 14 pixels.
        assert_eq!(
            filter.at_scale(2.0).expect("filter").css(),
            "sepia(1) blur(14px)"
        );
        // Too small to see at this scale: dropped, the colour stays.
        assert_eq!(filter.at_scale(0.01).expect("filter").css(), "sepia(1)");
        // Nothing left of a lone small blur.
        let lone = ColorFilter::parse("blur(1px)").expect("filter");
        assert_eq!(lone.at_scale(0.01), None);
        assert!(!ColorFilter::parse("sepia(1)").expect("filter").blurs());
    }

    #[test]
    fn drop_shadows_are_found_with_their_arguments() {
        assert_eq!(
            drop_shadows(
                "sepia(1) drop-shadow(0px 0px .3em rgba(183, 178, 255, .4)) blur(2px) DROP-SHADOW(0 2px 4px #000)"
            ),
            vec!["0px 0px .3em rgba(183, 178, 255, .4)", "0 2px 4px #000"]
        );
        assert!(drop_shadows("blur(2px)").is_empty());
        assert!(drop_shadows("drop-shadow(0 0 4px red").is_empty());
    }

    #[test]
    fn nested_parens_in_drop_shadow_do_not_swallow_following_functions() {
        let css = "drop-shadow(0px 0px .4em rgb(255, 128, 64)) brightness(1.1)";
        let parsed = ColorFilter::parse(css).expect("brightness after nested drop-shadow");
        assert_eq!(parsed.css(), "brightness(1.1)");
        assert_eq!(drop_shadows(css), vec!["0px 0px .4em rgb(255, 128, 64)"]);
        // Empty argument defaults to 1.0 per CSS Filter Effects L1.
        assert_eq!(
            ColorFilter::parse("invert()")
                .expect("invert() defaults to 1")
                .apply_color([10, 200, 255]),
            [245, 55, 0]
        );
        assert_eq!(
            ColorFilter::parse("grayscale()")
                .expect("grayscale() defaults to 1")
                .apply_color([255, 0, 0]),
            [54, 54, 54]
        );
        assert_eq!(ColorFilter::parse("brightness()"), None);
        // Fused pre-multiplied matrix matches exact sequential clamping semantics.
        let clamp_case = ColorFilter::parse("brightness(2) contrast(.5)").expect("filter");
        assert_eq!(clamp_case.apply_color([200, 0, 0]), [191, 64, 64]);
        let unit_chain =
            ColorFilter::parse("brightness(0.8) grayscale(0.5) invert(1)").expect("filter");
        assert_eq!(
            unit_chain.fused.len(),
            1,
            "unit-cube chain pre-multiplies into 1 matrix"
        );
        assert_eq!(
            unit_chain.apply_color([100, 150, 200]),
            run("brightness(0.8) grayscale(0.5) invert(1)", [100, 150, 200])
        );
    }

    #[test]
    fn empty_filter_functions_normalize_and_parse_to_spec_defaults() {
        assert_eq!(
            normalize_empty_functions(
                "brightness() contrast( ) saturate() opacity() sepia() grayscale() invert() blur() hue-rotate()"
            ),
            "brightness(1) contrast(1) saturate(1) opacity(1) sepia(1) grayscale(1) invert(1) blur(0px) hue-rotate(0deg)"
        );
        // Existing non-empty args and drop-shadow are left intact.
        assert_eq!(
            normalize_empty_functions("blur(4px) BRIGHTNESS() drop-shadow(0 0 2px rgb(0, 0, 0))"),
            "blur(4px) brightness(1) drop-shadow(0 0 2px rgb(0, 0, 0))"
        );
        // Identity empty functions parse to None.
        for css in [
            "brightness()",
            "contrast()",
            "saturate()",
            "opacity()",
            "blur()",
            "hue-rotate()",
            "blur( ) hue-rotate( )",
        ] {
            assert_eq!(ColorFilter::parse(css), None, "{css}");
        }
        // Non-identity empty functions default to 1.0.
        assert_eq!(
            ColorFilter::parse("sepia()"),
            ColorFilter::parse("sepia(1)")
        );
        assert_eq!(
            ColorFilter::parse("grayscale()"),
            ColorFilter::parse("grayscale(1)")
        );
        assert_eq!(
            ColorFilter::parse("invert()"),
            ColorFilter::parse("invert(1)")
        );
        // Empty blur() and hue-rotate() parse cleanly in a chain without breaking later steps.
        assert_eq!(
            ColorFilter::parse("blur() hue-rotate() contrast(0.5)"),
            ColorFilter::parse("contrast(0.5)")
        );
    }
}
