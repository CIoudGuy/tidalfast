//! Smart pure-Rust TidaLuna `.css` -> [`NativeTheme`] compiler.
//!
//! Compiles community TidaLuna/Neptune stylesheets directly into native
//! [`NativeTheme`] definitions with zero QuickJS runtime overhead, safe
//! bounded layout chrome, multi-layer cached backgrounds, real GPU frosted
//! glass, WCAG contrast guarantees, and honest compatibility badges.

mod background;
mod boxes;
#[cfg(test)]
mod cascade_tests;
mod chrome;
mod conditions;
#[cfg(test)]
mod edit_tests;
mod extract;
mod header;
#[cfg(test)]
mod hostile_tests;
mod looks;
mod page;
mod parse;
mod parts;
#[cfg(test)]
mod pill_tests;
#[cfg(test)]
mod reach_tests;
mod selector;
#[cfg(test)]
mod sweep;
mod targets;
#[cfg(test)]
mod tests;
mod typeface;

use egui::Color32;
use serde_json::Value;

use crate::luna::themes;

use super::schema::{
    CompatBadge, IMPORTER_REV, ImportReport, NativeTheme, SCHEMA_VERSION, ThemeMode,
};

use extract::extract_variant;
use looks::Finder;
use parse::{Telemetry, parse_pass};

#[derive(Clone, Debug, Default)]
struct ManifestMeta {
    name: Option<String>,
    author: Option<String>,
}

/// Prepends companion/base CSS (explicit `base_css` or catalogue base for
/// `source_url`) and recursively expands safe leading `@import` directives via
/// [`crate::luna::themes::expand_imports`].
pub fn prepare_stylesheet(
    source_url: Option<&str>,
    css: &str,
    base_css: Option<&str>,
    fetch: &mut impl FnMut(&str) -> Option<String>,
) -> String {
    let expanded_main = match source_url {
        Some(url) => themes::expand_imports(url, css, fetch),
        None => css.to_string(),
    };
    let resolved_base = base_css.map(str::to_string).or_else(|| {
        let url = source_url?;
        let base_url = crate::plugins::store_index::catalog_base(url)?;
        let raw_base = fetch(&base_url)?;
        Some(themes::expand_imports(&base_url, &raw_base, fetch))
    });
    match resolved_base {
        Some(base) => themes::with_base(&base, &expanded_main),
        None => expanded_main,
    }
}

/// The note on a stylesheet that styles nothing.
pub const NO_RULES: &str = "Stylesheet contained no active CSS rules";

