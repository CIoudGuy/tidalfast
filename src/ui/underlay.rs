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
//! claims it. `drop-shadow()` is painted behind filtered shapes; `blur()` is
//! not drawn here.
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
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::{CornerRadius, LayerId, Rect};

use super::{on, with};
use crate::luna::dom::HostTree;
use crate::luna::dom_anchors::keys;

/// Reusable stack for the anchor key currently being read by a native part,
/// avoiding a `String` allocation on every [`reading`] call.
struct ReadingStack {
    slots: Vec<String>,
    depth: usize,
}

impl ReadingStack {
    const fn new() -> Self {
        Self {
            slots: Vec::new(),
            depth: 0,
        }
    }

    fn push(&mut self, key: &str) {
        if self.depth < self.slots.len() {
            self.slots[self.depth].clear();
            self.slots[self.depth].push_str(key);
        } else {
            self.slots.push(key.to_string());
        }
        self.depth += 1;
    }

    fn pop(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn top(&self) -> Option<&str> {
        self.depth.checked_sub(1).map(|i| self.slots[i].as_str())
    }
}

struct ReadingGuard;

impl Drop for ReadingGuard {
    fn drop(&mut self) {
        READING.with(|r| r.borrow_mut().pop());
    }
}

const CLAIM_ALL: u16 = 1 << 0;
const CLAIM_FILL: u16 = 1 << 1;
const CLAIM_BORDERS: u16 = 1 << 2;
const CLAIM_LAYERS: u16 = 1 << 3;
const CLAIM_SHADOW: u16 = 1 << 4;
const CLAIM_BACKDROP: u16 = 1 << 5;
const CLAIM_WORDS: u16 = 1 << 6;
const CLAIM_FILTERED: u16 = 1 << 7;
const CLAIM_MOVED: u16 = 1 << 8;
const CLAIM_LAID: u16 = 1 << 9;
const CLAIM_TEXT_SHADOW: u16 = 1 << 10;

thread_local! {
    /// The anchor whose style a native part is reading ([`super::host`]).
    static READING: RefCell<ReadingStack> = const { RefCell::new(ReadingStack::new()) };
    /// Per-anchor native claim bitflags (`CLAIM_*`), collapsed from 10 separate
    /// `HashSet<String>` tables into a single map so each claim/evict hits one
    /// bucket and allocates each anchor key at most once.
    static CLAIMS: RefCell<HashMap<String, u16>> = RefCell::new(HashMap::new());
    /// The filter being applied to shapes ([`filter_color`]).
    static FILTER: RefCell<Option<(Option<crate::css_filter::ColorFilter>, f32)>> =
        const { RefCell::new(None) };
    /// The colour being given to an icon's shapes ([`icon_color`]).
    static ICON: Cell<egui::Color32> = const { Cell::new(egui::Color32::TRANSPARENT) };
    /// Monotonic counter bumped whenever `CLAIMS` actually changes, used to
    /// validate [`Underlay::plan`] across unchanged animation frames.
    static CLAIMS_GEN: Cell<u64> = const { Cell::new(0) };
    /// Resolving here, not for a native part.
    static QUIET: Cell<u32> = const { Cell::new(0) };
    /// Painting an unclaimed element's box.
    static PAINTING: Cell<bool> = const { Cell::new(false) };
    /// Reusable per-frame shape metadata scratch buffers in [`paint_boxes`].
    static PAINT_SCRATCH: RefCell<PaintScratch> = const { RefCell::new(PaintScratch::new()) };
}

struct PaintScratch {
    clips: Vec<Rect>,
    pics: Vec<bool>,
    is_words: Vec<bool>,
    is_line: Vec<bool>,
}

impl PaintScratch {
    const fn new() -> Self {
        Self {
            clips: Vec::new(),
            pics: Vec::new(),
            is_words: Vec::new(),
            is_line: Vec::new(),
        }
    }
}

#[inline]
fn bump_claims_gen() {
    CLAIMS_GEN.with(|g| g.set(g.get().wrapping_add(1)));
}

#[inline]
fn claims_gen() -> u64 {
    CLAIMS_GEN.with(Cell::get)
}

/// An unclaimed element's box is being painted. Its `::before` and
/// `::after` are drawn only where the theme makes them (`content`): one
/// TIDAL makes and a theme recolours (the tabs' underline) has TIDAL's
/// place and size, which only its own part knows.
pub(super) fn painting() -> bool {
    PAINTING.with(Cell::get)
}

/// Shell boxes whose background fill is painted natively by the window layout.
/// Menus (`THEME_MENU` / `THEME_SUBMENU`) are claimed dynamically at runtime
/// by `anchor_look::paint_menu_boxes` so unclaimed theme fills are not blocked.
const SHELL_FILL: &[&str] = &[
    keys::FOOTER,
    keys::SIDEBAR,
    keys::MAIN,
    keys::MAIN_CONTAINER,
    keys::QUEUE_PANEL,
];

/// Shell boxes whose borders are painted natively by the window layout.
/// `THEME_MENU_BOX` is claimed dynamically by `anchor_look::paint_menu_boxes`.
const SHELL_BORDERS: &[&str] = &[keys::QUEUE_PANEL, keys::THEME_MENU, keys::THEME_SUBMENU];

/// Shell boxes laid out / filtered / transformed natively by `theme_layout`
/// and shell panels.
const SHELL_LAYOUT: &[&str] = &[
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

fn insert_claim(key: &str, flag: u16) {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    CLAIMS.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(bits) = c.get_mut(key) {
            let next = *bits | flag;
            if next != *bits {
                *bits = next;
                bump_claims_gen();
            }
        } else {
            // Keys are the anchors' names; a session that somehow piles
            // up names starts over rather than grow.
            if c.len() > 50_000 {
                c.clear();
            }
            c.insert(key.to_string(), flag);
            bump_claims_gen();
        }
    });
}

fn has_claim(key: &str, mask: u16) -> bool {
    CLAIMS.with(|c| c.borrow().get(key).is_some_and(|bits| (*bits & mask) != 0))
}

/// A native part resolved the fill of the anchor it is reading (without
/// necessarily painting its borders or box layers).
pub(super) fn claim_fill() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    READING.with(|r| {
        if let Some(key) = r.borrow().top() {
            insert_claim(key, CLAIM_FILL);
        }
    });
}

/// A native part already paints `key`'s background fill.
pub fn claim_fill_of(key: &str) {
    insert_claim(key, CLAIM_FILL);
}

/// A native part already paints `key`'s borders.
pub fn claim_border_of(key: &str) {
    insert_claim(key, CLAIM_BORDERS);
}

/// A native part already paints `key`'s `background-image` / `::before` /
/// `::after` layers (without claiming fill or borders).
pub fn claim_layers_of(key: &str) {
    insert_claim(key, CLAIM_LAYERS);
}

/// A native part already paints `key`'s outer `box-shadow`.
pub(super) fn claim_shadow_of(key: &str) {
    insert_claim(key, CLAIM_SHADOW);
}

/// A native part already paints `key`'s GPU `backdrop-filter`.
pub fn claim_backdrop_of(key: &str) {
    insert_claim(key, CLAIM_BACKDROP);
}

pub(super) fn fill_claimed(key: &str) -> bool {
    SHELL_FILL.contains(&key) || has_claim(key, CLAIM_ALL | CLAIM_FILL)
}

pub(super) fn border_claimed(key: &str) -> bool {
    SHELL_BORDERS.contains(&key) || has_claim(key, CLAIM_ALL | CLAIM_BORDERS)
}

pub(super) fn layers_claimed(key: &str) -> bool {
    has_claim(key, CLAIM_ALL | CLAIM_LAYERS)
}

pub(super) fn shadow_claimed(key: &str) -> bool {
    has_claim(key, CLAIM_ALL | CLAIM_SHADOW)
}

pub(super) fn backdrop_claimed(key: &str) -> bool {
    has_claim(key, CLAIM_ALL | CLAIM_BACKDROP)
}

/// While `f` runs, a fill resolved is `key`'s ([`claim_fill`]).
pub(super) fn reading<R>(key: &str, f: impl FnOnce() -> R) -> R {
    if QUIET.with(Cell::get) > 0 {
        return f();
    }
    READING.with(|r| r.borrow_mut().push(key));
    let _guard = ReadingGuard;
    f()
}

/// A native part paints `key`'s box.
pub(super) fn claim_key(key: &str) {
    insert_claim(key, CLAIM_ALL);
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
    insert_claim(key, CLAIM_LAID);
}

/// A native part resolved the padding of the anchor it is reading.
pub(super) fn claim_layout() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    READING.with(|r| {
        if let Some(key) = r.borrow().top() {
            insert_claim(key, CLAIM_LAID);
        }
    });
}

fn layout_claimed(key: &str) -> bool {
    SHELL_LAYOUT.contains(&key) || has_claim(key, CLAIM_LAID)
}

/// A native part moves or scales `key`'s box as the theme transforms it.
pub(super) fn claim_transform_of(key: &str) {
    insert_claim(key, CLAIM_MOVED);
}

/// A native part resolved the transform of the anchor it is reading.
pub(super) fn claim_transform() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    READING.with(|r| {
        if let Some(key) = r.borrow().top() {
            insert_claim(key, CLAIM_MOVED);
        }
    });
}

/// A native part colours `key`'s words from the theme.
pub(super) fn claim_words_of(key: &str) {
    insert_claim(key, CLAIM_WORDS);
}

/// A native part resolved the `color` of the anchor it is reading.
pub(super) fn claim_words() {
    if QUIET.with(Cell::get) > 0 {
        return;
    }
    READING.with(|r| {
        if let Some(key) = r.borrow().top() {
            insert_claim(key, CLAIM_WORDS);
        }
    });
}

fn words_claimed(key: &str) -> bool {
    has_claim(key, CLAIM_WORDS)
}

/// A native part already paints `key`'s `text-shadow` itself so underlay will
/// not double-paint it.
pub(super) fn claim_text_shadow_of(key: &str) {
    insert_claim(key, CLAIM_TEXT_SHADOW);
}

fn text_shadow_claimed(key: &str) -> bool {
    has_claim(key, CLAIM_TEXT_SHADOW)
}

/// The words in `shape` take `color`.
fn colour_words(shape: &mut egui::Shape, color: egui::Color32) {
    match shape {
        egui::Shape::Text(t) => t.override_text_color = Some(color),
        egui::Shape::Vec(all) => all.iter_mut().for_each(|s| colour_words(s, color)),
        _ => {}
    }
}

/// Whether `colour` could not be read on the box the app drew right under the
/// words at `at` (an explicit badge's): a rule for every word of TIDAL's
/// leaves those as they are.
fn lost_on_own_box(
    list: &egui::layers::PaintList,
    at: usize,
    words: Rect,
    colour: egui::Color32,
) -> bool {
    // An icon may stand between the box and its words.
    let under = (at.saturating_sub(2)..at)
        .rev()
        .filter_map(|i| list.all_entries().nth(i))
        .find(|c| c.shape.visual_bounding_rect().contains_rect(words));
    matches!(
        under.map(|c| &c.shape),
        Some(egui::Shape::Rect(r))
            if r.brush.is_none() && r.fill.is_opaque() && super::contrast(colour, r.fill) < 2.0
    )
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
    READING.with(|r| {
        if let Some(key) = r.borrow().top() {
            insert_claim(key, CLAIM_FILTERED);
        }
    });
}

fn filter_claimed(key: &str) -> bool {
    has_claim(key, CLAIM_FILTERED)
}

/// The `opacity()` functions of a `filter`, multiplied.
pub(super) fn filter_opacity(value: &str) -> f32 {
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

/// A `filter` on drawn shapes: its colour functions and `opacity()`, then its
/// drop shadows.
pub(in crate::ui) struct ShapeFilter {
    color: Option<crate::css_filter::ColorFilter>,
    /// The same on a picture, whose own colours are not at hand: how much
    /// of them is left where all it does is darken.
    dim: Option<f32>,
    opacity: f32,
    shadows: Vec<super::super::theme_layout::BoxShadowLayer>,
}

impl ShapeFilter {
    /// `None` for a filter that changes no colour (`none`, `blur(2px)`).
    pub(in crate::ui) fn parse(value: &str, em: f32, viewport: [f32; 2]) -> Option<Self> {
        let color = crate::css_filter::ColorFilter::parse(value);
        let rows = color.as_ref().map_or(Vec::new(), |f| f.color_rows());
        let darker = |m: &[f32; 12]| {
            let k = m[0];
            let only = [k, 0.0, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, 0.0, k, 0.0];
            (*m == only && k <= 1.0).then_some(k)
        };
        let vars = BTreeMap::new();
        let shadows =
            |args| super::super::theme_layout::box_shadows(Some(args), &vars, viewport, em);
        let all = Self {
            color: color.filter(|_| !rows.is_empty()),
            dim: rows.iter().map(darker).product(),
            opacity: filter_opacity(value),
            shadows: crate::css_filter::drop_shadows(value)
                .into_iter()
                .flat_map(shadows)
                .filter(|l| !l.inset)
                .collect(),
        };
        let some = all.color.is_some() || all.opacity < 0.999 || !all.shadows.is_empty();
        some.then_some(all)
    }

    /// `corners` are the box's, for the shadow of a picture filling it.
    pub(in crate::ui) fn apply(&self, shape: &mut egui::Shape, corners: CornerRadius) {
        self.recolour(shape);
        if !self.shadows.is_empty() {
            apply_drop_shadows(shape, &self.shadows, corners);
        }
    }

    fn recolour(&self, shape: &mut egui::Shape) {
        use egui::epaint::shape_transform::adjust_colors;
        if let egui::Shape::Vec(all) = shape {
            all.iter_mut().for_each(|s| self.recolour(s));
        } else if picture(shape) {
            let (dim, opacity) = (self.dim.unwrap_or(1.0), self.opacity);
            adjust_colors(shape, move |c| {
                let [r, g, b, a] = c.to_array();
                let [r, g, b] = [r, g, b].map(|v| (f32::from(v) * dim).round() as u8);
                *c = egui::Color32::from_rgba_premultiplied(r, g, b, a).gamma_multiply(opacity);
            });
        } else if self.color.is_some() || self.opacity < 0.999 {
            FILTER.with(|f| *f.borrow_mut() = Some((self.color.clone(), self.opacity)));
            adjust_colors(shape, filter_color);
            FILTER.with(|f| *f.borrow_mut() = None);
        }
    }
}

fn transform_claimed(key: &str) -> bool {
    SHELL_LAYOUT.contains(&key) || has_claim(key, CLAIM_MOVED)
}

fn claimed(key: &str) -> bool {
    has_claim(key, CLAIM_ALL)
}

/// Y-axis bucket index for fast spatial queries over rects without changing
/// exact containment/ordering semantics.
struct YBands {
    min_y: f32,
    inv_step: f32,
    bands: Vec<Vec<usize>>,
}

impl YBands {
    fn from_y_ranges(ranges: impl Iterator<Item = (f32, f32)> + Clone, count: usize) -> Self {
        if count == 0 {
            return Self {
                min_y: 0.0,
                inv_step: 1.0,
                bands: Vec::new(),
            };
        }
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for (a, b) in ranges.clone() {
            if a.is_finite() && b.is_finite() && a <= b {
                min_y = min_y.min(a);
                max_y = max_y.max(b);
            }
        }
        if !min_y.is_finite() || !max_y.is_finite() {
            return Self {
                min_y: 0.0,
                inv_step: 1.0,
                bands: Vec::new(),
            };
        }
        let span = (max_y - min_y).max(1.0);
        let target = (count / 8).clamp(16, 128) as f32;
        let step = (span / target).max(16.0);
        let inv_step = 1.0 / step;
        let n = ((span * inv_step).ceil() as usize + 1).clamp(1, 256);
        let mut bands = vec![Vec::new(); n];
        for (idx, (a, b)) in ranges.enumerate() {
            if a.is_finite() && b.is_finite() && a <= b {
                let lo = Self::band_idx(min_y, inv_step, n, a);
                let hi = Self::band_idx(min_y, inv_step, n, b);
                for band in &mut bands[lo..=hi] {
                    band.push(idx);
                }
            }
        }
        Self {
            min_y,
            inv_step,
            bands,
        }
    }

    #[inline]
    fn band_idx(min_y: f32, inv_step: f32, len: usize, y: f32) -> usize {
        if len == 0 {
            return 0;
        }
        (((y - min_y) * inv_step).floor() as isize).clamp(0, len as isize - 1) as usize
    }

    #[inline]
    fn idx(&self, y: f32) -> usize {
        Self::band_idx(self.min_y, self.inv_step, self.bands.len(), y)
    }

    #[inline]
    fn band(&self, y: f32) -> &[usize] {
        if self.bands.is_empty() {
            &[]
        } else {
            &self.bands[self.idx(y)]
        }
    }
}

/// Per-overlay feature flags precomputed once per `DomOverlay::version` so
/// `underlay::flush` can skip the entire pass when no visual host overrides
/// exist and avoid unused per-node work (text-shadows, masks, filters, icons).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct UnderlayFlags {
    pub has_hidden: bool,
    pub has_color: bool,
    pub has_text_shadow: bool,
    pub has_icon_fill: bool,
    pub has_transform: bool,
    pub has_filter: bool,
    pub has_mask: bool,
    pub has_clip_path: bool,
    pub has_pseudos: bool,
    pub has_box_style: bool,
}

impl UnderlayFlags {
    pub(super) fn from_overlay(o: &crate::luna::dom::DomOverlay) -> Self {
        let mut f = Self::default();
        for (k, h) in &o.hosts {
            if k.is_empty() {
                continue;
            }
            let st = &h.style;
            let pseudo_any = |pred: fn(&crate::luna::dom::Style) -> bool| {
                h.before.as_ref().is_some_and(pred) || h.after.as_ref().is_some_and(pred)
            };
            f.has_hidden |= h.hidden();
            f.has_color |= st.color.is_some();
            f.has_text_shadow |= st.text_shadow.is_some();
            f.has_icon_fill |= st.fill.is_some() || st.color.is_some();
            f.has_transform |=
                st.transform.is_some() || st.animation.is_some() || st.custom.is_some();
            f.has_filter |= st.filter.is_some() || pseudo_any(|p| p.filter.is_some());
            f.has_mask |= st.mask_image.is_some() || pseudo_any(|p| p.mask_image.is_some());
            f.has_clip_path |= st.clip_path.is_some() || pseudo_any(|p| p.clip_path.is_some());
            f.has_pseudos |= h.before.is_some() || h.after.is_some();
            f.has_box_style |= st.background_color.is_some()
                || st.background_image.is_some()
                || st.border.is_some()
                || st.border_color.is_some()
                || st.border_width.is_some()
                || st.border_image.is_some()
                || st.box_shadow.is_some()
                || st.backdrop_filter.is_some()
                || st.custom.is_some()
                || h.glass;
        }
        f
    }

    #[inline]
    pub(super) fn any(self) -> bool {
        self.has_hidden
            || self.has_color
            || self.has_text_shadow
            || self.has_icon_fill
            || self.has_transform
            || self.has_filter
            || self.has_mask
            || self.has_clip_path
            || self.has_pseudos
            || self.has_box_style
    }
}

/// Structural indices derived solely from a [`HostTree`], cached across frames
/// by `Arc::ptr_eq` so unchanged frames (such as 60 Hz canvas or hover repaints)
/// reuse the node lookup map, rect sort, Y-band index, and ancestor tables with
/// zero per-frame allocations.
struct TreeIndex {
    tree: Arc<HostTree>,
    pos: HashMap<String, usize>,
    parent: Vec<Option<usize>>,
    held: Vec<Option<Rect>>,
    ink_holds: Vec<bool>,
    content: Vec<bool>,
    media: Vec<bool>,
    sized: Vec<(Rect, usize)>,
    sized_bands: YBands,
    over_img: Vec<bool>,
    behind_np: Vec<bool>,
    shelf_clip: Vec<Option<Rect>>,
    main_node: Option<usize>,
    main_clip: Option<Rect>,
    native_round: Vec<bool>,
}

