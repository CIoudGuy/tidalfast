//! DOM bridge: the plugins' `document` mirrors Tidalfast's UI as TIDAL-like
//! markup, and what plugins do to it comes back as a [`DomOverlay`] the UI
//! renders natively.
//!
//! Flow, every frame the UI changes:
//! 1. The UI describes its anchor regions (player bar, volume slider, track
//!    rows, ...) as a flat list of [`HostNode`]s with TIDAL's tags,
//!    `data-test` attributes, classes, text and on-screen rects, and hands
//!    it to [`crate::luna::Luna::sync_dom`] (sent only when it changed).
//! 2. The runtime reconciles those host elements into `document` by
//!    [`HostNode::key`], keeping whatever plugins inserted around them.
//! 3. After plugin code ran, the runtime resolves plugin stylesheets and
//!    inline styles against the virtual DOM and publishes a [`DomOverlay`]:
//!    CSS variables, per-host overrides (hidden, restyled, classes added),
//!    and the elements plugins inserted, attached to the host node they sit
//!    in or next to ([`Injected`]).
//! 4. The UI renders injected elements in "plugin slots" next to the
//!    matching native widget and applies overrides; input on a host widget
//!    or an injected element goes back with [`crate::luna::Luna::dom_event`]
//!    and is dispatched (with bubbling) to the plugins' listeners.
//!
//! Every anchor and selector this supports is listed in
//! `docs/_reference/luna-dom-bridge.md`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Copy-on-write shared value (`Arc<T>`) for large read-mostly collections in
/// [`DomOverlay`].
///
/// Cloning is O(1) (an atomic reference-count bump), equality short-circuits
/// via [`Arc::ptr_eq`] when two snapshots share the same backing allocation,
/// and mutable access clones lazily through [`Arc::make_mut`]. Style-only and
/// injected-only overlay updates therefore share unchanged `hosts`, `vars`,
/// `fonts`, `keyframes`, and `image_overrides` instead of deep-cloning them on
/// every tick.
#[derive(Debug)]
pub struct Shared<T>(Arc<T>);

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(value))
    }

    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }

    pub fn clone_arc(&self) -> Arc<T> {
        Arc::clone(&self.0)
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Default> Default for Shared<T> {
    fn default() -> Self {
        Self(Arc::new(T::default()))
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl<T: Eq> Eq for Shared<T> {}

impl<T> Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T: Clone> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}

impl<T> AsRef<T> for Shared<T> {
    fn as_ref(&self) -> &T {
        &self.0
    }
}

impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T> From<Arc<T>> for Shared<T> {
    fn from(value: Arc<T>) -> Self {
        Self(value)
    }
}

impl<A, T: FromIterator<A>> FromIterator<A> for Shared<T> {
    fn from_iter<I: IntoIterator<Item = A>>(iter: I) -> Self {
        Self::new(T::from_iter(iter))
    }
}

impl<'a, T> IntoIterator for &'a Shared<T>
where
    &'a T: IntoIterator,
{
    type Item = <&'a T as IntoIterator>::Item;
    type IntoIter = <&'a T as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        (&*self.0).into_iter()
    }
}

impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Shared<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self::new)
    }
}

/// A screen rectangle in logical pixels (`x`, `y`, `width`, `height`), as
/// `getBoundingClientRect` reports it.
pub type Rect = [f32; 4];

/// One element of Tidalfast's UI as plugins see it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HostNode {
    /// Stable identity across frames, unique in the tree
    /// (e.g. `player-bar`, `row:<list>:<index>`).
    pub key: String,
    /// The parent's `key`; `None` for children of `#wimp` (the app root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Tag name (`div`, `button`, `span`, `img`, `input`, ...). A name the
    /// UI writes as a literal is borrowed, not allocated: a tree is built
    /// for most frames.
    pub tag: Cow<'static, str>,
    /// Attributes, including `class`, `id`, `data-test`, `aria-*`,
    /// `data-track-id` and the like. Static literals borrow instead of
    /// allocating on every frame tree build.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<(Cow<'static, str>, Cow<'static, str>)>,
    /// Text content of this element itself (children are separate nodes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Where the element is on screen; `None` when not laid out this frame
    /// (scrolled away, page not shown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    /// Form value (`<input>`: the volume slider's value, search text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Scroll state of a scrollable container: `[scrollTop, scrollHeight]`
    /// in logical pixels (`scrollHeight` is the full content height). Lets
    /// plugins find the scroll container and scroll it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll: Option<[f32; 2]>,
    /// The app's own sample of something TIDAL shows only now and then (a
    /// menu, the queue's rows, a heading), kept so that a theme's rules for
    /// it are worked out before one is on screen; with all inside it. TIDAL
    /// has no such element here: it gets its styles like any other, and no
    /// script finds it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stand_in: bool,
}

