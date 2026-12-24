//! Analytical GPU rounded-box `box-shadow` renderer (inset and outer) with a
//! smooth continuous per-vertex-alpha CPU mesh fallback when OpenGL 3 / GLES 3
//! is unavailable (headless tests and non-glow backends).
//!
//! Renders any CSS `box-shadow` layer in a single quad draw call by evaluating
//! the 2D separable Gaussian integral over the rounded shadow box using an
//! accurate Abramowitz & Stegun `erf` approximation:
//! - Arbitrary blur radius (including > 160 px glows such as `22em = 308px`)
//! - Exact signed `offset-x`, `offset-y`, and `spread`
//! - Exact per-corner rounded radii with CSS proportional clamping and spread
//!   adjustment, and zero banding or corner creases on sharp 0 px corners
//! - Premultiplied alpha blending matching `egui_glow` and `backdrop.rs`

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use egui::{CornerRadius, Mesh, Pos2, Rect, Shape, pos2, vec2};

use super::theme_layout::BoxShadowLayer;

/// Whether the analytical GPU shadow shader can run (OpenGL 3 or GLES 3,
/// mirroring `backdrop::available()`).
pub fn available() -> bool {
    super::backdrop::available()
}

/// Bounding rectangle of an outer shadow layer in logical points.
pub fn outer_bounds(rect: Rect, layer: &BoxShadowLayer) -> Rect {
    let blur_pad = if layer.blur > 0.0 {
        (layer.blur * 1.5).ceil() + 2.0
    } else {
        2.0
    };
    let spread_pad = layer.spread.max(0.0);
    let pad = blur_pad + spread_pad;
    let shifted = rect.translate(vec2(layer.offset_x, layer.offset_y));
    shifted.expand(pad)
}

/// Paint an inset `box-shadow` layer inside `rect` with `corners` at `opacity`.
/// Uses the single-quad analytical GPU shader when GL3/GLES3 is available and
/// falls back to a smooth continuous per-vertex-alpha `Mesh` otherwise.
pub fn inset_shape(
    rect: Rect,
    corners: CornerRadius,
    layer: &BoxShadowLayer,
    opacity: f32,
) -> Option<Shape> {
    let opacity = opacity.clamp(0.0, 1.0);
    if !rect.is_positive() || layer.color.a() == 0 || opacity <= 0.0 {
        return None;
    }
    if layer.blur <= 0.0
        && layer.spread <= 0.0
        && layer.offset_x.abs() < 1e-3
        && layer.offset_y.abs() < 1e-3
    {
        return None;
    }
    if available() {
        return Some(gpu_callback_shape(
            rect, rect, corners, *layer, true, opacity,
        ));
    }
    inset_cpu_shape(rect, corners, layer, opacity)
}

/// Paint all outer `box-shadow` layers (in CSS back-to-front order) around
/// `rect` with `corners` at `opacity`.
pub fn paint_outer_shadows(
    painter: &egui::Painter,
    rect: Rect,
    corners: CornerRadius,
    layers: &[BoxShadowLayer],
    opacity: f32,
) {
    for layer in layers.iter().rev() {
        if !layer.inset
            && let Some(shape) = outer_shape(rect, corners, layer, opacity)
        {
            painter.add(shape);
        }
    }
}

/// Paint all inset `box-shadow` layers (in CSS back-to-front order) inside
/// `rect` with `corners` at `opacity`.
pub fn paint_inset_shadows(
    painter: &egui::Painter,
    rect: Rect,
    corners: CornerRadius,
    layers: &[BoxShadowLayer],
    opacity: f32,
) {
    for layer in layers.iter().rev() {
        if layer.inset
            && let Some(shape) = inset_shape(rect, corners, layer, opacity)
        {
            painter.add(shape);
        }
    }
}

/// Paint an outer `box-shadow` layer around `rect` with `corners` at `opacity`.
/// Uses the single-quad analytical GPU shader when GL3/GLES3 is available and
/// falls back to a smooth continuous per-vertex-alpha `Mesh` otherwise.
pub fn outer_shape(
    rect: Rect,
    corners: CornerRadius,
    layer: &BoxShadowLayer,
    opacity: f32,
) -> Option<Shape> {
    let opacity = opacity.clamp(0.0, 1.0);
    if !rect.is_positive() || layer.color.a() == 0 || opacity <= 0.0 {
        return None;
    }
    if layer.blur <= 0.0
        && layer.spread <= 0.0
        && layer.offset_x.abs() < 1e-3
        && layer.offset_y.abs() < 1e-3
    {
        return None;
    }
    if available() {
        let cb_rect = outer_bounds(rect, layer);
        if !cb_rect.is_positive() {
            return None;
        }
        return Some(gpu_callback_shape(
            rect, cb_rect, corners, *layer, false, opacity,
        ));
    }
    outer_cpu_shape(rect, corners, layer, opacity)
}

fn gpu_callback_shape(
    orig_box: Rect,
    orig_cb: Rect,
    corners: CornerRadius,
    layer: BoxShadowLayer,
    inset: bool,
    opacity: f32,
) -> Shape {
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        // SAFETY: callback runs inside egui_glow's paint pass with its GL
        // context current; egui_glow restores program, blend, scissor, and
        // viewport afterwards, and we unbind our VAO before returning.
        unsafe {
            draw(
                &info,
                painter.gl(),
                orig_box,
                orig_cb,
                corners,
                &layer,
                inset,
                opacity,
            );
        }
    });
    Shape::Callback(egui::PaintCallback {
        rect: orig_cb,
        callback: Arc::new(callback),
    })
}