impl TreeIndex {
    fn build(tree: Arc<HostTree>) -> Self {
        let len = tree.nodes.len();
        let mut pos: HashMap<String, usize> = HashMap::with_capacity(len);
        for (i, n) in tree.nodes.iter().enumerate() {
            pos.insert(n.key.clone(), i);
        }
        let parent: Vec<Option<usize>> = tree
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
            .collect();
        let mut held: Vec<Option<Rect>> = vec![None; len];
        let mut has_img_desc = vec![false; len];
        let mut ink_holds = vec![false; len];
        let mut has_child = vec![false; len];
        for (i, node) in tree.nodes.iter().enumerate().rev() {
            let own = node
                .rect
                .map(|b| Rect::from_min_size(egui::pos2(b[0], b[1]), egui::vec2(b[2], b[3])));
            let r = own.or(held[i]).filter(|r| r.is_positive());
            held[i] = r;
            if let Some(p) = parent[i] {
                has_child[p] = true;
                if let Some(r) = r {
                    held[p] = Some(held[p].map_or(r, |all| all.union(r)));
                }
                if has_img_desc[i] || node.tag == "img" {
                    has_img_desc[p] = true;
                }
                let has_ink_box = ink_holds[i]
                    || (node.tag != "svg" && node.rect.is_some_and(|b| b[2] > 0.0 && b[3] > 0.0));
                if has_ink_box {
                    ink_holds[p] = true;
                }
            }
        }
        let is_media_tag = |idx: usize| {
            matches!(
                tree.nodes[idx].tag.as_ref(),
                "img" | "video" | "canvas" | "svg"
            )
        };
        let media: Vec<bool> = (0..len).map(is_media_tag).collect();
        let content: Vec<bool> = (0..len)
            .map(|idx| is_media_tag(idx) || has_child[idx] || tree.nodes[idx].text.is_some())
            .collect();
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
        sized.sort_by(|a, b| a.0.area().total_cmp(&b.0.area()).then(b.1.cmp(&a.1)));
        let sized_bands = YBands::from_y_ranges(
            sized.iter().map(|(r, _)| (r.min.y - 2.0, r.max.y + 2.0)),
            sized.len(),
        );
        let mut prev_imgs: HashMap<&str, Vec<[f32; 4]>> = HashMap::new();
        let mut over_img = vec![false; len];
        for (i, n) in tree.nodes.iter().enumerate() {
            let (Some(p), Some(nr)) = (n.parent.as_deref(), n.rect) else {
                continue;
            };
            if n.tag == "img" {
                prev_imgs.entry(p).or_default().push(nr);
            } else if !has_img_desc[i]
                && let Some(imgs) = prev_imgs.get(p)
                && imgs.iter().any(|pr| {
                    (pr[0] - nr[0]).abs() < 2.0
                        && (pr[1] - nr[1]).abs() < 2.0
                        && (pr[2] - nr[2]).abs() < 2.0
                        && (pr[3] - nr[3]).abs() < 2.0
                })
            {
                over_img[i] = true;
            }
        }
        let np_covers = [keys::NOW_PLAYING, keys::NP_FULLSCREEN_VIEW]
            .into_iter()
            .any(|k| {
                pos.get(k)
                    .and_then(|&idx| tree.nodes[idx].rect)
                    .is_some_and(|b| b[2] > 0.0 && b[3] > 0.0)
            });
        let mut behind_np = vec![false; len];
        let mut shelf_clip: Vec<Option<Rect>> = vec![None; len];
        let mut native_round = vec![false; len];
        for (i, node) in tree.nodes.iter().enumerate() {
            let p = parent[i];
            if np_covers {
                let above_np_root = matches!(
                    node.key.as_str(),
                    keys::NOW_PLAYING
                        | keys::NP_FULLSCREEN
                        | keys::NP_FULLSCREEN_VIEW
                        | keys::QUEUE_WRAPPER
                        | keys::QUEUE_PANEL
                        | keys::FOOTER
                        | keys::BAR
                        | keys::MODAL
                        | keys::CONTEXT_MENU
                );
                let behind_np_root = matches!(
                    node.key.as_str(),
                    keys::MAIN_CONTAINER
                        | keys::CONTAINER_ROW
                        | keys::SIDEBAR
                        | keys::MAIN
                        | keys::MAIN_CONTENT
                        | keys::HEADER
                );
                behind_np[i] = if above_np_root {
                    false
                } else if behind_np_root {
                    true
                } else {
                    p.is_some_and(|pi| behind_np[pi])
                };
            }
            let own = node
                .rect
                .map(|b| Rect::from_min_size(egui::pos2(b[0], b[1]), egui::vec2(b[2], b[3])));
            shelf_clip[i] = if node.key.starts_with("shelf:") {
                own.filter(|r| r.is_positive())
                    .or_else(|| p.and_then(|pi| shelf_clip[pi]))
            } else {
                p.and_then(|pi| shelf_clip[pi])
            };
            native_round[i] = node_native_round(node, p.map(|pi| &tree.nodes[pi]));
        }
        let main_node = pos.get(keys::MAIN).copied();
        let main_clip = main_node
            .and_then(|m| tree.nodes[m].rect)
            .map(|b| Rect::from_min_size(egui::pos2(b[0], b[1]), egui::vec2(b[2], b[3])))
            .filter(|r| r.is_positive());
        Self {
            tree,
            pos,
            parent,
            held,
            ink_holds,
            content,
            media,
            sized,
            sized_bands,
            over_img,
            behind_np,
            shelf_clip,
            main_node,
            main_clip,
            native_round,
        }
    }
}

/// The parts the pass drew, in paint order, and the tree's shape: whose
/// each drawn shape is.
struct Drawn {
    /// Per layer, `(shape_start_idx, part_node, part_rect)` sorted stably by
    /// `shape_start_idx`.
    parts_by_layer: HashMap<LayerId, Vec<(usize, usize, Option<Rect>)>>,
    /// Shared cached tree indices (`parent`, `sized`, `sized_bands`, `content`, `media`).
    index: Arc<TreeIndex>,
    /// Parent pointers for synthetic `::before` and `::after` boxes appended
    /// at indices `>= real`.
    extra_up: Vec<Option<usize>>,
    /// How many are the tree's own: the rest are `::before` and `::after`
    /// boxes, which hold nothing.
    real: usize,
}

impl Drawn {
    fn new(
        parts: impl Iterator<Item = (LayerId, usize, usize, Option<Rect>)>,
        index: Arc<TreeIndex>,
    ) -> Self {
        let mut parts_by_layer: HashMap<LayerId, Vec<(usize, usize, Option<Rect>)>> =
            HashMap::new();
        for (layer, at, part, rect) in parts {
            parts_by_layer
                .entry(layer)
                .or_default()
                .push((at, part, rect));
        }
        for list in parts_by_layer.values_mut() {
            list.sort_by_key(|p| p.0);
        }
        let real = index.tree.nodes.len();
        Self {
            parts_by_layer,
            index,
            extra_up: Vec::new(),
            real,
        }
    }

    fn push_pseudo(&mut self, parent: usize) -> usize {
        let idx = self.real + self.extra_up.len();
        self.extra_up.push(Some(parent));
        idx
    }

    #[inline]
    fn parent_of(&self, node: usize) -> Option<usize> {
        if node < self.real {
            self.index.parent.get(node).copied().flatten()
        } else {
            self.extra_up.get(node - self.real).copied().flatten()
        }
    }

    #[inline]
    fn real_node(&self, node: usize) -> usize {
        if node < self.real {
            node
        } else {
            self.parent_of(node).unwrap_or(node)
        }
    }

    fn has_content(&self, node: usize) -> bool {
        self.index.content.get(node).copied().unwrap_or(false)
    }

    fn is_media(&self, node: usize) -> bool {
        self.index.media.get(node).copied().unwrap_or(false)
    }

    /// Element `a` is `b` or inside it.
    fn within(&self, mut a: usize, b: usize) -> bool {
        loop {
            if a == b {
                return true;
            }
            match self.parent_of(a) {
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
        let media_node = self.is_media(node);
        self.index
            .sized_bands
            .band(bounds.center().y)
            .iter()
            .find_map(|&si| {
                let (r, owner) = self.index.sized[si];
                if !r.expand(2.0).contains_rect(bounds) {
                    return None;
                }
                // An ancestor whose visible/viewport box is smaller than `node`
                // (such as `MAIN_CONTENT` above a floating player bar while
                // `PAGE` extends beneath it) must not steal shapes inside `node`.
                if owner != node && self.within(node, owner) {
                    return None;
                }
                // An empty leaf sibling overlay (e.g. a glare/scrim div)
                // never owns a media element's painted shapes.
                if media_node
                    && !self.has_content(owner)
                    && !self.within(owner, node)
                    && !self.within(node, owner)
                {
                    return None;
                }
                Some(owner)
            })
            .is_none_or(|owner| self.within(owner, node))
    }

    /// Shape `idx` of `layer`, drawn in `bounds`, is not the element
    /// `node`'s: the part that drew it is neither round `node` nor in it,
    /// and drew it in its own box.
    fn foreign(&self, layer: LayerId, idx: usize, bounds: Rect, node: usize) -> bool {
        let Some(list) = self.parts_by_layer.get(&layer) else {
            return false;
        };
        let k = list.partition_point(|p| p.0 <= idx);
        let Some((_, part, rect)) = k.checked_sub(1).map(|i| list[i]) else {
            return false;
        };
        if self.within(part, node) || self.within(node, part) {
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

fn is_zero_css_val(v: Option<&str>) -> bool {
    let Some(v) = v else {
        return false;
    };
    let s = v.trim().trim_end_matches("!important").trim();
    matches!(s, "0" | "0px" | "0%" | "0em" | "0rem" | "0vw" | "0vh")
        || s.strip_suffix("px")
            .or_else(|| s.strip_suffix('%'))
            .or_else(|| s.strip_suffix("em"))
            .or_else(|| s.strip_suffix("rem"))
            .unwrap_or(s)
            .trim()
            .parse::<f32>()
            .is_ok_and(|n| n == 0.0)
}

fn is_full_dim_val(v: Option<&str>) -> bool {
    let Some(v) = v else {
        return true;
    };
    let s = v.trim().trim_end_matches("!important").trim();
    s.is_empty() || s.eq_ignore_ascii_case("auto") || s == "100%"
}

fn has_nonzero_margin(st: &crate::luna::dom::Style) -> bool {
    [
        st.margin.as_deref(),
        st.margin_top.as_deref(),
        st.margin_right.as_deref(),
        st.margin_bottom.as_deref(),
        st.margin_left.as_deref(),
    ]
    .into_iter()
    .any(|m| m.is_some() && !is_zero_css_val(m))
}

fn is_exact_100_pct(v: Option<&str>) -> bool {
    let Some(v) = v else {
        return false;
    };
    let s = v.trim().trim_end_matches("!important").trim();
    s == "100%"
}

fn axis_full_cover(start: Option<&str>, end: Option<&str>, size: Option<&str>) -> bool {
    let both_zero = is_zero_css_val(start) && is_zero_css_val(end) && is_full_dim_val(size);
    let pct_100 = is_exact_100_pct(size)
        && start.is_none_or(|v| is_zero_css_val(Some(v)))
        && end.is_none_or(|v| is_zero_css_val(Some(v)));
    both_zero || pct_100
}

fn has_no_transform(st: &crate::luna::dom::Style) -> bool {
    st.transform.as_deref().is_none_or(|t| {
        let clean = t.trim().trim_end_matches("!important").trim();
        clean.is_empty() || clean.eq_ignore_ascii_case("none")
    })
}

/// A theme's `::before` or `::after` with a place of its own: drawn as a
/// box there, not as a layer over its whole element. Exact full-box covers
/// (`position: absolute; inset: 0;` or `top: 0; left: 0; width: 100%;
/// height: 100%;` with no nonzero margin or transform) return `false` so
/// they paint as host box layers.
pub(super) fn placed(st: &crate::luna::dom::Style) -> bool {
    let Some(pos) = st.position.as_deref().map(str::trim) else {
        return false;
    };
    let is_fixed = pos.eq_ignore_ascii_case("fixed");
    let is_abs = pos.eq_ignore_ascii_case("absolute");
    if !is_fixed && !is_abs {
        return false;
    }
    let has_geom = [
        &st.left, &st.right, &st.top, &st.bottom, &st.width, &st.height,
    ]
    .iter()
    .any(|side| side.is_some());
    if !has_geom {
        return false;
    }
    if is_abs
        && axis_full_cover(st.left.as_deref(), st.right.as_deref(), st.width.as_deref())
        && axis_full_cover(
            st.top.as_deref(),
            st.bottom.as_deref(),
            st.height.as_deref(),
        )
        && !has_nonzero_margin(st)
        && has_no_transform(st)
    {
        return false;
    }
    true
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
    if st.has_content() {
        return Some(st.clone());
    }
    let TidalPseudo::Box(own) = tidal_pseudo::of(node, after)? else {
        return None;
    };
    let mut all = serde_json::to_value(own).ok()?;
    if let Some(map) = all.as_object_mut()
        && !map.contains_key("border-radius")
    {
        const CORNERS: [&str; 4] = [
            "border-top-left-radius",
            "border-top-right-radius",
            "border-bottom-right-radius",
            "border-bottom-left-radius",
        ];
        if CORNERS.iter().any(|k| map.contains_key(*k)) {
            let folded = CORNERS
                .map(|k| {
                    map.get(k)
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.split_whitespace().next())
                        .unwrap_or("0px")
                })
                .join(" ");
            map.insert("border-radius".into(), serde_json::Value::String(folded));
        }
    }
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
    /// Rect to paint into (may be inset for a parent's `border-box` border or
    /// expanded for this node's own `content-box` border).
    rect: Rect,
    /// Original DOM rect used to match drawn shapes (`inside` / `mostly_in` / `round`).
    match_rect: Rect,
    /// The styled ancestor elements with `opacity` set.
    within: Vec<String>,
    /// Native pill/circle button (`_marketButton_` / `_iconOnly_`): keeps full
    /// pill/circle rounding when a theme styles its fill without overriding
    /// `border-radius`.
    native_round: bool,
}

fn node_has_class(node: &crate::luna::dom::HostNode, needle: &str) -> bool {
    node.attrs
        .iter()
        .any(|(k, v)| k == "class" && v.contains(needle))
}

fn node_native_round(
    node: &crate::luna::dom::HostNode,
    parent: Option<&crate::luna::dom::HostNode>,
) -> bool {
    let has_class = |needle: &str| node_has_class(node, needle);
    let parent_has = |needle: &str| parent.is_some_and(|p| node_has_class(p, needle));
    has_class("_iconOnly_")
        || has_class("_marketButton_")
        || has_class("_fx_e9c441f")
        || has_class("css-75d7zy")
        || has_class("css-bzw2lh")
        || has_class("_button_c372e89")
        || has_class("_round_5776dee")
        || has_class("_playButtonCentered_")
        || (has_class("_iconButton_4b3ed40") && !has_class("_notCircleIcon_"))
        || (node.tag == "button" && parent_has("_favoriteButtonContainer_"))
        || (has_class("_overlay_91ba65b") && parent_has("_round_5776dee"))
        || (node.tag == "label"
            && (has_class("_label_") || has_class("_checked_") || has_class("_unchecked_")))
}

/// Border widths `[top, right, bottom, left]` and whether `box-sizing: content-box`.
fn host_border_info(
    host: &crate::luna::dom::HostOverride,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<([f32; 4], bool)> {
    let border_str = host.style.border.as_deref()?;
    let (width, color) = super::css::border(&super::resolve_vars_cow(border_str, vars))?;
    if color.a() == 0 {
        return None;
    }
    let sides = if let Some(bw) = host.style.border_width.as_deref() {
        let resolved = super::resolve_vars_cow(bw, vars);
        let parsed: Option<Vec<f32>> = super::css::words(&resolved)
            .iter()
            .map(|w| super::css::border_length(w, 14.0, viewport))
            .collect();
        match parsed.as_deref() {
            Some([a]) => [*a; 4],
            Some([v, h]) => [*v, *h, *v, *h],
            Some([t, h, b]) => [*t, *h, *b, *h],
            Some([t, r, b, l, ..]) => [*t, *r, *b, *l],
            _ => [width; 4],
        }
    } else {
        [width; 4]
    };
    let sides = sides.map(|w| if w.is_finite() { w.max(0.0) } else { 0.0 });
    if !sides.iter().any(|w| *w > 0.0) {
        return None;
    }
    let content_box = host.style.box_sizing.as_deref().is_some_and(|b| {
        b.trim()
            .trim_end_matches("!important")
            .trim()
            .eq_ignore_ascii_case("content-box")
    });
    Some((sides, content_box))
}

#[inline]
fn inset_per_axis(r: Rect, sides: [f32; 4]) -> Rect {
    let [t, right, b, l] = sides;
    let (min_x, max_x) = if r.width() - (l + right) >= 1.0 {
        (r.min.x + l, r.max.x - right)
    } else {
        (r.min.x, r.max.x)
    };
    let (min_y, max_y) = if r.height() - (t + b) >= 1.0 {
        (r.min.y + t, r.max.y - b)
    } else {
        (r.min.y, r.max.y)
    };
    Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y))
}

#[inline]
fn clamp_to_parent_content(r: Rect, parent_outer: Rect, parent_content: Rect) -> Rect {
    let mut min_x = r.min.x;
    let mut max_x = r.max.x;
    if r.min.x >= parent_outer.min.x - 2.0
        && r.max.x <= parent_outer.max.x + 2.0
        && parent_content.width() >= 1.0
    {
        let next_min = min_x.max(parent_content.min.x);
        let next_max = max_x.min(parent_content.max.x);
        if next_max - next_min >= 1.0 {
            min_x = next_min;
            max_x = next_max;
        }
    }
    let mut min_y = r.min.y;
    let mut max_y = r.max.y;
    if r.min.y >= parent_outer.min.y - 2.0
        && r.max.y <= parent_outer.max.y + 2.0
        && parent_content.height() >= 1.0
    {
        let next_min = min_y.max(parent_content.min.y);
        let next_max = max_y.min(parent_content.max.y);
        if next_max - next_min >= 1.0 {
            min_y = next_min;
            max_y = next_max;
        }
    }
    Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y))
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
/// Border widths `[top, right, bottom, left]` and whether `box-sizing: content-box`.
type BorderInfo = ([f32; 4], bool);
type BorderInfoCache = (
    u64,
    [f32; 2],
    HashMap<String, Option<BorderInfo>>,
    HashMap<u64, (String, Option<BorderInfo>)>,
);
type CachedTextShadow = Option<Arc<[super::super::theme_layout::TextShadowLayer]>>;
type TextShadowCache = (u64, [f32; 2], HashMap<String, CachedTextShadow>);
type LayerBounds = HashMap<LayerId, Vec<Rect>>;

/// Bounding rect of `Shape::Text` runs inside `shape` alone, skipping sibling
/// meshes/rects in `Shape::Vec` wrappers created by `paint_boxes`.
fn words_bounding_rect(shape: &egui::Shape) -> Rect {
    match shape {
        egui::Shape::Text(t) => t.visual_bounding_rect(),
        egui::Shape::Vec(all) => {
            let mut r = Rect::NOTHING;
            for s in all {
                r = r.union(words_bounding_rect(s));
            }
            r
        }
        _ => Rect::NOTHING,
    }
}

fn shapes_bounds(shapes: &[egui::Shape]) -> Rect {
    let mut r = Rect::NOTHING;
    for s in shapes {
        r = r.union(s.visual_bounding_rect());
    }
    r
}

fn ensure_layer_bounds<'a>(
    cache: &'a mut LayerBounds,
    list: &egui::layers::PaintList,
    layer: LayerId,
) -> &'a [Rect] {
    let expected = list.next_idx().0;
    let valid = cache.get(&layer).is_some_and(|b| b.len() == expected);
    if !valid {
        let computed: Vec<Rect> = list
            .all_entries()
            .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect))
            .collect();
        cache.insert(layer, computed);
    }
    cache.get(&layer).map(Vec::as_slice).unwrap_or(&[])
}