/// The UI's whole anchor tree for one frame, in document order (a parent
/// before its children).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HostTree {
    pub nodes: Vec<HostNode>,
    /// Window inner size (`window.innerWidth/innerHeight`).
    pub viewport: [f32; 2],
    /// `location.pathname` of the page shown.
    pub path: String,
    /// The app is in its Light theme (`prefers-color-scheme: light`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub light: bool,
    /// The desktop asks for less motion (`prefers-reduced-motion: reduce`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reduced_motion: bool,
    /// The newest overlay version that could move boxes
    /// ([`DomOverlay::may_move_boxes`]) and that these boxes were laid out
    /// with: a plugin measuring after its change waits for it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub laid_out: u64,
    /// Where the plugin elements in [`DomOverlay::measure`] were drawn:
    /// element id and `[x, y, width, height]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub node_rects: Vec<(u64, [f32; 4])>,
    /// The app elements a plugin's `transform` moves, with what they hold,
    /// once all is laid out, and what it does to a box there: key and
    /// `[x, y, scale]`. The boxes above are the ones laid out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<(String, [f32; 3])>,
    /// Which context menu is open: another one is another number, and its
    /// elements are new ones, not the last menu's with what plugins did to
    /// them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub menu: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl HostTree {
    /// This tree as the page script gets it after `last` (the tree it got
    /// before, if any): a node just as it was there (the same parent, tag,
    /// attributes, words and value under its key) goes as its key and box
    /// alone, and dom.js takes the rest from `last`. Every element of the
    /// page came whole in every tree, a tree a frame while a list scrolls,
    /// and reading it was most of a reconcile.
    pub fn wire<'a>(&'a self, last: Option<&HostTree>) -> WireTree<'a> {
        let same_fields = |o: &HostNode, n: &HostNode| {
            o.parent == n.parent
                && o.tag == n.tag
                && o.attrs == n.attrs
                && o.text == n.text
                && o.value == n.value
                && o.stand_in == n.stand_in
        };
        let nodes = if let Some(prev) = last {
            let mut before: Option<std::collections::HashMap<&str, &HostNode>> = None;
            self.nodes
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    let prev_node = match prev.nodes.get(i) {
                        Some(o) if o.key == n.key => Some(o),
                        _ => {
                            let map = before.get_or_insert_with(|| {
                                let mut m =
                                    std::collections::HashMap::with_capacity(prev.nodes.len());
                                for p in &prev.nodes {
                                    m.entry(p.key.as_str()).or_insert(p);
                                }
                                m
                            });
                            map.get(n.key.as_str()).copied()
                        }
                    };
                    match prev_node {
                        Some(o) if same_fields(o, n) => WireNode::Same {
                            key: &n.key,
                            same: 1,
                            rect: n.rect,
                            scroll: n.scroll,
                        },
                        _ => WireNode::Full(n),
                    }
                })
                .collect()
        } else {
            self.nodes.iter().map(WireNode::Full).collect()
        };
        WireTree {
            nodes,
            viewport: self.viewport,
            path: &self.path,
            light: self.light,
            reduced_motion: self.reduced_motion,
            laid_out: self.laid_out,
            node_rects: &self.node_rects,
            moved: &self.moved,
            menu: self.menu,
        }
    }
}

/// A [`HostTree`] as the page script gets it ([`HostTree::wire`]).
#[derive(Serialize)]
pub struct WireTree<'a> {
    nodes: Vec<WireNode<'a>>,
    viewport: [f32; 2],
    path: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    light: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reduced_motion: bool,
    #[serde(skip_serializing_if = "is_zero")]
    laid_out: u64,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    node_rects: &'a [(u64, [f32; 4])],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    moved: &'a [(String, [f32; 3])],
    #[serde(skip_serializing_if = "is_zero")]
    menu: u64,
}

#[derive(Serialize)]
#[serde(untagged)]
enum WireNode<'a> {
    Full(&'a HostNode),
    /// As in the tree before, but for its box.
    Same {
        key: &'a str,
        same: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        rect: Option<Rect>,
        #[serde(skip_serializing_if = "Option::is_none")]
        scroll: Option<[f32; 2]>,
    },
}

