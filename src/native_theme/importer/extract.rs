//! Semantic `ThemeVariant` extractor: variable resolution, `light-dark()`,
//! palette synthesis, and WCAG contrast safety net (Stages 3 & 4).

use std::cell::Cell;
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
use super::boxes::boxes;
use super::chrome::{
    extract_border, extract_corners, extract_layout, extract_regions, extract_scrollbar, glass_of,
    infer_chrome_dark, keep_tidals_colours,
};
use super::header::header_art;
use super::looks::{Ink, Looks, Matched, Say};
use super::page::View;
use super::parse::{expand_light_dark, split_important};
use super::parts::{self, Canvas};
use super::selector::State;
use super::targets::{ParsedPass, Pseudo, Target};
use super::typeface::{self, AppFont};
use super::{color_chroma, opaque, opaque_over};

/// The longest variable a colour, length or gradient is read from.
const MAX_SHORT_VALUE: usize = 16 * 1024;
/// Maximum output length for background-image expressions (accommodating a
/// 2 MiB embedded wallpaper data URI or multi-layer gradient).
const MAX_IMAGE_EXPR: usize = 4 << 20;
/// Shared per-pass byte budget for `resolve_expr` / `resolve_image_expr`,
/// preventing repeated `var()` amplification across lookups.
const MAX_EXPR_BUDGET: usize = 32 << 20;
/// Plain literals up to this length are always returned even if the variable
/// expansion budget is exhausted.
const PLAIN_EXEMPT: usize = 128;
const MAX_VAR_DEPTH: usize = 16;
const MAX_VARS_PER_PASS: usize = 128;

/// Root custom properties for one extraction pass, paired with a shared byte
/// budget for `var()` expansion.
pub(super) struct Vars {
    map: BTreeMap<String, String>,
    has_props: bool,
    text_left: Cell<usize>,
}

impl Vars {
    pub(super) fn new(map: BTreeMap<String, String>) -> Self {
        let has_props = map.keys().any(|k| k.starts_with("@property "));
        Self {
            map,
            has_props,
            text_left: Cell::new(MAX_EXPR_BUDGET),
        }
    }

    pub(super) fn as_map(&self) -> &BTreeMap<String, String> {
        &self.map
    }

    fn retain_short(&mut self) {
        self.map.retain(|_, v| v.len() <= MAX_SHORT_VALUE);
        self.has_props = self.map.keys().any(|k| k.starts_with("@property "));
    }

    fn afford(&self, n: usize) -> bool {
        let left = self.text_left.get().checked_sub(n);
        self.text_left.set(left.unwrap_or(self.text_left.get()));
        left.is_some()
    }
}

#[derive(Clone, Debug)]
pub(super) struct PassMeta {
    pub styled: bool,
    pub effective_dark: bool,
    pub pure_glass: bool,
    pub scheme_sensitive: bool,
    /// Parts of the page have fonts of their own.
    pub part_fonts: bool,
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
    let tokens = build_tokens(pass, &base_palette);
    let looks = Looks::new(&pass.matched, &tokens, &pass.properties, light);
    let untouched = Matched::default();
    let tidal = Looks::new(&untouched, &tokens, &pass.properties, light);
    let by_mode = pass.matched.by_mode;
    let mut weighed = parts::weighed(pass, &looks);
    let pass = &weighed;
    let mut vars = build_vars(pass, tokens.clone());
    let mut warnings = Vec::new();

