//! The boxes a theme gives anchors no native part paints from.
//!
//! A native part reads its anchor's style and paints its own box from it
//! (the sidebar's rows, the player bar's cards). Most of TIDAL's elements
//! have no painted part of their own: the wrappers, headers, cells and
//! stacks themes also give a fill, a border or a shadow. Those boxes are
//! painted here, for every such element at once: when a part paints its
//! anchor's layers ([`super::paint_host_layers`], an anchor look's box),
//! the boxes of the elements under it that nothing reads follow, in
//! document order, under the content the part draws after.
//!
//! An element's box is claimed once a native part took its fill, its
//! layers or its backdrop from the theme (a look's box painted or asked
//! about, a `background-color` resolved for it), and stays so: that part
//! paints the box. Reading its words' colour or its room claims nothing.
//! One whose own layers are painted here takes its own elements with it.
//!
//! The boxes are the ones last sent to the runtime, moved by as much as
//! the painting part's box moved since.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::{CornerRadius, Rect};

use super::{on, with};
use crate::luna::dom::HostTree;
use crate::luna::dom_anchors::keys;

thread_local! {
    /// The anchor whose style a native part is reading ([`super::host`]).
    static READING: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The anchors whose boxes native parts paint. Kept apart from the
    /// bridge's state: fills are resolved while that is borrowed.
    static CLAIMED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// Resolving here, not for a native part.
    static QUIET: Cell<u32> = const { Cell::new(0) };
}

/// The shell's boxes: the window's layout paints them from the theme
/// ([`super::super::theme_layout`], the palette's surfaces).
const SHELL: &[&str] = &[
    keys::FOOTER,
    keys::SIDEBAR,
    keys::HEADER,
    keys::MAIN,
    keys::BAR,
    keys::CONTENT_AREA,
    keys::HEADER_BAR,
    keys::MAIN_CONTENT,
    keys::MAIN_CONTAINER,
    keys::QUEUE_WRAPPER,
    keys::QUEUE_PANEL,
    keys::SIDEBAR_NAV,
    keys::THEME_MENU,
    keys::THEME_MENU_BOX,
    keys::THEME_SUBMENU,
];

/// While `f` runs, a fill resolved is `key`'s ([`claim`]).
pub(super) fn reading<R>(key: &str, f: impl FnOnce() -> R) -> R {
    let before = READING.with(|r| r.borrow_mut().replace(key.to_string()));
    let out = f();
    READING.with(|r| *r.borrow_mut() = before);
    out
}

/// A native part resolved the fill of the anchor it is reading.
pub(super) fn claim() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    if let Some(key) = READING.with(|r| r.borrow().clone()) {
        claim_key(&key);
    }
}

/// A native part paints `key`'s box.
pub(super) fn claim_key(key: &str) {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    CLAIMED.with(|c| {
        let mut c = c.borrow_mut();
        if !c.contains(key) {
            // Keys are the anchors' names; a session that somehow piles
            // up names starts over rather than grow.
            if c.len() > 50_000 {
                c.clear();
            }
            c.insert(key.to_string());
        }
    });
}

/// `f` with nothing it resolves claimed (a look read for its words, the
/// boxes painted here).
pub(super) fn quiet<R>(f: impl FnOnce() -> R) -> R {
    QUIET.with(|q| q.set(q.get() + 1));
    let out = f();
    QUIET.with(|q| q.set(q.get() - 1));
    out
}

fn claimed(key: &str) -> bool {
    SHELL.contains(&key) || CLAIMED.with(|c| c.borrow().contains(key))
}

/// Where each of a tree's elements is, and where its own elements end.
pub(super) struct Index {
    pos: HashMap<String, usize>,
    parent: Vec<Option<usize>>,
    /// One past the last element under this one (elements are in document
    /// order).
    end: Vec<usize>,
}