/// Resolved CSS for one element: plain CSS values as strings, only the
/// properties the native renderer understands. Unset fields mean "native
/// default".
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Style {
    pub display: Option<String>,
    pub visibility: Option<String>,
    pub color: Option<String>,
    pub background_color: Option<String>,
    /// `url(...)` or a gradient, as written.
    pub background_image: Option<String>,
    pub font_family: Option<String>,
    pub font_size: Option<String>,
    pub font_weight: Option<String>,
    pub font_style: Option<String>,
    pub text_decoration: Option<String>,
    pub padding: Option<String>,
    pub margin: Option<String>,
    /// The longhands themes write beside the shorthands (`margin-top: -60px`,
    /// `padding-top: 45px`): read by the theme layout and the theme cards.
    pub margin_top: Option<String>,
    pub margin_bottom: Option<String>,
    /// Plugin elements' side longhands (miniplayer's `marginLeft: 8px`).
    pub margin_left: Option<String>,
    pub margin_right: Option<String>,
    /// A shelf's `column-gap` (the cotton candy family spaces cards with it).
    pub column_gap: Option<String>,
    /// A grid's `row-gap` (a collection grid's rows, the cotton candy
    /// singles' `1.3em`).
    pub row_gap: Option<String>,
    pub padding_top: Option<String>,
    pub padding_left: Option<String>,
    pub padding_right: Option<String>,
    pub padding_bottom: Option<String>,
    pub border: Option<String>,
    pub border_radius: Option<String>,
    pub opacity: Option<String>,
    pub width: Option<String>,
    pub height: Option<String>,
    pub gap: Option<String>,
    pub flex_direction: Option<String>,
    pub align_items: Option<String>,
    /// `align-self`: where one flex item stands across its line, over its
    /// container's `align-items` (tidal-genres' badges, `flex-start`).
    pub align_self: Option<String>,
    /// `justify-items`: how grid items align horizontally within their cell
    /// (also set by the `place-items` shorthand).
    pub justify_items: Option<String>,
    pub justify_content: Option<String>,
    pub cursor: Option<String>,
    pub transform: Option<String>,
    /// `transform-origin` (`left top`, `30% 0`): the point a `scale` keeps
    /// in place; the box's centre while unset.
    pub transform_origin: Option<String>,
    pub filter: Option<String>,
    /// `backdrop-filter` (`blur(12px)`): frosted glass over what is painted
    /// behind the box.
    pub backdrop_filter: Option<String>,
    /// `mix-blend-mode` (`screen`, `multiply`, `lighten`, `plus-lighter`):
    /// how the element composites over what lies behind it.
    #[serde(default, rename = "mix-blend-mode")]
    pub mix_blend_mode: Option<String>,
    /// `border-image` (`linear-gradient(...) 1`): the picture that paints
    /// the box's border in place of its colour.
    pub border_image: Option<String>,
    /// `mask-image` (or Chromium's `-webkit-mask-image` alias): a
    /// `linear-gradient()` whose alpha fades what the box paints
    /// (`transparent 0%, #fff 10%`: a list fading in at its top edge).
    pub mask_image: Option<String>,
    pub mask_size: Option<String>,
    pub mask_position: Option<String>,
    pub mask_repeat: Option<String>,
    pub mask_composite: Option<String>,
    /// `fixed` elements under `body` float over the window.
    pub position: Option<String>,
    pub top: Option<String>,
    pub right: Option<String>,
    pub bottom: Option<String>,
    pub left: Option<String>,
    pub z_index: Option<String>,
    pub box_shadow: Option<String>,
    pub min_width: Option<String>,
    pub max_width: Option<String>,
    /// `border-box` holds the padding and border inside `width` and
    /// `max-width` (TidalCustomTheme's 400-point details tile).
    pub box_sizing: Option<String>,
    pub min_height: Option<String>,
    pub max_height: Option<String>,
    pub text_align: Option<String>,
    pub line_height: Option<String>,
    pub overflow: Option<String>,
    pub overflow_x: Option<String>,
    /// `auto` or `scroll` makes a box of a definite height scroll what it
    /// holds (DownloadManager's About window body).
    pub overflow_y: Option<String>,
    /// `none` hides a scroll box's bar (it still scrolls).
    pub scrollbar_width: Option<String>,
    /// `scrollbar-color` (`<thumb> <track>` or `auto`), inherited.
    pub scrollbar_color: Option<String>,
    /// `clip-path` (`inset(...)`), clipping painted shapes to an inset box.
    pub clip_path: Option<String>,
    /// The marker list items draw (`disc` unless set; `none` draws none),
    /// inherited from their list.
    pub list_style_type: Option<String>,
    pub outline: Option<String>,
    /// How far out of the border box the outline is drawn (element-hider's
    /// `2px` ring round the element it would hide).
    pub outline_offset: Option<String>,
    /// One colour for every side, or four (top right bottom left) when a
    /// side has its own (`border-top-color`: a spinner's bright arc).
    pub border_color: Option<String>,
    /// Four widths (top right bottom left), only when a side's own width
    /// differs from the others (`border-bottom: 0`: a CSS triangle).
    pub border_width: Option<String>,
    pub letter_spacing: Option<String>,
    pub text_transform: Option<String>,
    /// SVG paint (`fill`), inherited: TIDAL's sprite icons take it
    /// (LuckyLP's 60 % white shuffle).
    pub fill: Option<String>,
    /// SVG stroke properties, inherited: CSS-styled line-icon SVGs
    /// (`stroke: currentColor; stroke-width: 1.8; stroke-linecap: round`).
    pub stroke: Option<String>,
    pub stroke_width: Option<String>,
    pub stroke_linecap: Option<String>,
    pub stroke_linejoin: Option<String>,
    pub white_space: Option<String>,
    pub flex: Option<String>,
    pub flex_grow: Option<String>,
    pub flex_shrink: Option<String>,
    pub flex_basis: Option<String>,
    /// `wrap` lets a flex row's items run onto more lines
    /// (DownloadManager's start menu tiles, two to a line in their column).
    pub flex_wrap: Option<String>,
    pub order: Option<String>,
    pub pointer_events: Option<String>,
    pub background_position: Option<String>,
    pub background_size: Option<String>,
    /// `no-repeat`, `repeat-x`: how a gradient smaller than its box tiles.
    pub background_repeat: Option<String>,
    pub background_attachment: Option<String>,
    pub background_blend_mode: Option<String>,
    /// `text`: the background shows only through the element's words
    /// (`-webkit-background-clip: text` with `color: transparent`, a
    /// gradient wiping across a sung word).
    pub background_clip: Option<String>,
    /// `pixelated` / `crisp-edges` draw images with nearest filtering.
    pub image_rendering: Option<String>,
    pub text_shadow: Option<String>,
    pub text_overflow: Option<String>,
    pub object_fit: Option<String>,
    /// `display: grid` columns (AltPlay's library table): lengths, `fr`
    /// shares, `minmax()`, `repeat()`.
    pub grid_template_columns: Option<String>,
    /// `display: grid` explicit row tracks (`64px 1fr 0px 120px 72px`).
    pub grid_template_rows: Option<String>,
    pub grid_column: Option<String>,
    pub grid_row: Option<String>,
    /// Running CSS animations, normalised by the runtime: per animation
    /// `name duration_s delay_s count direction timing state fill`, comma
    /// separated (`count` is `infinite` or a number, `fill` is `none`,
    /// `forwards`, `backwards` or `both`). Frames are in
    /// [`DomOverlay::keyframes`].
    pub animation: Option<String>,
    /// CSS transitions, normalised by the runtime: per transition `property
    /// duration_s delay_s timing`, comma separated (`all 0.6 0 ease`). A
    /// timing function is one word: no spaces around commas, other spaces as
    /// `_` (`linear(0,0.25_75%,1)`).
    pub transition: Option<String>,
    /// The custom properties a `@keyframes` frame sets (`--rotate: 360deg`),
    /// name to value, only in the frames of [`DomOverlay::keyframes`]: an
    /// animation moves them over time (the cotton candy family's turning
    /// gradients). A keyframe's own `animation-timing-function` is kept
    /// here too, under that name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<BTreeMap<String, String>>,
    /// `-webkit-app-region` (`drag` or `no-drag`): in a frameless plugin
    /// window, where pressing moves the window, as in Electron.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_region: Option<String>,
    /// The words a theme's `::before` / `::after` on an anchor draws
    /// (`content: "Tabs"`, box labels), or `Some("")` when CSS explicitly
    /// declares empty `content: ""` to create a decorative pseudo-element box.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// An image URL declared by `content: url(...)` on a `::before` / `::after`
    /// pseudo-element (e.g. `data:image/svg+xml,...`), kept separate from text
    /// [`Style::content`] so raw URLs never render as literal strings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_image: Option<String>,
}

