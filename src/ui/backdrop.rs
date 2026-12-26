//! `backdrop-filter`: what is painted behind a box, blurred and recoloured
//! as a browser does it, under the box's own fill.
//!
//! A theme's frosted glass (the cotton candy family's play queue,
//! `backdrop-filter: blur(.8em) brightness(.75) saturate(1.1)`; Blur's
//! player bar, `blur(12px)`) is drawn on the GPU in an egui paint callback
//! placed in the box's paint order before its fill: the callback copies the
//! window's pixels under the box, blurs them (a Gaussian of the filter's
//! radius, worked at a reduced size once the radius is a few pixels: each
//! halving is a 2x2 average, then a separable Gaussian of what remains,
//! then a bilinear stretch back), runs the colour functions over them in
//! order (`brightness`, `saturate`, `contrast`, ...), and lays the result
//! back inside the box's corners. Edges mirror what lies inside the box, as
//! Chromium's backdrop filter does. The box's own translucent fill then
//! goes over it as the theme gives it.
//!
//! Only a box whose theme asks for a backdrop filter adds a callback, so a
//! window with no theme draws exactly as before. Without OpenGL 3 (or GLES
//! 3) the parts keep their earlier stand-in: the filter's brightness folded
//! into the fill and a blurred box made opaque over the window's colour.
//! Nothing is kept between frames but the GPU textures, grown to the
//! largest box seen; no frame is drawn while the window is idle, so an idle
//! window costs nothing.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use egui::{CornerRadius, Rect};

/// The most colour functions one filter runs (a theme writes two or three).
const MAX_STEPS: usize = 8;
/// The most texels a Gaussian pass reads on each side of a pixel.
const MAX_TAPS: usize = 16;
/// The standard deviation, in texels, below which the blur is worked at
/// the size it is at: larger ones are halved first.
const SIGMA_AT_SIZE: f32 = 3.0;

static AVAILABLE: AtomicBool = AtomicBool::new(false);
/// Generation bumped by [`invalidate_blur_cache`] so live GL contexts release
/// cached element-blur FBOs on their next draw call without cross-thread GL use.
static BLUR_CACHE_GEN: AtomicU64 = AtomicU64::new(0);

/// Maximum number of cached element-blur FBO textures per GL context.
const MAX_BLUR_CACHE_ENTRIES: usize = 32;
/// Maximum total VRAM budget (bytes) for cached element-blur FBO textures per GL context.
const MAX_BLUR_CACHE_BYTES: usize = 32 * 1024 * 1024;

thread_local! {
    /// A test's answer for [`available`] on its own thread.
    static FORCED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether backdrop filters are drawn: the window's OpenGL context can run
/// the passes (OpenGL 3 or GLES 3). Set once from the window's context.
pub fn available() -> bool {
    FORCED
        .with(Cell::get)
        .unwrap_or_else(|| AVAILABLE.load(Ordering::Relaxed))
}

/// Notes whether `gl` can draw backdrop filters (see [`available`]).
pub fn init(gl: &glow::Context) {
    AVAILABLE.store(shader_header(gl).is_some(), Ordering::Relaxed);
}

/// While the returned guard lives, [`available`] answers `on` on this
/// thread (tests: the parts as they look with or without the GPU passes).
#[cfg(test)]
pub fn force(on: bool) -> impl Drop {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FORCED.with(|f| f.set(self.0));
        }
    }
    Restore(FORCED.with(|f| f.replace(Some(on))))
}

/// One box's backdrop filter, resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Backdrop {
    /// The blur's standard deviation in points (0 for none).
    pub blur: f32,
    /// The colour functions in order, each three rows of `[r, g, b,
    /// offset]` (see [`crate::css_filter::ColorFilter::color_rows`]).
    pub rows: Vec<[f32; 12]>,
}

const BACKDROP_CACHE_CAP: usize = 64;

thread_local! {
    static BACKDROP_CACHE: RefCell<Vec<(String, Option<Arc<Backdrop>>)>> =
        const { RefCell::new(Vec::new()) };
}

impl Backdrop {
    /// Cached [`Self::parse`], returning a shared `Arc<Backdrop>` on hit
    /// without re-parsing or allocating.
    pub fn parse_cached(value: &str) -> Option<Arc<Self>> {
        let trimmed = value.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("unset")
            || trimmed.eq_ignore_ascii_case("initial")
        {
            return None;
        }
        BACKDROP_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some((_, entry)) = cache.iter().find(|(k, _)| k.as_str() == trimmed) {
                return entry.clone();
            }
            let filter = crate::css_filter::ColorFilter::parse(trimmed);
            let parsed = filter.and_then(|filter| {
                let blur = filter.blur_sigma().unwrap_or(0.0);
                let mut rows = filter.color_rows();
                rows.truncate(MAX_STEPS);
                (blur >= 0.05 || !rows.is_empty()).then(|| Arc::new(Self { blur, rows }))
            });
            if cache.len() >= BACKDROP_CACHE_CAP {
                cache.drain(..BACKDROP_CACHE_CAP / 2);
            }
            cache.push((trimmed.to_string(), parsed.clone()));
            parsed
        })
    }

    /// The backdrop filter in `value` (its variables resolved), or `None`
    /// when it changes nothing (`none`, `blur(0)`, `brightness(1)`).
    pub fn parse(value: &str) -> Option<Self> {
        Self::parse_cached(value).map(|b| (*b).clone())
    }
}

/// Draws `backdrop` behind a box in `rect` with `corners`, at the
/// painter's opacity: call it where the box's paint order starts, before
/// its fill. Nothing is added while backdrop filters are not drawn.
pub fn paint(painter: &egui::Painter, rect: Rect, corners: CornerRadius, backdrop: &Arc<Backdrop>) {
    if let Some(shape) = shape(rect, corners, backdrop, painter.opacity()) {
        painter.add(shape);
    }
}