/// GLSL version header matching `backdrop.rs`.
fn shader_header(gl: &glow::Context) -> Option<&'static str> {
    let v = gl.version();
    if v.is_embedded {
        (v.major >= 3).then_some("#version 300 es\nprecision highp float;\nprecision highp int;\n")
    } else if v.major > 3 || (v.major == 3 && v.minor >= 3) {
        Some("#version 330 core\n")
    } else {
        (v.major == 3).then_some("#version 130\n")
    }
}

const QUAD_VS: &str = r"
uniform vec4 u_quad;
void main() {
    vec2 c = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
    gl_Position = vec4(mix(u_quad.xy, u_quad.zw, c), 0.0, 1.0);
}
";

const SHADOW_FS: &str = r"
uniform vec4 u_box;
uniform vec4 u_radii;
uniform vec2 u_offset;
uniform float u_sigma;
uniform float u_spread;
uniform vec4 u_color;
uniform int u_inset;
out vec4 o_color;

float erf_approx(float x) {
    float s = sign(x);
    float a = abs(x);
    float t = 1.0 / (1.0 + 0.3275911 * a);
    float y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * exp(-a * a);
    return s * y;
}

float gauss_interval(float lo, float hi, float p, float inv_s2) {
    if (hi <= lo) return 0.0;
    return 0.5 * (erf_approx((hi - p) * inv_s2) - erf_approx((lo - p) * inv_s2));
}

vec4 clamp_radii(vec4 rad, vec2 h) {
    rad = max(rad, vec4(0.0));
    float f = 1.0;
    float top = rad.w + rad.z;
    float bot = rad.x + rad.y;
    float lft = rad.w + rad.x;
    float rgt = rad.z + rad.y;
    if (top > 0.0) f = min(f, (2.0 * h.x) / top);
    if (bot > 0.0) f = min(f, (2.0 * h.x) / bot);
    if (lft > 0.0) f = min(f, (2.0 * h.y) / lft);
    if (rgt > 0.0) f = min(f, (2.0 * h.y) / rgt);
    return rad * f;
}

float adjust_radius(float r, float delta) {
    if (r <= 0.0) return 0.0;
    if (delta >= 0.0) {
        if (r >= delta) return r + delta;
        float t = r / delta - 1.0;
        return r + delta * (1.0 + t * t * t);
    } else {
        float a = -delta;
        if (r >= a) return r - a;
        float t = r / a - 1.0;
        return max(0.0, r - a * (1.0 + t * t * t));
    }
}

vec4 adjust_radii(vec4 rad, float delta) {
    return vec4(
        adjust_radius(rad.x, delta),
        adjust_radius(rad.y, delta),
        adjust_radius(rad.z, delta),
        adjust_radius(rad.w, delta)
    );
}

float sd_rounded_box(vec2 p, vec2 h, vec4 rad) {
    float r = p.x < 0.0
        ? (p.y < 0.0 ? rad.x : rad.w)
        : (p.y < 0.0 ? rad.y : rad.z);
    r = min(r, min(h.x, h.y));
    vec2 k = abs(p) - h + vec2(r);
    return length(max(k, vec2(0.0))) + min(max(k.x, k.y), 0.0) - r;
}

vec2 x_bounds_at_y(float y, vec2 h, vec4 rad) {
    float xmin = -h.x;
    float xmax = h.x;
    float y_sw = -h.y + rad.x;
    float y_nw = h.y - rad.w;
    if (y < y_sw && rad.x > 0.0) {
        float dy = y_sw - y;
        xmin = -h.x + rad.x - sqrt(max(0.0, rad.x * rad.x - dy * dy));
    } else if (y > y_nw && rad.w > 0.0) {
        float dy = y - y_nw;
        xmin = -h.x + rad.w - sqrt(max(0.0, rad.w * rad.w - dy * dy));
    }
    float y_se = -h.y + rad.y;
    float y_ne = h.y - rad.z;
    if (y < y_se && rad.y > 0.0) {
        float dy = y_se - y;
        xmax = h.x - rad.y + sqrt(max(0.0, rad.y * rad.y - dy * dy));
    } else if (y > y_ne && rad.z > 0.0) {
        float dy = y - y_ne;
        xmax = h.x - rad.z + sqrt(max(0.0, rad.z * rad.z - dy * dy));
    }
    return vec2(xmin, xmax);
}