impl Style {
    pub fn is_empty(&self) -> bool {
        *self == Style::default()
    }

    /// Whether CSS explicitly declared a non-`none`/`normal` `content` value
    /// (`""`, text words, or `url(...)`) on this pseudo-element.
    pub fn has_content(&self) -> bool {
        self.content.is_some() || self.content_image.is_some()
    }

    /// `display: none` or `visibility: hidden`.
    pub fn hidden(&self) -> bool {
        self.display.as_deref().is_some_and(|d| d.trim() == "none")
            || self
                .visibility
                .as_deref()
                .is_some_and(|v| matches!(v.trim(), "hidden" | "collapse"))
    }
}

/// An element a plugin created, as the native renderer draws it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VNode {
    /// Runtime id for [`DomTarget::Node`] events.
    pub id: u64,
    /// Lower-case tag; `#text` for a text node (`text` holds it).
    pub tag: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Inline style merged with matching plugin CSS rules.
    #[serde(default, skip_serializing_if = "Style::is_empty")]
    pub style: Style,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<VNode>,
    /// Event types with listeners on this node or an ancestor up to the
    /// host anchor (`click`, `wheel`, `mouseenter`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listens: Vec<String>,
    /// `<svg>` markup serialised (rendered with resvg), or `<img src>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markup: Option<String>,
    /// `<input>`/`<textarea>`/`<select>` value; `checked` for checkboxes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The last of the user's edits a text field heard of, by the number its
    /// `input` event came with: [`VNode::value`] is what became of that one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub heard: u64,
    /// An `<img>`'s natural size once it loaded, for an image CSS gives no
    /// size (qr-share's QR code).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub natural: Option<[f32; 2]>,
    /// Only in the first overlay that shows the element, and only when it
    /// has a `transition`: the style it had at its first style pass, when a
    /// change since then is already in [`VNode::style`] (a canvas inserted
    /// at `opacity: 0` and given `.visible` a frame later). Its transitions
    /// start from here. The moving properties are all copied, so a missing
    /// one was unset.
    ///
    /// This style and the next two are boxed: hardly any element has them,
    /// and every change a plugin makes copies all elements.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Box<Style>>,
    /// A range input's track as its `::-webkit-slider-runnable-track` rules
    /// style it (HorizontalVolumeSlider's 4-pixel bar).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Box<Style>>,
    /// A range input's thumb as its `::-webkit-slider-thumb` rules style it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<Box<Style>>,
    /// The page's focused element (`document.activeElement`): a field a
    /// script focused takes the keyboard.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub focused: bool,
    /// Bumped when an active animation stopped across a forced reflow before
    /// being restored in the same JS task, so the UI restarts it from t=0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub anim_gen: u64,
    /// Open popover (`:popover-open`) or modal `<dialog>` (`:modal`): promoted
    /// to the top layer above all `z-index` values and ancestor clips.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub top_layer: bool,
}

/// Where an injected element sits relative to its host anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    /// Sibling before the host element.
    Before,
    /// First child(ren) of the host element.
    Prepend,
    /// Last child(ren) of the host element.
    Append,
    /// Sibling after the host element.
    After,
}

/// Plugin elements attached at one host anchor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Injected {
    /// The host node's [`HostNode::key`]; `""` for elements plugins put
    /// straight into `body` (usually `position: fixed` overlays), always
    /// with [`Position::Append`] or [`Position::Prepend`].
    pub anchor: String,
    pub position: Position,
    pub nodes: Vec<VNode>,
}

