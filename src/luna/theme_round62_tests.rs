//! Round 62: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only).

use super::dom::DomOverlay;
use super::dom_anchors;

/// TIDAL's title bar (`div._bar_5b9ac59`) is a flex item with `z-index:
/// 1000` in its main container's column: a theme's outer `box-shadow` on it
/// falls over everything under it, the sidebar and the page (Chromium on
/// TIDAL 2.47.0's playlist capture: `0 8px 32px rgba(0, 0, 0, .25)` keeps
/// 84 % of the header art's light 2 points under the bar). Tidalfast drew
/// no shadow for the bar, and the top of the page was lighter than TIDAL's.
#[test]
fn a_themes_title_bar_shadow_falls_over_the_window_under_it() {
    use crate::ui::plugin_dom as pd;
    let shadows = |name: &str, css: &str| {
        let o = super::theme_round38_tests::overlay(
            name,
            css,
            &dom_anchors::sample_frame(),
            dom_anchors::keys::BAR,
        );
        pd::test_overlay(Some((*o).clone()));
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        // The system's title bar stands for TIDAL's 30-point bar, just
        // above the window.
        let bar = egui::Rect::from_min_max(egui::pos2(0.0, -30.0), egui::pos2(800.0, 0.0));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(window),
                ..Default::default()
            },
            |ui| pd::paint_title_bar_shadow(ui.ctx(), window, bar),
        );
        out.textures_delta.clear();
        pd::test_overlay(None);
        out.shapes
            .into_iter()
            .filter(|s| {
                s.clip_rect == window
                    && match &s.shape {
                        egui::Shape::Mesh(m) => !m.vertices.is_empty(),
                        egui::Shape::Vec(v) => !v.is_empty(),
                        _ => false,
                    }
            })
            .count()
    };
    let shaded = shadows(
        "bar-shadow.css",
        r#"/* {"name": "Bar shadow"} */
[class^="_bar_"] { box-shadow: 0 8px 32px rgba(0, 0, 0, 0.25); }
"#,
    );
    assert!(shaded > 0, "the bar's shadow over the window");
    let plain = shadows(
        "bar-plain.css",
        r#"/* {"name": "Bar plain"} */
[class^="_bar_"] { background-color: rgb(1, 2, 3); }
"#,
    );
    assert_eq!(plain, 0, "no shadow, nothing drawn");
}

/// TIDAL's sidebar divider is `._sidebarWrapper_2f256ce::after { background:
/// var(--market-core-divider-20-dark-mode-color) }`, `#ffffff14` on its
/// dark-mode root, which a theme's palette does not reach (Solo v2's: the
/// same 20 points over its black as with no theme). Tidalfast drew the
/// themed palette's outline there (38 points under Solo v2). A theme that
/// sets the token colours the divider.
#[test]
fn the_sidebar_divider_is_tidals_own_under_a_theme() {
    use crate::ui::plugin_dom as pd;
    let mut palette = crate::theme::Palette::dark();
    palette.themed = true;
    palette.own_surfaces = false;
    palette.outline = egui::Color32::from_rgb(38, 38, 43);
    assert_ne!(palette.hairline(), egui::Color32::from_white_alpha(0x14));
    let divider = |name: &str, css: &str| {
        let o = super::theme_round38_tests::overlay(
            name,
            css,
            &dom_anchors::sample_frame(),
            dom_anchors::keys::SIDEBAR,
        );
        pd::test_overlay(Some((*o).clone()));
        let line = crate::ui::sidebar::divider(&palette);
        pd::test_overlay(None);
        line
    };
    assert_eq!(
        divider(
            "divider-plain.css",
            r#"/* {"name": "Divider plain"} */
:root { --wave-color-solid-base-fill: rgb(5, 5, 5); }
._sidebarWrapper_2f256ce { color: rgb(9, 9, 9); }
"#,
        ),
        egui::Color32::from_white_alpha(0x14),
        "TIDAL's divider"
    );
    assert_eq!(
        divider(
            "divider-token.css",
            r#"/* {"name": "Divider token"} */
:root { --market-core-divider-20-dark-mode-color: rgb(200, 10, 20); }
._sidebarWrapper_2f256ce { color: rgb(9, 9, 9); }
"#,
        ),
        egui::Color32::from_rgb(200, 10, 20),
        "the theme's token"
    );
}

