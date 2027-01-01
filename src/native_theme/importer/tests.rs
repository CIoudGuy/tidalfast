//! Regression & family-coverage unit tests for the Native Theme Importer.

use egui::Color32;

use super::background::extract_background_layers;
use super::looks::{Finder, Looks};
use super::parse::parse_pass;
use super::parts::weighed;
use super::{import_css, prepare_stylesheet};
use crate::native_theme::resolve::{contrast_ratio, relative_luminance};
use crate::native_theme::schema::{
    BackgroundLayer, BackgroundSpec, BorderStyle, CompatBadge, CornerStyle, FontStyle,
    MAX_BG_LAYERS, PlayerBarStyle, SidebarStyle, ThemeMode, WallpaperSource,
};

#[test]
fn sharp_monospace_structural_theme_imports_tokens_and_flags_simplification() {
    let css = r#"
:root {
    --border-radius: 0px;
    --border-width: 1px;
    --border-style: solid;
    --tui-main: #000000;
    --tui-border-active: #15cfa0;
    --tui-border-inactive: #8c8c8c;
    --tui-highlight: #ffffff;
    --font-family: "JetBrains Mono", monospace;
    --wave-color-solid-accent-fill: var(--tui-border-active) !important;
}
body, #main { background: var(--tui-main); color: var(--tui-highlight); font-family: var(--font-family); }
#sidebar { border: var(--border-width) var(--border-style) var(--tui-border-inactive); border-radius: var(--border-radius); }
[class*="_player_"] { bottom: 10px; backdrop-filter: none !important; border-radius: 0px; background: var(--tui-main); }
#mainHeader::after { position: absolute; content: "Main"; margin-top: -12px; }
#sidebar::before { position: fixed; content: "Tabs"; margin-left: -8px; }
.extra1 { position: absolute; top: -4px; }
.extra2 { position: absolute; left: -6px; }
.extra3 { position: fixed; }
::-webkit-scrollbar { width: 12px; }
::-webkit-scrollbar-track { background: var(--tui-main); border-radius: 0px; }
::-webkit-scrollbar-thumb { background: #333333; border-radius: 0px; }
"#;
    let (theme, report) = import_css("tui".into(), "Terminal".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Dark);
    let v = theme.dark.expect("dark variant");
    assert_eq!(v.palette.window, Some(Color32::from_rgb(0, 0, 0)));
    assert_eq!(v.palette.accent, Some(Color32::from_rgb(0x15, 0xcf, 0xa0)));
    assert_eq!(v.corners, CornerStyle::Sharp);
    assert_eq!(v.font, FontStyle::Custom);
    assert_eq!(v.font_family.as_deref(), Some("JetBrains Mono, monospace"));
    assert_eq!(v.player_bar, PlayerBarStyle::Docked);
    assert_eq!(v.regions.player_bar.blur_px, 0.0);
    assert!(matches!(v.border, BorderStyle::Crisp));
    assert_eq!(v.scrollbar.width, Some(12.0));
    assert_eq!(v.scrollbar.radius, Some(0));
    assert!(matches!(
        report.badge,
        CompatBadge::VisualImportSimplified { ref notes } if notes.len() >= 2
    ));
}

#[test]
fn pure_glass_overlay_preserves_palette_and_extracts_backdrop_blur() {
    let css = r#"
/* { "name": "Glass Overlay", "author": "Tester" } */
:root {
    --blur-background: color-mix(in srgb, var(--wave-color-solid-base-brighter), transparent 75%);
    --blur-radius: 14px;
}
#mainHeader::before {
    content: "";
    backdrop-filter: blur(var(--blur-radius)) saturate(1.25);
    background-color: var(--blur-background);
}
#footerPlayer, #playQueueSidebar {
    backdrop-filter: blur(var(--blur-radius));
    background-color: var(--blur-background) !important;
}
"#;
    let (theme, report) = import_css("glass".into(), "".into(), None, None, css);
    assert_eq!(theme.name, "Glass Overlay");
    assert_eq!(theme.author.as_deref(), Some("Tester"));
    assert_eq!(theme.mode, ThemeMode::Adaptive);
    let dk = theme.dark.expect("dark glass");
    let lt = theme.light.expect("light glass");
    assert!(dk.palette.is_empty());
    assert!(lt.palette.is_empty());
    assert_eq!(dk.background, BackgroundSpec::Solid(Color32::TRANSPARENT));
    assert!((dk.regions.topbar.blur_px - 14.0).abs() < 0.1);
    assert!((dk.regions.topbar.saturate - 1.25).abs() < 0.05);
    assert!((dk.regions.player_bar.blur_px - 14.0).abs() < 0.1);
    assert!((dk.regions.queue.blur_px - 14.0).abs() < 0.1);
    assert_eq!(report.badge, CompatBadge::ExactCssImport);
}

