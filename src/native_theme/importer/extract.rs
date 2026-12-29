//! Semantic `ThemeVariant` extractor: variable resolution, `light-dark()`,
//! palette synthesis, and WCAG contrast safety net (Stages 3 & 4).

use std::collections::BTreeMap;

use egui::Color32;

use crate::theme::Palette;
use crate::ui::plugin_dom;
use crate::ui::plugin_slots::css;

use super::super::resolve::{contrast_ratio, ensure_contrast, relative_luminance};
use super::super::schema::{PaletteSpec, RegionsSpec, ThemeVariant};
use super::background::{
    build_background_spec, composite_canvas, extract_background_layers, extract_now_playing_bg,
    layer_occludes_base, region_gradient_tint,
};
use super::chrome::{
    extract_border, extract_corners, extract_font, extract_layout, extract_regions,
    extract_scrollbar, infer_chrome_dark,
};
use super::parse::{expand_light_dark, split_important};
use super::targets::{ParsedPass, Pseudo, Target};
use super::{color_chroma, opaque, opaque_over};

#[derive(Clone, Debug)]
pub(super) struct PassMeta {
    pub styled: bool,
    pub effective_dark: bool,
    pub pure_glass: bool,
    pub scheme_sensitive: bool,
}

/// Extracts a complete [`ThemeVariant`] for one color scheme (`light` = false
/// for Dark, true for Light), plus pass metadata and import warnings.
pub(super) fn extract_variant(
    pass: &ParsedPass,
    light: bool,
) -> (ThemeVariant, PassMeta, Vec<String>) {
    let base_palette = if light {
        Palette::light()
    } else {
        Palette::dark()
    };
    let vars = build_vars(pass, &base_palette);
    let mut warnings = Vec::new();

    let (bg_base_fill, bg_layers, has_explicit_canvas, main_has_bg_image) =
        extract_background_layers(pass, &vars, light, &mut warnings);
    let raw_window = explicit_window_color(pass, &vars, light)
        .or(bg_base_fill.filter(|c| c.a() >= 128).map(opaque));

    let canvas_seed = raw_window.unwrap_or(base_palette.window);
    let effective_canvas = composite_canvas(canvas_seed, &bg_layers);
    let canvas_occludes_base = bg_layers.iter().any(layer_occludes_base);
    let polarity_flipped = raw_window.is_some_and(|rw| {
        (relative_luminance(rw) < 0.22) != (relative_luminance(effective_canvas) < 0.22)
    });
    let visual_window = if canvas_occludes_base && (raw_window.is_none() || polarity_flipped) {
        Some(effective_canvas)
    } else {
        raw_window.or_else(|| (effective_canvas != base_palette.window).then_some(effective_canvas))
    };
    let mut effective_dark = relative_luminance(effective_canvas) < 0.22;

    let regions = extract_regions(pass, &vars, light);
    let no_bg_layers = bg_layers.is_empty();
    let mut palette = extract_palette(
        pass,
        &vars,
        light,
        &base_palette,
        visual_window,
        effective_canvas,
        effective_dark,
        &regions,
        main_has_bg_image,
    );

    let any_glass = regions.sidebar.blur_px > 0.0
        || regions.player_bar.blur_px > 0.0
        || regions.topbar.blur_px > 0.0
        || regions.titlebar.blur_px > 0.0
        || regions.queue.blur_px > 0.0
        || regions.cards.blur_px > 0.0
        || regions.menu.blur_px > 0.0;
    let pure_glass = any_glass && !has_explicit_canvas && no_bg_layers && palette.is_empty();

    if pure_glass {
        palette = PaletteSpec::default();
    } else if visual_window.is_none() && no_bg_layers {
        effective_dark = infer_chrome_dark(&palette, &regions, effective_dark);
    }

    let background = build_background_spec(
        raw_window.or(visual_window).unwrap_or(base_palette.window),
        bg_layers,
        pure_glass,
    );
    let (player_bar, sidebar, sidebar_flush_left) = extract_layout(pass, &vars);
    let corners = extract_corners(pass, &vars, light);
    let border = extract_border(pass, &vars, light, &mut palette);
    let scrollbar = extract_scrollbar(pass, &vars, light);
    let (font, font_family) = extract_font(pass, &vars);
    let (override_now_playing_bg, now_playing_bg) = extract_now_playing_bg(pass, &vars, light);

    if !pure_glass {
        enforce_contrast(&mut palette, effective_canvas, &mut warnings);
    }

    let variant = ThemeVariant {
        palette,
        background,
        regions,
        player_bar,
        sidebar,
        sidebar_flush_left,
        corners,
        border,
        scrollbar,
        font,
        font_family,
        override_now_playing_bg,
        now_playing_bg,
    };
    let meta = PassMeta {
        styled: pass.styled,
        effective_dark,
        pure_glass,
        scheme_sensitive: pass.has_color_scheme_media
            || pass.has_light_dark
            || (visual_window.is_none() && no_bg_layers && palette.is_empty()),
    };
    (variant, meta, warnings)
}