    let mut canvas = parts::canvas(
        &looks,
        View::Browse,
        &looks.chain(View::Browse, "page"),
        base_palette.window,
        &mut warnings,
    );
    // Rules for a page TIDAL no longer has still say what the theme wants.
    let guessed = !canvas.explicit;
    if guessed {
        (canvas.base, canvas.layers, canvas.explicit, canvas.on_main) =
            extract_background_layers(pass, &vars, light, &mut warnings);
    }
    let (override_now_playing_bg, now_playing_bg) =
        extract_now_playing_bg(pass, &looks, &vars, light);
    // Only a picture needs a long value; what is read from here on would copy
    // it again and again.
    vars.retain_short();
    let Canvas {
        base: bg_base_fill,
        layers: bg_layers,
        explicit: has_explicit_canvas,
        on_main: main_has_bg_image,
    } = canvas;
    let raw_window = (if guessed { None } else { bg_base_fill })
        .or_else(|| explicit_window_color(pass, &vars, light))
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
    let canvas_lum = relative_luminance(effective_canvas);
    // TIDAL writes in white, so a page of a middling grey is a dark theme's
    // unless the theme makes the words darker than it.
    let mut effective_dark = canvas_lum < 0.22
        || (canvas_lum < 0.4
            && parts::text_ink(&looks).is_none_or(|t| relative_luminance(t) > canvas_lum));

    let no_bg_layers = bg_layers.is_empty();
    let bare = light && visual_window.is_none() && no_bg_layers;
    weighed.surfaces = parts::surfaces(&looks, &tidal, bare);
    let pass = &weighed;
    let mut regions = extract_regions(pass, &vars, light);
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
        &looks,
    );

    let any_glass = regions.sidebar.blur_px > 0.0
        || regions.player_bar.blur_px > 0.0
        || regions.topbar.blur_px > 0.0
        || regions.titlebar.blur_px > 0.0
        || regions.queue.blur_px > 0.0
        || regions.cards.blur_px > 0.0
        || regions.menu.blur_px > 0.0;
    // Off-white words alone do not make a glass overlay a theme of its own.
    let bare = PaletteSpec {
        text: palette.text.filter(|_| has_text_token(pass, &vars, light)),
        secondary: palette
            .secondary
            .filter(|_| has_text_token(pass, &vars, light)),
        surface_hover: None,
        surface_active: None,
        ..palette
    };
    let pure_glass = any_glass && !has_explicit_canvas && no_bg_layers && bare.is_empty();

    if pure_glass {
        palette = PaletteSpec::default();
    } else if visual_window.is_none() && no_bg_layers {
        effective_dark = infer_chrome_dark(&palette, &regions, effective_dark);
    }

    // What the theme leaves alone keeps TIDAL's dark colours, a menu and a play
    // queue it never names included. On a light page they follow the theme,
    // whose words are dark.
    if effective_dark {
        keep_tidals_colours(&mut regions, &pass.surfaces);
    }
    if effective_dark && !pure_glass && !palette.is_empty() {
        for (target, region, tinted) in [
            (Target::Menu, &mut regions.menu, palette.overlay),
            (Target::Queue, &mut regions.queue, palette.panel),
        ] {
            if tinted.is_none()
                && region.fill.is_none()
                && !pass.surfaces.contains_key(&target)
                && let Some(s) = parts::stock_surface(&looks, target)
            {
                *region = glass_of(&s, target);
            }
        }
    }

    // So do dialogs. On a light page they go with the menus.
    let greys =
        effective_dark && !pure_glass && (regions.menu.fill.is_some() || palette.overlay.is_some());
    regions.dialog = looks
        .surface(View::Browse, &["confirm-modal"], State::Rest)
        .or_else(|| greys.then(|| parts::stock_dialog(&looks)))
        .map(|s| glass_of(&s, Target::Menu))
        .filter(|d| *d != regions.menu && (d.blur_px > 0.0 || d.fill.is_some_and(|c| c.a() > 24)));

    let background = build_background_spec(
        raw_window.or(visual_window).unwrap_or(base_palette.window),
        bg_layers,
        pure_glass,
    );
    let (player_bar, sidebar, sidebar_flush_left) = extract_layout(pass, &vars);
    let corners = extract_corners(pass, &vars, light);
    let border = extract_border(pass, &vars, light, &mut palette);
    let scrollbar = extract_scrollbar(pass, &vars, light);
    let AppFont {
        style: font,
        family: font_family,
        web_fonts,
        takes,
    } = typeface::app_font(&looks, &pass.font_faces);
    let part_fonts = typeface::others_used(&pass.font_faces, &takes, &pass.used_fonts);
    let titles = parts::titles(&looks, palette.text.unwrap_or(base_palette.text));
    let radii = parts::radii(&looks, corners);
    let edges = parts::edges(&looks, border, palette.hairline);
    let boxes = boxes(&looks, border, palette.hairline, corners, radii.as_ref());
    let (button, progress) = if pure_glass {
        (None, None)
    } else {
        (parts::play_button(&looks), parts::progress_fill(&looks))
    };

    if !pure_glass {
        enforce_contrast(&mut palette, effective_canvas, &mut warnings);
    }
    // Dialogs and suggestions share the menu's look, and TIDAL's are solid. A
    // menu that shows the page and does not blur it hands them the colour seen
    // there, or their words would lie on the page's.
    let menu = &mut regions.menu;
    if menu.opacity < 1.0 && (menu.blur_px, menu.saturate, menu.brightness) == (0.0, 1.0, 1.0) {
        let page = palette.window.unwrap_or(base_palette.window);
        let seen = Ink::new(menu.fill.unwrap_or(page)).fade(menu.opacity);
        (menu.fill, menu.opacity) = (Some(seen.over(Ink::new(page)).color()), 1.0);
    }
    let tidals = if effective_dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let text = palette.text.unwrap_or(tidals.text);
    let accent = palette.accent.or(palette.playing_lossless);
    let words = parts::words(
        &looks,
        text,
        palette.secondary.unwrap_or(tidals.secondary),
        accent.unwrap_or(tidals.accent),
    );
    let of_text = [
        button.is_some(),
        progress.is_some(),
        !titles.is_unset(),
        !words.is_unset(),
    ];
    let read_text = of_text.contains(&true).then_some(text);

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
        web_fonts,
        header_art: header_art(&looks),
        override_now_playing_bg,
        now_playing_bg,
        radii,
        edges,
        button,
        progress,
        progress_tint: parts::progress_tint(&looks),
        titles,
        boxes,
        words,
        read_text,
    };
    let meta = PassMeta {
        styled: pass.styled,
        effective_dark,
        pure_glass,
        scheme_sensitive: pass.has_color_scheme_media
            || pass.has_light_dark
            || by_mode
            || (visual_window.is_none() && no_bg_layers && palette.is_empty()),
        part_fonts,
    };
    (variant, meta, warnings)
}