/// Compiles a TidaLuna/Neptune CSS stylesheet into a sanitized [`NativeTheme`]
/// and an [`ImportReport`] describing fidelity and contrast adjustments.
pub fn import_css(
    id: String,
    name: String,
    author: Option<String>,
    source_url: Option<String>,
    css: &str,
) -> (NativeTheme, ImportReport) {
    let manifest = parse_manifest(css);
    let final_name = if name.trim().is_empty() {
        manifest
            .name
            .or_else(|| {
                source_url
                    .as_deref()
                    .map(|u| themes::name_from_url(u).0)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "Imported Theme".to_string())
    } else {
        name.trim().to_string()
    };
    let final_author = author
        .map(|a| strip_leading_at(&a))
        .filter(|a| !a.is_empty())
        .or(manifest.author)
        .or_else(|| {
            source_url
                .as_deref()
                .and_then(|u| themes::name_from_url(u).1)
                .map(|a| strip_leading_at(&a))
                .filter(|a| !a.is_empty())
        });

    let mut finder = Finder::default();
    let dark_pass = parse_pass(css, false, &mut finder);
    let light_pass = parse_pass(css, true, &mut finder);

    let (dark_variant, dark_meta, dark_warnings) = extract_variant(&dark_pass, false);
    let (light_variant, light_meta, light_warnings) = extract_variant(&light_pass, true);

    let mut warnings = Vec::new();
    let (mode, dark, light) = match (dark_meta.styled, light_meta.styled) {
        (false, true) => {
            warnings.extend(light_warnings);
            (ThemeMode::Adaptive, None, Some(light_variant))
        }
        (true, false) => {
            warnings.extend(dark_warnings);
            (ThemeMode::Adaptive, Some(dark_variant), None)
        }
        (true, true) => {
            let scheme_sensitive = dark_meta.scheme_sensitive || light_meta.scheme_sensitive;
            if dark_meta.pure_glass && light_meta.pure_glass {
                warnings.extend(dark_warnings);
                (ThemeMode::Adaptive, Some(dark_variant), Some(light_variant))
            } else if scheme_sensitive && dark_variant != light_variant {
                warnings.extend(dark_warnings);
                for w in light_warnings {
                    if !warnings.contains(&w) {
                        warnings.push(w);
                    }
                }
                (ThemeMode::Adaptive, Some(dark_variant), Some(light_variant))
            } else if dark_meta.effective_dark {
                warnings.extend(dark_warnings);
                (ThemeMode::Dark, Some(dark_variant), None)
            } else {
                warnings.extend(light_warnings);
                (ThemeMode::Light, None, Some(light_variant))
            }
        }
        (false, false) => {
            warnings.push(NO_RULES.into());
            (ThemeMode::Dark, Some(dark_variant), None)
        }
    };

    let telemetry = merge_telemetry(&dark_pass.telemetry, &light_pass.telemetry);
    let badge = classify_compat(&telemetry, dark_meta.part_fonts || light_meta.part_fonts);

    let theme = NativeTheme {
        schema: SCHEMA_VERSION,
        importer_rev: IMPORTER_REV,
        id,
        name: final_name,
        author: final_author,
        source_url,
        mode,
        dark,
        light,
        compat: badge.clone(),
        builtin: false,
        hand_edited: false,
    }
    .sanitized();
    let report = ImportReport { badge, warnings };
    (theme, report)
}

fn merge_telemetry(a: &Telemetry, b: &Telemetry) -> Telemetry {
    Telemetry {
        non_empty_pseudo_content: a.non_empty_pseudo_content.max(b.non_empty_pseudo_content),
        abs_fixed_count: a.abs_fixed_count.max(b.abs_fixed_count),
        negative_offset_count: a.negative_offset_count.max(b.negative_offset_count),
        display_none_count: a.display_none_count.max(b.display_none_count),
        keyframes_count: a.keyframes_count.max(b.keyframes_count),
    }
}

fn classify_compat(tel: &Telemetry, part_fonts: bool) -> CompatBadge {
    let mut notes = Vec::new();
    if tel.abs_fixed_count > 4 || tel.negative_offset_count > 3 || tel.display_none_count > 4 {
        notes.push("Layout positions simplified to prevent overlap".into());
    }
    if tel.non_empty_pseudo_content > 0 {
        notes.push("Custom pseudo-element text labels omitted".into());
    }
    if tel.keyframes_count > 0 {
        notes.push("Keyframed CSS animations converted to static GPU theme".into());
    }
    if part_fonts {
        notes.push("Fonts of single parts left out".into());
    }
    if notes.is_empty() {
        CompatBadge::ExactCssImport
    } else {
        CompatBadge::VisualImportSimplified { notes }
    }
}

/// Scans comment manifest blocks (`/* { ... } */` or `@name` / `@author`) in
/// source order so a later colorway header overrides a prepended `catalog_base`.
fn parse_manifest(css_text: &str) -> ManifestMeta {
    let mut out = ManifestMeta::default();
    let mut cursor = css_text;
    while let Some(start) = cursor.find("/*") {
        let rest = &cursor[start + 2..];
        let Some(end) = rest.find("*/") else {
            break;
        };
        let body = &rest[..end];
        cursor = &rest[end + 2..];
        if !body.contains('{') && !body.contains('@') {
            continue;
        }
        let parsed = parse_manifest_block(body);
        if let Some(n) = parsed.name {
            out.name = Some(n);
        }
        if let Some(a) = parsed.author {
            out.author = Some(a);
        }
    }
    out
}

fn parse_manifest_block(body: &str) -> ManifestMeta {
    let mut out = ManifestMeta::default();
    let cleaned: String = body
        .lines()
        .map(|l| l.trim().trim_start_matches('*').trim())
        .collect::<Vec<_>>()
        .join("\n");
    if let (Some(a), Some(b)) = (cleaned.find('{'), cleaned.rfind('}'))
        && a < b
    {
        let block = &cleaned[a..=b];
        if let Ok(v) = serde_json::from_str::<Value>(block) {
            out.name = v["name"]
                .as_str()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let author = crate::luna::author::parse(&v["author"]);
            out.author = author
                .name
                .map(|s| strip_leading_at(&s))
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    v["authors"]
                        .as_str()
                        .map(strip_leading_at)
                        .filter(|s| !s.is_empty())
                });
            return out;
        }
        // Tolerate missing commas common in community theme JSON header comments.
        for line in block.lines() {
            let line = line.trim().trim_end_matches(',');
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let kt = k.trim();
            if !kt.starts_with('"') || v.trim().ends_with(';') {
                continue;
            }
            let key = kt.trim_matches('"').to_ascii_lowercase();
            let val = v.trim().trim_matches('"').trim().to_string();
            if val.is_empty() {
                continue;
            }
            match key.as_str() {
                "name" if out.name.is_none() => out.name = Some(val),
                "author" | "authors" if out.author.is_none() => {
                    let cleaned = clean_author_list(v.trim());
                    if !cleaned.is_empty() {
                        out.author = Some(cleaned);
                    }
                }
                _ => {}
            }
        }
        if out.name.is_some() || out.author.is_some() {
            return out;
        }
    }
    for line in cleaned.lines() {
        let Some(rest) = line.strip_prefix('@') else {
            continue;
        };
        let Some((tag, val)) = rest.split_once(|c: char| c.is_whitespace()) else {
            continue;
        };
        let val = val.trim();
        if val.is_empty() {
            continue;
        }
        if tag.eq_ignore_ascii_case("name") && out.name.is_none() {
            out.name = Some(val.to_string());
        } else if tag.eq_ignore_ascii_case("author") && out.author.is_none() {
            let cleaned = strip_leading_at(val);
            if !cleaned.is_empty() {
                out.author = Some(cleaned);
            }
        }
    }
    out
}

