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
    let (ctx, mut app, o, boxes) = themed_album("joined-heading.css", css, &slot_key);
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
    // Pixel centres: just inside the first row's top, and its last pixel
    // row (the row is 48 high inside its box's two 1-point borders).
    let points = [[x, first[1] + 0.5], [x, first[1] + first[3] + 2.0 - 0.5]];
    let got = r41::painted_at(&ctx, &mut app, o, &points);
    assert_ne!(got[0], ink, "no line where the heading meets the first row");
    assert_eq!(got[1], ink, "the box's foot under the first row");
}