fn build_vars(pass: &ParsedPass, base_palette: &Palette) -> BTreeMap<String, String> {
    let mut vars = plugin_dom::wave_tokens(base_palette);
    for (k, v) in [
        ("--miniPlayerHeight", "96px"),
        ("--sidebarWidth", "240px"),
        ("--headerHeight", "64px"),
        ("--playQueueWidth", "340px"),
        ("--os-title-bar-height", "32px"),
    ] {
        vars.entry(k.into()).or_insert_with(|| v.into());
    }
    // Register `@property` defaults; if a percentage/number starts at 0 and
    // animates in `@keyframes` (e.g. starfield opacities), pick a visible static
    // midpoint so the native canvas retains the layer.
    for (name, def) in &pass.properties {
        vars.insert(format!("@property {name}"), def.initial_value.clone());
        let mut effective = def.initial_value.clone();
        if is_zero_numeric(&def.initial_value)
            && let Some(&(lo, hi, is_pct)) = pass.animated_vars.get(name)
            && hi > 0.0
        {
            let mid = ((lo + hi) * 0.5).max(hi * 0.6);
            effective = if is_pct {
                format!("{mid:.1}%")
            } else {
                format!("{mid:.3}")
            };
        }
        vars.entry(name.clone()).or_insert(effective);
    }
    if let Some(root) = pass.get(Target::Root, Pseudo::Base) {
        for (k, v) in root.vars() {
            let (clean, _) = split_important(v);
            vars.insert(k.clone(), clean.to_string());
        }
    }
    vars
}

fn is_zero_numeric(v: &str) -> bool {
    let s = v.trim();
    let num = s.strip_suffix('%').unwrap_or(s).trim();
    num.parse::<f32>()
        .is_ok_and(|n| n.is_finite() && n.abs() <= 1e-4)
}

/// Resolves chained `var(--x, fallback)` and CSS Color 5 `light-dark(l, d)`.
pub(super) fn resolve_expr(raw: &str, vars: &BTreeMap<String, String>, light: bool) -> String {
    let (clean, _) = split_important(raw);
    let mut cur = clean.to_string();
    for _ in 0..6 {
        let next = css::resolve_vars_cow(&cur, vars);
        if next.as_ref() == cur {
            break;
        }
        cur = next.into_owned();
    }
    cur = expand_light_dark(&cur, light);
    for _ in 0..4 {
        if !cur.contains("var(") {
            break;
        }
        let next = css::resolve_vars_cow(&cur, vars);
        if next.as_ref() == cur {
            break;
        }
        cur = next.into_owned();
    }
    split_important(&cur).0.to_string()
}

pub(super) fn resolve_color(
    raw: &str,
    vars: &BTreeMap<String, String>,
    light: bool,
) -> Option<Color32> {
    css::color(&resolve_expr(raw, vars, light))
}

fn root_var_color(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
    names: &[&str],
) -> Option<Color32> {
    let root = pass.get(Target::Root, Pseudo::Base)?;
    for &name in names {
        if let Some(raw) = root.get(name)
            && let Some(c) = resolve_color(raw, vars, light)
            && c.a() > 0
        {
            return Some(c);
        }
    }
    None
}

pub(super) fn target_prop<'a>(pass: &'a ParsedPass, target: Target, prop: &str) -> Option<&'a str> {
    let find = |t: Target| {
        [Pseudo::Base, Pseudo::Before, Pseudo::After]
            .into_iter()
            .find_map(|p| pass.get(t, p).and_then(|c| c.get(prop)))
    };
    find(target).or_else(|| {
        if target == Target::Sidebar {
            find(Target::SidebarInner)
        } else {
            None
        }
    })
}