enum InkedColor {
    Static(Option<egui::Color32>),
    Dynamic { key: String, clipped_text: bool },
}

struct PreparedFilter {
    r: Rect,
    node: usize,
    filter: Option<crate::css_filter::ColorFilter>,
    has_color_steps: bool,
    blur: f32,
    key_hash: u64,
    style_hash: u64,
    opacity: f32,
    drop_shadows: Vec<super::super::theme_layout::BoxShadowLayer>,
    corners: CornerRadius,
}

enum ParsedMask {
    Linear(super::LinearMask, Option<Vec<(Rect, f32)>>),
    Radial(super::RadialMask),
    Composite(super::css_mask::CompositeMask),
}

struct PreparedMask {
    r: Rect,
    node: usize,
    mask: ParsedMask,
}

struct RawMaskItem {
    layer: LayerId,
    r: Rect,
    image: String,
    size: Option<String>,
    position: Option<String>,
    repeat: Option<String>,
    composite: Option<String>,
    node: usize,
    em: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FlushPlanKey {
    tree_ptr: usize,
    theme_gen: u64,
    viewport: [u32; 2],
    ppp: u32,
    claims_gen: u64,
    parts_hash: u64,
}

type MoverItem = (String, Rect, usize, Rect, egui::Vec2, egui::Vec2);
type BoxLayerPlan = (LayerId, Vec<Boxed>, Vec<(Rect, usize)>, YBands);
type IconLayerPlan = (LayerId, Vec<(Rect, egui::Color32)>, YBands);
type InkedLayerPlan = (LayerId, Vec<(Rect, InkedColor)>, YBands);
type TextShadowLayerPlan = (LayerId, Vec<(Rect, CachedTextShadow)>, YBands);
type ClipPathLayerPlan = (
    LayerId,
    Vec<(Rect, super::css_clip::ClipShape, usize)>,
    YBands,
);
type RawInkedEntry = (LayerId, Rect, Option<(String, bool, bool)>);

struct FlushPlan {
    key: FlushPlanKey,
    parts: Vec<(String, LayerId, usize)>,
    empty: bool,
    boxes: Vec<BoxLayerPlan>,
    mover_layers: Vec<(LayerId, Vec<MoverItem>)>,
    icon_layers: Vec<IconLayerPlan>,
    inked_layers: Vec<InkedLayerPlan>,
    text_shadow_layers: Vec<TextShadowLayerPlan>,
    filter_layers: Vec<(LayerId, Vec<PreparedFilter>, YBands)>,
    mask_layers: Vec<(LayerId, Vec<PreparedMask>, YBands)>,
    clip_path_layers: Vec<ClipPathLayerPlan>,
    drawn: Drawn,
    shell_floor: Vec<(LayerId, usize)>,
}

fn hash_parts(parts: &[(String, LayerId, usize)]) -> u64 {
    let mut h = DefaultHasher::new();
    parts.len().hash(&mut h);
    for (k, layer, at) in parts {
        k.hash(&mut h);
        layer.hash(&mut h);
        at.hash(&mut h);
    }
    h.finish()
}

#[derive(Default)]
pub(super) struct Underlay {
    /// The parts that painted their own theme layers this pass: the layer
    /// they drew in and how much of it was drawn by then.
    parts: Vec<(String, LayerId, usize)>,
    /// Per-pass dedup for `parts`, cleared when `flush` drains `parts`.
    parts_seen: HashSet<String>,
    /// Keys painted by native parts during this frame (kept across `flush`
    /// so `looks_report` reads accurate status until the next `begin_frame`).
    #[cfg(any(test, feature = "demo"))]
    seen: HashSet<String>,
    /// The elements as this pass drew them.
    pub(super) now: Option<Arc<HostTree>>,
    /// Cached structural index for `now`, reused across unchanged frames via `Arc::ptr_eq`.
    tree_index: Option<Arc<TreeIndex>>,
    /// Cached per-frame underlay plan reused across unchanged animation frames
    /// (same `HostTree`, `overlay.version`, viewport, `ppp`, claims, and parts).
    plan: Option<Arc<FlushPlan>>,
    /// Each `::before` and `::after` as a box of its own, for the overlay
    /// they were made of: its key to its style, `None` for no box.
    pseudo: (u64, HashMap<String, Option<crate::luna::dom::Style>>),
    /// Synthetic `HostOverride`s for placed `::before`/`::after` boxes of the
    /// current overlay version (avoids `Arc::make_mut` on `State::overlay`).
    pseudo_hosts: (u64, HashMap<String, crate::luna::dom::HostOverride>),
    /// Memoized parsed [`host_border_info`] per host key for `(overlay.version, viewport)`.
    border_info: BorderInfoCache,
    /// Memoized parsed `text-shadow` layers per owner key for `(overlay.version, viewport)`.
    text_shadows: TextShadowCache,
    /// The elements whose boxes were painted here last pass (for the looks
    /// report).
    #[cfg(any(test, feature = "demo"))]
    painted: HashSet<String>,
}

impl Underlay {
    pub(super) fn clear_plan(&mut self) {
        self.plan = None;
    }

    /// Carries overlay-keyed underlay caches (`pseudo`, `pseudo_hosts`,
    /// `border_info`, `text_shadows`) across differential overlay updates when
    /// root theme globals stayed unchanged, retaining only entries whose base
    /// host key is not in `changed` (`None` means all host overrides are identical).
    pub(super) fn carry_overlay(&mut self, from: u64, to: u64, changed: Option<&HashSet<&str>>) {
        if changed.is_some() {
            self.plan = None;
        }
        let unchanged = |key: &str, changed: &HashSet<&str>| {
            let base = key
                .strip_suffix("::before")
                .or_else(|| key.strip_suffix("::after"))
                .unwrap_or(key);
            !changed.contains(base)
        };
        if self.pseudo.0 == from {
            if let Some(changed) = changed {
                self.pseudo.1.retain(|k, _| unchanged(k, changed));
            }
            self.pseudo.0 = to;
        }
        if self.pseudo_hosts.0 == from {
            if let Some(changed) = changed {
                self.pseudo_hosts.1.retain(|k, _| unchanged(k, changed));
            }
            self.pseudo_hosts.0 = to;
        }
        if self.border_info.0 == from {
            if let Some(changed) = changed {
                self.border_info.2.retain(|k, _| unchanged(k, changed));
                self.border_info.3.retain(|_, (k, _)| unchanged(k, changed));
            }
            self.border_info.0 = to;
        }
        if self.text_shadows.0 == from {
            if let Some(changed) = changed {
                self.text_shadows.2.retain(|k, _| unchanged(k, changed));
            }
            self.text_shadows.0 = to;
        }
    }
    /// Clears per-frame pass tracking at frame start (`begin_frame`), keeping
    /// `seen` intact after `end_frame` so `looks_report` reads accurate status.
    pub(super) fn begin_frame(&mut self) {
        self.parts.clear();
        self.parts_seen.clear();
        #[cfg(any(test, feature = "demo"))]
        {
            self.seen.clear();
            self.painted.clear();
        }
    }

    pub(super) fn pseudo_host(
        &self,
        key: &str,
        version: u64,
    ) -> Option<&crate::luna::dom::HostOverride> {
        (self.pseudo_hosts.0 == version)
            .then(|| self.pseudo_hosts.1.get(key))
            .flatten()
    }

