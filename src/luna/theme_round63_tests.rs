//! Round 63: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only), drawn by the app on the demo's album page.

use std::collections::BTreeMap;

use super::dom::DomOverlay;
use super::dom_anchors::{self, keys};
use super::theme_round41_tests as r41;
use crate::ui::plugin_dom as pd;

/// A CSS border lies inside its box from the box's edge in: a 1-point
/// border round a 50-point row is its first and last pixel rows (TIDAL
/// 2.47.0's Abyss Neptune macOS rows, lines at 635 and 636 between two
/// rows). Tidalfast stroked inside the box shrunk by half the width, so
/// each line sat half a point in and two rows' lines a pixel apart.
#[test]
fn a_box_border_lies_inside_the_box_from_its_edge() {
    let ctx = egui::Context::default();
    let r = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(300.0, 50.0));
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        crate::ui::widgets::paint_border(
            ui.painter(),
            r,
            [1.0; 4],
            egui::Color32::from_rgb(7, 8, 9),
            8.0,
        );
    });
    out.textures_delta.clear();
    let stroked: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(rect) => Some((rect.rect, rect.stroke_kind)),
            _ => None,
        })
        .collect();
    assert_eq!(stroked, vec![(r, egui::StrokeKind::Inside)]);
}

/// The album page drawn with Luna on and no theme, then under `css` once
/// it styles `key`: the second overlay and the boxes drawn under it.
fn themed_album(
    name: &str,
    css: &str,
    key: &str,
) -> (
    egui::Context,
    crate::app::App,
    DomOverlay,
    BTreeMap<String, [f32; 4]>,
) {
    let (ctx, mut app) = r41::demo_app("album:alb0", Some("queue"));
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    let mut o = r41::styled(name, css, &plain, key);
    o.version = 2;
    let boxes = r41::boxes(&r41::drawn(&ctx, &mut app, o.clone()));
    (ctx, app, o, boxes)
}

/// TIDAL 2.47.0 holds an album's heading row and its first song in one
/// box (`div._tableContainer_ > div > div._nativeRowWrapper_20e35be >
/// div._tableHeader_ + div[data-type=mediaItem]`), each later song in a
/// wrapper of its own: Abyss Neptune macOS's `[data-test="media-table"] >
/// div > div { border: 1px solid }` draws one box round the heading and the
/// first row. Tidalfast gave the heading a wrapper of its own, boxed apart
/// from the first row, which put a line between them and every row two
/// points lower than TIDAL's.
#[test]
fn an_albums_heading_shares_the_first_rows_box() {
    let frame = dom_anchors::sample_frame();
    let list = frame.lists[0].id.clone();
    assert!(list.starts_with("album:"), "{list}");
    let css = r#"/* {"name": "Joined heading"} */
[data-test="media-table"] > div > div { border: 1px solid rgb(7, 8, 9) !important; }
"#;
    let o = super::theme_round38_tests::overlay(
        "joined-heading.css",
        css,
        &frame,
        &keys::row_cell(&list, 1, "slot"),
    );
    pd::test_overlay(Some((*o).clone()));
    let ink = egui::Color32::from_rgb(7, 8, 9);
    assert_eq!(crate::ui::widgets::table_header_border(Some(&list)), None);
    assert_eq!(
        crate::ui::widgets::joined_header_box(Some(&list)),
        Some(([1.0; 4], ink, 0.0))
    );
    let second = crate::ui::widgets::row_wrapper_borders(&list, 1);
    assert!(second.contains(&([1.0; 4], ink, 0.0, true)), "{second:?}");
    pd::test_overlay(None);

    // Drawn: the box runs from the heading's top down to the first row's
    // foot, with no line where the heading meets the row.
    let first_slot = |boxes: &BTreeMap<String, [f32; 4]>| {
        boxes
            .iter()
            .find(|(k, _)| k.starts_with("row:album:") && k.ends_with(":0:slot"))
            .map(|(_, r)| *r)
            .expect("the first row's wrapper")
    };
    let slot_key = keys::row_cell("album:alb0", 0, "slot");
    let (ctx, mut app, o, _) = themed_album("joined-heading.css", css, &slot_key);
    // Drawn again: the rows take the border's room from the frame after it
    // is first seen.
    let boxes = r41::boxes(&r41::drawn(&ctx, &mut app, o.clone()));
    let slot = first_slot(&boxes);
    let first = boxes
        .iter()
        .find(|(k, _)| k.starts_with("row:album:") && k.ends_with(":0"))
        .map(|(_, r)| *r)
        .expect("the first row");
    assert!(
        slot[1] < first[1] - 30.0,
        "the box takes the heading: {slot:?} {first:?}"
    );
    let x = first[0] + first[2] / 2.0;
    // Pixel centres: just above the first row, where the heading meets it,
    // and just under it, the box's foot (the row is 48 high inside its
    // box's 1-point borders).
    let points = [[x, first[1] - 0.5], [x, first[1] + first[3] + 0.5]];
    let got = r41::painted_at(&ctx, &mut app, o, &points);
    assert_ne!(got[0], ink, "no line where the heading meets the first row");
    assert_eq!(got[1], ink, "the box's foot under the first row");
}