fn strip_leading_at(raw: &str) -> String {
    raw.trim().trim_start_matches('@').trim().to_string()
}

fn clean_author_list(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim();
    let parts: Vec<String> = trimmed
        .split(',')
        .map(|p| strip_leading_at(p.trim().trim_matches(['"', '\''])))
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(", ")
}

pub(super) fn opaque(c: Color32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgb(r, g, b)
}

pub(super) fn opaque_over(fg: Color32, bg: Color32) -> Color32 {
    let a = f32::from(fg.a()) / 255.0;
    blend(opaque(bg), opaque(fg), a)
}

pub(super) fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let a = a.to_srgba_unmultiplied();
    let b = b.to_srgba_unmultiplied();
    let mix = |i: usize| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8;
    Color32::from_rgb(mix(0), mix(1), mix(2))
}

pub(super) fn color_chroma(c: Color32) -> u8 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    r.max(g).max(b).saturating_sub(r.min(g).min(b))
}

#[cfg(test)]
mod wave17c_tests {
    use super::*;
    use crate::native_theme::schema::{
        BackgroundLayer, BackgroundSpec, BorderStyle, CornerStyle, PlayerBarStyle, SidebarStyle,
    };

    #[test]
    fn pure_glass_ignores_translucent_shortcut_cards_and_stays_adaptive() {
        let css = r#"
/* { "name": "Blur", "author": "@Inrixia" } */
:root { --blur-background: color-mix(in srgb, var(--wave-color-solid-base-brighter), transparent 75%); }
#mainHeader::before { backdrop-filter: blur(12px); background-color: var(--blur-background) !important; }
#footerPlayer { backdrop-filter: blur(12px); background-color: var(--blur-background) !important; }
[class*="_shortcutItem_"] { background-color: var(--blur-background) !important; }
"#;
        let (theme, report) = import_css("blur".into(), "".into(), None, None, css);
        assert_eq!(theme.author.as_deref(), Some("Inrixia"));
        assert_eq!(theme.mode, ThemeMode::Adaptive);
        let dk = theme.dark.expect("dark pure glass");
        let lt = theme.light.expect("light pure glass");
        assert!(dk.palette.is_empty(), "got palette: {:?}", dk.palette);
        assert!(lt.palette.is_empty());
        assert_eq!(dk.background, BackgroundSpec::Solid(Color32::TRANSPARENT));
        assert_eq!(report.badge, CompatBadge::ExactCssImport);
    }