impl Index {
    fn of(tree: &HostTree) -> Self {
        let pos: HashMap<String, usize> = tree
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.key.clone(), i))
            .collect();
        let parent: Vec<Option<usize>> = tree
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                n.parent
                    .as_deref()
                    .and_then(|p| pos.get(p).copied())
                    .filter(|p| *p < i)
            })
            .collect();
        let mut end: Vec<usize> = (1..=tree.nodes.len()).collect();
        for i in (0..tree.nodes.len()).rev() {
            if let Some(p) = parent[i] {
                end[p] = end[p].max(end[i]);
            }
        }
        Self { pos, parent, end }
    }

    fn under(&self, mut i: usize, root: usize) -> bool {
        while let Some(p) = self.parent[i] {
            if p == root {
                return true;
            }
            i = p;
        }
        false
    }
}

/// What the bridge's state keeps for this.
#[derive(Default)]
pub(super) struct Underlay {
    /// The elements whose own elements were painted from them, this frame
    /// and the last.
    hooked: HashSet<String>,
    hooked_before: HashSet<String>,
    /// Painting here: what it reads is not a native part's reading.
    painting: bool,
    index: Option<(usize, Arc<Index>)>,
    /// The elements whose boxes were painted here, this frame and the
    /// last (for the looks report).
    #[cfg(any(test, feature = "demo"))]
    painted: HashSet<String>,
    #[cfg(any(test, feature = "demo"))]
    painted_before: HashSet<String>,
}

impl Underlay {
    pub(super) fn end_frame(&mut self) {
        self.hooked_before = std::mem::take(&mut self.hooked);
        #[cfg(any(test, feature = "demo"))]
        {
            self.painted_before = std::mem::take(&mut self.painted);
        }
    }

    /// For the looks report: a native part read `key`'s style, its own
    /// elements were painted from it last frame, its box was painted here.
    #[cfg(any(test, feature = "demo"))]
    pub(super) fn status(&self, key: &str) -> [bool; 3] {
        [
            claimed(key),
            self.hooked_before.contains(key),
            self.painted_before.contains(key),
        ]
    }
}

/// Paints the boxes themes give the elements under `key` that no native
/// part reads, `key`'s own box being `r` now.
pub(super) fn paint(ui: &egui::Ui, key: &str, r: Rect) {
    if !on() {
        return;
    }
    let boxes = with(|s| {
        if s.underlay.painting
            || s.overlay.hosts.is_empty()
            || !s.underlay.hooked.insert(key.to_string())
        {
            return None;
        }
        let tree = s.sent.clone()?;
        let id = Arc::as_ptr(&tree) as usize;
        let index = match &s.underlay.index {
            Some((at, index)) if *at == id => index.clone(),
            _ => {
                let index = Arc::new(Index::of(&tree));
                s.underlay.index = Some((id, index.clone()));
                index
            }
        };
        let root = *index.pos.get(key)?;
        let moved = tree.nodes[root].rect.map_or(egui::Vec2::ZERO, |b| {
            egui::vec2(r.left() - b[0], r.top() - b[1])
        });
        let mut boxes = Vec::new();
        let mut i = root + 1;
        while i < index.end[root] {
            let node = &tree.nodes[i];
            if !index.under(i, root) {
                i += 1;
                continue;
            }
            if s.underlay.hooked_before.contains(&node.key) {
                i = index.end[i].max(i + 1);
                continue;
            }
            if let Some(b) = node.rect
                && !claimed(&node.key)
                && s.overlay.hosts.contains_key(&node.key)
            {
                boxes.push((
                    node.key.clone(),
                    Rect::from_min_size(egui::pos2(b[0], b[1]) + moved, egui::vec2(b[2], b[3])),
                ));
            }
            i += 1;
        }
        (!boxes.is_empty()).then_some(boxes)
    });
    let Some(boxes) = boxes else {
        return;
    };
    with(|s| s.underlay.painting = true);
    for (key, r) in boxes {
        let look = quiet(|| super::anchor_look(&key).filter(|l| l.paints_box()));
        if let Some(look) = look
            && r.is_positive()
        {
            quiet(|| super::paint_look(ui, &key, &look, r, CornerRadius::ZERO));
            #[cfg(any(test, feature = "demo"))]
            with(|s| s.underlay.painted.insert(key.clone()));
        }
    }
    with(|s| s.underlay.painting = false);
}