float rounded_box_gauss(vec2 q, vec2 h, vec4 rad, float sigma) {
    if (h.x <= 0.0 || h.y <= 0.0) return 0.0;
    rad = clamp_radii(rad, h);
    if (sigma < 0.5) {
        return clamp(0.5 - sd_rounded_box(q, h, rad), 0.0, 1.0);
    }
    float inv_s2 = 0.7071067811865475 / sigma;
    float y_bot = -h.y + max(rad.x, rad.y);
    float y_top = h.y - max(rad.w, rad.z);
    float total = 0.0;
    float support = 3.5 * sigma;
    if (y_top >= y_bot) {
        // Straight middle band: exact closed-form 2D separable Gaussian integral.
        total += gauss_interval(-h.x, h.x, q.x, inv_s2) * gauss_interval(y_bot, y_top, q.y, inv_s2);
        // Bottom curved cap.
        float b_lo = max(-h.y, q.y - support);
        float b_hi = min(y_bot, q.y + support);
        if (b_hi > b_lo) {
            float band_h = (b_hi - b_lo) * 0.125;
            for (int i = 0; i < 8; i++) {
                float ya = b_lo + float(i) * band_h;
                float yb = ya + band_h;
                float ym = 0.5 * (ya + yb);
                vec2 xb = x_bounds_at_y(ym, h, rad);
                total += gauss_interval(xb.x, xb.y, q.x, inv_s2) * gauss_interval(ya, yb, q.y, inv_s2);
            }
        }
        // Top curved cap.
        float t_lo = max(y_top, q.y - support);
        float t_hi = min(h.y, q.y + support);
        if (t_hi > t_lo) {
            float band_h = (t_hi - t_lo) * 0.125;
            for (int i = 0; i < 8; i++) {
                float ya = t_lo + float(i) * band_h;
                float yb = ya + band_h;
                float ym = 0.5 * (ya + yb);
                vec2 xb = x_bounds_at_y(ym, h, rad);
                total += gauss_interval(xb.x, xb.y, q.x, inv_s2) * gauss_interval(ya, yb, q.y, inv_s2);
            }
        }
    } else {
        // Capsule / circle where top and bottom corner arcs touch.
        float c_lo = max(-h.y, q.y - support);
        float c_hi = min(h.y, q.y + support);
        if (c_hi > c_lo) {
            float band_h = (c_hi - c_lo) * 0.0625;
            for (int i = 0; i < 16; i++) {
                float ya = c_lo + float(i) * band_h;
                float yb = ya + band_h;
                float ym = 0.5 * (ya + yb);
                vec2 xb = x_bounds_at_y(ym, h, rad);
                total += gauss_interval(xb.x, xb.y, q.x, inv_s2) * gauss_interval(ya, yb, q.y, inv_s2);
            }
        }
    }
    return clamp(total, 0.0, 1.0);
}

void main() {
    vec2 half_size = u_box.zw * 0.5;
    vec2 p = gl_FragCoord.xy - (u_box.xy + half_size);
    vec4 box_radii = clamp_radii(u_radii, half_size);
    float box_mask = clamp(0.5 - sd_rounded_box(p, half_size, box_radii), 0.0, 1.0);
    float coverage;
    if (u_inset != 0) {
        if (box_mask <= 0.0) {
            discard;
        }
        vec2 hole_half = half_size - vec2(u_spread);
        if (hole_half.x <= 0.0 || hole_half.y <= 0.0) {
            coverage = box_mask;
        } else {
            vec4 hole_radii = adjust_radii(box_radii, -u_spread);
            float inside = rounded_box_gauss(p - u_offset, hole_half, hole_radii, u_sigma);
            coverage = (1.0 - inside) * box_mask;
        }
    } else {
        float outer_mask = 1.0 - box_mask;
        if (outer_mask <= 0.0) {
            discard;
        }
        vec2 cast_half = half_size + vec2(u_spread);
        if (cast_half.x <= 0.0 || cast_half.y <= 0.0) {
            discard;
        }
        vec4 cast_radii = adjust_radii(box_radii, u_spread);
        coverage = rounded_box_gauss(p - u_offset, cast_half, cast_radii, u_sigma) * outer_mask;
    }
    float alpha = clamp(coverage * u_color.a, 0.0, 1.0);
    if (alpha <= 0.0005) {
        discard;
    }
    o_color = vec4(u_color.rgb * alpha, alpha);
}
";

struct Gpu {
    program: glow::Program,
    vao: glow::VertexArray,
    u_quad: Option<glow::UniformLocation>,
    u_box: Option<glow::UniformLocation>,
    u_radii: Option<glow::UniformLocation>,
    u_offset: Option<glow::UniformLocation>,
    u_sigma: Option<glow::UniformLocation>,
    u_spread: Option<glow::UniformLocation>,
    u_color: Option<glow::UniformLocation>,
    u_inset: Option<glow::UniformLocation>,
}

struct ContextCache<C, V> {
    entries: Vec<(Weak<C>, V)>,
}

impl<C, V> ContextCache<C, V> {
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    fn prune(&mut self) {
        self.entries.retain(|(w, _)| w.upgrade().is_some());
    }

    fn get_or_insert_with(&mut self, ctx: &Arc<C>, init: impl FnOnce() -> V) -> &mut V {
        // Hot path: single live GL context skips Weak::upgrade + retain and
        // Arc::downgrade atomic RMW on every box-shadow draw callback.
        if self.entries.len() == 1
            && self.entries[0].0.strong_count() > 0
            && std::ptr::eq(self.entries[0].0.as_ptr(), Arc::as_ptr(ctx))
        {
            return &mut self.entries[0].1;
        }
        self.prune();
        let weak = Arc::downgrade(ctx);
        if let Some(pos) = self.entries.iter().position(|(w, _)| w.ptr_eq(&weak)) {
            return &mut self.entries[pos].1;
        }
        self.entries.push((weak, init()));
        &mut self.entries.last_mut().expect("pushed entry").1
    }
}

thread_local! {
    static GPU: RefCell<ContextCache<glow::Context, Option<Gpu>>> =
        const { RefCell::new(ContextCache::new()) };
}

