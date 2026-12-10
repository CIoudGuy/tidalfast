//! A report of every anchor's resolved look, for comparing a theme in
//! Tidalfast with the same theme on TIDAL's page in a browser
//! (`--demo-dump-looks`). Development builds only: nothing here is drawn.
//!
//! For each node of the anchor tree last sent to the runtime: its key,
//! parent, tag, attributes and box (to find the same element in TIDAL's
//! page), the cascade's resolved style for it (the overlay's values, as
//! written), and the [`AnchorLook`] native parts paint from, with colours as
//! unmultiplied `[r, g, b, a]` and lengths in points.

use egui::Color32;
use serde_json::{Map, Value, json};

use super::anchor_look::{AnchorLook, look_of};
use super::{on, with};
use crate::luna::dom::HostTree;

/// Writes [`dump_looks`] to `path` with what this pass paints
/// ([`paint_runs`]), at the end of the pass a shot is taken of
/// (`--demo-dump-looks`, a dev script's `shot`).
pub fn write_looks(path: &std::path::Path, ctx: &egui::Context) {
    let Some(mut report) = dump_looks() else {
        log::error!("no anchor tree yet, {} not written", path.display());
        return;
    };
    if let Some(o) = report.as_object_mut() {
        o.insert("paint".into(), paint_runs(ctx));
    }
    let text = serde_json::to_string_pretty(&report).unwrap_or_default();
    match std::fs::write(path, text) {
        Ok(()) => log::info!("wrote the anchors' looks to {}", path.display()),
        Err(error) => log::error!("could not write {}: {error}", path.display()),
    }
}

/// The report for the tree last sent to the runtime, or `None` before one
/// was sent.
pub fn dump_looks() -> Option<Value> {
    let tree = with(|s| s.sent.clone())?;
    Some(looks_report(&tree))
}

/// The report for `tree` under the overlay in place now.
pub fn looks_report(tree: &HostTree) -> Value {
    let luna = on();
    let nodes: Vec<Value> = tree
        .nodes
        .iter()
        .map(|n| {
            let mut o = Map::new();
            o.insert("key".into(), json!(n.key));
            o.insert("parent".into(), json!(n.parent));
            o.insert("tag".into(), json!(n.tag));
            o.insert(
                "attrs".into(),
                Value::Object(
                    n.attrs
                        .iter()
                        .map(|(k, v)| (k.to_string(), json!(v)))
                        .collect(),
                ),
            );
            if let Some(r) = &n.rect {
                o.insert("rect".into(), json!(r));
            }
            if luna {
                let [read, hooked, painted] = with(|s| s.underlay.status(&n.key));
                o.insert("under".into(), json!([read, hooked, painted]));
            }
            if luna {
                with(|s| {
                    let Some(h) = s.overlay.hosts.get(&n.key) else {
                        return;
                    };
                    if !h.classes.is_empty() {
                        o.insert("classes_added".into(), json!(h.classes));
                    }
                    if !h.removed.is_empty() {
                        o.insert("classes_removed".into(), json!(h.removed));
                    }
                    if !h.style.is_empty() {
                        o.insert("style".into(), set_only(&h.style));
                    }
                    if let Some(b) = &h.before {
                        o.insert("before".into(), set_only(b));
                    }
                    if let Some(a) = &h.after {
                        o.insert("after".into(), set_only(a));
                    }
                    if h.hidden() {
                        o.insert("hidden".into(), json!(true));
                    }
                    // TIDAL's queue glass is drawn natively, and only while
                    // the theme's rules left it in place.
                    if n.key == crate::luna::dom_anchors::keys::QUEUE_PANEL {
                        o.insert("glass".into(), json!(h.glass));
                    }
                    if let Some(look) = look_of(h, &s.vars, s.frame.viewport) {
                        let rect = n.rect.map(|[x, y, w, h]| {
                            egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
                        });
                        o.insert("look".into(), look_json_in(&look, rect));
                    }
                });
            }
            Value::Object(o)
        })
        .collect();
    json!({
        "luna": luna,
        "path": tree.path,
        "viewport": tree.viewport,
        "light": tree.light,
        "nodes": nodes,
    })
}

