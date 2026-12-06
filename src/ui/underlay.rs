//! The boxes a theme gives anchors no native part paints from.
//!
//! A native part reads its anchor's style and paints its own box from it
//! (the sidebar's rows, the player bar's cards). Most of TIDAL's elements
//! have no painted part of their own: the wrappers, headers, cells and
//! stacks themes also give a fill, a border or a shadow. Those boxes are
//! painted here, for every such element at once, at the end of the pass,
//! where the elements were drawn in it.
//!
//! An element's box is claimed once a native part took its fill, its
//! layers or its backdrop from the theme (a look's box painted or asked
//! about, a `background-color` resolved for it), and stays so: that part
//! paints the box. Reading its words' colour or its room claims nothing.
//!
//! An element a theme hides (`display: none`, `visibility: hidden`) hides
//! what it holds. A native part that asks ([`super::shown`]) draws
//! nothing; what a part drew inside a hidden element without asking is
//! taken out of the pass here, so hiding works on every element.
//!
//! An element a theme moves or scales (`transform`, `scale`, `translate`,
//! also on the way through a transition or an animation) is moved with
//! what it holds: what the pass drew inside its box, its own painted box
//! included, is transformed about the box's origin. A part that applies
//! its anchor's transform itself claims it. Where the pointer acts stays
//! where the part is laid out.
//!
//! An element a theme filters (`filter: brightness() saturate()
//! hue-rotate() contrast() sepia() invert() grayscale() opacity()`) has
//! the colours of what the pass drew inside its box filtered, its own
//! painted box included: flat colours and words exactly, a picture by the
//! tint the filter makes of white (its brightness; a picture's own hues
//! are the part's to filter). A part that filters its anchor itself
//! claims it. `blur()` and `drop-shadow()` are not drawn here.
//!
//! An element a theme gives a `color` whose words no native part colours
//! from the theme has them coloured here: the words the pass drew in the
//! element's box and in no smaller element's, where the element holds no
//! other element (the words are its own: in an element that holds others
//! they belong to one of those, which TIDAL may colour itself). The
//! cascade says whether the theme's colour wins over TIDAL's own for that
//! element; a part that reads its anchor's colour claims the words.
//!
//! An icon (`svg`) a theme colours (its `fill` or `color`, or the `fill`
//! of what it holds) that no native part colours from the theme has what
//! the pass drew in its box drawn in that colour, each shape keeping its
//! own opacity. A part that reads the icon's colour claims it.
//!
//! What these passes take out, filter or move is what was drawn in the
//! element's box by its own part, by one it is in or by one inside it:
//! what another part drew in its own box over the element (the player bar
//! over the page's list) is that part's, and stays. And what was drawn
//! there belongs to the smallest element whose box holds it: an element
//! as large as the view behind the rest (TIDAL's blurred now-playing
//! backdrop) holds only what lies in no smaller element beside it, not
//! the cover, tabs and lyrics drawn over it.
//!
//! An element a theme moves that no part lays out by the theme's padding
//! (a part that reads the padding claims it) is laid out by the theme
//! too: its left and top margin move the box, and its border and
//! padding there move what it holds farther, the box drawn round that.
//!
//! A `::before` or `::after` with a place of its own (`position:
//! absolute` or `fixed` with its sides or size) on an element no part
//! paints is a box of its own there, not a layer over the whole element:
//! one a theme makes (`content`), and one of TIDAL's own that a theme
//! restyles, which keeps what TIDAL gives it (`luna::tidal_pseudo`) where
//! the theme says nothing. What a theme moves such a box by moves the box
//! alone.
//!
//! A box goes under its element's content and over what lies behind the
//! element, as the page's own boxes do: before the first thing the pass
//! drew inside the element's box, else after the last thing drawn round
//! it. It is drawn in the layer of the nearest part above it that painted
//! its own theme layers (a menu's elements in the menu's layer), else in
//! the window's.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use egui::{CornerRadius, LayerId, Rect};

use super::{on, with};
use crate::luna::dom::HostTree;
use crate::luna::dom_anchors::keys;

thread_local! {
    /// The anchor whose style a native part is reading ([`super::host`]).
    static READING: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The anchors whose boxes native parts paint. Kept apart from the
    /// bridge's state: fills are resolved while that is borrowed.
    static CLAIMED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The anchors whose background fill alone native parts read (their
    /// borders and layers may still need painting at the end of the pass).
    static CLAIMED_FILL: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The anchors whose borders native parts already paint.
    static CLAIMED_BORDERS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The anchors whose words native parts colour from the theme.
    static WORDS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The anchors whose `filter` native parts apply.
    static FILTERED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The filter being applied to shapes ([`filter_shape`]).
    static FILTER: RefCell<Option<(Option<crate::css_filter::ColorFilter>, f32)>> =
        const { RefCell::new(None) };
    /// The anchors whose transform native parts apply.
    static MOVED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The anchors native parts lay out by the theme's padding.
    static LAID: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The colour being given to an icon's shapes ([`icon_color`]).
    static ICON: Cell<egui::Color32> = const { Cell::new(egui::Color32::TRANSPARENT) };
    /// Resolving here, not for a native part.
    static QUIET: Cell<u32> = const { Cell::new(0) };
    /// Painting an unclaimed element's box.
    static PAINTING: Cell<bool> = const { Cell::new(false) };
}

/// An unclaimed element's box is being painted. Its `::before` and
/// `::after` are drawn only where the theme makes them (`content`): one
/// TIDAL makes and a theme recolours (the tabs' underline) has TIDAL's
/// place and size, which only its own part knows.
pub(super) fn painting() -> bool {
    PAINTING.with(Cell::get)
}

/// The shell's boxes: the window's layout paints them from the theme
/// ([`super::super::theme_layout`], the palette's surfaces).
const SHELL: &[&str] = &[
    keys::FOOTER,
    keys::SIDEBAR,
    keys::HEADER,
    keys::MAIN,
    keys::BAR,
    keys::MAIN_CONTAINER,
    keys::QUEUE_PANEL,
    keys::SIDEBAR_NAV,
    keys::THEME_MENU,
    keys::THEME_MENU_BOX,
    keys::THEME_SUBMENU,
];

/// A native part resolved the fill of the anchor it is reading (without
/// necessarily painting its borders or box layers).
pub(super) fn claim_fill() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    if let Some(key) = READING.with(|r| r.borrow().clone()) {
        CLAIMED_FILL.with(|c| {
            let mut c = c.borrow_mut();
            if !c.contains(&key) {
                if c.len() > 50_000 {
                    c.clear();
                }
                c.insert(key);
            }
        });
    }
}

