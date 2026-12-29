//! Chrome extraction: frosted-glass regions, bounded floating layout, corners,
//! borders, scrollbars, and typography for the Native Theme Importer.

use std::collections::BTreeMap;

use egui::{Color32, CornerRadius};

use crate::luna::dom::Style;
use crate::ui::backdrop::Backdrop;
use crate::ui::plugin_slots::css;
use crate::ui::theme_layout;

use super::super::resolve::relative_luminance;
use super::super::schema::{
    BorderStyle, CornerStyle, FontStyle, MAX_BAR_MARGIN_BOTTOM, MAX_BAR_MARGIN_X, MAX_BLUR_PX,
    MAX_BORDER_WIDTH, MAX_FLOAT_RADIUS, MAX_SIDEBAR_MARGIN, PaletteSpec, PlayerBarStyle,
    RegionGlassSpec, RegionsSpec, ScrollbarSpec, SidebarStyle, find_local_font_file,
    sanitize_font_family,
};
use super::extract::{resolve_color, resolve_expr, target_bg, target_prop};
use super::parse::REF_VIEWPORT;
use super::targets::{Cascade, ParsedPass, Pseudo, Target};
use super::{color_chroma, opaque};

const EM: f32 = 14.0;

pub(super) fn extract_regions(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
) -> RegionsSpec {
    let primary_topbar = extract_region_glass(pass, vars, light, Target::Topbar);
    let topbar = if primary_topbar.fill.is_none()
        && primary_topbar.blur_px == 0.0
        && target_bg(pass, vars, light, Target::Topbar).is_none()
    {
        extract_region_glass(pass, vars, light, Target::TopbarFallback)
    } else {
        primary_topbar
    };
    RegionsSpec {
        sidebar: extract_region_glass(pass, vars, light, Target::Sidebar),
        player_bar: extract_region_glass(pass, vars, light, Target::Footer),
        topbar,
        titlebar: extract_region_glass(pass, vars, light, Target::Titlebar),
        queue: extract_region_glass(pass, vars, light, Target::Queue),
        cards: extract_region_glass(pass, vars, light, Target::Cards),
        menu: extract_region_glass(pass, vars, light, Target::Menu),
    }
}

fn extract_region_glass(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
    target: Target,
) -> RegionGlassSpec {
    let raw_bf = target_prop(pass, target, "backdrop-filter")
        .or_else(|| target_prop(pass, target, "-webkit-backdrop-filter"));
    let (blur_px, saturate, brightness) = match raw_bf {
        Some(raw) => {
            let resolved = resolve_expr(raw, vars, light);
            let low = resolved.to_ascii_lowercase();
            if matches!(low.as_str(), "none" | "unset" | "initial") {
                (0.0, 1.0, 1.0)
            } else {
                let blur = Backdrop::parse(&resolved)
                    .map_or(0.0, |b| b.blur)
                    .clamp(0.0, MAX_BLUR_PX);
                let sat = extract_filter_factor(&low, "saturate")
                    .unwrap_or(1.0)
                    .clamp(0.2, 2.5);
                let bri = extract_filter_factor(&low, "brightness")
                    .unwrap_or(1.0)
                    .clamp(0.3, 1.8);
                // Ignore blown-out hover/popup brightness filters on cards.
                if target == Target::Cards && bri > 1.3 {
                    (0.0, 1.0, 1.0)
                } else {
                    (blur, sat, bri)
                }
            }
        }
        None => (0.0, 1.0, 1.0),
    };
    let (fill, opacity) = match target_bg(pass, vars, light, target) {
        Some(c) if c.a() > 0 => (Some(opaque(c)), (f32::from(c.a()) / 255.0).clamp(0.0, 1.0)),
        Some(_) => (None, 0.0),
        None => (None, if blur_px > 0.0 { 0.65 } else { 1.0 }),
    };
    RegionGlassSpec {
        fill,
        opacity,
        blur_px,
        saturate,
        brightness,
    }
}

