//! Round 63: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only), drawn by the app on the demo's album page.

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