/// A native part already paints `key`'s borders.
pub(super) fn claim_border_of(key: &str) {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    CLAIMED_BORDERS.with(|c| {
        let mut c = c.borrow_mut();
        if !c.contains(key) {
            if c.len() > 50_000 {
                c.clear();
            }
            c.insert(key.to_string());
        }
    });
}

fn fill_claimed(key: &str) -> bool {
    CLAIMED_FILL.with(|c| c.borrow().contains(key))
}

fn border_claimed(key: &str) -> bool {
    SHELL.contains(&key)
        || CLAIMED.with(|c| c.borrow().contains(key))
        || CLAIMED_BORDERS.with(|c| c.borrow().contains(key))
}

/// A native part resolved the fill of the anchor it is reading.
#[allow(dead_code)]
pub(super) fn claim() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    if let Some(key) = READING.with(|r| r.borrow().clone()) {
        claim_key(&key);
    }
}

/// While `f` runs, a fill resolved is `key`'s ([`claim_fill`]).
pub(super) fn reading<R>(key: &str, f: impl FnOnce() -> R) -> R {
    let before = READING.with(|r| r.borrow_mut().replace(key.to_string()));
    let out = f();
    READING.with(|r| *r.borrow_mut() = before);
    out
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

/// A native part lays `key` out by the theme's padding.
pub(super) fn claim_layout_of(key: &str) {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    LAID.with(|c| {
        let mut c = c.borrow_mut();
        if !c.contains(key) {
            if c.len() > 50_000 {
                c.clear();
            }
            c.insert(key.to_string());
        }
    });
}

/// A native part resolved the padding of the anchor it is reading.
pub(super) fn claim_layout() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    if let Some(key) = READING.with(|r| r.borrow().clone()) {
        claim_layout_of(&key);
    }
}

fn layout_claimed(key: &str) -> bool {
    SHELL.contains(&key) || LAID.with(|c| c.borrow().contains(key))
}

/// A native part moves or scales `key`'s box as the theme transforms it.
pub(super) fn claim_transform_of(key: &str) {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    MOVED.with(|c| {
        let mut c = c.borrow_mut();
        if !c.contains(key) {
            if c.len() > 50_000 {
                c.clear();
            }
            c.insert(key.to_string());
        }
    });
}

/// A native part resolved the transform of the anchor it is reading.
pub(super) fn claim_transform() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    if let Some(key) = READING.with(|r| r.borrow().clone()) {
        claim_transform_of(&key);
    }
}

/// A native part colours `key`'s words from the theme.
pub(super) fn claim_words_of(key: &str) {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    WORDS.with(|c| {
        let mut c = c.borrow_mut();
        if !c.contains(key) {
            if c.len() > 50_000 {
                c.clear();
            }
            c.insert(key.to_string());
        }
    });
}

/// A native part resolved the `color` of the anchor it is reading.
pub(super) fn claim_words() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    if let Some(key) = READING.with(|r| r.borrow().clone()) {
        claim_words_of(&key);
    }
}

fn words_claimed(key: &str) -> bool {
    SHELL.contains(&key) || WORDS.with(|c| c.borrow().contains(key))
}

/// The words in `shape` take `color`.
fn colour_words(shape: &mut egui::Shape, color: egui::Color32) {
    match shape {
        egui::Shape::Text(t) => t.override_text_color = Some(color),
        egui::Shape::Vec(all) => all.iter_mut().for_each(|s| colour_words(s, color)),
        _ => {}
    }
}

/// `shape` is words and nothing else.
fn words(shape: &egui::Shape) -> bool {
    match shape {
        egui::Shape::Text(_) => true,
        egui::Shape::Vec(all) => !all.is_empty() && all.iter().all(words),
        _ => false,
    }
}

/// One colour of an icon's shape as the icon's theme colour: the colour,
/// as see-through as the shape was.
fn icon_color(c: &mut egui::Color32) {
    if *c == egui::Color32::PLACEHOLDER || c.a() == 0 {
        return;
    }
    *c = ICON
        .with(Cell::get)
        .gamma_multiply(f32::from(c.a()) / 255.0);
}

/// A native part resolved the `filter` of the anchor it is reading.
pub(super) fn claim_filter() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    if let Some(key) = READING.with(|r| r.borrow().clone()) {
        FILTERED.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() > 50_000 {
                c.clear();
            }
            c.insert(key);
        });
    }
}

fn filter_claimed(key: &str) -> bool {
    SHELL.contains(&key) || FILTERED.with(|c| c.borrow().contains(key))
}

/// The `opacity()` functions of a `filter`, multiplied.
fn filter_opacity(value: &str) -> f32 {
    let lower = value.to_ascii_lowercase();
    let mut all = 1.0;
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("opacity(") {
        let args = &rest[at + 8..];
        let Some(close) = args.find(')') else {
            break;
        };
        let v = args[..close].trim();
        let k = match v.strip_suffix('%') {
            Some(p) => p.trim().parse::<f32>().ok().map(|p| p / 100.0),
            None => v.parse::<f32>().ok(),
        };
        if let Some(k) = k.filter(|k| k.is_finite()) {
            all *= k.clamp(0.0, 1.0);
        }
        rest = &args[close..];
    }
    all
}

/// `shape` draws a picture (a texture that is not the words' own).
fn picture(shape: &egui::Shape) -> bool {
    match shape {
        egui::Shape::Mesh(m) => m.texture_id != egui::TextureId::default(),
        egui::Shape::Rect(r) => r.brush.is_some(),
        egui::Shape::Vec(all) => all.iter().any(picture),
        _ => false,
    }
}