fn extract_filter_factor(lower: &str, name: &str) -> Option<f32> {
    let pos = lower.find(&format!("{name}("))?;
    let open = pos + name.len();
    let close = css::matching_paren(lower, open)?;
    let arg = lower[open + 1..close].trim();
    if let Some(pct) = arg.strip_suffix('%') {
        pct.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v / 100.0)
    } else {
        arg.parse::<f32>().ok().filter(|v| v.is_finite())
    }
}

pub(super) fn extract_layout(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
) -> (PlayerBarStyle, SidebarStyle, bool) {
    let footer = pass.host_override(Target::Footer);
    let sidebar = pass.host_override(Target::Sidebar);
    let header = pass.host_override(Target::Topbar);
    let main = pass.host_override(Target::Main);
    let resolved = theme_layout::resolve(
        footer.as_ref(),
        sidebar.as_ref(),
        header.as_ref(),
        main.as_ref(),
        vars,
        REF_VIEWPORT,
    );
    let bar_style = match resolved.player_bar {
        Some(f) if f.gaps.left > 0 || f.gaps.right > 0 || f.radius != CornerRadius::ZERO => {
            let margin_x = f32::from(f.gaps.left.max(f.gaps.right)).clamp(6.0, MAX_BAR_MARGIN_X);
            let margin_bottom = f32::from(f.gaps.bottom).clamp(6.0, MAX_BAR_MARGIN_BOTTOM);
            let raw_r = f.radius.nw.max(f.radius.ne);
            let radius = if f.radius == CornerRadius::ZERO {
                0
            } else {
                raw_r.clamp(4, MAX_FLOAT_RADIUS)
            };
            PlayerBarStyle::Floating {
                margin_x,
                margin_bottom,
                radius,
                shadow: f.shadow != egui::Shadow::NONE || radius >= 8,
            }
        }
        _ => PlayerBarStyle::Docked,
    };
    let mut sidebar_flush_left = false;
    let side_style = match resolved.sidebar {
        Some(f) if f.gaps.top > 0 || f.radius != CornerRadius::ZERO => {
            let margin = f32::from(f.gaps.top.max(f.gaps.left)).clamp(6.0, MAX_SIDEBAR_MARGIN);
            let radius = f
                .radius
                .ne
                .max(f.radius.se)
                .max(f.radius.nw)
                .clamp(4, MAX_FLOAT_RADIUS);
            sidebar_flush_left =
                f.radius.nw == 0 && f.radius.sw == 0 && (f.radius.ne > 0 || f.radius.se > 0);
            SidebarStyle::Floating {
                margin,
                radius,
                shadow: f.shadow != egui::Shadow::NONE || radius >= 8,
            }
        }
        _ => SidebarStyle::Docked,
    };
    (bar_style, side_style, sidebar_flush_left)
}