/// [`paint`]'s shape at `opacity`, for a slot reserved in the box's paint
/// order before its size is known (a panel's frame). `None` while backdrop
/// filters are not drawn.
pub fn shape(
    rect: Rect,
    corners: CornerRadius,
    backdrop: &Arc<Backdrop>,
    opacity: f32,
) -> Option<egui::Shape> {
    if !available() || !rect.is_positive() || opacity <= 0.0 {
        return None;
    }
    let backdrop = Arc::clone(backdrop);
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        // SAFETY: the callback runs inside egui_glow's paint, with its
        // context current; every state it changes egui_glow sets again
        // after it (`prepare_painting`), and the framebuffer is put back.
        unsafe { draw(&info, painter.gl(), &backdrop, corners, opacity) };
    });
    Some(egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: Arc::new(callback),
    }))
}

/// Invalidates all cached offscreen `filter: blur(...)` FBO textures across GL
/// contexts; textures are released safely on the next GL callback pass.
pub fn invalidate_blur_cache() {
    BLUR_CACHE_GEN.fetch_add(1, Ordering::Relaxed);
}

/// Paint callback shape applying CSS `filter: blur(sigma)` over `rect`
/// (expanded for its blur halo) backed by the bounded LRU offscreen FBO cache
/// keyed by `(key_hash, quant_size, blur_q, style_hash)`.
pub fn element_blur_shape(
    rect: Rect,
    corners: CornerRadius,
    sigma: f32,
    opacity: f32,
    key_hash: u64,
    style_hash: u64,
) -> Option<egui::Shape> {
    if !available() || !rect.is_positive() || !sigma.is_finite() || sigma < 0.5 || opacity <= 0.0 {
        return None;
    }
    let halo = (sigma * 2.0).ceil().min(96.0);
    let paint_rect = rect.expand(halo);
    let grow = |c: u8| {
        if c == 0 {
            0
        } else {
            (f32::from(c) + halo).round().clamp(0.0, 255.0) as u8
        }
    };
    let expanded_corners = CornerRadius {
        nw: grow(corners.nw),
        ne: grow(corners.ne),
        se: grow(corners.se),
        sw: grow(corners.sw),
    };
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        // SAFETY: runs inside egui_glow's paint pass with its GL context current;
        // GL state and default framebuffer are restored before returning.
        unsafe {
            draw_element_blur(
                &info,
                painter.gl(),
                sigma,
                expanded_corners,
                opacity,
                key_hash,
                style_hash,
            );
        }
    });
    Some(egui::Shape::Callback(egui::PaintCallback {
        rect: paint_rect,
        callback: Arc::new(callback),
    }))
}
/// GLES 3 (no `gl_VertexID`, no framebuffer blits).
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

/// A pass from one texture region to another: a 2x2 average when it
/// halves, or one direction of a Gaussian. Reads mirror at the region's
/// edges.
const PASS_FS: &str = r"
uniform sampler2D u_tex;
uniform vec2 u_tex_size;
uniform vec2 u_src_size;
uniform vec2 u_scale;
uniform vec2 u_dir;
uniform int u_taps;
uniform float u_weights[17];
out vec4 o_color;
vec2 mirror(vec2 q) {
    q = abs(q);
    q = u_src_size - abs(u_src_size - q);
    return clamp(q, vec2(0.5), u_src_size - vec2(0.5));
}
void main() {
    vec2 p = gl_FragCoord.xy * u_scale;
    vec4 acc = texture(u_tex, mirror(p) / u_tex_size) * u_weights[0];
    for (int i = 1; i <= u_taps; i++) {
        vec2 d = u_dir * float(i);
        acc += (texture(u_tex, mirror(p + d) / u_tex_size)
            + texture(u_tex, mirror(p - d) / u_tex_size)) * u_weights[i];
    }
    o_color = acc;
}
";

/// The filtered backdrop laid into the box: the colour functions in
/// order, clamped after each, inside the box's corners.
const COMPOSITE_FS: &str = r"
uniform sampler2D u_tex;
uniform vec2 u_tex_size;
uniform vec2 u_src_size;
uniform vec4 u_region;
uniform vec4 u_box;
uniform vec4 u_radii;
uniform float u_opacity;
uniform int u_steps;
uniform vec4 u_rows[24];
out vec4 o_color;
void main() {
    vec2 q = (gl_FragCoord.xy - u_region.xy) * (u_src_size / u_region.zw);
    q = clamp(q, vec2(0.5), u_src_size - vec2(0.5));
    vec3 c = texture(u_tex, q / u_tex_size).rgb;
    for (int i = 0; i < u_steps; i++) {
        vec4 r = u_rows[i * 3];
        vec4 g = u_rows[i * 3 + 1];
        vec4 b = u_rows[i * 3 + 2];
        c = clamp(vec3(dot(r.xyz, c) + r.w, dot(g.xyz, c) + g.w, dot(b.xyz, c) + b.w), 0.0, 1.0);
    }
    vec2 half_size = u_box.zw * 0.5;
    vec2 d = gl_FragCoord.xy - u_box.xy - half_size;
    float rad = d.x < 0.0 ? (d.y < 0.0 ? u_radii.x : u_radii.w) : (d.y < 0.0 ? u_radii.y : u_radii.z);
    rad = min(rad, min(half_size.x, half_size.y));
    vec2 k = abs(d) - half_size + vec2(rad);
    float dist = length(max(k, vec2(0.0))) + min(max(k.x, k.y), 0.0) - rad;
    float a = clamp(0.5 - dist, 0.0, 1.0) * u_opacity;
    o_color = vec4(c * a, a);
}
";

/// A texture that only grows, the size it has, and a framebuffer drawing
/// into it (attached once: re-attaching for every pass costs the driver a
/// check each time).
#[derive(Clone, Copy)]
struct Target {
    texture: glow::Texture,
    fbo: glow::Framebuffer,
    size: [i32; 2],
}