/// A theme's box on an album's details (TIDAL's `div._detailContainer_`
/// round the title, byline and meta lines: TidalCustomTheme's rounded tile
/// with `padding: 20px`) is painted round them and moves them in by its
/// padding, as Chromium lays it out (TIDAL 2.47.0: the title 20 right of
/// the box's left edge). Tidalfast painted no box and left the title where
/// it was.
#[test]
fn a_themes_box_round_an_albums_details_holds_them() {
    let css = r#"/* {"name": "Detail tile"} */
[class^="_detailContainer_"] { background-color: rgb(200, 10, 20); padding: 20px; border-radius: 15px; }
"#;
    let (plain, _) = r41::plain_and_themed("detail-tile.css", css, keys::PAGE_DETAIL);
    let (ctx, mut app, o, themed) = themed_album("detail-tile.css", css, keys::PAGE_DETAIL);
    let (before, after) = (plain[keys::PAGE_TITLE], themed[keys::PAGE_TITLE]);
    assert!(
        (after[0] - before[0] - 20.0).abs() < 0.5,
        "title {before:?} -> {after:?}"
    );
    let detail = themed[keys::PAGE_DETAIL];
    assert!((detail[0] - (after[0] - 20.0)).abs() < 0.5, "{detail:?}");
    assert!(
        detail[2] >= after[2] + 40.0 - 0.5,
        "{detail:?} round {after:?}"
    );
    let got = r41::painted_at(
        &ctx,
        &mut app,
        o,
        &[[detail[0] + 10.0, detail[1] + detail[3] / 2.0]],
    );
    assert_eq!(got[0], egui::Color32::from_rgb(200, 10, 20));
}

/// A theme's box on a captioned header button (TidalCustomTheme's
/// `[class^="_smallButtons_"] > div > button` tiles behind Added, Credits
/// and Share) is painted under its icon and caption, as in TIDAL.
/// Tidalfast drew the icon and caption alone.
#[test]
fn a_themes_box_on_a_header_button_is_painted_under_it() {
    let key = keys::page_action("favorite-button");
    let css = r#"/* {"name": "Button tile"} */
[class^="_smallButtons_"] > div > button { background-color: rgb(9, 200, 30); border-radius: 15px; }
"#;
    let (ctx, mut app, o, boxes) = themed_album("button-tile.css", css, &key);
    let button = boxes[&key];
    let got = r41::painted_at(
        &ctx,
        &mut app,
        o,
        &[[button[0] + 8.0, button[1] + button[3] / 2.0]],
    );
    assert_eq!(got[0], egui::Color32::from_rgb(9, 200, 30));
}

/// A theme's outer `box-shadow` on TIDAL's docked player bar falls over the
/// page above it (the astronaut ice cream themes' `0 0 22px 5px` light glow,
/// TIDAL 2.47.0: 29 grey 2 points above the bar where the page is 5).
/// Tidalfast drew the docked bar before the page, which covered it.
#[test]
fn a_docked_bars_shadow_falls_over_the_page_above_it() {
    let css = r#"/* {"name": "Bar glow"} */
#footerPlayer { box-shadow: 0 0 22px 5px rgba(255, 255, 255, 0.5); }
"#;
    let (ctx, mut app, o, boxes) = themed_album("bar-glow.css", css, keys::FOOTER);
    let bar = boxes[keys::FOOTER];
    let above = [bar[0] + bar[2] / 2.0, bar[1] - 3.0];
    let plain = r41::painted_at(
        &ctx,
        &mut app,
        DomOverlay {
            version: 3,
            ..DomOverlay::default()
        },
        &[above],
    );
    let glow = r41::painted_at(&ctx, &mut app, o, &[above]);
    assert!(
        glow[0].r() > plain[0].r() + 20,
        "{:?} -> {:?}",
        plain[0],
        glow[0]
    );
}