/// One colour as the filter being applied leaves it.
fn filter_color(c: &mut egui::Color32) {
    FILTER.with(|f| {
        let f = f.borrow();
        let Some((filter, opacity)) = f.as_ref() else {
            return;
        };
        // A see-through colour stays so, and so does the stand-in for
        // "the words' own colour", which is no colour yet.
        if c.a() == 0 || *c == egui::Color32::PLACEHOLDER {
            return;
        }
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        let [r, g, b] = match filter {
            Some(filter) => filter.apply_color([r, g, b]),
            None => [r, g, b],
        };
        let a = (f32::from(a) * opacity).round().clamp(0.0, 255.0) as u8;
        *c = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    });
}

fn transform_claimed(key: &str) -> bool {
    SHELL.contains(&key) || MOVED.with(|c| c.borrow().contains(key))
}

fn claimed(key: &str) -> bool {
    SHELL.contains(&key) || CLAIMED.with(|c| c.borrow().contains(key))
}

/// The parts the pass drew, in paint order, and the tree's shape: whose
/// each drawn shape is.
struct Drawn {
    /// Layer, the layer's shape count when the part began, the part's
    /// element and that element's box.
    parts: Vec<(LayerId, usize, usize, Option<Rect>)>,
    /// Each element's parent.
    up: Vec<Option<usize>>,
    /// How many are the tree's own: the rest are `::before` and `::after`
    /// boxes, which hold nothing.
    real: usize,
    /// The tree's elements with boxes of their own, smallest first.
    sized: Vec<(Rect, usize)>,
}

impl Drawn {
    /// Element `a` is `b` or inside it.
    fn within(&self, mut a: usize, b: usize) -> bool {
        loop {
            if a == b {
                return true;
            }
            match self.up.get(a).copied().flatten() {
                Some(parent) => a = parent,
                None => return false,
            }
        }
    }

    /// Shape `idx` of `layer`, drawn in `bounds`, is the element `node`'s
    /// or of something in it: no other part drew it in its own box, and
    /// the smallest element whose box holds it is `node` or in `node`.
    fn mine(&self, layer: LayerId, idx: usize, bounds: Rect, node: usize) -> bool {
        if self.foreign(layer, idx, bounds, node) {
            return false;
        }
        self.sized
            .iter()
            .find(|(r, _)| r.expand(2.0).contains_rect(bounds))
            .is_none_or(|(_, owner)| self.within(*owner, node))
    }

    /// Shape `idx` of `layer`, drawn in `bounds`, is not the element
    /// `node`'s: the part that drew it is neither round `node` nor in it,
    /// and drew it in its own box.
    fn foreign(&self, layer: LayerId, idx: usize, bounds: Rect, node: usize) -> bool {
        let Some((_, _, part, rect)) = self
            .parts
            .iter()
            .filter(|(l, at, ..)| *l == layer && *at <= idx)
            .max_by_key(|(_, at, ..)| *at)
        else {
            return false;
        };
        if self.within(*part, node) || self.within(node, *part) {
            return false;
        }
        rect.is_some_and(|r| r.expand(2.0).contains_rect(bounds))
    }
}

/// Where a `::before` or `::after` styled `st` lies on its element's box
/// `host`: `None` unless it is placed there by its sides or size.
fn pseudo_rect(
    st: &crate::luna::dom::Style,
    host: Rect,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<Rect> {
    let placed = st
        .position
        .as_deref()
        .map(|p| p.trim().to_ascii_lowercase());
    let within = match placed.as_deref() {
        Some("absolute") => host,
        Some("fixed") => {
            Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(viewport[0], viewport[1]))
        }
        _ => return None,
    };
    let len = |v: &Option<String>, of: f32| {
        let v = super::css::resolve_vars(v.as_deref()?, vars);
        super::css::length(&v, 14.0, of, viewport).filter(|l| l.is_finite())
    };
    let span = |from: Option<f32>, to: Option<f32>, size: Option<f32>, min: f32, max: f32| match (
        from, to, size,
    ) {
        (Some(a), _, Some(s)) => Some((min + a, min + a + s)),
        (None, Some(b), Some(s)) => Some((max - b - s, max - b)),
        (Some(a), Some(b), None) => Some((min + a, max - b)),
        (None, None, Some(s)) => Some((min, min + s)),
        _ => None,
    };
    let (w, h) = (within.width(), within.height());
    let x = span(
        len(&st.left, w),
        len(&st.right, w),
        len(&st.width, w),
        within.left(),
        within.right(),
    )?;
    let y = span(
        len(&st.top, h),
        len(&st.bottom, h),
        len(&st.height, h),
        within.top(),
        within.bottom(),
    )?;
    let r = Rect::from_min_max(egui::pos2(x.0, y.0), egui::pos2(x.1, y.1));
    r.is_positive().then_some(r)
}

/// A theme's `::before` or `::after` with a place of its own: drawn as a
/// box there, not as a layer over its whole element.
pub(super) fn placed(st: &crate::luna::dom::Style) -> bool {
    st.position
        .as_deref()
        .is_some_and(|p| matches!(p.trim().to_ascii_lowercase().as_str(), "absolute" | "fixed"))
        && [
            &st.left, &st.right, &st.top, &st.bottom, &st.width, &st.height,
        ]
        .iter()
        .any(|side| side.is_some())
}

/// The style of an element's `::before` or `::after` as a box of its own:
/// the theme's `st` as it is where the theme makes the box (`content`),
/// else TIDAL's own box for `node` with the theme's declarations over it,
/// and `None` where TIDAL makes no such box or nothing is known.
fn pseudo_style(
    node: &crate::luna::dom::HostNode,
    after: bool,
    st: &crate::luna::dom::Style,
) -> Option<crate::luna::dom::Style> {
    use crate::luna::tidal_pseudo::{self, TidalPseudo};
    if st.content.is_some() {
        return Some(st.clone());
    }
    let TidalPseudo::Box(own) = tidal_pseudo::of(node, after)? else {
        return None;
    };
    let mut all = serde_json::to_value(own).ok()?;
    let theme = serde_json::to_value(st).ok()?;
    for (k, v) in theme.as_object()? {
        if !v.is_null() {
            all.as_object_mut()?.insert(k.clone(), v.clone());
        }
    }
    serde_json::from_value(all).ok()
}