pub(super) fn extract_corners(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
) -> CornerStyle {
    let mut ui_samples: Vec<f32> = Vec::new();
    let mut shell_samples: Vec<f32> = Vec::new();
    if let Some(root) = pass.get(Target::Root, Pseudo::Base) {
        let mut saw_regular = false;
        for key in [
            "--wave-border-radius--regular",
            "--market-core-radius-200",
            "--market-core-radius-100",
            "--market-button-border-radius",
            "--border-radius",
        ] {
            if let Some(raw) = root.get(key)
                && let Some(px) =
                    css::length(&resolve_expr(raw, vars, light), EM, 0.0, REF_VIEWPORT)
                && px.is_finite()
                && (0.0..=32.0).contains(&px)
            {
                if key == "--wave-border-radius--regular" {
                    saw_regular = true;
                }
                ui_samples.push(px);
            }
        }
        if !saw_regular
            && let Some(raw) = root.get("--wave-border-radius--small")
            && let Some(px) = css::length(&resolve_expr(raw, vars, light), EM, 0.0, REF_VIEWPORT)
            && px.is_finite()
            && (0.0..=32.0).contains(&px)
        {
            ui_samples.push(px);
        }
    }
    let sample_target = |t: Target, dst: &mut Vec<f32>| {
        if let Some(raw) = target_prop(pass, t, "border-radius") {
            let res = resolve_expr(raw, vars, light);
            let low = res.trim().to_ascii_lowercase();
            if low.is_empty()
                || res.contains('%')
                || matches!(
                    low.as_str(),
                    "inherit" | "initial" | "unset" | "revert" | "revert-layer"
                )
                || !css::words_iter(&res)
                    .any(|w| css::length(w, EM, 0.0, REF_VIEWPORT).is_some_and(f32::is_finite))
            {
                return;
            }
            let cr = theme_layout::radii(Some(&res), vars, REF_VIEWPORT);
            let max_r = f32::from(cr.nw.max(cr.ne).max(cr.se).max(cr.sw));
            if max_r <= 32.0 {
                dst.push(max_r);
            }
        }
    };
    for t in [Target::Cards, Target::CardImage, Target::Menu] {
        sample_target(t, &mut ui_samples);
    }
    for t in [Target::Footer, Target::Sidebar] {
        sample_target(t, &mut shell_samples);
    }
    let samples = if !ui_samples.is_empty() {
        &mut ui_samples
    } else if !shell_samples.is_empty() {
        &mut shell_samples
    } else {
        return CornerStyle::Default;
    };
    samples.sort_by(|a, b| a.total_cmp(b));
    let median = samples[samples.len() / 2];
    if median <= 2.0 {
        CornerStyle::Sharp
    } else if median <= 8.0 {
        CornerStyle::Subtle
    } else if median <= 14.0 {
        CornerStyle::Default
    } else {
        CornerStyle::Rounded
    }
}

pub(super) fn extract_border(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
    palette: &mut PaletteSpec,
) -> BorderStyle {
    const SHELL: [Target; 5] = [
        Target::Sidebar,
        Target::Main,
        Target::Footer,
        Target::Queue,
        Target::Topbar,
    ];
    let found_box = SHELL.into_iter().find_map(|t| {
        [Pseudo::Base, Pseudo::Before]
            .into_iter()
            .find_map(|p| parse_box_border_decl(pass.get(t, p)?, vars, light))
    });
    let Some((raw_w, color)) = found_box else {
        const EDGE_TARGETS: [Target; 6] = [
            Target::Sidebar,
            Target::SidebarInner,
            Target::Main,
            Target::Footer,
            Target::Queue,
            Target::Topbar,
        ];
        let mut first_edge: Option<Color32> = None;
        let mut chromatic_edges: Vec<(f32, Color32)> = Vec::new();
        for t in EDGE_TARGETS {
            if let Some((w, c)) = [Pseudo::Base, Pseudo::Before]
                .into_iter()
                .find_map(|p| parse_edge_border_stroke(pass.get(t, p)?, vars, light))
            {
                if first_edge.is_none() {
                    first_edge = Some(c);
                }
                if is_vivid_accent_border(c, palette.accent) {
                    chromatic_edges.push((w, c));
                }
            }
        }
        if palette.hairline.is_none() {
            palette.hairline = first_edge;
        }
        // Promote consistent chromatic single-edge shell borders (e.g. neon
        // sidebar/player dividers) without turning neutral dividers into boxes.
        if chromatic_edges.len() >= 2 {
            let (w, c) = chromatic_edges[0];
            return BorderStyle::Accent {
                width: w.clamp(0.5, MAX_BORDER_WIDTH),
                color: Some(c),
            };
        }
        // Fallback: card/menu box borders when no shell target declared one.
        if let Some((cw, cc)) = [Target::Cards, Target::Menu].into_iter().find_map(|t| {
            [Pseudo::Base, Pseudo::Before]
                .into_iter()
                .find_map(|p| parse_box_border_decl(pass.get(t, p)?, vars, light))
        }) {
            if palette.hairline.is_none() {
                palette.hairline = Some(cc);
            }
            return if is_vivid_accent_border(cc, palette.accent) {
                BorderStyle::Accent {
                    width: cw.clamp(0.5, MAX_BORDER_WIDTH),
                    color: Some(cc),
                }
            } else if cc.a() >= 180 && cw >= 1.5 {
                BorderStyle::Crisp
            } else {
                BorderStyle::Subtle
            };
        }
        return BorderStyle::None;
    };
    let width = raw_w.clamp(0.5, MAX_BORDER_WIDTH);
    if palette.hairline.is_none() {
        palette.hairline = Some(color);
    }
    if is_vivid_accent_border(color, palette.accent) {
        BorderStyle::Accent {
            width,
            color: Some(color),
        }
    } else if color.a() >= 120 {
        BorderStyle::Crisp
    } else {
        BorderStyle::Subtle
    }
}

