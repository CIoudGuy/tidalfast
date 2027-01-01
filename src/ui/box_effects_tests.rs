//! What a plugin's box shows besides its fill and border.

use egui::{Align2, Color32, Pos2, Rect, pos2, vec2};
use serde_json::{Value, json};

use crate::luna::dom::{DomOverlay, Injected, Position};
use crate::ui::plugin_dom as pd;
use crate::ui::plugin_slots;

/// What a box at (100, 100) shows, 80 points wide and 40 tall unless `style`
/// says otherwise, over a grey page.
struct Shown {
    shapes: Vec<egui::epaint::ClippedShape>,
}

const PAGE: Color32 = Color32::from_rgb(40, 40, 40);

impl Shown {
    fn new(style: Value, children: Value) -> Self {
        let mut all = json!({ "width": "80px", "height": "40px", "background-color": "#204060" });
        let own = all.as_object_mut().unwrap();
        own.extend(style.as_object().unwrap().clone());
        let node = json!({ "id": 1, "tag": "div", "style": all, "children": children });
        pd::test_viewport([400.0, 300.0]);
        pd::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "slot".into(),
                position: Position::After,
                nodes: serde_json::from_value(json!([node])).unwrap(),
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut shapes = Vec::new();
        for frame in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
                time: Some(f64::from(frame) * 0.1),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let at = pos2(100.0, 100.0);
                plugin_slots::at(ui, "slot", Position::After, at, Align2::LEFT_TOP);
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        pd::test_overlay(None);
        Self { shapes }
    }

    fn of(style: Value) -> Self {
        Self::new(style, json!([]))
    }

    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let [r, g, b, _] = pd::test_colour_at(&self.shapes, pos2(x, y), PAGE).to_array();
        [r, g, b]
    }

    /// Whether the colour there is about `want`: a soft edge without the
    /// shader reaches a little way in.
    fn about(&self, x: f32, y: f32, want: [u8; 3]) -> bool {
        let shown = self.at(x, y);
        shown.iter().zip(want).all(|(a, b)| a.abs_diff(b) < 48)
    }

    /// The colours of the words, the last on top, with the offset of each
    /// copy from the words themselves.
    fn words(&self) -> Vec<(Color32, egui::Vec2)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(Color32, Pos2)>) {
            match shape {
                egui::Shape::Vec(all) => all.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => {
                    let own = t.galley.rows[0].row.visuals.mesh.vertices[0].color;
                    let own = if own == Color32::PLACEHOLDER {
                        t.fallback_color
                    } else {
                        own
                    };
                    out.push((t.override_text_color.unwrap_or(own), t.pos));
                }
                _ => {}
            }
        }
        let mut all = Vec::new();
        self.shapes.iter().for_each(|s| walk(&s.shape, &mut all));
        let at = all.last().map_or(Pos2::ZERO, |(_, at)| *at);
        all.into_iter().map(|(c, p)| (c, p - at)).collect()
    }
}

const PAGE_RGB: [u8; 3] = [40, 40, 40];
const FILL: [u8; 3] = [0x20, 0x40, 0x60];

/// An `inset` layer lies in the box over its fill: the ring and the bar
/// plugins mark a chosen item with.
#[test]
fn an_inset_shadow_lies_in_the_box() {
    let ring = Shown::of(json!({ "box-shadow": "inset 0 0 0 2px #ff0000" }));
    assert!(ring.about(101.0, 120.0, [255, 0, 0]));
    assert!(ring.about(140.0, 139.0, [255, 0, 0]));
    assert_eq!(ring.at(140.0, 120.0), FILL);
    assert_eq!(ring.at(98.0, 120.0), PAGE_RGB);
    let bar = Shown::of(json!({ "box-shadow": "inset 3px 0 0 #00ff00" }));
    assert!(bar.about(101.0, 120.0, [0, 255, 0]));
    assert_eq!(bar.at(106.0, 120.0), FILL);
    assert_eq!(bar.at(179.0, 120.0), FILL);
    // Inside the border, which stays as it is.
    let style = json!({ "box-shadow": "inset 0 0 0 2px #ff0000", "border": "4px solid #ffffff" });
    let framed = Shown::of(style);
    assert_eq!(framed.at(102.0, 120.0), [255, 255, 255]);
    assert!(framed.about(105.0, 120.0, [255, 0, 0]));
    assert_eq!(framed.at(109.0, 120.0), FILL);
}

/// Every layer is drawn, the first on top, and one without a colour takes
/// the words' own.
#[test]
fn every_layer_of_a_shadow_is_drawn() {
    let style = json!({ "color": "#ffff00", "box-shadow": "0 0 0 2px #ff0000, 0 0 0 5px" });
    let rings = Shown::of(style);
    assert_eq!(rings.at(99.0, 120.0), [255, 0, 0]);
    assert_eq!(rings.at(96.0, 120.0), [255, 255, 0]);
    assert_eq!(rings.at(93.0, 120.0), PAGE_RGB);
    assert_eq!(rings.at(140.0, 120.0), FILL);
}

/// An `outline` is a ring round the box, off its edge by its offset.
#[test]
fn an_outline_is_drawn_round_the_box() {
    let ringed = Shown::of(json!({ "outline": "2px solid #ff0000", "outline-offset": "3px" }));
    assert_eq!(ringed.at(96.0, 120.0), [255, 0, 0]);
    assert_eq!(ringed.at(98.0, 120.0), PAGE_RGB);
    assert_eq!(ringed.at(93.0, 120.0), PAGE_RGB);
    assert_eq!(ringed.at(140.0, 120.0), FILL);
    for none in [
        "none",
        "0px none",
        "0 solid #ff0000",
        "2px solid transparent",
    ] {
        assert_eq!(
            Shown::of(json!({ "outline": none })).at(99.0, 120.0),
            PAGE_RGB,
            "{none}"
        );
    }
}