/// What plugins changed on one host element.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct HostOverride {
    /// Plugin CSS rules + inline style set on the host element.
    #[serde(skip_serializing_if = "Style::is_empty")]
    pub style: Style,
    /// Classes plugins added (TIDAL's own are not repeated).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    /// TIDAL's own classes plugins took away (AltPlay moves the sidebar's
    /// `_selected_` to its own link).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    /// Attributes plugins set or changed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<(String, String)>,
    /// Text a plugin wrote over the host element's own (`textContent =`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Event types plugins listen for on this element (directly or through
    /// an ancestor), so the UI knows which input to forward.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub listens: Vec<String>,
    /// The element's `::before` box as themes style it (TIDAL paints header
    /// art, glass and tints in these).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Style>,
    /// The element's `::after` box.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Style>,
    /// The element's `::selection` colours (copy-lyrics' `#48003c`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<Style>,
    /// The element's text can be selected: a plugin's `user-select` (the
    /// nearest one up the tree that is not `auto`) is not `none`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub selectable: bool,
    /// TIDAL's own grey glass on its play queue panel
    /// (`._container_b3e8f28 { background: linear-gradient(...) }`) is
    /// still in place: a theme's `background-color` lies under it, its
    /// `background` shorthand or `background-image` takes it away.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub glass: bool,
    /// A `click` listener runs before TIDAL's root hears a click on the
    /// element bubble (a capture listener up the tree, or any listener
    /// between the element and the root), so a plugin may cancel what
    /// TIDAL does with it: a left click there waits for the plugins.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cancels_click: bool,
    /// Bumped when an active animation stopped across a forced reflow before
    /// being restored in the same JS task.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub anim_gen: u64,
}

impl HostOverride {
    pub fn hidden(&self) -> bool {
        self.style.hidden()
    }

    /// Whether this override affects rendering (styles, pseudo-elements,
    /// text/attrs/classes, or glass), as opposed to a listeners-only entry.
    pub fn has_visual_override(&self) -> bool {
        !self.style.is_empty()
            || self.before.is_some()
            || self.after.is_some()
            || self.selection.is_some()
            || self.text.is_some()
            || !self.classes.is_empty()
            || !self.removed.is_empty()
            || !self.attrs.is_empty()
            || self.glass
    }
}

/// A web font a plugin declared (`@font-face` or `FontFace`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FontSource {
    pub family: String,
    /// `url(...)`/data URL as written, or a local file the plugin read.
    pub src: String,
    /// The face's `font-weight` as written (`700`, `400 900`, `bold`); none
    /// when it did not say, which is the regular weight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<String>,
}

/// A scroll a plugin asked of one of its own elements.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeScroll {
    /// The element: a scroll box for `top`, any element for `block`.
    pub id: u64,
    /// The scroll box's new `scrollTop`.
    pub top: Option<f32>,
    /// `scrollIntoView`: where the element goes in the scroll boxes round
    /// it (`start`, `center`, `end`, `nearest`).
    pub block: Option<String>,
    /// `behavior: "smooth"`.
    pub smooth: bool,
    /// Grows with each request, so the same one can be asked again.
    pub seq: u64,
}

/// Global scrollbar styling resolved from the main scroll container / root
/// (`scrollbar-width`, `scrollbar-color`, and `::-webkit-scrollbar` / `-track`
/// / `-thumb` / `-thumb:hover`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrollbarOverlay {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar: Option<Style>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<Style>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb: Option<Style>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb_hover: Option<Style>,
}

/// Everything plugins changed, for the UI to render. Rebuilt by the runtime
/// after plugin code runs; [`DomOverlay::version`] changes with it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DomOverlay {
    pub version: u64,
    /// Changes only when what a theme's look is made of changes: the
    /// anchors' overrides ([`DomOverlay::hosts`]), the variables, the page's
    /// style and the keyframes. A plugin's own elements changing (a counter,
    /// a sprite, lyrics) leave it as it was, so the looks the UI resolved
    /// from the theme stay (see [`DomOverlay::same_theme`]).
    #[serde(skip_serializing_if = "is_zero")]
    pub theme_version: u64,
    /// Changes only when root theme globals change (`vars`, `page`,
    /// `wimp_fill`, `keyframes`, the sheets behind the page). When only
    /// `hosts` entries enter, leave, or
    /// change (e.g. virtualized track rows scrolling), the UI can keep
    /// cached looks for unchanged hosts instead of rebuilding every cache.
    #[serde(skip)]
    pub root_theme_version: u64,
    /// CSS custom properties set on `:root`, `html`, `body` or `#wimp`
    /// (`--wave-color-solid-accent-fill` -> `#ff0000`).
    pub vars: Shared<BTreeMap<String, String>>,
    /// Style of the page itself (`html`, `body`, `#wimp`, main container):
    /// background, text colour, font family.
    pub page: Style,
    /// `#wimp`'s own `background-color`. It is part of [`DomOverlay::page`]
    /// too, but unlike `html`'s and `body`'s it paints over elements behind
    /// the page (negative `z-index`), as every box inside `#wimp` does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wimp_fill: Option<String>,
    /// Global scrollbar look (`scrollbar-width`, `scrollbar-color`,
    /// `::-webkit-scrollbar*`) for native scroll containers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrollbar: Option<ScrollbarOverlay>,
    /// Overrides per host key. The `""` entry only carries `listens`: event
    /// types with listeners on `window`, `document`, `html` or `body`
    /// (forward window `keydown`/`keyup` to `DomTarget::Host("")` when listed).
    /// Each host's own `listens` already includes everything up the tree,
    /// window included.
    pub hosts: Shared<BTreeMap<String, HostOverride>>,
    pub injected: Vec<Injected>,
    pub fonts: Shared<Vec<FontSource>>,
    /// Host key a plugin called `scrollIntoView` on, with a sequence number
    /// so the same row can be asked twice.
    pub scroll_to: Option<(String, u64)>,
    /// A scroll position a plugin set on a host container (`scrollTo`,
    /// `scrollTop =`): container key, new `scrollTop`, and the same sequence
    /// counter as [`DomOverlay::scroll_to`] (which, when set by the same
    /// call, names the row nearest the middle of the new view).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_top: Option<(String, f32, u64)>,
    /// Scrolls plugins asked of their own elements (`scrollTop =`,
    /// `scrollTo`, `scrollBy` on a scroll box, `scrollIntoView` on what it
    /// holds): the newest per element, ordered by element id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub node_scrolls: Vec<NodeScroll>,
    /// The native widgets plugins clicked with `element.click()` (the "..."
    /// button of a row, the lyrics sync button), oldest first: host key and
    /// a sequence number, so the same widget can be clicked twice and two
    /// clicks in one turn both arrive (OneClickLyrics clicks the player bar,
    /// then the Lyrics toggle). The last few only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clicks: Vec<(String, u64)>,
    /// The raw stylesheets plugins added, for diagnostics.
    pub css_bytes: usize,
    /// `@keyframes` used by styled elements: name -> `(offset 0..1, style)`
    /// in offset order; the UI interpolates them ([`Style::animation`]).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub keyframes: Shared<BTreeMap<String, Vec<(f32, Style)>>>,
    /// Some plugin rule uses `:hover`, or a listener waits for the pointer
    /// to cross into or out of an element (`mouseover`, `mouseenter`, ...):
    /// the UI reports the element under the pointer (`hover` events).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hover: bool,
    /// Some rule uses `:active`, or TIDAL's rules for a press weigh against a
    /// theme's: the UI reports the primary button's press on an element and
    /// its release (`active` events).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
    /// A plugin's `keydown` listener hears a key before the app acts on it
    /// (one capturing on the window, the document, `html` or `body`, or any
    /// on `html` or `body`) and may stop it there, as AltPlay takes Space
    /// while it plays: the UI asks the plugins about a key before acting on
    /// it, and drops one they stopped.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keys_first: bool,
    /// Plugin elements whose own box a script read (`getBoundingClientRect`
    /// and the like on an element inside another one): the UI reports where
    /// it drew them ([`HostTree::node_rects`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub measure: Vec<u64>,
    /// Active `ImageOverrides` replacements: lowercase TIDAL image UUID -> URL.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub image_overrides: Shared<BTreeMap<String, String>>,
}

