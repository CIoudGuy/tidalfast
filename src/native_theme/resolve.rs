//! Deterministic theme compiler: turns a [`NativeTheme`] + OS dark/light
//! preference into a WCAG-checked [`ResolvedTheme`] with precomputed GPU
//! `Backdrop` objects and bounded floating geometry.

use std::sync::Arc;

use egui::{Color32, CornerRadius, Margin, Shadow};

use crate::theme::Palette;
use crate::ui::backdrop::Backdrop;
use crate::ui::theme_layout::Floating;

use super::paint::{eval_linear_at, eval_radial_at};
use super::presets::DEFAULT_ID;
use super::schema::{
    BackgroundLayer, BackgroundSpec, BorderStyle, CornerStyle, FontStyle, MAX_BAR_MARGIN_BOTTOM,
    MAX_BAR_MARGIN_X, MAX_BLUR_PX, MAX_BORDER_WIDTH, MAX_FLOAT_RADIUS, MAX_SIDEBAR_MARGIN,
    NativeTheme, PlayerBarStyle, RegionGlassSpec, ScrollbarSpec, SidebarStyle, ThemeVariant,
    finite_clamp,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    Sidebar,
    PlayerBar,
    Topbar,
    Titlebar,
    Queue,
    Cards,
    Menu,
}

#[derive(Clone, Debug)]
pub struct ResolvedRegion {
    pub fill: Color32,
    pub backdrop: Option<Arc<Backdrop>>,
    pub has_glass: bool,
    pub has_fill: bool,
    /// Brightness-scaled fallback tint when `has_glass && fill.a() < 24`
    /// (clear darkened/lightened glass in previews and non-GPU fallback).
    pub fallback_fill: Option<Color32>,
}