unsafe fn compile_program(gl: &glow::Context, header: &str) -> Option<glow::Program> {
    unsafe {
        let program = gl.create_program().ok()?;
        let mut shaders = Vec::new();
        for (kind, src) in [
            (glow::VERTEX_SHADER, QUAD_VS),
            (glow::FRAGMENT_SHADER, SHADOW_FS),
        ] {
            let shader = gl.create_shader(kind).ok()?;
            gl.shader_source(shader, &format!("{header}{src}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                log::warn!("shadow shader: {}", gl.get_shader_info_log(shader));
                gl.delete_shader(shader);
                for prev in shaders {
                    gl.detach_shader(program, prev);
                    gl.delete_shader(prev);
                }
                gl.delete_program(program);
                return None;
            }
            gl.attach_shader(program, shader);
            shaders.push(shader);
        }
        gl.link_program(program);
        for shader in shaders {
            gl.detach_shader(program, shader);
            gl.delete_shader(shader);
        }
        if !gl.get_program_link_status(program) {
            log::warn!("shadow program: {}", gl.get_program_info_log(program));
            gl.delete_program(program);
            return None;
        }
        Some(program)
    }
}

impl Gpu {
    unsafe fn new(gl: &glow::Context) -> Option<Self> {
        let header = shader_header(gl)?;
        unsafe {
            let program = compile_program(gl, header)?;
            let vao = gl.create_vertex_array().ok()?;
            let u = |name: &str| gl.get_uniform_location(program, name);
            Some(Self {
                program,
                vao,
                u_quad: u("u_quad"),
                u_box: u("u_box"),
                u_radii: u("u_radii"),
                u_offset: u("u_offset"),
                u_sigma: u("u_sigma"),
                u_spread: u("u_spread"),
                u_color: u("u_color"),
                u_inset: u("u_inset"),
            })
        }
    }
}

#[expect(clippy::too_many_arguments)]
unsafe fn draw(
    info: &egui::PaintCallbackInfo,
    gl: &Arc<glow::Context>,
    orig_box: Rect,
    orig_cb: Rect,
    corners: CornerRadius,
    layer: &BoxShadowLayer,
    inset: bool,
    opacity: f32,
) {
    let ppp = info.pixels_per_point;
    let [screen_w, screen_h] = info.screen_size_px.map(|v| v as i32);
    if screen_w <= 0 || screen_h <= 0 {
        return;
    }
    let clip = info.clip_rect_in_pixels();
    if clip.width_px <= 0 || clip.height_px <= 0 {
        return;
    }
    let scale_x = if orig_cb.width() > 1e-4 {
        info.viewport.width() / orig_cb.width()
    } else {
        1.0
    };
    let scale_y = if orig_cb.height() > 1e-4 {
        info.viewport.height() / orig_cb.height()
    } else {
        1.0
    };
    let scale = 0.5 * (scale_x + scale_y);
    let box_rect = if inset {
        info.viewport
    } else {
        Rect::from_min_max(
            pos2(
                info.viewport.min.x + (orig_box.min.x - orig_cb.min.x) * scale_x,
                info.viewport.min.y + (orig_box.min.y - orig_cb.min.y) * scale_y,
            ),
            pos2(
                info.viewport.min.x + (orig_box.max.x - orig_cb.min.x) * scale_x,
                info.viewport.min.y + (orig_box.max.y - orig_cb.min.y) * scale_y,
            ),
        )
    };
    if !box_rect.is_positive() {
        return;
    }
    let quad_r = info.viewport;
    let q_x0 = (quad_r.min.x * ppp).floor().max(clip.left_px as f32);
    let q_y0 = (screen_h as f32 - quad_r.max.y * ppp)
        .floor()
        .max(clip.from_bottom_px as f32);
    let q_x1 = (quad_r.max.x * ppp)
        .ceil()
        .min((clip.left_px + clip.width_px) as f32);
    let q_y1 = (screen_h as f32 - quad_r.min.y * ppp)
        .ceil()
        .min((clip.from_bottom_px + clip.height_px) as f32);
    if q_x1 <= q_x0 || q_y1 <= q_y0 {
        return;
    }
    let _timer = crate::luna::ui_stats::time_shadow_callback();
    GPU.with(|cell| {
        let mut all = cell.borrow_mut();
        let Some(gpu) = all
            .get_or_insert_with(gl, || unsafe { Gpu::new(gl) })
            .as_ref()
        else {
            return;
        };
        let ndc_x = |x: f32| x / screen_w as f32 * 2.0 - 1.0;
        let ndc_y = |y: f32| y / screen_h as f32 * 2.0 - 1.0;
        let bounds = [
            box_rect.min.x * ppp,
            screen_h as f32 - box_rect.max.y * ppp,
            box_rect.width() * ppp,
            box_rect.height() * ppp,
        ];
        let [ur, ug, ub, ua] = layer.color.to_srgba_unmultiplied();
        let col = [
            f32::from(ur) / 255.0,
            f32::from(ug) / 255.0,
            f32::from(ub) / 255.0,
            (f32::from(ua) / 255.0) * opacity,
        ];
        let px_scale = ppp * scale;
        unsafe {
            gl.viewport(0, 0, screen_w, screen_h);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(
                clip.left_px,
                clip.from_bottom_px,
                clip.width_px,
                clip.height_px,
            );
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func_separate(
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE_MINUS_DST_ALPHA,
                glow::ONE,
            );
            gl.bind_vertex_array(Some(gpu.vao));
            gl.use_program(Some(gpu.program));
            gl.uniform_4_f32(
                gpu.u_quad.as_ref(),
                ndc_x(q_x0),
                ndc_y(q_y0),
                ndc_x(q_x1),
                ndc_y(q_y1),
            );
            gl.uniform_4_f32(
                gpu.u_box.as_ref(),
                bounds[0],
                bounds[1],
                bounds[2],
                bounds[3],
            );
            // GL's y runs up: bottom-left (sw), bottom-right (se), top-right (ne), top-left (nw).
            gl.uniform_4_f32(
                gpu.u_radii.as_ref(),
                f32::from(corners.sw) * px_scale,
                f32::from(corners.se) * px_scale,
                f32::from(corners.ne) * px_scale,
                f32::from(corners.nw) * px_scale,
            );
            gl.uniform_2_f32(
                gpu.u_offset.as_ref(),
                layer.offset_x * px_scale,
                -layer.offset_y * px_scale,
            );
            gl.uniform_1_f32(gpu.u_sigma.as_ref(), (layer.blur * 0.5) * px_scale);
            gl.uniform_1_f32(gpu.u_spread.as_ref(), layer.spread * px_scale);
            gl.uniform_4_f32(gpu.u_color.as_ref(), col[0], col[1], col[2], col[3]);
            gl.uniform_1_i32(gpu.u_inset.as_ref(), i32::from(inset));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
        }
    });
}

// -----------------------------------------------------------------------------
// Analytical CPU evaluator & smooth per-vertex-alpha Mesh fallback
// -----------------------------------------------------------------------------

/// Abramowitz & Stegun 7.1.26 `erf` approximation (max error < 1.5e-7),
/// identical to the GLSL shader so CPU fallback and tests match the GPU output.
pub(crate) fn erf_approx(x: f32) -> f32 {
    if x == 0.0 {
        return 0.0;
    }
    let s = x.signum();
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * a);
    let y = 1.0
        - (((((1.061_405_4 * t - 1.453_152) * t) + 1.421_413_7) * t - 0.284_496_74) * t
            + 0.254_829_6)
            * t
            * (-a * a).exp();
    s * y
}