/// TIDAL sizes My Collection's rows by the card's height to its width
/// (`grid-template-rows` of 334.078 for 232-point cards, 327.766 for the
/// 227.6-point cards of the cotton candy family's padded grid, Chromium on
/// TIDAL 2.47.0's capture). Tidalfast kept the card's text height on top of
/// a narrower card, and each row was about 2 points taller.
#[test]
fn a_narrowed_collection_grids_rows_keep_the_cards_proportion() {
    use super::theme_round41_tests as r41;
    use dom_anchors::keys;
    let css = "/* {\"name\": \"Padded grid\"} */\n\
        ._grid_97562f5 { padding: 11.2px 12.6px 12.6px; border: 2px solid rgb(1, 2, 3); }\n";
    let (ctx, mut app) = r41::demo_app("albums", Some("many-albums"));
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    let rect = |tree: &super::dom::HostTree, key: &str| {
        tree.nodes
            .iter()
            .find(|n| n.key == key)
            .and_then(|n| n.rect)
            .unwrap_or_else(|| panic!("no box for {key}"))
    };
    let plain_cell = rect(&plain, &keys::card_cell(0));
    let mut o = r41::styled("padded-grid.css", css, &plain, keys::CARD_GRID);
    o.version = 2;
    let themed = r41::drawn(&ctx, &mut app, o);
    app.backend.shutdown();
    let cell = rect(&themed, &keys::card_cell(0));
    let below = rect(&themed, &keys::card_cell(6));
    let near = |a: f32, b: f32| (a - b).abs() < 0.6;
    assert!(
        near(plain_cell[2], 232.0) && near(plain_cell[3], 334.0),
        "no theme: {plain_cell:?}"
    );
    assert!(near(cell[2], 227.13), "the narrowed track: {cell:?}");
    let row = cell[2] * plain_cell[3] / plain_cell[2];
    assert!(near(cell[3], row), "the row {cell:?}, {row} for its width");
    assert!(
        near(below[1] - cell[1], row + 16.0),
        "the next row {below:?}"
    );
}

/// A theme's right border on TIDAL's navigation `aside` (the Catppuccin
/// flavours' `[aria-label="Navigation sidebar"] { border-right: 1px solid
/// }` beside the same border on the wrapper) lies under TIDAL's divider,
/// which TIDAL lays over the wrapper's inside edge: Catppuccin Mocha Blue's
/// grey border with the divider's white over it (65 points in TIDAL).
/// Tidalfast left the navigation's border out, and the divider lay over the
/// sidebar's fill.
#[test]
fn the_navigations_own_border_lies_under_the_sidebar_divider() {
    use super::theme_round41_tests as r41;
    use dom_anchors::keys;
    let css = r#"/* {"name": "Bordered navigation"} */
[class*="_sidebarWrapper_"], [aria-label="Navigation sidebar"] { border-right: 1px solid rgb(200, 0, 0) !important; }
"#;
    let (ctx, mut app) = r41::demo_app("album:alb0", None);
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    let mut o = r41::styled("bordered-navigation.css", css, &plain, keys::SIDEBAR_NAV);
    o.version = 2;
    let wrapper = plain
        .nodes
        .iter()
        .find(|n| n.key == keys::SIDEBAR)
        .and_then(|n| n.rect)
        .expect("the sidebar's box");
    let right = wrapper[0] + wrapper[2];
    let colour = r41::painted_at(&ctx, &mut app, o, &[[right - 1.5, 900.0]]);
    app.backend.shutdown();
    assert!(
        colour[0].r() > 150 && colour[0].g() < 60,
        "the navigation's red border under the divider: {colour:?}"
    );
}