struct Pass {
    program: glow::Program,
    quad: Option<glow::UniformLocation>,
    tex: Option<glow::UniformLocation>,
    tex_size: Option<glow::UniformLocation>,
    src_size: Option<glow::UniformLocation>,
    scale: Option<glow::UniformLocation>,
    dir: Option<glow::UniformLocation>,
    taps: Option<glow::UniformLocation>,
    weights: Option<glow::UniformLocation>,
}

struct Composite {
    program: glow::Program,
    quad: Option<glow::UniformLocation>,
    tex: Option<glow::UniformLocation>,
    tex_size: Option<glow::UniformLocation>,
    src_size: Option<glow::UniformLocation>,
    region: Option<glow::UniformLocation>,
    bounds: Option<glow::UniformLocation>,
    radii: Option<glow::UniformLocation>,
    opacity: Option<glow::UniformLocation>,
    steps: Option<glow::UniformLocation>,
    rows: Option<glow::UniformLocation>,
}

/// Cache key for a blurred element FBO: quantized pixel dimensions avoid FBO
/// thrashing during sub-pixel layout jitter while `style_hash` invalidates on
/// any theme/content change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BlurCacheKey {
    key_hash: u64,
    quant_size: [i32; 2],
    blur_q: u16,
    style_hash: u64,
}

impl BlurCacheKey {
    fn new(key_hash: u64, size: [i32; 2], blur_px: f32, style_hash: u64) -> Self {
        let quant = |v: i32| (((v.max(1) + 3) / 4) * 4).max(4);
        Self {
            key_hash,
            quant_size: [quant(size[0]), quant(size[1])],
            blur_q: (blur_px.max(0.0) * 4.0)
                .round()
                .clamp(0.0, f32::from(u16::MAX)) as u16,
            style_hash,
        }
    }
}

/// Bounded LRU store for offscreen FBO blur entries (parameterized over value
/// type so eviction and VRAM accounting can be unit-tested without GL).
struct BoundedBlurLru<V> {
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    tick: u64,
    entries: Vec<(BlurCacheKey, V, usize, u64)>,
}

impl<V> BoundedBlurLru<V> {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            total_bytes: 0,
            tick: 0,
            entries: Vec::new(),
        }
    }

    fn get_mut(&mut self, key: BlurCacheKey) -> Option<&mut V> {
        let pos = self.entries.iter().position(|(k, _, _, _)| *k == key)?;
        self.tick = self.tick.wrapping_add(1);
        self.entries[pos].3 = self.tick;
        Some(&mut self.entries[pos].1)
    }

    /// Inserts `(key, val, bytes)`, returning any evicted values (so GL callers
    /// can delete their textures and framebuffers immediately).
    fn insert(&mut self, key: BlurCacheKey, val: V, bytes: usize) -> Vec<V> {
        if bytes > self.max_bytes {
            return vec![val];
        }
        let mut evicted = Vec::new();
        if let Some(pos) = self.entries.iter().position(|(k, _, _, _)| *k == key) {
            let (_, old_val, old_bytes, _) = self.entries.swap_remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
            evicted.push(old_val);
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries
                || self.total_bytes.saturating_add(bytes) > self.max_bytes)
        {
            let Some(oldest) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, (_, _, _, used))| *used)
                .map(|(i, _)| i)
            else {
                break;
            };
            let (_, old_val, old_bytes, _) = self.entries.swap_remove(oldest);
            self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
            evicted.push(old_val);
        }
        self.tick = self.tick.wrapping_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.push((key, val, bytes, self.tick));
        evicted
    }

    fn drain_all(&mut self) -> Vec<V> {
        self.total_bytes = 0;
        self.entries.drain(..).map(|(_, v, _, _)| v).collect()
    }
}

#[derive(Clone, Copy)]
struct BlurFboEntry {
    target: Target,
    src_size: [i32; 2],
}

/// The GPU objects for one GL context.
struct Gpu {
    pass: Pass,
    composite: Composite,
    vao: glow::VertexArray,
    /// The copy of the window under the box, then each halving.
    levels: Vec<Option<Target>>,
    /// The Gaussian's first direction.
    scratch: Option<Target>,
    /// Bounded LRU cache of pre-blurred `filter: blur(...)` offscreen FBOs.
    blur_cache: BoundedBlurLru<BlurFboEntry>,
    /// Last observed [`BLUR_CACHE_GEN`] for this GL context.
    blur_cache_gen: u64,
}

/// Per-context cache keyed by `Weak<C>` so destroyed viewports are pruned
/// automatically and freed context addresses can never alias new contexts.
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
        // Arc::downgrade atomic RMW on every backdrop-filter draw callback.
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
    /// The GPU objects per GL context (the main window's and any other
    /// window's), made on first use; `None` where they could not be made.
    static GPU: RefCell<ContextCache<glow::Context, Option<Gpu>>> =
        const { RefCell::new(ContextCache::new()) };
}