#[test]
fn multilayer_pastel_floating_theme_detects_light_mode_and_bounded_float() {
    let css = r#"
:root {
    --pastel-a: 255, 200, 230;
    --pastel-b: 185, 225, 255;
    --wave-color-solid-base-fill: #ffffff;
    --wave-color-text-main: #181020;
    --wave-color-solid-accent-fill: #a82068;
}
* { scrollbar-width: none !important; }
[class*="_mainContainer_"] {
    background-color: #ffffff;
    background-image:
        radial-gradient(circle at 20% 20%, rgba(var(--pastel-a), 0.7), transparent 60%),
        linear-gradient(135deg, rgb(var(--pastel-a)), rgb(var(--pastel-b)));
}
[class="has-footer-player is-desktop-app"] {
    ._player_8c80ae6 { max-width: 95vw !important; bottom: 12px; border-radius: 18px; backdrop-filter: blur(10px); background-color: rgba(255, 255, 255, 0.55); }
}
[class*="_sidebarWrapper_"] {
    top: 2vh;
    left: -240px;
    border-radius: 0 20px 20px 0;
    background-color: rgba(255, 255, 255, 0.5);
}
"#;
    let (theme, _report) = import_css("pastel".into(), "Pastel".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert!(theme.dark.is_none());
    let v = theme.light.expect("light variant");
    match &v.background {
        BackgroundSpec::Layered { base, layers } => {
            assert_eq!(*base, Color32::WHITE);
            assert_eq!(layers.len(), 2);
            assert!(matches!(layers[0], BackgroundLayer::Linear { .. }));
            assert!(matches!(layers[1], BackgroundLayer::Radial { .. }));
        }
        other => panic!("expected Layered background, got {other:?}"),
    }
    match v.player_bar {
        PlayerBarStyle::Floating {
            margin_x,
            margin_bottom,
            radius,
            ..
        } => {
            assert!((6.0..=24.0).contains(&margin_x));
            assert!((6.0..=18.0).contains(&margin_bottom));
            assert!((4..=24).contains(&radius));
        }
        other => panic!("expected Floating player bar, got {other:?}"),
    }
    match v.sidebar {
        SidebarStyle::Floating { margin, radius, .. } => {
            assert!((6.0..=16.0).contains(&margin));
            assert!((4..=24).contains(&radius));
        }
        other => panic!("expected Floating sidebar, got {other:?}"),
    }
    assert_eq!(v.scrollbar.width, Some(0.0));
}

#[test]
fn adaptive_light_only_media_query_ignores_mobile_overrides() {
    let css = r#"
@media (prefers-color-scheme: light) {
    :root {
        --wave-color-solid-base-fill: #f6f6fa;
        --wave-color-text-main: #111116;
        --wave-color-solid-accent-fill: #0066cc;
    }
    body { background-color: var(--wave-color-solid-base-fill); }
    @media (max-width: 575px) {
        body { background-color: #ff0000 !important; }
    }
}
"#;
    let (theme, _report) = import_css("light-only".into(), "Light Only".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Adaptive);
    assert!(theme.dark.is_none());
    let lt = theme.light.expect("light variant");
    assert_eq!(lt.palette.window, Some(Color32::from_rgb(0xf6, 0xf6, 0xfa)));
    assert_eq!(lt.palette.accent, Some(Color32::from_rgb(0x00, 0x66, 0xcc)));
}

#[test]
fn animated_property_starfield_renders_visible_dots_layer() {
    let css = r#"
@property --star1 { syntax: '<percentage>'; initial-value: 0.00%; inherits: false; }
@keyframes twinkle { 0% { --star1: 5%; } 50% { --star1: 100%; } 100% { --star1: 5%; } }
body {
    background-color: #04040c;
    background-image:
        radial-gradient(circle at 25% 35%, hsla(240, 100%, 95%, var(--star1)) 1.2px, transparent 0),
        linear-gradient(180deg, #050512, #120828);
    background-size: 96px 96px, 100% 100%;
}
"#;
    let (theme, report) = import_css("stars".into(), "Starfield".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Dark);
    let v = theme.dark.expect("dark starfield");
    match &v.background {
        BackgroundSpec::Layered { layers, .. } => {
            assert!(layers.iter().any(|l| matches!(
                l,
                BackgroundLayer::Dots { color, spacing, .. }
                    if color.a() > 0 && (*spacing - 96.0).abs() < 0.5
            )));
            assert!(
                layers
                    .iter()
                    .any(|l| matches!(l, BackgroundLayer::Linear { .. }))
            );
        }
        other => panic!("expected Layered starfield, got {other:?}"),
    }
    assert!(matches!(
        report.badge,
        CompatBadge::VisualImportSimplified { .. }
    ));
}

#[test]
fn amoled_pure_black_preserves_explicit_root_tokens() {
    let css = r#"
:root {
    --wave-color-solid-base-fill: #000000;
    --wave-color-solid-base-bright: #0a0a0d;
    --wave-color-solid-base-brighter: #141418;
    --wave-color-solid-accent-fill: #15cfa0;
}
body { background-color: #000000; }
"#;
    let (theme, _report) = import_css("amoled".into(), "AMOLED".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Dark);
    let v = theme.dark.expect("dark amoled");
    assert_eq!(v.palette.window, Some(Color32::from_rgb(0, 0, 0)));
    assert_eq!(v.palette.panel, Some(Color32::from_rgb(0x0a, 0x0a, 0x0d)));
    assert_eq!(v.palette.surface, Some(Color32::from_rgb(0x14, 0x14, 0x18)));
    assert_eq!(v.palette.accent, Some(Color32::from_rgb(0x15, 0xcf, 0xa0)));
}

#[test]
fn css_color5_light_dark_produces_adaptive_dual_variants() {
    let css = r#"
:root {
    --wave-color-solid-base-fill: light-dark(#f2f4f8, #12141c);
    --wave-color-text-main: light-dark(#101218, #eef0f8);
    --wave-color-solid-accent-fill: light-dark(#1a5fb4, #78aeed);
}
body { background-color: var(--wave-color-solid-base-fill); }
"#;
    let (theme, _report) = import_css("ld".into(), "Dual".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Adaptive);
    let dk = theme.dark.expect("dark variant");
    let lt = theme.light.expect("light variant");
    assert_eq!(dk.palette.window, Some(Color32::from_rgb(0x12, 0x14, 0x1c)));
    assert_eq!(lt.palette.window, Some(Color32::from_rgb(0xf2, 0xf4, 0xf8)));
    assert_eq!(dk.palette.accent, Some(Color32::from_rgb(0x78, 0xae, 0xed)));
    assert_eq!(lt.palette.accent, Some(Color32::from_rgb(0x1a, 0x5f, 0xb4)));
}

#[test]
fn wallpaper_rejects_http_file_and_unc_but_allows_https_and_data_image() {
    let bad_css = r#"
body {
    background-color: #101014;
    background-image:
        url("file:///C:/Windows/win.ini"),
        url("http://insecure.example/bg.png"),
        url("\\\\attacker\\share\\leak.png"),
        url("https://cdn.example/font.woff2");
}
"#;
    let (bad, bad_report) = import_css("bad".into(), "Bad".into(), None, None, bad_css);
    let v = bad.dark.expect("dark");
    assert!(matches!(v.background, BackgroundSpec::Solid(_)));
    assert!(
        bad_report.warnings.len() >= 3,
        "expected warnings for blocked schemes: {:?}",
        bad_report.warnings
    );

    let ok_css = r#"
body {
    background-color: #101014;
    background-image: url("https://images.example.com/sky.jpg");
}
"#;
    let (ok, _) = import_css("ok".into(), "OK".into(), None, None, ok_css);
    let v_ok = ok.dark.expect("dark ok");
    assert!(matches!(
        v_ok.background,
        BackgroundSpec::Wallpaper {
            source: WallpaperSource::Url(ref u),
            ..
        } if u == "https://images.example.com/sky.jpg"
    ));
}

#[test]
fn unreadable_black_on_black_is_lifted_to_wcag_contrast() {
    let css = r#"
:root {
    --wave-color-solid-base-fill: #08080a;
    --wave-color-text-main: #0c0c0f;
    --wave-color-solid-accent-fill: #101014;
}
body { background-color: #08080a; color: #0c0c0f; }
"#;
    let (theme, report) = import_css("blind".into(), "Blind".into(), None, None, css);
    let v = theme.dark.expect("dark");
    let win = v.palette.window.unwrap();
    let txt = v.palette.text.unwrap();
    let acc = v.palette.accent.unwrap();
    assert!(
        contrast_ratio(txt, win) >= 4.5,
        "text contrast={}",
        contrast_ratio(txt, win)
    );
    assert!(
        contrast_ratio(acc, win) >= 3.0,
        "accent contrast={}",
        contrast_ratio(acc, win)
    );
    assert!(!report.warnings.is_empty());
}

#[test]
fn prepare_stylesheet_prepends_base_and_expands_imports() {
    let main_css = r#"@import "./tokens.css"; body { color: var(--fg); }"#;
    let out = prepare_stylesheet(
        Some("https://raw.githubusercontent.com/user/repo/HEAD/theme.css"),
        main_css,
        Some(":root { --base: #111; }"),
        &mut |url| {
            if url.ends_with("/tokens.css") {
                Some(":root { --fg: #eee; }".into())
            } else {
                None
            }
        },
    );
    assert!(out.contains("--base: #111"));
    assert!(out.contains("--fg: #eee"));
    assert!(out.contains("color: var(--fg)"));
}

#[test]
fn blocked_non_ascii_wallpaper_url_truncates_without_utf8_panic() {
    let css = r#"
body {
    background-color: #101014;
    background-image: url("ftp://пример.рф/очень-длинное-имя-файла-обоев-тест.png");
}
"#;
    let (theme, report) = import_css("utf8".into(), "UTF8".into(), None, None, css);
    let v = theme.dark.expect("dark");
    assert!(matches!(v.background, BackgroundSpec::Solid(_)));
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("Blocked unsafe wallpaper URL scheme"))
    );
}

#[test]
fn background_var_shorthand_survives_subsequent_background_color() {
    let css = r#"
:root {
    --bg-night-gradient: radial-gradient(circle at 20% 20%, #2a1a5e, #0a0c14 80%);
    --bg-night-sky: #0a0c14;
}
body {
    background: var(--bg-night-gradient) !important;
    background-color: var(--bg-night-sky) !important;
}
"#;
    let (theme, _) = import_css("night".into(), "Night Sky".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Dark);
    let v = theme.dark.expect("dark");
    assert_eq!(v.palette.window, Some(Color32::from_rgb(0x0a, 0x0c, 0x14)));
    assert!(matches!(
        v.background,
        BackgroundSpec::RadialGradient { .. } | BackgroundSpec::Layered { .. }
    ));
}

#[test]
fn multilayer_bg_per_layer_vars_16_layer_cap_and_wide_star_spacing() {
    let css = r#"
@property --star1 { syntax: '<percentage>'; initial-value: 0%; inherits: false; }
@keyframes blink { 0% { --star1: 10%; } 50% { --star1: 90%; } 100% { --star1: 10%; } }
:root { --bg1: 12, 12, 20; --bg2: 18, 18, 30; --bg3: 4, 4, 10; }
._mainContainer_6519c30 {
    background-image:
        radial-gradient(ellipse at top left, rgb(var(--bg3), 0.2), rgb(var(--bg2), 0.45), transparent 80%),
        radial-gradient(circle at 10% 20%, hsla(0, 0%, 100%, var(--star1)) 1px, transparent 0),
        radial-gradient(circle at 35% 45%, hsla(0, 0%, 100%, var(--star1)) 0.9px, transparent 0),
        radial-gradient(circle at 50% 60%, hsla(0, 0%, 100%, var(--star1)) 0.9px, transparent 0),
        radial-gradient(circle at 70% 10%, hsla(0, 0%, 100%, var(--star1)) 1.1px, transparent 0),
        radial-gradient(circle at 85% 80%, hsla(0, 0%, 100%, var(--star1)) 1.1px, transparent 0),
        linear-gradient(180deg, rgba(0, 0, 0, 0.5), rgba(0, 0, 0, 0.5)),
        radial-gradient(ellipse at top left, rgba(var(--bg3), 0.25), transparent 70%),
        radial-gradient(circle at bottom right, rgba(var(--bg3), 0.2), transparent 53%),
        radial-gradient(circle at bottom left, rgba(var(--bg3), 0.2), transparent 53%),
        radial-gradient(ellipse at top left, rgb(var(--bg2), 0.7), transparent 90%),
        linear-gradient(180deg, rgba(var(--bg3), 1), rgba(var(--bg3), 1)) !important;
    background-size: 100% 100%, 450px 240px, 350px 350px, 380px 600px, 560px 400px, 410px 320px, 100% 100%, 100% 100%, 100% 100%, 100% 100%, 100% 100%, 100% 100% !important;
}
"#;
    let pass = parse_pass(css, false, &mut Finder::default());
    let mut vars = std::collections::BTreeMap::new();
    vars.insert("--bg1".into(), "12, 12, 20".into());
    vars.insert("--bg2".into(), "18, 18, 30".into());
    vars.insert("--bg3".into(), "4, 4, 10".into());
    vars.insert("--star1".into(), "60%".into());
    let mut warnings = Vec::new();
    let looks = Looks::new(&pass.matched, &vars, &pass.properties, false);
    let pass = weighed(&pass, &looks);
    let vars = super::extract::Vars::new(vars);
    let (_, raw_layers, _, _) = extract_background_layers(&pass, &vars, false, &mut warnings);
    assert_eq!(raw_layers.len(), 12);
    assert!(raw_layers.iter().any(|l| matches!(
        l,
        BackgroundLayer::Dots {
            spacing,
            spacing_y: Some(sy),
            ..
        } if (*spacing - 450.0).abs() < 0.5 && (*sy - 240.0).abs() < 0.5
    )));

    let (theme, _) = import_css("stars12".into(), "Deep Space".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert!(theme.light.is_none());
    let v = theme.dark.expect("dark");
    match &v.background {
        BackgroundSpec::Layered { layers, .. } => {
            assert_eq!(layers.len(), 12.min(MAX_BG_LAYERS));
        }
        other => panic!("expected Layered background, got {other:?}"),
    }
}

#[test]
fn single_stop_linear_gradient_and_glued_percent_stops_classify_light_canvas() {
    let css = r#"
:root {
    --wave-color-text-main: #000000;
    --c1: 255, 190, 215;
    --c2: 22, 22, 28;
}
._mainContainer_6519c30 {
    background-color: rgb(0, 0, 0);
    background-image:
        linear-gradient(180deg, rgba(255, 255, 255, 0.3), rgba(255, 255, 255, 0.35)),
        radial-gradient(ellipse at top left, rgba(var(--c1), 0.4), rgba(var(--c2), 0.02)70%),
        linear-gradient(180deg, rgb(219, 219, 219)) !important;
}
"#;
    let (theme, _) = import_css("pastel-base".into(), "Pastel Base".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Light);
    let v = theme.light.expect("light");
    let win = v.palette.window.expect("visual window");
    assert!(
        relative_luminance(win) > 0.6,
        "expected light window, got {win:?}"
    );
    assert!(relative_luminance(v.palette.text.unwrap()) < 0.1);
    match &v.background {
        BackgroundSpec::Layered { layers, .. } => {
            assert_eq!(layers.len(), 3);
            assert!(matches!(
                &layers[0],
                BackgroundLayer::Linear { stops, .. }
                    if stops.len() == 2 && stops[0].1 == Color32::from_rgb(219, 219, 219)
            ));
            assert!(matches!(
                &layers[1],
                BackgroundLayer::Radial { radius, stops, .. }
                    if radius[0] > 1.3 && (stops[1].0 - 0.7).abs() < 0.01
            ));
        }
        other => panic!("expected Layered background, got {other:?}"),
    }
}

#[test]
fn transparent_header_before_glass_fallback_and_region_isolation() {
    let blur_css = r#"
/*
{
  "name": "Glass",
  "authors": "Alice", "Bob"
  "description": "Frosted glass"
}
*/
:root { --blur-bg: rgba(36, 36, 40, 0.25); }
#mainHeader { background-color: transparent !important; }
#mainHeader::before { background-color: var(--blur-bg) !important; backdrop-filter: blur(12px); }
"#;
    let (glass, _) = import_css("g".into(), "".into(), None, None, blur_css);
    assert_eq!(glass.author.as_deref(), Some("Alice, Bob"));
    let dk = glass.dark.expect("dark glass");
    assert_eq!(dk.regions.topbar.fill, Some(Color32::from_rgb(36, 36, 40)));
    assert!((dk.regions.topbar.opacity - 0.25).abs() < 0.02);
    assert!((dk.regions.topbar.blur_px - 12.0).abs() < 0.1);

    let isolated_css = r#"
body { background-color: #08080c; color: #ffffff; }
#mainHeader { background-color: rgba(0, 0, 255, 0) !important; }
div._bar_5b9ac59 { backdrop-filter: blur(3px); }
._header_08270d6 { background-color: #fe87f3 !important; }
._sidebarWrapper_2f256ce { background-color: #141418 !important; }
[class*="_sidebar_"] { background-color: transparent !important; }
[class="_card_039393f"] { background-color: rgba(44, 44, 48, 0.85); backdrop-filter: blur(2px); }
._tableRow_299a426._tableRowSelected_fb04c2a { background-color: rgba(255, 255, 255, 0.6) !important; }
"#;
    let (iso, _) = import_css("iso".into(), "Isolated".into(), None, None, isolated_css);
    let v = iso.dark.expect("dark");
    assert_eq!(v.regions.topbar.fill, None);
    assert_eq!(v.regions.topbar.opacity, 0.0);
    assert_eq!(v.regions.topbar.blur_px, 0.0);
    assert!((v.regions.titlebar.blur_px - 3.0).abs() < 0.1);
    assert_eq!(
        v.regions.sidebar.fill,
        Some(Color32::from_rgb(0x14, 0x14, 0x18))
    );
    let cards_fill = v.regions.cards.fill.expect("cards fill");
    assert!(cards_fill.r().abs_diff(44) <= 1, "r={}", cards_fill.r());
    assert!(cards_fill.g().abs_diff(44) <= 1, "g={}", cards_fill.g());
    assert!(cards_fill.b().abs_diff(48) <= 1, "b={}", cards_fill.b());
    assert!(relative_luminance(v.palette.card.unwrap()) < 0.1);
}

#[test]
fn split_border_shorthand_and_border_color_extracts_crisp_borders() {
    let css = r#"
:root { --bw: 1px; --bs: solid; --bc: #8c8c8c; --bg: #000000; }
#main { border: var(--bw) var(--bs); border-color: var(--bc); outline: 14px solid var(--bg); }
[class*="_player_"] { background: var(--bg); border: var(--bw) var(--bs); border-color: var(--bc); }
"#;
    let (theme, _) = import_css("split".into(), "Split Border".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert!(theme.light.is_none());
    let v = theme.dark.expect("dark");
    assert_eq!(v.border, BorderStyle::Crisp);
    assert_eq!(
        v.palette.hairline,
        Some(Color32::from_rgb(0x8c, 0x8c, 0x8c))
    );
}

#[test]
fn accent_priority_skips_error_red_and_preserves_clean_display_name() {
    let css = r#"
:root {
    --error-color: #ff0101;
    --danger-red: #ee1111;
    --heart-color: #ff2233;
    --brand-accent: #10b981;
}
body { background-color: #121212; color: #f4f4f6; }
"#;
    let (theme, _) = import_css("clean".into(), "Tidal TUI".into(), None, None, css);
    assert_eq!(theme.name, "Tidal TUI");
    let v = theme.dark.expect("dark");
    assert_eq!(v.palette.accent, Some(Color32::from_rgb(0x10, 0xb9, 0x81)));
}

#[test]
fn ancestor_universal_and_transient_state_selectors_do_not_pollute() {
    let css = r#"
:root {
    --wave-color-solid-base-fill: #12141c;
    --wave-color-text-main: #eef0f6;
}
* { scrollbar-width: none !important; }
div[class^="_bar_"] > div[class^="_title_"] * { color: rgb(126, 255, 154) !important; }
[class*="settings"] * { --wave-color-solid-base-fill: #ff00ff !important; }
._player_8c80ae6 { background-color: #161822; }
._player_8c80ae6::before, ._player_8c80ae6::after { display: none; }
._player_8c80ae6.nowPlayingVisible { background-color: #ff00aa !important; }
[class="_rowContainer_ebb4cfc _selected_8f556cc"] [data-wave-color="textDefault"] { color: #050505 !important; }
"#;
    let (theme, _) = import_css("guard".into(), "Guard".into(), None, None, css);
    assert_eq!(theme.mode, ThemeMode::Dark);
    let v = theme.dark.expect("dark");
    assert_eq!(v.palette.window, Some(Color32::from_rgb(0x12, 0x14, 0x1c)));
    assert_eq!(v.palette.text, Some(Color32::from_rgb(0xee, 0xf0, 0xf6)));
    assert_eq!(
        v.palette.player_bar,
        Some(Color32::from_rgb(0x16, 0x18, 0x22))
    );
    assert_eq!(v.scrollbar.width, Some(0.0));
}

#[test]
fn chrome_routing_titlebar_topbar_sidebar_queue_cards_menu_and_tertiary() {
    let css = r#"
body { background-color: #0e1018; color: #f2f4fa; }
[class*="_sidebarWrapper_"] { background-color: rgba(20, 24, 36, 0.55); backdrop-filter: blur(12px); }
[aria-label="Navigation sidebar"] { background: transparent !important; }
[class^="_bar_"] { backdrop-filter: blur(6px); background-color: rgba(16, 18, 28, 0.4); }
[class*="_progressBar_"] { backdrop-filter: blur(22px); }
[class^="_contentArea_"] > [class^="_header_"] { backdrop-filter: blur(14px); background-color: rgba(18, 20, 32, 0.5); }
[class*="playQueueWrapper"] { backdrop-filter: blur(10px); background-color: rgba(18, 22, 34, 0.6); }
#playQueueSidebar { backdrop-filter: none; }
[data-test="grid-item"] { background-color: rgba(30, 34, 48, 0.7); backdrop-filter: blur(8px) brightness(1.6); }
._card_81a423e { background-color: #ff22cc !important; }
[class*="contextMenu"][role="menu"] { background-color: #d4d3d8; backdrop-filter: blur(9px); }
[class*="_contextMenuButton_"] { background-color: #ff0000 !important; }
.wave-text-body-medium[data-wave-color="textSecondary"] { color: #a4acc4; }
[data-wave-color="textTertiary"] { color: #747c96; }
"#;
    let (theme, _) = import_css("chrome".into(), "Chrome".into(), None, None, css);
    let v = theme.dark.expect("dark");
    let side_fill = v.regions.sidebar.fill.expect("sidebar fill");
    assert!(side_fill.r().abs_diff(20) <= 2, "r={}", side_fill.r());
    assert!(side_fill.g().abs_diff(24) <= 2, "g={}", side_fill.g());
    assert!(side_fill.b().abs_diff(36) <= 2, "b={}", side_fill.b());
    assert!((v.regions.sidebar.blur_px - 12.0).abs() < 0.1);
    assert!((v.regions.titlebar.blur_px - 6.0).abs() < 0.1);
    assert!((v.regions.topbar.blur_px - 14.0).abs() < 0.1);
    assert!((v.regions.queue.blur_px - 10.0).abs() < 0.1);
    let cards_fill = v.regions.cards.fill.expect("cards fill");
    assert!(cards_fill.r().abs_diff(30) <= 2, "r={}", cards_fill.r());
    assert!(cards_fill.g().abs_diff(34) <= 2, "g={}", cards_fill.g());
    assert!(cards_fill.b().abs_diff(48) <= 2, "b={}", cards_fill.b());
    assert_eq!(v.regions.cards.blur_px, 0.0);
    assert!((v.regions.menu.blur_px - 9.0).abs() < 0.1);
    assert_eq!(v.palette.overlay, None);
    assert_eq!(v.palette.text, Some(Color32::from_rgb(0xf2, 0xf4, 0xfa)));
    assert_eq!(
        v.palette.secondary,
        Some(Color32::from_rgb(0xa4, 0xac, 0xc4))
    );
    assert_eq!(v.palette.dim, Some(Color32::from_rgb(0x74, 0x7c, 0x96)));
}

#[test]
fn css_wide_corner_keywords_and_single_edge_vs_outline_before_borders() {
    let kw_css = r#"
body { background-color: #101218; color: #f0f2f8; }
#sidebar { border-radius: inherit; }
#footerPlayer { border-radius: unset; border-top: 1px solid #3a4054; }
[aria-label="Navigation sidebar"] { border-right: 1px solid #44506a; }
[data-test="grid-item"] { border-radius: var(--unknown-radius); }
"#;
    let (kw, _) = import_css("kw".into(), "Keywords".into(), None, None, kw_css);
    let v = kw.dark.expect("dark");
    assert_eq!(v.corners, CornerStyle::Default);
    assert_eq!(v.border, BorderStyle::None);
    assert_eq!(
        v.palette.hairline,
        Some(Color32::from_rgb(0x44, 0x50, 0x6a))
    );

    let before_css = r#"
body { background-color: #101218; color: #f0f2f8; }
#main::before { border: 1px solid #556677; }
"#;
    let (bf, _) = import_css("bf".into(), "Before".into(), None, None, before_css);
    assert_eq!(bf.dark.expect("dark").border, BorderStyle::Crisp);

    let outline_css = r#"
body { background-color: #101218; color: #f0f2f8; }
#sidebar { outline: 1px solid #15cfa0; }
"#;
    let (ol, _) = import_css("ol".into(), "Outline".into(), None, None, outline_css);
    assert!(matches!(
        ol.dark.expect("dark").border,
        BorderStyle::Accent {
            width,
            color: Some(c),
        } if (width - 1.0).abs() < 0.05 && c == Color32::from_rgb(0x15, 0xcf, 0xa0)
    ));
}

#[test]
fn translucent_main_dedup_layers_and_opaque_radial_occlusion() {
    let translucent_css = r#"
body {
    background-color: #10121c;
    background-image: linear-gradient(135deg, #10121c, #1c1830);
    color: #eef0f8;
}
#main { background-color: rgba(255, 255, 255, 0.55); }
"#;
    let (tr, _) = import_css(
        "tr".into(),
        "Translucent".into(),
        None,
        None,
        translucent_css,
    );
    assert_eq!(tr.mode, ThemeMode::Dark);
    let tv = tr.dark.expect("dark");
    assert_eq!(tv.palette.main, None);

    let grouped_css = r#"
body, #main {
    background-color: #10121c;
    background-image: linear-gradient(180deg, rgba(16, 18, 28, 0.9), rgba(28, 24, 48, 0.9));
    color: #eef0f8;
}
"#;
    let (gr, _) = import_css("gr".into(), "Grouped".into(), None, None, grouped_css);
    let gv = gr.dark.expect("dark");
    assert_eq!(gv.palette.main, None);
    match &gv.background {
        BackgroundSpec::Layered { layers, .. } => assert_eq!(layers.len(), 1),
        other => panic!("expected deduplicated Layered background, got {other:?}"),
    }

    let radial_css = r#"
body {
    background-color: #000000;
    background-image: radial-gradient(circle at 50% 0%, #f5efe6 0%, #e4d8c8 110%);
    color: #1c1814;
}
"#;
    let (rad, _) = import_css("rad".into(), "Warm Paper".into(), None, None, radial_css);
    assert_eq!(rad.mode, ThemeMode::Light);
    let rv = rad.light.expect("light");
    match &rv.background {
        BackgroundSpec::Layered { layers, .. } => {
            assert_eq!(layers.len(), 1);
            assert!(matches!(
                &layers[0],
                BackgroundLayer::Radial {
                    is_circle: true,
                    stops,
                    ..
                } if stops.len() == 2 && (stops[1].0 - 1.1).abs() < 0.01
            ));
        }
        other => panic!("expected Layered radial preserving is_circle, got {other:?}"),
    }
}

#[test]
fn secondary_contrast_rescue_chromatic_accent_and_modern_wave_tokens() {
    let ctp_css = r#"
:root {
    --wave-color-solid-base-background: #1e1e2e;
    --wave-color-solid-surface-elevated-1: #181825;
    --wave-color-solid-surface-elevated-2: #313244;
    --wave-color-solid-surface-elevated-3: #45475a;
    --wave-color-opacity-text-primary: #cdd6f4;
    --wave-color-solid-contrast-dark: #bac2de;
    --wave-color-solid-contrast-darker: #11111b;
    --wave-color-text-secondary: var(--wave-color-solid-contrast-darker);
    --wave-color-solid-accent-fill: #ffffff;
}
[data-test="progress-indicator"] { background-color: #89b4fa; }
"#;
    let (ctp, _) = import_css("ctp".into(), "Palette".into(), None, None, ctp_css);
    let v = ctp.dark.expect("dark");
    assert_eq!(v.palette.window, Some(Color32::from_rgb(0x1e, 0x1e, 0x2e)));
    assert_eq!(v.palette.panel, Some(Color32::from_rgb(0x18, 0x18, 0x25)));
    assert_eq!(v.palette.surface, Some(Color32::from_rgb(0x31, 0x32, 0x44)));
    assert_eq!(
        v.palette.surface_hover,
        Some(Color32::from_rgb(0x45, 0x47, 0x5a))
    );
    assert_eq!(v.palette.overlay, Some(Color32::from_rgb(0x45, 0x47, 0x5a)));
    assert_eq!(
        v.palette.secondary,
        Some(Color32::from_rgb(0xba, 0xc2, 0xde))
    );
    assert_eq!(v.palette.accent, Some(Color32::from_rgb(0x89, 0xb4, 0xfa)));

    let mono_css = r#"
:root {
    --wave-color-solid-base-fill: #050507;
    --wave-color-solid-accent-fill: #ffffff;
}
body { background-color: #050507; color: #f2f2f4; }
"#;
    let (mono, _) = import_css("mono".into(), "Mono".into(), None, None, mono_css);
    assert_eq!(
        mono.dark.expect("dark").palette.accent,
        Some(Color32::WHITE)
    );

    let custom_var_css = r#"
:root { --kl-currently-playing-color: #f89cbf; }
body { background-color: #14121c; color: #f4eef8; }
"#;
    let (cv, _) = import_css("cv".into(), "Custom".into(), None, None, custom_var_css);
    assert_eq!(
        cv.dark.expect("dark").palette.accent,
        Some(Color32::from_rgb(0xf8, 0x9c, 0xbf))
    );
}

#[test]
fn dots_2d_head_radius_now_playing_bg_colorway_manifest_and_main_scrollbar() {
    let mut filler = String::new();
    for i in 0..20 {
        filler.push_str(&format!("/* section {i} */\n"));
    }
    let css = format!(
        r#"
/* {{ "name": "Base Pack", "author": "BaseAuthor" }} */
{filler}
/* {{ "name": "Cherry Fizz" }} */
:root {{
    --kl-scrollbar-color: #ffc8dd;
    --kl-scrollbar-background-color: #cdb4db;
}}
* {{ scrollbar-width: none !important; }}
#main {{
    scrollbar-width: thin !important;
    scrollbar-color: #89b4fa #1e1e2e !important;
}}
body {{
    background-color: #050610;
    background-image:
        radial-gradient(2px 2px at 20px 30px, #ffffff, transparent),
        linear-gradient(180deg, #050610, #10122a);
    background-size: 1200px 230px, 100% 100%;
    color: #f4f6fc;
}}
#nowPlaying > div[class^="_background"] {{
    background: linear-gradient(135deg, #120828, #04040c);
}}
"#
    );
    let (theme, _) = import_css("combo".into(), "".into(), None, None, &css);
    assert_eq!(theme.name, "Cherry Fizz");
    assert_eq!(theme.author.as_deref(), Some("BaseAuthor"));
    let v = theme.dark.expect("dark");
    assert_eq!(v.scrollbar.width, Some(6.0));
    assert_eq!(v.scrollbar.thumb, Some(Color32::from_rgb(0x89, 0xb4, 0xfa)));
    assert_eq!(v.scrollbar.track, Some(Color32::from_rgb(0x1e, 0x1e, 0x2e)));
    match &v.background {
        BackgroundSpec::Layered { layers, .. } => {
            assert!(layers.iter().any(|l| matches!(
                l,
                BackgroundLayer::Dots {
                    spacing,
                    spacing_y: Some(sy),
                    radius,
                    offset,
                    ..
                } if (*spacing - 1200.0).abs() < 0.5
                    && (*sy - 230.0).abs() < 0.5
                    && (*radius - 2.0).abs() < 0.05
                    && (offset[0] - 20.0).abs() < 0.5
                    && (offset[1] - 30.0).abs() < 0.5
            )));
        }
        other => panic!("expected Layered dots + linear, got {other:?}"),
    }
    assert!(v.override_now_playing_bg);
    // TIDAL's own darkening lies over the theme's gradient.
    assert!(matches!(
        &v.now_playing_bg,
        Some(BackgroundSpec::Layered { layers, .. })
            if matches!(layers.first(), Some(BackgroundLayer::Linear { .. }))
    ));

    let hide_np = r#"
body { background-color: #0b0c14; color: #f0f2f8; }
._background_42cea4e { display: none !important; }
"#;
    let (hidden, _) = import_css("np".into(), "Hide NP".into(), None, None, hide_np);
    let hv = hidden.dark.expect("dark");
    assert!(hv.override_now_playing_bg);
    assert_eq!(hv.now_playing_bg, None);
}

#[test]
fn now_playing_container_color_without_hiding_cover_keeps_player_background() {
    // Catppuccin Mocha style: colors `#nowPlaying` without hiding TIDAL's cover.
    let mocha = r#"
:root { --ctp-base: #1e1e2e; --ctp-text: #cdd6f4; }
body { background-color: var(--ctp-base); color: var(--ctp-text); }
[class*="_nowPlayingContainer_"], #nowPlaying { background-color: var(--ctp-base) !important; }
"#;
    let (theme, _) = import_css("mocha".into(), "Mocha".into(), None, None, mocha);
    let mv = theme.dark.expect("dark");
    assert!(
        !mv.override_now_playing_bg,
        "#nowPlaying background-color without display:none must keep TIDAL Player Background"
    );
    assert_eq!(mv.now_playing_bg, None);

    // Explicitly hiding `.now-playing-background-image` + `#nowPlaying` solid fill DOES override.
    let explicit = r#"
body { background-color: #09090d; color: #f2f2f7; }
.now-playing-background-image { display: none !important; }
#nowPlaying { background-color: #11111a !important; }
"#;
    let (hidden, _) = import_css("hide".into(), "Hidden".into(), None, None, explicit);
    let hv = hidden.dark.expect("dark");
    assert!(hv.override_now_playing_bg);
    let hbg = hv.now_playing_bg.expect("explicit #nowPlaying fill");
    assert!(crate::native_theme::paint::background_is_opaque(&hbg));

    // Translucent `._background_42cea4e` gradient composites OVER TIDAL Player Background.
    let translucent = r#"
body { background-color: #fff6fa; color: #1a1218; }
._background_42cea4e {
    background-image: linear-gradient(135deg, rgba(255, 143, 220, 0.68), rgba(143, 210, 255, 0.68)) !important;
}
"#;
    let (wash, _) = import_css("wash".into(), "Wash".into(), None, None, translucent);
    let wv = wash.light.expect("light");
    assert!(wv.override_now_playing_bg);
    let wbg = wv.now_playing_bg.expect("translucent NP gradient");
    assert!(
        !crate::native_theme::paint::background_is_opaque(&wbg),
        "translucent NP gradient must composite over album blur: {wbg:?}"
    );
}