/// TIDAL colours an idle navigation row with its root's
/// `--market-core-text-20-color` (`._navigationItem_ { color }`), white at
/// 55 % on its dark root: a theme that darkens the page's words
/// (Sugarcoat's `--market-core-text-10-color: black`) leaves the rows
/// white there, and one that sets the token colours them. Tidalfast took
/// 55 % of the themed panel's words, dark under Sugarcoat.
#[test]
fn idle_navigation_rows_take_tidals_text_20_token() {
    let frame = dom_anchors::sample_frame();
    let mut palette = crate::theme::Palette::dark();
    palette.themed = true;
    palette.text = egui::Color32::from_rgb(2, 0, 14);
    let ink = |name: &str, css: &str| {
        let o = super::theme_round38_tests::overlay(name, css, &frame, keys::SIDEBAR);
        pd::test_overlay(Some((*o).clone()));
        let ink = crate::ui::sidebar::idle_nav_ink(&palette, true);
        pd::test_overlay(None);
        ink
    };
    assert_eq!(
        ink(
            "nav-dark-words.css",
            r#"/* {"name": "Dark words"} */
:root { --market-core-text-10-color: rgb(2, 0, 14); }
._sidebarWrapper_2f256ce { color: rgb(9, 9, 9); }
"#,
        ),
        egui::Color32::from_white_alpha(0x8c),
        "TIDAL's own token"
    );
    assert_eq!(
        ink(
            "nav-token.css",
            r#"/* {"name": "Nav token"} */
:root { --market-core-text-20-color: rgb(1, 200, 3); }
._sidebarWrapper_2f256ce { color: rgb(9, 9, 9); }
"#,
        ),
        egui::Color32::from_rgb(1, 200, 3),
        "the theme's token"
    );
}

/// The details box keeps to the theme's `max-width`, its padding inside it
/// under `box-sizing: border-box` (TidalCustomTheme's 400-point tile, as
/// Chromium sizes it): the box no wider than that, whatever the title.
#[test]
fn a_themes_details_box_keeps_to_its_max_width() {
    let css = r#"/* {"name": "Narrow tile"} */
[class^="_detailContainer_"] { background-color: rgb(200, 10, 20); padding: 20px; max-width: 150px; box-sizing: border-box; }
"#;
    let (_, _, _, themed) = themed_album("narrow-tile.css", css, keys::PAGE_DETAIL);
    let detail = themed[keys::PAGE_DETAIL];
    assert!(detail[2] <= 150.5, "{detail:?}");
}

/// CSS blurs a `box-shadow`'s spread box by a Gaussian of half its blur
/// radius, so even inside the spread the shadow is soft: `0 0 22px 5px`
/// is two thirds of its colour at the casting box's edge (Chromium on
/// TIDAL 2.47.0 under the astronaut ice cream themes: 24 levels over the
/// page where Tidalfast drew 40). Tidalfast drew the whole spread at full
/// strength.
#[test]
fn a_shadows_spread_is_blurred_too() {
    let r = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(400.0, 80.0));
    let shadow = egui::epaint::Shadow {
        offset: [0, 0],
        blur: 22,
        spread: 5,
        color: egui::Color32::from_white_alpha(200),
    };
    let shape = pd::outer_shadow_shape(r, egui::CornerRadius::ZERO, shadow);
    let egui::Shape::Vec(rings) = shape else {
        panic!("rings: {shape:?}");
    };
    let first = rings
        .iter()
        .find_map(|s| match s {
            egui::Shape::Rect(ring) => Some(ring.stroke.color.a()),
            egui::Shape::Mesh(mesh) => mesh.vertices.first().map(|v| v.color.a()),
            _ => None,
        })
        .expect("a ring");
    // Two thirds of 200, give or take a ring's step.
    assert!((120..=145).contains(&first), "{first}");
}