fn gauss_interval(lo: f32, hi: f32, p: f32, inv_s2: f32) -> f32 {
    if hi <= lo {
        return 0.0;
    }
    0.5 * (erf_approx((hi - p) * inv_s2) - erf_approx((lo - p) * inv_s2))
}

/// CSS proportional corner-radius clamping in egui y-down coordinates
/// (`[nw, ne, se, sw]`).
fn clamp_radii_4(rad: [f32; 4], hx: f32, hy: f32) -> [f32; 4] {
    let rad = rad.map(|r| r.max(0.0));
    let mut f = 1.0f32;
    let top = rad[0] + rad[1];
    let bot = rad[3] + rad[2];
    let lft = rad[0] + rad[3];
    let rgt = rad[1] + rad[2];
    if top > 0.0 {
        f = f.min((2.0 * hx) / top);
    }
    if bot > 0.0 {
        f = f.min((2.0 * hx) / bot);
    }
    if lft > 0.0 {
        f = f.min((2.0 * hy) / lft);
    }
    if rgt > 0.0 {
        f = f.min((2.0 * hy) / rgt);
    }
    rad.map(|r| r * f)
}

fn adjust_radius(r: f32, delta: f32) -> f32 {
    if r <= 0.0 {
        return 0.0;
    }
    if delta >= 0.0 {
        if r >= delta {
            r + delta
        } else {
            let t = r / delta - 1.0;
            r + delta * (1.0 + t * t * t)
        }
    } else {
        let a = -delta;
        if r >= a {
            r - a
        } else {
            let t = r / a - 1.0;
            (r - a * (1.0 + t * t * t)).max(0.0)
        }
    }
}

fn sd_rounded_box(px: f32, py: f32, hx: f32, hy: f32, rad: [f32; 4]) -> f32 {
    // egui y-down: py < 0 is top (nw/ne), py >= 0 is bottom (sw/se).
    let r = if px < 0.0 {
        if py < 0.0 { rad[0] } else { rad[3] }
    } else if py < 0.0 {
        rad[1]
    } else {
        rad[2]
    };
    let r = r.min(hx.min(hy));
    let kx = px.abs() - hx + r;
    let ky = py.abs() - hy + r;
    kx.max(0.0).hypot(ky.max(0.0)) + kx.max(ky).min(0.0) - r
}

fn x_bounds_at_y(y: f32, hx: f32, hy: f32, rad: [f32; 4]) -> (f32, f32) {
    let mut xmin = -hx;
    let mut xmax = hx;
    let y_nw = -hy + rad[0];
    let y_sw = hy - rad[3];
    if y < y_nw && rad[0] > 0.0 {
        let dy = y_nw - y;
        xmin = -hx + rad[0] - (rad[0] * rad[0] - dy * dy).max(0.0).sqrt();
    } else if y > y_sw && rad[3] > 0.0 {
        let dy = y - y_sw;
        xmin = -hx + rad[3] - (rad[3] * rad[3] - dy * dy).max(0.0).sqrt();
    }
    let y_ne = -hy + rad[1];
    let y_se = hy - rad[2];
    if y < y_ne && rad[1] > 0.0 {
        let dy = y_ne - y;
        xmax = hx - rad[1] + (rad[1] * rad[1] - dy * dy).max(0.0).sqrt();
    } else if y > y_se && rad[2] > 0.0 {
        let dy = y - y_se;
        xmax = hx - rad[2] + (rad[2] * rad[2] - dy * dy).max(0.0).sqrt();
    }
    (xmin, xmax)
}