impl Style {
    /// Whether the two styles leave a box in the same place: only colours,
    /// opacity, shadows, filters and the like differ (a theme's hover
    /// colour, radiant-lyrics' player bar tint), which move no box.
    pub fn same_layout(&self, other: &Style) -> bool {
        macro_rules! same {
            ($($field:ident),* $(,)?) => { true $(&& self.$field == other.$field)* };
        }
        same!(
            display,
            font_family,
            font_size,
            font_weight,
            font_style,
            padding,
            margin,
            margin_top,
            margin_bottom,
            margin_left,
            margin_right,
            column_gap,
            row_gap,
            padding_top,
            padding_left,
            padding_right,
            padding_bottom,
            border,
            border_width,
            width,
            height,
            min_width,
            max_width,
            box_sizing,
            min_height,
            max_height,
            gap,
            flex_direction,
            align_items,
            align_self,
            justify_content,
            position,
            top,
            right,
            bottom,
            left,
            line_height,
            overflow,
            overflow_x,
            overflow_y,
            list_style_type,
            letter_spacing,
            text_transform,
            white_space,
            flex,
            flex_grow,
            flex_shrink,
            flex_basis,
            flex_wrap,
            order,
            grid_template_columns,
            grid_template_rows,
            grid_column,
            grid_row,
        ) && (self.transform == other.transform || self.moves() == other.moves())
    }

    /// The functions of `transform` that move or scale the box. One that only
    /// turns (a cover leaning under the pointer, `rotateX()`) leaves it.
    fn moves(&self) -> Vec<&str> {
        let transform = self.transform.as_deref().unwrap_or_default();
        let (mut out, mut from, mut depth) = (Vec::new(), 0, 0);
        for (i, c) in transform.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => continue,
            }
            if c == ')' && depth == 0 {
                let f = transform[from..=i].trim();
                let turns = ["rotate", "perspective", "skew"];
                if !turns.iter().any(|name| f.starts_with(name)) {
                    out.push(f);
                }
                from = i + 1;
            }
        }
        out
    }
}

impl DomOverlay {
    /// Whether `new` keeps the same root theme globals (variables, page style,
    /// `#wimp` fill, keyframes and sheets behind the page), even if individual
    /// `hosts` entries changed.
    pub fn same_root_theme(&self, new: &DomOverlay) -> bool {
        self.vars == new.vars
            && self.page == new.page
            && self.wimp_fill == new.wimp_fill
            && self.scrollbar == new.scrollbar
            && self.keyframes == new.keyframes
            && self.same_sheets(new)
    }

    /// Whether `new` gives the app's elements the same look as this overlay:
    /// the same anchor overrides, variables, page style and keyframes (a
    /// plugin's own elements may differ).
    pub fn same_theme(&self, new: &DomOverlay) -> bool {
        self.same_root_theme(new) && self.hosts == new.hosts
    }