unsafe fn program(gl: &glow::Context, header: &str, fs: &str) -> Option<glow::Program> {
    unsafe {
        let program = gl.create_program().ok()?;
        let mut shaders = Vec::new();
        for (kind, src) in [(glow::VERTEX_SHADER, QUAD_VS), (glow::FRAGMENT_SHADER, fs)] {
            let shader = gl.create_shader(kind).ok()?;
            gl.shader_source(shader, &format!("{header}{src}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                log::warn!("backdrop shader: {}", gl.get_shader_info_log(shader));
                gl.delete_shader(shader);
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
            log::warn!("backdrop program: {}", gl.get_program_info_log(program));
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
            let p = program(gl, header, PASS_FS)?;
            let c = program(gl, header, COMPOSITE_FS)?;
            let u = |prog, name: &str| gl.get_uniform_location(prog, name);
            let pass = Pass {
                program: p,
                quad: u(p, "u_quad"),
                tex: u(p, "u_tex"),
                tex_size: u(p, "u_tex_size"),
                src_size: u(p, "u_src_size"),
                scale: u(p, "u_scale"),
                dir: u(p, "u_dir"),
                taps: u(p, "u_taps"),
                weights: u(p, "u_weights"),
            };
            let composite = Composite {
                program: c,
                quad: u(c, "u_quad"),
                tex: u(c, "u_tex"),
                tex_size: u(c, "u_tex_size"),
                src_size: u(c, "u_src_size"),
                region: u(c, "u_region"),
                bounds: u(c, "u_box"),
                radii: u(c, "u_radii"),
                opacity: u(c, "u_opacity"),
                steps: u(c, "u_steps"),
                rows: u(c, "u_rows"),
            };
            Some(Self {
                pass,
                composite,
                vao: gl.create_vertex_array().ok()?,
                levels: Vec::new(),
                scratch: None,
                blur_cache: BoundedBlurLru::new(MAX_BLUR_CACHE_ENTRIES, MAX_BLUR_CACHE_BYTES),
                blur_cache_gen: BLUR_CACHE_GEN.load(Ordering::Relaxed),
            })
        }
    }

    /// A target at least `size`, grown (never shrunk) as needed.
    unsafe fn grow(
        gl: &glow::Context,
        slot: &mut Option<Target>,
        size: [i32; 2],
    ) -> Option<Target> {
        if let Some(t) = slot
            && t.size[0] >= size[0]
            && t.size[1] >= size[1]
        {
            return Some(*t);
        }
        unsafe {
            let grown = slot
                .as_ref()
                .map_or(size, |t| [t.size[0].max(size[0]), t.size[1].max(size[1])]);
            let (texture, fbo) = match slot.take() {
                Some(t) => (t.texture, t.fbo),
                None => (gl.create_texture().ok()?, gl.create_framebuffer().ok()?),
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                grown[0],
                grown[1],
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            let target = Target {
                texture,
                fbo,
                size: grown,
            };
            *slot = Some(target);
            Some(target)
        }
    }

    unsafe fn delete_target(gl: &glow::Context, target: Target) {
        unsafe {
            gl.delete_framebuffer(target.fbo);
            gl.delete_texture(target.texture);
        }
    }

    unsafe fn alloc_exact_target(gl: &glow::Context, size: [i32; 2]) -> Option<Target> {
        let mut slot = None;
        unsafe { Self::grow(gl, &mut slot, size) }
    }

    unsafe fn sync_blur_cache_gen(&mut self, gl: &glow::Context) {
        let cache_gen = BLUR_CACHE_GEN.load(Ordering::Relaxed);
        if self.blur_cache_gen != cache_gen {
            self.blur_cache_gen = cache_gen;
            for entry in self.blur_cache.drain_all() {
                unsafe { Self::delete_target(gl, entry.target) };
            }
        }
    }

    /// Level `i` (0 the copy, then each halving), at least `size`.
    unsafe fn level(&mut self, gl: &glow::Context, i: usize, size: [i32; 2]) -> Option<Target> {
        if self.levels.len() <= i {
            self.levels.resize_with(i + 1, || None);
        }
        unsafe { Self::grow(gl, &mut self.levels[i], size) }
    }

    /// One pass from the region `src_size` of `src` into the region
    /// `dst_size` of `dst`.
    unsafe fn run(
        &self,
        gl: &glow::Context,
        (src, src_size): (Target, [i32; 2]),
        (dst, dst_size): (Target, [i32; 2]),
        dir: [f32; 2],
        weights: &[f32],
    ) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dst.fbo));
            gl.viewport(0, 0, dst_size[0], dst_size[1]);
            gl.bind_texture(glow::TEXTURE_2D, Some(src.texture));
            let p = &self.pass;
            gl.uniform_4_f32(p.quad.as_ref(), -1.0, -1.0, 1.0, 1.0);
            gl.uniform_1_i32(p.tex.as_ref(), 0);
            gl.uniform_2_f32(p.tex_size.as_ref(), src.size[0] as f32, src.size[1] as f32);
            gl.uniform_2_f32(p.src_size.as_ref(), src_size[0] as f32, src_size[1] as f32);
            gl.uniform_2_f32(
                p.scale.as_ref(),
                src_size[0] as f32 / dst_size[0] as f32,
                src_size[1] as f32 / dst_size[1] as f32,
            );
            gl.uniform_2_f32(p.dir.as_ref(), dir[0], dir[1]);
            let mut w = [0.0f32; MAX_TAPS + 1];
            for (out, v) in w.iter_mut().zip(weights) {
                *out = *v;
            }
            gl.uniform_1_i32(p.taps.as_ref(), weights.len().saturating_sub(1) as i32);
            gl.uniform_1_f32_slice(p.weights.as_ref(), &w);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }
}

/// A Gaussian's weights for offsets 0 to its reach on the stack, which add
/// to one over both sides.
fn gaussian_weights(sigma: f32) -> ([f32; MAX_TAPS + 1], usize) {
    let reach = ((sigma * 3.0).ceil() as usize).clamp(1, MAX_TAPS);
    let len = reach + 1;
    let mut w = [0.0f32; MAX_TAPS + 1];
    let inv_two_sigma2 = 1.0 / (2.0 * sigma * sigma);
    for (i, slot) in w[..len].iter_mut().enumerate() {
        *slot = (-(i as f32).powi(2) * inv_two_sigma2).exp();
    }
    let total = w[0] + 2.0 * w[1..len].iter().sum::<f32>();
    for v in &mut w[..len] {
        *v /= total;
    }
    (w, len)
}

#[cfg(test)]
fn gaussian(sigma: f32) -> Vec<f32> {
    let (w, len) = gaussian_weights(sigma);
    w[..len].to_vec()
}