/// How far a theme's own layout moves an element no part lays out, and
/// what it holds: its left and top margin, and its border and padding
/// (top, right, bottom, left as CSS gives them).
fn laid_out(key: &str) -> Option<(egui::Vec2, [f32; 4])> {
    if layout_claimed(key) {
        return None;
    }
    quiet(|| {
        let margin = super::margins(key).map(|m| m.unwrap_or(0.0).clamp(-64.0, 64.0));
        let pad = super::anchor_look(key)
            .and_then(|l| l.padding)
            .unwrap_or([0.0; 4])
            .map(|p| p.clamp(0.0, 64.0));
        let border = super::outline_sides(key, egui::Color32::TRANSPARENT)
            .map_or([0.0; 4], |(sides, _)| sides.map(|w| w.clamp(0.0, 8.0)));
        let inset = [0, 1, 2, 3].map(|i| pad[i] + border[i]);
        let shift = egui::vec2(margin[3] + inset[3], margin[0] + inset[0]);
        (shift != egui::Vec2::ZERO || inset != [0.0; 4]).then_some((shift, inset))
    })
}

/// By layer: the boxes to paint, and the hidden elements (each box with
/// its element) whose content goes.
type Layered = Vec<(LayerId, Vec<Boxed>, Vec<(Rect, usize)>)>;

/// An element whose box is painted here.
struct Boxed {
    key: String,
    /// Its element.
    node: usize,
    rect: Rect,
    /// The styled elements it is in.
    within: Vec<String>,
}

/// Where painted boxes went: a shape of the pass that now holds them, as
/// a list with itself.
struct Placed {
    layer: LayerId,
    idx: usize,
    /// Each box's element and its shapes' places in the list.
    boxes: Vec<(usize, std::ops::Range<usize>)>,
    /// The pass's own shape's place in the list.
    own: usize,
}

/// What the bridge's state keeps for this.
#[derive(Default)]
pub(super) struct Underlay {
    /// The parts that painted their own theme layers this pass: the layer
    /// they drew in and how much of it was drawn by then.
    parts: Vec<(String, LayerId, usize)>,
    seen: HashSet<String>,
    /// The elements as this pass drew them.
    pub(super) now: Option<Arc<HostTree>>,
    /// Each `::before` and `::after` as a box of its own, for the overlay
    /// they were made of: its key to its style, `None` for no box.
    pseudo: (u64, HashMap<String, Option<crate::luna::dom::Style>>),
    /// The elements whose boxes were painted here last pass (for the looks
    /// report).
    #[cfg(any(test, feature = "demo"))]
    painted: HashSet<String>,
}

impl Underlay {
    /// For the looks report: a native part paints `key`'s box, a part
    /// painted its own layers from it, its box was painted here.
    #[cfg(any(test, feature = "demo"))]
    pub(super) fn status(&self, key: &str) -> [bool; 3] {
        [
            claimed(key),
            self.seen.contains(key),
            self.painted.contains(key),
        ]
    }
}

/// A native part painted `key`'s own theme layers in `ui`'s layer: the
/// elements under it are drawn there.
pub(super) fn part_painted(ui: &egui::Ui, key: &str) {
    if !on() || QUIET.with(Cell::get) > 0 {
        return;
    }
    let layer = ui.layer_id();
    let at = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
    with(|s| {
        if s.underlay.seen.insert(key.to_string()) {
            s.underlay.parts.push((key.to_string(), layer, at));
        }
    });
}

/// `shape` was drawn inside the element's box `r`: its content.
fn inside(shape: Rect, r: Rect) -> bool {
    shape.is_positive()
        && r.expand(1.0).contains(shape.center())
        && shape.width() <= r.width() + 6.0
        && shape.height() <= r.height() + 10.0
}

/// Most of `shape` lies in the element's box `r`, which it does not cover:
/// content that runs past the box (words wider than their element).
fn mostly_in(shape: Rect, r: Rect) -> bool {
    let shared = shape.intersect(r);
    shape.is_positive()
        && shared.is_positive()
        && !round(shape, r)
        && shared.area() >= 0.5 * shape.area()
}

/// `shape` was drawn round the element's box `r`: what lies behind it.
fn round(shape: Rect, r: Rect) -> bool {
    shape.is_positive() && shape.expand(1.0).contains_rect(r)
}