    /// Whether `new` can lay the app's elements out differently from this
    /// overlay: an anchor's layout ([`Style::same_layout`]) or text changed,
    /// or plugin elements came
    /// or went. Restyling a plugin element (oneko's sprite, a spinning
    /// cover) or changing its words (total-play-time's count, each second)
    /// moves no anchor. A plugin that changed a box may be about to measure
    /// it, so such an overlay is drawn, and its boxes sent back, without
    /// waiting.
    pub fn may_move_boxes(&self, new: &DomOverlay) -> bool {
        let hosts = !Shared::ptr_eq(&self.hosts, &new.hosts)
            && (self.hosts.len() != new.hosts.len()
                || self.hosts.iter().zip(&new.hosts).any(|((ka, a), (kb, b))| {
                    ka != kb
                        || !a.style.same_layout(&b.style)
                        || a.text != b.text
                        || a.before != b.before
                        || a.after != b.after
                }));
        hosts || self.may_move_non_host_boxes(new)
    }

    /// Equivalent to [`Self::may_move_boxes`], reusing a precomputed list of
    /// host keys added, removed, or changed between `self` and `new` to avoid
    /// scanning unchanged host entries a second time.
    pub fn may_move_boxes_with_diff(&self, new: &DomOverlay, changed_hosts: &[&str]) -> bool {
        let hosts = changed_hosts
            .iter()
            .any(|&k| match (self.hosts.get(k), new.hosts.get(k)) {
                (Some(a), Some(b)) => {
                    !a.style.same_layout(&b.style)
                        || a.text != b.text
                        || a.before != b.before
                        || a.after != b.after
                }
                _ => true,
            });
        hosts || self.may_move_non_host_boxes(new)
    }

    fn may_move_non_host_boxes(&self, new: &DomOverlay) -> bool {
        // Elements only: a text node replaced (`textContent = ...` each
        // second) is a change of words.
        fn same_shape(a: &[VNode], b: &[VNode]) -> bool {
            let mut a = a.iter().filter(|n| n.tag != "#text");
            let mut b = b.iter().filter(|n| n.tag != "#text");
            loop {
                match (a.next(), b.next()) {
                    (None, None) => return true,
                    (Some(x), Some(y))
                        if x.id == y.id
                            && x.tag == y.tag
                            && same_shape(&x.children, &y.children) => {}
                    _ => return false,
                }
            }
        }
        // A script waits for the boxes of elements it newly reads. Both
        // lists are sorted (`dom.js`), and can hold every plugin element.
        let measured = new
            .measure
            .iter()
            .any(|id| self.measure.binary_search(id).is_err());
        measured
            || self.injected.len() != new.injected.len()
            || self.injected.iter().zip(&new.injected).any(|(a, b)| {
                a.anchor != b.anchor || a.position != b.position || !same_shape(&a.nodes, &b.nodes)
            })
    }

    pub fn host(&self, key: &str) -> Option<&HostOverride> {
        self.hosts.get(key)
    }

    /// Whether the overlay carries any plugin- or theme-authored content
    /// (ignoring built-in TIDAL `:root` layout variables when no stylesheets,
    /// host overrides, injected nodes, or hooks exist).
    pub fn has_plugin_content(&self) -> bool {
        let Self {
            version: _,
            theme_version: _,
            root_theme_version: _,
            vars: _,
            page,
            wimp_fill,
            scrollbar,
            hosts,
            injected,
            fonts,
            scroll_to,
            scroll_top,
            node_scrolls,
            clicks,
            css_bytes,
            keyframes,
            hover,
            active,
            keys_first,
            measure,
            image_overrides,
        } = self;
        *css_bytes > 0
            || !hosts.is_empty()
            || !injected.is_empty()
            || !page.is_empty()
            || !fonts.is_empty()
            || !keyframes.is_empty()
            || wimp_fill.is_some()
            || scrollbar.is_some()
            || !image_overrides.is_empty()
            || *hover
            || *active
            || *keys_first
            || scroll_to.is_some()
            || scroll_top.is_some()
            || !node_scrolls.is_empty()
            || !clicks.is_empty()
            || !measure.is_empty()
    }

    /// Whether the overlay carries no overrides, injected nodes, CSS variables,
    /// page styling, fonts, animations, measurements, stylesheets, or event hooks.
    pub fn is_empty(&self) -> bool {
        !self.has_plugin_content() && self.vars.is_empty()
    }

    pub fn hidden(&self, key: &str) -> bool {
        self.hosts.get(key).is_some_and(HostOverride::hidden)
    }

    /// Injected elements at `key` in `position`.
    pub fn at<'a>(&'a self, key: &'a str, position: Position) -> impl Iterator<Item = &'a VNode> {
        self.injected
            .iter()
            .filter(move |i| i.anchor == key && i.position == position)
            .flat_map(|i| i.nodes.iter())
    }

    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }
}

/// What a forwarded input event is aimed at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", content = "id")]
pub enum DomTarget {
    /// A host element by key (`document` when empty).
    Host(String),
    /// A plugin-created element by [`VNode::id`].
    Node(u64),
}

