//! Elements a plugin nests deeper than the UI can draw: what it is sent stays
//! readable for it, and shallow enough for the stack of the main thread.

use std::collections::HashSet;
use std::sync::Arc;

use super::dom::{DomOverlay, VNode};
use super::dom_tests::{finish, overlay_until, start, tree};
use crate::ui::{plugin_dom as pd, plugin_slots};

/// `nest(levels, leaf)`: `leaf` in as many boxes, each in another way of
/// laying out what is in it.
const NEST: &str = r##"
const LOOKS = [
	"padding: 0 1px",
	"display: flex; gap: 1px",
	"display: grid",
	"position: relative; overflow: hidden; border-radius: 2px",
	"display: flex; flex-direction: column",
	"max-height: 400px; overflow-y: auto",
	"transform: translateX(1px)",
	"opacity: 0.99",
];
const nest = (levels, leaf) => {
	const top = document.createElement("div");
	let at = top;
	for (let i = 1; i < levels; i++) {
		at.style.cssText = LOOKS[i % LOOKS.length];
		at = at.appendChild(document.createElement("div"));
	}
	at.append(leaf);
	return top;
};
const over = (id, inside) => {
	const box = document.createElement("div");
	box.id = id;
	box.style.cssText = "position: fixed; left: 40px; top: 40px; width: 600px; height: 400px; background: #224; color: #fff";
	box.append(inside);
	document.body.append(box);
	return box;
};
"##;

fn nodes(o: &DomOverlay) -> impl Iterator<Item = &VNode> {
    o.injected.iter().flat_map(|i| &i.nodes)
}

fn says(node: &VNode, words: &str) -> bool {
    node.text.as_deref() == Some(words) || node.children.iter().any(|c| says(c, words))
}

fn shows(o: &DomOverlay, words: &str) -> bool {
    nodes(o).any(|n| says(n, words))
}

fn height(node: &VNode) -> usize {
    1 + node.children.iter().map(height).max().unwrap_or(0)
}

fn fonts() -> egui::Context {
    let ctx = egui::Context::default();
    crate::theme::install_plugin_fonts(&ctx, &[], None);
    ctx
}

/// The words the UI paints of `overlay` in the third frame, drawn on a
/// thread with the stack the main thread has.
fn painted(overlay: Arc<DomOverlay>) -> HashSet<String> {
    fn words(shape: &egui::Shape, out: &mut HashSet<String>) {
        match shape {
            egui::Shape::Text(t) => {
                out.insert(t.galley.text().to_string());
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| words(s, out)),
            _ => {}
        }
    }
    let draw = move || {
        pd::test_overlay(Some((*overlay).clone()));
        pd::test_viewport([800.0, 600.0]);
        let ctx = fonts();
        let mut out = HashSet::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..egui::RawInput::default()
            };
            let mut frame = ctx.run_ui(input, |ui| plugin_slots::floating(ui));
            frame.textures_delta.clear();
            out.clear();
            frame.shapes.iter().for_each(|s| words(&s.shape, &mut out));
        }
        out
    };
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(draw)
        .unwrap()
        .join()
        .unwrap()
}

/// The JSON reader takes 127 levels, two for each element: a page nested
/// deeper was refused as a whole, and with it whatever any plugin showed
/// from then on.
#[test]
fn a_page_nested_too_deep_keeps_its_words() {
    let (luna, _host, dir) = start(&format!(
        r##"{NEST}
over("beside", "beside");
over("deep", nest(300, "the deepest"));
setTimeout(() => over("later", "later"), 300);
"##
    ));
    luna.sync_dom(tree());
    let o = overlay_until(&luna, 20, |o| {
        ["beside", "the deepest", "later"]
            .iter()
            .all(|w| shows(o, w))
    });
    let drawn = painted(o.clone());
    for w in ["beside", "the deepest", "later"] {
        assert!(drawn.contains(w), "{w}: {drawn:?}");
    }
    finish(luna, dir);
}

/// The overlay is copied with every change a plugin makes to it, all the
/// elements in it too: the styles hardly any of them has are not part of it.
#[test]
fn an_element_is_little_larger_than_its_style() {
    let (element, style) = (size_of::<VNode>(), size_of::<super::dom::Style>());
    assert!(element < style + 512, "{element} against {style}");
}

/// What was built for a box is used again where the box has not changed: not
/// when it is now inside so many others that it no longer fits.
#[test]
fn a_box_moved_into_a_deep_one_is_drawn_there() {
    let (luna, _host, dir) = start(&format!(
        r##"{NEST}
const part = nest(40, "the part");
over("first", part);
const room = document.createElement("div");
over("second", nest(40, room));
const back = document.createElement("div");
over("third", back);
setTimeout(() => room.append(part), 600);
setTimeout(() => (back.append(part), back.append("moved back")), 1800);
"##
    ));
    luna.sync_dom(tree());
    let part_in = |o: &DomOverlay| nodes(o).filter(|n| says(n, "the part")).map(height).max();
    let first = overlay_until(&luna, 20, |o| part_in(o).is_some());
    let own = part_in(&first).unwrap();
    assert!((41..=44).contains(&own), "{own}");
    let moved = overlay_until(&luna, 20, |o| part_in(o).is_some_and(|h| h > own + 5));
    assert!(painted(moved).contains("the part"));
    // Out of there it is whole again.
    let back = overlay_until(&luna, 20, |o| shows(o, "moved back"));
    assert_eq!(part_in(&back), Some(own + 1));
    finish(luna, dir);
}