    /// For the looks report: a native part paints `key`'s box, a part
    /// painted its own layers from it, its box was painted here.
    #[cfg(any(test, feature = "demo"))]
    pub(super) fn status(&self, key: &str) -> [bool; 3] {
        [
            fill_claimed(key)
                || border_claimed(key)
                || layers_claimed(key)
                || shadow_claimed(key)
                || backdrop_claimed(key),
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
        if s.underlay.parts_seen.insert(key.to_string()) {
            s.underlay.parts.push((key.to_string(), layer, at));
        }
        #[cfg(any(test, feature = "demo"))]
        s.underlay.seen.insert(key.to_string());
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

enum FlushInput {
    Cached(Arc<FlushPlan>),
    Build(Box<RawFlushData>),
}

struct RawFlushData {
    key: FlushPlanKey,
    theme_version: u64,
    parts: Vec<(String, LayerId, usize)>,
    boxes: Layered,
    movers: Vec<(LayerId, String, Rect, usize)>,
    filters: Vec<(LayerId, Rect, String, usize, String, bool)>,
    inked: Vec<RawInkedEntry>,
    text_shadows: Vec<(LayerId, Rect, CachedTextShadow)>,
    masks: Vec<RawMaskItem>,
    clip_paths: Vec<(LayerId, Rect, super::css_clip::ClipShape, usize)>,
    icons: Vec<(LayerId, Rect, String, String)>,
    drawn: Drawn,
    shell_floor: Vec<(LayerId, usize)>,
}

/// Paints the boxes themes give the elements no native part paints, at
/// the end of the pass.
pub(super) fn flush(ctx: &egui::Context) {
    if !on() {
        return;
    }
    let _timer = crate::luna::ui_stats::time_underlay_flush();
    let ppp = ctx.pixels_per_point();
    let input = with(|s| {
        let parts = std::mem::take(&mut s.underlay.parts);
        s.underlay.parts_seen.clear();
        s.moved.clear();
        #[cfg(any(test, feature = "demo"))]
        s.underlay.painted.clear();
        let tree = s.underlay.now.clone();
        let flags = s.underlay_flags;
        if !flags.any() {
            crate::luna::ui_stats::record_underlay_skipped();
            return None;
        }
        let tree = tree?;
        let plan_key = FlushPlanKey {
            tree_ptr: Arc::as_ptr(&tree) as usize,
            theme_gen: s.theme_gen,
            viewport: [s.frame.viewport[0].to_bits(), s.frame.viewport[1].to_bits()],
            ppp: ppp.to_bits(),
            claims_gen: claims_gen(),
            parts_hash: hash_parts(&parts),
        };
        if let Some(cached) = &s.underlay.plan
            && cached.key == plan_key
            && Arc::ptr_eq(&cached.drawn.index.tree, &tree)
            && cached.parts == parts
        {
            crate::luna::ui_stats::record_underlay_cache_hit();
            return Some(FlushInput::Cached(Arc::clone(cached)));
        }
        let index = match &s.underlay.tree_index {
            Some(cached) if Arc::ptr_eq(&cached.tree, &tree) => {
                crate::luna::ui_stats::record_underlay_cache_hit();
                Arc::clone(cached)
            }
            _ => {
                let built = Arc::new(TreeIndex::build(Arc::clone(&tree)));
                s.underlay.tree_index = Some(Arc::clone(&built));
                built
            }
        };
        let pos = &index.pos;
        let held = &index.held;
        let ink_holds = &index.ink_holds;
        let len = tree.nodes.len();
        // The layer of the nearest part above each element (elements are
        // in document order, a parent before its own).
        let mut scope: Vec<Option<(LayerId, usize)>> = vec![None; len];
        for (key, layer, at) in &parts {
            if let Some(&i) = pos.get(key.as_str()) {
                scope[i] = Some((*layer, *at));
            }
        }
        let mut hidden = if flags.has_hidden {
            vec![false; len]
        } else {
            Vec::new()
        };
        // Whose each shape is.
        let mut drawn = Drawn::new(
            parts.iter().filter_map(|(key, layer, at)| {
                let i = *pos.get(key.as_str())?;
                Some((*layer, *at, i, held[i]))
            }),
            Arc::clone(&index),
        );
        // The `::before` and `::after` boxes and parsed border info of this overlay.
        if s.underlay.pseudo.0 != s.overlay.version {
            s.underlay.pseudo = (s.overlay.version, HashMap::new());
            s.underlay.pseudo_hosts = (s.overlay.version, HashMap::new());
        } else if s.underlay.pseudo_hosts.0 != s.overlay.version {
            s.underlay.pseudo_hosts = (s.overlay.version, HashMap::new());
        }
        if s.underlay.border_info.0 != s.overlay.version
            || s.underlay.border_info.1 != s.frame.viewport
        {
            s.underlay.border_info = (
                s.overlay.version,
                s.frame.viewport,
                HashMap::new(),
                HashMap::new(),
            );
        }
        if s.underlay.text_shadows.0 != s.overlay.version
            || s.underlay.text_shadows.1 != s.frame.viewport
        {
            s.underlay.text_shadows = (s.overlay.version, s.frame.viewport, HashMap::new());
        }
        let need_boxes = flags.has_box_style
            || flags.has_pseudos
            || flags.has_transform
            || flags.has_filter
            || flags.has_mask
            || flags.has_clip_path;
        // Per-node effective outer rect and inner content box (accounting for
        // parent `border-box` borders so same-rect child borders/fills nest
        // cleanly inside parent borders).
        let mut eff_outer: Vec<Option<Rect>> = if need_boxes {
            vec![None; len]
        } else {
            Vec::new()
        };
        let mut eff_content: Vec<Option<Rect>> = if need_boxes {
            vec![None; len]
        } else {
            Vec::new()
        };
        // By layer, in the order the layers come up.
        let mut boxes: Layered = Vec::new();
        // The elements a theme transforms, innermost first.
        let mut movers: Vec<(LayerId, String, Rect, usize)> = Vec::new();
        // The elements a theme filters, with the filter as written, host key,
        // and whether the host has native circular rounding (for `drop-shadow`).
        let mut filters: Vec<(LayerId, Rect, String, usize, String, bool)> = Vec::new();
        // Every drawn element's box, and whether its words are to colour
        // (`(key, clipped_text, is_animated)`).
        let mut inked: Vec<RawInkedEntry> = Vec::new();
        let mut any_ink = false;
        // Every drawn element's box and its effective inherited `text-shadow`
        // layers, shared via `Arc` and memoized per owner across frames.
        let mut text_shadows: Vec<(LayerId, Rect, CachedTextShadow)> = Vec::new();
        let mut text_shadow_owner: Vec<Option<usize>> = if flags.has_text_shadow {
            vec![None; len]
        } else {
            Vec::new()
        };
        let mut owner_ts_resolved: Vec<Option<CachedTextShadow>> = if flags.has_text_shadow {
            vec![None; len]
        } else {
            Vec::new()
        };
        let mut any_text_shadow = false;
        // Native anchors carrying `mask-image` (gradients or `url(...)`).
        let mut masks: Vec<RawMaskItem> = Vec::new();
        // Native anchors carrying `clip-path` (`inset`, `circle`, `ellipse`, `polygon`).
        let mut clip_paths: Vec<(LayerId, Rect, super::css_clip::ClipShape, usize)> = Vec::new();
        // The icons a theme colours and no part reads: the `svg`, and
        // what it holds that the theme fills.
        let mut icons: Vec<(LayerId, Rect, String, String)> = Vec::new();
        for (i, node) in tree.nodes.iter().enumerate() {
            let parent_idx = index.parent[i];
            if scope[i].is_none() {
                scope[i] = parent_idx.and_then(|p| scope[p]);
            }
            let host_ref = s.overlay.hosts.get(&node.key);
            if flags.has_hidden {
                let above = parent_idx.is_some_and(|p| hidden[p]);
                let own_hidden = host_ref.is_some_and(|h| h.hidden());
                hidden[i] = above || own_hidden;
            }
            if index.behind_np[i] {
                continue;
            }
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
            if flags.has_hidden && hidden[i] {
                // What was drawn in its box, and in those of what it
                // holds, is taken out.
                if let Some(r) = own.filter(|r| r.is_positive()) {
                    let slot = slot_of(&mut boxes);
                    boxes[slot].2.push((r, i));
                }
                continue;
            }
            if let Some(r) = own.filter(|r| r.is_positive()) {
                if flags.has_color {
                    let entry = host_ref
                        .filter(|h| {
                            h.style.color.is_some() && !ink_holds[i] && !words_claimed(&node.key)
                        })
                        .map(|h| {
                            let clipped_text =
                                h.style.background_clip.as_deref().is_some_and(|v| {
                                    v.trim()
                                        .trim_end_matches("!important")
                                        .trim()
                                        .eq_ignore_ascii_case("text")
                                });
                            let is_dynamic = super::moving(&h.style, "color").is_some();
                            (node.key.clone(), clipped_text, is_dynamic)
                        });
                    any_ink |= entry.is_some();
                    inked.push((layer, r, entry));
                }
                if flags.has_text_shadow {
                    let own_ts = host_ref.and_then(|h| h.style.text_shadow.as_deref());
                    text_shadow_owner[i] = match own_ts {
                        Some(raw) => {
                            let clean = raw.trim().trim_end_matches("!important").trim();
                            if clean.is_empty() || clean.eq_ignore_ascii_case("none") {
                                None
                            } else {
                                Some(i)
                            }
                        }
                        None => parent_idx.and_then(|p| text_shadow_owner[p]),
                    };
                    if text_shadow_claimed(&node.key) {
                        text_shadows.push((layer, r, None));
                    } else if let Some(owner_idx) = text_shadow_owner[i] {
                        let cached = owner_ts_resolved[owner_idx]
                            .get_or_insert_with(|| {
                                let owner_key = &tree.nodes[owner_idx].key;
                                if let Some(hit) = s.underlay.text_shadows.2.get(owner_key.as_str())
                                {
                                    return hit.clone();
                                }
                                let parsed = s.overlay.hosts.get(owner_key.as_str()).and_then(
                                    |owner_host| {
                                        let em = owner_host
                                            .style
                                            .font_size
                                            .as_deref()
                                            .and_then(|v| {
                                                super::css::length(
                                                    &super::resolve_vars_cow(v, &s.vars),
                                                    14.0,
                                                    14.0,
                                                    s.frame.viewport,
                                                )
                                            })
                                            .filter(|n| *n > 0.0)
                                            .unwrap_or(14.0);
                                        let layers = super::super::theme_layout::text_shadows(
                                            owner_host.style.text_shadow.as_deref(),
                                            &s.vars,
                                            s.frame.viewport,
                                            em,
                                        );
                                        (!layers.is_empty()).then(|| Arc::<[_]>::from(layers))
                                    },
                                );
                                s.underlay
                                    .text_shadows
                                    .2
                                    .insert(owner_key.clone(), parsed.clone());
                                parsed
                            })
                            .clone();
                        if cached.is_some() {
                            any_text_shadow = true;
                        }
                        text_shadows.push((layer, r, cached));
                    } else {
                        text_shadows.push((layer, r, None));
                    }
                }
                if flags.has_icon_fill && node.tag == "svg" {
                    let free = |key: &str| !claimed(key) && !words_claimed(key);
                    let parent_claimed_same_rect = parent_idx.is_some_and(|p| {
                        words_claimed(&tree.nodes[p].key) && tree.nodes[p].rect == node.rect
                    });
                    let inks =
                        host_ref.is_some_and(|h| h.style.fill.is_some() || h.style.color.is_some());
                    if !parent_claimed_same_rect && free(&node.key) && inks {
                        icons.push((layer, r, node.key.clone(), node.key.clone()));
                    }
                }
            }
            // What an `svg` holds (`use`, `path`) with a fill of its own.
            if flags.has_icon_fill
                && let Some(p) = parent_idx
                && tree.nodes[p].tag == "svg"
                && !(flags.has_hidden && hidden[p])
                && !claimed(&node.key)
                && !claimed(&tree.nodes[p].key)
                && !words_claimed(&tree.nodes[p].key)
                && host_ref.is_some_and(|h| h.style.fill.is_some())
                && let Some(b) = tree.nodes[p].rect
            {
                let r = Rect::from_min_size(egui::pos2(b[0], b[1]), egui::vec2(b[2], b[3]));
                let icon = tree.nodes[p].key.clone();
                icons.retain(|(_, _, key, _)| *key != icon);
                if r.is_positive() {
                    icons.push((layer, r, icon, node.key.clone()));
                }
            }
            if !need_boxes {
                continue;
            }
            let raw_r = own.or(held[i]).filter(|r| r.is_positive());
            let clamped_r = raw_r.map(|r| {
                if let Some(p) = parent_idx
                    && let (Some(po), Some(pc)) = (eff_outer[p], eff_content[p])
                {
                    clamp_to_parent_content(r, po, pc)
                } else {
                    r
                }
            });
            let border_info = host_ref.and_then(|h| {
                if let Some(&cached) = s.underlay.border_info.2.get(&node.key) {
                    cached
                } else {
                    let hash = super::hash_host(h);
                    let computed = if let Some((sample, cached)) =
                        s.underlay.border_info.3.get(&hash)
                        && s.overlay.hosts.get(sample.as_str()) == Some(h)
                    {
                        *cached
                    } else {
                        let parsed = host_border_info(h, &s.vars, s.frame.viewport);
                        s.underlay
                            .border_info
                            .3
                            .entry(hash)
                            .or_insert_with(|| (node.key.clone(), parsed));
                        parsed
                    };
                    s.underlay.border_info.2.insert(node.key.clone(), computed);
                    computed
                }
            });
            if let Some(r) = clamped_r {
                match border_info {
                    Some((sides, true)) => {
                        // `content-box`: border expands outward around `r`, children keep `r`.
                        let paint_r = if !border_claimed(&node.key) {
                            Rect::from_min_max(
                                r.min - egui::vec2(sides[3], sides[0]),
                                r.max + egui::vec2(sides[1], sides[2]),
                            )
                        } else {
                            r
                        };
                        eff_outer[i] = Some(paint_r);
                        eff_content[i] = Some(r);
                    }
                    Some((sides, false)) => {
                        // `border-box`: border sits inside `r`, children inset into `content`.
                        eff_outer[i] = Some(r);
                        eff_content[i] = Some(inset_per_axis(r, sides));
                    }
                    None => {
                        eff_outer[i] = Some(r);
                        eff_content[i] = Some(r);
                    }
                }
            } else if let Some(p) = parent_idx {
                eff_outer[i] = eff_outer[p];
                eff_content[i] = eff_content[p];
            }
            let Some(host) = host_ref else {
                continue;
            };
            let Some(raw_r) = raw_r else {
                continue;
            };
            let r = eff_outer[i].unwrap_or(raw_r);
            if flags.has_transform
                && (host.style.transform.is_some() || host.style.animation.is_some())
                && !transform_claimed(&node.key)
            {
                movers.push((layer, node.key.clone(), r, i));
            }
            let native_round = index.native_round[i];
            if flags.has_filter
                && let Some(f) = host.style.filter.as_deref()
                && !filter_claimed(&node.key)
            {
                filters.push((
                    layer,
                    r,
                    super::resolve_vars_cow(f, &s.vars).into_owned(),
                    i,
                    node.key.clone(),
                    native_round,
                ));
            }
            if flags.has_mask
                && let Some(m) = host.style.mask_image.as_deref()
            {
                let resolved = super::resolve_vars_cow(m, &s.vars);
                if super::css_mask::has_supported_mask(&resolved) {
                    let em = host
                        .style
                        .font_size
                        .as_deref()
                        .and_then(|v| {
                            super::css::length(
                                &super::resolve_vars_cow(v, &s.vars),
                                14.0,
                                14.0,
                                s.frame.viewport,
                            )
                        })
                        .filter(|n| *n > 0.0)
                        .unwrap_or(14.0);
                    let opt_res = |opt: Option<&String>| {
                        opt.map(|v| super::resolve_vars_cow(v, &s.vars).into_owned())
                    };
                    masks.push(RawMaskItem {
                        layer,
                        r,
                        image: resolved.into_owned(),
                        size: opt_res(host.style.mask_size.as_ref()),
                        position: opt_res(host.style.mask_position.as_ref()),
                        repeat: opt_res(host.style.mask_repeat.as_ref()),
                        composite: opt_res(host.style.mask_composite.as_ref()),
                        node: i,
                        em,
                    });
                }
            }
            if flags.has_clip_path
                && let Some(cp) = host.style.clip_path.as_deref()
            {
                let resolved = super::resolve_vars_cow(cp, &s.vars);
                let em = host
                    .style
                    .font_size
                    .as_deref()
                    .and_then(|v| {
                        super::css::length(
                            &super::resolve_vars_cow(v, &s.vars),
                            14.0,
                            14.0,
                            s.frame.viewport,
                        )
                    })
                    .filter(|n| *n > 0.0)
                    .unwrap_or(14.0);
                if let Some(shape) =
                    super::css_clip::parse_clip_path(&resolved, r, em, s.frame.viewport)
                {
                    clip_paths.push((layer, r, shape, i));
                }
            }
            if !flags.has_box_style && !flags.has_pseudos {
                continue;
            }
            let skip_fill = fill_claimed(&node.key);
            let skip_border = border_claimed(&node.key);
            let skip_layers = layers_claimed(&node.key);
            let skip_shadow = shadow_claimed(&node.key);
            let skip_backdrop = backdrop_claimed(&node.key);
            let skip_host_box =
                skip_fill && skip_border && skip_layers && skip_shadow && skip_backdrop;
            let has_pseudos = flags.has_pseudos && (host.before.is_some() || host.after.is_some());
            if skip_host_box && !has_pseudos {
                continue;
            }
            let slot = slot_of(&mut boxes);
            // The styled ancestors with `opacity`: their `opacity` multiplies
            // into this element's painted box too.
            let mut within = Vec::new();
            let mut up = node.parent.as_deref();
            while let Some(p) = up {
                if s.overlay
                    .hosts
                    .get(p)
                    .is_some_and(|h| h.style.opacity.is_some())
                {
                    within.push(p.to_string());
                }
                up = pos
                    .get(p)
                    .and_then(|i| tree.nodes[*i].parent.as_deref())
                    .filter(|next| *next != p);
            }
            let _ = at;
            // Positioned `::before` and `::after` sub-boxes (`placed(style)`)
            // always paint here at their own `pseudo_rect` (since `box_layers`
            // skips them even on natively painted hosts), while TIDAL-own
            // restyled pseudos paint here when `!skip_layers`.
            if has_pseudos {
                let pseudo_host_r = eff_content[i].unwrap_or(r);
                for (after, st) in [(false, host.before.as_ref()), (true, host.after.as_ref())] {
                    let Some(st) = st else {
                        continue;
                    };
                    if !st.has_content() && skip_layers {
                        continue;
                    }
                    let key = format!("{}::{}", node.key, if after { "after" } else { "before" });
                    if !s.underlay.pseudo.1.contains_key(key.as_str()) {
                        let computed = pseudo_style(node, after, st);
                        s.underlay.pseudo.1.insert(key.clone(), computed);
                    }
                    let Some(style) = s
                        .underlay
                        .pseudo
                        .1
                        .get(key.as_str())
                        .and_then(Option::as_ref)
                        .filter(|st| !st.hidden())
                    else {
                        continue;
                    };
                    if !placed(style) && st.has_content() {
                        continue;
                    }
                    let Some(at) = pseudo_rect(style, pseudo_host_r, &s.vars, s.frame.viewport)
                    else {
                        continue;
                    };
                    let of = drawn.push_pseudo(i);
                    if style.transform.is_some() || style.animation.is_some() {
                        movers.push((layer, key.clone(), at, of));
                    }
                    if flags.has_filter
                        && let Some(f) = style.filter.as_deref()
                    {
                        filters.push((
                            layer,
                            at,
                            super::resolve_vars_cow(f, &s.vars).into_owned(),
                            of,
                            key.clone(),
                            false,
                        ));
                    }
                    if flags.has_mask
                        && let Some(m) = style.mask_image.as_deref()
                    {
                        let resolved = super::resolve_vars_cow(m, &s.vars);
                        if super::css_mask::has_supported_mask(&resolved) {
                            let opt_res = |opt: Option<&String>| {
                                opt.map(|v| super::resolve_vars_cow(v, &s.vars).into_owned())
                            };
                            masks.push(RawMaskItem {
                                layer,
                                r: at,
                                image: resolved.into_owned(),
                                size: opt_res(style.mask_size.as_ref()),
                                position: opt_res(style.mask_position.as_ref()),
                                repeat: opt_res(style.mask_repeat.as_ref()),
                                composite: opt_res(style.mask_composite.as_ref()),
                                node: of,
                                em: 14.0,
                            });
                        }
                    }
                    if flags.has_clip_path
                        && let Some(cp) = style.clip_path.as_deref()
                    {
                        let resolved = super::resolve_vars_cow(cp, &s.vars);
                        if let Some(shape) =
                            super::css_clip::parse_clip_path(&resolved, at, 14.0, s.frame.viewport)
                        {
                            clip_paths.push((layer, at, shape, of));
                        }
                    }
                    let mut inside = within.clone();
                    if host.style.opacity.is_some() {
                        inside.insert(0, node.key.clone());
                    }
                    if !s.underlay.pseudo_hosts.1.contains_key(key.as_str()) {
                        s.underlay.pseudo_hosts.1.insert(
                            key.clone(),
                            crate::luna::dom::HostOverride {
                                style: style.clone(),
                                ..Default::default()
                            },
                        );
                    }
                    boxes[slot].1.push(Boxed {
                        key,
                        node: of,
                        rect: at,
                        match_rect: at,
                        within: inside,
                        native_round: false,
                    });
                }
            }
            if !skip_host_box {
                boxes[slot].1.push(Boxed {
                    key: node.key.clone(),
                    node: i,
                    rect: r,
                    match_rect: raw_r,
                    within,
                    native_round,
                });
            }
        }
        movers.reverse();
        if !any_ink {
            inked.clear();
        }
        if !any_text_shadow {
            text_shadows.clear();
        }
        let shell_floor: Vec<(LayerId, usize)> = parts
            .iter()
            .filter_map(|(key, layer, at)| {
                pos.get(key.as_str())?;
                (*key == keys::MAIN).then_some((*layer, *at))
            })
            .collect();
        Some(FlushInput::Build(Box::new(RawFlushData {
            key: plan_key,
            theme_version: s.overlay.theme_version,
            parts,
            boxes,
            movers,
            filters,
            inked,
            text_shadows,
            masks,
            clip_paths,
            icons,
            drawn,
            shell_floor,
        })))
    });
    let Some(input) = input else {
        return;
    };
    let plan = match input {
        FlushInput::Cached(cached) => cached,
        FlushInput::Build(raw) => {
            let built = Arc::new(build_flush_plan(*raw, ctx, ppp));
            with(|s| s.underlay.plan = Some(Arc::clone(&built)));
            built
        }
    };
    if plan.empty {
        return;
    }
    let drawn = &plan.drawn;
    let main_node = drawn.index.main_node;
    let main_clip = drawn.index.main_clip;
    let over_img = &drawn.index.over_img;
    let shelf_clip = &drawn.index.shelf_clip;
    let mut layer_bounds: LayerBounds = HashMap::new();
    let placed = paint_boxes(
        ctx,
        &plan.boxes,
        drawn,
        over_img,
        &plan.shell_floor,
        main_node,
        main_clip,
        shelf_clip,
        &mut layer_bounds,
    );
    // The icons a theme colours and no part reads (pre-resolved + pre-banded
    // per `LayerId` in `FlushPlan`).
    for (layer, resolved, icon_bands) in &plan.icon_layers {
        let layer = *layer;
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let bounds = ensure_layer_bounds(&mut layer_bounds, list, layer);
            let hits: Vec<(usize, egui::Color32)> = bounds
                .iter()
                .enumerate()
                .filter_map(|(i, &b)| {
                    if !b.is_positive() {
                        return None;
                    }
                    // Last matching icon wins (matches sequential per-icon order).
                    let colour = icon_bands
                        .band(b.center().y)
                        .iter()
                        .copied()
                        .rfind(|&ii| resolved[ii].0.expand(2.0).contains_rect(b))
                        .map(|ii| resolved[ii].1)?;
                    Some((i, colour))
                })
                .collect();
            for (i, colour) in hits {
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
    for (layer, colours, colour_bands) in &plan.inked_layers {
        let layer = *layer;
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let found: Vec<(usize, egui::Color32)> = list
                .all_entries()
                .enumerate()
                .filter(|(_, c)| words(&c.shape))
                .filter_map(|(i, c)| {
                    let b = words_bounding_rect(&c.shape).intersect(c.clip_rect);
                    if !b.is_positive() {
                        return None;
                    }
                    let center = b.center();
                    let owner = colour_bands
                        .band(center.y)
                        .iter()
                        .copied()
                        .filter(|&ci| colours[ci].0.expand(2.0).contains(center))
                        .min_by(|&ai, &bi| {
                            colours[ai]
                                .0
                                .area()
                                .total_cmp(&colours[bi].0.area())
                                .then(bi.cmp(&ai))
                        })?;
                    let colour = match &colours[owner].1 {
                        InkedColor::Static(c) => *c,
                        InkedColor::Dynamic { key, clipped_text } => {
                            quiet(|| super::color(key)).filter(|c| c.a() > 0 || !*clipped_text)
                        }
                    }?;
                    (!lost_on_own_box(list, i, b, colour)).then_some((i, colour))
                })
                .collect();
            for (i, colour) in found {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    colour_words(&mut c.shape, colour);
                });
            }
        });
    }
    // Native anchor `text-shadow`: each run of words takes the smallest
    // enclosing anchor's effective (inherited) text-shadow layers, wrapped
    // in-place so `placed` indices remain stable for `movers`.
    for (layer, boxes_ts, ts_bands) in &plan.text_shadow_layers {
        let layer = *layer;
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let found: Vec<(usize, usize)> = list
                .all_entries()
                .enumerate()
                .filter(|(_, c)| words(&c.shape))
                .filter_map(|(i, c)| {
                    let b = words_bounding_rect(&c.shape).intersect(c.clip_rect);
                    if !b.is_positive() {
                        return None;
                    }
                    let center = b.center();
                    let owner = ts_bands
                        .band(center.y)
                        .iter()
                        .copied()
                        .filter(|&ci| boxes_ts[ci].0.expand(2.0).contains(center))
                        .min_by(|&ai, &bi| {
                            boxes_ts[ai]
                                .0
                                .area()
                                .total_cmp(&boxes_ts[bi].0.area())
                                .then(bi.cmp(&ai))
                        })?;
                    boxes_ts[owner].1.is_some().then_some((i, owner))
                })
                .collect();
            for (i, owner) in found {
                if let Some(layers_slice) = boxes_ts[owner].1.as_deref() {
                    list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                        apply_text_shadow(&mut c.shape, layers_slice);
                    });
                }
            }
        });
    }
    // What a theme filters, the boxes just painted too (pre-parsed + pre-banded).
    for (layer, prepared, fbands) in &plan.filter_layers {
        let layer = *layer;
        let gpu_blur = super::super::backdrop::available();
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let bounds = ensure_layer_bounds(&mut layer_bounds, list, layer);
            let mut hits: Vec<(usize, Vec<usize>)> = Vec::new();
            let mut blur_targets: Vec<Option<usize>> = vec![None; prepared.len()];
            for (i, c) in list.all_entries().enumerate() {
                let b = bounds[i];
                if !b.is_positive() {
                    continue;
                }
                let mut matched = Vec::new();
                let is_mesh = matches!(c.shape, egui::Shape::Mesh(_));
                for &fi in fbands.band(b.center().y) {
                    let f = &prepared[fi];
                    if is_mesh
                        && !drawn.has_content(f.node)
                        && f.drop_shadows.is_empty()
                        && f.blur < 0.5
                    {
                        continue;
                    }
                    if f.r.expand(2.0).contains_rect(b) && drawn.mine(layer, i, b, f.node) {
                        matched.push(fi);
                        if f.blur >= 0.5 {
                            blur_targets[fi] = Some(i);
                        }
                    }
                }
                if !matched.is_empty() {
                    hits.push((i, matched));
                }
            }
            for (i, matched) in hits {
                for fi in matched {
                    let f = &prepared[fi];
                    if f.has_color_steps || f.opacity < 0.999 {
                        FILTER
                            .with(|cell| *cell.borrow_mut() = Some((f.filter.clone(), f.opacity)));
                        list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                            if picture(&c.shape) {
                                return;
                            }
                            egui::epaint::shape_transform::adjust_colors(
                                &mut c.shape,
                                filter_color,
                            );
                        });
                    }
                    if !f.drop_shadows.is_empty() {
                        list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                            apply_drop_shadows(&mut c.shape, &f.drop_shadows, f.corners);
                        });
                    }
                    if !gpu_blur && f.blur >= 0.5 {
                        list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                            apply_cpu_blur(&mut c.shape, f.blur);
                        });
                    }
                }
            }
            FILTER.with(|cell| *cell.borrow_mut() = None);
            if gpu_blur {
                for (fi, last_idx) in blur_targets.into_iter().enumerate() {
                    let Some(idx) = last_idx else {
                        continue;
                    };
                    let f = &prepared[fi];
                    if f.blur < 0.5 {
                        continue;
                    }
                    if let Some(blur_cb) = super::super::backdrop::element_blur_shape(
                        f.r,
                        f.corners,
                        f.blur,
                        f.opacity,
                        f.key_hash,
                        f.style_hash,
                    ) {
                        list.mutate_shape(egui::layers::ShapeIdx(idx), |c| {
                            let orig = std::mem::replace(&mut c.shape, egui::Shape::Noop);
                            c.shape = egui::Shape::Vec(vec![orig, blur_cb]);
                        });
                    }
                }
            }
        });
    }
    // Then what a theme moves, with the boxes just painted (grouped per layer).
    if !plan.mover_layers.is_empty() {
        let mut placed_map: HashMap<(LayerId, usize), usize> = HashMap::with_capacity(placed.len());
        for (pi, p) in placed.iter().enumerate() {
            placed_map.insert((p.layer, p.idx), pi);
        }
        let has_masks = !plan.mask_layers.is_empty();
        let mut moved = Vec::new();
        for (layer, movers) in &plan.mover_layers {
            let layer = *layer;
            use egui::emath::TSTransform;
            let layer_movers: Vec<_> = movers
                .iter()
                .filter_map(|(key, r, node, around, shift, margin)| {
                    let t = quiet(|| super::box_transform(ctx, key, *r))?;
                    let boxed = TSTransform::from_translation(*margin) * t;
                    let t = TSTransform::from_translation(*shift) * t;
                    if *node < drawn.real {
                        moved.push((key.clone(), [t.translation.x, t.translation.y, t.scaling]));
                    }
                    Some((*node, *around, t, boxed))
                })
                .collect();
            if layer_movers.is_empty() {
                continue;
            }
            let layer_placed: Vec<usize> = placed
                .iter()
                .enumerate()
                .filter(|(_, p)| p.layer == layer)
                .map(|(pi, _)| pi)
                .collect();
            ctx.graphics_mut(|g| {
                let list = g.entry(layer);
                // Snapshot pre-transform bounds and clip rects once before any
                // mover mutates shapes. Ownership (`around.contains_rect` and
                // `drawn.mine`) is always evaluated against pre-transform
                // coordinates so sibling movers never steal or double-transform
                // shapes that an earlier sibling shifted into their rect, while
                // ancestor movers still compose cleanly onto descendant shapes.
                let orig_bounds: Vec<Rect> =
                    ensure_layer_bounds(&mut layer_bounds, list, layer).to_vec();
                let orig_clips: Vec<Rect> = list.all_entries().map(|c| c.clip_rect).collect();
                let mut mutated_layer = false;
                let orig_placed_own: Vec<Option<Rect>> = layer_placed
                    .iter()
                    .map(|&pi| {
                        let p = &placed[pi];
                        let c = list.all_entries().nth(p.idx)?;
                        let egui::Shape::Vec(all) = &c.shape else {
                            return None;
                        };
                        all.get(p.own)
                            .map(|s| s.visual_bounding_rect().intersect(c.clip_rect))
                    })
                    .collect();
                let sbands = YBands::from_y_ranges(
                    orig_bounds.iter().map(|b| (b.min.y, b.max.y)),
                    orig_bounds.len(),
                );
                let mut seen_stamp = vec![0usize; orig_bounds.len()];
                let mut stamp = 0usize;
                for (node, around, t, boxed) in layer_movers {
                    let is_pseudo = node >= drawn.real;
                    let real_node = drawn.real_node(node);
                    let in_main = main_node.is_some_and(|m| {
                        real_node < drawn.real && real_node != m && drawn.within(real_node, m)
                    });
                    stamp += 1;
                    let mut whole: Vec<usize> = Vec::new();
                    type Parts = Vec<(usize, Vec<(usize, TSTransform)>, bool)>;
                    let mut parts: Parts = Vec::new();
                    let min_b = sbands.idx(around.min.y - 2.0);
                    let max_b = sbands.idx(around.max.y + 2.0);
                    let mine = |i: usize, b: Rect| {
                        b.is_positive()
                            && around.expand(2.0).contains_rect(b)
                            && drawn.mine(layer, i, b, node)
                    };
                    for (&pi, own_b) in layer_placed.iter().zip(&orig_placed_own) {
                        let p = &placed[pi];
                        let i = p.idx;
                        let mut moves = Vec::new();
                        let own = !is_pseudo && own_b.is_some_and(|sb| mine(i, sb));
                        if own {
                            moves.push((p.own, t));
                        }
                        for (of, range) in &p.boxes {
                            let by = if *of == node {
                                boxed
                            } else if !is_pseudo && drawn.within(*of, node) {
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
                    if !is_pseudo {
                        if max_b.saturating_sub(min_b) > 16 || sbands.bands.is_empty() {
                            for (i, &b) in orig_bounds.iter().enumerate() {
                                if !placed_map.contains_key(&(layer, i)) && mine(i, b) {
                                    whole.push(i);
                                }
                            }
                        } else {
                            for b_idx in min_b..=max_b {
                                for &i in &sbands.bands[b_idx] {
                                    if seen_stamp[i] == stamp {
                                        continue;
                                    }
                                    seen_stamp[i] = stamp;
                                    if !placed_map.contains_key(&(layer, i))
                                        && mine(i, orig_bounds[i])
                                    {
                                        whole.push(i);
                                    }
                                }
                            }
                        }
                    }
                    for &i in &whole {
                        mutated_layer = true;
                        list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                            c.shape.transform(t);
                            if around.expand(2.0).contains_rect(orig_clips[i]) {
                                c.clip_rect = shift_clip_in_viewport(
                                    orig_clips[i],
                                    c.clip_rect,
                                    t,
                                    in_main.then_some(main_clip).flatten(),
                                );
                            } else if in_main && let Some(mc) = main_clip {
                                c.clip_rect = c.clip_rect.intersect(mc);
                            }
                        });
                    }
                    for (i, moves, own) in parts {
                        mutated_layer = true;
                        list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                            if let egui::Shape::Vec(all) = &mut c.shape {
                                for (k, by) in moves {
                                    if let Some(shape) = all.get_mut(k) {
                                        shape.transform(by);
                                    }
                                }
                            } else {
                                for (_, by) in moves {
                                    c.shape.transform(by);
                                }
                            }
                            if own && around.expand(2.0).contains_rect(orig_clips[i]) {
                                c.clip_rect = shift_clip_in_viewport(
                                    orig_clips[i],
                                    c.clip_rect,
                                    t,
                                    in_main.then_some(main_clip).flatten(),
                                );
                            } else if in_main && let Some(mc) = main_clip {
                                c.clip_rect = c.clip_rect.intersect(mc);
                            }
                        });
                    }
                }
                if mutated_layer && has_masks {
                    layer_bounds.remove(&layer);
                }
            });
        }
        with(|s| s.moved = moved);
    }
    // Native anchor `mask-image` (`linear-gradient(...)` and
    // `radial-gradient(...)`), pre-parsed + pre-banded per `LayerId`.
    for (layer, prepared, mbands) in &plan.mask_layers {
        let layer = *layer;
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let end = list.next_idx().0;
            let bounds = ensure_layer_bounds(&mut layer_bounds, list, layer);
            let mut in_place_hits: Vec<(usize, Vec<usize>)> = Vec::new();
            let mut band_hits: Vec<(usize, usize)> = Vec::new();
            for (i, c) in list.all_entries().take(end).enumerate() {
                let b = bounds[i];
                if !b.is_positive() {
                    continue;
                }
                let in_place = can_mask_shape_in_place(&c.shape);
                let mut matched_in_place = Vec::new();
                let mut band_owner = None;
                for &mi in mbands.band(b.center().y) {
                    let pm = &prepared[mi];
                    if !pm.r.expand(2.0).contains_rect(b) || !drawn.mine(layer, i, b, pm.node) {
                        continue;
                    }
                    match &pm.mask {
                        ParsedMask::Linear(_, bands) => {
                            if in_place {
                                matched_in_place.push(mi);
                            } else if bands.is_some() {
                                band_owner = Some(mi);
                            }
                        }
                        ParsedMask::Radial(_) | ParsedMask::Composite(_) => {
                            matched_in_place.push(mi);
                        }
                    }
                }
                if !matched_in_place.is_empty() {
                    in_place_hits.push((i, matched_in_place));
                }
                if let Some(mi) = band_owner {
                    band_hits.push((i, mi));
                }
            }
            for (i, matched) in in_place_hits {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    for mi in matched {
                        match &prepared[mi].mask {
                            ParsedMask::Linear(lm, _) => {
                                mask_shape_linear_in_place(&mut c.shape, lm);
                            }
                            ParsedMask::Radial(rm) => {
                                mask_shape_radial_in_place(&mut c.shape, rm);
                            }
                            ParsedMask::Composite(cm) => {
                                super::css_mask::mask_shape_composite_in_place(&mut c.shape, cm);
                            }
                        }
                    }
                });
            }
            if !band_hits.is_empty() {
                let mut painted: Vec<(egui::epaint::ClippedShape, usize)> =
                    Vec::with_capacity(band_hits.len());
                for (i, mi) in band_hits {
                    list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                        if !matches!(c.shape, egui::Shape::Noop) {
                            painted.push((c.clone(), mi));
                            c.shape = egui::Shape::Noop;
                        }
                    });
                }
                for (c, mi) in painted {
                    let ParsedMask::Linear(_, Some(bands)) = &prepared[mi].mask else {
                        continue;
                    };
                    let bounds = c.shape.visual_bounding_rect();
                    for (band, alpha) in bands {
                        let clip = c.clip_rect.intersect(*band);
                        if !clip.is_positive() || (bounds.is_finite() && !bounds.intersects(*band))
                        {
                            continue;
                        }
                        let mut shape = c.shape.clone();
                        if *alpha < 1.0 {
                            fade_masked_shape(&mut shape, *alpha);
                        }
                        list.add(clip, shape);
                    }
                }
            }
        });
    }
    // Native anchor `clip-path` (`inset`, `inset(... round ...)`, `circle()`,
    // `ellipse()`, `polygon()`): tighten clip rects and clip mesh/rect geometry
    // cleanly in-place.
    for (layer, clips, cbands) in &plan.clip_path_layers {
        let layer = *layer;
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let end = list.next_idx().0;
            let bounds = ensure_layer_bounds(&mut layer_bounds, list, layer);
            let mut hits: Vec<(usize, Vec<usize>)> = Vec::new();
            for (i, &b) in bounds.iter().take(end).enumerate() {
                if !b.is_positive() {
                    continue;
                }
                let mut matched = Vec::new();
                for &ci in cbands.band(b.center().y) {
                    let (host_r, _, node) = &clips[ci];
                    if host_r.expand(2.0).contains_rect(b) && drawn.mine(layer, i, b, *node) {
                        matched.push(ci);
                    }
                }
                if !matched.is_empty() {
                    hits.push((i, matched));
                }
            }
            for (i, matched) in hits {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    for ci in matched {
                        super::css_clip::clip_shape_in_place(
                            &mut c.shape,
                            &mut c.clip_rect,
                            &clips[ci].1,
                        );
                    }
                });
            }
        });
    }
}