/// Evaluate the analytical 2D Gaussian integral over a rounded box centered at
/// `(0, 0)` with half-size `(hx, hy)` and radii `[nw, ne, se, sw]` at point
/// `(qx, qy)` in egui y-down coordinates.
pub(crate) fn rounded_box_gauss(
    qx: f32,
    qy: f32,
    hx: f32,
    hy: f32,
    rad: [f32; 4],
    sigma: f32,
) -> f32 {
    if hx <= 0.0 || hy <= 0.0 {
        return 0.0;
    }
    let rad = clamp_radii_4(rad, hx, hy);
    if sigma < 0.5 {
        return (0.5 - sd_rounded_box(qx, qy, hx, hy, rad)).clamp(0.0, 1.0);
    }
    let inv_s2 = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    let y_top = -hy + rad[0].max(rad[1]);
    let y_bot = hy - rad[3].max(rad[2]);
    let support = 3.5 * sigma;
    let mut total = 0.0f32;
    if y_bot >= y_top {
        total += gauss_interval(-hx, hx, qx, inv_s2) * gauss_interval(y_top, y_bot, qy, inv_s2);
        let t_lo = (-hy).max(qy - support);
        let t_hi = y_top.min(qy + support);
        if t_hi > t_lo {
            let step = (t_hi - t_lo) * 0.125;
            for i in 0..8 {
                let ya = t_lo + i as f32 * step;
                let yb = ya + step;
                let (xmin, xmax) = x_bounds_at_y(0.5 * (ya + yb), hx, hy, rad);
                total +=
                    gauss_interval(xmin, xmax, qx, inv_s2) * gauss_interval(ya, yb, qy, inv_s2);
            }
        }
        let b_lo = y_bot.max(qy - support);
        let b_hi = hy.min(qy + support);
        if b_hi > b_lo {
            let step = (b_hi - b_lo) * 0.125;
            for i in 0..8 {
                let ya = b_lo + i as f32 * step;
                let yb = ya + step;
                let (xmin, xmax) = x_bounds_at_y(0.5 * (ya + yb), hx, hy, rad);
                total +=
                    gauss_interval(xmin, xmax, qx, inv_s2) * gauss_interval(ya, yb, qy, inv_s2);
            }
        }
    } else {
        let c_lo = (-hy).max(qy - support);
        let c_hi = hy.min(qy + support);
        if c_hi > c_lo {
            let step = (c_hi - c_lo) * 0.0625;
            for i in 0..16 {
                let ya = c_lo + i as f32 * step;
                let yb = ya + step;
                let (xmin, xmax) = x_bounds_at_y(0.5 * (ya + yb), hx, hy, rad);
                total +=
                    gauss_interval(xmin, xmax, qx, inv_s2) * gauss_interval(ya, yb, qy, inv_s2);
            }
        }
    }
    total.clamp(0.0, 1.0)
}

/// Analytical inset shadow coverage in `[0, 1]` at point `pos` inside `rect`.
pub(crate) fn eval_inset_coverage(
    pos: Pos2,
    rect: Rect,
    corners: CornerRadius,
    layer: &BoxShadowLayer,
) -> f32 {
    let hx = rect.width() * 0.5;
    let hy = rect.height() * 0.5;
    let c = rect.center();
    let px = pos.x - c.x;
    let py = pos.y - c.y;
    let box_rad = clamp_radii_4(
        [
            f32::from(corners.nw),
            f32::from(corners.ne),
            f32::from(corners.se),
            f32::from(corners.sw),
        ],
        hx,
        hy,
    );
    let hole_hx = hx - layer.spread;
    let hole_hy = hy - layer.spread;
    if hole_hx <= 0.0 || hole_hy <= 0.0 {
        return 1.0;
    }
    let hole_rad = box_rad.map(|r| adjust_radius(r, -layer.spread));
    let inside = rounded_box_gauss(
        px - layer.offset_x,
        py - layer.offset_y,
        hole_hx,
        hole_hy,
        hole_rad,
        layer.blur * 0.5,
    );
    (1.0 - inside).clamp(0.0, 1.0)
}

/// Analytical outer shadow coverage in `[0, 1]` at point `pos` around `rect`.
pub(crate) fn eval_outer_coverage(
    pos: Pos2,
    rect: Rect,
    corners: CornerRadius,
    layer: &BoxShadowLayer,
) -> f32 {
    let hx = rect.width() * 0.5;
    let hy = rect.height() * 0.5;
    let c = rect.center();
    let px = pos.x - c.x;
    let py = pos.y - c.y;
    let box_rad = clamp_radii_4(
        [
            f32::from(corners.nw),
            f32::from(corners.ne),
            f32::from(corners.se),
            f32::from(corners.sw),
        ],
        hx,
        hy,
    );
    let cast_hx = hx + layer.spread;
    let cast_hy = hy + layer.spread;
    if cast_hx <= 0.0 || cast_hy <= 0.0 {
        return 0.0;
    }
    let cast_rad = box_rad.map(|r| adjust_radius(r, layer.spread));
    rounded_box_gauss(
        px - layer.offset_x,
        py - layer.offset_y,
        cast_hx,
        cast_hy,
        cast_rad,
        layer.blur * 0.5,
    )
}

/// Build a 1D non-uniform grid coordinate list over `[lo, hi]` with finer spacing
/// near both edges so smooth per-vertex alpha captures both tight blurs and huge
/// glows cleanly without stair-stepping.
fn adaptive_axis(lo: f32, hi: f32, steps: usize) -> Vec<f32> {
    let span = hi - lo;
    let mut out = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        // Cosine spacing concentrates resolution near the edges where shadow
        // gradients are steepest while keeping interior transitions smooth.
        let t = 0.5 - 0.5 * (u * std::f32::consts::PI).cos();
        out.push(lo + span * t);
    }
    out
}