/// A user input event for the plugins' listeners. `data` carries the DOM
/// event fields (`deltaY`, `shiftKey`, `key`, `clientX`, `value`, ...).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DomEvent {
    pub target: DomTarget,
    /// DOM event type: `click`, `dblclick`, `contextmenu`, `wheel`,
    /// `mouseenter`, `mouseleave`, `mouseover`, `mouseout`, `mousemove`,
    /// `keydown`, `keyup`, `input`, `change`, `focus`, `blur`, `scroll`,
    /// `resize`, `fullscreenchange`; `hover` only moves the `:hover` state to
    /// the target (`Host("")` clears it).
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_deserializes_mix_blend_mode_kebab_case() {
        let style: Style = serde_json::from_str(r#"{"mix-blend-mode":"screen"}"#).unwrap();
        assert_eq!(style.mix_blend_mode.as_deref(), Some("screen"));
        assert!(!style.is_empty());
        let json = serde_json::to_string(&style).unwrap();
        assert!(json.contains(r#""mix-blend-mode":"screen""#), "{json}");
        let empty: Style = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.mix_blend_mode, None);
        assert!(empty.is_empty());
    }

    #[test]
    fn dom_overlay_cow_shares_unchanged_collections_and_detaches_on_write() {
        let mut first = DomOverlay::default();
        first.vars.insert("--accent".into(), "#3d6fd9".into());
        first.hosts.insert(
            "main".into(),
            HostOverride {
                style: Style {
                    background_color: Some("#111".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        first.fonts.push(FontSource {
            family: "TestFont".into(),
            src: "url(https://example.invalid/font.woff2)".into(),
            weight: None,
        });
        first
            .keyframes
            .insert("pulse".into(), vec![(0.0, Style::default())]);
        first.image_overrides.insert(
            "11111111-2222-3333-4444-555555555555".into(),
            "https://example.invalid/a.jpg".into(),
        );

        let mut cloned = first.clone();
        assert!(Shared::ptr_eq(&first.hosts, &cloned.hosts));
        assert!(Shared::ptr_eq(&first.vars, &cloned.vars));
        assert!(Shared::ptr_eq(&first.fonts, &cloned.fonts));
        assert!(Shared::ptr_eq(&first.keyframes, &cloned.keyframes));
        assert!(Shared::ptr_eq(
            &first.image_overrides,
            &cloned.image_overrides
        ));
        assert!(!first.may_move_boxes(&cloned));

        // Mutating only `hosts` must detach `hosts` via CoW without touching
        // `first` or cloning the other collections.
        cloned.hosts.insert(
            "sidebar".into(),
            HostOverride {
                style: Style {
                    width: Some("260px".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        assert!(!Shared::ptr_eq(&first.hosts, &cloned.hosts));
        assert_eq!(first.hosts.len(), 1);
        assert_eq!(cloned.hosts.len(), 2);
        assert!(Shared::ptr_eq(&first.vars, &cloned.vars));
        assert!(Shared::ptr_eq(&first.fonts, &cloned.fonts));
        assert!(Shared::ptr_eq(&first.keyframes, &cloned.keyframes));
        assert!(Shared::ptr_eq(
            &first.image_overrides,
            &cloned.image_overrides
        ));
        assert!(first.may_move_boxes(&cloned));

        // Wire format matches plain maps/vecs, including `skip_serializing_if`.
        let empty_json = serde_json::to_string(&DomOverlay::default()).unwrap();
        assert!(!empty_json.contains("keyframes"), "{empty_json}");
        assert!(!empty_json.contains("image_overrides"), "{empty_json}");
        let roundtrip: DomOverlay =
            serde_json::from_str(&serde_json::to_string(&first).unwrap()).unwrap();
        assert_eq!(roundtrip, first);
    }

    #[test]
    fn style_and_vnode_parity_fields_roundtrip() {
        let style: Style = serde_json::from_str(
            r#"{
                "flex-grow": "2",
                "flex-shrink": "0",
                "flex-basis": "160px",
                "overflow-x": "auto",
                "grid-column": "1 / -1",
                "grid-row": "span 2",
                "background-blend-mode": "multiply",
                "background-attachment": "fixed",
                "mask-size": "cover",
                "mask-position": "center",
                "mask-repeat": "no-repeat",
                "mask-composite": "intersect"
            }"#,
        )
        .expect("deserialize extended Style");
        assert_eq!(style.flex_grow.as_deref(), Some("2"));
        assert_eq!(style.flex_shrink.as_deref(), Some("0"));
        assert_eq!(style.flex_basis.as_deref(), Some("160px"));
        assert_eq!(style.overflow_x.as_deref(), Some("auto"));
        assert_eq!(style.grid_column.as_deref(), Some("1 / -1"));
        assert_eq!(style.grid_row.as_deref(), Some("span 2"));
        assert_eq!(style.background_blend_mode.as_deref(), Some("multiply"));
        assert_eq!(style.background_attachment.as_deref(), Some("fixed"));
        assert_eq!(style.mask_size.as_deref(), Some("cover"));
        assert_eq!(style.mask_position.as_deref(), Some("center"));
        assert_eq!(style.mask_repeat.as_deref(), Some("no-repeat"));
        assert_eq!(style.mask_composite.as_deref(), Some("intersect"));
        assert!(!style.same_layout(&Style::default()));
        let turned = |transform: &str| Style {
            transform: Some(transform.into()),
            ..Style::default()
        };
        let lean = turned("perspective(1000px) rotateX(2deg)");
        assert!(lean.same_layout(&turned("perspective(1000px) rotateX(-3deg)")));
        assert!(!lean.same_layout(&turned("translateY(calc(1px + 9px)) rotateX(2deg)")));

        let plain: VNode = serde_json::from_str(r#"{"id":1,"tag":"div"}"#).unwrap();
        assert!(!plain.top_layer);
        let modal: VNode =
            serde_json::from_str(r#"{"id":2,"tag":"dialog","top_layer":true}"#).unwrap();
        assert!(modal.top_layer);
        let json = serde_json::to_string(&modal).unwrap();
        assert!(json.contains("\"top_layer\":true"), "{json}");
    }
}