fn is_vivid_accent_border(color: Color32, accent: Option<Color32>) -> bool {
    let [r, g, b, _] = color.to_srgba_unmultiplied();
    let max_ch = r.max(g).max(b);
    let chroma = color_chroma(color);
    if max_ch < 85 || chroma < 24 {
        return false;
    }
    accent.is_some_and(|a| color_dist(opaque(color), opaque(a)) < 60.0)
        || (saturation(color) > 0.45 && chroma >= 48)
}

fn parse_shorthand_stroke(
    raw: &str,
    vars: &BTreeMap<String, String>,
    light: bool,
    explicit_width: Option<f32>,
    fallback_color: impl FnOnce() -> Option<Color32>,
) -> Option<(f32, Color32)> {
    let res = resolve_expr(raw, vars, light);
    let low = res.to_ascii_lowercase();
    if matches!(low.as_str(), "none" | "0" | "0px") {
        return None;
    }
    let (mut width, mut color, mut has_style) = (None, None, false);
    for tok in css::words_iter(&res) {
        let tl = tok.to_ascii_lowercase();
        if matches!(tl.as_str(), "none" | "hidden") {
            return None;
        }
        if matches!(
            tl.as_str(),
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset"
        ) {
            has_style = true;
            continue;
        }
        if width.is_none()
            && let Some(px) = css::length(tok, EM, 0.0, REF_VIEWPORT)
            && px > 0.0
        {
            width = Some(px);
            continue;
        }
        if color.is_none()
            && let Some(c) = css::color(tok)
            && c.a() > 0
        {
            color = Some(c);
        }
    }
    let final_w = width
        .or(explicit_width)
        .or_else(|| has_style.then_some(1.0))?;
    let final_c = color.or_else(fallback_color)?;
    Some((final_w, final_c))
}

fn parse_box_border_decl(
    casc: &Cascade,
    vars: &BTreeMap<String, String>,
    light: bool,
) -> Option<(f32, Color32)> {
    let fallback_color = |prop: &str| {
        casc.get(prop)
            .and_then(|v| resolve_color(v, vars, light))
            .filter(|c| c.a() > 0)
            .or_else(|| {
                casc.get("color")
                    .and_then(|v| resolve_color(v, vars, light))
                    .filter(|c| c.a() > 0)
            })
    };
    let explicit_bw = casc
        .get("border-width")
        .and_then(|v| css::length(&resolve_expr(v, vars, light), EM, 0.0, REF_VIEWPORT))
        .filter(|w| w.is_finite() && *w > 0.0);
    if let Some(raw) = casc.get("border")
        && let Some(found) = parse_shorthand_stroke(raw, vars, light, explicit_bw, || {
            fallback_color("border-color")
        })
    {
        return Some(found);
    }
    let style_off = casc.get("border-style").is_some_and(|v| {
        matches!(
            resolve_expr(v, vars, light).to_ascii_lowercase().as_str(),
            "none" | "hidden"
        )
    });
    if !style_off
        && let Some(w) = explicit_bw
        && let Some(c) = casc
            .get("border-color")
            .and_then(|v| resolve_color(v, vars, light))
            .filter(|c| c.a() > 0)
    {
        return Some((w, c));
    }
    let outline_w = casc
        .get("outline-width")
        .and_then(|v| css::length(&resolve_expr(v, vars, light), EM, 0.0, REF_VIEWPORT))
        .filter(|w| w.is_finite() && *w > 0.0 && *w <= 4.0);
    let outline_on = casc.get("outline-style").is_some_and(|v| {
        !matches!(
            resolve_expr(v, vars, light).to_ascii_lowercase().as_str(),
            "none" | "hidden" | ""
        )
    });
    if let Some(raw) = casc.get("outline")
        && let Some((w, c)) = parse_shorthand_stroke(
            raw,
            vars,
            light,
            outline_w.or_else(|| outline_on.then_some(1.0)),
            || fallback_color("outline-color"),
        )
        && w <= 4.0
    {
        return Some((w, c));
    }
    if outline_on
        && let Some(w) = outline_w
        && let Some(c) = fallback_color("outline-color")
    {
        return Some((w, c));
    }
    None
}