/// Smooth continuous per-vertex-alpha `Mesh` fallback for inset shadows when
/// OpenGL is unavailable.
fn inset_cpu_shape(
    rect: Rect,
    corners: CornerRadius,
    layer: &BoxShadowLayer,
    opacity: f32,
) -> Option<Shape> {
    const GRID: usize = 20;
    let xs = adaptive_axis(rect.min.x, rect.max.x, GRID);
    let ys = adaptive_axis(rect.min.y, rect.max.y, GRID);
    let cols = xs.len();
    let rows = ys.len();
    let mut mesh = Mesh::default();
    mesh.vertices.reserve(cols * rows);
    mesh.indices.reserve((cols - 1) * (rows - 1) * 6);
    let mut max_cov = 0.0f32;
    for &y in &ys {
        for &x in &xs {
            let cov = eval_inset_coverage(pos2(x, y), rect, corners, layer);
            max_cov = max_cov.max(cov);
            let col = layer.color.gamma_multiply(cov * opacity);
            mesh.colored_vertex(pos2(x, y), col);
        }
    }
    if max_cov <= 0.001 {
        return None;
    }
    for r in 0..rows - 1 {
        for c in 0..cols - 1 {
            let i00 = (r * cols + c) as u32;
            let i10 = i00 + 1;
            let i01 = ((r + 1) * cols + c) as u32;
            let i11 = i01 + 1;
            mesh.add_triangle(i00, i10, i11);
            mesh.add_triangle(i00, i11, i01);
        }
    }
    let clipped = if corners == CornerRadius::ZERO {
        mesh
    } else {
        super::plugin_dom::clip_mesh_rounded(&mesh, rect, corners)
    };
    (!clipped.vertices.is_empty()).then(|| Shape::mesh(clipped))
}