/// How many halvings a blur of `sigma` pixels is worked at, and the
/// standard deviation left for the Gaussian there, in that size's texels.
/// Each halving is a 2x2 average, which blurs too: the variance it adds
/// (a quarter of the texel spacing squared at each step) is taken off.
fn plan(sigma: f32, size: [i32; 2]) -> (u32, f32) {
    let mut halvings = 0;
    let mut scale = 1.0f32;
    while sigma / scale > SIGMA_AT_SIZE
        && size[0] as f32 / (scale * 2.0) >= 4.0
        && size[1] as f32 / (scale * 2.0) >= 4.0
        && halvings < 6
    {
        halvings += 1;
        scale *= 2.0;
    }
    let added = (scale * scale - 1.0) / 12.0;
    let left = (sigma * sigma - added).max(0.0).sqrt() / scale;
    (halvings, left)
}

/// Visible intersection of `region` and `clip`, clamped to the screen
/// framebuffer `[0, screen_w] x [0, screen_h]`.
fn visible_region(region: [i32; 4], clip: [i32; 4], screen: [i32; 2]) -> Option<[i32; 4]> {
    if region[2] <= 0
        || region[3] <= 0
        || clip[2] <= 0
        || clip[3] <= 0
        || screen[0] <= 0
        || screen[1] <= 0
    {
        return None;
    }
    let rx0 = region[0];
    let ry0 = region[1];
    let rx1 = rx0.saturating_add(region[2]);
    let ry1 = ry0.saturating_add(region[3]);
    let cx0 = clip[0];
    let cy0 = clip[1];
    let cx1 = cx0.saturating_add(clip[2]);
    let cy1 = cy0.saturating_add(clip[3]);
    let vis_x0 = rx0.max(cx0).clamp(0, screen[0]);
    let vis_y0 = ry0.max(cy0).clamp(0, screen[1]);
    let vis_x1 = rx1.min(cx1).clamp(0, screen[0]);
    let vis_y1 = ry1.min(cy1).clamp(0, screen[1]);
    let w = vis_x1 - vis_x0;
    let h = vis_y1 - vis_y0;
    (w > 0 && h > 0).then_some([vis_x0, vis_y0, w, h])
}

/// Computes the framebuffer copy region for `region` intersected with `clip`,
/// expanded on all four sides by `ceil(blur_px * 2.0)` pixels (clamped to the
/// screen framebuffer `[0, screen_w] x [0, screen_h]`) so thin glass bars and
/// pills blur neighboring screen pixels instead of streaking at their edges.
fn crop_region(
    region: [i32; 4],
    clip: [i32; 4],
    screen: [i32; 2],
    blur_px: f32,
) -> Option<[i32; 4]> {
    let [vis_x0, vis_y0, vis_w, vis_h] = visible_region(region, clip, screen)?;
    let vis_x1 = vis_x0.saturating_add(vis_w);
    let vis_y1 = vis_y0.saturating_add(vis_h);
    let margin = if blur_px >= 0.5 && blur_px.is_finite() {
        (blur_px * 2.0).ceil() as i32
    } else {
        0
    };
    let x0 = vis_x0.saturating_sub(margin).clamp(0, screen[0]);
    let y0 = vis_y0.saturating_sub(margin).clamp(0, screen[1]);
    let x1 = vis_x1.saturating_add(margin).clamp(0, screen[0]);
    let y1 = vis_y1.saturating_add(margin).clamp(0, screen[1]);
    let w = x1 - x0;
    let h = y1 - y0;
    (w > 0 && h > 0).then_some([x0, y0, w, h])
}

