//! The plugin elements under the pointer: which one is on top (what a click
//! goes to and `:hover` follows), and where each was drawn.

use egui::{Pos2, Rect};
use serde_json::{Value, json};

/// An element the pointer is over, and what is listened for on it.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub id: u64,
    /// The box it was drawn in.
    pub rect: Rect,
    pub moves: bool,
    pub pointer_press: bool,
    pub mouse_press: bool,
    /// The clicks heard on it: a plain one, a double one, a right one.
    pub clicks: [bool; 3],
    /// It does or shows something of its own under the pointer: a field, a
    /// button, a hand.
    pub control: bool,
    /// It has a `title`.
    pub titled: bool,
}

/// One frame's, in the order they were done: an element after what it holds.
/// Beside each, the place of the one on top in it: the element itself, or
/// the top of the last child drawn, which lies over the others.
#[derive(Clone, Debug, Default)]
pub struct UnderPointer(Vec<(Hit, usize)>);

impl UnderPointer {
    /// How many there are: what an element holds is what comes after the
    /// number as it starts to draw.
    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// `hit` is drawn, with all that came after `before` inside it.
    pub fn push(&mut self, before: usize, hit: Hit) {
        let top = match self.0.last() {
            Some((_, top)) if self.0.len() > before => *top,
            _ => self.0.len(),
        };
        self.0.push((hit, top));
    }

    /// The element on top of what was drawn last.
    pub fn top(&self) -> Option<Hit> {
        let (_, top) = self.0.last()?;
        Some(self.0[*top].0)
    }

    /// The element on top in `id`, if that is what was drawn last.
    pub fn top_in(&self, id: u64) -> Option<Hit> {
        self.top()
            .filter(|_| self.0.last().is_some_and(|(h, _)| h.id == id))
    }

    /// Whether the pointer is on something `such` in the element drawn last:
    /// the one on top, or one that holds it. `before`: as in [`Self::push`].
    pub fn inside(&self, before: usize, such: impl Fn(&Hit) -> bool) -> bool {
        let Some(((_, top), held)) = self.0.get(before..).and_then(|e| e.split_last()) else {
            return false;
        };
        held.iter().any(|(h, t)| t == top && such(h))
    }

    /// What the `hover` event says: where the pointer is, for the events it
    /// fires crossing from element to element, and the boxes their
    /// listeners may ask for.
    pub fn hover(&self, ctx: &egui::Context, pos: Option<Pos2>) -> Value {
        let Some(p) = pos else {
            return Value::Null;
        };
        let m = ctx.input(|i| i.modifiers);
        let boxes: Vec<Value> = self
            .0
            .iter()
            .map(|(h, _)| {
                let r = h.rect;
                json!([h.id, r.min.x, r.min.y, r.width(), r.height()])
            })
            .collect();
        json!({
            "clientX": p.x, "clientY": p.y, "pageX": p.x, "pageY": p.y,
            "screenX": p.x, "screenY": p.y, "button": 0,
            "buttons": super::buttons_held(ctx),
            "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
            "boxes": boxes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws `tree` as the renderer does: what an element holds first.
    fn draw(under: &mut UnderPointer, tree: &Value) {
        let before = under.count();
        for child in tree[1].as_array().into_iter().flatten() {
            draw(under, child);
        }
        under.push(
            before,
            Hit {
                id: tree[0].as_u64().unwrap(),
                rect: Rect::ZERO,
                moves: false,
                pointer_press: false,
                mouse_press: false,
                clicks: [false; 3],
                control: false,
                titled: false,
            },
        );
    }

    fn top(trees: &[Value]) -> Option<u64> {
        let mut under = UnderPointer::default();
        for t in trees {
            draw(&mut under, t);
        }
        under.top().map(|h| h.id)
    }

    /// A browser gives the pointer to what was painted last: a cover over a
    /// picture, not the picture; and inside an element to its last child.
    #[test]
    fn the_one_on_top_is_the_last_drawn() {
        assert_eq!(top(&[]), None);
        assert_eq!(top(&[json!([1])]), Some(1));
        assert_eq!(top(&[json!([1, [[2, [[3]]]]])]), Some(3));
        // A card with a picture and a cover over it.
        assert_eq!(top(&[json!([1, [[2], [3]]])]), Some(3));
        assert_eq!(top(&[json!([1, [[2, [[4], [5]]], [3, [[6]]]]])]), Some(6));
        // Two of a page's elements, one over the other.
        assert_eq!(top(&[json!([1, [[2]]]), json!([3])]), Some(3));
    }

    /// Enter presses a button the pointer is not over: what is on top of
    /// another element has nothing to do with it.
    #[test]
    fn what_is_on_top_in_an_element_is_in_it() {
        let mut under = UnderPointer::default();
        draw(&mut under, &json!([1, [[2]]]));
        assert_eq!(under.top_in(1).map(|h| h.id), Some(2));
        assert!(under.top_in(7).is_none());
    }
}