/// The custom properties the page has before the theme's rules.
fn build_tokens(pass: &ParsedPass, base_palette: &Palette) -> BTreeMap<String, String> {
    let mut vars = plugin_dom::wave_tokens(base_palette);
    // TIDAL sets it on the box round its open queue.
    vars.insert("--playQueueWidth".into(), "340px".into());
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
    vars
}

/// `vars` with the custom properties the theme gives the page's root.
fn build_vars(pass: &ParsedPass, mut vars: BTreeMap<String, String>) -> Vars {
    if let Some(root) = pass.get(Target::Root, Pseudo::Base) {
        for (k, v) in root.vars() {
            let (clean, _) = split_important(v);
            vars.insert(k.clone(), clean.to_string());
        }
    }
    Vars::new(vars)
}

fn is_zero_numeric(v: &str) -> bool {
    let s = v.trim();
    let num = s.strip_suffix('%').unwrap_or(s).trim();
    num.parse::<f32>()
        .is_ok_and(|n| n.is_finite() && n.abs() <= 1e-4)
}

fn split_first_top_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => return (&s[..i], Some(&s[i + 1..])),
            _ => {}
        }
    }
    (s, None)
}

fn resolve_vars_bounded(value: &str, vars: &Vars, max_len: usize) -> Option<String> {
    if !value.contains("var(") {
        if value.len() > max_len || (value.len() > PLAIN_EXEMPT && !vars.afford(value.len())) {
            return None;
        }
        return Some(value.to_string());
    }
    if css::too_deep(value) {
        return None;
    }
    struct Fill<'a> {
        vars: &'a Vars,
        max_len: usize,
        left: usize,
        out: String,
        overflowed: bool,
    }
    impl Fill<'_> {
        fn push_chunk(&mut self, s: &str) -> bool {
            let next_len = self.out.len().saturating_add(s.len());
            if next_len > self.max_len || !self.vars.afford(s.len()) {
                self.overflowed = true;
                return false;
            }
            self.out.push_str(s);
            true
        }

        fn push(&mut self, value: &str, depth: usize) {
            let mut rest = value;
            while let Some(start) = rest.find("var(") {
                if self.overflowed || depth == MAX_VAR_DEPTH || self.left == 0 {
                    break;
                }
                let Some(end) = css::matching_paren(rest, start + 3) else {
                    break;
                };
                self.left -= 1;
                if !self.push_chunk(&rest[..start]) {
                    return;
                }
                let (name, fallback) = split_first_top_comma(&rest[start + 4..end]);
                let name = name.trim();
                let own = self.vars.map.get(name).or_else(|| {
                    self.vars
                        .has_props
                        .then(|| self.vars.map.get(&format!("@property {name}")))
                        .flatten()
                });
                match own {
                    Some(v) => self.push(v, depth + 1),
                    None => self.push(fallback.unwrap_or_default().trim(), depth + 1),
                }
                if self.overflowed {
                    return;
                }
                rest = &rest[end + 1..];
            }
            if !self.overflowed {
                self.push_chunk(rest);
            }
        }
    }
    let mut fill = Fill {
        vars,
        max_len,
        left: MAX_VARS_PER_PASS,
        out: String::with_capacity(value.len().min(max_len)),
        overflowed: false,
    };
    fill.push(value, 0);
    (!fill.overflowed).then_some(fill.out)
}