fn parse_edge_border_stroke(
    casc: &Cascade,
    vars: &BTreeMap<String, String>,
    light: bool,
) -> Option<(f32, Color32)> {
    for prop in ["border-top", "border-bottom", "border-left", "border-right"] {
        if let Some(raw) = casc.get(prop)
            && let Some(stroke) = parse_shorthand_stroke(raw, vars, light, None, || None)
        {
            return Some(stroke);
        }
    }
    None
}

pub(super) fn extract_scrollbar(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
    light: bool,
) -> ScrollbarSpec {
    let mut spec = ScrollbarSpec::default();
    if let Some(sb) = pass.scrollbar_overlay() {
        let width_kw = sb
            .width
            .as_deref()
            .map(|v| resolve_expr(v, vars, light).to_ascii_lowercase());
        let bar_hidden = sb.bar.as_ref().is_some_and(|b| {
            b.hidden()
                || b.width
                    .as_deref()
                    .and_then(|w| css::length(&resolve_expr(w, vars, light), EM, EM, REF_VIEWPORT))
                    .is_some_and(|w| w <= 0.0)
        });
        if width_kw.as_deref() == Some("none") || bar_hidden {
            spec.width = Some(0.0);
            spec.always_visible = false;
            return spec;
        }
        spec.width = sb
            .bar
            .as_ref()
            .and_then(|b| b.width.as_deref())
            .and_then(|w| css::length(&resolve_expr(w, vars, light), EM, EM, REF_VIEWPORT))
            .filter(|w| w.is_finite() && *w > 0.0)
            .map(|w| w.clamp(2.0, 14.0))
            .or_else(|| (width_kw.as_deref() == Some("thin")).then_some(6.0));
        let bg_of = |st: &Style| resolve_color(st.background_color.as_deref()?, vars, light);
        spec.thumb = sb.thumb.as_ref().and_then(bg_of);
        spec.thumb_hover = sb.thumb_hover.as_ref().and_then(bg_of);
        spec.track = sb
            .track
            .as_ref()
            .and_then(bg_of)
            .or_else(|| sb.bar.as_ref().and_then(bg_of));
        if let Some(sc) = sb.color.as_deref() {
            let res = resolve_expr(sc, vars, light);
            if !res.eq_ignore_ascii_case("auto") {
                let mut toks = css::words_iter(&res);
                if let (Some(t), Some(tr)) = (toks.next(), toks.next()) {
                    if spec.thumb.is_none() {
                        spec.thumb = css::color(t);
                    }
                    if spec.track.is_none() {
                        spec.track = css::color(tr);
                    }
                }
            }
        }
        spec.radius = sb
            .thumb
            .as_ref()
            .and_then(|s| s.border_radius.as_deref())
            .or_else(|| sb.track.as_ref().and_then(|s| s.border_radius.as_deref()))
            .map(|raw| {
                let res = resolve_expr(raw, vars, light);
                let cr = theme_layout::radii(Some(&res), vars, REF_VIEWPORT);
                cr.nw.max(cr.ne).min(12)
            });
    }
    if let Some(root) = pass.get(Target::Root, Pseudo::Base) {
        let root_c = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| root.get(k).and_then(|v| resolve_color(v, vars, light)))
        };
        if spec.thumb.is_none() {
            spec.thumb = root_c(&["--scrollbar-thumb", "--kl-scrollbar-color"]);
        }
        if spec.track.is_none() {
            spec.track = root_c(&["--scrollbar-track", "--kl-scrollbar-background-color"]);
        }
    }
    spec.always_visible =
        spec.thumb.is_some_and(|c| c.a() >= 128) || spec.track.is_some_and(|c| c.a() > 0);
    spec
}