/// The callback's work: copy, halve, blur, recolour, lay back.
unsafe fn draw(
    info: &egui::PaintCallbackInfo,
    gl: &Arc<glow::Context>,
    backdrop: &Backdrop,
    corners: CornerRadius,
    opacity: f32,
) {
    let ppp = info.pixels_per_point;
    let [screen_w, screen_h] = info.screen_size_px.map(|v| v as i32);
    // The box as the window has it (its corners), and the part of it on
    // screen, which is what is copied.
    let r = info.viewport;
    let bounds = [
        r.min.x * ppp,
        screen_h as f32 - r.max.y * ppp,
        r.width() * ppp,
        r.height() * ppp,
    ];
    let region = info.viewport_in_pixels();
    let clip = info.clip_rect_in_pixels();
    let region_px = [
        region.left_px,
        region.from_bottom_px,
        region.width_px,
        region.height_px,
    ];
    let clip_px = [
        clip.left_px,
        clip.from_bottom_px,
        clip.width_px,
        clip.height_px,
    ];
    let blur_px = backdrop.blur * ppp;
    let Some([vis_x, vis_y, vis_w, vis_h]) =
        visible_region(region_px, clip_px, [screen_w, screen_h])
    else {
        return;
    };
    let Some([copy_x, copy_y, copy_w, copy_h]) =
        crop_region(region_px, clip_px, [screen_w, screen_h], blur_px)
    else {
        return;
    };
    let _timer = crate::luna::ui_stats::time_backdrop_pass();
    GPU.with(|cell| {
        let mut all = cell.borrow_mut();
        let Some(gpu) = all
            .get_or_insert_with(gl, || unsafe { Gpu::new(gl) })
            .as_mut()
        else {
            return;
        };
        let size = [copy_w, copy_h];
        let (halvings, sigma) = if blur_px >= 0.5 {
            plan(blur_px, size)
        } else {
            (0, 0.0)
        };
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(gpu.vao));
            gl.active_texture(glow::TEXTURE0);
            // The window's pixels under the visible cropped box.
            let Some(src) = gpu.level(gl, 0, size) else {
                return restore(gl);
            };
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(src.fbo));
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
            gl.blit_framebuffer(
                copy_x,
                copy_y,
                copy_x + size[0],
                copy_y + size[1],
                0,
                0,
                size[0],
                size[1],
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            gl.use_program(Some(gpu.pass.program));
            // Halve it while the blur is wide.
            let (mut tex, mut at) = (src, size);
            for i in 1..=halvings as usize {
                let next = [(at[0] + 1) / 2, (at[1] + 1) / 2];
                let Some(dst) = gpu.level(gl, i, next) else {
                    return restore(gl);
                };
                gpu.run(gl, (tex, at), (dst, next), [0.0, 0.0], &[1.0]);
                (tex, at) = (dst, next);
            }
            if sigma >= 0.3 {
                let (weights, len) = gaussian_weights(sigma);
                let Some(mid) = Gpu::grow(gl, &mut gpu.scratch, at) else {
                    return restore(gl);
                };
                gpu.run(gl, (tex, at), (mid, at), [1.0, 0.0], &weights[..len]);
                gpu.run(gl, (mid, at), (tex, at), [0.0, 1.0], &weights[..len]);
            }
            // Into the window, inside the box's corners.
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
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
            let c = &gpu.composite;
            gl.use_program(Some(c.program));
            gl.bind_texture(glow::TEXTURE_2D, Some(tex.texture));
            let ndc = |x: f32, y: f32| {
                [
                    x / screen_w as f32 * 2.0 - 1.0,
                    y / screen_h as f32 * 2.0 - 1.0,
                ]
            };
            // Composite only over the visible box (padded by 1 px for rounded-edge
            // anti-aliasing) while `u_region` maps fragment coords into the
            // margin-expanded blurred copy.
            let qx0 = vis_x.saturating_sub(1).clamp(0, screen_w);
            let qy0 = vis_y.saturating_sub(1).clamp(0, screen_h);
            let qx1 = vis_x
                .saturating_add(vis_w)
                .saturating_add(1)
                .clamp(0, screen_w);
            let qy1 = vis_y
                .saturating_add(vis_h)
                .saturating_add(1)
                .clamp(0, screen_h);
            let lo = ndc(qx0 as f32, qy0 as f32);
            let hi = ndc(qx1 as f32, qy1 as f32);
            gl.uniform_4_f32(c.quad.as_ref(), lo[0], lo[1], hi[0], hi[1]);
            gl.uniform_1_i32(c.tex.as_ref(), 0);
            gl.uniform_2_f32(c.tex_size.as_ref(), tex.size[0] as f32, tex.size[1] as f32);
            gl.uniform_2_f32(c.src_size.as_ref(), at[0] as f32, at[1] as f32);
            gl.uniform_4_f32(
                c.region.as_ref(),
                copy_x as f32,
                copy_y as f32,
                size[0] as f32,
                size[1] as f32,
            );
            gl.uniform_4_f32(
                c.bounds.as_ref(),
                bounds[0],
                bounds[1],
                bounds[2],
                bounds[3],
            );
            // GL's y runs up: bottom left, bottom right, top right, top left.
            gl.uniform_4_f32(
                c.radii.as_ref(),
                f32::from(corners.sw) * ppp,
                f32::from(corners.se) * ppp,
                f32::from(corners.ne) * ppp,
                f32::from(corners.nw) * ppp,
            );
            gl.uniform_1_f32(c.opacity.as_ref(), opacity.clamp(0.0, 1.0));
            let mut rows = [0.0f32; MAX_STEPS * 12];
            for (i, m) in backdrop.rows.iter().take(MAX_STEPS).enumerate() {
                rows[i * 12..i * 12 + 12].copy_from_slice(m);
            }
            gl.uniform_1_i32(c.steps.as_ref(), backdrop.rows.len().min(MAX_STEPS) as i32);
            gl.uniform_4_f32_slice(c.rows.as_ref(), &rows);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            restore(gl);
        }
    });
}