fn build_flush_plan(mut raw: RawFlushData, ctx: &egui::Context, ppp: f32) -> FlushPlan {
    let mut mover_layers: Vec<(LayerId, Vec<MoverItem>)> = Vec::new();
    for (layer, key, r, node) in raw.movers {
        let laid = laid_out(&key);
        let around = laid.map_or(r, |(_, inset)| {
            Rect::from_min_max(
                r.min - egui::vec2(inset[3], inset[0]),
                r.max + egui::vec2(inset[1], inset[2]),
            )
        });
        if around != r {
            for (_, all, _) in &mut raw.boxes {
                for b in all.iter_mut().filter(|b| b.key == key) {
                    b.rect = around;
                }
            }
        }
        let shift = laid.map_or(egui::Vec2::ZERO, |(shift, _)| shift);
        let margin = laid.map_or(egui::Vec2::ZERO, |(shift, inset)| {
            shift - egui::vec2(inset[3], inset[0])
        });
        let item = (key, r, node, around, shift, margin);
        if let Some((_, list)) = mover_layers.iter_mut().find(|(l, _)| *l == layer) {
            list.push(item);
        } else {
            mover_layers.push((layer, vec![item]));
        }
    }

    let boxes: Vec<BoxLayerPlan> = raw
        .boxes
        .into_iter()
        .map(|(layer, b, gone)| {
            let gone_bands = YBands::from_y_ranges(
                gone.iter().map(|(r, _)| (r.min.y - 2.0, r.max.y + 2.0)),
                gone.len(),
            );
            (layer, b, gone, gone_bands)
        })
        .collect();

    let mut icon_layers = Vec::new();
    if !raw.icons.is_empty() {
        let mut layers: Vec<LayerId> = Vec::new();
        for (l, ..) in &raw.icons {
            if !layers.contains(l) {
                layers.push(*l);
            }
        }
        for layer in layers {
            let resolved: Vec<(Rect, egui::Color32)> = raw
                .icons
                .iter()
                .filter(|(l, ..)| *l == layer)
                .filter_map(|(_, r, icon, filled)| {
                    let colour = quiet(|| super::icon_fill(icon, filled))?;
                    Some((*r, colour))
                })
                .collect();
            if !resolved.is_empty() {
                let bands = YBands::from_y_ranges(
                    resolved.iter().map(|(r, _)| (r.min.y - 2.0, r.max.y + 2.0)),
                    resolved.len(),
                );
                icon_layers.push((layer, resolved, bands));
            }
        }
    }

    let mut inked_layers = Vec::new();
    if !raw.inked.is_empty() {
        let mut layers: Vec<LayerId> = Vec::new();
        for (l, _, key) in &raw.inked {
            if key.is_some() && !layers.contains(l) {
                layers.push(*l);
            }
        }
        for layer in layers {
            let colours: Vec<(Rect, InkedColor)> = raw
                .inked
                .iter()
                .filter(|(l, _, _)| *l == layer)
                .map(|(_, r, entry)| {
                    let ic = match entry {
                        None => InkedColor::Static(None),
                        Some((k, clipped_text, true)) => InkedColor::Dynamic {
                            key: k.clone(),
                            clipped_text: *clipped_text,
                        },
                        Some((k, clipped_text, false)) => {
                            let colour =
                                quiet(|| super::color(k)).filter(|c| c.a() > 0 || !*clipped_text);
                            InkedColor::Static(colour)
                        }
                    };
                    (*r, ic)
                })
                .collect();
            let bands = YBands::from_y_ranges(
                colours.iter().map(|(r, _)| (r.min.y - 2.0, r.max.y + 2.0)),
                colours.len(),
            );
            inked_layers.push((layer, colours, bands));
        }
    }

    let mut text_shadow_layers = Vec::new();
    if !raw.text_shadows.is_empty() {
        let mut layers: Vec<LayerId> = Vec::new();
        for (l, _, ls) in &raw.text_shadows {
            if ls.is_some() && !layers.contains(l) {
                layers.push(*l);
            }
        }
        for layer in layers {
            let boxes_ts: Vec<(Rect, CachedTextShadow)> = raw
                .text_shadows
                .iter()
                .filter(|(l, _, _)| *l == layer)
                .map(|(_, r, ls)| (*r, ls.clone()))
                .collect();
            let bands = YBands::from_y_ranges(
                boxes_ts.iter().map(|(r, _)| (r.min.y - 2.0, r.max.y + 2.0)),
                boxes_ts.len(),
            );
            text_shadow_layers.push((layer, boxes_ts, bands));
        }
    }

    let vp = super::viewport();
    let mut filter_layers = Vec::new();
    if !raw.filters.is_empty() {
        let mut layers: Vec<LayerId> = Vec::new();
        for (l, ..) in &raw.filters {
            if !layers.contains(l) {
                layers.push(*l);
            }
        }
        let empty_vars = BTreeMap::new();
        for layer in layers {
            let prepared: Vec<PreparedFilter> = raw
                .filters
                .iter()
                .filter(|(l, ..)| *l == layer)
                .filter_map(|(_, r, value, node, key, native_round)| {
                    let filter = crate::css_filter::ColorFilter::parse(value);
                    let blur = filter.as_ref().and_then(|f| f.blur_sigma()).unwrap_or(0.0);
                    let has_color_steps =
                        filter.as_ref().is_some_and(|f| !f.color_rows().is_empty());
                    let opacity = filter_opacity(value);
                    let drop_shadows: Vec<super::super::theme_layout::BoxShadowLayer> =
                        crate::css_filter::drop_shadows(value)
                            .into_iter()
                            .flat_map(|args| {
                                super::super::theme_layout::box_shadows(
                                    Some(args),
                                    &empty_vars,
                                    vp,
                                    14.0,
                                )
                            })
                            .filter(|l| !l.inset)
                            .collect();
                    if !has_color_steps && blur < 0.5 && opacity >= 0.999 && drop_shadows.is_empty()
                    {
                        return None;
                    }
                    let corners = if drop_shadows.is_empty() && blur < 0.5 {
                        CornerRadius::ZERO
                    } else {
                        let native_corner = if *native_round {
                            CornerRadius::same(
                                (r.width().min(r.height()) / 2.0).round().clamp(0.0, 255.0) as u8,
                            )
                        } else {
                            CornerRadius::ZERO
                        };
                        quiet(|| super::anchor_look(key))
                            .map_or(native_corner, |l| l.corners_for(*r, native_corner))
                    };
                    let mut kh = DefaultHasher::new();
                    key.hash(&mut kh);
                    let key_hash = kh.finish();
                    let mut sh = DefaultHasher::new();
                    raw.theme_version.hash(&mut sh);
                    value.hash(&mut sh);
                    corners.hash(&mut sh);
                    opacity.to_bits().hash(&mut sh);
                    let style_hash = sh.finish();
                    Some(PreparedFilter {
                        r: *r,
                        node: *node,
                        filter,
                        has_color_steps,
                        blur,
                        key_hash,
                        style_hash,
                        opacity,
                        drop_shadows,
                        corners,
                    })
                })
                .collect();
            if !prepared.is_empty() {
                let bands = YBands::from_y_ranges(
                    prepared.iter().map(|f| (f.r.min.y - 2.0, f.r.max.y + 2.0)),
                    prepared.len(),
                );
                filter_layers.push((layer, prepared, bands));
            }
        }
    }

    let mut mask_layers = Vec::new();
    if !raw.masks.is_empty() {
        let mut layers: Vec<LayerId> = Vec::new();
        for item in &raw.masks {
            if !layers.contains(&item.layer) {
                layers.push(item.layer);
            }
        }
        let empty_vars = BTreeMap::new();
        for layer in layers {
            let prepared: Vec<PreparedMask> = raw
                .masks
                .iter()
                .filter(|item| item.layer == layer)
                .filter_map(|item| {
                    let cm = super::css_mask::parse_mask(
                        Some(ctx),
                        item.r,
                        &item.image,
                        item.size.as_deref(),
                        item.position.as_deref(),
                        item.repeat.as_deref(),
                        item.composite.as_deref(),
                        &empty_vars,
                        item.em,
                        vp,
                    )?;
                    let mask = if let Some(lm) = cm.single_full_linear(item.r) {
                        let bands =
                            super::super::plugin_slots::mask_bands(item.r, ppp, &item.image);
                        ParsedMask::Linear(lm.clone(), bands)
                    } else if let Some(rm) = cm.single_full_radial(item.r) {
                        if rm.stops.iter().all(|&(_, a)| a >= 0.999) {
                            return None;
                        }
                        ParsedMask::Radial(super::RadialMask {
                            center: rm.center,
                            radii: rm.radii,
                            stops: rm.stops.clone(),
                        })
                    } else {
                        ParsedMask::Composite(cm)
                    };
                    Some(PreparedMask {
                        r: item.r,
                        node: item.node,
                        mask,
                    })
                })
                .collect();
            if !prepared.is_empty() {
                let bands = YBands::from_y_ranges(
                    prepared.iter().map(|m| (m.r.min.y - 2.0, m.r.max.y + 2.0)),
                    prepared.len(),
                );
                mask_layers.push((layer, prepared, bands));
            }
        }
    }

    let mut clip_path_layers = Vec::new();
    if !raw.clip_paths.is_empty() {
        let mut layers: Vec<LayerId> = Vec::new();
        for (l, ..) in &raw.clip_paths {
            if !layers.contains(l) {
                layers.push(*l);
            }
        }
        for layer in layers {
            let entries: Vec<(Rect, super::css_clip::ClipShape, usize)> = raw
                .clip_paths
                .iter()
                .filter(|(l, ..)| *l == layer)
                .map(|(_, host_r, shape, node)| (*host_r, shape.clone(), *node))
                .collect();
            if !entries.is_empty() {
                let bands = YBands::from_y_ranges(
                    entries
                        .iter()
                        .map(|(r, _, _)| (r.min.y - 2.0, r.max.y + 2.0)),
                    entries.len(),
                );
                clip_path_layers.push((layer, entries, bands));
            }
        }
    }

    let empty = boxes.is_empty()
        && mover_layers.is_empty()
        && icon_layers.is_empty()
        && inked_layers.is_empty()
        && text_shadow_layers.is_empty()
        && filter_layers.is_empty()
        && mask_layers.is_empty()
        && clip_path_layers.is_empty();

    FlushPlan {
        key: raw.key,
        parts: raw.parts,
        empty,
        boxes,
        mover_layers,
        icon_layers,
        inked_layers,
        text_shadow_layers,
        filter_layers,
        mask_layers,
        clip_path_layers,
        drawn: raw.drawn,
        shell_floor: raw.shell_floor,
    }
}

/// CPU fallback for `filter: blur(sigma)` when OpenGL 3 / GLES 3 is unavailable
/// (or in headless tests): feathers simple filled rects/circles outward with a
/// soft layered halo so blurred glows remain legible without GPU FBOs.
fn apply_cpu_blur(shape: &mut egui::Shape, sigma: f32) {
    let spread = (sigma * 1.4).clamp(1.0, 48.0);
    match shape {
        egui::Shape::Vec(all) => {
            for s in all {
                apply_cpu_blur(s, sigma);
            }
        }
        egui::Shape::Rect(rs)
            if rs.fill.a() > 0 && rs.stroke.width <= 0.0 && rs.brush.is_none() =>
        {
            let fill = rs.fill;
            let rect = rs.rect;
            let cr = rs.corner_radius;
            let grow = |c: u8, extra: f32| (f32::from(c) + extra).round().clamp(0.0, 255.0) as u8;
            let rings = [(spread, 0.14), (spread * 0.55, 0.24), (0.0, 0.55)];
            let mut out = Vec::with_capacity(rings.len());
            for (extra, weight) in rings {
                let c = fill.gamma_multiply(weight);
                if c.a() == 0 {
                    continue;
                }
                let r_cr = CornerRadius {
                    nw: grow(cr.nw, extra),
                    ne: grow(cr.ne, extra),
                    se: grow(cr.se, extra),
                    sw: grow(cr.sw, extra),
                };
                out.push(egui::Shape::rect_filled(rect.expand(extra), r_cr, c));
            }
            if !out.is_empty() {
                *shape = egui::Shape::Vec(out);
            }
        }
        egui::Shape::Circle(cs) if cs.fill.a() > 0 && cs.stroke.width <= 0.0 => {
            let fill = cs.fill;
            let center = cs.center;
            let radius = cs.radius;
            let rings = [(spread, 0.14), (spread * 0.55, 0.24), (0.0, 0.55)];
            let mut out = Vec::with_capacity(rings.len());
            for (extra, weight) in rings {
                let c = fill.gamma_multiply(weight);
                if c.a() > 0 {
                    out.push(egui::Shape::circle_filled(center, radius + extra, c));
                }
            }
            if !out.is_empty() {
                *shape = egui::Shape::Vec(out);
            }
        }
        _ => {}
    }
}