/// Smooth continuous per-vertex-alpha `Mesh` fallback for outer shadows when
/// OpenGL is unavailable (supports arbitrary `f32` offset, blur, and spread).
fn outer_cpu_shape(
    rect: Rect,
    corners: CornerRadius,
    layer: &BoxShadowLayer,
    opacity: f32,
) -> Option<Shape> {
    let bounds = outer_bounds(rect, layer);
    if !bounds.is_positive() {
        return None;
    }
    // Build a smooth concentric outward ribbon mesh from the box outline to
    // the shadow reach so outer shadows never bleed inside transparent boxes.
    let base_reach = (layer.blur * 1.5).max(1.0) + layer.spread.max(0.0);
    const RINGS: usize = 16;
    let max_r = f32::from(corners.nw.max(corners.ne).max(corners.se).max(corners.sw)) + base_reach;
    let arc_segs = ((max_r * 0.75).ceil() as usize).clamp(12, 32);
    let ring_outline = |r: Rect, cr: CornerRadius| -> Vec<Pos2> {
        let hx = r.width() * 0.5;
        let hy = r.height() * 0.5;
        let rad = clamp_radii_4(
            [
                f32::from(cr.nw),
                f32::from(cr.ne),
                f32::from(cr.se),
                f32::from(cr.sw),
            ],
            hx,
            hy,
        );
        let mut pts = Vec::with_capacity((arc_segs + 1) * 4);
        let corners_spec = [
            (
                pos2(r.min.x + rad[0], r.min.y + rad[0]),
                rad[0],
                std::f32::consts::PI,
                1.5 * std::f32::consts::PI,
            ),
            (
                pos2(r.max.x - rad[1], r.min.y + rad[1]),
                rad[1],
                1.5 * std::f32::consts::PI,
                std::f32::consts::TAU,
            ),
            (
                pos2(r.max.x - rad[2], r.max.y - rad[2]),
                rad[2],
                0.0,
                0.5 * std::f32::consts::PI,
            ),
            (
                pos2(r.min.x + rad[3], r.max.y - rad[3]),
                rad[3],
                0.5 * std::f32::consts::PI,
                std::f32::consts::PI,
            ),
        ];
        for (center, rad, a0, a1) in corners_spec {
            if rad <= 0.01 {
                for _ in 0..=arc_segs {
                    pts.push(center);
                }
            } else {
                for s in 0..=arc_segs {
                    let a = a0 + (a1 - a0) * (s as f32 / arc_segs as f32);
                    pts.push(pos2(center.x + rad * a.cos(), center.y + rad * a.sin()));
                }
            }
        }
        pts
    };
    let mut rings_pts: Vec<Vec<Pos2>> = Vec::with_capacity(RINGS + 1);
    for k in 0..=RINGS {
        let t = k as f32 / RINGS as f32;
        let expand = base_reach * t * t;
        let shift = vec2(layer.offset_x * t, layer.offset_y * t);
        let r = rect.expand(expand).translate(shift);
        let cr = CornerRadius {
            nw: (f32::from(corners.nw) + expand).clamp(0.0, 255.0).round() as u8,
            ne: (f32::from(corners.ne) + expand).clamp(0.0, 255.0).round() as u8,
            se: (f32::from(corners.se) + expand).clamp(0.0, 255.0).round() as u8,
            sw: (f32::from(corners.sw) + expand).clamp(0.0, 255.0).round() as u8,
        };
        rings_pts.push(ring_outline(r, cr));
    }
    let n = rings_pts[0].len();
    let mut mesh = Mesh::default();
    mesh.vertices.reserve((RINGS + 1) * n);
    mesh.indices.reserve(RINGS * n * 6);
    for (ri, pts) in rings_pts.iter().enumerate() {
        for &pt in pts {
            let cov = if ri == RINGS {
                0.0
            } else {
                eval_outer_coverage(pt, rect, corners, layer)
            };
            mesh.colored_vertex(pt, layer.color.gamma_multiply(cov * opacity));
        }
    }
    let stride = n as u32;
    for r in 0..RINGS as u32 {
        let a = r * stride;
        let b = (r + 1) * stride;
        for s in 0..stride {
            let next = (s + 1) % stride;
            mesh.add_triangle(a + s, b + s, b + next);
            mesh.add_triangle(a + s, b + next, a + next);
        }
    }
    (!mesh.vertices.is_empty()).then(|| Shape::mesh(mesh))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inset_layer(offset_x: f32, offset_y: f32, blur: f32, spread: f32) -> BoxShadowLayer {
        BoxShadowLayer {
            offset_x,
            offset_y,
            blur,
            spread,
            color: egui::Color32::from_rgba_unmultiplied(120, 180, 255, 200),
            inset: true,
        }
    }

    #[test]
    fn analytical_inset_shadow_is_monotonic_and_supports_huge_blur() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 120.0));
        // Sugarcoat-style 22em = 308px inset blur (exceeds box dimensions).
        let huge = inset_layer(0.0, 0.0, 308.0, 0.0);
        let at_edge = eval_inset_coverage(pos2(1.0, 60.0), rect, CornerRadius::same(12), &huge);
        let at_mid = eval_inset_coverage(pos2(50.0, 60.0), rect, CornerRadius::same(12), &huge);
        let at_center = eval_inset_coverage(pos2(100.0, 60.0), rect, CornerRadius::same(12), &huge);
        assert!(at_edge > at_mid && at_mid >= at_center);
        // Huge blur reaches all the way to the center with strong continuous coverage.
        assert!(
            at_center > 0.3,
            "308px inset blur should reach box center smoothly: center={at_center}"
        );
        // Moderate blur fades smoothly to near zero at the center.
        let moderate = inset_layer(0.0, 0.0, 20.0, 0.0);
        let edge_m = eval_inset_coverage(pos2(0.5, 60.0), rect, CornerRadius::ZERO, &moderate);
        let near_m = eval_inset_coverage(pos2(10.0, 60.0), rect, CornerRadius::ZERO, &moderate);
        let center_m = eval_inset_coverage(pos2(100.0, 60.0), rect, CornerRadius::ZERO, &moderate);
        assert!(edge_m > near_m && near_m > center_m);
        assert!(edge_m > 0.45 && center_m < 0.01);
    }

    #[test]
    fn analytical_inset_shadow_respects_offsets_and_spread() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0));
        // Positive offset_y shifts the hole down, casting shadow along the top edge.
        let top_shadow = inset_layer(0.0, 16.0, 12.0, 0.0);
        let near_top = eval_inset_coverage(pos2(100.0, 6.0), rect, CornerRadius::ZERO, &top_shadow);
        let near_bot =
            eval_inset_coverage(pos2(100.0, 194.0), rect, CornerRadius::ZERO, &top_shadow);
        assert!(
            near_top > 0.7 && near_bot < 0.1,
            "offset_y=16 should cast strongly at top ({near_top}) and weakly at bottom ({near_bot})"
        );
        // Large spread fills the entire box solidly.
        let full = inset_layer(0.0, 0.0, 4.0, 120.0);
        assert_eq!(
            eval_inset_coverage(pos2(100.0, 100.0), rect, CornerRadius::ZERO, &full),
            1.0
        );
    }

    #[test]
    fn sharp_corners_have_exact_separable_product_with_no_creases() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0));
        let layer = inset_layer(0.0, 0.0, 40.0, 0.0);
        // Along the diagonal from corner to center, coverage must decrease strictly monotonically.
        let mut prev = 1.1f32;
        for step in 0..20 {
            let d = step as f32 * 5.0;
            let c = eval_inset_coverage(pos2(d, d), rect, CornerRadius::ZERO, &layer);
            assert!(
                c <= prev + 1e-5,
                "crease/non-monotonic jump at d={d}: prev={prev} cur={c}"
            );
            prev = c;
        }
    }

    #[test]
    fn cpu_fallback_produces_smooth_single_mesh_and_gpu_produces_callback() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(180.0, 90.0));
        let layer = inset_layer(0.0, 0.0, 84.0, 0.0);
        {
            let _off = super::super::backdrop::force(false);
            let shape =
                inset_shape(rect, CornerRadius::same(12), &layer, 1.0).expect("CPU fallback shape");
            assert!(
                matches!(shape, Shape::Mesh(_)),
                "headless inset fallback should be a continuous Mesh"
            );
        }
        {
            let _on = super::super::backdrop::force(true);
            let shape =
                inset_shape(rect, CornerRadius::same(12), &layer, 1.0).expect("GPU callback shape");
            assert!(
                matches!(shape, Shape::Callback(_)),
                "GPU inset shadow should use PaintCallback"
            );
        }
    }

    #[test]
    fn context_cache_fast_path_hits_single_context_and_prunes_dead_entries() {
        let mut cache: ContextCache<u32, usize> = ContextCache::new();
        let a = Arc::new(1u32);
        let mut inits = 0usize;
        *cache.get_or_insert_with(&a, || {
            inits += 1;
            10
        }) += 1;
        // Repeated lookups on the sole live context hit the fast path with no re-init.
        assert_eq!(
            *cache.get_or_insert_with(&a, || {
                inits += 1;
                99
            }),
            11
        );
        assert_eq!(inits, 1);

        let b = Arc::new(2u32);
        assert_eq!(*cache.get_or_insert_with(&b, || 20), 20);
        assert_eq!(cache.entries.len(), 2);

        drop(a);
        assert_eq!(*cache.get_or_insert_with(&b, || 99), 20);
        assert_eq!(cache.entries.len(), 1);
    }
}