/// What the window paints this pass, for comparing pixels with TIDAL's page:
/// each row of words (its line box and ink box in window points, cut to its
/// clip, its colour and its text) and each picture (a textured shape's box),
/// in paint order. Called at the end of the pass the shot is taken of.
pub fn paint_runs(ctx: &egui::Context) -> Value {
    let mut layers = vec![egui::LayerId::background()];
    ctx.memory(|m| layers.extend(m.layer_ids()));
    let mut seen = std::collections::HashSet::new();
    layers.retain(|l| seen.insert(*l));
    let mut runs = Runs::default();
    ctx.graphics(|g| {
        for layer in &layers {
            for clipped in g.get(*layer).into_iter().flat_map(|l| l.all_entries()) {
                runs.collect(&clipped.shape, clipped.clip_rect);
            }
        }
    });
    json!({
        "pixels_per_point": ctx.pixels_per_point(),
        "text": runs.text,
        "images": runs.images,
    })
}

#[derive(Default)]
struct Runs {
    text: Vec<Value>,
    images: Vec<Value>,
}

impl Runs {
    fn collect(&mut self, shape: &egui::Shape, clip: egui::Rect) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for s in shapes {
                    self.collect(s, clip);
                }
            }
            egui::Shape::Text(t) => {
                for row in &t.galley.rows {
                    let Some(first) = row.row.glyphs.first() else {
                        continue;
                    };
                    let at = t.pos.to_vec2();
                    let line = row.rect().translate(at).intersect(clip);
                    if !line.is_positive() {
                        continue;
                    }
                    let ink = row
                        .row
                        .visuals
                        .mesh_bounds
                        .translate(at + row.pos.to_vec2())
                        .intersect(clip);
                    let vertex = row
                        .row
                        .visuals
                        .mesh
                        .vertices
                        .get(first.first_vertex as usize);
                    let mut colour = vertex.map_or(t.fallback_color, |v| v.color);
                    if colour == Color32::PLACEHOLDER {
                        colour = t.fallback_color;
                    }
                    if let Some(c) = t.override_text_color {
                        colour = c;
                    }
                    self.text.push(json!({
                        "line": [line.min.x, line.min.y, line.max.x, line.max.y],
                        "ink": [ink.min.x, ink.min.y, ink.max.x, ink.max.y],
                        "color": rgba(colour.gamma_multiply(t.opacity_factor)),
                        "text": row.row.text(),
                    }));
                }
            }
            _ if shape.texture_id() != egui::TextureId::default() => {
                let r = shape.visual_bounding_rect().intersect(clip);
                if r.is_positive() {
                    self.images
                        .push(json!([r.min.x, r.min.y, r.max.x, r.max.y]));
                }
            }
            _ => {}
        }
    }
}

/// A style's set properties only.
fn set_only(style: &crate::luna::dom::Style) -> Value {
    match json!(style) {
        Value::Object(o) => Value::Object(o.into_iter().filter(|(_, v)| !v.is_null()).collect()),
        other => other,
    }
}

fn rgba(c: Color32) -> Value {
    json!(c.to_srgba_unmultiplied())
}

