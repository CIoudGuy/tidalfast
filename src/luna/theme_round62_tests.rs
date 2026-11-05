//! Round 62: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only).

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