/// Paints the boxes themes give the elements no native part paints, at
/// the end of the pass.
pub(super) fn flush(ctx: &egui::Context) {
    if !on() {
        return;
    }
    let boxes = with(|s| {
        let parts = std::mem::take(&mut s.underlay.parts);
        #[cfg(any(test, feature = "demo"))]
        s.underlay.painted.clear();
        let tree = s.underlay.now.clone();
        if s.overlay.hosts.is_empty() {
            s.underlay.seen.clear();
            return None;
        }
        let tree = tree?;
        let pos: HashMap<&str, usize> = tree
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.key.as_str(), i))
            .collect();
        // The layer of the nearest part above each element (elements are
        // in document order, a parent before its own).
        let mut scope: Vec<Option<(LayerId, usize)>> = vec![None; tree.nodes.len()];
        for (key, layer, at) in &parts {
            if let Some(i) = pos.get(key.as_str()) {
                scope[*i] = Some((*layer, *at));
            }
        }
        // An element with no box of its own noted (a wrapper nothing is
        // drawn for) is as large as what it holds.
        let mut held: Vec<Option<Rect>> = vec![None; tree.nodes.len()];
        for (i, node) in tree.nodes.iter().enumerate().rev() {
            let own = node
                .rect
                .map(|b| Rect::from_min_size(egui::pos2(b[0], b[1]), egui::vec2(b[2], b[3])));
            let r = own.or(held[i]).filter(|r| r.is_positive());
            held[i] = r;
            if let (Some(r), Some(p)) = (
                r,
                node.parent
                    .as_deref()
                    .and_then(|p| pos.get(p))
                    .filter(|p| **p < i),
            ) {
                held[*p] = Some(held[*p].map_or(r, |all| all.union(r)));
            }
        }
        // Hidden elements, and everything in them.
        let mut hidden = vec![false; tree.nodes.len()];
        // The elements that hold other elements.
        let mut holds = vec![false; tree.nodes.len()];
        for node in &tree.nodes {
            if let Some(p) = node.parent.as_deref().and_then(|p| pos.get(p)) {
                holds[*p] = true;
            }
        }
        // Whose each shape is.
        let mut drawn = Drawn {
            parts: parts
                .iter()
                .filter_map(|(key, layer, at)| {
                    let i = *pos.get(key.as_str())?;
                    Some((*layer, *at, i, held[i]))
                })
                .collect(),
            up: tree
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    n.parent
                        .as_deref()
                        .and_then(|p| pos.get(p))
                        .copied()
                        .filter(|p| *p < i)
                })
                .collect(),
            real: tree.nodes.len(),
            sized: {
                let mut sized: Vec<(Rect, usize)> = tree
                    .nodes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| {
                        let b = n.rect?;
                        let r = Rect::from_min_size(egui::pos2(b[0], b[1]), egui::vec2(b[2], b[3]));
                        r.is_positive().then_some((r, i))
                    })
                    .collect();
                // Of boxes the same size, the one deeper in the tree.
                sized.sort_by(|a, b| a.0.area().total_cmp(&b.0.area()).then(b.1.cmp(&a.1)));
                sized
            },
        };
        // The `::before` and `::after` boxes of this overlay.
        if s.underlay.pseudo.0 != s.overlay.version {
            s.underlay.pseudo = (s.overlay.version, HashMap::new());
        }
        let mut made: Vec<(String, crate::luna::dom::Style)> = Vec::new();
        // By layer, in the order the layers come up.
        let mut boxes: Layered = Vec::new();
        // The elements a theme transforms, innermost first.
        let mut movers: Vec<(LayerId, String, Rect, usize)> = Vec::new();
        // The elements a theme filters, with the filter as written.
        let mut filters: Vec<(LayerId, Rect, String, usize)> = Vec::new();
        // Every drawn element's box, and whether its words are to colour.
        let mut inked: Vec<(LayerId, Rect, Option<String>)> = Vec::new();
        let mut any_ink = false;
        // The icons a theme colours and no part reads: the `svg`, and
        // what it holds that the theme fills.
        let mut icons: Vec<(LayerId, Rect, String, String)> = Vec::new();
        for (i, node) in tree.nodes.iter().enumerate() {
            if scope[i].is_none() {
                scope[i] = node
                    .parent
                    .as_deref()
                    .and_then(|p| pos.get(p))
                    .filter(|p| **p < i)
                    .and_then(|p| scope[*p]);
            }
            let above = node
                .parent
                .as_deref()
                .and_then(|p| pos.get(p))
                .filter(|p| **p < i)
                .is_some_and(|p| hidden[*p]);
            let own_hidden = s.overlay.hosts.get(&node.key).is_some_and(|h| h.hidden());
            hidden[i] = above || own_hidden;
            let own = node
                .rect
                .map(|b| Rect::from_min_size(egui::pos2(b[0], b[1]), egui::vec2(b[2], b[3])));
            let (layer, at) = scope[i].unwrap_or((LayerId::background(), 0));
            let slot_of = |boxes: &mut Layered| match boxes.iter().position(|(l, _, _)| *l == layer)
            {
                Some(slot) => slot,
                None => {
                    boxes.push((layer, Vec::new(), Vec::new()));
                    boxes.len() - 1
                }
            };
            if hidden[i] {
                // What was drawn in its box, and in those of what it
                // holds, is taken out.
                if let Some(r) = own.filter(|r| r.is_positive()) {
                    let slot = slot_of(&mut boxes);
                    boxes[slot].2.push((r, i));
                }
                continue;
            }
            if let Some(r) = own.filter(|r| r.is_positive()) {
                let key = s
                    .overlay
                    .hosts
                    .get(&node.key)
                    .filter(|h| h.style.color.is_some() && !holds[i] && !words_claimed(&node.key))
                    .map(|_| node.key.clone());
                any_ink |= key.is_some();
                inked.push((layer, r, key));
                let free = |key: &str| !claimed(key) && !words_claimed(key);
                let inks = |key: &str| {
                    s.overlay
                        .hosts
                        .get(key)
                        .is_some_and(|h| h.style.fill.is_some() || h.style.color.is_some())
                };
                if node.tag == "svg" && free(&node.key) && inks(&node.key) {
                    icons.push((layer, r, node.key.clone(), node.key.clone()));
                }
            }
            // What an `svg` holds (`use`, `path`) with a fill of its own.
            if let Some(p) = node.parent.as_deref().and_then(|p| pos.get(p))
                && tree.nodes[*p].tag == "svg"
                && !hidden[*p]
                && !claimed(&node.key)
                && !claimed(&tree.nodes[*p].key)
                && !words_claimed(&tree.nodes[*p].key)
                && s.overlay
                    .hosts
                    .get(&node.key)
                    .is_some_and(|h| h.style.fill.is_some())
                && let Some(b) = tree.nodes[*p].rect
            {
                let r = Rect::from_min_size(egui::pos2(b[0], b[1]), egui::vec2(b[2], b[3]));
                let icon = tree.nodes[*p].key.clone();
                icons.retain(|(_, _, key, _)| *key != icon);
                if r.is_positive() {
                    icons.push((layer, r, icon, node.key.clone()));
                }
            }
            let Some(host) = s.overlay.hosts.get(&node.key) else {
                continue;
            };
            let Some(r) = own.or(held[i]).filter(|r| r.is_positive()) else {
                continue;
            };
            if (host.style.transform.is_some() || host.style.animation.is_some())
                && !transform_claimed(&node.key)
            {
                movers.push((layer, node.key.clone(), r, i));
            }
            if let Some(f) = host.style.filter.as_deref()
                && !filter_claimed(&node.key)
            {
                filters.push((layer, r, super::css::resolve_vars(f, &s.vars), i));
            }
            if claimed(&node.key) {
                continue;
            }
            let slot = slot_of(&mut boxes);
            // The styled elements it is in: their `opacity` is its own too.
            let mut within = Vec::new();
            let mut up = node.parent.as_deref();
            while let Some(p) = up {
                if s.overlay.hosts.contains_key(p) {
                    within.push(p.to_string());
                }
                up = pos
                    .get(p)
                    .and_then(|i| tree.nodes[*i].parent.as_deref())
                    .filter(|next| *next != p);
            }
            let _ = at;
            // Its `::before` and `::after` with places of their own.
            for (after, st) in [(false, host.before.as_ref()), (true, host.after.as_ref())] {
                let Some(st) = st else {
                    continue;
                };
                let key = format!("{}::{}", node.key, if after { "after" } else { "before" });
                let style = s
                    .underlay
                    .pseudo
                    .1
                    .entry(key.clone())
                    .or_insert_with(|| pseudo_style(node, after, st));
                let Some(style) = style.as_ref().filter(|st| !st.hidden()) else {
                    continue;
                };
                let Some(at) = pseudo_rect(style, r, &s.vars, s.frame.viewport) else {
                    continue;
                };
                let of = drawn.up.len();
                drawn.up.push(Some(i));
                if style.transform.is_some() || style.animation.is_some() {
                    movers.push((layer, key.clone(), at, of));
                }
                let mut inside = within.clone();
                inside.insert(0, node.key.clone());
                made.push((key.clone(), style.clone()));
                boxes[slot].1.push(Boxed {
                    key,
                    node: of,
                    rect: at,
                    within: inside,
                });
            }
            boxes[slot].1.push(Boxed {
                key: node.key.clone(),
                node: i,
                rect: r,
                within,
            });
        }
        // Each such box is styled as an element of its own.
        for (key, style) in made {
            if s.overlay.hosts.get(&key).is_none_or(|h| h.style != style) {
                Arc::make_mut(&mut s.overlay).hosts.insert(
                    key,
                    crate::luna::dom::HostOverride {
                        style,
                        ..Default::default()
                    },
                );
            }
        }
        s.underlay.seen.clear();
        movers.reverse();
        if !any_ink {
            inked.clear();
        }
        let over_img: HashSet<usize> = tree
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                if holds[i] || n.tag == "img" {
                    return None;
                }
                let nr = n.rect?;
                let p = n.parent.as_deref()?;
                let has_prev_img = tree.nodes[..i].iter().any(|prev| {
                    prev.parent.as_deref() == Some(p)
                        && prev.tag == "img"
                        && prev.rect.is_some_and(|pr| {
                            (pr[0] - nr[0]).abs() < 2.0
                                && (pr[1] - nr[1]).abs() < 2.0
                                && (pr[2] - nr[2]).abs() < 2.0
                                && (pr[3] - nr[3]).abs() < 2.0
                        })
                });
                has_prev_img.then_some(i)
            })
            .collect();
        let main_node = pos.get(keys::MAIN).copied();
        let shell_floor: Vec<(LayerId, usize)> = parts
            .iter()
            .filter_map(|(key, layer, at)| {
                pos.get(key.as_str())?;
                (*key == keys::MAIN).then_some((*layer, *at))
            })
            .collect();
        (!boxes.is_empty()
            || !movers.is_empty()
            || !filters.is_empty()
            || !inked.is_empty()
            || !icons.is_empty())
        .then_some((
            boxes,
            movers,
            filters,
            inked,
            icons,
            drawn,
            over_img,
            shell_floor,
            main_node,
        ))
    });
    let Some((mut boxes, movers, filters, inked, icons, drawn, over_img, shell_floor, main_node)) =
        boxes
    else {
        return;
    };
    // A moved element no part lays out: the theme's margin, border and
    // padding move what it holds, and its box is drawn round that.
    let movers: Vec<_> = movers
        .into_iter()
        .map(|(layer, key, r, node)| {
            let laid = laid_out(&key);
            let around = laid.map_or(r, |(_, inset)| {
                Rect::from_min_max(
                    r.min - egui::vec2(inset[3], inset[0]),
                    r.max + egui::vec2(inset[1], inset[2]),
                )
            });
            if around != r {
                for (_, all, _) in &mut boxes {
                    for b in all.iter_mut().filter(|b| b.key == key) {
                        b.rect = around;
                    }
                }
            }
            let shift = laid.map_or(egui::Vec2::ZERO, |(shift, _)| shift);
            // The margin alone moves the box itself.
            let margin = laid.map_or(egui::Vec2::ZERO, |(shift, inset)| {
                shift - egui::vec2(inset[3], inset[0])
            });
            (layer, key, r, node, around, shift, margin)
        })
        .collect();
    let placed = paint_boxes(ctx, boxes, &drawn, &over_img, &shell_floor, main_node);
    // The icons a theme colours and no part reads.
    for (layer, r, icon, filled) in icons {
        let Some(colour) = quiet(|| super::icon_fill(&icon, &filled)).filter(|c| c.a() > 0) else {
            continue;
        };
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let inside: Vec<usize> = list
                .all_entries()
                .enumerate()
                .filter(|(_, c)| {
                    let b = c.shape.visual_bounding_rect().intersect(c.clip_rect);
                    b.is_positive() && r.expand(2.0).contains_rect(b)
                })
                .map(|(i, _)| i)
                .collect();
            for i in inside {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    colour_words(&mut c.shape, colour);
                    ICON.with(|to| to.set(colour));
                    egui::epaint::shape_transform::adjust_colors(&mut c.shape, icon_color);
                });
            }
        });
    }
    // The words of elements a theme colours and no part reads: each run
    // of words belongs to the smallest element whose box holds it.
    let mut layers: Vec<LayerId> = inked
        .iter()
        .filter(|(_, _, key)| key.is_some())
        .map(|(l, _, _)| *l)
        .collect();
    layers.dedup();
    for layer in layers {
        let colours: Vec<(Rect, Option<egui::Color32>)> = inked
            .iter()
            .filter(|(l, _, _)| *l == layer)
            .map(|(_, r, key)| {
                let colour = key
                    .as_deref()
                    .and_then(|k| quiet(|| super::color(k)))
                    .filter(|c| c.a() > 0);
                (*r, colour)
            })
            .collect();
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let found: Vec<(usize, egui::Color32)> = list
                .all_entries()
                .enumerate()
                .filter(|(_, c)| words(&c.shape))
                .filter_map(|(i, c)| {
                    let b = c.shape.visual_bounding_rect().intersect(c.clip_rect);
                    if !b.is_positive() {
                        return None;
                    }
                    let owner = colours
                        .iter()
                        .enumerate()
                        .filter(|(_, (r, _))| r.expand(2.0).contains(b.center()))
                        .min_by(|(ai, a), (bi, b)| {
                            a.0.area().total_cmp(&b.0.area()).then(bi.cmp(ai))
                        })?;
                    owner.1.1.map(|colour| (i, colour))
                })
                .collect();
            for (i, colour) in found {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    colour_words(&mut c.shape, colour);
                });
            }
        });
    }
    // What a theme filters, the boxes just painted too.
    for (layer, r, value, node) in filters {
        let filter = crate::css_filter::ColorFilter::parse(&value);
        let opacity = filter_opacity(&value);
        if filter.is_none() && opacity >= 0.999 {
            continue;
        }
        let inverts = value.to_ascii_lowercase().contains("invert(");
        FILTER.with(|f| *f.borrow_mut() = Some((filter, opacity)));
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let inside: Vec<usize> = list
                .all_entries()
                .enumerate()
                .filter(|(i, c)| {
                    let b = c.shape.visual_bounding_rect().intersect(c.clip_rect);
                    b.is_positive()
                        && r.expand(2.0).contains_rect(b)
                        && drawn.mine(layer, *i, b, node)
                })
                .map(|(i, _)| i)
                .collect();
            for i in inside {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    // A picture is tinted by what the filter makes of
                    // white: right for its brightness, wrong for an
                    // inversion, which is left to the picture's part.
                    if inverts && picture(&c.shape) {
                        return;
                    }
                    egui::epaint::shape_transform::adjust_colors(&mut c.shape, filter_color);
                });
            }
        });
        FILTER.with(|f| *f.borrow_mut() = None);
    }
    // Then what a theme moves, with the boxes just painted.
    for (layer, key, r, node, around, shift, margin) in movers {
        let Some(t) = quiet(|| super::box_transform(ctx, &key, r)) else {
            continue;
        };
        use egui::emath::TSTransform;
        // The element's own box moves by the theme's move and margin; what
        // it holds by its border and padding too.
        let boxed = TSTransform::from_translation(margin) * t;
        let t = TSTransform::from_translation(shift) * t;
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let mine = |i: usize, shape: &egui::Shape, clip: Rect| {
                let b = shape.visual_bounding_rect().intersect(clip);
                // A `::before` or `::after` holds nothing.
                node < drawn.real
                    && b.is_positive()
                    && around.expand(2.0).contains_rect(b)
                    && drawn.mine(layer, i, b, node)
            };
            // Each shape to move: whole, or the parts of a list that holds
            // painted boxes (each by its own element).
            let mut whole: Vec<usize> = Vec::new();
            type Parts = Vec<(usize, Vec<(usize, TSTransform)>, bool)>;
            let mut parts: Parts = Vec::new();
            for (i, c) in list.all_entries().enumerate() {
                let held = placed.iter().find(|p| p.layer == layer && p.idx == i);
                match (held, &c.shape) {
                    (Some(p), egui::Shape::Vec(all)) => {
                        let mut moves = Vec::new();
                        let own = all.get(p.own).is_some_and(|s| mine(i, s, c.clip_rect));
                        if own {
                            moves.push((p.own, t));
                        }
                        for (of, range) in &p.boxes {
                            let by = if *of == node {
                                boxed
                            } else if drawn.within(*of, node) {
                                t
                            } else {
                                continue;
                            };
                            moves.extend(range.clone().map(|k| (k, by)));
                        }
                        if !moves.is_empty() {
                            parts.push((i, moves, own));
                        }
                    }
                    _ if mine(i, &c.shape, c.clip_rect) => whole.push(i),
                    _ => {}
                }
            }
            // A clip that is the element's own, or of something in it,
            // moves with it; one from outside stays.
            for i in whole {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    c.shape.transform(t);
                    if around.expand(2.0).contains_rect(c.clip_rect) {
                        c.clip_rect = t.mul_rect(c.clip_rect);
                    }
                });
            }
            for (i, moves, own) in parts {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    if let egui::Shape::Vec(all) = &mut c.shape {
                        for (k, by) in moves {
                            if let Some(shape) = all.get_mut(k) {
                                shape.transform(by);
                            }
                        }
                    }
                    if own && around.expand(2.0).contains_rect(c.clip_rect) {
                        c.clip_rect = t.mul_rect(c.clip_rect);
                    }
                });
            }
        });
    }
}

