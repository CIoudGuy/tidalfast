//! A theme's preview: a crisp miniature of Tidalfast as the theme paints it.
//!
//! Both built-in native themes and community TidaLuna `.css` themes go through
//! the same native pipeline (`importer::import_css` -> `from_native` ->
//! cached HiDPI software rasterizer), so marketplace cards and Theme Studio
//! tiles reflect the real palette, multi-layer gradients, crisp 2D starfields,
//! frosted glass, floating chrome, and sharp borders/corners.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use egui::{Color32, ColorImage, CornerRadius, Rect, TextureHandle, TextureOptions};
use serde::{Deserialize, Serialize};

use crate::native_theme::boxes::BoxSpec;
use crate::native_theme::{
    BackgroundLayer, BackgroundSpec, BorderStyle, ImportReport, MAX_BG_LAYERS, NativeTheme,
    PlayerBarStyle, RegionKind, ResolvedRegion, SidebarStyle, ThemeMode,
};
use crate::theme::Palette;

use super::plugin_dom::{Extent, PageLayer, RadialSize};
use super::theme_gradient::Angled;

/// What a preview paints, for one app theme (Dark or Light).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemePreview {
    pub dark: bool,
    pub window: Color32,
    /// The page's colour and picture layers (gradients, `url()`), bottom
    /// first, over the window.
    pub layers: Vec<PageLayer>,
    pub sidebar: Color32,
    pub main: Color32,
    pub bar: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub accent: Color32,
    pub hairline: Color32,
    /// A floating player bar: side and bottom gap, corner radius, in
    /// points of a 1400 x 900 window.
    pub bar_float: Option<[f32; 3]>,
    /// A sidebar card: top and bottom gap, corner radius.
    pub side_float: Option<[f32; 2]>,
    /// Whether any of the theme's rules apply in this app theme: false
    /// when every rule sits under the other `prefers-color-scheme` (the
    /// adaptive Cotton Candy files, Tidal Light), and in previews saved
    /// before this was recorded.
    #[serde(default)]
    pub styled: bool,
    /// Optional themed card fill for mini album/shortcut cards.
    #[serde(default)]
    pub card: Option<Color32>,
    /// Optional topbar fill strip for the miniature header.
    #[serde(default)]
    pub topbar: Option<Color32>,
    /// Optional card corner radius in UI points (`Some(0.0)` for sharp).
    #[serde(default)]
    pub corner_r: Option<f32>,
    /// Optional explicit crisp/subtle/accent border colour.
    #[serde(default)]
    pub border: Option<Color32>,
    /// The lines of the sidebar, the player bar and the cards: clear where
    /// the theme has lines but not there, `None` in a theme without any.
    #[serde(default)]
    pub lines: [Option<Color32>; 3],
    /// The text, the second lines and the accent on the sidebar, the player
    /// bar, the top bar and the cards, where they are not the page's.
    #[serde(default)]
    pub inks: [Option<[Color32; 3]>; 4],
    /// The sidebar's entries where the theme gives them a look: the box and
    /// the words of an idle one and of the open page's, and how round they
    /// are, of a half circle.
    #[serde(default)]
    pub entries: Option<([[Color32; 2]; 2], f32)>,
    /// Whether any chrome region uses frosted glass blur/translucency.
    #[serde(default)]
    pub has_glass: bool,
    /// Per-region glass flags so solid panes do not get glass rims.
    #[serde(default)]
    pub side_glass: bool,
    #[serde(default)]
    pub bar_glass: bool,
    #[serde(default)]
    pub topbar_glass: bool,
    #[serde(default)]
    pub card_glass: bool,
    /// Whether this theme is a pure-glass overlay with no custom canvas colours.
    #[serde(default)]
    pub pure_glass: bool,
    /// Whether this theme uses monospace typography (terminal cue in miniature).
    #[serde(default)]
    pub is_mono: bool,
    /// Whether docked sharp panes should render full 4-sided crisp frame borders.
    #[serde(default)]
    pub crisp_boxed: bool,
    /// Whether a floating sidebar sits flush against the left edge (`0 R R 0`).
    #[serde(default)]
    pub side_flush_left: bool,
}

/// The preview in Dark (`[0]`) and in Light (`[1]`).
pub type Previews = [ThemePreview; 2];

/// Both previews of a theme's CSS, compiled once through the native CSS
/// importer so `:root`-only token themes and multi-layer backgrounds render
/// their true look.
pub fn resolve_both(css: &str) -> Previews {
    if !strip_comments(css).contains('{') {
        return [default_preview(true, false), default_preview(false, false)];
    }
    let (theme, report) =
        crate::native_theme::importer::import_css("preview".into(), String::new(), None, None, css);
    if has_no_active_rules(&report) {
        return [default_preview(true, false), default_preview(false, false)];
    }
    [from_native(&theme, true), from_native(&theme, false)]
}

/// The preview in the app's Dark (`light` false) or Light.
pub fn resolve(css: &str, light: bool) -> ThemePreview {
    let [dark_p, light_p] = resolve_both(css);
    if light { light_p } else { dark_p }
}

/// The app theme a theme shows in when it shows in only one: `Some(true)`
/// for a theme whose rules all apply only in Light (`@media
/// (prefers-color-scheme: light)`), `Some(false)` for Dark only, `None`
/// when it shows in both (or in neither, or the previews do not say).
pub fn only_in(previews: &Previews) -> Option<bool> {
    match (previews[0].styled, previews[1].styled) {
        (false, true) => Some(true),
        (true, false) => Some(false),
        _ => None,
    }
}

/// The window the theme's lengths are read in.
const VIEW: [f32; 2] = [1400.0, 900.0];

fn has_no_active_rules(report: &ImportReport) -> bool {
    report
        .warnings
        .iter()
        .any(|w| w.contains("no active CSS rules"))
}