fn resolve_expr_capped(raw: &str, vars: &Vars, light: bool, max_len: usize) -> String {
    let (clean, _) = split_important(raw);
    if clean.len() > max_len {
        return String::new();
    }
    let has_var = clean.contains("var(");
    let has_ld = clean.to_ascii_lowercase().contains("light-dark(");
    if !has_var && !has_ld {
        if clean.len() <= PLAIN_EXEMPT || vars.afford(clean.len()) {
            return clean.to_string();
        }
        return String::new();
    }
    let mut cur = clean.to_string();
    for _ in 0..6 {
        if !cur.contains("var(") {
            break;
        }
        let Some(next) = resolve_vars_bounded(&cur, vars, max_len) else {
            return String::new();
        };
        if next == cur {
            break;
        }
        cur = next;
    }
    cur = expand_light_dark(&cur, light);
    if cur.len() > max_len {
        return String::new();
    }
    for _ in 0..4 {
        if !cur.contains("var(") {
            break;
        }
        let Some(next) = resolve_vars_bounded(&cur, vars, max_len) else {
            return String::new();
        };
        if next == cur {
            break;
        }
        cur = next;
    }
    split_important(&cur).0.to_string()
}

/// Resolves chained `var(--x, fallback)` and CSS Color 5 `light-dark(l, d)`
/// for non-image properties, capped to [`MAX_SHORT_VALUE`] and the pass budget.
pub(super) fn resolve_expr(raw: &str, vars: &Vars, light: bool) -> String {
    resolve_expr_capped(raw, vars, light, MAX_SHORT_VALUE)
}

/// Like [`resolve_expr`], with room for embedded `data:image/*` wallpaper URIs
/// in `background-image` declarations.
pub(super) fn resolve_image_expr(raw: &str, vars: &Vars, light: bool) -> String {
    resolve_expr_capped(raw, vars, light, MAX_IMAGE_EXPR)
}

pub(super) fn resolve_color(raw: &str, vars: &Vars, light: bool) -> Option<Color32> {
    css::color(&resolve_expr(raw, vars, light))
}