/// `filter`'s colour functions change the box and what it holds, and nothing
/// under it: `brightness` below 1 laid black over what shows through a box,
/// and the others did nothing.
#[test]
fn a_filter_changes_the_boxs_own_colours() {
    let words = json!([{ "id": 2, "tag": "#text", "text": "Words" }]);
    let filtered = |filter: &str| {
        let style = json!({ "color": "#a08060", "filter": filter });
        let shown = Shown::new(style, words.clone());
        (shown.at(175.0, 135.0), shown.words()[0].0.to_array())
    };
    assert_eq!(filtered("none"), (FILL, [160, 128, 96, 255]));
    assert_eq!(filtered("blur(0)"), (FILL, [160, 128, 96, 255]));
    assert_eq!(
        filtered("brightness(1.5)"),
        ([48, 96, 144], [240, 192, 144, 255])
    );
    assert_eq!(
        filtered("brightness(50%)"),
        ([16, 32, 48], [80, 64, 48, 255])
    );
    let (grey, ink) = filtered("grayscale(1)");
    assert!(grey[0] == grey[1] && grey[1] == grey[2], "{grey:?}");
    assert!(ink[0] == ink[1] && ink[1] == ink[2], "{ink:?}");
    let clear = json!({ "background-color": "transparent", "filter": "brightness(.5)" });
    assert_eq!(Shown::of(clear).at(140.0, 120.0), PAGE_RGB);
    let half = Shown::of(json!({ "filter": "opacity(.5)" })).at(140.0, 120.0);
    assert!(
        (30..=42).contains(&half[0]) && (62..=74).contains(&half[2]),
        "{half:?}"
    );
}

/// A picture is darkened by `brightness`, which it was under the black.
#[test]
fn a_filter_darkens_a_picture() {
    let mut picture = egui::Mesh::with_texture(egui::TextureId::User(7));
    let area = Rect::from_min_size(Pos2::ZERO, vec2(10.0, 10.0));
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    picture.add_rect_with_uv(area, whole, Color32::WHITE);
    let tint = |filter: &str| {
        let mut shape = egui::Shape::mesh(picture.clone());
        let filter = pd::ShapeFilter::parse(filter, 14.0, [400.0, 300.0]).unwrap();
        filter.apply(&mut shape, egui::CornerRadius::ZERO);
        let egui::Shape::Mesh(mesh) = shape else {
            panic!("{shape:?}");
        };
        mesh.vertices[0].color.to_array()
    };
    assert_eq!(tint("blur(8px) brightness(.4)"), [102, 102, 102, 255]);
    assert_eq!(tint("brightness(1.2)"), [255, 255, 255, 255]);
    // Its own colours are not known here, so it is not made black.
    assert_eq!(tint("invert(1)"), [255, 255, 255, 255]);
    assert_eq!(tint("opacity(.5)"), [128, 128, 128, 128]);
}

/// A blurred `text-shadow` glows round the words, as the line being sung
/// does in lyrics plugins; it was left out.
#[test]
fn a_blurred_text_shadow_glows_round_the_words() {
    let words = json!([{ "id": 2, "tag": "#text", "text": "Words" }]);
    let shown = |shadow: &str| {
        let style = json!({ "color": "#ffffff", "text-shadow": shadow });
        Shown::new(style, words.clone()).words()
    };
    let crisp = shown("1px 2px 0 #ff0000, -1px 0 #00ff00");
    let red = Color32::from_rgb(255, 0, 0);
    let green = Color32::from_rgb(0, 255, 0);
    assert_eq!(
        crisp,
        [
            (green, vec2(-1.0, 0.0)),
            (red, vec2(1.0, 2.0)),
            (Color32::WHITE, egui::Vec2::ZERO),
        ]
    );
    let glow = shown("0 0 10px #ff0000");
    let (own, copies) = glow.split_last().unwrap();
    assert_eq!(own.0, Color32::WHITE);
    assert!(copies.len() > 6, "{copies:?}");
    assert!(
        copies
            .iter()
            .all(|(c, _)| c.r() > 0 && c.a() < 128 && c.b() == 0)
    );
    let reach = |x: f32| copies.iter().any(|(_, by)| by.x * x > 3.0);
    assert!(reach(1.0) && reach(-1.0), "{copies:?}");
}

/// `scrollbar-color` paints the bar and its track, and nothing else in the
/// box.
#[test]
fn a_scroll_bar_takes_its_own_colours() {
    let tall = json!([{ "id": 2, "tag": "div", "style": { "height": "200px", "width": "20px" } }]);
    let bar = |colours: &str| {
        let style = json!({ "overflow": "auto", "scrollbar-color": colours });
        let shown = Shown::new(style, tall.clone());
        let mut seen: Vec<_> = (170..180).map(|x| shown.at(x as f32, 105.0)).collect();
        seen.dedup();
        seen
    };
    assert!(bar("#ff0000 #00ff00").contains(&[255, 0, 0]));
    assert!(!bar("auto").contains(&[255, 0, 0]));
    let style = json!({ "overflow": "auto", "scrollbar-color": "#ff0000 #00ff00" });
    let shown = Shown::new(style, tall);
    assert!((170..180).any(|x| shown.at(x as f32, 138.0) == [0, 255, 0]));
}
