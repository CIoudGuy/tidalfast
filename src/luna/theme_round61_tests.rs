//! Round 61: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only).

use super::dom_anchors;

/// The shapes [`crate::ui::plugin_dom::paint_page`] draws under the app's
/// boxes for `css`, filled rects only, with `MAIN`'s fill.
fn ground(name: &str, css: &str) -> (Vec<(egui::Color32, egui::Rect)>, egui::Color32) {
    use crate::ui::plugin_dom as pd;
    let o = super::theme_round38_tests::overlay(
        name,
        css,
        &dom_anchors::sample_frame(),
        dom_anchors::keys::MAIN,
    );
    pd::test_overlay(Some((*o).clone()));
    pd::themed_palette(crate::theme::Palette::dark());
    let main = pd::surface(dom_anchors::keys::MAIN, egui::Color32::BLACK);
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        },
        |ui| pd::paint_page(ui),
    );
    out.textures_delta.clear();
    pd::test_overlay(None);
    let rects = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) => Some((r.fill, r.rect)),
            _ => None,
        })
        .collect();
    (rects, main)
}

/// TIDAL paints its document `body { background:
/// var(--wave-color-solid-base-fill) }` under every box. A theme that makes
/// `#main` see-through over a main container with no picture (Solo v2's
/// `._main_a5d9f44 { background-color: transparent }` and a container
/// `background-image` whose variable nothing defines) shows that black body
/// in TIDAL; Tidalfast painted nothing there, and eframe's grey ground
/// (11 points) showed through the whole page. A theme's own base token
/// colours the body as TIDAL's rule reads it.
#[test]
fn a_page_a_theme_clears_shows_tidals_body_under_it() {
    let css = r#"/* {"name": "Clear page"} */
._main_a5d9f44 { background-color: transparent !important; }
._mainContainer_6519c30 { background-image: linear-gradient(red, hsla(0, 0%, 100%, var(--nowhere))); }
"#;
    let (rects, main) = ground("clear-page.css", css);
    assert_eq!(main.a(), 0, "the page is see-through");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    assert_eq!(
        rects.first(),
        Some(&(egui::Color32::BLACK, screen)),
        "TIDAL's black body under everything: {rects:?}"
    );
    let token = format!("{css}:root {{ --wave-color-solid-base-fill: rgb(20, 22, 24); }}\n");
    let (rects, _) = ground("clear-page-token.css", &token);
    assert_eq!(
        rects.first(),
        Some(&(egui::Color32::from_rgb(20, 22, 24), screen)),
        "the theme's base token: {rects:?}"
    );
}

/// CSS interpolates a gradient in Oklab when one of its stops is not a
/// legacy sRGB colour (`color-mix()`, `color()`, `lab()` and the rest), and
/// in sRGB only when every stop is one. Cotton Candy Snowcone's menu,
/// `linear-gradient(var(--rotate), color-mix(in srgb, var(--v1) 60%, ...),
/// color-mix(...))`, is lighter half way in TIDAL than the sRGB ramp
/// between its two ends, which Tidalfast drew (about 18 points of red in
/// the parity checker's replay).
#[test]
fn a_gradient_with_a_modern_colour_stop_ramps_in_oklab() {
    use crate::ui::plugin_slots::css;
    use crate::ui::theme_gradient;
    let menu = |name: &str, css: &str| {
        let o = super::theme_round38_tests::overlay(
            name,
            css,
            &dom_anchors::sample_frame(),
            dom_anchors::keys::THEME_MENU,
        );
        let image = o.hosts[dom_anchors::keys::THEME_MENU]
            .style
            .background_image
            .clone()
            .expect("the menu's gradient");
        theme_gradient::parse(&css::resolve_vars(&image, &o.vars)).expect("an angled gradient")
    };
    let near = |c: egui::Color32, want: [u8; 3]| {
        let got = [c.r(), c.g(), c.b()];
        got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 2)
    };
    let mixed = menu(
        "oklab-menu.css",
        r#"/* {"name": "Oklab menu"} */
:root { --top: rgb(250, 142, 217); }
._contextMenu_8606b2d { background-image: linear-gradient(color-mix(in srgb, var(--top) 100%, white 0%), rgb(122, 208, 250)); }
"#,
    );
    let half = theme_gradient::color_at(&mixed, 0.5);
    assert!(near(half, [199, 179, 233]), "Oklab's middle: {half:?}");
    let legacy = menu(
        "srgb-menu.css",
        r#"/* {"name": "Legacy menu"} */
._contextMenu_8606b2d { background-image: linear-gradient(15deg, rgb(250, 142, 217), rgb(122, 208, 250)); }
"#,
    );
    let half = theme_gradient::color_at(&legacy, 0.5);
    assert!(near(half, [186, 175, 234]), "sRGB's middle: {half:?}");
}