impl ResolvedRegion {
    #[inline]
    pub fn has_glass(&self) -> bool {
        self.has_glass
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedRegions {
    pub sidebar: ResolvedRegion,
    pub player_bar: ResolvedRegion,
    pub topbar: ResolvedRegion,
    pub titlebar: ResolvedRegion,
    pub queue: ResolvedRegion,
    pub cards: ResolvedRegion,
    pub menu: ResolvedRegion,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedCorners {
    pub card: f32,
    pub button: f32,
    pub panel: f32,
    pub popup: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedBorder {
    pub width: f32,
    pub color: Color32,
}

#[derive(Clone, Debug)]
pub struct ResolvedTheme {
    pub id: String,
    pub revision: u64,
    pub dark: bool,
    pub palette: Palette,
    pub background: BackgroundSpec,
    pub regions: ResolvedRegions,
    pub player_bar: PlayerBarStyle,
    pub sidebar: SidebarStyle,
    pub sidebar_flush_left: bool,
    pub corners: ResolvedCorners,
    pub border: Option<ResolvedBorder>,
    pub border_style: BorderStyle,
    pub scrollbar: ScrollbarSpec,
    pub font: FontStyle,
    pub font_family: Option<String>,
    pub override_now_playing_bg: bool,
    pub now_playing_bg: Option<BackgroundSpec>,
    pub main_fill: Color32,
    pub has_canvas_bg: bool,
}

impl ResolvedTheme {
    #[inline]
    pub fn region(&self, kind: RegionKind) -> &ResolvedRegion {
        match kind {
            RegionKind::Sidebar => &self.regions.sidebar,
            RegionKind::PlayerBar => &self.regions.player_bar,
            RegionKind::Topbar => &self.regions.topbar,
            RegionKind::Titlebar => &self.regions.titlebar,
            RegionKind::Queue => &self.regions.queue,
            RegionKind::Cards => &self.regions.cards,
            RegionKind::Menu => &self.regions.menu,
        }
    }

    pub fn player_bar_floating(&self) -> Option<Floating> {
        match self.player_bar {
            PlayerBarStyle::Docked => None,
            PlayerBarStyle::Floating {
                margin_x,
                margin_bottom,
                radius,
                shadow,
            } => {
                let mx = finite_clamp(margin_x, 12.0, 4.0, MAX_BAR_MARGIN_X).round() as i8;
                let mb =
                    finite_clamp(margin_bottom, 10.0, 4.0, MAX_BAR_MARGIN_BOTTOM).round() as i8;
                let r = radius.min(MAX_FLOAT_RADIUS);
                Some(Floating {
                    gaps: Margin {
                        left: mx,
                        right: mx,
                        top: 4,
                        bottom: mb,
                    },
                    radius: CornerRadius::same(r),
                    shadow: if shadow {
                        floating_shadow(self.dark)
                    } else {
                        Shadow::NONE
                    },
                    height: None,
                })
            }
        }
    }

    pub fn sidebar_floating(&self) -> Option<Floating> {
        match self.sidebar {
            SidebarStyle::Docked => None,
            SidebarStyle::Floating {
                margin,
                radius,
                shadow,
            } => {
                let m = finite_clamp(margin, 10.0, 4.0, MAX_SIDEBAR_MARGIN).round() as i8;
                let r = radius.min(MAX_FLOAT_RADIUS);
                let (left_gap, cr) = if self.sidebar_flush_left {
                    (
                        0,
                        CornerRadius {
                            nw: 0,
                            ne: r,
                            se: r,
                            sw: 0,
                        },
                    )
                } else {
                    (m, CornerRadius::same(r))
                };
                Some(Floating {
                    gaps: Margin {
                        left: left_gap,
                        right: (m / 2).max(4),
                        top: m,
                        bottom: m,
                    },
                    radius: cr,
                    shadow: if shadow {
                        floating_shadow(self.dark)
                    } else {
                        Shadow::NONE
                    },
                    height: None,
                })
            }
        }
    }

    #[inline]
    pub fn has_page_under_bar(&self) -> bool {
        matches!(self.player_bar, PlayerBarStyle::Floating { .. })
            || self.regions.player_bar.has_glass
    }

    #[inline]
    pub fn has_canvas_bg(&self) -> bool {
        self.has_canvas_bg
    }

    #[inline]
    pub fn main_surface_fill(&self) -> Color32 {
        self.main_fill
    }
}

fn floating_shadow(dark: bool) -> Shadow {
    Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: if dark {
            Color32::from_black_alpha(130)
        } else {
            Color32::from_black_alpha(45)
        },
    }
}

/// Relative luminance per WCAG 2.1 (`0.0` black .. `1.0` white).
pub fn relative_luminance(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let lin = |u: u8| {
        let s = f32::from(u) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// Composites `fg` over opaque `bg` in sRGB.
pub fn composite_over(fg: Color32, bg: Color32) -> Color32 {
    let [fr, fg_, fb, fa] = fg.to_srgba_unmultiplied();
    if fa == 255 {
        return Color32::from_rgb(fr, fg_, fb);
    }
    let [br, bg_, bb, _] = bg.to_srgba_unmultiplied();
    let a = f32::from(fa) / 255.0;
    let mix = |f: u8, b: u8| (f32::from(f) * a + f32::from(b) * (1.0 - a)).round() as u8;
    Color32::from_rgb(mix(fr, br), mix(fg_, bg_), mix(fb, bb))
}

/// WCAG 2.1 contrast ratio between `a` and `b` (`1.0` .. `21.0`).
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn lerp_rgb(a: Color32, b: Color32, t: f32) -> Color32 {
    let [ar, ag, ab, _] = a.to_srgba_unmultiplied();
    let [br, bg, bb, _] = b.to_srgba_unmultiplied();
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(mix(ar, br), mix(ag, bg), mix(ab, bb))
}

/// Nudges `fg` toward black or white just enough so its contrast against `bg`
/// is at least `min_ratio`, preserving hue as closely as possible.
pub fn ensure_contrast(fg: Color32, bg: Color32, min_ratio: f32) -> Color32 {
    let opaque_fg = composite_over(fg, bg);
    if contrast_ratio(opaque_fg, bg) >= min_ratio {
        return opaque_fg;
    }
    let pole = if contrast_ratio(Color32::WHITE, bg) >= contrast_ratio(Color32::BLACK, bg) {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    if contrast_ratio(pole, bg) < min_ratio {
        return pole;
    }
    let (mut lo, mut hi, mut best) = (0.0f32, 1.0f32, pole);
    for _ in 0..10 {
        let mid = (lo + hi) * 0.5;
        let cand = lerp_rgb(opaque_fg, pole, mid);
        if contrast_ratio(cand, bg) >= min_ratio {
            best = cand;
            hi = mid;
        } else {
            lo = mid;
        }
    }
    best
}

fn shift_surface(base: Color32, dark: bool, delta: f32) -> Color32 {
    lerp_rgb(
        base,
        if dark { Color32::WHITE } else { Color32::BLACK },
        delta,
    )
}

fn with_alpha(c: Color32, opacity: f32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let eff = ((f32::from(a) * opacity.clamp(0.0, 1.0)).round() as u32).min(255) as u8;
    Color32::from_rgba_unmultiplied(r, g, b, eff)
}

fn build_backdrop(spec: RegionGlassSpec) -> Option<Arc<Backdrop>> {
    let blur = spec.blur_px.clamp(0.0, MAX_BLUR_PX);
    let sat = spec.saturate.clamp(0.2, 2.5);
    let bri = spec.brightness.clamp(0.3, 1.8);
    if blur < 0.25 && (sat - 1.0).abs() < 0.02 && (bri - 1.0).abs() < 0.02 {
        return None;
    }
    let mut css = String::new();
    if blur >= 0.25 {
        css.push_str(&format!("blur({blur:.1}px) "));
    }
    if (sat - 1.0).abs() >= 0.02 {
        css.push_str(&format!("saturate({sat:.2}) "));
    }
    if (bri - 1.0).abs() >= 0.02 {
        css.push_str(&format!("brightness({bri:.2})"));
    }
    Backdrop::parse_cached(css.trim())
}

fn scale_brightness(c: Color32, brightness: f32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let k = brightness.clamp(0.3, 1.8);
    let ch = |u: u8| (f32::from(u) * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(ch(r), ch(g), ch(b))
}

fn resolve_region(spec: RegionGlassSpec, fallback_color: Color32) -> ResolvedRegion {
    let backdrop = build_backdrop(spec);
    let has_glass = backdrop.is_some();
    let has_fill = spec.fill.is_some() || spec.opacity < 0.999 || has_glass;
    let base = spec.fill.unwrap_or(fallback_color);
    let fill = with_alpha(base, spec.opacity);
    let fallback_fill = if has_glass && fill.a() < 24 {
        let bri = spec.brightness.clamp(0.3, 1.8);
        let tinted = scale_brightness(base, bri);
        let [r, g, b, _] = tinted.to_srgba_unmultiplied();
        let preview_alpha = if bri < 0.98 {
            ((1.0 - bri) * 240.0).clamp(64.0, 165.0).round() as u8
        } else if bri > 1.02 {
            ((bri - 1.0) * 180.0).clamp(56.0, 140.0).round() as u8
        } else {
            52
        };
        Some(Color32::from_rgba_unmultiplied(r, g, b, preview_alpha))
    } else {
        None
    };
    ResolvedRegion {
        fill,
        backdrop,
        has_glass,
        has_fill,
        fallback_fill,
    }
}

const fn corners(card: f32, button: f32, panel: f32, popup: f32) -> ResolvedCorners {
    ResolvedCorners {
        card,
        button,
        panel,
        popup,
    }
}

fn resolve_corners(style: CornerStyle) -> ResolvedCorners {
    match style {
        CornerStyle::Sharp => corners(0.0, 0.0, 0.0, 0.0),
        CornerStyle::Subtle => corners(6.0, 6.0, 6.0, 8.0),
        CornerStyle::Default => corners(10.0, 8.0, 12.0, 12.0),
        CornerStyle::Rounded => corners(16.0, 16.0, 18.0, 16.0),
    }
}

fn resolve_border(style: BorderStyle, palette: &Palette) -> Option<ResolvedBorder> {
    match style {
        BorderStyle::None => None,
        BorderStyle::Subtle => Some(ResolvedBorder {
            width: 1.0,
            color: palette.hairline(),
        }),
        BorderStyle::Crisp => Some(ResolvedBorder {
            width: 1.0,
            color: palette.outline,
        }),
        BorderStyle::Accent { width, color } => Some(ResolvedBorder {
            width: width.clamp(0.5, MAX_BORDER_WIDTH),
            color: color.unwrap_or(palette.accent),
        }),
    }
}

fn bg_has_canvas(bg: &BackgroundSpec) -> bool {
    match bg {
        BackgroundSpec::Solid(c) => c.a() > 0,
        BackgroundSpec::LinearGradient { stops, .. }
        | BackgroundSpec::RadialGradient { stops, .. } => !stops.is_empty(),
        BackgroundSpec::Wallpaper { source, .. } => source.is_safe(),
        BackgroundSpec::Layered { base, layers } => base.a() > 0 || !layers.is_empty(),
    }
}

fn canvas_has_color(bg: &BackgroundSpec) -> bool {
    match bg {
        BackgroundSpec::Solid(c) => c.a() > 0,
        BackgroundSpec::LinearGradient { stops, .. }
        | BackgroundSpec::RadialGradient { stops, .. } => !stops.is_empty(),
        BackgroundSpec::Wallpaper { .. } => false,
        BackgroundSpec::Layered { base, layers } => {
            base.a() > 0
                || layers.iter().any(|l| match l {
                    BackgroundLayer::Linear { stops, .. }
                    | BackgroundLayer::Radial { stops, .. } => !stops.is_empty(),
                    BackgroundLayer::Dots { .. } | BackgroundLayer::Wallpaper { .. } => false,
                })
        }
    }
}

fn sample_canvas_at(bg: &BackgroundSpec, base: Color32, nx: f32, ny: f32) -> Color32 {
    match bg {
        BackgroundSpec::Solid(c) => composite_over(*c, base),
        BackgroundSpec::LinearGradient {
            angle_deg,
            stops,
            oklab,
        } => composite_over(eval_linear_at(nx, ny, *angle_deg, stops, *oklab), base),
        BackgroundSpec::RadialGradient {
            center,
            radius,
            stops,
        } => composite_over(
            eval_radial_at(
                nx,
                ny,
                *center,
                [*radius, *radius],
                stops,
                false,
                16.0 / 9.0,
            ),
            base,
        ),
        BackgroundSpec::Wallpaper { dim, tint, .. } => {
            let dim_a = (finite_clamp(*dim, 0.0, 0.0, 0.95) * 255.0).round() as u8;
            let mut c = composite_over(Color32::from_black_alpha(dim_a), base);
            if let Some(t) = tint {
                c = composite_over(*t, c);
            }
            c
        }
        BackgroundSpec::Layered {
            base: layer_base,
            layers,
        } => {
            let mut c = composite_over(*layer_base, base);
            for layer in layers {
                match layer {
                    BackgroundLayer::Linear {
                        angle_deg,
                        stops,
                        oklab,
                    } => {
                        let s = eval_linear_at(nx, ny, *angle_deg, stops, *oklab);
                        c = composite_over(s, c);
                    }
                    BackgroundLayer::Radial {
                        center,
                        radius,
                        stops,
                        is_circle,
                    } => {
                        let s =
                            eval_radial_at(nx, ny, *center, *radius, stops, *is_circle, 16.0 / 9.0);
                        c = composite_over(s, c);
                    }
                    BackgroundLayer::Dots { .. } | BackgroundLayer::Wallpaper { .. } => {}
                }
            }
            c
        }
    }
}

fn sample_canvas_grid(bg: &BackgroundSpec, base: Color32) -> [Color32; 9] {
    const PTS: [f32; 3] = [0.15, 0.5, 0.85];
    let mut out = [base; 9];
    let mut i = 0;
    for ny in PTS {
        for nx in PTS {
            out[i] = sample_canvas_at(bg, base, nx, ny);
            i += 1;
        }
    }
    out
}

fn average_colors(samples: &[Color32; 9]) -> Color32 {
    let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
    for c in samples {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        sr += u32::from(r);
        sg += u32::from(g);
        sb += u32::from(b);
    }
    Color32::from_rgb(
        ((sr + 4) / 9) as u8,
        ((sg + 4) / 9) as u8,
        ((sb + 4) / 9) as u8,
    )
}

fn worst_same_polarity_sample(samples: &[Color32; 9], dark: bool, fallback: Color32) -> Color32 {
    let mut best = fallback;
    let mut best_lum = relative_luminance(fallback);
    for &c in samples {
        let lum = relative_luminance(c);
        let same_side = (lum < 0.179) == dark;
        if same_side && ((dark && lum > best_lum) || (!dark && lum < best_lum)) {
            best = c;
            best_lum = lum;
        }
    }
    best
}

/// Nudges a surface background toward `anchor` until `text` achieves at least
/// `min_ratio` contrast against it.
fn clamp_surface_for_text(bg: Color32, text: Color32, anchor: Color32, min_ratio: f32) -> Color32 {
    if contrast_ratio(text, bg) >= min_ratio {
        return bg;
    }
    if contrast_ratio(text, anchor) < min_ratio {
        return anchor;
    }
    let (mut lo, mut hi, mut best) = (0.0f32, 1.0f32, anchor);
    for _ in 0..10 {
        let mid = (lo + hi) * 0.5;
        let cand = lerp_rgb(bg, anchor, mid);
        if contrast_ratio(text, cand) >= min_ratio {
            best = cand;
            hi = mid;
        } else {
            lo = mid;
        }
    }
    best
}

fn clamp_translucent_card(
    fill: Color32,
    text: Color32,
    visual_bg: Color32,
    anchor: Color32,
    min_ratio: f32,
) -> Color32 {
    let eff = composite_over(fill, visual_bg);
    if contrast_ratio(text, eff) >= min_ratio {
        return fill;
    }
    let [r, g, b, a] = fill.to_srgba_unmultiplied();
    if a == 0 {
        return fill;
    }
    let opaque_fill = Color32::from_rgb(r, g, b);
    let (mut lo, mut hi, mut best) = (0.0f32, 1.0f32, anchor);
    for _ in 0..10 {
        let mid = (lo + hi) * 0.5;
        let cand_rgb = lerp_rgb(opaque_fill, anchor, mid);
        let [cr, cg, cb, _] = cand_rgb.to_srgba_unmultiplied();
        let cand = Color32::from_rgba_unmultiplied(cr, cg, cb, a);
        if contrast_ratio(text, composite_over(cand, visual_bg)) >= min_ratio {
            best = cand_rgb;
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let [br, bg_, bb, _] = best.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(br, bg_, bb, a)
}

/// Resolves a [`NativeTheme`] for the current `system_dark` mode.
/// Returns `None` for `"builtin:default"` or when an Adaptive theme leaves the
/// active dark/light mode unstyled (stock TIDAL).
pub fn resolve(theme: &NativeTheme, system_dark: bool, revision: u64) -> Option<ResolvedTheme> {
    if theme.id == DEFAULT_ID {
        return None;
    }
    let (variant, dark) = theme.variant_for(system_dark)?;
    Some(resolve_variant(theme.id.clone(), variant, dark, revision))
}

/// Resolves one concrete [`ThemeVariant`] into a WCAG-safe [`ResolvedTheme`].
pub fn resolve_variant(
    id: String,
    variant: &ThemeVariant,
    dark: bool,
    revision: u64,
) -> ResolvedTheme {
    let mut v = variant.clone();
    v.sanitize();

    let ps = v.palette;
    let has_canvas_bg = bg_has_canvas(&v.background);
    let raw_base = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let raw_window = ps
        .window
        .map(|c| composite_over(c, raw_base.window))
        .unwrap_or(raw_base.window);
    let canvas_grid = sample_canvas_grid(&v.background, raw_window);
    let effective_canvas_bg = average_colors(&canvas_grid);
    let canvas_drives_main = canvas_has_color(&v.background) && ps.main.is_none_or(|c| c.a() < 240);
    let effective_dark = if canvas_drives_main {
        relative_luminance(effective_canvas_bg) < 0.179
    } else {
        dark
    };
    let base = if effective_dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let pure_glass = ps.is_empty() && !has_canvas_bg;
    let same_polarity = |c: Color32| (relative_luminance(c) < 0.179) == effective_dark;

    let window = match ps.window {
        Some(w) => {
            let c = composite_over(w, base.window);
            if canvas_drives_main && !same_polarity(c) {
                effective_canvas_bg
            } else {
                c
            }
        }
        None if canvas_drives_main => effective_canvas_bg,
        None => base.window,
    };
    let visual_bg = if canvas_drives_main {
        effective_canvas_bg
    } else {
        window
    };
    let pick =
        |opt: Option<Color32>, fb: Color32| opt.map(|c| composite_over(c, window)).unwrap_or(fb);
    let has_win = ps.window.is_some() || canvas_drives_main;
    let lift = |on: bool, src: Color32, d: f32, stock: Color32| {
        if on {
            shift_surface(src, effective_dark, d)
        } else {
            stock
        }
    };
    let mut panel = pick(
        ps.panel.or(ps.sidebar),
        lift(has_win, window, 0.04, base.panel),
    );
    let mut surface = pick(
        ps.surface.or(ps.card),
        lift(has_win, window, 0.09, base.surface),
    );
    let mut surface_hover = pick(
        ps.surface_hover,
        shift_surface(surface, effective_dark, 0.06),
    );
    let mut surface_active = pick(
        ps.surface_active,
        shift_surface(surface, effective_dark, 0.12),
    );
    let outline = pick(ps.hairline, lift(has_win, surface, 0.14, base.outline));
    let mut overlay = pick(
        ps.overlay,
        lift(has_win || ps.surface.is_some(), surface, 0.05, base.overlay),
    );

    // Solve global text contrast FIRST against main canvas/window only so
    // opposite-polarity overlay, sidebar, or player bar fills never drag text
    // into unreadable mid-grey.
    let worst_grid = worst_same_polarity_sample(&canvas_grid, effective_dark, visual_bg);
    let mut text = ps.text.unwrap_or(base.text);
    for bg in [visual_bg, worst_grid, window] {
        text = ensure_contrast(text, bg, 4.5);
    }

    // Clamp panel, surface ladder, and overlay to match theme polarity and
    // maintain >= 4.5:1 contrast with global text.
    let surface_pole = if effective_dark {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let surface_anchor = if contrast_ratio(text, visual_bg) >= 4.5 {
        visual_bg
    } else {
        surface_pole
    };
    if !same_polarity(panel) {
        panel = lift(has_win, window, 0.04, base.panel);
    }
    panel = clamp_surface_for_text(panel, text, surface_anchor, 4.5);

    if !same_polarity(surface) {
        surface = lift(has_win, window, 0.09, base.surface);
    }
    surface = clamp_surface_for_text(surface, text, surface_anchor, 4.5);
    if surface == window && surface_hover == window {
        surface = clamp_surface_for_text(
            shift_surface(window, effective_dark, 0.05),
            text,
            surface_anchor,
            4.5,
        );
    }

    if !same_polarity(surface_hover) {
        surface_hover = shift_surface(surface, effective_dark, 0.06);
    }
    surface_hover = clamp_surface_for_text(surface_hover, text, surface_anchor, 4.5);
    let surface_lum = relative_luminance(surface);
    let hover_lum = relative_luminance(surface_hover);
    let hover_too_dim = if effective_dark {
        hover_lum <= surface_lum + 0.002
    } else {
        hover_lum >= surface_lum - 0.002
    };
    if surface_hover == surface || hover_too_dim {
        surface_hover = clamp_surface_for_text(
            shift_surface(surface, effective_dark, 0.06),
            text,
            surface_anchor,
            4.5,
        );
    }

    if !same_polarity(surface_active) {
        surface_active = shift_surface(surface_hover, effective_dark, 0.06);
    }
    surface_active = clamp_surface_for_text(surface_active, text, surface_anchor, 4.5);
    let hover_lum = relative_luminance(surface_hover);
    let active_lum = relative_luminance(surface_active);
    let active_too_dim = if effective_dark {
        active_lum <= hover_lum + 0.002
    } else {
        active_lum >= hover_lum - 0.002
    };
    if active_too_dim {
        surface_active = clamp_surface_for_text(
            shift_surface(surface_hover, effective_dark, 0.08),
            text,
            surface_anchor,
            4.5,
        );
    }

    if !same_polarity(overlay) {
        overlay = shift_surface(surface, effective_dark, 0.05);
    }
    overlay = clamp_surface_for_text(overlay, text, surface_anchor, 4.5);

    let sidebar_bg = ps.sidebar.unwrap_or(panel);
    let player_bar_bg = ps.player_bar.unwrap_or(if effective_dark && pure_glass {
        Color32::from_rgb(0x1E, 0x1E, 0x1E)
    } else {
        panel
    });
    let card_bg = ps.card.unwrap_or(surface);

    let mut regions = ResolvedRegions {
        sidebar: resolve_region(v.regions.sidebar, sidebar_bg),
        player_bar: resolve_region(v.regions.player_bar, player_bar_bg),
        topbar: resolve_region(v.regions.topbar, window),
        titlebar: resolve_region(v.regions.titlebar, window),
        queue: resolve_region(v.regions.queue, overlay),
        cards: resolve_region(v.regions.cards, card_bg),
        menu: resolve_region(v.regions.menu, overlay),
    };
    regions.cards.fill =
        clamp_translucent_card(regions.cards.fill, text, visual_bg, surface_anchor, 4.5);
    // Minimum alpha (0.86 opacity) for light-mode glass menus/dropdowns so
    // dark artwork scrolling behind a popup never creates muddy blotches.
    const LIGHT_MENU_MIN_ALPHA: u8 = 220;
    if regions.menu.has_fill {
        let [mr, mg, mb, ma] = regions.menu.fill.to_srgba_unmultiplied();
        let opaque_rgb = Color32::from_rgb(mr, mg, mb);
        let eff_menu = composite_over(regions.menu.fill, visual_bg);
        if ma == 0 || !same_polarity(opaque_rgb) || !same_polarity(eff_menu) {
            let [or, og, ob, _] = overlay.to_srgba_unmultiplied();
            regions.menu.fill = Color32::from_rgba_unmultiplied(or, og, ob, ma);
        }
        if !effective_dark {
            let [fr, fg, fb, fa] = regions.menu.fill.to_srgba_unmultiplied();
            if fa < LIGHT_MENU_MIN_ALPHA {
                regions.menu.fill =
                    Color32::from_rgba_unmultiplied(fr, fg, fb, LIGHT_MENU_MIN_ALPHA);
            }
        }
        regions.menu.fill =
            clamp_translucent_card(regions.menu.fill, text, visual_bg, surface_anchor, 4.5);
    }
    if regions.queue.has_fill {
        let [qr, qg, qb, qa] = regions.queue.fill.to_srgba_unmultiplied();
        if qa > 0 {
            let opaque_rgb = Color32::from_rgb(qr, qg, qb);
            let eff_queue = composite_over(regions.queue.fill, visual_bg);
            if !same_polarity(opaque_rgb) || !same_polarity(eff_queue) {
                let [or, og, ob, _] = overlay.to_srgba_unmultiplied();
                regions.queue.fill = Color32::from_rgba_unmultiplied(or, og, ob, qa);
            }
            regions.queue.fill =
                clamp_translucent_card(regions.queue.fill, text, visual_bg, surface_anchor, 4.5);
        }
    }
    if regions.sidebar.has_fill && regions.sidebar.fill.a() > 0 {
        regions.sidebar.fill =
            clamp_translucent_card(regions.sidebar.fill, text, visual_bg, surface_anchor, 4.5);
    }
    if regions.player_bar.has_fill && regions.player_bar.fill.a() > 0 {
        regions.player_bar.fill = clamp_translucent_card(
            regions.player_bar.fill,
            text,
            visual_bg,
            surface_anchor,
            4.5,
        );
    }

    let mut secondary = ps.secondary.unwrap_or(base.secondary);
    for bg in [visual_bg, worst_grid, window] {
        secondary = ensure_contrast(secondary, bg, 3.0);
    }
    let mut accent = ps.accent.or(ps.playing_lossless).unwrap_or(base.accent);
    for bg in [visual_bg, window] {
        accent = ensure_contrast(accent, bg, 3.0);
    }
    let mut dim = match ps.dim {
        Some(d) if contrast_ratio(composite_over(d, visual_bg), visual_bg) >= 1.25 => {
            let [dr, dg, db, _] = d.to_srgba_unmultiplied();
            let max_ch = dr.max(dg).max(db);
            let chroma = max_ch.saturating_sub(dr.min(dg).min(db));
            let sat = if max_ch == 0 {
                0.0
            } else {
                f32::from(chroma) / f32::from(max_ch)
            };
            let [ar, ag, ab, _] = accent.to_srgba_unmultiplied();
            let acc_dist = (f32::from(dr) - f32::from(ar)).abs()
                + (f32::from(dg) - f32::from(ag)).abs()
                + (f32::from(db) - f32::from(ab)).abs();
            // Softly calm overly neon dim tones that compete with accent.
            if chroma >= 90 && (acc_dist < 220.0 || sat > 0.50) {
                let neutral_mid = lerp_rgb(visual_bg, text, 0.56);
                lerp_rgb(d, neutral_mid, 0.45)
            } else {
                d
            }
        }
        Some(_) => lerp_rgb(visual_bg, secondary, 0.58),
        None => base.dim,
    };
    for bg in [visual_bg, worst_grid, window, surface] {
        dim = ensure_contrast(dim, bg, 2.6);
    }
    let accent_hover = shift_surface(accent, effective_dark, 0.14);
    let on_accent =
        if contrast_ratio(Color32::BLACK, accent) >= contrast_ratio(Color32::WHITE, accent) {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
    let warning = ensure_contrast(ps.playing_max.unwrap_or(base.warning), visual_bg, 3.0);
    let danger = ensure_contrast(ps.danger.unwrap_or(base.danger), visual_bg, 3.0);

    let corners = resolve_corners(v.corners);
    let palette = Palette {
        dark: effective_dark,
        window,
        panel,
        surface,
        surface_hover,
        surface_active,
        outline,
        text,
        secondary,
        dim,
        accent,
        accent_hover,
        on_accent,
        danger,
        warning,
        overlay,
        shadow: base.shadow,
        themed: !pure_glass,
        own_surfaces: pure_glass,
        own_menu: ps.overlay.is_some() || !pure_glass,
        radius: corners.card.round() as u8,
    };

    let border = resolve_border(v.border, &palette);
    let main_fill = match ps.main {
        Some(c) => c,
        None if has_canvas_bg => Color32::TRANSPARENT,
        None => window,
    };

    ResolvedTheme {
        id,
        revision,
        dark: effective_dark,
        palette,
        background: v.background,
        regions,
        player_bar: v.player_bar,
        sidebar: v.sidebar,
        sidebar_flush_left: v.sidebar_flush_left,
        corners,
        border,
        border_style: v.border,
        scrollbar: v.scrollbar,
        font: v.font,
        font_family: v.font_family,
        override_now_playing_bg: v.override_now_playing_bg,
        now_playing_bg: v.now_playing_bg,
        main_fill,
        has_canvas_bg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_theme::schema::{PaletteSpec, ThemeMode};

    #[test]
    fn contrast_guard_lifts_unreadable_text_on_dark_and_light() {
        let lifted_dark = ensure_contrast(Color32::from_rgb(12, 12, 14), Color32::BLACK, 4.5);
        assert!(contrast_ratio(lifted_dark, Color32::BLACK) >= 4.5);

        let lifted_light = ensure_contrast(Color32::from_rgb(245, 245, 248), Color32::WHITE, 4.5);
        assert!(contrast_ratio(lifted_light, Color32::WHITE) >= 4.5);
    }

    #[test]
    fn adaptive_light_only_theme_returns_none_in_dark_mode() {
        let theme = NativeTheme {
            id: "test:light-only".into(),
            name: "Light Only".into(),
            mode: ThemeMode::Adaptive,
            dark: None,
            light: Some(ThemeVariant {
                palette: PaletteSpec {
                    window: Some(Color32::from_rgb(245, 245, 250)),
                    ..PaletteSpec::default()
                },
                ..ThemeVariant::default()
            }),
            ..NativeTheme::default()
        };
        assert!(resolve(&theme, true, 1).is_none());
        let light = resolve(&theme, false, 1).expect("light variant resolves");
        assert!(!light.dark);
        assert!(contrast_ratio(light.palette.text, light.palette.window) >= 4.5);
    }

    #[test]
    fn floating_margins_and_blur_are_clamped_to_safe_bounds() {
        let mut v = ThemeVariant {
            player_bar: PlayerBarStyle::Floating {
                margin_x: 999.0,
                margin_bottom: 999.0,
                radius: 200,
                shadow: true,
            },
            sidebar: SidebarStyle::Floating {
                margin: 999.0,
                radius: 200,
                shadow: true,
            },
            ..ThemeVariant::default()
        };
        v.regions.player_bar.blur_px = 500.0;
        let r = resolve_variant("test:clamp".into(), &v, true, 1);
        let pb = r.player_bar_floating().unwrap();
        assert_eq!(pb.gaps.left, MAX_BAR_MARGIN_X as i8);
        assert_eq!(pb.gaps.bottom, MAX_BAR_MARGIN_BOTTOM as i8);
        assert_eq!(pb.radius.nw, MAX_FLOAT_RADIUS);
        let sb = r.sidebar_floating().unwrap();
        assert_eq!(sb.gaps.left, MAX_SIDEBAR_MARGIN as i8);
        assert_eq!(sb.radius.nw, MAX_FLOAT_RADIUS);
        assert!(r.regions.player_bar.backdrop.as_ref().unwrap().blur <= MAX_BLUR_PX + 0.1);
    }

    #[test]
    fn canvas_aware_contrast_handles_light_gradient_over_black_window() {
        let v = ThemeVariant {
            palette: PaletteSpec {
                window: Some(Color32::BLACK),
                text: Some(Color32::from_rgb(0x5A, 0x58, 0x65)),
                secondary: Some(Color32::from_rgb(0x88, 0x84, 0x90)),
                ..PaletteSpec::default()
            },
            background: BackgroundSpec::Layered {
                base: Color32::BLACK,
                layers: vec![
                    BackgroundLayer::Linear {
                        angle_deg: 180.0,
                        stops: vec![
                            (0.0, Color32::from_rgb(0xDB, 0xDB, 0xDB)),
                            (1.0, Color32::from_rgb(0xDB, 0xDB, 0xDB)),
                        ],
                        oklab: false,
                    },
                    BackgroundLayer::Radial {
                        center: [0.5, 0.5],
                        radius: [0.8, 0.8],
                        stops: vec![
                            (0.0, Color32::from_rgba_unmultiplied(0x80, 0x52, 0x88, 120)),
                            (1.0, Color32::TRANSPARENT),
                        ],
                        is_circle: false,
                    },
                ],
            },
            ..ThemeVariant::default()
        };
        let r = resolve_variant("test:light-over-black".into(), &v, true, 1);
        assert!(!r.dark, "opaque light gradient over black window is light");
        assert!(!r.palette.dark);
        assert!(relative_luminance(r.palette.surface) > 0.25);
        assert!(contrast_ratio(r.palette.text, r.palette.window) >= 4.5);
        assert!(contrast_ratio(r.palette.text, r.palette.surface) >= 4.5);
        assert!(contrast_ratio(r.palette.secondary, r.palette.window) >= 3.0);
    }

    #[test]
    fn canvas_aware_contrast_clamps_washed_out_cards_on_dark_canvas() {
        let mut v = ThemeVariant {
            palette: PaletteSpec {
                window: Some(Color32::from_rgb(0x0B, 0x0D, 0x18)),
                surface: Some(Color32::from_rgb(0x91, 0x91, 0x91)),
                card: Some(Color32::from_rgb(0x91, 0x91, 0x91)),
                text: Some(Color32::WHITE),
                ..PaletteSpec::default()
            },
            background: BackgroundSpec::Solid(Color32::from_rgb(0x0B, 0x0D, 0x18)),
            ..ThemeVariant::default()
        };
        v.regions.cards.fill = Some(Color32::from_rgb(0x91, 0x91, 0x91));
        v.regions.cards.opacity = 0.85;
        let r = resolve_variant("test:dark-cards".into(), &v, true, 1);
        assert!(r.dark);
        assert!(contrast_ratio(r.palette.text, r.palette.surface) >= 4.5);
        let eff_card = composite_over(r.regions.cards.fill, r.palette.window);
        assert!(contrast_ratio(r.palette.text, eff_card) >= 4.5);
    }

    #[test]
    fn opposite_polarity_overlay_and_chrome_never_drag_global_text_to_grey() {
        let mut v = ThemeVariant {
            palette: PaletteSpec {
                window: Some(Color32::BLACK),
                sidebar: Some(Color32::from_rgb(0xE8, 0xE6, 0xF0)),
                player_bar: Some(Color32::from_rgb(0xEC, 0xE8, 0xF5)),
                overlay: Some(Color32::from_rgb(0xD4, 0xD3, 0xD8)),
                surface: Some(Color32::BLACK),
                surface_hover: Some(Color32::BLACK),
                surface_active: Some(Color32::BLACK),
                text: Some(Color32::WHITE),
                ..PaletteSpec::default()
            },
            background: BackgroundSpec::Solid(Color32::BLACK),
            ..ThemeVariant::default()
        };
        v.regions.menu.fill = Some(Color32::from_rgb(0xD4, 0xD3, 0xD8));
        v.regions.menu.opacity = 0.9;
        let r = resolve_variant("test:opposite-overlay".into(), &v, true, 1);
        assert!(r.dark);
        assert_eq!(r.palette.text, Color32::WHITE);
        assert!(relative_luminance(r.palette.overlay) < 0.179);
        assert!(contrast_ratio(r.palette.text, r.palette.overlay) >= 4.5);
        assert!(contrast_ratio(r.palette.text, r.palette.panel) >= 4.5);
        assert!(
            relative_luminance(r.palette.surface_active)
                > relative_luminance(r.palette.surface_hover)
        );
        assert_ne!(r.palette.surface, r.palette.window);
        let eff_menu = composite_over(r.region(RegionKind::Menu).fill, r.palette.window);
        assert!(contrast_ratio(r.palette.text, eff_menu) >= 4.5);
    }

    #[test]
    fn translucent_main_over_layered_gradient_keeps_canvas_driving_main() {
        let v = ThemeVariant {
            palette: PaletteSpec {
                window: Some(Color32::from_rgb(0x1E, 0x1E, 0x2E)),
                main: Some(Color32::from_rgba_unmultiplied(0x1E, 0x1E, 0x2E, 224)),
                ..PaletteSpec::default()
            },
            background: BackgroundSpec::Layered {
                base: Color32::from_rgb(0xF5, 0xEC, 0xF8),
                layers: vec![BackgroundLayer::Linear {
                    angle_deg: 180.0,
                    stops: vec![
                        (0.0, Color32::from_rgb(0xF5, 0xEC, 0xF8)),
                        (1.0, Color32::from_rgb(0xE8, 0xF0, 0xFC)),
                    ],
                    oklab: false,
                }],
            },
            ..ThemeVariant::default()
        };
        let r = resolve_variant("test:translucent-main".into(), &v, true, 1);
        assert!(!r.dark, "translucent main lets light gradient drive mode");
        assert!(r.main_surface_fill().a() < 240);
    }

    #[test]
    fn collapsed_dim_color_is_rescued_above_minimum_contrast() {
        let v = ThemeVariant {
            palette: PaletteSpec {
                window: Some(Color32::BLACK),
                surface: Some(Color32::from_rgb(0x17, 0x17, 0x19)),
                text: Some(Color32::WHITE),
                dim: Some(Color32::BLACK),
                ..PaletteSpec::default()
            },
            background: BackgroundSpec::Solid(Color32::BLACK),
            ..ThemeVariant::default()
        };
        let r = resolve_variant("test:black-dim".into(), &v, true, 1);
        assert!(contrast_ratio(r.palette.dim, r.palette.window) >= 2.6);
        assert!(contrast_ratio(r.palette.dim, r.palette.surface) >= 2.6);
        assert_ne!(r.palette.dim, Color32::BLACK);
    }

    #[test]
    fn light_glass_menu_enforces_minimum_opacity_floor() {
        let mut v = ThemeVariant {
            palette: PaletteSpec {
                window: Some(Color32::from_rgb(0xF5, 0xEC, 0xF8)),
                overlay: Some(Color32::WHITE),
                text: Some(Color32::from_rgb(0x18, 0x12, 0x24)),
                ..PaletteSpec::default()
            },
            background: BackgroundSpec::Solid(Color32::from_rgb(0xF5, 0xEC, 0xF8)),
            ..ThemeVariant::default()
        };
        v.regions.menu = RegionGlassSpec {
            fill: Some(Color32::WHITE),
            opacity: 0.62,
            blur_px: 16.0,
            saturate: 1.15,
            brightness: 1.0,
        };
        let r = resolve_variant("test:light-menu-glass".into(), &v, false, 1);
        assert!(!r.dark);
        let menu = r.region(RegionKind::Menu);
        assert!(menu.has_glass());
        assert!(
            menu.fill.a() >= 220,
            "light glass menu alpha {} must be >= 220 (0.86 opacity)",
            menu.fill.a()
        );
    }

    #[test]
    fn monotonic_dark_ladder_queue_polarity_split_chrome_dim_and_clear_glass() {
        let mut v = ThemeVariant {
            palette: PaletteSpec {
                window: Some(Color32::from_rgb(0x05, 0x05, 0x08)),
                surface: Some(Color32::from_rgb(0x20, 0x20, 0x26)),
                surface_hover: Some(Color32::from_rgb(0x10, 0x10, 0x14)),
                surface_active: Some(Color32::from_rgb(0x12, 0x12, 0x16)),
                text: Some(Color32::WHITE),
                secondary: Some(Color32::from_rgb(0xC0, 0xA0, 0xF0)),
                dim: Some(Color32::from_rgb(0x7E, 0xFF, 0x9A)),
                accent: Some(Color32::from_rgb(0xC1, 0xFF, 0x24)),
                ..PaletteSpec::default()
            },
            background: BackgroundSpec::Solid(Color32::from_rgb(0x05, 0x05, 0x08)),
            sidebar: SidebarStyle::Floating {
                margin: 10.0,
                radius: 20,
                shadow: true,
            },
            sidebar_flush_left: true,
            ..ThemeVariant::default()
        };
        // Opposite-polarity pastel queue & split-polarity light sidebar/player bar.
        v.regions.queue.fill = Some(Color32::from_rgb(0xFF, 0xC8, 0xEE));
        v.regions.queue.opacity = 0.7;
        v.regions.sidebar.fill = Some(Color32::from_rgb(0xB8, 0xAF, 0xA9));
        v.regions.sidebar.opacity = 0.79;
        v.regions.player_bar.fill = Some(Color32::from_rgb(0xBA, 0xB1, 0xAA));
        v.regions.player_bar.opacity = 0.85;
        // Clear darkened frosted glass topbar (`rgba(25,25,25,0)` + `blur(12px) brightness(0.7)`).
        v.regions.topbar = RegionGlassSpec {
            fill: Some(Color32::from_rgb(0x19, 0x19, 0x19)),
            opacity: 0.0,
            blur_px: 12.0,
            saturate: 1.3,
            brightness: 0.7,
        };

        let r = resolve_variant("test:wave17c-resolve".into(), &v, true, 1);
        assert!(
            relative_luminance(r.palette.surface_hover) > relative_luminance(r.palette.surface)
        );
        assert!(
            relative_luminance(r.palette.surface_active)
                > relative_luminance(r.palette.surface_hover)
        );
        let eff_queue = composite_over(r.region(RegionKind::Queue).fill, r.palette.window);
        assert!(relative_luminance(eff_queue) < 0.179);
        assert!(contrast_ratio(r.palette.text, eff_queue) >= 4.5);

        let eff_side = composite_over(r.region(RegionKind::Sidebar).fill, r.palette.window);
        let eff_bar = composite_over(r.region(RegionKind::PlayerBar).fill, r.palette.window);
        assert!(contrast_ratio(r.palette.text, eff_side) >= 4.5);
        assert!(contrast_ratio(r.palette.text, eff_bar) >= 4.5);

        // Neon dim near accent is softly calmed without losing readability.
        let [dr, dg, db, _] = r.palette.dim.to_srgba_unmultiplied();
        let dim_chroma = dr.max(dg).max(db).saturating_sub(dr.min(dg).min(db));
        assert!(
            dim_chroma < 100,
            "dim should be softly calmed: {:?}",
            r.palette.dim
        );
        assert!(contrast_ratio(r.palette.dim, r.palette.window) >= 2.6);

        // Clear darkened glass derives a visible fallback tint instead of transparent/opaque black.
        let fb = r
            .region(RegionKind::Topbar)
            .fallback_fill
            .expect("clear-glass fallback");
        assert!(fb.a() >= 50 && fb.a() <= 180);

        // Flush-left floating sidebar keeps 0 left gap and `0 R R 0` corners.
        let sb = r.sidebar_floating().expect("floating sidebar");
        assert_eq!(sb.gaps.left, 0);
        assert_eq!(sb.radius.nw, 0);
        assert_eq!(sb.radius.sw, 0);
        assert_eq!(sb.radius.ne, 20);
        assert_eq!(sb.radius.se, 20);
    }
}