/// Wraps every `Shape::Text` inside `shape` in-place with its `text-shadow`
/// copies painted behind it.
fn apply_text_shadow(
    shape: &mut egui::Shape,
    layers: &[super::super::theme_layout::TextShadowLayer],
) {
    match shape {
        egui::Shape::Text(t) => {
            let mut out = super::text_shadow_shapes(t, layers);
            if !out.is_empty() {
                let orig = std::mem::replace(shape, egui::Shape::Noop);
                out.push(orig);
                *shape = egui::Shape::Vec(out);
            }
        }
        egui::Shape::Vec(all) => {
            for s in all {
                apply_text_shadow(s, layers);
            }
        }
        _ => {}
    }
}

/// Applies `filter: drop-shadow(...)` layers behind `shape` in-place so
/// icons, buttons, rectangles, and text render soft drop shadows without
/// painting square boxes behind transparent icon glyphs.
fn apply_drop_shadows(
    shape: &mut egui::Shape,
    layers: &[super::super::theme_layout::BoxShadowLayer],
    corners: CornerRadius,
) {
    match shape {
        egui::Shape::Noop | egui::Shape::Callback(_) => {}
        egui::Shape::Vec(all) => {
            for s in all {
                apply_drop_shadows(s, layers, corners);
            }
        }
        egui::Shape::Text(_) => {
            let ts: Vec<super::super::theme_layout::TextShadowLayer> = layers
                .iter()
                .map(|l| super::super::theme_layout::TextShadowLayer {
                    offset_x: l.offset_x,
                    offset_y: l.offset_y,
                    blur: l.blur,
                    color: Some(l.color),
                })
                .collect();
            apply_text_shadow(shape, &ts);
        }
        egui::Shape::Rect(rs) => {
            let rect = rs.rect;
            let cr = rs.corner_radius;
            let mut out = Vec::new();
            for l in layers.iter().rev() {
                if let Some(s) = super::outer_shadow_layer_shape(rect, cr, l, 1.0) {
                    out.push(s);
                }
            }
            if !out.is_empty() {
                let orig = std::mem::replace(shape, egui::Shape::Noop);
                out.push(orig);
                *shape = egui::Shape::Vec(out);
            }
        }
        egui::Shape::Circle(cs) => {
            let rect = Rect::from_center_size(cs.center, egui::Vec2::splat(cs.radius * 2.0));
            let cr = CornerRadius::same(cs.radius.round().clamp(0.0, 255.0) as u8);
            let mut out = Vec::new();
            for l in layers.iter().rev() {
                if let Some(s) = super::outer_shadow_layer_shape(rect, cr, l, 1.0) {
                    out.push(s);
                }
            }
            if !out.is_empty() {
                let orig = std::mem::replace(shape, egui::Shape::Noop);
                out.push(orig);
                *shape = egui::Shape::Vec(out);
            }
        }
        egui::Shape::Mesh(m) => {
            let mut bounds = Rect::NOTHING;
            for v in &m.vertices {
                bounds.extend_with(v.pos);
            }
            if !bounds.is_positive() {
                return;
            }
            let mut out = Vec::new();
            let is_icon = bounds.width() <= 48.0 && bounds.height() <= 48.0;
            for l in layers.iter().rev() {
                if is_icon {
                    push_mesh_drop_shadow(&mut out, m, l);
                } else if let Some(s) = super::outer_shadow_layer_shape(bounds, corners, l, 1.0) {
                    out.push(s);
                }
            }
            if !out.is_empty() {
                let orig = std::mem::replace(shape, egui::Shape::Noop);
                out.push(orig);
                *shape = egui::Shape::Vec(out);
            }
        }
        egui::Shape::Path(_) | egui::Shape::LineSegment { .. } => {
            let mut out = Vec::new();
            for l in layers.iter().rev() {
                let mut copy = shape.clone();
                copy.translate(egui::vec2(l.offset_x, l.offset_y));
                let shadow_color = l.color;
                egui::epaint::shape_transform::adjust_colors(&mut copy, move |c| {
                    if *c != egui::Color32::PLACEHOLDER && c.a() > 0 {
                        *c = shadow_color.gamma_multiply(f32::from(c.a()) / 255.0);
                    }
                });
                out.push(copy);
            }
            if !out.is_empty() {
                let orig = std::mem::replace(shape, egui::Shape::Noop);
                out.push(orig);
                *shape = egui::Shape::Vec(out);
            }
        }
        _ => {}
    }
}

fn push_mesh_drop_shadow(
    out: &mut Vec<egui::Shape>,
    mesh: &egui::Mesh,
    layer: &super::super::theme_layout::BoxShadowLayer,
) {
    const RING6: [(f32, f32); 6] = [
        (1.0, 0.0),
        (0.5, 0.866_025_4),
        (-0.5, 0.866_025_4),
        (-1.0, 0.0),
        (-0.5, -0.866_025_4),
        (0.5, -0.866_025_4),
    ];
    const RING6_OUT: [(f32, f32); 6] = [
        (0.866_025_4, 0.5),
        (0.0, 1.0),
        (-0.866_025_4, 0.5),
        (-0.866_025_4, -0.5),
        (0.0, -1.0),
        (0.866_025_4, -0.5),
    ];
    let shift = egui::vec2(layer.offset_x, layer.offset_y);
    let mut emit = |offset: egui::Vec2, weight: f32| {
        let tinted = layer.color.gamma_multiply(weight);
        if tinted.a() == 0 {
            return;
        }
        let mut copy = mesh.clone();
        for v in &mut copy.vertices {
            v.pos += shift + offset;
            let va = f32::from(v.color.a()) / 255.0;
            v.color = tinted.gamma_multiply(va);
        }
        out.push(egui::Shape::mesh(copy));
    };
    if layer.blur <= 0.5 {
        emit(egui::Vec2::ZERO, 1.0);
        return;
    }
    let sigma = (layer.blur * 0.5).min(16.0);
    if layer.blur <= 4.0 {
        emit(egui::Vec2::ZERO, 0.45);
        let r = sigma * 1.1;
        for (ux, uy) in RING6 {
            emit(egui::vec2(ux * r, uy * r), 0.25);
        }
    } else {
        emit(egui::Vec2::ZERO, 0.34);
        let r_in = sigma * 0.65;
        let r_out = sigma * 1.35;
        for (ux, uy) in RING6 {
            emit(egui::vec2(ux * r_in, uy * r_in), 0.22);
        }
        for (ux, uy) in RING6_OUT {
            emit(egui::vec2(ux * r_out, uy * r_out), 0.11);
        }
    }
}

fn can_mask_shape_in_place(shape: &egui::Shape) -> bool {
    match shape {
        egui::Shape::Mesh(_) => true,
        egui::Shape::Rect(rs) => rs.fill.a() > 0 && rs.stroke.width <= 0.0 && rs.brush.is_none(),
        egui::Shape::Vec(all) => !all.is_empty() && all.iter().all(can_mask_shape_in_place),
        _ => false,
    }
}

fn mask_shape_linear_in_place(shape: &mut egui::Shape, mask: &super::LinearMask) {
    match shape {
        egui::Shape::Mesh(m) => {
            let masked = super::mask_mesh_linear(m, mask);
            if masked.vertices.is_empty() {
                *shape = egui::Shape::Noop;
            } else {
                *shape = egui::Shape::mesh(masked);
            }
        }
        egui::Shape::Rect(rs) => {
            if let Some(masked) =
                super::rect_to_linear_masked_mesh(rs.rect, rs.corner_radius, rs.fill, mask)
            {
                *shape = egui::Shape::mesh(masked);
            } else {
                *shape = egui::Shape::Noop;
            }
        }
        egui::Shape::Vec(all) => {
            for s in all {
                mask_shape_linear_in_place(s, mask);
            }
        }
        _ => {}
    }
}

fn radial_mask_alpha(mask: &super::RadialMask, p: egui::Pos2) -> f32 {
    let d = p - mask.center;
    let rx = mask.radii.x.max(0.5);
    let ry = mask.radii.y.max(0.5);
    let t = ((d.x / rx).powi(2) + (d.y / ry).powi(2)).sqrt();
    mask.alpha_at_t(t).clamp(0.0, 1.0)
}

fn mid_vertex(a: egui::epaint::Vertex, b: egui::epaint::Vertex) -> egui::epaint::Vertex {
    egui::epaint::Vertex {
        pos: a.pos.lerp(b.pos, 0.5),
        uv: a.uv.lerp(b.uv, 0.5),
        color: a.color.lerp_to_gamma(b.color, 0.5),
    }
}

fn subdivide_tri_for_radial(
    tri: [egui::epaint::Vertex; 3],
    depth: u8,
    max_edge_sq: f32,
    out: &mut Vec<[egui::epaint::Vertex; 3]>,
) {
    let d01 = tri[0].pos.distance_sq(tri[1].pos);
    let d12 = tri[1].pos.distance_sq(tri[2].pos);
    let d20 = tri[2].pos.distance_sq(tri[0].pos);
    if depth == 0 || (d01 <= max_edge_sq && d12 <= max_edge_sq && d20 <= max_edge_sq) {
        out.push(tri);
        return;
    }
    let m01 = mid_vertex(tri[0], tri[1]);
    let m12 = mid_vertex(tri[1], tri[2]);
    let m20 = mid_vertex(tri[2], tri[0]);
    subdivide_tri_for_radial([tri[0], m01, m20], depth - 1, max_edge_sq, out);
    subdivide_tri_for_radial([m01, tri[1], m12], depth - 1, max_edge_sq, out);
    subdivide_tri_for_radial([m20, m12, tri[2]], depth - 1, max_edge_sq, out);
    subdivide_tri_for_radial([m01, m12, m20], depth - 1, max_edge_sq, out);
}

fn mask_mesh_radial(mesh: &egui::Mesh, mask: &super::RadialMask) -> egui::Mesh {
    const MAX_EDGE_SQ: f32 = 16.0 * 16.0;
    let mut tris = Vec::with_capacity(mesh.indices.len() / 3);
    for c in mesh.indices.as_chunks::<3>().0 {
        let (Some(&a), Some(&b), Some(&d)) = (
            mesh.vertices.get(c[0] as usize),
            mesh.vertices.get(c[1] as usize),
            mesh.vertices.get(c[2] as usize),
        ) else {
            continue;
        };
        subdivide_tri_for_radial([a, b, d], 3, MAX_EDGE_SQ, &mut tris);
    }
    let mut out = egui::Mesh::with_texture(mesh.texture_id);
    out.vertices.reserve(tris.len() * 3);
    out.indices.reserve(tris.len() * 3);
    for tri in tris {
        let mut a = tri[0];
        let mut b = tri[1];
        let mut c = tri[2];
        let aa = radial_mask_alpha(mask, a.pos);
        let ab = radial_mask_alpha(mask, b.pos);
        let ac = radial_mask_alpha(mask, c.pos);
        if aa <= 0.001 && ab <= 0.001 && ac <= 0.001 {
            continue;
        }
        a.color = a.color.gamma_multiply(aa);
        b.color = b.color.gamma_multiply(ab);
        c.color = c.color.gamma_multiply(ac);
        let base = out.vertices.len() as u32;
        out.vertices.extend_from_slice(&[a, b, c]);
        out.add_triangle(base, base + 1, base + 2);
    }
    out
}

fn mask_shape_radial_in_place(shape: &mut egui::Shape, mask: &super::RadialMask) {
    match shape {
        egui::Shape::Noop | egui::Shape::Callback(_) => {}
        egui::Shape::Mesh(m) => {
            let masked = mask_mesh_radial(m, mask);
            if masked.vertices.is_empty() {
                *shape = egui::Shape::Noop;
            } else {
                *shape = egui::Shape::mesh(masked);
            }
        }
        egui::Shape::Rect(rs)
            if rs.fill.a() > 0 && rs.stroke.width <= 0.0 && rs.brush.is_none() =>
        {
            let corners = (rs.corner_radius != CornerRadius::ZERO).then_some(rs.corner_radius);
            if let Some(masked) = super::radial_masked_fill_mesh(rs.rect, corners, rs.fill, mask) {
                *shape = egui::Shape::mesh(masked);
            } else {
                *shape = egui::Shape::Noop;
            }
        }
        egui::Shape::Vec(all) => {
            for s in all {
                mask_shape_radial_in_place(s, mask);
            }
        }
        other => {
            let bounds = other.visual_bounding_rect();
            if bounds.is_positive() {
                let a = radial_mask_alpha(mask, bounds.center());
                if a <= 0.001 {
                    *other = egui::Shape::Noop;
                } else if a < 0.999 {
                    fade_masked_shape(other, a);
                }
            }
        }
    }
}

fn fade_masked_shape(shape: &mut egui::Shape, alpha: f32) {
    match shape {
        egui::Shape::Vec(all) => {
            for s in all {
                fade_masked_shape(s, alpha);
            }
        }
        egui::Shape::Text(t) => t.opacity_factor *= alpha,
        _ => egui::epaint::shape_transform::adjust_colors(shape, move |c| {
            if *c != egui::Color32::PLACEHOLDER {
                *c = c.gamma_multiply(alpha);
            }
        }),
    }
}