/// Text without `/* comments */`.
fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(a) = rest.find("/*") {
        out.push_str(&rest[..a]);
        match rest[a + 2..].find("*/") {
            Some(b) => rest = &rest[a + 2 + b + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn over(c: Color32, under: Color32) -> Color32 {
    let a = f32::from(c.a()) / 255.0;
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let [ur, ug, ub, _] = under.to_srgba_unmultiplied();
    let mix = |x: u8, y: u8| (f32::from(y) + (f32::from(x) - f32::from(y)) * a).round() as u8;
    Color32::from_rgb(mix(r, ur), mix(g, ug), mix(b, ub))
}

fn default_preview(dark: bool, styled: bool) -> ThemePreview {
    let p = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let bar = if p.tidal_dark() {
        Color32::from_rgb(30, 30, 30)
    } else {
        p.panel
    };
    // Calm neutral TIDAL swatch for unthemed defaults instead of loud #33FFEE.
    let neutral_accent = if dark {
        Color32::from_rgb(228, 228, 231)
    } else {
        Color32::from_rgb(24, 24, 27)
    };
    ThemePreview {
        dark: p.dark,
        window: p.window,
        layers: Vec::new(),
        sidebar: p.panel,
        main: p.window,
        bar,
        text: p.text,
        secondary: p.secondary,
        accent: neutral_accent,
        hairline: p.hairline(),
        bar_float: None,
        side_float: None,
        styled,
        card: Some(p.surface),
        topbar: Some(p.panel),
        corner_r: Some(10.0),
        border: None,
        lines: [None; 3],
        inks: [None; 4],
        entries: None,
        has_glass: false,
        side_glass: false,
        bar_glass: false,
        topbar_glass: false,
        card_glass: false,
        pure_glass: false,
        is_mono: false,
        crisp_boxed: false,
        side_flush_left: false,
    }
}

fn region_preview_fill(reg: &ResolvedRegion, fallback: Color32) -> Color32 {
    if reg.has_glass() && reg.fill.a() < 24 {
        reg.fallback_fill.unwrap_or(fallback)
    } else {
        reg.fill
    }
}

fn pure_glass_backdrop_layers(dark: bool) -> Vec<PageLayer> {
    if dark {
        vec![
            PageLayer::Angled(Angled {
                stops: vec![
                    (0.0, Color32::from_rgb(0x11, 0x16, 0x26)),
                    (0.55, Color32::from_rgb(0x0D, 0x10, 0x1A)),
                    (1.0, Color32::from_rgb(0x16, 0x12, 0x24)),
                ],
                angle: 135.0,
                spin: None,
                size: [1.0, 1.0],
                position: [0.5, 0.5],
                lengths: None,
                oklab: true,
            }),
            PageLayer::Radial {
                center: [0.22, 0.25],
                stops: vec![
                    Color32::from_rgba_unmultiplied(0x48, 0x95, 0xEF, 54),
                    Color32::TRANSPARENT,
                ],
                at: vec![0.0, 1.0],
                ellipse: false,
                size: RadialSize::FarthestCorner,
                extent: Some([Extent::Frac(0.55), Extent::Frac(0.55)]),
                repeating: false,
                lengths: None,
            },
            PageLayer::Radial {
                center: [0.82, 0.78],
                stops: vec![
                    Color32::from_rgba_unmultiplied(0x2D, 0xD4, 0xBF, 46),
                    Color32::TRANSPARENT,
                ],
                at: vec![0.0, 1.0],
                ellipse: false,
                size: RadialSize::FarthestCorner,
                extent: Some([Extent::Frac(0.55), Extent::Frac(0.55)]),
                repeating: false,
                lengths: None,
            },
        ]
    } else {
        vec![
            PageLayer::Angled(Angled {
                stops: vec![
                    (0.0, Color32::from_rgb(0xDF, 0xEB, 0xFB)),
                    (0.55, Color32::from_rgb(0xF2, 0xF5, 0xFA)),
                    (1.0, Color32::from_rgb(0xEC, 0xE2, 0xFB)),
                ],
                angle: 135.0,
                spin: None,
                size: [1.0, 1.0],
                position: [0.5, 0.5],
                lengths: None,
                oklab: true,
            }),
            PageLayer::Radial {
                center: [0.22, 0.24],
                stops: vec![
                    Color32::from_rgba_unmultiplied(0x38, 0xBD, 0xF8, 44),
                    Color32::TRANSPARENT,
                ],
                at: vec![0.0, 1.0],
                ellipse: false,
                size: RadialSize::FarthestCorner,
                extent: Some([Extent::Frac(0.55), Extent::Frac(0.55)]),
                repeating: false,
                lengths: None,
            },
        ]
    }
}

/// Build a [`ThemePreview`] directly from a [`NativeTheme`] so built-in
/// presets, custom themes, and imported CSS themes share one preview pipeline.
pub fn from_native(theme: &NativeTheme, dark: bool) -> ThemePreview {
    let Some(resolved) = crate::native_theme::resolve::resolve(theme, dark, 0) else {
        return default_preview(dark, theme.id == crate::native_theme::presets::DEFAULT_ID);
    };
    let p = &resolved.palette;
    let (window, mut layers) = native_bg_layers(&resolved.background, p.window);
    let side_reg = resolved.region(RegionKind::Sidebar);
    let bar_reg = resolved.region(RegionKind::PlayerBar);
    let top_reg = resolved.region(RegionKind::Topbar);
    let card_reg = resolved.region(RegionKind::Cards);
    let side_glass = side_reg.has_glass();
    let bar_glass = bar_reg.has_glass();
    let topbar_glass = top_reg.has_glass();
    let card_glass = card_reg.has_glass();
    let has_glass = side_glass || bar_glass || topbar_glass || card_glass;
    let pure_glass = !p.themed && !resolved.has_canvas_bg && has_glass;
    if pure_glass && layers.is_empty() {
        layers = pure_glass_backdrop_layers(p.dark);
    }
    let painted = !layers.is_empty();
    let sidebar = if side_reg.has_fill || side_glass {
        region_preview_fill(side_reg, p.panel)
    } else if painted {
        p.panel.gamma_multiply(0.45)
    } else {
        p.panel
    };
    let main_base = resolved.main_surface_fill();
    let main = if pure_glass {
        Color32::TRANSPARENT
    } else if painted && main_base.a() >= 240 {
        main_base.gamma_multiply(0.25)
    } else {
        main_base
    };
    let bar_fallback = if p.tidal_dark() {
        Color32::from_rgb(30, 30, 30)
    } else {
        p.panel
    };
    let bar = if bar_reg.has_fill || bar_glass {
        region_preview_fill(bar_reg, bar_fallback)
    } else {
        bar_fallback
    };
    let card = if card_reg.has_fill || card_glass {
        Some(region_preview_fill(card_reg, p.surface))
    } else if painted {
        Some(p.surface.gamma_multiply(0.55))
    } else {
        Some(p.surface)
    };
    let topbar = if top_reg.has_fill || topbar_glass {
        Some(region_preview_fill(top_reg, p.panel))
    } else if painted {
        Some(p.window.gamma_multiply(0.32))
    } else {
        Some(p.panel)
    };
    let bar_float = match resolved.player_bar {
        PlayerBarStyle::Floating {
            margin_x,
            margin_bottom,
            radius,
            ..
        } => Some([margin_x * 2.0, margin_bottom, f32::from(radius)]),
        PlayerBarStyle::Docked => None,
    };
    let side_float = match resolved.sidebar {
        SidebarStyle::Floating { margin, radius, .. } => Some([margin * 1.5, f32::from(radius)]),
        SidebarStyle::Docked => None,
    };
    let styled = match theme.mode {
        ThemeMode::Dark | ThemeMode::Light => true,
        ThemeMode::Adaptive => {
            if dark {
                theme.dark.is_some()
            } else {
                theme.light.is_some()
            }
        }
    };
    let accent = if pure_glass {
        if p.dark {
            Color32::from_rgb(228, 228, 231)
        } else {
            Color32::from_rgb(24, 24, 27)
        }
    } else {
        p.accent
    };
    let crisp_boxed =
        resolved.corners.card <= 0.5 && matches!(resolved.border_style, BorderStyle::Crisp);
    let inks = [
        RegionKind::Sidebar,
        RegionKind::PlayerBar,
        RegionKind::Topbar,
        RegionKind::Cards,
    ]
    .map(|kind| {
        let on = resolved.palette_on(kind, p, None);
        let own = if on.accent == p.accent {
            accent
        } else {
            on.accent
        };
        let words = [on.text, on.secondary, own];
        (words != [p.text, p.secondary, accent]).then_some(words)
    });
    let entries = resolved.boxes.entries.map(|e| {
        // An entry is 40 points high and round by 12.
        let of = |b: BoxSpec| [b.fill.unwrap_or_default(), b.ink.unwrap_or(p.text)];
        let round = e.open.radius.unwrap_or(12.0) / 20.0;
        ([of(e.idle), of(e.open)], round.clamp(0.0, 1.0))
    });
    let lines = [
        RegionKind::Sidebar,
        RegionKind::PlayerBar,
        RegionKind::Cards,
    ]
    .map(|kind| {
        let line = resolved.border_of(kind).map(|b| b.color);
        line.or(resolved.border.map(|_| Color32::TRANSPARENT))
    });
    ThemePreview {
        dark: p.dark,
        window,
        layers,
        sidebar,
        main,
        bar,
        text: p.text,
        secondary: p.secondary,
        accent,
        hairline: p.hairline(),
        bar_float,
        side_float,
        styled,
        card,
        topbar,
        corner_r: Some(resolved.corners.card),
        border: resolved.border.map(|b| b.color),
        lines,
        inks,
        entries,
        has_glass,
        side_glass,
        bar_glass,
        topbar_glass,
        card_glass,
        pure_glass,
        is_mono: resolved.is_monospaced(),
        crisp_boxed,
        side_flush_left: resolved.sidebar_flush_left,
    }
}

fn native_bg_layers(bg: &BackgroundSpec, fallback: Color32) -> (Color32, Vec<PageLayer>) {
    match bg {
        BackgroundSpec::Solid(c) => {
            let base = if c.a() == 0 {
                fallback
            } else if c.a() == 255 {
                *c
            } else {
                over(*c, fallback)
            };
            (base, Vec::new())
        }
        BackgroundSpec::LinearGradient {
            angle_deg,
            stops,
            oklab,
        } => (
            fallback,
            vec![PageLayer::Angled(Angled {
                stops: stops.clone(),
                angle: *angle_deg,
                spin: None,
                size: [1.0, 1.0],
                position: [0.5, 0.5],
                lengths: None,
                oklab: *oklab,
            })],
        ),
        BackgroundSpec::RadialGradient {
            center,
            radius,
            stops,
        } => {
            let (at, colors): (Vec<f32>, Vec<Color32>) = stops.iter().copied().unzip();
            (
                fallback,
                vec![PageLayer::Radial {
                    center: *center,
                    stops: colors,
                    at,
                    ellipse: true,
                    size: RadialSize::FarthestCorner,
                    extent: Some([Extent::Frac(*radius), Extent::Frac(*radius)]),
                    repeating: false,
                    lengths: None,
                }],
            )
        }
        BackgroundSpec::Wallpaper { dim, tint, .. } => {
            let base = tint.map_or(fallback, |t| {
                let keep = (1.0 - dim.clamp(0.0, 0.9)).clamp(0.1, 1.0);
                over(t.gamma_multiply(keep), fallback)
            });
            (base, Vec::new())
        }
        BackgroundSpec::Layered { base, layers } => {
            let mut out = Vec::with_capacity(layers.len().min(MAX_BG_LAYERS));
            for l in layers.iter().take(MAX_BG_LAYERS) {
                match l {
                    BackgroundLayer::Linear {
                        angle_deg,
                        stops,
                        oklab,
                    } => out.push(PageLayer::Angled(Angled {
                        stops: stops.clone(),
                        angle: *angle_deg,
                        spin: None,
                        size: [1.0, 1.0],
                        position: [0.5, 0.5],
                        lengths: None,
                        oklab: *oklab,
                    })),
                    BackgroundLayer::Radial {
                        center,
                        radius,
                        stops,
                        is_circle,
                    } => {
                        let (at, colors): (Vec<f32>, Vec<Color32>) = stops.iter().copied().unzip();
                        out.push(PageLayer::Radial {
                            center: *center,
                            stops: colors,
                            at,
                            ellipse: !*is_circle,
                            size: RadialSize::FarthestCorner,
                            extent: Some([Extent::Frac(radius[0]), Extent::Frac(radius[1])]),
                            repeating: false,
                            lengths: None,
                        });
                    }
                    BackgroundLayer::Dots {
                        spacing,
                        spacing_y,
                        radius,
                        color,
                        offset,
                    } => {
                        let sp_x = spacing.max(4.0);
                        let sp_y = spacing_y.unwrap_or(sp_x).max(4.0);
                        out.push(PageLayer::Dot {
                            at: [
                                offset[0].rem_euclid(sp_x) / sp_x,
                                offset[1].rem_euclid(sp_y) / sp_y,
                            ],
                            radius: *radius,
                            color: *color,
                            tile: Some([sp_x, sp_y]),
                        });
                    }
                    BackgroundLayer::Wallpaper { .. } => {}
                }
            }
            let win = if base.a() == 0 {
                fallback
            } else if base.a() == 255 {
                *base
            } else {
                over(*base, fallback)
            };
            (win, out)
        }
    }
}

// ---------------------------------------------------------------- painting

/// Maximum number of rasterized miniature textures kept per egui context
/// (enough for all built-ins + marketplace catalogue without VRAM bloat).
const PREVIEW_CACHE_CAP: usize = 96;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    hash: u64,
    bucket: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct NativeKey {
    id_hash: u64,
    revision: u64,
    dark: bool,
    bucket: u8,
}

struct CachedTex {
    tex: TextureHandle,
    last_used: u64,
}

#[derive(Default)]
struct PreviewTexCache {
    tick: u64,
    textures: std::collections::HashMap<CacheKey, CachedTex>,
    native_keys: std::collections::HashMap<NativeKey, u64>,
}

impl PreviewTexCache {
    fn get_or_build(
        &mut self,
        ctx: &egui::Context,
        key: CacheKey,
        preview: &ThemePreview,
    ) -> TextureHandle {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        if let Some(entry) = self.textures.get_mut(&key) {
            entry.last_used = tick;
            return entry.tex.clone();
        }
        if self.textures.len() >= PREVIEW_CACHE_CAP
            && let Some(oldest) = self
                .textures
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| *k)
        {
            self.textures.remove(&oldest);
        }
        let (w, h) = bucket_dims(key.bucket);
        let image = rasterize_preview(preview, w, h);
        let name = format!("theme-preview-{:016x}-{}", key.hash, key.bucket);
        let tex = ctx.load_texture(name, image, TextureOptions::LINEAR);
        self.textures.insert(
            key,
            CachedTex {
                tex: tex.clone(),
                last_used: tick,
            },
        );
        tex
    }
}

fn cache_for(ctx: &egui::Context) -> std::sync::Arc<std::sync::Mutex<PreviewTexCache>> {
    let id = egui::Id::new("tidalfast-theme-preview-tex-cache");
    if let Some(c) =
        ctx.data(|d| d.get_temp::<std::sync::Arc<std::sync::Mutex<PreviewTexCache>>>(id))
    {
        return c;
    }
    let fresh = std::sync::Arc::new(std::sync::Mutex::new(PreviewTexCache::default()));
    ctx.data_mut(|d| d.insert_temp(id, fresh.clone()));
    fresh
}

/// Drops cached miniature textures (e.g. after a major theme store reset).
pub fn invalidate_texture_cache(ctx: &egui::Context) {
    let id = egui::Id::new("tidalfast-theme-preview-tex-cache");
    ctx.data_mut(|d| d.remove_temp::<std::sync::Arc<std::sync::Mutex<PreviewTexCache>>>(id));
}

fn size_bucket(rect: Rect) -> u8 {
    if rect.width() <= 130.0 { 0 } else { 1 }
}

fn bucket_dims(bucket: u8) -> (usize, usize) {
    match bucket {
        0 => (160, 104),
        _ => (320, 150),
    }
}

fn hash_f32(h: &mut impl Hasher, v: f32) {
    v.to_bits().hash(h);
}

fn hash_color(h: &mut impl Hasher, c: Color32) {
    c.to_array().hash(h);
}

fn hash_opt_color(h: &mut impl Hasher, c: Option<Color32>) {
    match c {
        Some(col) => {
            1u8.hash(h);
            hash_color(h, col);
        }
        None => 0u8.hash(h),
    }
}

fn hash_preview(p: &ThemePreview) -> u64 {
    let mut h = DefaultHasher::new();
    p.dark.hash(&mut h);
    hash_color(&mut h, p.window);
    hash_color(&mut h, p.sidebar);
    hash_color(&mut h, p.main);
    hash_color(&mut h, p.bar);
    hash_color(&mut h, p.text);
    hash_color(&mut h, p.secondary);
    hash_color(&mut h, p.accent);
    hash_color(&mut h, p.hairline);
    hash_opt_color(&mut h, p.card);
    hash_opt_color(&mut h, p.topbar);
    match p.corner_r {
        Some(r) => {
            1u8.hash(&mut h);
            hash_f32(&mut h, r);
        }
        None => 0u8.hash(&mut h),
    }
    hash_opt_color(&mut h, p.border);
    p.lines
        .iter()
        .for_each(|&line| hash_opt_color(&mut h, line));
    p.inks.hash(&mut h);
    if let Some((colours, round)) = p.entries {
        colours.hash(&mut h);
        hash_f32(&mut h, round);
    }
    p.has_glass.hash(&mut h);
    p.side_glass.hash(&mut h);
    p.bar_glass.hash(&mut h);
    p.topbar_glass.hash(&mut h);
    p.card_glass.hash(&mut h);
    p.pure_glass.hash(&mut h);
    p.is_mono.hash(&mut h);
    p.crisp_boxed.hash(&mut h);
    p.side_flush_left.hash(&mut h);
    if let Some([a, b, c]) = p.bar_float {
        1u8.hash(&mut h);
        hash_f32(&mut h, a);
        hash_f32(&mut h, b);
        hash_f32(&mut h, c);
    } else {
        0u8.hash(&mut h);
    }
    if let Some([a, b]) = p.side_float {
        1u8.hash(&mut h);
        hash_f32(&mut h, a);
        hash_f32(&mut h, b);
    } else {
        0u8.hash(&mut h);
    }
    p.layers.len().hash(&mut h);
    for layer in &p.layers {
        match layer {
            PageLayer::Url(u) => {
                0u8.hash(&mut h);
                u.url.hash(&mut h);
            }
            PageLayer::Color(c) => {
                1u8.hash(&mut h);
                hash_color(&mut h, *c);
            }
            PageLayer::Linear { stops, horizontal } => {
                2u8.hash(&mut h);
                horizontal.hash(&mut h);
                for c in stops {
                    hash_color(&mut h, *c);
                }
            }
            PageLayer::Angled(g) => {
                3u8.hash(&mut h);
                hash_f32(&mut h, g.angle);
                hash_f32(&mut h, g.size[0]);
                hash_f32(&mut h, g.size[1]);
                hash_f32(&mut h, g.position[0]);
                hash_f32(&mut h, g.position[1]);
                g.oklab.hash(&mut h);
                for (pos, c) in &g.stops {
                    hash_f32(&mut h, *pos);
                    hash_color(&mut h, *c);
                }
            }
            PageLayer::Conic(c) => {
                4u8.hash(&mut h);
                hash_f32(&mut h, c.from_deg);
                hash_f32(&mut h, c.center[0]);
                hash_f32(&mut h, c.center[1]);
                c.repeating.hash(&mut h);
                for (pos, col) in &c.stops {
                    hash_f32(&mut h, *pos);
                    hash_color(&mut h, *col);
                }
            }
            PageLayer::Radial {
                center,
                stops,
                at,
                ellipse,
                size,
                extent,
                repeating,
                ..
            } => {
                5u8.hash(&mut h);
                hash_f32(&mut h, center[0]);
                hash_f32(&mut h, center[1]);
                ellipse.hash(&mut h);
                (*size as u8).hash(&mut h);
                repeating.hash(&mut h);
                if let Some([ex, ey]) = extent {
                    1u8.hash(&mut h);
                    match ex {
                        Extent::Px(v) => {
                            0u8.hash(&mut h);
                            hash_f32(&mut h, *v);
                        }
                        Extent::Frac(v) => {
                            1u8.hash(&mut h);
                            hash_f32(&mut h, *v);
                        }
                    }
                    match ey {
                        Extent::Px(v) => {
                            0u8.hash(&mut h);
                            hash_f32(&mut h, *v);
                        }
                        Extent::Frac(v) => {
                            1u8.hash(&mut h);
                            hash_f32(&mut h, *v);
                        }
                    }
                } else {
                    0u8.hash(&mut h);
                }
                for c in stops {
                    hash_color(&mut h, *c);
                }
                for p in at {
                    hash_f32(&mut h, *p);
                }
            }
            PageLayer::Dot {
                at,
                radius,
                color,
                tile,
            } => {
                6u8.hash(&mut h);
                hash_f32(&mut h, at[0]);
                hash_f32(&mut h, at[1]);
                hash_f32(&mut h, *radius);
                hash_color(&mut h, *color);
                if let Some([tx, ty]) = tile {
                    1u8.hash(&mut h);
                    hash_f32(&mut h, *tx);
                    hash_f32(&mut h, *ty);
                } else {
                    0u8.hash(&mut h);
                }
            }
        }
    }
    h.finish()
}

/// Draft theme ID used by Theme Studio live previews; isolated from saved
/// store texture keys so in-flight edits never alias cached store cards.
const STUDIO_DRAFT_ID: &str = "user:theme-studio-draft";

fn native_cache_key(theme_id: &str, revision: u64, dark: bool, bucket: u8) -> NativeKey {
    let mut id_h = DefaultHasher::new();
    theme_id.hash(&mut id_h);
    let rev = if theme_id == STUDIO_DRAFT_ID {
        revision | (1u64 << 63)
    } else {
        revision & !(1u64 << 63)
    };
    NativeKey {
        id_hash: id_h.finish(),
        revision: rev,
        dark,
        bucket,
    }
}

/// Paints a cached miniature of `theme` directly (skipping `from_native` on
/// cache hits). Draws a single GPU-rounded textured quad per frame.
pub fn paint_native(
    ui: &egui::Ui,
    rect: Rect,
    theme: &NativeTheme,
    revision: u64,
    dark: bool,
    _card: Color32,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let rect = Rect::from_min_max(rect.min.round(), rect.max.round());
    let bucket = size_bucket(rect);
    let is_draft = theme.id == STUDIO_DRAFT_ID;
    let nkey = native_cache_key(&theme.id, revision, dark, bucket);
    let cache = cache_for(ui.ctx());
    let tex = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        if !is_draft && let Some(&hash) = guard.native_keys.get(&nkey) {
            let key = CacheKey { hash, bucket };
            guard.tick = guard.tick.wrapping_add(1);
            let tick = guard.tick;
            if let Some(entry) = guard.textures.get_mut(&key) {
                entry.last_used = tick;
                entry.tex.clone()
            } else {
                let preview = from_native(theme, dark);
                let hash = hash_preview(&preview);
                guard.native_keys.insert(nkey, hash);
                guard.get_or_build(ui.ctx(), CacheKey { hash, bucket }, &preview)
            }
        } else {
            let preview = from_native(theme, dark);
            let raw_hash = hash_preview(&preview);
            let hash = if is_draft {
                raw_hash | (1u64 << 63)
            } else {
                raw_hash
            };
            if guard.native_keys.len() >= PREVIEW_CACHE_CAP * 2 {
                guard.native_keys.clear();
            }
            guard.native_keys.insert(nkey, hash);
            guard.get_or_build(ui.ctx(), CacheKey { hash, bucket }, &preview)
        }
    };
    egui::Image::new(&tex)
        .corner_radius(CornerRadius::same(8))
        .paint_at(ui, rect);
}

/// A miniature of the app in `rect`: baked once into a cached RGBA8 GPU
/// texture per `(preview, size_bucket)` and drawn as a single rounded quad.
pub fn paint(ui: &egui::Ui, rect: Rect, preview: &ThemePreview, _card: Color32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let rect = Rect::from_min_max(rect.min.round(), rect.max.round());
    let bucket = size_bucket(rect);
    let key = CacheKey {
        hash: hash_preview(preview),
        bucket,
    };
    let cache = cache_for(ui.ctx());
    let tex = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        guard.get_or_build(ui.ctx(), key, preview)
    };
    egui::Image::new(&tex)
        .corner_radius(CornerRadius::same(8))
        .paint_at(ui, rect);
}