/// The hidden elements' content out, the unclaimed boxes in.
fn paint_boxes(
    ctx: &egui::Context,
    boxes: Layered,
    drawn: &Drawn,
    over_img: &HashSet<usize>,
    shell_floor: &[(LayerId, usize)],
    main_node: Option<usize>,
) -> Vec<Placed> {
    let mut placed = Vec::new();
    let content_rect = ctx.content_rect();
    for (layer, boxes, gone) in boxes {
        let end = ctx.graphics_mut(|g| g.entry(layer).next_idx().0);
        // What the pass drew inside hidden elements goes first.
        if !gone.is_empty() {
            ctx.graphics_mut(|g| {
                let list = g.entry(layer);
                let inside: Vec<usize> = list
                    .all_entries()
                    .take(end)
                    .enumerate()
                    .filter(|(i, c)| {
                        let b = c.shape.visual_bounding_rect().intersect(c.clip_rect);
                        b.is_positive()
                            && gone.iter().any(|(r, node)| {
                                r.expand(2.0).contains_rect(b) && drawn.mine(layer, *i, b, *node)
                            })
                    })
                    .map(|(i, _)| i)
                    .collect();
                for i in inside {
                    list.reset_shape(egui::layers::ShapeIdx(i));
                }
            });
        }
        if boxes.is_empty() {
            continue;
        }
        let ui = egui::Ui::new(
            ctx.clone(),
            egui::Id::new(("theme-underlay", layer)),
            egui::UiBuilder::new()
                .layer_id(layer)
                .max_rect(content_rect),
        );
        struct MadeBox {
            rect: Rect,
            opacity: f32,
            under: Vec<egui::Shape>,
            border: Vec<egui::Shape>,
            node: usize,
        }
        // Each box's shapes: under-content fills/layers and perimeter borders.
        let mut made: Vec<MadeBox> = Vec::new();
        for Boxed {
            key,
            node,
            rect: r,
            within,
        } in boxes
        {
            let skip_fill = fill_claimed(&key);
            let skip_border = border_claimed(&key);
            let look = quiet(|| super::anchor_look(&key).filter(|l| l.paints_box()));
            let Some(look) = look else {
                continue;
            };
            if skip_fill
                && !look.layers
                && look.backdrop.is_none()
                && look.shadow.is_none()
                && (skip_border || (look.sides.is_none() && look.glow.is_none()))
            {
                continue;
            }
            let opacity = quiet(|| {
                within
                    .iter()
                    .filter_map(|k| super::anchor_look(k)?.opacity)
                    .fold(look.opacity.unwrap_or(1.0), |all, o| all * o)
            })
            .clamp(0.0, 1.0);
            if opacity < 0.004 {
                continue;
            }
            PAINTING.with(|p| p.set(true));
            let (under, mut border) = quiet(|| {
                super::anchor_look::paint_look_split(
                    &ui,
                    &key,
                    &look,
                    r,
                    CornerRadius::ZERO,
                    skip_fill,
                )
            });
            PAINTING.with(|p| p.set(false));
            if skip_border {
                border.clear();
            }
            if !under.is_empty() || !border.is_empty() {
                made.push(MadeBox {
                    rect: r,
                    opacity,
                    under,
                    border,
                    node,
                });
                #[cfg(any(test, feature = "demo"))]
                with(|s| s.underlay.painted.insert(key.clone()));
            }
        }
        if made.is_empty() {
            continue;
        }
        let floor_at = shell_floor
            .iter()
            .filter(|(l, _)| *l == layer)
            .map(|(_, at)| *at)
            .max()
            .unwrap_or(0);
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let bounds: Vec<Rect> = list
                .all_entries()
                .take(end)
                .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect))
                .collect();
            let clips: Vec<Rect> = list.all_entries().take(end).map(|c| c.clip_rect).collect();
            let pics: Vec<bool> = list
                .all_entries()
                .take(end)
                .map(|c| picture(&c.shape))
                .collect();
            // Where each box goes: before a shape, or after one.
            type Slots = BTreeMap<usize, Vec<(usize, Vec<egui::Shape>)>>;
            let mut before: Slots = BTreeMap::new();
            let mut after: Slots = BTreeMap::new();
            for MadeBox {
                rect: r,
                opacity,
                mut under,
                mut border,
                node,
            } in made
            {
                let fade = |shapes: &mut Vec<egui::Shape>| {
                    if opacity < 1.0 {
                        for shape in shapes.iter_mut() {
                            egui::epaint::shape_transform::adjust_colors(shape, move |c| {
                                *c = c.gamma_multiply(opacity);
                            });
                        }
                    }
                };
                fade(&mut under);
                fade(&mut border);
                let visible_r = r.intersect(content_rect);
                let unclipped = |i: usize| {
                    !visible_r.is_positive() || clips[i].expand(2.0).contains_rect(visible_r)
                };
                let in_main = main_node
                    .is_some_and(|m| node < drawn.real && node != m && drawn.within(node, m));
                let shell_bg = |i: usize| {
                    in_main
                        && i < floor_at
                        && !words(&list.all_entries().nth(i).unwrap().shape)
                        && !pics[i]
                        && round(bounds[i], r)
                };
                if !under.is_empty() {
                    if over_img.contains(&node)
                        && let Some(i) = (0..end)
                            .rev()
                            .find(|i| pics[*i] && (inside(bounds[*i], r) || round(bounds[*i], r)))
                    {
                        after.entry(i).or_default().push((node, under));
                    } else if let Some(i) =
                        (0..end).find(|i| !shell_bg(*i) && inside(bounds[*i], r))
                    {
                        before.entry(i).or_default().push((node, under));
                    } else if let Some(i) =
                        (0..end).find(|i| !shell_bg(*i) && mostly_in(bounds[*i], r))
                    {
                        before.entry(i).or_default().push((node, under));
                    } else if let Some(i) = (0..end).rev().find(|i| round(bounds[*i], r)) {
                        after.entry(i).or_default().push((node, under));
                    } else {
                        list.extend(Rect::EVERYTHING, under);
                    }
                }
                if !border.is_empty() {
                    if let Some(i) = (0..end).rev().find(|i| {
                        unclipped(*i) && (inside(bounds[*i], r) || mostly_in(bounds[*i], r))
                    }) {
                        after.entry(i).or_default().push((node, border));
                    } else if let Some(i) = (0..end)
                        .rev()
                        .find(|i| unclipped(*i) && round(bounds[*i], r))
                    {
                        after.entry(i).or_default().push((node, border));
                    } else {
                        list.extend(Rect::EVERYTHING, border);
                    }
                }
            }
            let mut slots: Vec<usize> = before.keys().chain(after.keys()).copied().collect();
            slots.sort_unstable();
            slots.dedup();
            for i in slots {
                let under = before.remove(&i).unwrap_or_default();
                let over = after.remove(&i).unwrap_or_default();
                let mut all = Vec::new();
                let mut held = Vec::new();
                for (node, shapes) in under {
                    let from = all.len();
                    all.extend(shapes);
                    held.push((node, from..all.len()));
                }
                let own = all.len();
                all.push(egui::Shape::Noop);
                for (node, shapes) in over {
                    let from = all.len();
                    all.extend(shapes);
                    held.push((node, from..all.len()));
                }
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    all[own] = std::mem::replace(&mut c.shape, egui::Shape::Noop);
                    c.shape = egui::Shape::Vec(all);
                });
                placed.push(Placed {
                    layer,
                    idx: i,
                    boxes: held,
                    own,
                });
            }
        });
    }
    placed
}

#[cfg(test)]
pub(super) fn test_clear_claims() {
    CLAIMED.with(|c| c.borrow_mut().clear());
    CLAIMED_FILL.with(|c| c.borrow_mut().clear());
    CLAIMED_BORDERS.with(|c| c.borrow_mut().clear());
    WORDS.with(|c| c.borrow_mut().clear());
    FILTERED.with(|c| c.borrow_mut().clear());
    MOVED.with(|c| c.borrow_mut().clear());
    LAID.with(|c| c.borrow_mut().clear());
}