pub(super) fn target_bg(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
    target: Target,
) -> Option<Color32> {
    let allow_grad_tint = !matches!(target, Target::Root | Target::Container | Target::Main);
    let has_active_bf = |casc: &super::targets::Cascade| {
        casc.get("backdrop-filter")
            .or_else(|| casc.get("-webkit-backdrop-filter"))
            .is_some_and(|raw| {
                let low = resolve_expr(raw, vars, light).to_ascii_lowercase();
                !matches!(low.as_str(), "" | "none" | "unset" | "initial")
            })
    };
    let lookup = |t: Target| {
        // When `::before` declares frosted glass (`backdrop-filter`) with a
        // translucent fill (e.g. `contextMenu::before`), prefer it over an
        // opaque submenu fallback on `Pseudo::Base`.
        if allow_grad_tint
            && let Some(before) = pass.get(t, Pseudo::Before)
            && has_active_bf(before)
            && let Some(raw) = before.get("background-color")
            && let Some(c) = resolve_color(raw, vars, light)
            && c.a() > 0
            && c.a() < 245
        {
            return Some(c);
        }
        let mut saw_transparent = false;
        let mut weak_fill: Option<Color32> = None;
        for pseudo in [Pseudo::Base, Pseudo::Before, Pseudo::After] {
            let Some(casc) = pass.get(t, pseudo) else {
                continue;
            };
            let mut bg_here: Option<Color32> = None;
            if let Some(raw) = casc.get("background-color")
                && let Some(c) = resolve_color(raw, vars, light)
            {
                if c.a() >= 120 {
                    return Some(c);
                } else if c.a() > 0 {
                    bg_here = Some(c);
                    weak_fill = weak_fill.or(Some(c));
                } else {
                    saw_transparent = true;
                }
            }
            if allow_grad_tint
                && let Some(grad_c) = region_gradient_tint(casc, vars, light)
                && grad_c.a() > bg_here.map_or(0, |b| b.a())
            {
                return Some(grad_c);
            }
            if let Some(c) = bg_here {
                return Some(c);
            }
        }
        weak_fill.or_else(|| saw_transparent.then_some(Color32::TRANSPARENT))
    };
    match lookup(target) {
        Some(c) if c.a() > 0 => Some(c),
        other if target == Target::Sidebar => {
            lookup(Target::SidebarInner).filter(|c| c.a() > 0).or(other)
        }
        other => other,
    }
}

fn explicit_window_color(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
) -> Option<Color32> {
    let token = root_var_color(
        pass,
        vars,
        light,
        &[
            "--wave-color-solid-base-fill",
            "--wave-color-solid-base-background",
            "--wave-color-solid-base-base",
            "--wave-color-background",
            "--wave-color-solid-base-darkest",
            "--market-core-fill-black-color",
            "--market-core-fill-dark-color",
        ],
    )
    .map(opaque);
    let opaque_host = [Target::Container, Target::Main, Target::Root]
        .into_iter()
        .find_map(|t| target_bg(pass, vars, light, t).filter(|c| c.a() >= 240))
        .map(opaque);
    let translucent_host = [Target::Container, Target::Main, Target::Root]
        .into_iter()
        .find_map(|t| target_bg(pass, vars, light, t).filter(|c| c.a() >= 128))
        .map(opaque);
    opaque_host.or(token).or(translucent_host)
}