/// Draws a cached offscreen `filter: blur(sigma)` pass for an element box.
/// Steady-state frames hit the bounded LRU FBO cache and emit a single
/// composite quad with zero blit or Gaussian blur work.
unsafe fn draw_element_blur(
    info: &egui::PaintCallbackInfo,
    gl: &Arc<glow::Context>,
    sigma_pts: f32,
    corners: CornerRadius,
    opacity: f32,
    key_hash: u64,
    style_hash: u64,
) {
    let ppp = info.pixels_per_point;
    let [screen_w, screen_h] = info.screen_size_px.map(|v| v as i32);
    let r = info.viewport;
    let bounds = [
        r.min.x * ppp,
        screen_h as f32 - r.max.y * ppp,
        r.width() * ppp,
        r.height() * ppp,
    ];
    let region = info.viewport_in_pixels();
    let clip = info.clip_rect_in_pixels();
    let region_px = [
        region.left_px,
        region.from_bottom_px,
        region.width_px,
        region.height_px,
    ];
    let clip_px = [
        clip.left_px,
        clip.from_bottom_px,
        clip.width_px,
        clip.height_px,
    ];
    let blur_px = sigma_pts * ppp;
    let Some([vis_x, vis_y, vis_w, vis_h]) =
        visible_region(region_px, clip_px, [screen_w, screen_h])
    else {
        return;
    };
    let Some([copy_x, copy_y, copy_w, copy_h]) =
        crop_region(region_px, clip_px, [screen_w, screen_h], blur_px * 0.5)
    else {
        return;
    };
    let _timer = crate::luna::ui_stats::time_backdrop_pass();
    let size = [copy_w, copy_h];
    let cache_key = BlurCacheKey::new(key_hash, size, blur_px, style_hash);

    GPU.with(|cell| {
        let mut all = cell.borrow_mut();
        let Some(gpu) = all
            .get_or_insert_with(gl, || unsafe { Gpu::new(gl) })
            .as_mut()
        else {
            return;
        };
        unsafe {
            gpu.sync_blur_cache_gen(gl);
            gl.bind_vertex_array(Some(gpu.vao));
            gl.active_texture(glow::TEXTURE0);

            let entry = if let Some(hit) = gpu.blur_cache.get_mut(cache_key) {
                *hit
            } else {
                gl.disable(glow::SCISSOR_TEST);
                gl.disable(glow::BLEND);
                let (halvings, sigma) = if blur_px >= 0.5 {
                    plan(blur_px, size)
                } else {
                    (0, 0.0)
                };
                let Some(src) = gpu.level(gl, 0, size) else {
                    return restore(gl);
                };
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(src.fbo));
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
                gl.blit_framebuffer(
                    copy_x,
                    copy_y,
                    copy_x + size[0],
                    copy_y + size[1],
                    0,
                    0,
                    size[0],
                    size[1],
                    glow::COLOR_BUFFER_BIT,
                    glow::NEAREST,
                );
                gl.use_program(Some(gpu.pass.program));
                let (mut tex, mut at) = (src, size);
                for i in 1..=halvings as usize {
                    let next = [(at[0] + 1) / 2, (at[1] + 1) / 2];
                    let Some(dst) = gpu.level(gl, i, next) else {
                        return restore(gl);
                    };
                    gpu.run(gl, (tex, at), (dst, next), [0.0, 0.0], &[1.0]);
                    (tex, at) = (dst, next);
                }
                if sigma >= 0.3 {
                    let (weights, len) = gaussian_weights(sigma);
                    let Some(mid) = Gpu::grow(gl, &mut gpu.scratch, at) else {
                        return restore(gl);
                    };
                    gpu.run(gl, (tex, at), (mid, at), [1.0, 0.0], &weights[..len]);
                    gpu.run(gl, (mid, at), (tex, at), [0.0, 1.0], &weights[..len]);
                }
                let bytes = (at[0] as usize)
                    .saturating_mul(at[1] as usize)
                    .saturating_mul(4);
                if bytes <= MAX_BLUR_CACHE_BYTES
                    && let Some(cached_target) = Gpu::alloc_exact_target(gl, at)
                {
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(tex.fbo));
                    gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(cached_target.fbo));
                    gl.blit_framebuffer(
                        0,
                        0,
                        at[0],
                        at[1],
                        0,
                        0,
                        at[0],
                        at[1],
                        glow::COLOR_BUFFER_BIT,
                        glow::NEAREST,
                    );
                    let created = BlurFboEntry {
                        target: cached_target,
                        src_size: at,
                    };
                    for old in gpu.blur_cache.insert(cache_key, created, bytes) {
                        Gpu::delete_target(gl, old.target);
                    }
                    created
                } else {
                    BlurFboEntry {
                        target: tex,
                        src_size: at,
                    }
                }
            };

            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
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
            let c = &gpu.composite;
            gl.use_program(Some(c.program));
            gl.bind_texture(glow::TEXTURE_2D, Some(entry.target.texture));
            let ndc = |x: f32, y: f32| {
                [
                    x / screen_w as f32 * 2.0 - 1.0,
                    y / screen_h as f32 * 2.0 - 1.0,
                ]
            };
            let qx0 = vis_x.saturating_sub(1).clamp(0, screen_w);
            let qy0 = vis_y.saturating_sub(1).clamp(0, screen_h);
            let qx1 = vis_x
                .saturating_add(vis_w)
                .saturating_add(1)
                .clamp(0, screen_w);
            let qy1 = vis_y
                .saturating_add(vis_h)
                .saturating_add(1)
                .clamp(0, screen_h);
            let lo = ndc(qx0 as f32, qy0 as f32);
            let hi = ndc(qx1 as f32, qy1 as f32);
            gl.uniform_4_f32(c.quad.as_ref(), lo[0], lo[1], hi[0], hi[1]);
            gl.uniform_1_i32(c.tex.as_ref(), 0);
            gl.uniform_2_f32(
                c.tex_size.as_ref(),
                entry.target.size[0] as f32,
                entry.target.size[1] as f32,
            );
            gl.uniform_2_f32(
                c.src_size.as_ref(),
                entry.src_size[0] as f32,
                entry.src_size[1] as f32,
            );
            gl.uniform_4_f32(
                c.region.as_ref(),
                copy_x as f32,
                copy_y as f32,
                size[0] as f32,
                size[1] as f32,
            );
            gl.uniform_4_f32(
                c.bounds.as_ref(),
                bounds[0],
                bounds[1],
                bounds[2],
                bounds[3],
            );
            gl.uniform_4_f32(
                c.radii.as_ref(),
                f32::from(corners.sw) * ppp,
                f32::from(corners.se) * ppp,
                f32::from(corners.ne) * ppp,
                f32::from(corners.nw) * ppp,
            );
            gl.uniform_1_f32(c.opacity.as_ref(), opacity.clamp(0.0, 1.0));
            gl.uniform_1_i32(c.steps.as_ref(), 0);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            restore(gl);
        }
    });
}