/// The hidden elements' content out, the unclaimed boxes in.
#[allow(clippy::too_many_arguments)]
fn paint_boxes(
    ctx: &egui::Context,
    boxes: &[BoxLayerPlan],
    drawn: &Drawn,
    over_img: &[bool],
    shell_floor: &[(LayerId, usize)],
    main_node: Option<usize>,
    main_clip: Option<Rect>,
    shelf_clip: &[Option<Rect>],
    layer_bounds: &mut LayerBounds,
) -> Vec<Placed> {
    let mut placed = Vec::new();
    let content_rect = ctx.content_rect();
    for (layer, boxes, gone, gone_bands) in boxes {
        let layer = *layer;
        let end = ctx.graphics_mut(|g| g.entry(layer).next_idx().0);
        crate::luna::ui_stats::record_underlay_shapes(end);
        let mut bounds: Option<Vec<Rect>> = None;
        // What the pass drew inside hidden elements goes first.
        if !gone.is_empty() {
            ctx.graphics_mut(|g| {
                let list = g.entry(layer);
                let mut bvec: Vec<Rect> = list
                    .all_entries()
                    .take(end)
                    .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect))
                    .collect();
                let inside: Vec<usize> = bvec
                    .iter()
                    .enumerate()
                    .filter(|(i, b)| {
                        b.is_positive()
                            && gone_bands.band(b.center().y).iter().any(|&gi| {
                                let (r, node) = gone[gi];
                                r.expand(2.0).contains_rect(**b) && drawn.mine(layer, *i, **b, node)
                            })
                    })
                    .map(|(i, _)| i)
                    .collect();
                for i in inside {
                    list.reset_shape(egui::layers::ShapeIdx(i));
                    bvec[i] = Rect::NOTHING;
                }
                bounds = Some(bvec);
            });
        }
        if boxes.is_empty() {
            if let Some(bvec) = bounds {
                layer_bounds.insert(layer, bvec);
            }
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
            match_rect: Rect,
            under: Vec<egui::Shape>,
            border: Vec<egui::Shape>,
            under_bounds: Rect,
            border_bounds: Rect,
            node: usize,
        }
        // Each box's shapes: under-content fills/layers and perimeter borders.
        let mut made: Vec<MadeBox> = Vec::new();
        for Boxed {
            key,
            node,
            rect: r,
            match_rect,
            within,
            native_round,
        } in boxes
        {
            let node = *node;
            let r = *r;
            let match_rect = *match_rect;
            let native_round = *native_round;
            let skip_fill = fill_claimed(key);
            let skip_border = border_claimed(key);
            let skip_layers = layers_claimed(key);
            let skip_shadow = shadow_claimed(key);
            let skip_backdrop = backdrop_claimed(key);
            let look = quiet(|| super::anchor_look(key).filter(|l| l.paints_box()));
            let Some(look) = look else {
                continue;
            };
            let has_under = (!skip_fill && look.fill.is_some())
                || (look.layers && !skip_layers)
                || (!skip_backdrop && look.backdrop.is_some())
                || (!skip_shadow && look.has_outer_shadow());
            let has_border = !skip_border
                && (look.layers
                    || look.sides.is_some()
                    || look.sides_styled.is_some()
                    || look.border_image.is_some()
                    || look.has_inset_shadow());
            if !has_under && !has_border {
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
            let real_node = drawn.real_node(node);
            let in_main = main_node.is_some_and(|m| {
                real_node < drawn.real && real_node != m && drawn.within(real_node, m)
            });
            let clip_limit = if in_main {
                match (main_clip, shelf_clip.get(real_node).copied().flatten()) {
                    (Some(mc), Some(sc)) => Some(Rect::from_x_y_ranges(
                        mc.x_range().intersection(sc.x_range()),
                        mc.y_range(),
                    )),
                    (Some(mc), None) => Some(mc),
                    (None, Some(sc)) => Some(sc),
                    (None, None) => None,
                }
            } else {
                None
            };
            if let Some(lim) = clip_limit
                && !r.intersects(lim)
            {
                continue;
            }
            let native_corner = if native_round {
                CornerRadius::same((r.width().min(r.height()) / 2.0).round().clamp(0.0, 255.0) as u8)
            } else {
                CornerRadius::ZERO
            };
            PAINTING.with(|p| p.set(true));
            let (under, border) = quiet(|| {
                super::anchor_look::paint_look_split_granular(
                    &ui,
                    key,
                    &look,
                    r,
                    native_corner,
                    opacity,
                    skip_fill,
                    skip_border,
                    skip_layers,
                    skip_shadow,
                    skip_backdrop,
                )
            });
            PAINTING.with(|p| p.set(false));
            if !under.is_empty() || !border.is_empty() {
                let under_bounds = shapes_bounds(&under);
                let border_bounds = shapes_bounds(&border);
                made.push(MadeBox {
                    rect: r,
                    match_rect,
                    under,
                    border,
                    under_bounds,
                    border_bounds,
                    node,
                });
                #[cfg(any(test, feature = "demo"))]
                with(|s| s.underlay.painted.insert(key.clone()));
            }
        }
        if made.is_empty() {
            if let Some(bvec) = bounds {
                layer_bounds.insert(layer, bvec);
            }
            continue;
        }
        let floor_at = shell_floor
            .iter()
            .filter(|(l, _)| *l == layer)
            .map(|(_, at)| *at)
            .max()
            .unwrap_or(0);
        PAINT_SCRATCH.with(|scratch_cell| {
            let mut scratch = scratch_cell.borrow_mut();
            let PaintScratch {
                clips,
                pics,
                is_words,
                is_line,
            } = &mut *scratch;
            ctx.graphics_mut(|g| {
                let list = g.entry(layer);
                let mut bounds = bounds.unwrap_or_else(|| {
                    list.all_entries()
                        .take(end)
                        .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect))
                        .collect()
                });
                clips.clear();
                pics.clear();
                is_words.clear();
                is_line.clear();
                clips.reserve(end);
                pics.reserve(end);
                is_words.reserve(end);
                is_line.reserve(end);
                for c in list.all_entries().take(end) {
                    clips.push(c.clip_rect);
                    pics.push(picture(&c.shape));
                    is_words.push(words(&c.shape));
                    is_line.push(matches!(&c.shape, egui::Shape::LineSegment { .. }));
                }
                // One unified Y-band index over `(b.min.y - 1.0, b.max.y + 1.0)`
                // covers center (`inside`), touch (`mostly_in`), and enclosing
                // (`round`) queries simultaneously, avoiding 2 redundant builds.
                let shape_bands = YBands::from_y_ranges(
                    bounds.iter().map(|b| {
                        if b.is_positive() {
                            (b.min.y - 1.0, b.max.y + 1.0)
                        } else {
                            (1.0, -1.0)
                        }
                    }),
                    end,
                );
                let first_in_bands = |yb: &YBands,
                                      min_y: f32,
                                      max_y: f32,
                                      pred: &dyn Fn(usize) -> bool|
                 -> Option<usize> {
                    if yb.bands.is_empty() {
                        return None;
                    }
                    let lo = yb.idx(min_y);
                    let hi = yb.idx(max_y);
                    if hi - lo > 16 {
                        return (0..end).find(|&i| pred(i));
                    }
                    let mut best: Option<usize> = None;
                    for band in &yb.bands[lo..=hi] {
                        for &i in band {
                            if best.is_some_and(|b| i >= b) {
                                break;
                            }
                            if pred(i) {
                                best = Some(i);
                                break;
                            }
                        }
                    }
                    best
                };
                let last_in_bands = |yb: &YBands,
                                     min_y: f32,
                                     max_y: f32,
                                     pred: &dyn Fn(usize) -> bool|
                 -> Option<usize> {
                    if yb.bands.is_empty() {
                        return None;
                    }
                    let lo = yb.idx(min_y);
                    let hi = yb.idx(max_y);
                    if hi - lo > 16 {
                        return (0..end).rev().find(|&i| pred(i));
                    }
                    let mut best: Option<usize> = None;
                    for band in &yb.bands[lo..=hi] {
                        for &i in band.iter().rev() {
                            if best.is_some_and(|b| i <= b) {
                                break;
                            }
                            if pred(i) {
                                best = Some(i);
                                break;
                            }
                        }
                    }
                    best
                };
                // Where each box goes: before a shape, or after one (`after_under`
                // runs before `after_border` so child fills never overwrite parent
                // borders in the same slot).
                type Slots = BTreeMap<usize, Vec<(usize, Vec<egui::Shape>, Rect)>>;
                let mut before: Slots = BTreeMap::new();
                let mut after_under: Slots = BTreeMap::new();
                let mut after_border: Slots = BTreeMap::new();
                for MadeBox {
                    rect: r,
                    match_rect: mr,
                    under,
                    border,
                    under_bounds,
                    border_bounds,
                    node,
                } in made
                {
                    // `paint_look_split_granular` already applied `opacity` once to
                    // every returned shape (fills, layers, borders, backdrops, and
                    // GPU/CPU shadows), avoiding opacity^2 double-multiplication.
                    let visible_r = r.intersect(content_rect);
                    let unclipped = |i: usize| {
                        !visible_r.is_positive() || clips[i].expand(2.0).contains_rect(visible_r)
                    };
                    let real_node = drawn.real_node(node);
                    let in_main = main_node.is_some_and(|m| {
                        real_node < drawn.real && real_node != m && drawn.within(real_node, m)
                    });
                    let fallback_clip = if in_main {
                        match (main_clip, shelf_clip.get(real_node).copied().flatten()) {
                            (Some(mc), Some(sc)) => Rect::from_x_y_ranges(
                                mc.x_range().intersection(sc.x_range()),
                                mc.y_range(),
                            ),
                            (Some(mc), None) => mc,
                            (None, Some(sc)) => sc,
                            (None, None) => Rect::EVERYTHING,
                        }
                    } else {
                        Rect::EVERYTHING
                    };
                    let shell_bg = |i: usize| {
                        in_main && i < floor_at && !is_words[i] && !pics[i] && round(bounds[i], mr)
                    };
                    if !under.is_empty() {
                        if over_img.get(node).copied().unwrap_or(false)
                            && let Some(i) = {
                                let from_c = last_in_bands(
                                    &shape_bands,
                                    mr.min.y - 1.0,
                                    mr.max.y + 1.0,
                                    &|i| pics[i] && inside(bounds[i], mr),
                                );
                                let from_r = shape_bands
                                    .band(mr.center().y)
                                    .iter()
                                    .rev()
                                    .copied()
                                    .find(|&i| pics[i] && round(bounds[i], mr));
                                match (from_c, from_r) {
                                    (Some(a), Some(b)) => Some(a.max(b)),
                                    (a, b) => a.or(b),
                                }
                            }
                        {
                            after_under
                                .entry(i)
                                .or_default()
                                .push((node, under, under_bounds));
                        } else if let Some(i) =
                            first_in_bands(&shape_bands, mr.min.y - 1.0, mr.max.y + 1.0, &|i| {
                                !shell_bg(i) && inside(bounds[i], mr)
                            })
                        {
                            before
                                .entry(i)
                                .or_default()
                                .push((node, under, under_bounds));
                        } else if let Some(i) =
                            first_in_bands(&shape_bands, mr.min.y, mr.max.y, &|i| {
                                !shell_bg(i) && mostly_in(bounds[i], mr)
                            })
                        {
                            before
                                .entry(i)
                                .or_default()
                                .push((node, under, under_bounds));
                        } else if let Some(i) = shape_bands
                            .band(mr.center().y)
                            .iter()
                            .rev()
                            .copied()
                            .find(|&i| round(bounds[i], mr))
                        {
                            after_under
                                .entry(i)
                                .or_default()
                                .push((node, under, under_bounds));
                        } else if fallback_clip.is_positive() {
                            let start = list.next_idx().0;
                            let len = under.len();
                            for s in &under {
                                bounds.push(s.visual_bounding_rect().intersect(fallback_clip));
                            }
                            list.extend(fallback_clip, under);
                            for idx in start..start + len {
                                placed.push(Placed {
                                    layer,
                                    idx,
                                    boxes: vec![(node, 0..1)],
                                    own: usize::MAX,
                                });
                            }
                        }
                    }
                    if !border.is_empty() {
                        if let Some(i) =
                            last_in_bands(&shape_bands, mr.min.y - 1.0, mr.max.y + 1.0, &|i| {
                                !is_line[i]
                                    && unclipped(i)
                                    && (inside(bounds[i], mr) || mostly_in(bounds[i], mr))
                            })
                        {
                            after_border
                                .entry(i)
                                .or_default()
                                .push((node, border, border_bounds));
                        } else if let Some(i) =
                            last_in_bands(&shape_bands, mr.min.y - 1.0, mr.max.y + 1.0, &|i| {
                                unclipped(i) && (inside(bounds[i], mr) || mostly_in(bounds[i], mr))
                            })
                        {
                            after_border
                                .entry(i)
                                .or_default()
                                .push((node, border, border_bounds));
                        } else if let Some(i) = shape_bands
                            .band(mr.center().y)
                            .iter()
                            .rev()
                            .copied()
                            .find(|&i| !is_line[i] && unclipped(i) && round(bounds[i], mr))
                        {
                            after_border
                                .entry(i)
                                .or_default()
                                .push((node, border, border_bounds));
                        } else if let Some(i) = shape_bands
                            .band(mr.center().y)
                            .iter()
                            .rev()
                            .copied()
                            .find(|&i| unclipped(i) && round(bounds[i], mr))
                        {
                            after_border
                                .entry(i)
                                .or_default()
                                .push((node, border, border_bounds));
                        } else if fallback_clip.is_positive() {
                            let start = list.next_idx().0;
                            let len = border.len();
                            for s in &border {
                                bounds.push(s.visual_bounding_rect().intersect(fallback_clip));
                            }
                            list.extend(fallback_clip, border);
                            for idx in start..start + len {
                                placed.push(Placed {
                                    layer,
                                    idx,
                                    boxes: vec![(node, 0..1)],
                                    own: usize::MAX,
                                });
                            }
                        }
                    }
                }
                let mut slots: Vec<usize> = before
                    .keys()
                    .chain(after_under.keys())
                    .chain(after_border.keys())
                    .copied()
                    .collect();
                slots.sort_unstable();
                slots.dedup();
                for i in slots {
                    let under = before.remove(&i).unwrap_or_default();
                    let over_u = after_under.remove(&i).unwrap_or_default();
                    let over_b = after_border.remove(&i).unwrap_or_default();
                    let mut all = Vec::new();
                    let mut held = Vec::new();
                    let mut extra_bounds = Rect::NOTHING;
                    for (node, shapes, sb) in under {
                        let from = all.len();
                        all.extend(shapes);
                        held.push((node, from..all.len()));
                        extra_bounds = extra_bounds.union(sb);
                    }
                    let own = all.len();
                    all.push(egui::Shape::Noop);
                    for (node, shapes, sb) in over_u.into_iter().chain(over_b) {
                        let from = all.len();
                        all.extend(shapes);
                        held.push((node, from..all.len()));
                        extra_bounds = extra_bounds.union(sb);
                    }
                    let clipped = extra_bounds.intersect(clips[i]);
                    if clipped.is_positive() {
                        bounds[i] = bounds[i].union(clipped);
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
                layer_bounds.insert(layer, bounds);
            });
        });
    }
    placed
}

/// Clears per-anchor native claims when the active theme or Luna runtime
/// resets so claims from one theme cannot suppress another's boxes.
pub(super) fn clear_claims() {
    CLAIMS.with(|c| {
        let mut c = c.borrow_mut();
        if !c.is_empty() {
            c.clear();
            bump_claims_gen();
        }
    });
}

/// Evicts claim entries only for host keys whose override changed or left,
/// hitting the single claim map instead of 10 separate sets.
pub(super) fn evict_claims<'a>(keys: impl IntoIterator<Item = &'a str>) {
    CLAIMS.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_empty() {
            return;
        }
        let mut removed = false;
        for k in keys {
            removed |= c.remove(k).is_some();
        }
        if removed {
            bump_claims_gen();
        }
    });
}

/// Shifts a shape's clip rect by `t` while keeping any edge of `orig` that was
/// already pinned to the scroll viewport (`main_clip`) from being pulled inward
/// when the transform moves content *into* the viewport.
fn shift_clip_in_viewport(
    orig: Rect,
    current: Rect,
    t: egui::emath::TSTransform,
    main_clip: Option<Rect>,
) -> Rect {
    let mut shifted = t.mul_rect(current);
    if let Some(mc) = main_clip {
        let dx = t.translation.x;
        let dy = t.translation.y;
        if dy < 0.0 && orig.max.y >= mc.max.y - 1.0 {
            shifted.max.y = shifted.max.y.max(mc.max.y);
        }
        if dy > 0.0 && orig.min.y <= mc.min.y + 1.0 {
            shifted.min.y = shifted.min.y.min(mc.min.y);
        }
        if dx < 0.0 && orig.max.x >= mc.max.x - 1.0 {
            shifted.max.x = shifted.max.x.max(mc.max.x);
        }
        if dx > 0.0 && orig.min.x <= mc.min.x + 1.0 {
            shifted.min.x = shifted.min.x.min(mc.min.x);
        }
        shifted = shifted.intersect(mc);
    }
    shifted
}

#[cfg(test)]
pub(super) fn test_clear_claims() {
    clear_claims();
}

#[cfg(test)]
mod clip_shift_tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn upward_shift_preserves_viewport_clipped_bottom_edge() {
        let mc = Rect::from_min_max(pos2(240.0, 26.0), pos2(1280.0, 712.0));
        // A track title cell clipped against the viewport bottom before shifting up by 28px.
        let cell_clipped = Rect::from_min_max(pos2(380.0, 686.0), pos2(615.0, 712.0));
        let t = egui::emath::TSTransform::from_translation(vec2(0.0, -28.0));
        let shifted = shift_clip_in_viewport(cell_clipped, cell_clipped, t, Some(mc));
        assert_eq!(shifted.left(), 380.0);
        assert_eq!(shifted.right(), 615.0);
        assert_eq!(shifted.top(), 658.0);
        assert_eq!(
            shifted.bottom(),
            712.0,
            "viewport-clipped bottom edge must stay at viewport bottom instead of slicing the shifted row at 684px"
        );
    }

    #[test]
    fn upward_shift_still_moves_interior_cell_clip_edges() {
        let mc = Rect::from_min_max(pos2(240.0, 26.0), pos2(1280.0, 712.0));
        let interior = Rect::from_min_max(pos2(380.0, 400.0), pos2(615.0, 454.0));
        let t = egui::emath::TSTransform::from_translation(vec2(0.0, -28.0));
        let shifted = shift_clip_in_viewport(interior, interior, t, Some(mc));
        assert_eq!(
            shifted,
            Rect::from_min_max(pos2(380.0, 400.0 - 28.0), pos2(615.0, 454.0 - 28.0))
        );
    }
}

#[cfg(test)]
mod theme_underlay_tests {
    use super::*;
    use crate::luna::dom::{DomOverlay, HostNode, HostOverride, HostTree, Style};
    use egui::{pos2, vec2};

    #[test]
    fn pill_switch_label_receives_native_round_corners() {
        let switch = HostNode {
            key: "settings-switch-test".into(),
            parent: None,
            tag: "label".into(),
            attrs: vec![("class".into(), "_label_12bd8cc _checked_3422d33".into())],
            text: None,
            rect: Some([100.0, 100.0, 42.0, 26.0]),
            scroll: None,
            value: None,
            stand_in: false,
        };
        assert!(
            node_native_round(&switch, None),
            "pill toggle label must be recognized as native round so themed fills do not paint square corners behind the pill"
        );
    }