#[allow(clippy::too_many_arguments)]
fn extract_palette(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
    base: &Palette,
    raw_window: Option<Color32>,
    effective_canvas: Color32,
    effective_dark: bool,
    regions: &RegionsSpec,
    main_has_bg_image: bool,
) -> PaletteSpec {
    let mut spec = PaletteSpec::default();
    let var = |names: &[&str]| root_var_color(pass, vars, light, names);
    let win = raw_window.unwrap_or(effective_canvas);

    if let Some(w) = raw_window {
        spec.window = Some(w);
    } else if effective_canvas != base.window {
        spec.window = Some(effective_canvas);
    }

    let surf_mode = |lvl: &str| {
        let generic = format!("--market-core-surface-{lvl}-color");
        let mode_specific = if effective_dark {
            format!("--market-core-surface-{lvl}-dark-mode-color")
        } else {
            format!("--market-core-surface-{lvl}-light-mode-color")
        };
        var(&[generic.as_str(), mode_specific.as_str()])
    };

    spec.panel = surf_mode("10")
        .or_else(|| {
            var(&[
                "--wave-color-solid-base-bright",
                "--wave-color-solid-surface-elevated-1",
            ])
        })
        .or_else(|| {
            effective_dark
                .then(|| var(&["--market-core-fill-dark-color"]))
                .flatten()
        })
        .map(|c| opaque_over(c, win));
    spec.surface = surf_mode("20")
        .or_else(|| {
            var(&[
                "--wave-color-solid-base-brighter",
                "--wave-color-solid-base-brighter-fill",
                "--wave-color-solid-surface-elevated-2",
            ])
        })
        .map(|c| opaque_over(c, win));
    spec.surface_hover = var(&[
        "--wave-color-background-hover",
        "--wave-color-solid-base-brightest",
        "--wave-color-solid-surface-elevated-3",
    ])
    .map(|c| opaque_over(c, win));
    spec.surface_active = var(&["--wave-color-background-active"]).map(|c| opaque_over(c, win));

    // Translucent glass fills live in `RegionsSpec`, not opaque palette slots,
    // so pure-glass themes (e.g. 25% shortcut tiles) keep stock/plugin palettes.
    let solid_region_bg = |t: Target, _blur_px: f32| {
        target_bg(pass, vars, light, t)
            .filter(|c| c.a() >= 180)
            .map(|c| opaque_over(c, win))
    };
    spec.sidebar = solid_region_bg(Target::Sidebar, regions.sidebar.blur_px);
    spec.main = if main_has_bg_image {
        None
    } else {
        target_bg(pass, vars, light, Target::Main)
            .filter(|c| c.a() >= 240)
            .map(|c| opaque_over(c, win))
    };
    spec.player_bar = solid_region_bg(Target::Footer, regions.player_bar.blur_px);
    spec.card = solid_region_bg(Target::Cards, regions.cards.blur_px).or(spec.surface);
    let menu_overlay = target_bg(pass, vars, light, Target::Menu)
        .filter(|c| c.a() >= 180)
        .map(|c| opaque_over(c, win))
        .filter(|c| (relative_luminance(*c) < 0.25) == effective_dark);
    spec.overlay = menu_overlay
        .or_else(|| surf_mode("30").map(|c| opaque_over(c, win)))
        .or_else(|| {
            var(&[
                "--wave-color-background-elevated",
                "--wave-color-solid-surface-elevated-3",
            ])
            .map(|c| opaque_over(c, win))
        });
    spec.hairline = var(&[
        "--wave-color-border",
        "--market-core-divider-20-color",
        if effective_dark {
            "--market-core-divider-20-dark-mode-color"
        } else {
            "--market-core-divider-20-light-mode-color"
        },
    ])
    .map(|c| opaque_over(c, win));

    let target_text = |t: Target| {
        pass.get(t, Pseudo::Base)
            .and_then(|c| c.get("color"))
            .and_then(|v| resolve_color(v, vars, light))
            .filter(|c| c.a() > 0)
    };
    let important_root_text = pass
        .get(Target::Root, Pseudo::Base)
        .and_then(|c| c.get_important("color"))
        .and_then(|v| resolve_color(v, vars, light))
        .filter(|c| c.a() >= 240);
    let wave_text = var(&[
        "--wave-color-text-main",
        "--wave-color-text",
        "--wave-color-opacity-text-primary",
        "--wave-color-solid-contrast-fill",
        "--market-core-text-10-color",
    ]);
    spec.text = target_text(Target::Text)
        .or_else(|| match (wave_text, important_root_text) {
            (Some(wt), Some(rt)) if wt.a() < 240 => Some(rt),
            (Some(wt), _) => Some(wt),
            (None, Some(rt)) => Some(rt),
            (None, None) => None,
        })
        .or_else(|| target_text(Target::Root))
        .or_else(|| target_text(Target::Main))
        .map(|c| opaque_over(c, win));
    let raw_secondary = target_text(Target::Secondary)
        .or_else(|| {
            var(&[
                "--wave-color-text-secondary",
                "--wave-color-opacity-text-secondary",
                "--wave-color-solid-contrast-darker",
                "--market-core-text-20-color",
            ])
        })
        .map(|c| opaque_over(c, win));
    spec.secondary = match raw_secondary {
        Some(c) if contrast_ratio(c, win) < 2.5 => var(&["--wave-color-solid-contrast-dark"])
            .map(|alt| opaque_over(alt, win))
            .filter(|alt| contrast_ratio(*alt, win) >= 3.0)
            .or(Some(c)),
        other => other.or_else(|| {
            var(&["--wave-color-solid-contrast-dark"]).map(|alt| opaque_over(alt, win))
        }),
    };
    spec.dim = target_text(Target::Tertiary)
        .or_else(|| {
            var(&[
                "--wave-color-text-tertiary",
                "--wave-color-solid-contrast-darkest",
                "--market-core-text-30-color",
            ])
        })
        .map(|c| opaque_over(c, win));

    spec.accent = extract_accent(pass, vars, light, win);
    spec.playing_lossless = var(&["--market-core-teal-text-color"])
        .map(opaque)
        .or(spec.accent);
    spec.playing_max = var(&[
        "--wave-color-solid-rainbow-yellow-fill",
        "--market-core-yellow-text-color",
    ])
    .map(opaque);
    spec.danger = var(&[
        "--wave-color-text-danger",
        "--wave-color-solid-rainbow-red-fill",
        "--wave-color-solid-rainbow-red-darker",
    ])
    .or_else(|| var(&["--wave-color-solid-warning-fill"]).filter(|c| color_chroma(*c) >= 24))
    .map(opaque);
    spec
}