/// The look's set fields, by the CSS property each comes from, with lazy
/// percentage / `calc()` `border-radius` and `translate` resolved against
/// `rect` when available.
fn look_json_in(l: &AnchorLook, rect: Option<egui::Rect>) -> Value {
    let mut o = Map::new();
    if let Some(c) = l.fill {
        o.insert("background-color".into(), rgba(c));
    }
    if l.layers {
        o.insert("layers".into(), json!(true));
    }
    if let Some(r) = rect.filter(|_| l.corners_spec.is_some()) {
        let c = l.corners_for(r, egui::CornerRadius::ZERO);
        o.insert("border-radius".into(), json!([c.nw, c.ne, c.se, c.sw]));
    } else if let Some(c) = l.corners {
        // CSS order: top-left, top-right, bottom-right, bottom-left.
        o.insert("border-radius".into(), json!([c.nw, c.ne, c.se, c.sw]));
    }
    if let Some(bs) = l.sides_styled {
        o.insert("border-width".into(), json!(bs.widths));
        if let Some((_, c)) = bs.uniform_color_solid() {
            o.insert("border-color".into(), rgba(c));
        } else {
            o.insert(
                "border-color".into(),
                json!(bs.colors.map(|c| c.to_srgba_unmultiplied())),
            );
        }
    } else if let Some((widths, c)) = l.sides {
        o.insert("border-width".into(), json!(widths));
        o.insert("border-color".into(), rgba(c));
    }
    if l.border_image.is_some() {
        o.insert("border-image".into(), json!(true));
    }
    if let Some(first_outer) = l.box_shadows.iter().find(|s| !s.inset) {
        o.insert(
            "box-shadow".into(),
            json!({
                "offset": [first_outer.offset_x, first_outer.offset_y],
                "blur": first_outer.blur,
                "spread": first_outer.spread,
                "color": rgba(first_outer.color),
            }),
        );
    } else if let Some(s) = l.shadow {
        o.insert(
            "box-shadow".into(),
            json!({ "offset": s.offset, "blur": s.blur, "spread": s.spread, "color": rgba(s.color) }),
        );
    }
    if let Some(first_inset) = l.box_shadows.iter().find(|s| s.inset) {
        o.insert(
            "box-shadow-inset".into(),
            json!({
                "offset": [first_inset.offset_x, first_inset.offset_y],
                "blur": first_inset.blur,
                "spread": first_inset.spread,
                "color": rgba(first_inset.color),
            }),
        );
    } else if let Some((c, blur, spread)) = l.glow {
        o.insert(
            "box-shadow-inset".into(),
            json!({ "offset": [0.0, 0.0], "blur": blur, "spread": spread, "color": rgba(c) }),
        );
    }
    if !l.box_shadows.is_empty() {
        let all: Vec<Value> = l
            .box_shadows
            .iter()
            .map(|s| {
                json!({
                    "inset": s.inset,
                    "offset": [s.offset_x, s.offset_y],
                    "blur": s.blur,
                    "spread": s.spread,
                    "color": rgba(s.color),
                })
            })
            .collect();
        o.insert("box-shadows".into(), Value::Array(all));
    }
    if let Some(v) = l.opacity {
        o.insert("opacity".into(), json!(v));
    }
    if let Some(c) = l.text {
        o.insert("color".into(), rgba(c));
    }
    if l.text_inherits {
        o.insert("color-inherits".into(), json!(true));
    }
    if let Some(c) = l.icon {
        o.insert("fill".into(), rgba(c));
    }
    if let Some(v) = l.font_size {
        o.insert("font-size".into(), json!(v));
    }
    if let Some(v) = l.font_weight {
        o.insert("font-weight".into(), json!(v));
    }
    if let Some(v) = l.uppercase {
        o.insert("text-transform".into(), json!(v));
    }
    if let Some(p) = l.padding {
        o.insert("padding".into(), json!(p));
    }
    if let Some(v) = l.scale {
        o.insert("scale".into(), json!(v));
    }
    let translate = rect.map_or(l.translate, |r| l.translate_for(r));
    if translate != egui::Vec2::ZERO {
        o.insert("translate".into(), json!([translate.x, translate.y]));
    }
    Value::Object(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luna::dom::{DomOverlay, HostOverride, Style};
    use crate::luna::dom_anchors::{self, keys};

    /// Each anchor comes out with what finds it in TIDAL's page (tag and
    /// attributes) and with the look a theme gives it, resolved; an anchor
    /// no rule reaches has no look.
    #[test]
    fn the_report_holds_each_anchors_markup_and_resolved_look() {
        let tree = dom_anchors::build(&dom_anchors::sample_frame());
        let mut overlay = DomOverlay::default();
        overlay.vars.insert("--pill".into(), "#102030".into());
        overlay.hosts.insert(
            keys::FOOTER.into(),
            HostOverride {
                style: Style {
                    background_color: Some("var(--pill)".into()),
                    border_radius: Some("1rem".into()),
                    color: Some("rgb(250, 240, 230)".into()),
                    font_weight: Some("700".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::test_overlay(Some(overlay));
        let report = looks_report(&tree);
        super::super::test_overlay(None);

        assert_eq!(report["luna"], json!(true));
        let nodes = report["nodes"].as_array().expect("nodes");
        let node = |key: &str| {
            nodes
                .iter()
                .find(|n| n["key"] == json!(key))
                .unwrap_or_else(|| panic!("no node {key}"))
        };
        let footer = node(keys::FOOTER);
        assert_eq!(footer["attrs"]["id"], json!("footerPlayer"));
        let look = &footer["look"];
        assert_eq!(look["background-color"], json!([16, 32, 48, 255]));
        assert_eq!(look["border-radius"], json!([14, 14, 14, 14]));
        assert_eq!(look["color"], json!([250, 240, 230, 255]));
        assert_eq!(look["font-weight"], json!(700));
        assert_eq!(footer["style"]["background-color"], json!("var(--pill)"));
        assert!(footer["style"].get("color").is_some());
        assert!(
            footer["style"].get("padding").is_none(),
            "only the properties a rule sets"
        );
        assert!(node(keys::PLAY).get("look").is_none());
    }

    /// The paint report holds each row of words where it is painted, with
    /// its colour and text, and pictures by their box.
    #[test]
    fn the_paint_report_holds_rows_of_words_and_pictures() {
        let ctx = egui::Context::default();
        let mut report = Value::Null;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter().text(
                egui::pos2(40.0, 30.0),
                egui::Align2::LEFT_TOP,
                "Shuffle",
                egui::FontId::proportional(14.0),
                Color32::from_rgb(250, 20, 30),
            );
            ui.painter().image(
                egui::TextureId::User(7),
                egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(48.0, 48.0)),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            report = paint_runs(ui.ctx());
        });
        output.textures_delta.clear();
        let text = report["text"].as_array().expect("text");
        let run = text
            .iter()
            .find(|t| t["text"] == json!("Shuffle"))
            .expect("the words' row");
        assert_eq!(run["color"], json!([250, 20, 30, 255]));
        let line = run["line"].as_array().expect("line");
        assert_eq!(line[0], json!(40.0));
        assert_eq!(line[1], json!(30.0));
        let ink = run["ink"].as_array().expect("ink");
        assert!(ink[2].as_f64() > Some(41.0) && ink[3].as_f64() > Some(31.0));
        assert_eq!(report["images"], json!([[100.0, 100.0, 148.0, 148.0]]));
    }

    #[test]
    fn look_dump_preserves_full_inset_shadows_and_resolves_lazy_percent_fields() {
        let mut tree = dom_anchors::build(&dom_anchors::sample_frame());
        if let Some(footer) = tree.nodes.iter_mut().find(|n| n.key == keys::FOOTER) {
            footer.rect = Some([0.0, 700.0, 200.0, 100.0]);
        }
        let mut overlay = DomOverlay::default();
        overlay.hosts.insert(
            keys::FOOTER.into(),
            HostOverride {
                style: Style {
                    border_radius: Some("25%".into()),
                    transform: Some("translate(10%, -20%)".into()),
                    box_shadow: Some(
                        "inset 4px -6px 12px 2px #ff0000, inset 0 2px 8px 0 #00ff00".into(),
                    ),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::test_overlay(Some(overlay));
        let report = looks_report(&tree);
        super::super::test_overlay(None);

        let nodes = report["nodes"].as_array().expect("nodes");
        let footer = nodes
            .iter()
            .find(|n| n["key"] == json!(keys::FOOTER))
            .expect("footer");
        let look = &footer["look"];
        assert_eq!(look["border-radius"], json!([25, 25, 25, 25]));
        assert_eq!(look["translate"], json!([20.0, -20.0]));
        assert_eq!(look["box-shadow-inset"]["offset"], json!([4.0, -6.0]));
        assert_eq!(look["box-shadow-inset"]["blur"], json!(12.0));
        assert_eq!(look["box-shadow-inset"]["spread"], json!(2.0));
        assert_eq!(look["box-shadows"].as_array().map(Vec::len), Some(2));
    }
}