    #[test]
    fn sibling_empty_glare_does_not_steal_image_filter() {
        use std::sync::Arc;
        let tree = Arc::new(HostTree {
            nodes: vec![
                HostNode {
                    key: "tilt".into(),
                    parent: None,
                    tag: "div".into(),
                    attrs: vec![("class".into(), "_tilt_test".into())],
                    text: None,
                    rect: Some([40.0, 40.0, 200.0, 200.0]),
                    scroll: None,
                    value: None,
                    stand_in: false,
                },
                HostNode {
                    key: "cover-img".into(),
                    parent: Some("tilt".into()),
                    tag: "img".into(),
                    attrs: vec![("class".into(), "_artworkImage_5bde5a4".into())],
                    text: None,
                    rect: Some([40.0, 40.0, 200.0, 200.0]),
                    scroll: None,
                    value: None,
                    stand_in: false,
                },
                HostNode {
                    key: "glare-div".into(),
                    parent: Some("tilt".into()),
                    tag: "div".into(),
                    attrs: vec![("class".into(), "_glare_fdbaeab".into())],
                    text: None,
                    rect: Some([40.0, 40.0, 200.0, 200.0]),
                    scroll: None,
                    value: None,
                    stand_in: false,
                },
            ],
            ..HostTree::default()
        });
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "glare-div".into(),
            HostOverride {
                style: Style {
                    filter: Some("sepia(1) hue-rotate(200deg) saturate(399)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::test_clear_underlay();
        super::super::test_overlay(Some(o));
        let ctx = egui::Context::default();
        let cover_rect = Rect::from_min_size(pos2(40.0, 40.0), vec2(200.0, 200.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                let mut mesh = egui::Mesh::with_texture(egui::TextureId::default());
                mesh.add_rect_with_uv(
                    cover_rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                ui.painter().add(egui::Shape::mesh(mesh));
                super::super::test_underlay_flush(ui.ctx(), tree.clone());
            },
        );
        out.textures_delta.clear();
        super::super::test_overlay(None);
        super::super::test_clear_underlay();

        let tinted = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Mesh(m) => m.vertices.first().map(|v| v.color),
            _ => None,
        });
        assert_eq!(
            tinted,
            Some(egui::Color32::WHITE),
            "empty sibling overlay filter must not tint the sibling cover image mesh: {tinted:?}"
        );
    }

    #[test]
    fn pseudo_style_folds_border_corner_radius_longhands() {
        // Pick a real TIDAL node class from tidal_pseudo.json that has border-*-radius,
        // or test directly against a node with a pseudo box if present; also verify
        // theme border-radius overrides cleanly.
        let mut found_node = None;
        for (cls, tag) in [
            ("_dataContainer_77e9f1b", "div"),
            ("_coverArt_79d862c", "div"),
            ("_artwork_941d1cf", "figure"),
        ] {
            let n = HostNode {
                key: "probe".into(),
                parent: None,
                tag: tag.into(),
                attrs: vec![("class".into(), cls.into())],
                text: None,
                rect: None,
                scroll: None,
                value: None,
                stand_in: false,
            };
            if let Some(crate::luna::tidal_pseudo::TidalPseudo::Box(own)) =
                crate::luna::tidal_pseudo::of(&n, false)
                && own.contains_key("border-top-left-radius")
            {
                found_node = Some(n);
                break;
            }
        }
        if let Some(node) = found_node {
            let merged = pseudo_style(&node, false, &Style::default()).expect("pseudo style");
            assert!(
                merged.border_radius.is_some(),
                "corner longhands from tidal_pseudo must fold into border_radius: {merged:?}"
            );
            let overridden = pseudo_style(
                &node,
                false,
                &Style {
                    border_radius: Some("16px".into()),
                    ..Style::default()
                },
            )
            .expect("overridden pseudo style");
            assert_eq!(overridden.border_radius.as_deref(), Some("16px"));
        }
    }

    #[test]
    fn placed_pseudo_mover_transforms_its_own_box_shapes() {
        use std::sync::Arc;
        let tree = Arc::new(HostTree {
            nodes: vec![HostNode {
                key: "header-box".into(),
                parent: None,
                tag: "div".into(),
                attrs: vec![],
                text: None,
                rect: Some([100.0, 50.0, 200.0, 40.0]),
                scroll: None,
                value: None,
                stand_in: false,
            }],
            ..HostTree::default()
        });
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "header-box".into(),
            HostOverride {
                before: Some(Style {
                    content: Some(" ".into()),
                    position: Some("absolute".into()),
                    left: Some("50%".into()),
                    top: Some("0px".into()),
                    width: Some("40px".into()),
                    height: Some("4px".into()),
                    transform: Some("translateX(-50%)".into()),
                    background_color: Some("#ff0000".into()),
                    ..Style::default()
                }),
                ..HostOverride::default()
            },
        );
        super::super::test_clear_underlay();
        super::super::test_overlay(Some(o));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 300.0))),
                ..Default::default()
            },
            |ui| {
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 40.0)),
                    0.0,
                    egui::Color32::from_rgb(20, 20, 20),
                );
                super::super::test_underlay_flush(ui.ctx(), tree.clone());
            },
        );
        out.textures_delta.clear();
        super::super::test_overlay(None);
        super::super::test_clear_underlay();

        fn find_red_rect(shape: &egui::Shape) -> Option<Rect> {
            match shape {
                egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgb(255, 0, 0) => {
                    Some(r.rect)
                }
                egui::Shape::Vec(v) => v.iter().find_map(find_red_rect),
                _ => None,
            }
        }
        let red = out
            .shapes
            .iter()
            .find_map(|s| find_red_rect(&s.shape))
            .expect("placed ::before red bar must be painted");
        // Host is x=[100, 300], left:50% places at x=200..240, translateX(-50%) shifts -20 -> x=180..220.
        assert!(
            (red.min.x - 180.0).abs() < 1.0 && (red.max.x - 220.0).abs() < 1.0,
            "placed ::before must be centred at [180, 220], got {red:?}"
        );
    }

    #[test]
    fn underlay_forwards_opacity_to_backdrop_shape() {
        let _guard = super::super::super::backdrop::force(true);
        let backdrop = super::super::super::backdrop::Backdrop::parse_cached("blur(8px)")
            .expect("parsed backdrop");
        let look = super::super::AnchorLook {
            backdrop: Some(backdrop),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(100.0, 50.0));
        let mut zero_count = 0;
        let mut half_count = 0;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let (u0, _) = super::super::anchor_look::paint_look_split_granular(
                ui,
                "test-glass",
                &look,
                rect,
                CornerRadius::ZERO,
                0.0,
                true,
                true,
                true,
                true,
                false,
            );
            zero_count = u0
                .iter()
                .filter(|s| matches!(s, egui::Shape::Callback(_)))
                .count();
            let (u5, _) = super::super::anchor_look::paint_look_split_granular(
                ui,
                "test-glass",
                &look,
                rect,
                CornerRadius::ZERO,
                0.5,
                true,
                true,
                true,
                true,
                false,
            );
            half_count = u5
                .iter()
                .filter(|s| matches!(s, egui::Shape::Callback(_)))
                .count();
        });
        out.textures_delta.clear();
        assert_eq!(zero_count, 0, "opacity 0 must suppress backdrop callback");
        assert_eq!(half_count, 1, "opacity 0.5 must emit backdrop callback");
    }

    #[test]
    fn node_native_round_covers_circular_card_overlay_controls() {
        let make = |tag: &str, cls: &str| crate::luna::dom::HostNode {
            key: "k".into(),
            parent: None,
            tag: std::borrow::Cow::Owned(tag.into()),
            attrs: vec![(
                std::borrow::Cow::Borrowed("class"),
                std::borrow::Cow::Owned(cls.into()),
            )],
            text: None,
            rect: None,
            value: None,
            scroll: None,
            stand_in: false,
        };
        assert!(node_native_round(
            &make("div", "css-75d7zy _fx_e9c441f"),
            None
        ));
        assert!(node_native_round(
            &make("button", "tidal-ui__button css-bzw2lh"),
            None
        ));
        assert!(node_native_round(&make("button", "_button_c372e89"), None));
        assert!(node_native_round(
            &make("button", "_noPadding_9cb3eea _iconButton_4b3ed40"),
            None,
        ));
        assert!(!node_native_round(
            &make("button", "_iconButton_4b3ed40 _notCircleIcon_dad7d82"),
            None,
        ));
        let fav_box = make("div", "_favoriteButtonContainer_9320e1a");
        assert!(node_native_round(&make("button", "plain"), Some(&fav_box)));
        let round_cover = make("div", "_round_5776dee");
        assert!(node_native_round(
            &make("div", "_overlay_91ba65b"),
            Some(&round_cover)
        ));
        assert!(!node_native_round(&make("div", "_overlay_91ba65b"), None));
    }

    #[test]
    fn single_claim_map_tracks_and_evicts_granular_flags() {
        clear_claims();
        claim_fill_of("anchor-a");
        claim_border_of("anchor-a");
        assert!(fill_claimed("anchor-a"));
        assert!(border_claimed("anchor-a"));
        assert!(!layers_claimed("anchor-a"));
        assert!(!shadow_claimed("anchor-a"));
        claim_key("anchor-b");
        assert!(fill_claimed("anchor-b"));
        assert!(border_claimed("anchor-b"));
        assert!(layers_claimed("anchor-b"));
        evict_claims(["anchor-a"]);
        assert!(!fill_claimed("anchor-a"));
        assert!(!border_claimed("anchor-a"));
        assert!(fill_claimed("anchor-b"));
        clear_claims();
        assert!(!fill_claimed("anchor-b"));
    }

    #[test]
    fn drop_shadow_wraps_small_icon_mesh_without_square_box() {
        let mut icon = egui::Mesh::default();
        icon.add_colored_rect(
            Rect::from_min_size(pos2(10.0, 10.0), vec2(16.0, 16.0)),
            egui::Color32::WHITE,
        );
        let mut shape = egui::Shape::mesh(icon);
        let shadow = super::super::super::theme_layout::BoxShadowLayer {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 1.5,
            spread: 0.0,
            color: egui::Color32::WHITE,
            inset: false,
        };
        apply_drop_shadows(&mut shape, &[shadow], CornerRadius::ZERO);
        let egui::Shape::Vec(parts) = shape else {
            panic!("expected Shape::Vec with drop-shadow meshes + original icon");
        };
        // 1 center + 6 halo taps + 1 original icon = 8 meshes.
        assert_eq!(parts.len(), 8);
        assert!(parts.iter().all(|s| matches!(s, egui::Shape::Mesh(_))));
    }

    #[test]
    fn drop_shadow_preserves_element_corner_radius_for_large_meshes() {
        let mut card = egui::Mesh::default();
        card.add_colored_rect(
            Rect::from_min_size(pos2(20.0, 20.0), vec2(160.0, 100.0)),
            egui::Color32::WHITE,
        );
        let shadow = super::super::super::theme_layout::BoxShadowLayer {
            offset_x: 0.0,
            offset_y: 4.0,
            blur: 10.0,
            spread: 0.0,
            color: egui::Color32::from_rgba_unmultiplied(0, 0, 0, 180),
            inset: false,
        };
        let mut square_shape = egui::Shape::mesh(card.clone());
        apply_drop_shadows(&mut square_shape, &[shadow], CornerRadius::ZERO);
        let mut round_shape = egui::Shape::mesh(card);
        apply_drop_shadows(&mut round_shape, &[shadow], CornerRadius::same(24));
        let count_verts = |s: &egui::Shape| -> usize {
            match s {
                egui::Shape::Vec(v) => v
                    .iter()
                    .filter_map(|p| match p {
                        egui::Shape::Mesh(m) => Some(m.vertices.len()),
                        _ => None,
                    })
                    .sum(),
                _ => 0,
            }
        };
        assert!(
            count_verts(&round_shape) > count_verts(&square_shape),
            "rounded >48px mesh drop-shadow must tessellate rounded corners instead of forcing CornerRadius::ZERO"
        );
    }

    #[test]
    fn underlay_cpu_shadow_applies_opacity_once_not_squared() {
        let _guard = super::super::super::backdrop::force(false);
        let shadow = super::super::super::theme_layout::BoxShadowLayer {
            offset_x: 0.0,
            offset_y: 8.0,
            blur: 0.0,
            spread: 4.0,
            color: egui::Color32::from_rgba_unmultiplied(255, 0, 0, 200),
            inset: false,
        };
        let look = super::super::AnchorLook {
            box_shadows: vec![shadow],
            opacity: Some(0.5),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(120.0, 60.0));
        let mut max_alpha = 0u8;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let (under, _) = super::super::anchor_look::paint_look_split_granular(
                ui,
                "opacity-box",
                &look,
                rect,
                CornerRadius::ZERO,
                0.5,
                true,
                true,
                true,
                false,
                true,
            );
            fn peak_alpha(shape: &egui::Shape) -> u8 {
                match shape {
                    egui::Shape::Mesh(m) => {
                        m.vertices.iter().map(|v| v.color.a()).max().unwrap_or(0)
                    }
                    egui::Shape::Vec(v) => v.iter().map(peak_alpha).max().unwrap_or(0),
                    _ => 0,
                }
            }
            max_alpha = under.iter().map(peak_alpha).max().unwrap_or(0);
        });
        out.textures_delta.clear();
        // 200 * 0.5 = 100 (NOT 200 * 0.25 = 50 from double-multiplication).
        assert!(
            (85..=115).contains(&max_alpha),
            "CPU shadow alpha should reflect 0.5x once (~100), not 0.25x (~50): got {max_alpha}"
        );
    }

    #[test]
    fn radial_mask_modulates_mesh_and_rect_shapes() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(120.0, 120.0));
        let mask = super::super::parse_radial_mask(
            "radial-gradient(circle at 50% 50%, black 0%, black 40%, transparent 100%)",
            r,
            14.0,
            [1280.0, 800.0],
        )
        .expect("radial mask");
        let mut mesh = egui::Mesh::default();
        mesh.add_colored_rect(r, egui::Color32::WHITE);
        let mut shape = egui::Shape::mesh(mesh);
        mask_shape_radial_in_place(&mut shape, &mask);
        let egui::Shape::Mesh(masked) = shape else {
            panic!("expected masked mesh");
        };
        assert!(
            masked.vertices.len() > 12,
            "large quad should subdivide so center stays opaque under radial mask"
        );
        let center_alpha = masked
            .vertices
            .iter()
            .filter(|v| v.pos.distance(r.center()) < 15.0)
            .map(|v| v.color.a())
            .max()
            .unwrap_or(0);
        let corner_alpha = masked
            .vertices
            .iter()
            .filter(|v| v.pos.distance(r.left_top()) < 2.0)
            .map(|v| v.color.a())
            .max()
            .unwrap_or(0);
        assert!(
            center_alpha >= 240,
            "center should stay opaque: {center_alpha}"
        );
        assert!(
            corner_alpha <= 5,
            "outer corner should fade transparent: {corner_alpha}"
        );
    }

    #[test]
    fn placed_distinguishes_full_box_inset_zero_from_positioned_sub_boxes() {
        let full_cover = crate::luna::dom::Style {
            position: Some("absolute".into()),
            top: Some("0".into()),
            right: Some("0".into()),
            bottom: Some("0".into()),
            left: Some("0".into()),
            ..Default::default()
        };
        assert!(
            !placed(&full_cover),
            "exact inset:0 full cover belongs to box_layers"
        );

        let top_left_100 = crate::luna::dom::Style {
            position: Some("absolute".into()),
            top: Some("0".into()),
            left: Some("0".into()),
            width: Some("100%".into()),
            height: Some("100%".into()),
            ..Default::default()
        };
        assert!(
            !placed(&top_left_100),
            "top:0 left:0 width:100% height:100% full cover belongs to box_layers"
        );

        let sub_bar = crate::luna::dom::Style {
            position: Some("absolute".into()),
            left: Some("0".into()),
            right: Some("0".into()),
            bottom: Some("0".into()),
            height: Some("2px".into()),
            ..Default::default()
        };
        assert!(placed(&sub_bar), "positioned sub-box belongs to underlay");

        let fixed_cover = crate::luna::dom::Style {
            position: Some("fixed".into()),
            top: Some("0".into()),
            right: Some("0".into()),
            bottom: Some("0".into()),
            left: Some("0".into()),
            ..Default::default()
        };
        assert!(
            placed(&fixed_cover),
            "fixed pseudo always belongs to underlay"
        );
    }

    #[test]
    fn underlay_flags_skips_non_visual_overrides_and_tracks_features() {
        let mut o = DomOverlay::default();
        o.hosts.insert(
            "row:0".into(),
            HostOverride {
                attrs: vec![("data-seen".into(), "1".into())],
                classes: vec!["tagged".into()],
                listens: vec!["click".into()],
                ..Default::default()
            },
        );
        assert!(
            !UnderlayFlags::from_overlay(&o).any(),
            "attrs/classes/listens alone need no underlay flush"
        );
        o.hosts.insert(
            "card:0".into(),
            HostOverride {
                style: Style {
                    background_color: Some("#112233".into()),
                    filter: Some("brightness(1.1)".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let flags = UnderlayFlags::from_overlay(&o);
        assert!(flags.any());
        assert!(flags.has_box_style);
        assert!(flags.has_filter);
        assert!(!flags.has_hidden);
        assert!(!flags.has_text_shadow);
        assert!(!flags.has_mask);
        assert!(!flags.has_pseudos);
    }

    #[test]
    fn tree_index_cache_reuses_same_arc_across_flushes() {
        let tree = Arc::new(HostTree {
            nodes: vec![HostNode {
                key: "box".into(),
                parent: None,
                tag: "div".into(),
                rect: Some([10.0, 10.0, 100.0, 40.0]),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut o = DomOverlay {
            version: 1,
            ..Default::default()
        };
        o.hosts.insert(
            "box".into(),
            HostOverride {
                style: Style {
                    background_color: Some("#ff0000".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        super::super::test_clear_underlay();
        super::super::test_overlay(Some(o));
        let ctx = egui::Context::default();
        let mut ptr1 = None;
        let mut ptr2 = None;
        for slot in [&mut ptr1, &mut ptr2] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
                    ..Default::default()
                },
                |ui| {
                    super::super::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
                },
            );
            out.textures_delta.clear();
            *slot = with(|s| s.underlay.tree_index.as_ref().map(Arc::as_ptr));
        }
        super::super::test_overlay(None);
        super::super::test_clear_underlay();
        assert!(ptr1.is_some());
        assert_eq!(ptr1, ptr2, "identical HostTree Arc must reuse TreeIndex");
    }

    #[test]
    fn flush_plan_reuses_arc_and_invalidates_on_claim_or_overlay_change() {
        let tree = Arc::new(HostTree {
            nodes: vec![HostNode {
                key: "plan-box".into(),
                parent: None,
                tag: "div".into(),
                rect: Some([10.0, 10.0, 100.0, 40.0]),
                ..Default::default()
            }],
            ..Default::default()
        });
        let make_overlay = |version: u64, bg: &str| {
            let mut o = DomOverlay {
                version,
                ..Default::default()
            };
            o.hosts.insert(
                "plan-box".into(),
                HostOverride {
                    style: Style {
                        background_color: Some(bg.into()),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
            o
        };
        super::super::test_clear_underlay();
        super::super::test_overlay(Some(make_overlay(10, "#ff0000")));
        let ctx = egui::Context::default();
        let run_once = || {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
                    ..Default::default()
                },
                |ui| {
                    super::super::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
                },
            );
            out.textures_delta.clear();
            with(|s| s.underlay.plan.clone()).expect("cached FlushPlan")
        };
        let p1 = run_once();
        let p2 = run_once();
        assert!(
            Arc::ptr_eq(&p1, &p2),
            "unchanged flush inputs must reuse cached FlushPlan"
        );

        // Adding a native claim must invalidate FlushPlan via claims_gen.
        claim_fill_of("plan-box");
        let p3 = run_once();
        assert!(!Arc::ptr_eq(&p2, &p3), "new claim must rebuild FlushPlan");

        // Swapping overlay version must rebuild FlushPlan.
        super::super::test_overlay(Some(make_overlay(11, "#00ff00")));
        let p4 = run_once();
        assert!(
            !Arc::ptr_eq(&p3, &p4),
            "overlay swap must rebuild FlushPlan"
        );

        super::super::test_overlay(None);
        super::super::test_clear_underlay();
    }

    #[test]
    fn underlay_clip_path_inset_tightens_owned_shape_clip_rect() {
        let host_rect = Rect::from_min_size(pos2(20.0, 30.0), vec2(100.0, 80.0));
        let tree = Arc::new(HostTree {
            nodes: vec![HostNode {
                key: "clip-box".into(),
                parent: None,
                tag: "div".into(),
                rect: Some([20.0, 30.0, 100.0, 80.0]),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut o = DomOverlay {
            version: 77,
            ..Default::default()
        };
        o.hosts.insert(
            "clip-box".into(),
            HostOverride {
                style: Style {
                    clip_path: Some("inset(10px 15px)".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        super::super::test_clear_underlay();
        super::super::test_overlay(Some(o));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                ui.ctx().layer_painter(LayerId::background()).rect_filled(
                    host_rect,
                    0.0,
                    egui::Color32::RED,
                );
                super::super::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
            },
        );
        out.textures_delta.clear();
        super::super::test_overlay(None);
        super::super::test_clear_underlay();
        let expected = Rect::from_min_max(pos2(35.0, 40.0), pos2(105.0, 100.0));
        assert!(
            out.shapes.iter().any(|s| s.clip_rect == expected),
            "expected shape clip_rect tightened to {expected:?}, got {:?}",
            out.shapes.iter().map(|s| s.clip_rect).collect::<Vec<_>>()
        );
    }

    #[test]
    fn underlay_plan_survives_injected_only_overlay_carry_and_clears_on_host_change() {
        let host_rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(80.0, 40.0));
        let tree = Arc::new(HostTree {
            nodes: vec![HostNode {
                key: "plan-box".into(),
                parent: None,
                tag: "div".into(),
                rect: Some([10.0, 10.0, 80.0, 40.0]),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut o = DomOverlay {
            version: 10,
            theme_version: 2,
            root_theme_version: 1,
            ..Default::default()
        };
        o.hosts.insert(
            "plan-box".into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgba(10, 20, 30, 0.5)".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        super::super::test_clear_underlay();
        super::super::test_overlay(Some(o));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                ui.ctx().layer_painter(LayerId::background()).rect_filled(
                    host_rect,
                    0.0,
                    egui::Color32::BLACK,
                );
                super::super::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
            },
        );
        out.textures_delta.clear();

        // Pure injected-only carry (changed == None) preserves cached FlushPlan.
        super::super::with(|s| {
            let plan_before =
                Arc::clone(s.underlay.plan.as_ref().expect("expected cached FlushPlan"));
            s.underlay.carry_overlay(10, 11, None);
            assert!(
                s.underlay
                    .plan
                    .as_ref()
                    .is_some_and(|after| Arc::ptr_eq(&plan_before, after)),
                "injected-only overlay update must preserve FlushPlan"
            );
            // Host change clears cached FlushPlan.
            let changed: HashSet<&str> = ["plan-box"].into_iter().collect();
            s.underlay.carry_overlay(11, 12, Some(&changed));
            assert!(
                s.underlay.plan.is_none(),
                "host override change must clear FlushPlan"
            );
        });
        super::super::test_overlay(None);
        super::super::test_clear_underlay();
    }

    #[test]
    fn underlay_filter_skips_textured_picture_quads_and_flush_paints_under_a_native_theme() {
        let host_rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(120.0, 80.0));
        let tree = Arc::new(HostTree {
            nodes: vec![HostNode {
                key: "pic-host".into(),
                parent: None,
                tag: "div".into(),
                rect: Some([10.0, 10.0, 120.0, 80.0]),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut o = DomOverlay {
            version: 88,
            ..Default::default()
        };
        o.hosts.insert(
            "pic-host".into(),
            HostOverride {
                style: Style {
                    filter: Some("sepia(1) hue-rotate(140deg) saturate(3)".into()),
                    background_color: Some("rgba(10, 250, 40, 0.8)".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        super::super::test_clear_underlay();
        super::super::test_overlay(Some(o.clone()));
        let ctx = egui::Context::default();
        let tex = ctx.load_texture(
            "underlay-pic-test",
            egui::ColorImage::filled([4, 4], egui::Color32::WHITE),
            egui::TextureOptions::NEAREST,
        );
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                let painter = ui.ctx().layer_painter(LayerId::background());
                let mut mesh = egui::Mesh::with_texture(tex.id());
                mesh.add_rect_with_uv(
                    host_rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                painter.add(egui::Shape::mesh(mesh));
                super::super::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
            },
        );
        out.textures_delta.clear();
        fn find_mesh_tint(shape: &egui::Shape, id: egui::TextureId) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Mesh(m) if m.texture_id == id => m.vertices.first().map(|v| v.color),
                egui::Shape::Vec(v) => v.iter().find_map(|s| find_mesh_tint(s, id)),
                _ => None,
            }
        }
        let pic_tint = out
            .shapes
            .iter()
            .find_map(|s| find_mesh_tint(&s.shape, tex.id()));
        assert_eq!(
            pic_tint,
            Some(egui::Color32::WHITE),
            "textured picture quad must never be tinted by active CSS filter: {pic_tint:?}"
        );

        // Under a native theme every rule is a plugin's: a box no native part
        // reads is painted as it is without one.
        let resolved = crate::native_theme::resolve(
            crate::native_theme::presets::by_id("builtin:amoled-midnight").unwrap(),
            true,
            1,
        )
        .unwrap();
        crate::native_theme::set(Some(Arc::new(resolved)));
        let mut out_native = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                super::super::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
            },
        );
        out_native.textures_delta.clear();
        crate::native_theme::clear();
        super::super::test_overlay(None);
        super::super::test_clear_underlay();
        let fill = super::super::test_colour_at(
            &out_native.shapes,
            host_rect.center(),
            egui::Color32::BLACK,
        );
        assert_ne!(
            fill,
            egui::Color32::BLACK,
            "a plugin's box must be painted while a native theme is active"
        );
    }
}