fn parse_rgb_triplet(raw: &str) -> Option<Color32> {
    let trimmed = split_important(raw).0.trim();
    let mut parts = trimmed.split(',');
    let r = parts.next()?.trim().parse::<f32>().ok()?;
    let g = parts.next()?.trim().parse::<f32>().ok()?;
    let b = parts.next()?.trim().parse::<f32>().ok()?;
    if parts.next().is_some()
        || !r.is_finite()
        || !g.is_finite()
        || !b.is_finite()
        || !(0.0..=255.0).contains(&r)
        || !(0.0..=255.0).contains(&g)
        || !(0.0..=255.0).contains(&b)
    {
        return None;
    }
    Some(Color32::from_rgb(
        r.round() as u8,
        g.round() as u8,
        b.round() as u8,
    ))
}

fn resolve_color_or_triplet(
    raw: &str,
    vars: &BTreeMap<String, String>,
    light: bool,
) -> Option<Color32> {
    let resolved = resolve_expr(raw, vars, light);
    css::color(&resolved).or_else(|| parse_rgb_triplet(&resolved))
}

/// Extracts the primary brand accent color, prioritizing chromatic official Wave
/// tokens and rescuing chromatic progress/primary/custom tokens (including bare
/// `R, G, B` triplets) when the Wave token is missing or achromatic, while
/// skipping unreadable low-contrast yellows and error/danger/heart red vars.
fn extract_accent(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
    win: Color32,
) -> Option<Color32> {
    let wave = root_var_color(
        pass,
        vars,
        light,
        &[
            "--wave-color-solid-accent-fill",
            "--wave-color-solid-accent-base",
            "--wave-color-accent",
            "--wave-color-text-link",
        ],
    )
    .map(opaque);
    if let Some(c) = wave
        && color_chroma(c) >= 12
    {
        return Some(c);
    }

    let mut fallback_chromatic: Option<Color32> = None;
    let mut consider = |c: Color32, min_chroma: u8| -> Option<Color32> {
        let c = opaque(c);
        if color_chroma(c) < min_chroma {
            return None;
        }
        if contrast_ratio(c, win) >= 2.2 {
            return Some(c);
        }
        if fallback_chromatic.is_none_or(|prev| contrast_ratio(c, win) > contrast_ratio(prev, win))
        {
            fallback_chromatic = Some(c);
        }
        None
    };

    if let Some(pf) = target_accent(pass, vars, light, Target::ProgressFill)
        && let Some(good) = consider(pf, 24)
    {
        return Some(good);
    }
    if let Some(pb) = target_accent(pass, vars, light, Target::PrimaryButton)
        && let Some(good) = consider(pb, 24)
    {
        return Some(good);
    }

    let mut achromatic_bright_accent: Option<Color32> = None;
    if let Some(root) = pass.get(Target::Root, Pseudo::Base) {
        const DENY: &[&str] = &[
            "error",
            "danger",
            "warn",
            "red",
            "heart",
            "explicit",
            "destruct",
            "alert",
            "delete",
            "remove",
            "badge",
            "notif",
            "inactive",
            "bg",
            "background",
            "surface",
            "shadow",
            "muted",
        ];
        const ALLOW: &[&str] = &[
            "accent",
            "brand",
            "primary",
            "theme-color",
            "highlight",
            "vibrant",
            "currently-playing",
            "selected-text",
            "header-text",
            "vib1",
            "vib2",
            "f00tbar",
            "but1",
            "but2",
        ];
        for (k, v) in root.vars() {
            let kl = k.to_ascii_lowercase();
            if kl.starts_with("--wave-") || kl.starts_with("--market-") {
                continue;
            }
            if DENY.iter().any(|d| kl.contains(d)) {
                continue;
            }
            if ALLOW.iter().any(|a| kl.contains(a))
                && let Some(c) = resolve_color_or_triplet(v, vars, light)
                && c.a() >= 180
            {
                let oc = opaque(c);
                if let Some(good) = consider(oc, 24) {
                    return Some(good);
                }
                if kl.contains("accent")
                    && contrast_ratio(oc, win) >= 7.0
                    && wave.is_none_or(|w| contrast_ratio(oc, win) > contrast_ratio(w, win) + 2.0)
                    && achromatic_bright_accent.is_none()
                {
                    achromatic_bright_accent = Some(oc);
                }
            }
        }
    }

    if let Some(bright) =
        root_var_color(pass, vars, light, &["--wave-color-solid-accent-bright"]).map(opaque)
    {
        if let Some(good) = consider(bright, 16) {
            return Some(good);
        }
        if contrast_ratio(bright, win) >= 7.0
            && wave.is_none_or(|w| contrast_ratio(bright, win) > contrast_ratio(w, win) + 2.0)
            && achromatic_bright_accent.is_none()
        {
            achromatic_bright_accent = Some(bright);
        }
    }

    fallback_chromatic.or(achromatic_bright_accent).or(wave)
}