pub(super) fn extract_font(
    pass: &ParsedPass,
    vars: &BTreeMap<String, String>,
) -> (FontStyle, Option<String>) {
    let mut raw_families = Vec::new();
    if let Some(root) = pass.get(Target::Root, Pseudo::Base)
        && let Some(raw) = root.get("--font-family")
    {
        raw_families.push(css::resolve_vars(raw, vars));
    }
    for t in [Target::Root, Target::Main, Target::Text] {
        if let Some(raw) = pass.get(t, Pseudo::Base).and_then(|c| c.get("font-family")) {
            raw_families.push(css::resolve_vars(raw, vars));
        }
    }
    let families: Vec<String> = raw_families
        .iter()
        .map(|f| f.to_ascii_lowercase())
        .collect();
    const MONO: &[&str] = &[
        "monospace",
        "jetbrains",
        "fira code",
        "cascadia",
        "consolas",
        "hack",
        "iosevka",
        "courier",
        "source code",
        "menlo",
        "sf mono",
        "inconsolata",
        "ubuntu mono",
        "roboto mono",
        "dejavu sans mono",
    ];
    if families.iter().any(|f| MONO.iter().any(|m| f.contains(m))) {
        return (FontStyle::Monospace, None);
    }
    if families.iter().any(|f| {
        [
            "system-ui",
            "-apple-system",
            "segoe ui",
            "blinkmacsystemfont",
        ]
        .iter()
        .any(|s| f.contains(s))
    }) {
        return (FontStyle::System, None);
    }
    // Check for a custom OS-installed font family (strictly local disk lookup,
    // zero remote font downloads).
    for list in &raw_families {
        for cand in list.split(',') {
            let Some(clean) = sanitize_font_family(cand) else {
                continue;
            };
            let low = clean.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "sans-serif"
                    | "serif"
                    | "cursive"
                    | "fantasy"
                    | "inherit"
                    | "initial"
                    | "unset"
                    | "national"
                    | "wave"
                    | "inter"
            ) {
                continue;
            }
            if find_local_font_file(&clean).is_some() {
                return (FontStyle::Custom, Some(clean));
            }
        }
    }
    (FontStyle::Default, None)
}

fn saturation(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let max = f32::from(r.max(g).max(b));
    let min = f32::from(r.min(g).min(b));
    if max <= 0.0 { 0.0 } else { (max - min) / max }
}

fn color_dist(a: Color32, b: Color32) -> f32 {
    let a = a.to_srgba_unmultiplied();
    let b = b.to_srgba_unmultiplied();
    (0..3)
        .map(|i| (f32::from(a[i]) - f32::from(b[i])).abs())
        .sum()
}

pub(super) fn infer_chrome_dark(
    palette: &PaletteSpec,
    regions: &RegionsSpec,
    fallback: bool,
) -> bool {
    let chrome = [
        palette.sidebar,
        palette.player_bar,
        palette.surface,
        palette.panel,
        palette.overlay,
        regions.topbar.fill,
        regions.player_bar.fill,
        regions.sidebar.fill,
    ];
    let mut sum = 0.0f32;
    let mut count = 0usize;
    for c in chrome.into_iter().flatten() {
        sum += relative_luminance(c);
        count += 1;
    }
    if count > 0 {
        return (sum / count as f32) < 0.22;
    }
    if let Some(txt) = palette.text {
        return relative_luminance(txt) > 0.55;
    }
    fallback
}