fn root_var_color(pass: &ParsedPass, vars: &Vars, light: bool, names: &[&str]) -> Option<Color32> {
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
    vars: &Vars,
    light: bool,
    target: Target,
) -> Option<Color32> {
    if let Some(s) = pass.surfaces.get(&target) {
        return (s.say != Say::Nothing).then_some(s.fill);
    }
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

/// Whether the theme sets one of the tokens TIDAL's words read.
fn has_text_token(pass: &ParsedPass, vars: &Vars, light: bool) -> bool {
    const TOKENS: &[&str] = &[
        "--wave-color-text-main",
        "--wave-color-text",
        "--wave-color-text-secondary",
        "--wave-color-solid-contrast-fill",
        "--wave-color-solid-contrast-dark",
        "--wave-color-solid-contrast-darker",
        "--market-core-text-10-color",
        "--market-core-text-20-color",
    ];
    root_var_color(pass, vars, light, TOKENS).is_some()
}

fn explicit_window_color(pass: &ParsedPass, vars: &Vars, light: bool) -> Option<Color32> {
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
    vars: &Vars,
    light: bool,
    base: &Palette,
    raw_window: Option<Color32>,
    effective_canvas: Color32,
    effective_dark: bool,
    regions: &RegionsSpec,
    main_has_bg_image: bool,
    looks: &Looks,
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
    spec.surface_hover = parts::row_fill(looks, State::Hover, win).or(spec.surface_hover);
    spec.surface_active = parts::row_fill(looks, State::Active, win)
        .filter(|c| Some(*c) != spec.surface_hover)
        .or(spec.surface_active);

    // Translucent glass fills live in `RegionsSpec`, not opaque palette slots,
    // so pure-glass themes (e.g. 25% shortcut tiles) keep stock/plugin palettes.
    let solid_region_bg = |t: Target, blur_px: f32| {
        target_bg(pass, vars, light, t)
            .filter(|c| {
                c.a()
                    >= if t == Target::Footer && blur_px > 0.0 {
                        240
                    } else {
                        180
                    }
            })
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
    spec.text = parts::text_ink(looks)
        .or_else(|| target_text(Target::Text))
        .or_else(|| match (wave_text, important_root_text) {
            (Some(wt), Some(rt)) if wt.a() < 240 => Some(rt),
            (Some(wt), _) => Some(wt),
            (None, Some(rt)) => Some(rt),
            (None, None) => None,
        })
        .or_else(|| target_text(Target::Root))
        .or_else(|| target_text(Target::Main))
        .map(|c| opaque_over(c, win));
    let raw_secondary = parts::secondary_ink(looks)
        .or_else(|| target_text(Target::Secondary))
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

fn resolve_color_or_triplet(raw: &str, vars: &Vars, light: bool) -> Option<Color32> {
    let resolved = resolve_expr(raw, vars, light);
    css::color(&resolved).or_else(|| parse_rgb_triplet(&resolved))
}

/// Extracts the primary brand accent color, prioritizing chromatic official Wave
/// tokens and rescuing chromatic progress/primary/custom tokens (including bare
/// `R, G, B` triplets) when the Wave token is missing or achromatic, while
/// skipping unreadable low-contrast yellows and error/danger/heart red vars.
fn extract_accent(pass: &ParsedPass, vars: &Vars, light: bool, win: Color32) -> Option<Color32> {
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
        /// How many variables with a fitting name are looked at.
        const MAX_NAMES: usize = 256;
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
        let mut names = 0;
        for (k, v) in root.vars() {
            let kl = k.to_ascii_lowercase();
            if kl.starts_with("--wave-") || kl.starts_with("--market-") {
                continue;
            }
            if DENY.iter().any(|d| kl.contains(d)) {
                continue;
            }
            if !ALLOW.iter().any(|a| kl.contains(a)) {
                continue;
            }
            names += 1;
            if names > MAX_NAMES {
                break;
            }
            if let Some(c) = resolve_color_or_triplet(v, vars, light)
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

fn target_accent(pass: &ParsedPass, vars: &Vars, light: bool, target: Target) -> Option<Color32> {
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
    // The words on the other regions are picked for each.
    let surfaces = [win, spec.main.unwrap_or(win), spec.card.unwrap_or(win)];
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