fn target_accent(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
    target: Target,
) -> Option<Color32> {
    if let Some(bg) = target_bg(pass, vars, light, target)
        && bg.a() >= 120
    {
        return Some(opaque(bg));
    }
    pass.get(target, Pseudo::Base)
        .and_then(|c| c.get("color"))
        .and_then(|v| resolve_color(v, vars, light))
        .filter(|c| c.a() >= 120)
        .map(opaque)
}

fn enforce_contrast(spec: &mut PaletteSpec, effective_canvas: Color32, warnings: &mut Vec<String>) {
    let win = spec.window.unwrap_or(effective_canvas);
    let surfaces = [
        win,
        spec.main.unwrap_or(win),
        spec.sidebar.unwrap_or(win),
        spec.player_bar.unwrap_or(win),
        spec.card.unwrap_or(win),
        spec.overlay.unwrap_or(win),
    ];
    let is_dark = relative_luminance(win) < 0.22;
    let fallback_palette = if is_dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let current_text = spec.text.unwrap_or(fallback_palette.text);
    let worst = surfaces
        .iter()
        .map(|&bg| contrast_ratio(current_text, bg))
        .fold(f32::INFINITY, f32::min);
    if worst < 4.5 {
        let mut best = ensure_contrast(current_text, win, 4.5);
        for &bg in &surfaces {
            if contrast_ratio(best, bg) < 4.5 {
                let white = Color32::WHITE;
                let black = Color32::from_rgb(0x0A, 0x0A, 0x0B);
                let wc = surfaces
                    .iter()
                    .map(|&s| contrast_ratio(white, s))
                    .fold(f32::INFINITY, f32::min);
                let bc = surfaces
                    .iter()
                    .map(|&s| contrast_ratio(black, s))
                    .fold(f32::INFINITY, f32::min);
                best = if wc >= bc { white } else { black };
                break;
            }
        }
        spec.text = Some(best);
        warnings.push("Adjusted primary text contrast to maintain >= 4.5:1 readability".into());
    }
    if let Some(sec) = spec.secondary
        && contrast_ratio(sec, win) < 3.0
    {
        spec.secondary = Some(ensure_contrast(sec, win, 3.0));
        warnings.push("Adjusted secondary text contrast to >= 3.0:1".into());
    }
    if let Some(acc) = spec.accent
        && contrast_ratio(acc, win) < 3.0
    {
        let fixed = ensure_contrast(acc, win, 3.0);
        spec.accent = Some(if contrast_ratio(fixed, win) >= 3.0 {
            fixed
        } else {
            fallback_palette.accent
        });
        warnings.push("Adjusted accent contrast to >= 3.0:1".into());
    }
}