// ------------------------------------------------------------ rasterizer

struct PixelBuf {
    w: usize,
    h: usize,
    px: Vec<[u8; 4]>,
}

impl PixelBuf {
    fn new(w: usize, h: usize, fill: Color32) -> Self {
        let [r, g, b, _] = fill.to_srgba_unmultiplied();
        Self {
            w,
            h,
            px: vec![[r, g, b, 255]; w * h],
        }
    }

    #[inline]
    fn blend_px(&mut self, x: usize, y: usize, src: [u8; 4], cov: f32) {
        let a = (f32::from(src[3]) / 255.0) * cov;
        if a <= 0.001 {
            return;
        }
        let dst = &mut self.px[y * self.w + x];
        if a >= 0.999 {
            *dst = [src[0], src[1], src[2], 255];
        } else {
            let inv = 1.0 - a;
            dst[0] = (f32::from(src[0]) * a + f32::from(dst[0]) * inv).round() as u8;
            dst[1] = (f32::from(src[1]) * a + f32::from(dst[1]) * inv).round() as u8;
            dst[2] = (f32::from(src[2]) * a + f32::from(dst[2]) * inv).round() as u8;
        }
    }

    fn fill_rounded_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: [f32; 4], c: Color32) {
        let src = c.to_srgba_unmultiplied();
        if src[3] == 0 || x1 <= x0 || y1 <= y0 {
            return;
        }
        let min_x = (x0.floor() as isize).clamp(0, self.w as isize) as usize;
        let max_x = (x1.ceil() as isize).clamp(0, self.w as isize) as usize;
        let min_y = (y0.floor() as isize).clamp(0, self.h as isize) as usize;
        let max_y = (y1.ceil() as isize).clamp(0, self.h as isize) as usize;
        let max_r = ((x1 - x0) * 0.5).min((y1 - y0) * 0.5).max(0.0);
        let [nw, ne, se, sw] = r.map(|v| v.clamp(0.0, max_r));
        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let cov = rounded_rect_cov(px, py, x0, y0, x1, y1, [nw, ne, se, sw]);
                if cov > 0.001 {
                    self.blend_px(x, y, src, cov);
                }
            }
        }
    }

    fn stroke_rounded_rect(
        &mut self,
        [x0, y0, x1, y1]: [f32; 4],
        r: [f32; 4],
        width: f32,
        c: Color32,
    ) {
        let src = c.to_srgba_unmultiplied();
        if src[3] == 0 || x1 <= x0 || y1 <= y0 || width <= 0.0 {
            return;
        }
        let min_x = (x0.floor() as isize).clamp(0, self.w as isize) as usize;
        let max_x = (x1.ceil() as isize).clamp(0, self.w as isize) as usize;
        let min_y = (y0.floor() as isize).clamp(0, self.h as isize) as usize;
        let max_y = (y1.ceil() as isize).clamp(0, self.h as isize) as usize;
        let max_r = ((x1 - x0) * 0.5).min((y1 - y0) * 0.5).max(0.0);
        let outer_r = r.map(|v| v.clamp(0.0, max_r));
        let ix0 = x0 + width;
        let iy0 = y0 + width;
        let ix1 = x1 - width;
        let iy1 = y1 - width;
        let has_inner = ix1 > ix0 && iy1 > iy0;
        let inner_max_r = ((ix1 - ix0) * 0.5).min((iy1 - iy0) * 0.5).max(0.0);
        let inner_r = outer_r.map(|v| (v - width).clamp(0.0, inner_max_r));
        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let outer = rounded_rect_cov(px, py, x0, y0, x1, y1, outer_r);
                if outer <= 0.001 {
                    continue;
                }
                let inner = if has_inner {
                    rounded_rect_cov(px, py, ix0, iy0, ix1, iy1, inner_r)
                } else {
                    0.0
                };
                let cov = (outer - inner).clamp(0.0, 1.0);
                if cov > 0.001 {
                    self.blend_px(x, y, src, cov);
                }
            }
        }
    }

    fn fill_top_rim(&mut self, x0: f32, y0: f32, x1: f32, r: f32, c: Color32) {
        let inset = (r * 0.65).max(1.0);
        let lx0 = x0 + inset;
        let lx1 = x1 - inset;
        if lx1 <= lx0 {
            return;
        }
        self.fill_rounded_rect(lx0, y0, lx1, y0 + 1.0, [0.0; 4], c);
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, c: Color32) {
        let src = c.to_srgba_unmultiplied();
        if src[3] == 0 || radius <= 0.0 {
            return;
        }
        let min_x = ((cx - radius - 1.0).floor() as isize).clamp(0, self.w as isize) as usize;
        let max_x = ((cx + radius + 1.0).ceil() as isize).clamp(0, self.w as isize) as usize;
        let min_y = ((cy - radius - 1.0).floor() as isize).clamp(0, self.h as isize) as usize;
        let max_y = ((cy + radius + 1.0).ceil() as isize).clamp(0, self.h as isize) as usize;
        for y in min_y..max_y {
            let dy = (y as f32 + 0.5) - cy;
            for x in min_x..max_x {
                let dx = (x as f32 + 0.5) - cx;
                let d = (dx * dx + dy * dy).sqrt();
                let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.001 {
                    self.blend_px(x, y, src, cov);
                }
            }
        }
    }

    fn into_image(self) -> ColorImage {
        let pixels = self
            .px
            .into_iter()
            .map(|[r, g, b, _]| Color32::from_rgb(r, g, b))
            .collect();
        ColorImage::new([self.w, self.h], pixels)
    }
}