    #[test]
    fn now_playing_container_modal_overlay_and_progress_vs_button_separation() {
        let css = r#"
:root {
    --wave-color-solid-base-fill: #ffffff;
    --wave-color-text-main: #020303;
    --wave-color-solid-accent-fill: #000000;
    --but1: 236, 13, 69;
    --cover-F00TBAR1: 212, 47, 87;
}
body { background-color: #eef6f7; }
._background_42cea4e { background-image: linear-gradient(135deg, #b5d4d9, #ec0d45) !important; }
._nowPlayingContainer_abc { background-image: none !important; background-color: transparent !important; }
.ReactModal__Overlay { background-color: rgba(0, 0, 30, 0.5) !important; }
[class*="contextMenu"][role="menu"] { background-color: rgba(181, 212, 217, 0.92); backdrop-filter: blur(14px); }
._indicator_46d3a9b { background-color: rgb(var(--cover-F00TBAR1)) !important; }
._marketButton_1._primary_2 { background-color: #89a3a6 !important; }
"#;
        let (theme, _) = import_css("cc".into(), "Strawberry".into(), None, None, css);
        assert_eq!(theme.mode, ThemeMode::Light);
        let v = theme.light.expect("light");
        assert!(v.override_now_playing_bg);
        assert!(
            matches!(
                &v.now_playing_bg,
                Some(BackgroundSpec::Layered { layers, .. })
                    if matches!(layers.first(), Some(BackgroundLayer::Linear { .. }))
            ),
            "nowPlayingContainer must not wipe now_playing_bg: {:?}",
            v.now_playing_bg
        );
        // Crimson indicator accent wins over grey primary button.
        let acc = v.palette.accent.expect("crimson accent");
        assert!(acc.r() > 150 && acc.r() > acc.g() + 60, "accent={acc:?}");
        // Modal overlay must not pollute pastel menu fill.
        let menu = v.regions.menu.fill.expect("menu fill");
        assert!(menu.g() > 150 && menu.b() > 150, "menu={menu:?}");
    }

    #[test]
    fn sugarcoat_bare_rgb_triplet_and_black_glow_mid_grey_accent_rescue() {
        let sugar_css = r#"
:root {
    --cover-Vibrant: 255, 96, 157;
    --wave-color-solid-base-fill: #ffe8f1;
    --wave-color-text-main: #100810;
}
._indicator_1 { background-color: rgba(132, 50, 81, 0.28); }
"#;
        let (sugar, _) = import_css("sugar".into(), "Sugar".into(), None, None, sugar_css);
        let sv = sugar.light.expect("light");
        let sacc = sv.palette.accent.expect("pink accent");
        assert!(
            sacc.r() > 140 && sacc.r() > sacc.g() + 50,
            "accent={sacc:?}"
        );

        let glow_css = r#"
:root {
    --wave-color-solid-base-fill: #000000;
    --wave-color-solid-accent-fill: #6B6B6B;
    --accent-color: #ffffff;
    --wave-color-text-main: #ffffffc5;
    --wave-color-text-secondary: #424242;
    --wave-color-solid-contrast-dark: #999999;
}
body { background-color: #000000; color: #ffffff !important; }
"#;
        let (glow, _) = import_css("glow".into(), "Glow".into(), None, None, glow_css);
        let gv = glow.dark.expect("dark");
        assert_eq!(gv.palette.accent, Some(Color32::WHITE));
        assert_eq!(gv.palette.text, Some(Color32::WHITE));
        assert_eq!(
            gv.palette.secondary,
            Some(Color32::from_rgb(0x99, 0x99, 0x99))
        );
    }

    #[test]
    fn mocha_blue_veil_floating_sharp_bar_and_border_chroma_floor() {
        let mocha_css = r#"
body {
    background-color: #1e1e2e;
    background-image: radial-gradient(circle at 0% 0%, rgba(137, 180, 250, 0.12), transparent 50%);
}
#main { background-color: rgba(30, 30, 46, 0.88); }
[class*="_card_"] { border: 2px solid #45475a; border-radius: 10px; }
"#;
        let (mocha, _) = import_css("mocha".into(), "Mocha Blue".into(), None, None, mocha_css);
        let mv = mocha.dark.expect("dark");
        match &mv.background {
            BackgroundSpec::Layered { layers, .. } => {
                assert_eq!(
                    layers.len(),
                    2,
                    "translucent #main veil sits above Root glow"
                );
                assert!(matches!(layers[0], BackgroundLayer::Radial { .. }));
                assert!(matches!(layers[1], BackgroundLayer::Linear { .. }));
            }
            other => panic!("expected Layered with veil, got {other:?}"),
        }

        // Sharp margin-inset floating bar (Tidal TUI).
        let tui_css = r#"
:root { --border-radius: 0px; --wave-color-solid-base-fill: #000000; }
[class*="_player_"] { margin: 0px 20px; bottom: 14px; border-radius: 0px; background: #000; border: 1px solid #8c8c8c; }
"#;
        let (tui, _) = import_css("tui2".into(), "TUI".into(), None, None, tui_css);
        let tv = tui.dark.expect("dark");
        assert!(matches!(
            tv.player_bar,
            PlayerBarStyle::Floating { radius: 0, .. }
        ));

        // Dark purple border must NOT become BorderStyle::Accent; vivid magenta edges SHOULD.
        let dark_border_css = r#"
body { background-color: #090012; }
#sidebar { border: 1px solid rgba(18, 5, 61, 0.65); }
"#;
        let (db, _) = import_css(
            "db".into(),
            "DarkBorder".into(),
            None,
            None,
            dark_border_css,
        );
        assert!(
            !matches!(db.dark.unwrap().border, BorderStyle::Accent { .. }),
            "dark purple outline must stay Crisp/Subtle, not Accent"
        );

        let synth_css = r#"
body { background-color: #12141f; }
#sidebar { border-right: 1px solid #e100ff; }
.player--123 { border-top: 1px solid #e100ff; }
.explicit--Cmk9y::before { content: "E"; }
"#;
        let (synth, srep) = import_css("synth".into(), "Synth".into(), None, None, synth_css);
        assert!(matches!(
            synth.dark.unwrap().border,
            BorderStyle::Accent {
                color: Some(c),
                ..
            } if c == Color32::from_rgb(0xe1, 0x00, 0xff)
        ));
        assert_eq!(srep.badge, CompatBadge::ExactCssImport);
    }

    #[test]
    fn dedup_rules_unreferenced_font_face_corners_is_unwrap_and_layer_culling() {
        // Duplicated file + unused @font-face + tiny negative margins -> ExactCssImport.
        let block = r#"
@font-face { font-family: "UnusedFont"; src: url("https://example.com/u.woff2"); }
:root { --wave-border-radius--small: 8px; --wave-border-radius--regular: 12px; --wave-color-solid-base-fill: #191724; }
.os-scrollbar { display: none; }
._divider_1 { display: none; }
.btn { margin-top: -5px; }
:is(._player_8c80ae6 button).withBackground[aria-checked="true"] { background-color: rgba(0, 0, 0, 0.07); }
[class*="smallHeader"] { backdrop-filter: blur(18px); background-color: rgba(10, 15, 30, 0.3); }
[class*="query-suggestions"] { background-color: #1f1d2e; }
[class*="_sidebarWrapper_"] { top: 2vh; border-radius: 0 20px 20px 0; background-color: #1f1d2e; }
"#;
        let doubled = format!("{block}\n{block}");
        let (theme, report) = import_css("dedup".into(), "Dedup".into(), None, None, &doubled);
        assert_eq!(report.badge, CompatBadge::ExactCssImport);
        let v = theme.dark.expect("dark");
        assert_eq!(v.corners, CornerStyle::Default);
        assert_eq!(
            v.regions.player_bar.fill, None,
            ":is(._player_ button) must not hit Footer"
        );
        assert!((v.regions.topbar.blur_px - 18.0).abs() < 0.1);
        assert_eq!(
            v.regions.menu.fill,
            Some(Color32::from_rgb(0x1f, 0x1d, 0x2e))
        );
        assert!(matches!(v.sidebar, SidebarStyle::Floating { .. }));
        assert!(v.sidebar_flush_left);

        // Single-color gradient collapses to Solid; unresolved var(--rotate) angle parses stops.
        let flat_css = r#"
@property --rotate { syntax: '<angle>'; initial-value: 0deg; inherits: false; }
body {
    background-color: #000000;
    background-image:
        linear-gradient(180deg, #000000, #000000),
        linear-gradient(180deg, #000000, #000000);
}
#nowPlaying > div[class^="_background"] {
    background-image: linear-gradient(var(--rotate), #ff40e2 0%, #4a56ff 100%);
}
"#;
        let (flat, _) = import_css("flat".into(), "Flat".into(), None, None, flat_css);
        let fv = flat.dark.expect("dark");
        assert_eq!(fv.background, BackgroundSpec::Solid(Color32::BLACK));
        assert!(matches!(
            fv.now_playing_bg,
            Some(BackgroundSpec::Layered { ref layers, .. })
                if matches!(
                    layers.first(),
                    Some(BackgroundLayer::Linear { stops, .. }) if stops.len() == 2
                )
        ));
    }
}