/// What egui_glow does not set again after a callback.
unsafe fn restore(gl: &glow::Context) {
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.bind_vertex_array(None);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_parses_into_its_blur_and_colour_rows() {
        let b = Backdrop::parse("blur(.8em) brightness(.75) saturate(1.1)").expect("a filter");
        assert!((b.blur - 11.2).abs() < 1e-3, "{}", b.blur);
        assert_eq!(b.rows.len(), 2);
        assert!((b.rows[0][0] - 0.75).abs() < 1e-6);
        assert_eq!(Backdrop::parse("none"), None);
        assert_eq!(Backdrop::parse("blur(0px) brightness(1)"), None);
        assert_eq!(Backdrop::parse("blur(3px)").map(|b| b.rows.len()), Some(0));
    }

    #[test]
    fn a_wide_blur_is_worked_smaller() {
        // 3 px stays at its size; 11.2 px at 2x is halved twice.
        assert_eq!(plan(3.0, [400, 400]).0, 0);
        let (halvings, left) = plan(22.4, [400, 1000]);
        assert_eq!(halvings, 3);
        assert!(left > 2.0 && left <= 3.0, "{left}");
        // A thin box is not halved below a few texels.
        assert_eq!(plan(40.0, [400, 10]).0, 1);
        let w = gaussian(2.0);
        let total = w[0] + 2.0 * w[1..].iter().sum::<f32>();
        assert!((total - 1.0).abs() < 1e-5);
    }

    #[test]
    fn backdrop_parse_cached_hits_and_gaussian_weights_allocate_zero() {
        let spec = "blur(.8em) brightness(.75) saturate(1.1)";
        let a = Backdrop::parse_cached(spec).expect("parsed backdrop");
        let b = Backdrop::parse_cached(spec).expect("cached backdrop hit");
        assert!(Arc::ptr_eq(&a, &b));
        assert!(Backdrop::parse_cached("none").is_none());

        #[cfg(feature = "demo")]
        {
            let before = crate::bench::thread_allocations();
            let _ = std::hint::black_box(Backdrop::parse_cached("none"));
            let _ = std::hint::black_box(Backdrop::parse_cached(spec));
            let _ = std::hint::black_box(gaussian_weights(2.5));
            let after = crate::bench::thread_allocations();
            assert_eq!(
                after - before,
                0,
                "expected zero heap allocs on backdrop fast paths"
            );
        }
    }

    #[test]
    fn crop_region_clamps_tall_scrolled_boxes_to_clip_plus_blur_margin_and_screen() {
        // Tall 5000px box scrolled vertically inside a 600px viewport clip on a 1200x800 screen.
        let cropped = crop_region(
            [100, -2000, 400, 5000],
            [100, 100, 400, 600],
            [1200, 800],
            10.0,
        )
        .expect("visible intersection");
        // Margin is ceil(10 * 2) = 20px on all four sides -> [100..500, 100..700]
        // expands to [80..520, 80..720] so edge blur taps sample real neighbors.
        assert_eq!(cropped, [80, 80, 440, 640]);
        assert!(cropped[0] >= 0 && cropped[1] >= 0);
        assert!(cropped[0] + cropped[2] <= 1200 && cropped[1] + cropped[3] <= 800);

        // Thin 32px glass pill expands beyond its own bounds by ceil(blur * 2.0)
        // on every edge, preventing edge streaking while clamping to screen.
        let pill = crop_region([200, 300, 140, 32], [0, 0, 1200, 800], [1200, 800], 12.5)
            .expect("visible pill");
        // ceil(12.5 * 2.0) = 25px margin on all four sides.
        assert_eq!(pill, [175, 275, 190, 82]);

        // Clamps strictly to screen bounds even when visible box + blur margin exceeds screen.
        let edge = crop_region([0, 0, 1400, 1000], [0, 0, 1200, 800], [1200, 800], 20.0)
            .expect("screen clamped");
        assert_eq!(edge, [0, 0, 1200, 800]);

        // Zero blur adds no extra margin beyond the visible intersection.
        let sharp = crop_region([200, 300, 140, 32], [0, 0, 1200, 800], [1200, 800], 0.0)
            .expect("sharp backdrop");
        assert_eq!(sharp, [200, 300, 140, 32]);

        // Returns None when completely outside clip.
        assert_eq!(
            crop_region(
                [100, 750, 400, 200],
                [100, 100, 400, 500],
                [1200, 800],
                10.0
            ),
            None
        );
    }

    #[test]
    fn context_cache_prunes_dropped_contexts_and_matches_by_weak_ptr() {
        let mut cache: ContextCache<u32, usize> = ContextCache::new();
        let a = Arc::new(1u32);
        let b = Arc::new(2u32);
        *cache.get_or_insert_with(&a, || 10) += 1;
        assert_eq!(*cache.get_or_insert_with(&a, || 99), 11);
        assert_eq!(*cache.get_or_insert_with(&b, || 20), 20);
        assert_eq!(cache.entries.len(), 2);

        drop(a);
        // Next lookup prunes the dead Weak entry for `a`.
        assert_eq!(*cache.get_or_insert_with(&b, || 99), 20);
        assert_eq!(cache.entries.len(), 1);

        let c = Arc::new(3u32);
        assert_eq!(*cache.get_or_insert_with(&c, || 30), 30);
        assert_eq!(cache.entries.len(), 2);
    }

    #[test]
    fn blur_cache_key_quantizes_size_and_lru_evicts_by_count_and_vram_budget() {
        let k1 = BlurCacheKey::new(1, [99, 50], 10.0, 42);
        let k1_jitter = BlurCacheKey::new(1, [100, 52], 10.0, 42);
        assert_eq!(k1, k1_jitter, "4px quantization absorbs sub-pixel jitter");
        let k2 = BlurCacheKey::new(2, [100, 52], 10.0, 42);
        let k3 = BlurCacheKey::new(3, [100, 52], 10.0, 42);

        let mut lru: BoundedBlurLru<u32> = BoundedBlurLru::new(2, 1000);
        assert!(lru.insert(k1, 10, 400).is_empty());
        assert!(lru.insert(k2, 20, 400).is_empty());
        // Promote k1 so k2 becomes LRU.
        assert_eq!(lru.get_mut(k1).copied(), Some(10));
        // Inserting k3 evicts k2 (LRU) to stay within entry & byte caps.
        assert_eq!(lru.insert(k3, 30, 400), vec![20]);
        assert!(lru.get_mut(k2).is_none());
        assert_eq!(lru.get_mut(k1).copied(), Some(10));
        assert_eq!(lru.get_mut(k3).copied(), Some(30));

        // Oversized entry exceeding byte cap is rejected without evicting valid entries.
        let k_big = BlurCacheKey::new(4, [2000, 2000], 12.0, 99);
        let evicted = lru.insert(k_big, 99, 5000);
        assert_eq!(evicted, vec![99]);
        assert_eq!(lru.total_bytes, 800);
        assert_eq!(lru.get_mut(k1).copied(), Some(10));
        assert_eq!(lru.get_mut(k3).copied(), Some(30));
    }
}