#[inline]
fn rounded_rect_cov(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: [f32; 4]) -> f32 {
    let [nw, ne, se, sw] = r;
    let dx0 = px - x0;
    let dx1 = x1 - px;
    let dy0 = py - y0;
    let dy1 = y1 - py;
    let edge = dx0.min(dx1).min(dy0).min(dy1);
    if edge <= -0.5 {
        return 0.0;
    }
    let corner_dist = if dx0 < nw && dy0 < nw {
        Some(nw - ((nw - dx0).powi(2) + (nw - dy0).powi(2)).sqrt())
    } else if dx1 < ne && dy0 < ne {
        Some(ne - ((ne - dx1).powi(2) + (ne - dy0).powi(2)).sqrt())
    } else if dx1 < se && dy1 < se {
        Some(se - ((se - dx1).powi(2) + (se - dy1).powi(2)).sqrt())
    } else if dx0 < sw && dy1 < sw {
        Some(sw - ((sw - dx0).powi(2) + (sw - dy1).powi(2)).sqrt())
    } else {
        None
    };
    let dist = corner_dist.unwrap_or(edge);
    (dist + 0.5).clamp(0.0, 1.0)
}

#[inline]
fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let fa = f32::from(a[3]) / 255.0;
    let fb = f32::from(b[3]) / 255.0;
    let alpha = fa * inv + fb * t;
    if alpha <= 1e-4 {
        return [0, 0, 0, 0];
    }
    let mix = |x: u8, y: u8| {
        ((f32::from(x) * fa * inv + f32::from(y) * fb * t) / alpha)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [
        mix(a[0], b[0]),
        mix(a[1], b[1]),
        mix(a[2], b[2]),
        (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn sample_stops(stops: &[(f32, [u8; 4])], t: f32, repeating: bool) -> [u8; 4] {
    let Some(first) = stops.first() else {
        return [0, 0, 0, 0];
    };
    let Some(last) = stops.last() else {
        return first.1;
    };
    if stops.len() == 1 {
        return first.1;
    }
    let t = if repeating {
        let span = last.0 - first.0;
        if span > 1e-4 {
            first.0 + (t - first.0).rem_euclid(span)
        } else {
            first.0
        }
    } else {
        t
    };
    if t <= first.0 {
        return first.1;
    }
    if t >= last.0 {
        return last.1;
    }
    for pair in stops.windows(2) {
        let (p0, c0) = pair[0];
        let (p1, c1) = pair[1];
        if t <= p1 {
            let span = (p1 - p0).max(1e-5);
            return lerp_rgba(c0, c1, (t - p0) / span);
        }
    }
    last.1
}

fn rasterize_layer(buf: &mut PixelBuf, layer: &PageLayer) {
    let (wf, hf) = (buf.w as f32, buf.h as f32);
    match layer {
        PageLayer::Url(_) => {}
        PageLayer::Color(c) => {
            let src = c.to_srgba_unmultiplied();
            for y in 0..buf.h {
                for x in 0..buf.w {
                    buf.blend_px(x, y, src, 1.0);
                }
            }
        }
        PageLayer::Linear { stops, horizontal } => {
            if stops.is_empty() {
                return;
            }
            let n = stops.len().saturating_sub(1).max(1) as f32;
            let list: Vec<(f32, [u8; 4])> = stops
                .iter()
                .enumerate()
                .map(|(i, c)| (i as f32 / n, c.to_srgba_unmultiplied()))
                .collect();
            for y in 0..buf.h {
                let ny = (y as f32 + 0.5) / hf;
                for x in 0..buf.w {
                    let t = if *horizontal {
                        (x as f32 + 0.5) / wf
                    } else {
                        ny
                    };
                    buf.blend_px(x, y, sample_stops(&list, t, false), 1.0);
                }
            }
        }
        PageLayer::Angled(g) => {
            if g.stops.is_empty() {
                return;
            }
            let list: Vec<(f32, [u8; 4])> = g
                .stops
                .iter()
                .map(|(pos, c)| (*pos, c.to_srgba_unmultiplied()))
                .collect();
            let rad = g.angle.to_radians();
            let (dx, dy) = (rad.sin(), -rad.cos());
            let sx = g.size[0].max(0.05);
            let sy = g.size[1].max(0.05);
            let half_len = (wf * dx.abs() + hf * dy.abs()) * 0.5;
            let inv_len = if half_len > 1e-4 { 0.5 / half_len } else { 1.0 };
            let cx = wf * 0.5;
            let cy = hf * 0.5;
            let ox = (g.position[0] - 0.5) * (sx - 1.0) * wf;
            let oy = (g.position[1] - 0.5) * (sy - 1.0) * hf;
            for y in 0..buf.h {
                let py = ((y as f32 + 0.5) - cy + oy) / sy;
                for x in 0..buf.w {
                    let px = ((x as f32 + 0.5) - cx + ox) / sx;
                    let t = 0.5 + (px * dx + py * dy) * inv_len;
                    buf.blend_px(x, y, sample_stops(&list, t, false), 1.0);
                }
            }
        }
        PageLayer::Conic(c) => {
            if c.stops.is_empty() {
                return;
            }
            let list: Vec<(f32, [u8; 4])> = c
                .stops
                .iter()
                .map(|(pos, col)| (*pos, col.to_srgba_unmultiplied()))
                .collect();
            let cx = wf * c.center[0];
            let cy = hf * c.center[1];
            let from = c.from_deg.to_radians();
            for y in 0..buf.h {
                let dy = (y as f32 + 0.5) - cy;
                for x in 0..buf.w {
                    let dx = (x as f32 + 0.5) - cx;
                    let ang = dx.atan2(-dy) - from;
                    let t = ang.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
                    buf.blend_px(x, y, sample_stops(&list, t, c.repeating), 1.0);
                }
            }
        }
        PageLayer::Radial {
            center,
            stops,
            at,
            ellipse,
            size,
            extent,
            repeating,
            ..
        } => {
            if stops.is_empty() {
                return;
            }
            let n = stops.len().saturating_sub(1).max(1) as f32;
            let list: Vec<(f32, [u8; 4])> = stops
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let pos = at.get(i).copied().unwrap_or(i as f32 / n);
                    (pos, c.to_srgba_unmultiplied())
                })
                .collect();
            let cx = wf * center[0];
            let cy = hf * center[1];
            let (rx, ry) = if let Some([ex, ey]) = extent {
                let sx = wf / VIEW[0];
                let sy = hf / VIEW[1];
                let resolve_e = |e: Extent, side: f32, scale: f32| match e {
                    Extent::Px(p) => (p * scale).max(1.0),
                    Extent::Frac(f) => (f * side).max(1.0),
                };
                let (erx, ery) = (resolve_e(*ex, wf, sx), resolve_e(*ey, hf, sy));
                if !*ellipse {
                    let r = (erx.hypot(ery) * std::f32::consts::FRAC_1_SQRT_2).max(1.0);
                    (r, r)
                } else {
                    (erx, ery)
                }
            } else {
                let dx_min = cx.min(wf - cx).abs();
                let dx_max = cx.max(wf - cx).abs();
                let dy_min = cy.min(hf - cy).abs();
                let dy_max = cy.max(hf - cy).abs();
                if *ellipse {
                    match size {
                        RadialSize::ClosestSide => (dx_min.max(1.0), dy_min.max(1.0)),
                        RadialSize::FarthestSide => (dx_max.max(1.0), dy_max.max(1.0)),
                        RadialSize::ClosestCorner => (
                            (dx_min * std::f32::consts::SQRT_2).max(1.0),
                            (dy_min * std::f32::consts::SQRT_2).max(1.0),
                        ),
                        RadialSize::FarthestCorner => (
                            (dx_max * std::f32::consts::SQRT_2).max(1.0),
                            (dy_max * std::f32::consts::SQRT_2).max(1.0),
                        ),
                    }
                } else {
                    let r = match size {
                        RadialSize::ClosestSide => dx_min.min(dy_min),
                        RadialSize::FarthestSide => dx_max.max(dy_max),
                        RadialSize::ClosestCorner => dx_min.hypot(dy_min),
                        RadialSize::FarthestCorner => dx_max.hypot(dy_max),
                    }
                    .max(1.0);
                    (r, r)
                }
            };
            let inv_rx = 1.0 / rx;
            let inv_ry = 1.0 / ry;
            for y in 0..buf.h {
                let dy = ((y as f32 + 0.5) - cy) * inv_ry;
                let dy2 = dy * dy;
                for x in 0..buf.w {
                    let dx = ((x as f32 + 0.5) - cx) * inv_rx;
                    let t = (dx * dx + dy2).sqrt();
                    buf.blend_px(x, y, sample_stops(&list, t, *repeating), 1.0);
                }
            }
        }
        PageLayer::Dot {
            at,
            radius,
            color,
            tile,
        } => {
            let scale = (wf / VIEW[0]).max(hf / VIEW[1]);
            match tile {
                Some([tw, th]) => {
                    let sparse = *tw >= 64.0 || *th >= 64.0;
                    let (step_x, step_y, r) = if sparse {
                        (
                            (tw * scale * 0.55).clamp(18.0, 64.0),
                            (th * scale * 0.55).clamp(18.0, 64.0),
                            (radius * 0.95).clamp(1.0, 1.5),
                        )
                    } else {
                        (
                            (tw * scale).clamp(6.0, wf),
                            (th * scale).clamp(6.0, hf),
                            (radius * scale * 1.4).clamp(0.75, 4.0),
                        )
                    };
                    let mut ty = 0.0;
                    while ty < hf {
                        let mut tx = 0.0;
                        while tx < wf {
                            buf.fill_circle(tx + at[0] * step_x, ty + at[1] * step_y, r, *color);
                            tx += step_x;
                        }
                        ty += step_y;
                    }
                }
                None => {
                    let r = (radius * scale * 1.4).clamp(0.75, 4.0);
                    buf.fill_circle(at[0] * wf, at[1] * hf, r, *color);
                }
            }
        }
    }
}

/// Rasterize a miniature app preview at `w x h` pixels.
fn rasterize_preview(preview: &ThemePreview, w: usize, h: usize) -> ColorImage {
    let mut buf = PixelBuf::new(w, h, preview.window);
    for layer in &preview.layers {
        rasterize_layer(&mut buf, layer);
    }
    let (wf, hf) = (w as f32, h as f32);
    let s = (wf / 700.0).max(0.15);
    let scale_r = (wf / 320.0).clamp(0.45, 1.25);
    let sharp = preview.corner_r.is_some_and(|r| r <= 0.5);
    let card_r = if sharp {
        0.0
    } else {
        preview
            .corner_r
            .map_or((4.0 * scale_r).clamp(2.0, 5.0), |r| {
                (r * 0.42 * scale_r).clamp(1.5, 7.0)
            })
    };
    let pill_r = |thickness: f32| if sharp { 0.0 } else { thickness * 0.5 };
    let glass_rim = Color32::from_rgba_unmultiplied(255, 255, 255, 36);
    let any_region_glass =
        preview.side_glass || preview.bar_glass || preview.topbar_glass || preview.card_glass;
    let side_rim = if any_region_glass {
        preview.side_glass
    } else {
        preview.has_glass
    };
    let bar_rim = if any_region_glass {
        preview.bar_glass
    } else {
        preview.has_glass
    };
    let topbar_rim = if any_region_glass {
        preview.topbar_glass
    } else {
        false
    };
    let card_rim = if any_region_glass {
        preview.card_glass
    } else {
        preview.has_glass
    };

    let bar_h = (hf * 0.20).round().max(16.0);
    let (bar_x0, bar_y0, bar_x1, bar_y1, bar_r) = match preview.bar_float {
        Some([side, bottom, r]) => {
            let side = (side * s).clamp(4.0, wf * 0.07).round();
            let bottom = (bottom * s).clamp(3.0, hf * 0.07).round();
            let br = if sharp || r <= 0.5 {
                0.0
            } else {
                (r * s).clamp(3.0, bar_h * 0.45)
            };
            (side, hf - bottom - bar_h, wf - side, hf - bottom, br)
        }
        None => (0.0, hf - bar_h, wf, hf, 0.0),
    };
    let above = if preview.bar_float.is_some() {
        bar_y0 - (hf - bar_y1)
    } else {
        bar_y0
    };

    let side_w = (wf * 0.24).round();
    let (side_x0, side_y0, side_x1, side_y1, side_r, side_radii) = match preview.side_float {
        Some([top, r]) => {
            let gap = (top * s).clamp(3.5, 8.0).round();
            let sr = if sharp { 0.0 } else { (r * s).clamp(3.0, 9.0) };
            if preview.side_flush_left {
                (
                    0.0,
                    gap,
                    side_w,
                    (above - gap).max(gap + 16.0),
                    sr,
                    [0.0, sr, sr, 0.0],
                )
            } else {
                (
                    gap,
                    gap,
                    gap + side_w,
                    (above - gap).max(gap + 16.0),
                    sr,
                    [sr; 4],
                )
            }
        }
        None => (0.0, 0.0, side_w, above, 0.0, [0.0; 4]),
    };
    let main_x0 = if preview.side_float.is_some() {
        side_x1 + 2.0
    } else {
        side_x1
    };

    let page_ink = [preview.text, preview.secondary, preview.accent];
    let [side_ink, bar_ink, topbar_ink, card_ink] = preview.inks.map(|own| own.unwrap_or(page_ink));

    // Main page fill (transparent when gradients/starfields drive the canvas).
    buf.fill_rounded_rect(main_x0, 0.0, wf, above, [0.0; 4], preview.main);

    // Subtle topbar strip + search pill in the main pane.
    let top_h = (hf * 0.14).round().clamp(13.0, 22.0);
    if let Some(top_fill) = preview.topbar {
        buf.fill_rounded_rect(main_x0, 0.0, wf, top_h, [0.0; 4], top_fill);
        if topbar_rim {
            buf.fill_top_rim(main_x0, 0.0, wf, 0.0, glass_rim);
        }
    }
    buf.fill_rounded_rect(
        main_x0,
        top_h - 1.0,
        wf,
        top_h,
        [0.0; 4],
        preview.hairline.gamma_multiply(0.65),
    );
    let pad = (wf * 0.032).clamp(5.0, 12.0);
    let search_h = (top_h * 0.52).clamp(5.0, 11.0);
    let search_y = ((top_h - search_h) * 0.5).round();
    let search_x0 = main_x0 + pad;
    let search_w = ((wf - main_x0 - pad * 2.0) * 0.46).max(20.0);
    let search_fill = preview.card.unwrap_or_else(|| {
        if preview.dark {
            Color32::from_white_alpha(20)
        } else {
            Color32::from_black_alpha(14)
        }
    });
    let sr = pill_r(search_h);
    buf.fill_rounded_rect(
        search_x0,
        search_y,
        search_x0 + search_w,
        search_y + search_h,
        [sr; 4],
        search_fill,
    );
    if let Some(bc) = preview.border {
        buf.stroke_rounded_rect(
            [
                search_x0,
                search_y,
                search_x0 + search_w,
                search_y + search_h,
            ],
            [sr; 4],
            1.0,
            bc.gamma_multiply(0.8),
        );
    }
    buf.fill_rounded_rect(
        search_x0 + search_h * 0.45,
        search_y + search_h * 0.35,
        search_x0 + search_w * 0.55,
        search_y + search_h * 0.65,
        [pill_r(search_h * 0.3); 4],
        topbar_ink[1].gamma_multiply(0.6),
    );
    // Subtle profile indicator on right of topbar.
    let av_r = (search_h * 0.42).clamp(2.2, 4.5);
    buf.fill_circle(
        wf - pad - av_r,
        top_h * 0.5,
        av_r,
        topbar_ink[1].gamma_multiply(0.45),
    );

    // Floating sidebar shadow + flush-left (`0 R R 0`) or detached 4-corner card,
    // or docked sidebar (with 4-sided frame borders on `Crisp + Sharp`).
    if preview.side_float.is_some() {
        let shadow_r = if preview.side_flush_left {
            [0.0, side_r + 1.0, side_r + 1.0, 0.0]
        } else {
            [side_r + 1.0; 4]
        };
        buf.fill_rounded_rect(
            if preview.side_flush_left {
                0.0
            } else {
                side_x0 - 1.0
            },
            side_y0 + 1.0,
            side_x1 + 1.0,
            side_y1 + 2.5,
            shadow_r,
            Color32::from_black_alpha(52),
        );
    }
    buf.fill_rounded_rect(
        side_x0,
        side_y0,
        side_x1,
        side_y1,
        side_radii,
        preview.sidebar,
    );
    if side_rim {
        buf.fill_top_rim(side_x0, side_y0, side_x1, side_r, glass_rim);
    }
    let [side_line, bar_line, card_line] = preview.lines;
    if preview.side_float.is_some() {
        if let Some(bc) = side_line {
            buf.stroke_rounded_rect([side_x0, side_y0, side_x1, side_y1], side_radii, 1.0, bc);
        }
    } else if preview.crisp_boxed
        && let Some(bc) = preview.border
    {
        let side = side_line.unwrap_or(bc);
        buf.stroke_rounded_rect([side_x0, side_y0, side_x1, side_y1], [0.0; 4], 1.0, side);
        buf.stroke_rounded_rect([main_x0, 0.0, wf, above], [0.0; 4], 1.0, bc);
    } else {
        let div = side_line.unwrap_or(preview.hairline);
        buf.fill_rounded_rect(side_x1 - 1.0, 0.0, side_x1, above, [0.0; 4], div);
    }

    // Sidebar brand bar + 4 navigation items (active item tinted with accent).
    let unit = (hf / 15.0).clamp(4.5, 10.5);
    let sx_in = side_x0 + unit * 0.8;
    let sw_in = (side_x1 - side_x0 - unit * 1.6).max(10.0);
    let brand_y = side_y0 + unit * 0.75;
    let brand_h = (unit * 0.46).max(2.4);
    buf.fill_rounded_rect(
        sx_in,
        brand_y,
        sx_in + brand_h,
        brand_y + brand_h,
        [pill_r(brand_h * 0.6); 4],
        side_ink[2],
    );
    buf.fill_rounded_rect(
        sx_in + brand_h + unit * 0.35,
        brand_y + brand_h * 0.15,
        sx_in + sw_in * 0.68,
        brand_y + brand_h * 0.85,
        [pill_r(brand_h * 0.7); 4],
        side_ink[0].gamma_multiply(0.85),
    );

    for k in 0..4 {
        let y = side_y0 + unit * (2.05 + k as f32 * 1.45);
        let t = (unit * 0.44).max(2.2);
        if y + t > side_y1 - 4.0 {
            break;
        }
        let row_pad = (unit * 0.25).max(1.5);
        let rh = t + row_pad * 2.0;
        let own = preview.entries.map(|(colours, round)| {
            let [back, ink] = colours[usize::from(k == 1)];
            (back, ink, rh * 0.5 * round)
        });
        let round = if sharp { 0.0 } else { (rh * 0.35).min(4.0) };
        let (back, c, round) = own.unwrap_or(if k == 1 {
            (side_ink[2].gamma_multiply(0.22), side_ink[2], round)
        } else {
            let ink = side_ink[0].gamma_multiply(0.54);
            (Color32::TRANSPARENT, ink, round)
        });
        if back.a() > 0 {
            buf.fill_rounded_rect(
                sx_in - row_pad,
                y - row_pad,
                sx_in + sw_in + row_pad * 0.5,
                y + t + row_pad,
                [round; 4],
                back,
            );
        }
        let frac = [0.72, 0.86, 0.64, 0.78][k];
        buf.fill_rounded_rect(sx_in, y, sx_in + sw_in * frac, y + t, [pill_r(t); 4], c);
    }

    // Main content: section heading (+ monospace prompt/cursor cue) + 3 album cards + track rows.
    let mx = main_x0 + pad;
    let mw = (wf - mx - pad).max(24.0);
    let content_y = top_h + pad * 0.75;
    let title_h = (hf * 0.038).clamp(3.0, 5.5);
    if preview.is_mono {
        let prompt_w = (title_h * 1.05).max(3.0);
        buf.fill_rounded_rect(
            mx,
            content_y,
            mx + prompt_w,
            content_y + title_h,
            [0.0; 4],
            preview.accent,
        );
        let tx0 = mx + prompt_w + 3.0;
        let tx1 = tx0 + mw * 0.28;
        buf.fill_rounded_rect(
            tx0,
            content_y,
            tx1,
            content_y + title_h,
            [0.0; 4],
            preview.text,
        );
        buf.fill_rounded_rect(
            tx1 + 2.5,
            content_y,
            tx1 + 2.5 + prompt_w * 0.75,
            content_y + title_h,
            [0.0; 4],
            preview.accent.gamma_multiply(0.85),
        );
    } else {
        buf.fill_rounded_rect(
            mx,
            content_y,
            mx + mw * 0.34,
            content_y + title_h,
            [pill_r(title_h); 4],
            preview.text,
        );
    }

    let card_y = content_y + title_h + pad * 0.65;
    let card_gap = (pad * 0.7).max(4.0);
    let card_w = ((mw - card_gap * 2.0) / 3.0).max(16.0);
    let card_h = ((above - card_y) * 0.56).clamp(20.0, 48.0);
    let card_fill = preview.card.unwrap_or_else(|| {
        if preview.dark {
            Color32::from_white_alpha(20)
        } else {
            Color32::from_black_alpha(12)
        }
    });
    let art_r = if sharp { 0.0 } else { (card_r * 0.65).max(1.5) };
    let swatches = [
        (
            preview.accent.gamma_multiply(0.85),
            preview.secondary.gamma_multiply(0.55),
        ),
        (
            preview.secondary.gamma_multiply(0.72),
            preview.accent.gamma_multiply(0.62),
        ),
        (
            preview.accent.gamma_multiply(0.62),
            preview.text.gamma_multiply(0.45),
        ),
    ];
    for (idx, (art_a, art_b)) in swatches.into_iter().enumerate() {
        let cx0 = mx + idx as f32 * (card_w + card_gap);
        let cx1 = cx0 + card_w;
        let cy1 = card_y + card_h;
        buf.fill_rounded_rect(cx0, card_y, cx1, cy1, [card_r; 4], card_fill);
        if card_rim {
            buf.fill_top_rim(cx0, card_y, cx1, card_r, glass_rim);
        }
        if let Some(bc) = card_line {
            buf.stroke_rounded_rect([cx0, card_y, cx1, cy1], [card_r; 4], 1.0, bc);
        }

        let inset = (card_h * 0.10).clamp(2.5, 4.5);
        let ax0 = cx0 + inset;
        let ay0 = card_y + inset;
        let ax1 = (cx1 - inset).max(ax0 + 4.0);
        let ay1 = (card_y + card_h * 0.66).max(ay0 + 4.0);
        let aw = (ax1 - ax0).max(1.0);
        let ah = (ay1 - ay0).max(1.0);
        let [px0, py0, px1, py1] = [
            (ax0.floor() as usize).min(w),
            (ay0.floor() as usize).min(h),
            (ax1.ceil() as usize).min(w),
            (ay1.ceil() as usize).min(h),
        ];
        let ca = art_a.to_srgba_unmultiplied();
        let cb = art_b.to_srgba_unmultiplied();
        for y in py0..py1 {
            let py = y as f32 + 0.5;
            for x in px0..px1 {
                let px = x as f32 + 0.5;
                let cov = rounded_rect_cov(px, py, ax0, ay0, ax1, ay1, [art_r; 4]);
                if cov > 0.001 {
                    let u = ((px - ax0) / aw + (py - ay0) / ah) * 0.5;
                    buf.blend_px(x, y, lerp_rgba(ca, cb, u), cov);
                }
            }
        }

        // Card caption line below mini artwork.
        let cap_y = ay1 + inset * 0.85;
        let cap_h = (card_h * 0.095).clamp(2.0, 3.6);
        if cap_y + cap_h <= cy1 - 1.5 {
            buf.fill_rounded_rect(
                ax0,
                cap_y,
                ax0 + aw * 0.72,
                cap_y + cap_h,
                [pill_r(cap_h); 4],
                card_ink[0].gamma_multiply(0.84),
            );
        }
    }

    // Two compact track rows below the 3 album cards.
    let row_start = card_y + card_h + pad * 0.65;
    for k in 0..2 {
        let t = (unit * 0.38).clamp(2.2, 4.0);
        let y = row_start + k as f32 * (t + (unit * 0.62).max(3.5));
        if y + t > above - 3.0 {
            break;
        }
        let (c1, c2) = if k == 0 {
            (preview.accent, preview.accent.gamma_multiply(0.6))
        } else {
            (
                preview.text.gamma_multiply(0.75),
                preview.secondary.gamma_multiply(0.68),
            )
        };
        buf.fill_rounded_rect(mx, y, mx + mw * 0.44, y + t, [pill_r(t); 4], c1);
        buf.fill_rounded_rect(mx + mw * 0.64, y, mx + mw * 0.90, y + t, [pill_r(t); 4], c2);
    }

    // Player bar (soft shadow + glass top rim + crisp border when configured).
    if preview.bar_float.is_some() {
        buf.fill_rounded_rect(
            bar_x0 - 1.0,
            bar_y0 + 1.0,
            bar_x1 + 1.0,
            bar_y1 + 2.5,
            [bar_r + 1.0; 4],
            Color32::from_black_alpha(55),
        );
    }
    buf.fill_rounded_rect(bar_x0, bar_y0, bar_x1, bar_y1, [bar_r; 4], preview.bar);
    if bar_rim {
        buf.fill_top_rim(bar_x0, bar_y0, bar_x1, bar_r, glass_rim);
    }
    if preview.bar_float.is_some() {
        if let Some(bc) = bar_line {
            buf.stroke_rounded_rect([bar_x0, bar_y0, bar_x1, bar_y1], [bar_r; 4], 1.0, bc);
        }
    } else if preview.crisp_boxed
        && let Some(bc) = bar_line
    {
        buf.stroke_rounded_rect([bar_x0, bar_y0, bar_x1, bar_y1], [0.0; 4], 1.0, bc);
    } else {
        let top_div = bar_line.unwrap_or(preview.hairline);
        buf.fill_rounded_rect(bar_x0, bar_y0, bar_x1, bar_y0 + 1.0, [0.0; 4], top_div);
    }

    // Player bar controls: mini cover, text lines, play button, progress bar.
    let cy = (bar_y0 + bar_y1) * 0.5;
    let cover = (bar_h * 0.56).round().max(7.0);
    let cov_x = bar_x0 + unit * 1.05;
    let cov_r = if sharp { 0.0 } else { 2.0 };
    buf.fill_rounded_rect(
        cov_x,
        cy - cover * 0.5,
        cov_x + cover,
        cy + cover * 0.5,
        [cov_r; 4],
        bar_ink[1].gamma_multiply(0.55),
    );
    let lt = (unit * 0.34).clamp(2.0, 3.5);
    buf.fill_rounded_rect(
        cov_x + cover + unit * 0.5,
        cy - unit * 0.42,
        cov_x + cover + unit * 0.5 + wf * 0.13,
        cy - unit * 0.42 + lt,
        [pill_r(lt); 4],
        bar_ink[0],
    );
    buf.fill_rounded_rect(
        cov_x + cover + unit * 0.5,
        cy + unit * 0.16,
        cov_x + cover + unit * 0.5 + wf * 0.085,
        cy + unit * 0.16 + lt,
        [pill_r(lt); 4],
        bar_ink[1],
    );
    let center_x = (bar_x0 + bar_x1) * 0.5 + wf * 0.04;
    let track_w = wf * 0.32;
    let track_h = (unit * 0.28).clamp(2.0, 3.2);
    let ty0 = cy + bar_h * 0.16;
    buf.fill_rounded_rect(
        center_x - track_w * 0.5,
        ty0,
        center_x + track_w * 0.5,
        ty0 + track_h,
        [pill_r(track_h); 4],
        bar_ink[1].gamma_multiply(0.35),
    );
    buf.fill_rounded_rect(
        center_x - track_w * 0.5,
        ty0,
        center_x - track_w * 0.5 + track_w * 0.45,
        ty0 + track_h,
        [pill_r(track_h); 4],
        bar_ink[2],
    );
    buf.fill_circle(
        center_x,
        cy - bar_h * 0.12,
        (bar_h * 0.17).max(2.5),
        bar_ink[0],
    );

    buf.into_image()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_theme::presets;

    /// The sidebar's words in a preview are of the sidebar, not of the page:
    /// white ones on a light sidebar were not seen.
    #[test]
    fn a_previews_words_read_on_a_light_sidebar() {
        use crate::native_theme::{RegionGlassSpec, RegionsSpec, ThemeVariant};
        let light = Color32::from_rgb(240, 240, 236);
        let theme = NativeTheme {
            id: "test:light-sidebar".into(),
            dark: Some(ThemeVariant {
                regions: RegionsSpec {
                    sidebar: RegionGlassSpec {
                        fill: Some(light),
                        opacity: 1.0,
                        ..RegionGlassSpec::default()
                    },
                    ..RegionsSpec::default()
                },
                ..ThemeVariant::default()
            }),
            ..presets::by_id("builtin:default").unwrap().clone()
        };
        let image = rasterize_preview(&from_native(&theme, true), 300, 180);
        let of = |x: usize, y: usize| image.pixels[y * 300 + x];
        assert_eq!(of(60, 100), light);
        let seen = (4..60)
            .flat_map(|x| (4..100).map(move |y| (x, y)))
            .filter(|&(x, y)| crate::ui::plugin_dom::contrast(of(x, y), light) > 3.0)
            .count();
        assert!(seen > 100, "{seen}");
    }

    /// A theme's pills round the sidebar's entries are in its preview, the
    /// open page's in its own colour.
    #[test]
    fn a_preview_has_the_themes_sidebar_pills() {
        let css = "body { background: #101018; }
            ._navigationItem_4e9deae { background: #803060; border-radius: 28px; }
            ._navigationItem_4e9deae._selected_29027d1 { background: #f0a0e0; }";
        let [dark, _] = resolve_both(css);
        let image = rasterize_preview(&dark, 300, 180);
        let share = |c: Color32| image.pixels.iter().filter(|p| **p == c).count();
        let idle = share(Color32::from_rgb(0x80, 0x30, 0x60));
        let open = share(Color32::from_rgb(0xf0, 0xa0, 0xe0));
        assert!(open > 60 && idle > 2 * open, "{idle} {open}");
    }

    /// A theme with every rule under one `prefers-color-scheme` shows only
    /// in that mode; a rule outside it shows in both.
    #[test]
    fn a_theme_under_one_colour_scheme_shows_only_in_it() {
        let light = "@media (prefers-color-scheme: light) { :root { --a: 1; } .x { color: red; } }";
        assert_eq!(only_in(&resolve_both(light)), Some(true));
        let dark = "@media (prefers-color-scheme: dark) { .x { color: red; } }";
        assert_eq!(only_in(&resolve_both(dark)), Some(false));
        let both = format!("{light} .y {{ color: blue; }}");
        assert_eq!(only_in(&resolve_both(&both)), None);
        assert_eq!(only_in(&resolve_both(".y { color: blue; }")), None);
        // A preview saved before this was recorded says nothing.
        let mut old = resolve_both(light);
        old[1].styled = false;
        assert_eq!(only_in(&old), None);
    }

    #[test]
    fn rules_follow_nesting_media_and_importance() {
        let css = r#"
/* {"name": "x"} */
:root { --wave-color-solid-base-fill: #101018; --wave-color-solid-accent-fill: #ff00aa; }
@media (prefers-color-scheme: light) { :root { --wave-color-solid-base-fill: #f0f0f8; } }
[class="has-footer-player is-desktop-app"]{ ._player_8c80ae6 { max-width: 95vw !important; } [data-test=footer-player]{ bottom: 10px; border-radius: 1em; } }
#footerPlayer { background-color: #223344 !important; }
#footerPlayer::before, #footerPlayer::after { display: none; }
._player_8c80ae6 { background-color: #000000; }
[class*="_sidebarWrapper_"] { top: 2vh; border-radius: 0 20px 20px 0; background: #334455; }
#sidebar { background: transparent; }
body { background-color: var(--wave-color-solid-base-fill); background-image: linear-gradient(180deg, rgba(255, 0, 170, 0.12), transparent); }
#footerPlayer:hover { background-color: #ffffff; }
"#;
        let dark = resolve(css, false);
        assert_eq!(dark.window, Color32::from_rgb(0x10, 0x10, 0x18));
        assert_eq!(dark.accent, Color32::from_rgb(0xff, 0x00, 0xaa));
        assert_eq!(
            dark.bar,
            Color32::from_rgb(0x22, 0x33, 0x44),
            "!important wins, :hover is out"
        );
        assert_eq!(dark.sidebar, Color32::from_rgb(0x33, 0x44, 0x55));
        assert!(dark.bar_float.is_some());
        assert!(dark.side_float.is_some());
        assert!(!dark.layers.is_empty());

        let light = resolve(css, true);
        assert_eq!(light.window, Color32::from_rgb(0xf0, 0xf0, 0xf8));
        assert!(!light.dark);
    }

    #[test]
    fn a_theme_without_rules_previews_the_default_look() {
        let p = resolve("", false);
        assert_eq!(p.window, Palette::dark().window);
        assert_eq!(p.bar_float, None);
        assert_eq!(p.side_float, None);
        assert!(p.layers.is_empty());
        assert!(!p.styled);
    }

    /// Routing CSS previews through the native importer gives `:root`-only
    /// token themes their true palette instead of stock black.
    #[test]
    fn root_only_token_themes_preview_their_real_palette() {
        let a = resolve(
            ":root{--wave-color-solid-base-fill:#200020;--wave-color-solid-accent-fill:#ff66cc}",
            false,
        );
        let b = resolve(
            ":root{--wave-color-solid-base-fill:#002020;--wave-color-solid-accent-fill:#44eecc}",
            false,
        );
        assert_eq!(a.window, Color32::from_rgb(0x20, 0x00, 0x20));
        assert_eq!(b.window, Color32::from_rgb(0x00, 0x20, 0x20));
        assert_ne!(a.window, Palette::dark().window);
        assert_ne!(a.window, b.window);
    }

    #[test]
    fn premultiplied_lerp_and_hidpi_bucket_dims() {
        assert_eq!(bucket_dims(1), (320, 150));
        assert_eq!(
            lerp_rgba([255, 64, 128, 255], [0, 128, 0, 0], 0.5),
            [255, 64, 128, 128]
        );
    }

    #[test]
    fn native_bg_layers_preserves_up_to_max_bg_layers_and_2d_dots() {
        let mut layers = Vec::new();
        for i in 0..12 {
            layers.push(BackgroundLayer::Radial {
                center: [0.1 + i as f32 * 0.05, 0.5],
                radius: [0.4, 0.4],
                stops: vec![
                    (0.0, Color32::from_rgba_unmultiplied(120, 80, 240, 48)),
                    (1.0, Color32::TRANSPARENT),
                ],
                is_circle: true,
            });
        }
        layers.push(BackgroundLayer::Dots {
            spacing: 180.0,
            spacing_y: Some(240.0),
            radius: 1.5,
            color: Color32::WHITE,
            offset: [36.0, 48.0],
        });
        let bg = BackgroundSpec::Layered {
            base: Color32::from_rgb(10, 12, 24),
            layers,
        };
        let (_win, page_layers) = native_bg_layers(&bg, Color32::BLACK);
        assert_eq!(page_layers.len(), 13);
        assert!(matches!(
            page_layers[0],
            PageLayer::Radial { ellipse: false, .. }
        ));
        assert!(matches!(
            page_layers.last(),
            Some(PageLayer::Dot {
                tile: Some([180.0, 240.0]),
                ..
            })
        ));
    }

    #[test]
    fn serde_back_compat_deserializes_legacy_preview_without_new_fields() {
        let legacy = serde_json::json!({
            "dark": true,
            "window": [16, 18, 28, 255],
            "layers": [],
            "sidebar": [20, 22, 34, 255],
            "main": [16, 18, 28, 255],
            "bar": [22, 24, 38, 255],
            "text": [240, 242, 250, 255],
            "secondary": [160, 168, 190, 255],
            "accent": [99, 102, 241, 255],
            "hairline": [40, 46, 68, 255],
            "bar_float": null,
            "side_float": null
        });
        let parsed: ThemePreview = serde_json::from_value(legacy).unwrap();
        assert_eq!(parsed.card, None);
        assert_eq!(parsed.topbar, None);
        assert_eq!(parsed.corner_r, None);
        assert_eq!(parsed.border, None);
        assert!(!parsed.has_glass);
        assert!(!parsed.styled);
    }

    #[test]
    fn software_rasterizer_produces_opaque_miniature_with_bounded_lru_cache() {
        let p = resolve(
            ":root{--wave-color-solid-base-fill:#12121a;--wave-color-solid-accent-fill:#ff33aa}\
             body{background:radial-gradient(circle at 20% 20%, #ff33aa66, transparent 60%)}",
            false,
        );
        let img = rasterize_preview(&p, 320, 150);
        assert_eq!(img.size, [320, 150]);
        assert!(img.pixels.iter().all(|c| c.a() == 255));
        assert!(img.pixels.iter().any(|c| *c != p.window));

        // Built-in presets with glass/starfield and sharp corners/borders rasterize cleanly.
        let star = from_native(presets::by_id("builtin:starlight").unwrap(), true);
        assert!(star.has_glass);
        assert!(star.side_float.is_some());
        assert_eq!(rasterize_preview(&star, 320, 150).size, [320, 150]);

        let mono = from_native(presets::by_id("builtin:monospace-terminal").unwrap(), true);
        assert_eq!(mono.corner_r, Some(0.0));
        assert!(mono.border.is_some());
        assert_eq!(mono.lines, [mono.border; 3]);
        assert!(mono.is_mono);
        assert!(mono.crisp_boxed);
        assert_eq!(rasterize_preview(&mono, 160, 104).size, [160, 104]);

        // Neutral default accent (not loud #33FFEE) and isolated DRAFT_ID cache key.
        let def_dark = default_preview(true, true);
        assert_ne!(def_dark.accent, Color32::from_rgb(0x33, 0xFF, 0xEE));
        let draft_key = native_cache_key(STUDIO_DRAFT_ID, 7, true, 1);
        let normal_key = native_cache_key("user:saved", 7, true, 1);
        assert_ne!(draft_key.revision, normal_key.revision);
        assert_eq!(draft_key.revision & (1u64 << 63), 1u64 << 63);
        assert_eq!(normal_key.revision & (1u64 << 63), 0);

        // Pure-glass preview gets ambient backdrop cue; per-region glass flags isolate solid panes.
        let blur = resolve(
            r#"
:root { --bg: color-mix(in srgb, var(--wave-color-solid-base-brighter), transparent 75%); }
#footerPlayer { backdrop-filter: blur(12px); background-color: var(--bg) !important; }
"#,
            false,
        );
        assert!(blur.pure_glass);
        assert!(blur.bar_glass && !blur.side_glass);
        assert!(
            !blur.layers.is_empty(),
            "pure_glass needs ambient glass cue"
        );

        // Clear darkened frosted glass (`opacity: 0 + blur > 0 + brightness(0.7)`) stays visible.
        let clear = resolve(
            r#"
body { background-color: #191919; color: #ffffff; }
#footerPlayer { background-color: rgba(25, 25, 25, 0); backdrop-filter: blur(12px) brightness(0.7); }
"#,
            false,
        );
        assert!(clear.bar_glass);
        assert!(
            clear.bar.a() >= 50,
            "clear glass bar must stay visible in preview: {:?}",
            clear.bar
        );

        // Flush-left floating sidebar (`0 20px 20px 0`) sets side_flush_left.
        let flush = resolve(
            r#"
body { background-color: #000000; color: #ffffff; }
[class*="_sidebarWrapper_"] { top: 2vh; border-radius: 0 20px 20px 0; background-color: #202020; }
"#,
            false,
        );
        assert!(flush.side_float.is_some());
        assert!(flush.side_flush_left);
        assert_eq!(rasterize_preview(&flush, 320, 150).size, [320, 150]);

        let ctx = egui::Context::default();
        let mut cache = PreviewTexCache::default();
        for i in 0..(PREVIEW_CACHE_CAP + 8) {
            let key = CacheKey {
                hash: i as u64,
                bucket: 1,
            };
            let _ = cache.get_or_build(&ctx, key, &p);
        }
        assert_eq!(cache.textures.len(), PREVIEW_CACHE_CAP);
    }
}
