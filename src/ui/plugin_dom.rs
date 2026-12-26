//! The UI half of the Luna DOM bridge ([`crate::luna::dom`]).
//!
//! Each frame, views note what plugins can see at their anchors (rects,
//! titles, ids) with the cheap calls here; at the frame's end the notes
//! become the TIDAL-shaped [`HostTree`] ([`crate::luna::dom_anchors`]) and
//! go to the runtime when they changed. Structure or text changes go at
//! once; rect-only changes (scrolling, animations) at most ten times a
//! second, except while boxes settle after plugins changed something:
//! then each frame's boxes go, as a browser lays out every frame. The
//! runtime's [`DomOverlay`] comes back the other way: hidden
//! anchors, restyled hosts, text overrides, theme variables, fonts, and
//! plugin elements for [`super::plugin_slots`].
//!
//! The state is per UI thread, so views reach it without plumbing. While
//! Luna is off every call here is one thread-local bool check and returns.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use egui::{Color32, Rect};
use serde_json::json;

use crate::luna::Luna;
use crate::luna::dom::{DomEvent, DomOverlay, DomTarget, HostOverride, HostTree, Position, Style};
use crate::luna::dom_anchors::{self, Frame, PlayerPart, TrackRow};
use crate::model::Page;
use crate::theme::Palette;

use super::plugin_slots::css;

#[path = "anchor_look.rs"]
mod anchor_look;
pub use anchor_look::{
    AnchorLook, MENU_BOX_MARK, SUBMENU_BOX_MARK, anchor_look, box_transform, card_inset,
    card_surface_fill, context_menu_line, look_text, mark_opacity, menu_box_looks,
    menu_see_through, paint_anchor_box, paint_box_in, paint_card, paint_card_into, paint_look,
    paint_look_with_fill, paint_part, paint_sides, paint_sides_styled, paint_words_box,
    paints_beyond_fill, part_card, positioned_box_in, scale_shapes, scaled, shapes_mark,
    submenu_box_look,
};
#[path = "css_blend.rs"]
mod css_blend;
#[path = "css_clip.rs"]
mod css_clip;
#[path = "css_mask.rs"]
mod css_mask;
#[cfg(any(test, feature = "demo"))]
#[path = "look_dump.rs"]
mod look_dump;
#[path = "native_focus.rs"]
mod native_focus;
#[path = "underlay.rs"]
mod underlay;
#[cfg(any(test, feature = "demo"))]
pub use look_dump::{dump_looks, looks_report, paint_runs, write_looks};
pub use native_focus::{note_focus_widget, sync_native_focus};

/// A menu frame was marked for the theme's box this frame
/// ([`MENU_BOX_MARK`]): the menu's own colour, laid under that box.
/// Whether the next settings dropdown (`select._select_ef84104` /
/// `div._container_9a0abb9`) to be drawn in the open settings row has a
/// theme background painted by `underlay`: if so, `tidal_combo_style`
/// leaves the native button fill transparent so `underlay`'s box shows
/// behind the dropdown's words and chevron.
pub fn next_settings_select_painted() -> Option<Color32> {
    if !on() {
        return None;
    }
    let (ctrl, sel) = with(|s| {
        let settings = s.frame.settings()?;
        if !settings.open_row {
            return None;
        }
        let sec_idx = settings.sections.len().checked_sub(1)?;
        let sec = &settings.sections[sec_idx];
        let row_idx = sec.rows.len().checked_sub(1)?;
        let row = &sec.rows[row_idx];
        let ctrl_idx = row.controls.len();
        let row_key = dom_anchors::keys::settings_row_key(sec_idx, row_idx);
        let ctrl = format!("{row_key}:control:{ctrl_idx}");
        let sel = format!("{ctrl}:select");
        Some((ctrl, sel))
    })?;
    anchor_look(&sel)
        .and_then(|l| l.fill)
        .filter(|c| c.a() > 0)
        .or_else(|| {
            anchor_look(&ctrl)
                .and_then(|l| l.fill)
                .filter(|c| c.a() > 0)
        })
}

/// Anchor key of the settings card currently being built (`settings:section:N:card`),
/// or `None` while Luna is off or outside a settings section.
pub fn current_settings_card_key() -> Option<String> {
    if !on() {
        return None;
    }
    with(|s| {
        let settings = s.frame.settings()?;
        let sec_idx = settings.sections.len().checked_sub(1)?;
        Some(format!(
            "{}:card",
            dom_anchors::keys::settings_section(sec_idx)
        ))
    })
}

/// Anchor key of the settings row currently open (`settings:row:N:M`),
/// or `None` while Luna is off or no settings row is open.
pub fn current_settings_row_key() -> Option<String> {
    if !on() {
        return None;
    }
    with(|s| {
        let settings = s.frame.settings()?;
        if !settings.open_row {
            return None;
        }
        let sec_idx = settings.sections.len().checked_sub(1)?;
        let row_idx = settings.sections[sec_idx].rows.len().checked_sub(1)?;
        Some(dom_anchors::keys::settings_row_key(sec_idx, row_idx))
    })
}

/// Anchor key of the next switch control in the open settings row
/// (`settings:row:N:M:control:K`), or `None` while Luna is off or outside a row.
pub fn current_settings_switch_key() -> Option<String> {
    if !on() {
        return None;
    }
    with(|s| {
        let settings = s.frame.settings()?;
        if !settings.open_row {
            return None;
        }
        let sec_idx = settings.sections.len().checked_sub(1)?;
        let sec = &settings.sections[sec_idx];
        let row_idx = sec.rows.len().checked_sub(1)?;
        let ctrl_idx = sec.rows[row_idx].controls.len();
        Some(format!(
            "{}:control:{ctrl_idx}",
            dom_anchors::keys::settings_row_key(sec_idx, row_idx)
        ))
    })
}

pub fn note_menu_fill(fill: Color32) {
    if on() {
        with(|s| s.menu_fill = Some(fill));
    }
}

/// Rect-only changes go out at most this often, unless boxes are settling.
const RECT_THROTTLE: Duration = Duration::from_millis(100);
/// How long after an overlay that can move boxes they count as settling:
/// rect-only changes then go out every frame, so a plugin that changed a
/// style and measures reads the new box by the next frame (radiant-lyrics
/// hangs its menu under its widened Lyrics tab).
const SETTLE: Duration = Duration::from_millis(100);
/// The now-playing cover's lean goes out at most this often: as often as
/// pointer moves reach plugins (`pointer_events`). Each tree sent costs the
/// runtime a reconcile; the lean changed on every pass while the pointer
/// moved over the view, up to the display's rate.
const TILT_THROTTLE: Duration = Duration::from_millis(33);
/// Active list/page scrolling adds and removes virtualized rows every frame or
/// two while route, shell, and viewport stay unchanged. Syncing the full host
/// tree (and passive stationary-cursor hover updates) at 30 Hz matches
/// `dom.js`'s flush cadence and keeps Luna CPU low while the settled frame
/// always syncs promptly.
const SCROLL_SYNC_THROTTLE: Duration = Duration::from_millis(33);

/// Hover state kept from frame to frame for enter/leave events.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum HoverKey {
    Node(u64),
    Host(String),
}

/// Deepest plugin element under the pointer this frame, with listener flags
/// for pointer/mouse move and press forwarding.
#[derive(Clone, Copy, Debug)]
struct PointerHit {
    id: u64,
    rect: Rect,
    moves: bool,
    pointer_press: bool,
    mouse_press: bool,
}

/// Active pointer/mouse press tracked across drags so releases outside the
/// original element and `pointercancel` on window focus loss still fire.
#[derive(Clone, Debug)]
struct ActivePress {
    button: u8,
    target: DomTarget,
    target_ptr: bool,
    target_mouse: bool,
    want_ptr: bool,
    want_mouse: bool,
}

type LoadedFonts = Vec<(String, [Arc<egui::FontData>; 4])>;
/// What the fonts thread hands back: the faces, the page's family, and
/// which loaded family each element `font-family` value draws in.
type FontsDone = (LoadedFonts, Option<String>, HashMap<String, String>);

#[derive(Default)]
struct State {
    frame: Frame,
    /// The table the row being drawn went into: its list id, its index,
    /// the table's own name (`tracks#2` for a page's second table of songs
    /// given one by one).
    row_table: Option<(String, usize, String)>,
    /// The navigation rows drawn this frame (`data-test`, box), `None` for
    /// one a plugin keeps out of the page.
    nav_rows: Vec<(String, Option<Rect>)>,
    last_frame: Option<Frame>,
    /// The tree last sent, shared with the runtime that reconciles it.
    sent: Option<Arc<HostTree>>,
    /// How high each of [`State::sent`]'s elements is painted
    /// ([`stack_levels`]), by index.
    sent_levels: Vec<u8>,
    sent_at: Option<Instant>,
    /// Boxes settle until then: rect-only changes go every frame.
    settle_until: Option<Instant>,
    /// The new overlay can move anchors' boxes
    /// ([`DomOverlay::may_move_boxes`]): the frame after it is drawn too,
    /// and its tree goes out saying it was laid out with that overlay
    /// ([`HostTree::laid_out`]), moved or not, for a plugin waiting to
    /// measure.
    boxes_moved: bool,
    /// The overlay version the next frame's tree says it was laid out with.
    ack_due: Option<u64>,
    /// The newest such version a tree said so for.
    laid_out: u64,
    overlay: Arc<DomOverlay>,
    /// Whether `overlay.hosts` contains any non-root entry with visual overrides
    /// (styles, pseudo-elements, text, attrs, classes, or glass), as opposed to
    /// document-level listeners only.
    has_host_styles: bool,
    /// Granular underlay feature flags computed once per overlay version.
    /// Monotonic counter incremented when root theme globals/keyframes change
    /// (or runtime restarts), keeping compiled keyframe tracks warm across
    /// injected-only plugin updates.
    root_theme_gen: u64,
    /// Monotonic counter incremented when root theme globals or host overrides
    /// change (or runtime restarts), keeping underlay flush plans warm across
    /// injected-only plugin updates.
    theme_gen: u64,
    underlay_flags: underlay::UnderlayFlags,
    /// Whether `overlay.injected` contains any element anchored to a non-root
    /// host element (window-level `""` overlays do not depend on scroll rects).
    has_anchored_injected: bool,
    /// Some plugin set an `<img>`'s `src` in this overlay ([`picture`]).
    pictures: bool,
    luna: Option<Luna>,
    scroll_seq: u64,
    scroll_pending: Option<String>,
    /// The newest of `overlay.clicks` taken; those after it are not
    /// handled yet.
    click_seq: u64,
    click_pending: Vec<String>,
    /// A confirm modal was open last frame (`modal/SHOW_CONFIRM` is sent when
    /// one opens).
    modal_open: bool,
    /// The next menu row is an Add to playlist entry for this uuid.
    next_playlist: Option<String>,
    /// The layer of the open context menu's first row: its box grows with
    /// the rows drawn there, not a submenu's (a popup of its own).
    menu_layer: Option<egui::LayerId>,
    /// What the open context menu is about (`track`, `album`, `artist`,
    /// `playlist`, `mix`), for its rows' TIDAL ids.
    menu_subject: Option<&'static str>,
    /// The app's language: the menu rows' labels are read back to TIDAL's
    /// ids in it.
    locale: crate::i18n::Locale,
    /// The `min-width` of each column plugins insert before the time
    /// column (0 where none is set), in order, plus the cached `(anchor, position)`
    /// that holds them so `extra_header()` is O(1) per frame.
    extra_cols: Vec<f32>,
    extra_header: Option<(String, Position)>,
    /// How wide what plugins put before a track row's buttons is (the
    /// widest row last frame, and so far this frame): TIDAL's buttons
    /// column grows by it in every row, see-through ones too.
    row_actions: f32,
    row_actions_now: f32,
    hovered: HashSet<HoverKey>,
    hovered_now: HashSet<HoverKey>,
    /// Anchors drawn over the page this frame (a theme's header tab), with
    /// the box they show: the pointer there is over them, whatever the page
    /// has under it.
    floats_now: Vec<(String, Rect)>,
    /// (overlay version, base palette, themed palette)
    theme: Option<(u64, Palette, Palette)>,
    /// What the installed plugin fonts were made from.
    fonts_key: Option<u64>,
    fonts_loading: Option<Receiver<FontsDone>>,
    /// The `font-family` values plugin elements have carried while Luna
    /// runs, as of this overlay version (read once per version, not per
    /// frame; tidal-genres' `monospace` pills).
    element_families: Option<(u64, Arc<Vec<String>>)>,
    /// The family each of those values draws in: the first of its list
    /// that is loaded or installed (`system-ui` is Segoe UI on Windows).
    element_fonts: HashMap<String, String>,
    /// The loaded families in install order, numbered for
    /// [`element_font_id`].
    font_names: Vec<String>,
    /// The next `font_names` and `element_fonts`, taken at the next frame,
    /// when egui has the families.
    fonts_next: Option<(Vec<String>, HashMap<String, String>)>,
    /// Outlines plugins set on host elements, for this overlay version and
    /// window size (their `vw` and `vh` are the window's).
    outlines: Option<(u64, [f32; 2], Vec<HostOutline>)>,
    /// Words themes draw on host elements, for this overlay version and
    /// window size.
    labels: Option<(u64, [f32; 2], Vec<HostLabel>)>,
    /// `overlay.scroll_top` not applied yet: (container key, top).
    scroll_top_seq: u64,
    scroll_top_pending: Option<(String, f32)>,
    /// Window fullscreen last frame, for `fullscreenchange`.
    fullscreen: Option<bool>,
    /// `main`'s scrollTop last frame, for `scroll` events.
    main_top: Option<f32>,
    /// TIDAL's `--wave-*` tokens from the palette, then plugin variables.
    vars: Arc<BTreeMap<String, String>>,
    /// The `root_theme_version` that `vars` was built from (so `themed_palette`
    /// can skip rebuilding `vars` and clearing caches when the resolved palette
    /// did not change).
    vars_root_version: Option<u64>,
    /// The deepest plugin element under the pointer this frame: its id, its
    /// drawn box, and whether it (or an ancestor up to its anchor) listens
    /// for pointer/mouse move or press events.
    pointer_node: Option<PointerHit>,
    /// Last frame's plugin element under the pointer and anchors drawn over
    /// the page, for a press read before the frame ([`secondary_press`]).
    last_pointer_node: Option<PointerHit>,
    /// Active pressed buttons tracked across frames for drag releases and `pointercancel`.
    active_presses: Vec<ActivePress>,
    /// Whether the window viewport was focused on the previous frame (for `pointercancel`).
    window_focused: bool,
    last_floats: Vec<(String, Rect)>,
    /// The boxes of elements no native part paints from ([`underlay`]).
    underlay: underlay::Underlay,
    /// The right-click's `contextmenu` went to the plugins with the press:
    /// its release sends none.
    contextmenu_sent: bool,
    /// The secondary button went up this frame (`contextmenu_sent` ends).
    secondary_released: bool,
    /// A right-click a plugin cancelled: its release is dropped too.
    secondary_dropped: bool,
    /// The app element a left press went down on, when a plugin's `click`
    /// listener may cancel a click there ([`primary_release`]).
    primary_press: Option<String>,
    /// This frame's left click went to the plugins with its release: the
    /// widget's own `click` sends none.
    click_sent: bool,
    /// A widget sent this frame's left click to the plugins itself (an
    /// app element's [`host_clicks`], a plugin element's own click).
    click_heard: bool,
    /// This frame's pressed keys went to the plugins before the frame
    /// ([`key_press`]): [`forward_keys`] sends them no more.
    keydowns_sent: bool,
    /// Last frame a text field had the keyboard: keys are typing, not for
    /// the document's listeners.
    typing: bool,
    /// Where the pointer rested last frame: a press elsewhere came with its
    /// move, so last frame's widgets cannot say what it is on.
    last_hover_pos: Option<egui::Pos2>,
    /// The app element whose widget egui had under the pointer this frame
    /// and last, when a plugin's `click` listener may cancel a click on it
    /// ([`host_clicks`]).
    click_hover_now: Option<String>,
    click_hover: Option<String>,
    /// The page background, parsed for this overlay version.
    page_layers: Option<(u64, Arc<PageLayers>)>,
    /// Anchors' box layers, parsed for this overlay version, window size,
    /// and GPU backdrop availability (a layer's `vw` and `vh` are the
    /// window's; index 0 is normal painting, index 1 is underlay painting).
    box_layers: Option<(u64, [f32; 2], bool, BoxLayerCache)>,
    /// Memoized parsed `NAV_BLUR` backdrop for `(overlay.version, backdrop::available())`.
    nav_blur: Option<(u64, bool, Option<Arc<super::backdrop::Backdrop>>)>,
    /// Box layers whose `var()`s an animation moves (a registered
    /// `--star1` fading): the values they were made with, per anchor. Only
    /// the last values are kept; cleared with [`State::box_layers`].
    moving_layers: HashMap<String, MovingLayers>,
    /// Pre-split static/dynamic templates for hosts whose `background-image`
    /// reads animated `@property` custom variables, so animation ticks only
    /// re-parse the layers that actually reference a moving variable.
    moving_templates: HashMap<String, MovingTemplate>,
    /// The theme's badge, bar cards and grid cards and every anchor's look,
    /// parsed for this overlay version and window size. A resize leaves the
    /// overlay as it was (its rules say `20vh` at any size), so the size is
    /// part of what these are kept for.
    theme_boxes: Option<(u64, [f32; 2], ThemeBoxes)>,
    /// The shell geometry a theme sets, for this overlay version and window
    /// size (`None` inside when the theme sets none).
    layout: Option<LayoutCache>,
    /// The `:hover` target last told to the runtime.
    hover_sent: Option<DomTarget>,
    /// Pointer position and timestamp of the last `:hover` send, used to
    /// throttle passive hover churn while rows scroll under a stationary cursor.
    hover_at: Option<(Option<egui::Pos2>, Instant)>,
    /// Pointer position last sent as `mousemove`, and when.
    mouse_sent: Option<(egui::Pos2, Instant)>,
    /// Where the primary button went down (a drag is a release far from it).
    press_at: Option<egui::Pos2>,
    /// Where in a selectable host's text the pointer is this frame (host
    /// key, UTF-16 offset), as the UI that drew the text measured it.
    text_point: Option<(String, usize)>,
    /// Anchors' colours and opacities on their way by the anchor's
    /// `transition` (a theme's hover fill fading in).
    host_motion: HostMotion,
    /// Transition and animation events waiting for their time.
    motion_events: super::motion_events::Pending,
    /// A menu frame was marked for the theme's box this frame, over this
    /// colour ([`note_menu_fill`]).
    menu_fill: Option<Color32>,
    #[cfg(test)]
    test_overlay: bool,
}

impl State {
    fn host(&self, key: &str) -> Option<&HostOverride> {
        self.overlay
            .hosts
            .get(key)
            .or_else(|| self.underlay.pseudo_host(key, self.overlay.version))
    }
}

pub(super) fn resolve_vars_cow<'a>(
    value: &'a str,
    vars: &BTreeMap<String, String>,
) -> Cow<'a, str> {
    if value.contains("var(") {
        Cow::Owned(css::resolve_vars(value, vars))
    } else {
        Cow::Borrowed(value)
    }
}

pub(super) fn contains_ascii_icase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.len() > hb.len() {
        return false;
    }
    hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
}

/// The transitions of anchors' colours and opacities, by anchor key and
/// property, with the frame each was last asked for (one not asked for
/// over a frame starts over, as an element shown again does).
///
/// Stored keyed by anchor `String` with a tiny per-anchor `Vec` of properties
/// so steady-state probes in [`host_moved`] look up `&str` with zero String
/// heap allocations.
type EasedColorEntries = Vec<(&'static str, super::css_motion::Eased<Color32>, u64)>;
type EasedFloatEntries = Vec<(&'static str, super::css_motion::Eased<f32>, u64)>;

#[derive(Default)]
struct HostMotion {
    now: f64,
    frame: u64,
    reduced: bool,
    wake: Option<f64>,
    colors: std::collections::HashMap<String, EasedColorEntries>,
    numbers: std::collections::HashMap<String, EasedFloatEntries>,
}

impl HostMotion {
    fn begin(&mut self, ctx: &egui::Context) {
        self.now = ctx.input(|i| i.time);
        self.frame += 1;
        self.reduced = crate::motion::reduced(ctx);
        if self.frame.is_multiple_of(600) {
            let frame = self.frame;
            self.colors.retain(|_, entries| {
                entries.retain(|(_, _, f)| *f + 2 >= frame);
                !entries.is_empty()
            });
            self.numbers.retain(|_, entries| {
                entries.retain(|(_, _, f)| *f + 2 >= frame);
                !entries.is_empty()
            });
        }
    }
}

/// `value`, the anchor `key`'s `property` as the cascade gives it now, on
/// its way there by the anchor's transition for it, if any. Only an anchor
/// with a `transition` keeps anything; a value that appears or goes (no
/// theme colour before or after) is not moved.
fn host_moved<V: super::css_motion::Lerp>(
    key: &str,
    property: &'static str,
    value: Option<V>,
    spec: Option<super::css_motion::Transition>,
    map: impl Fn(
        &mut HostMotion,
    ) -> &mut std::collections::HashMap<
        String,
        Vec<(&'static str, super::css_motion::Eased<V>, u64)>,
    >,
) -> Option<V> {
    let value = value?;
    // No transition (every anchor of a theme without one): nothing kept. A
    // run left from before ends there, as CSS ends it, and is dropped when
    // it is not asked for again.
    let Some(spec) = spec else {
        return Some(value);
    };
    with(|s| {
        let m = &mut s.host_motion;
        let (now, frame, reduced) = (m.now, m.frame, m.reduced);
        if reduced {
            if let Some(entries) = map(m).get_mut(key) {
                entries.retain(|(p, _, _)| *p != property);
                if entries.is_empty() {
                    map(m).remove(key);
                }
            }
            return Some(value);
        }
        let table = map(m);
        if !table.contains_key(key) {
            table.insert(key.to_string(), Vec::new());
        }
        let entries = table.get_mut(key).expect("key inserted");
        let idx = match entries.iter().position(|(p, _, _)| *p == property) {
            Some(i) => i,
            None => {
                entries.push((
                    property,
                    super::css_motion::Eased::new(value.clone()),
                    frame,
                ));
                entries.len() - 1
            }
        };
        let entry = &mut entries[idx];
        if entry.2 + 1 < frame {
            entry.1 = super::css_motion::Eased::new(value.clone());
        }
        entry.2 = frame;
        let (shown, wake) = entry.1.step(value, Some(&spec), now);
        if let Some(w) = wake {
            m.wake = Some(m.wake.map_or(w, |o: f64| o.min(w)));
        }
        Some(shown)
    })
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static HAS_HOST_STYLES: Cell<bool> = const { Cell::new(false) };
    static STATE: RefCell<State> = RefCell::new(State::default());
    /// The plugin window whose page is being drawn ([`with_page`]).
    static PAGE: RefCell<Option<PageScope>> = const { RefCell::new(None) };
    static IN_PAGE: Cell<bool> = const { Cell::new(false) };
    /// The open plugin windows (their `BrowserWindow` ids) with the page
    /// overlay each drew last, for the fonts they need ([`fonts_tick`]).
    static PAGES: RefCell<Vec<(u32, Arc<DomOverlay>)>> = const { RefCell::new(Vec::new()) };
}

/// The plugin windows open now (`plugin_windows::show`, once per pass of
/// the app's window): a window no longer listed is let go.
pub fn keep_pages(open: &[u32]) {
    PAGES.with(|p| {
        let mut p = p.borrow_mut();
        if p.iter().any(|(id, _)| !open.contains(id)) {
            p.retain(|(id, _)| open.contains(id));
        }
    });
}

/// Plugin window `id` draws `overlay` (each pass of the window).
pub fn page_overlay(id: u32, overlay: &Arc<DomOverlay>) {
    PAGES.with(|p| {
        let mut p = p.borrow_mut();
        match p.iter_mut().find(|(i, _)| *i == id) {
            Some((_, o)) => {
                if !Arc::ptr_eq(o, overlay) {
                    *o = overlay.clone();
                }
            }
            None => p.push((id, overlay.clone())),
        }
    });
}

/// A plugin window's page while it is drawn (`plugin_windows.rs`): what
/// the renderer reads (the overlay, its variables, the viewport) is the
/// page's, and what it sends and measures goes to the page, not to the
/// app's document.
#[derive(Default)]
pub struct PageScope {
    pub overlay: Arc<DomOverlay>,
    pub vars: Arc<BTreeMap<String, String>>,
    pub viewport: [f32; 2],
    /// Input for the page's listeners, from this pass.
    pub events: Vec<DomEvent>,
    /// Hover for enter/leave: last pass's and this pass's.
    pub hovered: HashSet<HoverKey>,
    pub hovered_now: HashSet<HoverKey>,
    /// The deepest element under the pointer this pass.
    pub pointer_node: Option<(u64, Rect, bool)>,
    /// Where the elements scripts asked about were drawn.
    pub node_rects: Vec<(u64, [f32; 4])>,
    /// Boxes with a `-webkit-app-region` (`true`: drag), innermost first
    /// (an element is done after what it holds).
    pub regions: Vec<(Rect, bool)>,
    /// The page wants its next frame in this many seconds (a transition, an
    /// animation, a layout settling); the window paces it.
    pub frame_in: Option<f64>,
}

/// Runs `f` with `scope` as the document being drawn, and gives the scope
/// back with what the pass sent and measured. Pages do not nest.
pub fn with_page<R>(scope: PageScope, f: impl FnOnce() -> R) -> (R, PageScope) {
    PAGE.with(|p| *p.borrow_mut() = Some(scope));
    IN_PAGE.with(|p| p.set(true));
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            IN_PAGE.with(|p| p.set(false));
        }
    }
    let reset = Reset;
    let r = f();
    drop(reset);
    let scope = PAGE.with(|p| p.borrow_mut().take()).unwrap_or_default();
    (r, scope)
}

/// A box with `-webkit-app-region` was drawn at `r` (`drag` or not): in a
/// plugin window, pressing there moves the window.
pub fn app_region(r: Rect, drag: bool) {
    in_page(|p| p.regions.push((r, drag)));
}

/// Asks for the next frame of what is being drawn. A plugin window's page
/// notes it for its window, which draws it at its frame cap
/// (`plugin_windows.rs`); elsewhere egui draws it at once.
pub fn request_frame(ctx: &egui::Context) {
    request_frame_in(ctx, 0.0);
}

/// [`request_frame`], `seconds` from now.
pub fn request_frame_in(ctx: &egui::Context, seconds: f64) {
    let seconds = seconds.clamp(0.0, 60.0);
    if in_page(|p| p.frame_in = Some(p.frame_in.map_or(seconds, |f| f.min(seconds)))).is_some() {
        return;
    }
    if seconds <= 0.0 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(Duration::from_secs_f64(seconds));
    }
}

/// Whether a plugin window's page is being drawn ([`with_page`]).
pub fn drawing_page() -> bool {
    IN_PAGE.with(Cell::get)
}

/// While a page is drawn, `f` on its scope; `None` otherwise.
fn in_page<R>(f: impl FnOnce(&mut PageScope) -> R) -> Option<R> {
    if !IN_PAGE.with(Cell::get) {
        return None;
    }
    PAGE.with(|p| p.borrow_mut().as_mut().map(f))
}

/// Whether the bridge runs this frame (Luna is on).
#[inline]
/// Whether plugins see the window as fullscreen. Demo builds with
/// `TIDALFAST_DEMO_LUNA_FULLSCREEN` pretend it is, so fullscreen plugin
/// views (betterFullscreen) can be checked in an off-screen window that
/// never covers a real display.
pub fn window_fullscreen(ctx: &egui::Context) -> bool {
    #[cfg(feature = "demo")]
    if std::env::var_os("TIDALFAST_DEMO_LUNA_FULLSCREEN").is_some() {
        return true;
    }
    fullscreen_emulated() || ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
}

/// The emulated fullscreen, for the whole process: the app asks for it
/// where it handles plugins' requests, and the UI reads it where it draws,
/// which need not be one thread.
#[cfg(not(test))]
static EMULATED_FULLSCREEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// Tests run in parallel in one process: each sees only its own.
    static EMULATED_FULLSCREEN: Cell<bool> = const { Cell::new(false) };
}

/// A window that keeps its mode (an off-screen test window) shows plugins
/// the fullscreen one of them asked for, or leaves it.
pub fn emulate_fullscreen(on: bool) {
    #[cfg(not(test))]
    EMULATED_FULLSCREEN.store(on, std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    EMULATED_FULLSCREEN.with(|f| f.set(on));
}

/// Whether plugins see an emulated fullscreen ([`emulate_fullscreen`]).
pub fn fullscreen_emulated() -> bool {
    #[cfg(not(test))]
    return EMULATED_FULLSCREEN.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    EMULATED_FULLSCREEN.with(Cell::get)
}

#[inline]
pub fn on() -> bool {
    ON.with(Cell::get)
}

#[inline]
fn has_host_styles() -> bool {
    HAS_HOST_STYLES.with(Cell::get)
}

/// Drops cached plugin canvas, video, and slot `egui::TextureHandle` entries
/// when Luna stops/goes dormant or the `eframe` window is recreated.
pub fn forget_textures() {
    super::luna_canvas::forget_textures();
    super::luna_video::forget_textures();
    super::plugin_slots::forget_textures();
    super::backdrop::invalidate_blur_cache();
    clear_gradient_mesh_caches();
}

fn clear_gradient_mesh_caches() {
    DOT_MESH_CACHE.with(|c| c.borrow_mut().clear());
    DOT_TINTED_CACHE.with(|c| c.borrow_mut().clear());
    RADIAL_MESH_CACHE.with(|c| c.borrow_mut().clear());
    LINEAR_ROUNDED_MESH_CACHE.with(|c| c.borrow_mut().clear());
    super::theme_gradient::clear_mesh_cache();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// An egui rect as a DOM rect.
pub fn rect(r: Rect) -> Option<crate::luna::dom::Rect> {
    r.is_finite()
        .then(|| [r.left(), r.top(), r.width(), r.height()])
}

/// Plugin element `id` was drawn in `r`: when a script read its box, the
/// tree tells it where.
/// The newest scroll the drawn document's plugins asked of element `id`
/// (`DomOverlay::node_scrolls`).
pub fn node_scroll(id: u64) -> Option<crate::luna::dom::NodeScroll> {
    let find = |o: &DomOverlay| {
        o.node_scrolls
            .binary_search_by_key(&id, |s| s.id)
            .ok()
            .map(|i| o.node_scrolls[i].clone())
    };
    if let Some(found) = in_page(|p| find(&p.overlay)) {
        return found;
    }
    if !on() {
        return None;
    }
    with(|s| find(&s.overlay))
}

pub fn node_drawn(id: u64, r: Rect) {
    if in_page(|p| {
        if p.overlay.measure.binary_search(&id).is_ok()
            && let Some(r) = rect(r)
            && !p.node_rects.iter().any(|(n, _)| *n == id)
        {
            p.node_rects.push((id, r));
        }
    })
    .is_some()
    {
        return;
    }
    if !on() {
        return;
    }
    #[cfg(feature = "demo")]
    crate::luna::plugrec::note_drawn(id);
    with(|s| {
        if s.overlay.measure.binary_search(&id).is_ok()
            && let Some(r) = rect(r)
            && !s.frame.node_rects.iter().any(|(n, _)| *n == id)
        {
            s.frame.node_rects.push((id, r));
        }
    });
}

/// Start a frame: `luna` is the running runtime (None while Luna is off),
/// `window` the window's rect, `page` what the main area shows.
pub fn begin_frame(ctx: &egui::Context, luna: Option<&Luna>, window: Rect, page: &Page) {
    css::set_device_scale(ctx.pixels_per_point());
    // When Luna is enabled with zero active plugins, themes, live watchers,
    // or overlays, skip the entire per-frame DOM bridge so scroll/idle cost
    // matches Luna OFF.
    let Some(luna) = luna.filter(|l| l.has_active_content()) else {
        if on() {
            ON.with(|o| o.set(false));
            HAS_HOST_STYLES.with(|h| h.set(false));
            // Luna stopped or became dormant: drop everything, put the user's fonts back.
            let had_fonts = with(|s| {
                let had = s.fonts_key.is_some_and(|k| k != 0);
                *s = State::default();
                had
            });
            underlay::clear_claims();
            native_focus::reset();
            forget_textures();
            if had_fonts {
                crate::theme::install_plugin_fonts(ctx, &[], None);
            }
        }
        return;
    };
    ON.with(|o| o.set(true));
    native_focus::begin_frame();
    with(|s| {
        s.host_motion.begin(ctx);
        s.underlay.begin_frame();
        if s.luna.is_none() {
            s.luna = Some(luna.clone());
        }
        rotate_row_actions(ctx, s);
        #[cfg(test)]
        if s.test_overlay {
            return;
        }
        let overlay = luna.dom_overlay();
        if overlay.version != s.overlay.version {
            let old = std::mem::replace(&mut s.overlay, Arc::clone(&overlay));
            let root_changed = old.version == 0
                || overlay.version < old.version
                || overlay.root_theme_version != old.root_theme_version;
            let theme_changed = root_changed || overlay.theme_version != old.theme_version;
            if root_changed {
                s.root_theme_gen = s.root_theme_gen.wrapping_add(1);
                super::theme_motion::sync_overlay_version(s.root_theme_gen);
                clear_gradient_mesh_caches();
            }
            if theme_changed {
                s.theme_gen = s.theme_gen.wrapping_add(1);
            }
            let boxes_moved = if root_changed {
                underlay::clear_claims();
                old.may_move_boxes(&overlay)
            } else if !theme_changed {
                carry_looks_with_diff(s, &old, &overlay, None);
                old.may_move_boxes_with_diff(&overlay, &[])
            } else {
                let changed_keys = diff_host_keys(&old.hosts, &overlay.hosts);
                let changed: HashSet<&str> = changed_keys.iter().copied().collect();
                underlay::evict_claims(changed_keys.iter().copied());
                carry_looks_with_diff(s, &old, &overlay, Some((&changed_keys, &changed)));
                old.may_move_boxes_with_diff(&overlay, &changed_keys)
            };
            if theme_changed {
                s.has_host_styles = overlay_has_host_styles(&s.overlay);
                HAS_HOST_STYLES.with(|h| h.set(s.has_host_styles));
                s.underlay_flags = underlay::UnderlayFlags::from_overlay(&s.overlay);
                s.underlay.clear_plan();
                super::backdrop::invalidate_blur_cache();
            }
            s.has_anchored_injected = s.overlay.injected.iter().any(|i| !i.anchor.is_empty());
            s.pictures = sets_pictures(&s.overlay);
            if boxes_moved {
                s.boxes_moved = true;
                // A plugin reading a box now waits for this frame's
                // layout, which the next pass's tree carries.
                luna.drawing_boxes(s.overlay.version);
            }
            // The transitions and animations this overlay starts, timed
            // from now, when the UI starts drawing them.
            s.motion_events.schedule(&old, &s.overlay, Instant::now());
            free_overlay_later(old);
            if let Some((key, seq)) = &s.overlay.scroll_to
                && *seq != s.scroll_seq
            {
                s.scroll_seq = *seq;
                s.scroll_pending = Some(key.clone());
            }
            // A restarted runtime counts from 1 again.
            if s.overlay
                .clicks
                .last()
                .is_some_and(|(_, seq)| *seq < s.click_seq)
            {
                s.click_seq = 0;
            }
            let fresh: Vec<(String, u64)> = s
                .overlay
                .clicks
                .iter()
                .filter(|(_, seq)| *seq > s.click_seq)
                .cloned()
                .collect();
            for (key, seq) in fresh {
                s.click_seq = seq;
                s.click_pending.push(key);
            }
            recompute_extra_cols(s);
            if let Some((key, top, seq)) = &s.overlay.scroll_top
                && *seq != s.scroll_top_seq
            {
                s.scroll_top_seq = *seq;
                s.scroll_top_pending = Some((key.clone(), *top));
            }
        }
        s.frame.viewport = [window.width(), window.height()];
        s.frame.light = ctx.theme() == egui::Theme::Light;
        s.frame.reduced_motion = crate::motion::reduced(ctx);
        s.frame.shell.rect = rect(window);
        let fullscreen = window_fullscreen(ctx);
        s.frame.shell.fullscreen = fullscreen;
        if s.fullscreen.is_some_and(|was| was != fullscreen)
            && let Some(luna) = &s.luna
        {
            luna.dom_event(DomEvent {
                target: DomTarget::Host(String::new()),
                kind: "fullscreenchange".into(),
                data: json!({ "fullscreen": fullscreen }),
            });
        }
        s.fullscreen = Some(fullscreen);
        s.frame.path = tidal_path(page);
        s.frame.page = Some(page_root(page));
        s.nav_rows.clear();
    });
    fonts_tick(ctx);
    forward_keys(ctx);
    forward_drop(ctx);
}

/// Keys whose `HostOverride` was added, removed, or changed between two
/// overlays, computed in a single linear merge over the sorted `BTreeMap`s.
fn diff_host_keys<'a>(
    old: &'a BTreeMap<String, HostOverride>,
    new: &'a BTreeMap<String, HostOverride>,
) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut a = old.iter().peekable();
    let mut b = new.iter().peekable();
    loop {
        match (a.peek(), b.peek()) {
            (Some(&(ka, va)), Some(&(kb, vb))) => match ka.cmp(kb) {
                std::cmp::Ordering::Less => {
                    out.push(ka.as_str());
                    a.next();
                }
                std::cmp::Ordering::Greater => {
                    out.push(kb.as_str());
                    b.next();
                }
                std::cmp::Ordering::Equal => {
                    if va != vb {
                        out.push(ka.as_str());
                    }
                    a.next();
                    b.next();
                }
            },
            (Some(&(ka, _)), None) => {
                out.push(ka.as_str());
                a.next();
            }
            (None, Some(&(kb, _))) => {
                out.push(kb.as_str());
                b.next();
            }
            (None, None) => break,
        }
    }
    out
}

/// Parses a `row:<list>:<index>` or `row:<list>:<index>:<cell...>` host key
/// into `(<list>, <index>)` for selective row-cache eviction.
fn parse_row_host_key(key: &str) -> Option<(&str, usize)> {
    let mut rest = key.strip_prefix("row:")?;
    // List ids can contain numeric segments (`album:251380836`), so scan from
    // the right, skipping trailing non-numeric cell segments and indexed
    // sub-cells (`:artist:<digits>`, `:title-artist:<digits>`).
    loop {
        let (head, tail) = rest.rsplit_once(':')?;
        if let Ok(index) = tail.parse::<usize>() {
            if let Some(before_sub) = head
                .strip_suffix(":artist")
                .or_else(|| head.strip_suffix(":title-artist"))
            {
                rest = before_sub;
                continue;
            }
            if head.is_empty() {
                return None;
            }
            return Some((head, index));
        }
        rest = head;
    }
}

/// A new overlay is taken: what was resolved from the theme for the overlay
/// before (the palette, every anchor's look, box layers, the page's layers,
/// the shell's geometry) answers for the new one when it leaves the theme's
/// parts as they were ([`DomOverlay::theme_version`]). When only individual
/// `hosts` entries entered, left, or changed while root theme globals stayed
/// identical ([`DomOverlay::root_theme_version`], e.g. virtualized track rows
/// scrolling), unchanged entries stay cached instead of nuking every cache.
#[cfg(test)]
fn carry_looks(s: &mut State, new: &DomOverlay) {
    let old = Arc::clone(&s.overlay);
    if new.version < old.version || new.root_theme_version != old.root_theme_version {
        return;
    }
    if new.theme_version == old.theme_version {
        carry_looks_with_diff(s, &old, new, None);
    } else {
        let changed_keys = diff_host_keys(&old.hosts, &new.hosts);
        let changed: HashSet<&str> = changed_keys.iter().copied().collect();
        carry_looks_with_diff(s, &old, new, Some((&changed_keys, &changed)));
    }
}

fn carry_looks_with_diff(
    s: &mut State,
    old: &DomOverlay,
    new: &DomOverlay,
    diff: Option<(&[&str], &HashSet<&str>)>,
) {
    let (from, to) = (old.version, new.version);
    // A runtime that started again counts its versions from the start.
    if to < from || new.root_theme_version != old.root_theme_version {
        return;
    }
    let computed_keys;
    let computed_set;
    let diff = match diff {
        Some(d) => Some(d),
        None if old.hosts == new.hosts => None,
        None => {
            computed_keys = diff_host_keys(&old.hosts, &new.hosts);
            computed_set = computed_keys.iter().copied().collect();
            Some((computed_keys.as_slice(), &computed_set))
        }
    };
    let Some((changed_keys, changed)) = diff else {
        if let Some((v, _, _)) = s.theme.as_mut()
            && *v == from
        {
            *v = to;
        }
        if let Some((v, _)) = s.page_layers.as_mut()
            && *v == from
        {
            *v = to;
        }
        if let Some((v, _, _, _)) = s.box_layers.as_mut()
            && *v == from
        {
            *v = to;
        }
        if let Some((v, _, _)) = s.nav_blur.as_mut()
            && *v == from
        {
            *v = to;
        }
        if let Some((v, _, _)) = s.theme_boxes.as_mut()
            && *v == from
        {
            *v = to;
        }
        if let Some(((v, _), _)) = s.layout.as_mut()
            && *v == from
        {
            *v = to;
        }
        if let Some((v, _, _)) = s.outlines.as_mut()
            && *v == from
        {
            *v = to;
        }
        if let Some((v, _, _)) = s.labels.as_mut()
            && *v == from
        {
            *v = to;
        }
        s.underlay.carry_overlay(from, to, None);
        return;
    };
    // Differential carry: root globals (`vars`, `page`, `wimp_fill`, `keyframes`)
    // are unchanged; only specific `hosts` keys changed.
    let any_changed = |keys: &[&str]| keys.iter().any(|k| changed.contains(*k));
    const PALETTE_KEYS: &[&str] = &[
        dom_anchors::keys::MAIN_CONTAINER,
        dom_anchors::keys::MAIN,
        dom_anchors::keys::THEME_TEXT,
        dom_anchors::keys::THEME_SECONDARY,
        dom_anchors::keys::THEME_MENU,
        dom_anchors::keys::THEME_MENU_BOX,
    ];
    if any_changed(PALETTE_KEYS) {
        // Palette (and therefore `s.vars`) may change; only bail out if the
        // resolved palette actually differs from what `s.theme` cached.
        let palette_same = s
            .theme
            .as_ref()
            .is_some_and(|(v, base, prev)| *v == from && themed(base, new) == *prev);
        if !palette_same {
            return;
        }
    }
    if let Some((v, _, _)) = s.theme.as_mut()
        && *v == from
    {
        *v = to;
    }
    if !changed.contains(dom_anchors::keys::MAIN_CONTAINER)
        && let Some((v, _)) = s.page_layers.as_mut()
        && *v == from
    {
        *v = to;
    }
    if !changed.contains(dom_anchors::keys::SIDEBAR)
        && !changed.contains(dom_anchors::keys::SIDEBAR_NAV)
        && let Some((v, _, _)) = s.nav_blur.as_mut()
        && *v == from
    {
        *v = to;
    }
    let outline_changed = changed_keys.iter().any(|&k| {
        old.hosts.get(k).is_some_and(|h| h.style.outline.is_some())
            || new.hosts.get(k).is_some_and(|h| h.style.outline.is_some())
    });
    if !outline_changed
        && let Some((v, _, _)) = s.outlines.as_mut()
        && *v == from
    {
        *v = to;
    }
    let label_changed = changed_keys.iter().any(|&k| {
        let has_label = |o: &DomOverlay| {
            o.hosts.get(k).is_some_and(|h| {
                h.before.as_ref().is_some_and(|p| p.has_content())
                    || h.after.as_ref().is_some_and(|p| p.has_content())
            })
        };
        has_label(old) || has_label(new)
    });
    if !label_changed
        && let Some((v, _, _)) = s.labels.as_mut()
        && *v == from
    {
        *v = to;
    }
    const LAYOUT_KEYS: &[&str] = &[
        dom_anchors::keys::FOOTER,
        dom_anchors::keys::SIDEBAR,
        dom_anchors::keys::SIDEBAR_NAV,
        dom_anchors::keys::HEADER,
        dom_anchors::keys::HEADER_BAR,
        dom_anchors::keys::MAIN,
        dom_anchors::keys::MAIN_CONTENT,
        dom_anchors::keys::CONTENT_AREA,
        dom_anchors::keys::BAR,
        dom_anchors::keys::QUEUE_WRAPPER,
        dom_anchors::keys::QUEUE_PANEL,
    ];
    if !any_changed(LAYOUT_KEYS)
        && let Some(((v, _), _)) = s.layout.as_mut()
        && *v == from
    {
        *v = to;
    }
    let unchanged_base = |key: &str| {
        let base = key
            .strip_suffix("::before")
            .or_else(|| key.strip_suffix("::after"))
            .unwrap_or(key);
        !changed.contains(base)
    };
    if let Some((v, _, _, (normal, painting))) = s.box_layers.as_mut()
        && *v == from
    {
        normal.retain_unchanged(unchanged_base);
        painting.retain_unchanged(unchanged_base);
        s.moving_layers.retain(|k, _| unchanged_base(k));
        s.moving_templates.retain(|k, _| unchanged_base(k));
        *v = to;
    }
    s.underlay.carry_overlay(from, to, Some(changed));
    if let Some((v, _, boxes)) = s.theme_boxes.as_mut()
        && *v == from
    {
        boxes.looks.retain(|k, _| unchanged_base(k));
        boxes.looks_by_hash.retain(|_, (k, _)| unchanged_base(k));
        boxes.border_images.retain(|k, _| unchanged_base(k));
        let mut badge_dirty = false;
        let mut panel_dirty = false;
        let mut grid_dirty = false;
        let mut covers_dirty = false;
        for &k in changed_keys {
            if let Some((list, idx)) = parse_row_host_key(k) {
                if let Some(rows) = boxes.row_text.get_mut(list) {
                    rows.remove(&idx);
                }
                if let Some(rows) = boxes.row_cover.get_mut(list) {
                    rows.remove(&idx);
                }
                if let Some(rows) = boxes.row_wrapper_borders.get_mut(list) {
                    rows.remove(&idx);
                }
                if let Some(rows) = boxes.row_fill_corners.get_mut(list) {
                    rows.remove(&idx);
                }
                if let Some(rows) = boxes.row_glyph.get_mut(list) {
                    rows.retain(|&(r_idx, _), _| r_idx != idx);
                }
                if let Some(rows) = boxes.row_decor.get_mut(list) {
                    rows.remove(&idx);
                }
            } else {
                if k == dom_anchors::keys::QUALITY_BADGE || k.starts_with("quality-") {
                    badge_dirty = true;
                }
                if k.starts_with("sidebar")
                    || k.starts_with("queue")
                    || k.starts_with("playqueue")
                    || k == dom_anchors::keys::FOOTER
                    || k == dom_anchors::keys::MAIN
                    || k == dom_anchors::keys::QUEUE_WRAPPER
                {
                    panel_dirty = true;
                }
                if k.starts_with("tile-item:") || k.starts_with("card:") || k.starts_with("shelf") {
                    grid_dirty = true;
                    covers_dirty = true;
                }
                if k.starts_with("card-cover")
                    || k.starts_with("hero-cover")
                    || k.starts_with("profile-pic")
                    || k == dom_anchors::keys::COVER
                    || k == dom_anchors::keys::NOW_PLAYING_TOGGLE
                    || k.starts_with("byline-pic")
                    || k.starts_with("cover:")
                    || k.starts_with("cover-img")
                    || k.starts_with("now-playing-artwork")
                    || k.starts_with("page-small-header-cover")
                {
                    covers_dirty = true;
                }
            }
        }
        if badge_dirty {
            boxes.badge.clear();
        }
        if panel_dirty {
            boxes.panel_text = [None, None];
        }
        if grid_dirty {
            boxes.grid.clear();
        }
        if covers_dirty {
            boxes.covers.clear();
        }
        *v = to;
    }
}

/// Files dropped on the window go to plugins that listen for `drop` (Shazam):
/// a `drop` event with `dataTransfer.files` (name, type, bytes). Files over
/// 64 MB are left out. The files are read and encoded on a thread of their
/// own (up to 64 MB each would stall the window), and the event follows.
fn forward_drop(ctx: &egui::Context) {
    let files = ctx.input(|i| i.raw.dropped_files.clone());
    if files.is_empty() || !listens("", "drop") {
        return;
    }
    let Some(luna) = with(|s| s.luna.clone()) else {
        return;
    };
    let pos = ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default();
    read_dropped_aside(files, move |files| {
        if files.is_empty() {
            return;
        }
        luna.dom_event(DomEvent {
            target: DomTarget::Host(dom_anchors::keys::PAGE.into()),
            kind: "drop".into(),
            data: json!({ "files": files, "clientX": pos.x, "clientY": pos.y }),
        });
    });
}

/// Reads and encodes `files` on another thread, then hands the result to
/// `done` there.
fn read_dropped_aside(
    files: Vec<egui::DroppedFileHandle>,
    done: impl FnOnce(Vec<serde_json::Value>) + Send + 'static,
) {
    let spawned = std::thread::Builder::new()
        .name("luna-drop".into())
        .spawn(move || done(dropped_payload(&files)));
    if let Err(e) = spawned {
        log::warn!("could not read dropped files: {e}");
    }
}

/// `dataTransfer.files` for the dropped files: name, MIME type and the bytes
/// in base64; files over 64 MB (or unreadable) are left out.
fn dropped_payload(files: &[egui::DroppedFileHandle]) -> Vec<serde_json::Value> {
    const MAX: usize = 64 << 20;
    use base64::Engine as _;
    files
        .iter()
        .filter_map(|f| {
            let path = f.path();
            if std::fs::metadata(path).ok()?.len() as usize > MAX {
                return None;
            }
            let bytes = f.bytes().ok()?;
            if bytes.len() > MAX {
                return None;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let mime = match ext.as_str() {
                "mp3" => "audio/mpeg",
                "wav" => "audio/wav",
                "flac" => "audio/flac",
                "ogg" => "audio/ogg",
                "m4a" => "audio/mp4",
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                "txt" => "text/plain",
                "json" => "application/json",
                _ => "",
            };
            Some(json!({
                "name": name,
                "type": mime,
                "b64": base64::engine::general_purpose::STANDARD.encode(bytes),
            }))
        })
        .collect()
}

/// End the frame: send the anchor tree when it changed.
pub fn end_frame(ctx: &egui::Context) {
    if !on() {
        return;
    }
    super::luna_video::end_pass();
    if let Some(fill) = with(|s| s.menu_fill.take()) {
        anchor_look::paint_menu_boxes(ctx, fill);
    }
    with(|s| {
        super::css_motion::wake(ctx, s.host_motion.wake.take());
        s.hovered = std::mem::take(&mut s.hovered_now);
        let floats = std::mem::take(&mut s.floats_now);
        s.last_pointer_node = s.pointer_node;
        let scrolling = s
            .last_frame
            .as_ref()
            .is_some_and(|last| same_but_scroll(last, &s.frame));
        pointer_events(ctx, s, &floats, scrolling);
        s.last_floats = floats;
        if std::mem::take(&mut s.secondary_released) {
            s.contextmenu_sent = false;
        }
        s.click_sent = false;
        s.click_heard = false;
        s.typing = ctx.egui_wants_keyboard_input();
        s.last_hover_pos = ctx.input(|i| i.pointer.hover_pos());
        s.click_hover = s.click_hover_now.take();
        paint_host_outlines(ctx, s);
        paint_host_labels(ctx, s);
        s.modal_open = s.frame.modal.as_ref().is_some_and(|m| !m.is_dialog);
        s.next_playlist = None;
        s.menu_layer = None;
        s.menu_subject = None;
        let mut frame = std::mem::take(&mut s.frame);
        dom_anchors::keep_under_now_playing(&mut frame, s.last_frame.as_ref());
        let mut unchanged = s.last_frame.as_ref() == Some(&frame);
        // Transition and animation events due now go after the boxes as
        // they are now, whatever the throttles say: radiant-lyrics measures
        // its widened tab when the tab's transition ends.
        let motion_now = Instant::now();
        let motion_due = s.motion_events.take_due(motion_now);
        let force = !motion_due.is_empty();
        // Plugins changed something that can move boxes: the boxes settle,
        // and each frame's go out. A box laid out from last frame's sizes
        // (a right-to-left row, the now-playing tabs) shows the change a
        // pass later, so such an overlay asks for that pass, whose tree says
        // it was laid out with it.
        let ack = s.ack_due.take();
        if std::mem::take(&mut s.boxes_moved) {
            s.settle_until = Some(motion_now + SETTLE);
            s.ack_due = Some(s.overlay.version);
            // Nobody measures in a window nobody sees (plugins see it
            // hidden): the next pass it has anyway carries the tree.
            let hidden = crate::occlusion::covered(ctx)
                || ctx.input(|i| i.viewport().minimized.unwrap_or(false));
            if !hidden {
                ctx.request_repaint();
            }
        }
        if let Some(version) = ack {
            s.laid_out = version;
        }
        let settling = s.settle_until.is_some_and(|t| motion_now < t);
        // The now-playing cover leans under a moving pointer on every pass:
        // its new lean goes out as often as plugins hear the pointer move,
        // and the pass after the wait sends the latest one.
        if !unchanged
            && !force
            && let Some(last) = &s.last_frame
            && only_tilt_moved(last, &mut frame)
        {
            let since = s.sent_at.map_or(TILT_THROTTLE, |t| t.elapsed());
            if since < TILT_THROTTLE {
                ctx.request_repaint_after(TILT_THROTTLE - since);
                unchanged = true;
            }
        }
        // Active list/page scrolling changes virtualized rows every frame or
        // two while the viewport, route, and shell stay the same. Throttle
        // `sync_dom` (and tree building when no theme/plugin overlays read it)
        // to `SCROLL_SYNC_THROTTLE`; the settled frame always syncs after.
        let scroll_wait = if !unchanged
            && ack.is_none()
            && !force
            && s.last_frame
                .as_ref()
                .is_some_and(|last| same_but_scroll(last, &frame))
        {
            let since = s.sent_at.map_or(SCROLL_SYNC_THROTTLE, |t| t.elapsed());
            (since < SCROLL_SYNC_THROTTLE).then(|| SCROLL_SYNC_THROTTLE - since)
        } else {
            None
        };
        if let Some(wait) = scroll_wait
            && !s.has_host_styles
            && !s.has_anchored_injected
        {
            crate::luna::ui_stats::record_dom_scroll_skipped();
            ctx.request_repaint_after(wait);
            unchanged = true;
        }
        // The boxes themes give unpainted elements go where this pass drew
        // them: the tree sent, unless this pass made a newer one.
        replace_underlay_now(s, s.sent.clone());
        let mut sent_this_frame = false;
        if !unchanged || ack.is_some() {
            let mut fast_clock = false;
            let tree = if ack.is_none()
                && scroll_wait.is_none()
                && let Some(last) = &s.last_frame
                && let Some(prev_tree) = s.sent.as_deref()
                && only_position_moved(last, &mut frame)
                && let Some(player) = &frame.player
            {
                let mut patched = prev_tree.clone();
                if dom_anchors::patch_player_position(&mut patched, player) {
                    #[cfg(test)]
                    TREE_BUILDS.with(|n| n.set(n.get() + 1));
                    patched.laid_out = s.laid_out;
                    fast_clock = true;
                    crate::luna::ui_stats::record_dom_fast_clock();
                    Arc::new(patched)
                } else {
                    let _t = crate::luna::ui_stats::time_dom_build();
                    #[cfg(test)]
                    TREE_BUILDS.with(|n| n.set(n.get() + 1));
                    let mut tree = dom_anchors::build(&frame);
                    tree.laid_out = s.laid_out;
                    Arc::new(tree)
                }
            } else {
                let _t = crate::luna::ui_stats::time_dom_build();
                #[cfg(test)]
                TREE_BUILDS.with(|n| n.set(n.get() + 1));
                let mut tree = dom_anchors::build(&frame);
                tree.laid_out = s.laid_out;
                Arc::new(tree)
            };
            replace_underlay_now(s, Some(Arc::clone(&tree)));
            let send = if let Some(wait) = scroll_wait {
                ctx.request_repaint_after(wait);
                false
            } else {
                match &s.sent {
                    Some(old) if **old == *tree => false,
                    Some(old) if same_but_rects(old, &tree) => {
                        let since = s.sent_at.map_or(RECT_THROTTLE, |t| t.elapsed());
                        if since >= RECT_THROTTLE || force || settling {
                            true
                        } else {
                            ctx.request_repaint_after(RECT_THROTTLE - since);
                            false
                        }
                    }
                    _ => true,
                }
            };
            if send {
                // `:hover` was worked out this frame from the boxes sent
                // before: once more with these, or a list that scrolled
                // under a still pointer (scroll-to-playing's auto-scroll)
                // keeps quick-queue's button on the row that was there.
                // With the pointer outside the window, or the same boxes
                // (the clock's text changed), the answer cannot change.
                let rehover = !fast_clock
                    && s.overlay.hover
                    && ctx.input(|i| i.pointer.hover_pos()).is_some()
                    && s.sent.as_ref().is_none_or(|old| !same_boxes(old, &tree));
                // The runtime reconciles the tree kept here to compare the
                // next frame's with: one tree, not a copy per send.
                if let Some(luna) = &s.luna {
                    luna.sync_dom(Arc::clone(&tree));
                }
                if !fast_clock {
                    s.sent_levels = stack_levels(&tree);
                }
                if let Some(old) = s.sent.replace(tree) {
                    free_later(old);
                }
                recompute_extra_cols(s);
                s.sent_at = Some(Instant::now());
                sent_this_frame = true;
                if rehover {
                    ctx.request_repaint();
                }
            }
        }
        if let Some(luna) = &s.luna {
            for e in motion_due {
                luna.dom_event(DomEvent {
                    target: e.target,
                    kind: e.kind.into(),
                    data: e.data,
                });
            }
        }
        if let Some(next) = s.motion_events.next_due() {
            ctx.request_repaint_after(next.saturating_duration_since(motion_now));
        }
        // Keep the allocations for the next frame's notes: swap `frame` into
        // `last_frame` when sent and recycle the displaced frame's buffers
        // instead of deep-cloning `Frame` on every send.
        let mut next = if sent_this_frame {
            s.last_frame.replace(frame).unwrap_or_default()
        } else {
            frame
        };
        next.lists.iter_mut().for_each(|l| l.rows.clear());
        next.lists.clear();
        s.row_table = None;
        next.sidebar.items.clear();
        next.sidebar.thumbs.clear();
        next.sidebar.rows.clear();
        next.sidebar.row_words.clear();
        next.sidebar.row_text.clear();
        next.sidebar.submenu.clear();
        next.sidebar.submenu_rect = None;
        next.sidebar.collection = None;
        next.sidebar.playing = None;
        next.sidebar.heading = None;
        next.sidebar.heading_buttons = [None; 2];
        next.sidebar.heading_box = None;
        next.sidebar.header = [None; 2];
        next.sidebar.feed_counter = None;
        next.player = None;
        next.now_playing = None;
        next.context_menu = None;
        next.queue_rows.clear();
        // The play queue's panel and title are noted while they are drawn:
        // a closed queue's must not stay in the page.
        next.queue_panel = None;
        next.queue_title = None;
        next.queue_header_buttons = [None; 2];
        next.queue_sidebar = None;
        next.modal = None;
        next.main_scroll = None;
        next.node_rects.clear();
        next.shell = Default::default();
        s.frame = next;
    });
    underlay::flush(ctx);
    crate::luna::ui_stats::maybe_report_ui();
}

#[allow(dead_code)]
enum FreeItem {
    Tree(Arc<HostTree>),
    Overlay(Arc<DomOverlay>),
}

fn free_item_later(item: FreeItem) {
    static FREER: std::sync::OnceLock<Option<std::sync::mpsc::Sender<FreeItem>>> =
        std::sync::OnceLock::new();
    let freer = FREER.get_or_init(|| {
        let (tx, rx) = channel::<FreeItem>();
        std::thread::Builder::new()
            .name("luna-free".into())
            .spawn(move || rx.into_iter().for_each(drop))
            .ok()
            .map(|_| tx)
    });
    // Without the thread (or with it gone), the item is freed here.
    if let Some(tx) = freer {
        let _ = tx.send(item);
    }
}

/// Frees a tree the window sent and no longer needs on a thread of its
/// own (when the runtime is done with it too). Freeing it on the window's
/// thread took about 0.15 ms of every frame while a list scrolled under
/// Luna: a tree is a few hundred elements of a few strings each.
fn free_later(tree: Arc<HostTree>) {
    free_item_later(FreeItem::Tree(tree));
}

/// Frees a superseded `DomOverlay` off the UI thread so dropping hundreds of
/// `HostOverride` strings never stalls a frame when an overlay arrives.
fn free_overlay_later(overlay: Arc<DomOverlay>) {
    free_item_later(FreeItem::Overlay(overlay));
}

/// Replaces `s.underlay.now`, offloading any unshared previous tree to the
/// background freer instead of dropping it on the UI thread.
fn replace_underlay_now(s: &mut State, next: Option<Arc<HostTree>>) {
    if let Some(old) = std::mem::replace(&mut s.underlay.now, next)
        && !s.sent.as_ref().is_some_and(|sent| Arc::ptr_eq(sent, &old))
    {
        free_later(old);
    }
}

/// How far the pointer must travel between press and release to be a drag.
const DRAG_POINTS: f32 = 4.0;

/// The anchor under `p` inside an anchor drawn over the page (the last
/// float holding `p`): its deepest descendant whose rect holds `p`, else
/// the float itself.
/// How high each element of `tree` is painted, by index: the level
/// [`dom_anchors::stack_level`] gives the element or, without one, its
/// nearest ancestor that has one (what a positioned element holds is
/// painted with it); 0 for the page's flow.
fn stack_levels(tree: &HostTree) -> Vec<u8> {
    let mut at: std::collections::HashMap<&str, u8> =
        std::collections::HashMap::with_capacity(tree.nodes.len());
    tree.nodes
        .iter()
        .map(|n| {
            let level = dom_anchors::stack_level(&n.key).unwrap_or_else(|| {
                n.parent
                    .as_deref()
                    .and_then(|p| at.get(p).copied())
                    .unwrap_or(0)
            });
            at.insert(n.key.as_str(), level);
            level
        })
        .collect()
}

/// The element of `tree` that a browser's hit test finds at `p` among those
/// `keep` lets through: of the elements whose box holds `p`, the one
/// painted on top, as Chromium paints them (the highest stacking level,
/// [`stack_levels`], and within a level the last in document order). Not
/// the last in document order alone: TIDAL's header and player bar are
/// painted over the page that scrolls under them.
fn host_at<'a>(
    tree: &'a HostTree,
    levels: &[u8],
    p: egui::Pos2,
    keep: impl Fn(&crate::luna::dom::HostNode) -> bool,
) -> Option<&'a crate::luna::dom::HostNode> {
    let mut best: Option<(u8, &crate::luna::dom::HostNode)> = None;
    for (i, n) in tree.nodes.iter().enumerate() {
        let Some([x, y, w, h]) = n.rect else {
            continue;
        };
        if !(p.x >= x && p.x < x + w && p.y >= y && p.y < y + h && w > 0.0 && h > 0.0) {
            continue;
        }
        let level = levels.get(i).copied().unwrap_or(0);
        if best.is_some_and(|(b, _)| b > level) || !keep(n) {
            continue;
        }
        best = Some((level, n));
    }
    best.map(|(_, n)| n)
}

fn float_under(
    sent: Option<&HostTree>,
    levels: &[u8],
    floats: &[(String, Rect)],
    p: egui::Pos2,
) -> Option<String> {
    fn inside<'a>(
        parents: &std::collections::HashMap<&'a str, Option<&'a str>>,
        mut key: &'a str,
        float: &str,
    ) -> bool {
        for _ in 0..64 {
            if key == float {
                return true;
            }
            match parents.get(key).copied().flatten() {
                Some(parent) => key = parent,
                None => return false,
            }
        }
        false
    }
    let (float, _) = floats.iter().rev().find(|(_, r)| r.contains(p))?;
    let tree = sent?;
    let parents: std::collections::HashMap<&str, Option<&str>> = tree
        .nodes
        .iter()
        .map(|n| (n.key.as_str(), n.parent.as_deref()))
        .collect();
    let deepest = host_at(tree, levels, p, |n| inside(&parents, &n.key, float));
    Some(deepest.map_or_else(|| float.clone(), |n| n.key.clone()))
}

/// An outline plugins put on an app element: its ring and glow.
#[derive(Clone, Debug, PartialEq)]
struct HostOutline {
    key: String,
    width: f32,
    color: egui::Color32,
    style: anchor_look::BorderStyle,
    offset: f32,
    opacity: f32,
    /// The element's corners, which the ring follows (the cotton candy
    /// family's round navigation pills).
    radius: egui::CornerRadius,
}

/// Parses CSS `outline` shorthand into `(width, color, style)`.
fn parse_outline(
    raw: &str,
    em: f32,
    viewport: [f32; 2],
    fallback_color: Color32,
) -> Option<(f32, Color32, anchor_look::BorderStyle)> {
    let clean = raw.trim().trim_end_matches("!important").trim();
    if clean.eq_ignore_ascii_case("none") || clean == "0" || clean.eq_ignore_ascii_case("unset") {
        return None;
    }
    let mut width = 3.0_f32;
    let mut color: Option<Color32> = None;
    let mut style: Option<anchor_look::BorderStyle> = None;
    for w in css::words_iter(clean) {
        if w.eq_ignore_ascii_case("none") || w.eq_ignore_ascii_case("hidden") {
            return None;
        } else if w.eq_ignore_ascii_case("solid")
            || w.eq_ignore_ascii_case("groove")
            || w.eq_ignore_ascii_case("ridge")
            || w.eq_ignore_ascii_case("inset")
            || w.eq_ignore_ascii_case("outset")
        {
            style = Some(anchor_look::BorderStyle::Solid);
        } else if w.eq_ignore_ascii_case("dashed") {
            style = Some(anchor_look::BorderStyle::Dashed);
        } else if w.eq_ignore_ascii_case("dotted") {
            style = Some(anchor_look::BorderStyle::Dotted);
        } else if w.eq_ignore_ascii_case("double") {
            style = Some(anchor_look::BorderStyle::Double);
        } else if w.eq_ignore_ascii_case("thin") {
            width = 1.0;
        } else if w.eq_ignore_ascii_case("medium") {
            width = 3.0;
        } else if w.eq_ignore_ascii_case("thick") {
            width = 5.0;
        } else if w.eq_ignore_ascii_case("currentcolor") {
            color = Some(fallback_color);
        } else if let Some(px) = css::border_length(w, em, viewport) {
            width = px;
        } else if let Some(c) = css::color(w) {
            color = Some(c);
        }
    }
    let st = style.filter(|s| *s != anchor_look::BorderStyle::None)?;
    let col = color.unwrap_or(fallback_color);
    (width > 0.0 && col.a() > 0).then_some((width, col, st))
}

/// The outlines plugin CSS sets on the app's elements, for this overlay.
fn host_outlines(
    o: &DomOverlay,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Vec<HostOutline> {
    o.hosts
        .iter()
        .filter(|(_, h)| !h.style.hidden())
        .filter_map(|(key, h)| {
            let value = css::resolve_vars(h.style.outline.as_deref()?, vars);
            let em = h
                .style
                .font_size
                .as_deref()
                .and_then(|v| css::length(&resolve_vars_cow(v, vars), 14.0, 14.0, viewport))
                .filter(|n| *n > 0.0)
                .unwrap_or(super::theme_layout::EM);
            let fallback_color = h
                .style
                .color
                .as_deref()
                .and_then(|c| css::color(&resolve_vars_cow(c, vars)))
                .unwrap_or(Color32::GRAY);
            let (width, color, style) = parse_outline(&value, em, viewport, fallback_color)?;
            let opacity = h
                .style
                .opacity
                .as_deref()
                .and_then(|v| css::opacity(&resolve_vars_cow(v, vars)))
                .unwrap_or(1.0);
            if opacity <= 0.0 {
                return None;
            }
            let offset = h
                .style
                .outline_offset
                .as_deref()
                .and_then(|v| css::length(&css::resolve_vars(v, vars), em, 0.0, viewport))
                .unwrap_or(0.0);
            let radius =
                super::theme_layout::radii(h.style.border_radius.as_deref(), vars, viewport);
            Some(HostOutline {
                key: key.clone(),
                width,
                color,
                style,
                offset,
                opacity,
                radius,
            })
        })
        .collect()
}

/// Words or `content: url(...)` images a theme's `::before` / `::after` draws
/// on an app element: where, how big, font family, rotation/scale, colour,
/// and any `text-shadow`.
#[derive(Clone, Debug, PartialEq)]
struct HostLabel {
    key: String,
    text: String,
    /// `content: url(...)` image URL (e.g. `data:image/svg+xml,...`).
    image_url: Option<String>,
    /// Explicit CSS `width` / `height` for `content: url(...)`, if set.
    image_size: [Option<f32>; 2],
    /// From the element's top-left corner: the box's margins, `top` /
    /// `left` and `translate`.
    offset: egui::Vec2,
    /// Percentage `left` / `top` relative to the host's width / height.
    anchor_frac: egui::Vec2,
    /// Percentage `translate` relative to the label's own galley size.
    self_frac: egui::Vec2,
    /// Uniform `transform: scale(...)` factor (`1.0` when unset).
    scale: f32,
    /// Clockwise `transform: rotate(...)` angle in radians.
    rotation: f32,
    center_x: bool,
    center_y: bool,
    size: f32,
    weight: u16,
    font_family: Option<String>,
    /// `None` takes the element's own colour, else the page's words.
    color: Option<Color32>,
    fill: Option<Color32>,
    text_shadow: Vec<super::theme_layout::TextShadowLayer>,
    /// An `::after` in the flow of an element with words (from its right edge).
    after_words: bool,
}

fn parse_css_angle_rad(raw: &str) -> Option<f32> {
    let a = raw.trim().trim_end_matches("!important").trim();
    if let Some(v) = a.strip_suffix("deg") {
        v.trim().parse::<f32>().ok().map(f32::to_radians)
    } else if let Some(v) = a.strip_suffix("grad") {
        v.trim()
            .parse::<f32>()
            .ok()
            .map(|n| n * std::f32::consts::PI / 200.0)
    } else if let Some(v) = a.strip_suffix("rad") {
        v.trim().parse::<f32>().ok()
    } else if let Some(v) = a.strip_suffix("turn") {
        v.trim()
            .parse::<f32>()
            .ok()
            .map(|n| n * std::f32::consts::TAU)
    } else {
        a.parse::<f32>().ok().filter(|n| *n == 0.0).map(|_| 0.0)
    }
    .filter(|n| n.is_finite())
}

fn rotate_rad(raw: &str) -> f32 {
    let low = raw.to_ascii_lowercase();
    let mut rest = low.as_str();
    let mut out = 0.0f32;
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .trim()
            .rsplit([' ', ')'])
            .next()
            .unwrap_or("")
            .trim();
        let Some(close) = anchor_look::matching_paren(&rest[open..]) else {
            break;
        };
        let args = anchor_look::split_top_args(&rest[open + 1..open + close]);
        rest = &rest[open + close + 1..];
        match name {
            "rotate" | "rotatez" => {
                if let Some(rad) = args.first().and_then(|a| parse_css_angle_rad(a)) {
                    out += rad;
                }
            }
            _ => {}
        }
    }
    out
}

fn pct_value(raw: Option<&String>, vars: &BTreeMap<String, String>) -> Option<f32> {
    let v = css::resolve_vars(raw?, vars);
    let clean = v.trim().trim_end_matches("!important").trim();
    clean
        .strip_suffix('%')
        .and_then(|n| n.trim().parse::<f32>().ok())
        .filter(|n| n.is_finite())
        .map(|n| n / 100.0)
}

fn translate_pcts(raw: &str) -> egui::Vec2 {
    let low = raw.to_ascii_lowercase();
    let mut rest = low.as_str();
    let mut out = egui::Vec2::ZERO;
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .trim()
            .rsplit([' ', ')'])
            .next()
            .unwrap_or("")
            .trim();
        let Some(close) = anchor_look::matching_paren(&rest[open..]) else {
            break;
        };
        let args = anchor_look::split_top_args(&rest[open + 1..open + close]);
        rest = &rest[open + close + 1..];
        let pct = |i: usize| -> f32 {
            args.get(i)
                .and_then(|a| a.trim().strip_suffix('%'))
                .and_then(|n| n.trim().parse::<f32>().ok())
                .filter(|n| n.is_finite())
                .map_or(0.0, |n| n / 100.0)
        };
        match name {
            "translate" | "translate3d" => {
                out.x += pct(0);
                out.y += pct(1);
            }
            "translatex" => out.x += pct(0),
            "translatey" => out.y += pct(0),
            _ => {}
        }
    }
    out
}

/// The labels themes draw on the app's elements via `::before` / `::after`
/// `content`, for this overlay.
fn host_labels(
    o: &DomOverlay,
    tags: &BTreeMap<&str, (&str, bool)>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Vec<HostLabel> {
    let len = |v: Option<&String>, em: f32| {
        v.and_then(|v| css::length(&css::resolve_vars(v, vars), em, 0.0, viewport))
            .filter(|n| n.is_finite())
    };
    let mut out = Vec::new();
    for (key, h) in &o.hosts {
        let Some((tag, words)) = tags.get(key.as_str()).copied() else {
            continue;
        };
        if h.style.hidden()
            // Replaced elements have no `::before`; buttons, links, spans,
            // divs, and time anchors can render glyph or text `content`.
            || matches!(tag, "input" | "img" | "svg" | "use" | "textarea")
        {
            continue;
        }
        for (after, p) in [(false, h.before.as_ref()), (true, h.after.as_ref())]
            .into_iter()
            .filter_map(|(a, p)| Some((a, p?)))
        {
            if p.hidden() {
                continue;
            }
            let image_url = p
                .content_image
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_string);
            // Words only: a picture (`url()`, or its unwrapped `data:`/`http:` URL),
            // a gradient, a counter or an attribute is not a label to write out.
            let raw_text = p.content.as_deref().filter(|raw| {
                let trimmed = raw.trim();
                let low = trimmed.to_ascii_lowercase();
                !trimmed.is_empty()
                    && ![
                        "data:image/",
                        "data:application/",
                        "blob:",
                        "http://",
                        "https://",
                    ]
                    .iter()
                    .any(|prefix| low.starts_with(prefix))
                    && ![
                        "url(",
                        "counter(",
                        "counters(",
                        "attr(",
                        "image-set(",
                        "linear-gradient(",
                        "radial-gradient(",
                        "conic-gradient(",
                    ]
                    .iter()
                    .any(|f| low.contains(f))
            });
            if raw_text.is_none() && image_url.is_none() {
                continue;
            }
            let after_words = after
                && words
                && !p
                    .position
                    .as_deref()
                    .is_some_and(|v| matches!(v.trim(), "absolute" | "fixed"));
            let text = raw_text
                .map(|raw| if after_words { raw } else { raw.trim() })
                .unwrap_or("");
            let size = len(p.font_size.as_ref(), 14.0)
                .unwrap_or(14.0)
                .clamp(6.0, 64.0);
            let margin = p
                .margin
                .as_deref()
                .map_or([0.0; 4], |m| css::sides(&css::resolve_vars(m, vars), size));
            // The words start inside the box's left padding.
            underlay::claim_layout();
            let padding = p
                .padding
                .as_deref()
                .map_or([0.0; 4], |m| css::sides(&css::resolve_vars(m, vars), size));
            let left_frac = pct_value(p.left.as_ref(), vars).unwrap_or(0.0);
            let top_frac = pct_value(p.top.as_ref(), vars).unwrap_or(0.0);
            let left_px = if left_frac != 0.0 {
                0.0
            } else {
                len(p.left.as_ref(), size).unwrap_or(0.0)
            };
            let top_px = if top_frac != 0.0 {
                0.0
            } else {
                len(p.top.as_ref(), size).unwrap_or(0.0)
            };
            let left = len(p.margin_left.as_ref(), size).unwrap_or(margin[3])
                + left_px
                + len(p.padding_left.as_ref(), size).unwrap_or(padding[3]);
            let top = len(p.margin_top.as_ref(), size).unwrap_or(margin[0]) + top_px;
            let (moved, self_frac, scale, rotation) = p.transform.as_deref().map_or(
                (egui::Vec2::ZERO, egui::Vec2::ZERO, 1.0, 0.0),
                |t| {
                    let resolved = css::resolve_vars(t, vars);
                    (
                        translation(&resolved),
                        translate_pcts(&resolved),
                        super::theme_motion::transform_scale(&resolved)
                            .filter(|s| s.is_finite() && *s > 0.0)
                            .unwrap_or(1.0),
                        rotate_rad(&resolved),
                    )
                },
            );
            let weight = p
                .font_weight
                .as_deref()
                .map(|w| css::resolve_vars(w, vars))
                .and_then(|w| match w.trim() {
                    "bold" | "bolder" => Some(700),
                    "normal" => Some(400),
                    n => n.parse::<u16>().ok(),
                })
                .unwrap_or(500);
            let font_family = p
                .font_family
                .as_deref()
                .or(h.style.font_family.as_deref())
                .map(|raw| {
                    let resolved = css::resolve_vars(raw, vars);
                    resolved
                        .trim()
                        .trim_end_matches("!important")
                        .trim()
                        .to_string()
                })
                .filter(|f| !f.is_empty() && !f.eq_ignore_ascii_case("inherit"));
            let own = |s: &crate::luna::dom::Style| {
                s.color
                    .as_deref()
                    .and_then(|c| css::color(&css::resolve_vars(c, vars)))
            };
            let host_color = own(&h.style);
            let color = own(p).or(host_color);
            if text.is_empty() && image_url.is_none() {
                continue;
            }
            if image_url.is_none() && color.is_some_and(|c| c.a() == 0) {
                continue;
            }
            let image_size = [len(p.width.as_ref(), size), len(p.height.as_ref(), size)];
            let fill = p
                .background_color
                .as_deref()
                .and_then(|c| css::color(&css::resolve_vars(c, vars)))
                .filter(|c| c.a() > 0);
            let text_shadow = super::theme_layout::text_shadows(
                p.text_shadow.as_deref().or(h.style.text_shadow.as_deref()),
                vars,
                viewport,
                size,
            );
            let explicit_center_x = p
                .text_align
                .as_deref()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("center"))
                || p.justify_content
                    .as_deref()
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("center"));
            let explicit_center_y = p
                .align_items
                .as_deref()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("center"));
            let has_inset = |v: Option<&String>| {
                v.is_some_and(|raw| {
                    let resolved = css::resolve_vars(raw, vars);
                    let clean = resolved.trim().trim_end_matches("!important").trim();
                    !clean.is_empty() && !clean.eq_ignore_ascii_case("auto")
                })
            };
            let explicit_pos = has_inset(p.left.as_ref())
                || has_inset(p.right.as_ref())
                || has_inset(p.top.as_ref())
                || has_inset(p.bottom.as_ref())
                || left != 0.0
                || top != 0.0;
            // When a theme hides an icon button's native glyph and replaces it
            // with `::before` / `::after` `content`, center the replacement
            // glyph inside the button whenever explicit inset/margin offsets
            // are unset (even when `transform: translate(...)` nudges it).
            let icon_button_center = tag == "button" && !after_words && !words && !explicit_pos;
            out.push(HostLabel {
                key: key.clone(),
                text: text.to_string(),
                image_url,
                image_size,
                offset: egui::vec2(left, top) + moved,
                anchor_frac: egui::vec2(left_frac, top_frac),
                self_frac,
                scale,
                rotation,
                center_x: explicit_center_x || icon_button_center,
                center_y: explicit_center_y || icon_button_center,
                size,
                weight,
                font_family,
                color,
                fill,
                text_shadow,
                after_words,
            });
        }
    }
    out
}

/// Paint a `text-shadow` halo behind a `Shape::Text` (Gaussian 1+6+6 tap ring
/// for soft glows, single offset copy for crisp shadows). Reuses the existing
/// `Arc<Galley>` with zero re-layout.
pub(super) fn text_shadow_shapes(
    base: &egui::epaint::TextShape,
    layers: &[super::theme_layout::TextShadowLayer],
) -> Vec<egui::Shape> {
    const INNER_RING: [(f32, f32); 6] = [
        (1.0, 0.0),
        (0.5, 0.866_025_4),
        (-0.5, 0.866_025_4),
        (-1.0, 0.0),
        (-0.5, -0.866_025_4),
        (0.5, -0.866_025_4),
    ];
    const OUTER_RING: [(f32, f32); 6] = [
        (0.866_025_4, 0.5),
        (0.0, 1.0),
        (-0.866_025_4, 0.5),
        (-0.866_025_4, -0.5),
        (0.0, -1.0),
        (0.866_025_4, -0.5),
    ];
    let fallback = base.override_text_color.unwrap_or(base.fallback_color);
    let mut out = Vec::new();
    // CSS paints the first listed shadow on top, so emit in reverse order.
    for layer in layers.iter().rev() {
        let color = layer.color.unwrap_or(fallback);
        if color.a() == 0 {
            continue;
        }
        let shift = egui::vec2(layer.offset_x, layer.offset_y);
        if layer.blur <= 0.5 {
            let mut copy = base.clone();
            copy.pos += shift;
            copy.override_text_color = Some(color);
            out.push(egui::Shape::Text(copy));
            continue;
        }
        let sigma = (layer.blur * 0.5).min(24.0);
        let r_inner = sigma * 0.65;
        let r_outer = sigma * 1.35;
        let mut emit = |dx: f32, dy: f32, weight: f32| {
            let c = color.gamma_multiply(weight);
            if c.a() == 0 {
                return;
            }
            let mut copy = base.clone();
            copy.pos += shift + egui::vec2(dx, dy);
            copy.override_text_color = Some(c);
            out.push(egui::Shape::Text(copy));
        };
        emit(0.0, 0.0, 0.34);
        for (ux, uy) in INNER_RING {
            emit(ux * r_inner, uy * r_inner, 0.22);
        }
        for (ux, uy) in OUTER_RING {
            emit(ux * r_outer, uy * r_outer, 0.11);
        }
    }
    out
}

fn is_scroll_clip_node(n: &crate::luna::dom::HostNode) -> bool {
    n.scroll.is_some()
        || matches!(
            n.key.as_str(),
            dom_anchors::keys::MAIN
                | dom_anchors::keys::MAIN_CONTENT
                | dom_anchors::keys::QUEUE_PANEL
                | dom_anchors::keys::SIDEBAR
                | dom_anchors::keys::LIST_SCROLL
        )
        || n.key.starts_with("shelf:")
}

fn scroll_clip_for_node(
    tree: &crate::luna::dom::HostTree,
    node_by_key: &HashMap<&str, usize>,
    start_idx: usize,
    vp_rect: Rect,
) -> Rect {
    let mut clip = vp_rect;
    let mut up = tree.nodes[start_idx].parent.as_deref();
    let mut depth = 0;
    while let Some(pk) = up {
        depth += 1;
        if depth > 64 {
            break;
        }
        let Some(&pi) = node_by_key.get(pk) else {
            break;
        };
        let parent = &tree.nodes[pi];
        if is_scroll_clip_node(parent)
            && let Some([px, py, pw, ph]) = parent.rect
            && pw > 0.0
            && ph > 0.0
        {
            clip = clip.intersect(Rect::from_min_size(egui::pos2(px, py), egui::vec2(pw, ph)));
        }
        up = parent.parent.as_deref();
    }
    clip
}

fn node_within_any(
    tree: &crate::luna::dom::HostTree,
    node_by_key: &HashMap<&str, usize>,
    start_idx: usize,
    ancestors: &[&str],
) -> bool {
    let mut cur = Some(start_idx);
    let mut depth = 0;
    while let Some(idx) = cur {
        if ancestors.contains(&tree.nodes[idx].key.as_str()) {
            return true;
        }
        depth += 1;
        if depth > 64 {
            break;
        }
        cur = tree.nodes[idx]
            .parent
            .as_deref()
            .and_then(|pk| node_by_key.get(pk).copied());
    }
    false
}

/// Resolves a host label's `font-family` directly against `State`'s loaded
/// families and egui's installed fonts without re-entering `with()`.
fn resolve_label_font(
    ctx: &egui::Context,
    s: &State,
    family: Option<&str>,
    size: f32,
    weight: u16,
) -> egui::FontId {
    let Some(raw) = family.map(str::trim).filter(|f| !f.is_empty()) else {
        return font_at(size, weight);
    };
    let name = s.element_fonts.get(raw).cloned().or_else(|| {
        pick_family(&css::family_list(raw), &mut |n| {
            s.font_names.iter().any(|known| known == n)
        })
    });
    if let Some(name) = name {
        let w = match weight {
            w if w >= 700 => fastframe_fonts::Weight::Bold,
            w if w >= 600 => fastframe_fonts::Weight::SemiBold,
            w if w >= 500 => fastframe_fonts::Weight::Medium,
            _ => fastframe_fonts::Weight::Regular,
        };
        let regular = egui::FontFamily::Name(name.as_str().into());
        let wanted = if matches!(w, fastframe_fonts::Weight::Regular) {
            regular.clone()
        } else {
            egui::FontFamily::Name(crate::theme::weighted_family(&name, w).into())
        };
        if let Some(found) = ctx.fonts(|f| {
            let has = |fam: &egui::FontFamily| f.definitions().families.contains_key(fam);
            [wanted, regular].into_iter().find(has)
        }) {
            return egui::FontId::new(size, found);
        }
    }
    for candidate in css::family_list(raw) {
        match candidate {
            css::Family::Generic(css::Generic::Monospace) => {
                return egui::FontId::monospace(size);
            }
            css::Family::Generic(css::Generic::SystemUi | css::Generic::Serif) => break,
            _ => {}
        }
    }
    font_at(size, weight)
}

/// Words and `content: url(...)` images themes draw on the app's elements in
/// `::before` / `::after`, positioned with margins, `%` anchoring, centering,
/// scale/rotation transforms, `font-family`, `text-shadow`, and clipped to
/// enclosing scroll containers and overlay layers (Now Playing / floating queue).
fn paint_host_labels(ctx: &egui::Context, s: &mut State) {
    let key = (s.overlay.version, s.frame.viewport);
    if s.labels.as_ref().map(|(v, at, _)| (*v, *at)) != Some(key) {
        let tags: BTreeMap<&str, (&str, bool)> = s.sent.as_ref().map_or_else(BTreeMap::new, |t| {
            t.nodes
                .iter()
                .map(|n| {
                    let words = n.text.as_deref().is_some_and(|t| !t.trim().is_empty());
                    (n.key.as_str(), (&*n.tag, words))
                })
                .collect()
        });
        let list = host_labels(&s.overlay, &tags, &s.vars, s.frame.viewport);
        s.labels = Some((key.0, key.1, list));
    }
    let Some((_, _, labels)) = s.labels.as_ref() else {
        return;
    };
    if labels.is_empty() {
        return;
    }
    let Some(tree) = s.sent.as_ref() else {
        return;
    };
    let text = s
        .theme
        .as_ref()
        .map_or(Color32::WHITE, |(_, _, themed)| themed.text);
    let vp_rect = Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(s.frame.viewport[0].max(1.0), s.frame.viewport[1].max(1.0)),
    );
    let node_by_key: HashMap<&str, usize> = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.key.as_str(), i))
        .collect();
    let np_rect = s
        .frame
        .now_playing
        .as_ref()
        .and_then(|np| np.rect)
        .map(|[x, y, w, h]| Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
    let queue_rect = s
        .frame
        .queue_panel
        .and_then(|(r, _)| r)
        .map(|[x, y, w, h]| Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
    let fullscreen = s.frame.shell.fullscreen;
    let np_open = s.frame.now_playing.is_some();
    let base_painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::new("luna-host-labels"),
    ));
    for l in labels {
        let Some(&idx) = node_by_key.get(l.key.as_str()) else {
            continue;
        };
        let Some([x, y, w, h]) = tree.nodes[idx].rect else {
            continue;
        };
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        let host_rect = Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
        if node_occluded_by_overlay(
            tree,
            &node_by_key,
            idx,
            host_rect,
            fullscreen,
            np_open,
            np_rect,
            queue_rect,
        ) {
            continue;
        }
        let clip = scroll_clip_for_node(tree, &node_by_key, idx, vp_rect);
        if !clip.is_positive() {
            continue;
        }
        let painter = base_painter.with_clip_rect(clip);
        let color = l.color.unwrap_or(text);
        if let Some(url) = l.image_url.as_deref() {
            super::plugin_slots::paint_content_image(
                &painter,
                ctx,
                url,
                color,
                l.image_size,
                l.scale,
                l.rotation,
                |nat| {
                    let unscaled = match l.image_size {
                        [Some(iw), Some(ih)] => egui::vec2(iw, ih),
                        [Some(iw), None] => egui::vec2(iw, iw * nat.y / nat.x),
                        [None, Some(ih)] => egui::vec2(ih * nat.x / nat.y, ih),
                        [None, None] => nat,
                    };
                    let draw_size = unscaled * l.scale;
                    let center_x = if l.after_words {
                        x + w + unscaled.x * 0.5
                    } else if l.center_x && l.anchor_frac.x == 0.0 {
                        x + w * 0.5
                    } else if l.anchor_frac.x != 0.0 {
                        x + w * l.anchor_frac.x + unscaled.x * 0.5
                    } else {
                        x + unscaled.x * 0.5
                    };
                    let center_y = if l.center_y && l.anchor_frac.y == 0.0 {
                        y + h * 0.5
                    } else if l.anchor_frac.y != 0.0 {
                        y + h * l.anchor_frac.y + unscaled.y * 0.5
                    } else if l.offset.y == 0.0 && l.self_frac.y == 0.0 {
                        // Align replaced `content: url(...)` vertically inside a
                        // flex/header host when no explicit vertical offset is set.
                        y + h * 0.5
                    } else {
                        y + unscaled.y * 0.5
                    };
                    let center = egui::pos2(
                        center_x + l.offset.x + draw_size.x * l.self_frac.x,
                        center_y + l.offset.y + draw_size.y * l.self_frac.y,
                    );
                    Rect::from_center_size(center, draw_size)
                },
            );
        }
        if l.text.is_empty() {
            continue;
        }
        let font = resolve_label_font(ctx, s, l.font_family.as_deref(), l.size, l.weight);
        let galley = painter.layout_no_wrap(l.text.clone(), font, color);
        let gsize = galley.size();
        let base_x = if l.after_words {
            x + w
        } else if l.center_x && l.anchor_frac.x == 0.0 {
            x + (w - gsize.x) * 0.5
        } else {
            x + w * l.anchor_frac.x
        };
        let base_y = if l.center_y && l.anchor_frac.y == 0.0 {
            y + (h - gsize.y) * 0.5
        } else {
            y + h * l.anchor_frac.y
        };
        let at = egui::pos2(
            base_x + l.offset.x + gsize.x * l.self_frac.x,
            base_y + l.offset.y + gsize.y * l.self_frac.y,
        );
        // Keep inside the window edge without shifting centered glyphs.
        let at = egui::pos2(at.x.max(4.0), at.y.max(0.0));
        let label_rect = Rect::from_min_size(at, gsize);
        let vis_rect = if l.rotation.abs() > 1e-4 {
            let (s, c) = l.rotation.sin_cos();
            let rw = gsize.x * c.abs() + gsize.y * s.abs();
            let rh = gsize.x * s.abs() + gsize.y * c.abs();
            Rect::from_center_size(label_rect.center(), egui::vec2(rw, rh))
        } else {
            label_rect
        };
        if !vis_rect.expand(4.0).intersects(clip) {
            continue;
        }
        if let Some(fill) = l.fill {
            painter.rect_filled(label_rect.expand2(egui::vec2(3.0, 0.0)), 0.0, fill);
        }
        let mut shape = if l.rotation.abs() > 1e-4 {
            let center = at + gsize * 0.5;
            let rot = egui::emath::Rot2::from_angle(l.rotation);
            let draw_pos = center - rot * (gsize * 0.5);
            let mut ts = egui::epaint::TextShape::new(draw_pos, Arc::clone(&galley), color);
            ts.angle = l.rotation;
            ts
        } else {
            egui::epaint::TextShape::new(at, Arc::clone(&galley), color)
        };
        if !l.text_shadow.is_empty() {
            for sh in text_shadow_shapes(&shape, &l.text_shadow) {
                painter.add(sh);
            }
        }
        shape.fallback_color = text;
        painter.add(egui::Shape::Text(shape));
    }
}

/// Whether a host anchor at `idx` / `host_rect` is covered by an active full-
/// viewport or docked overlay (fullscreen Now Playing, docked Now Playing, or
/// the floating play queue) and must not paint `Order::Middle` labels or
/// outlines over it.
#[expect(clippy::too_many_arguments)]
fn node_occluded_by_overlay(
    tree: &HostTree,
    node_by_key: &HashMap<&str, usize>,
    idx: usize,
    host_rect: Rect,
    fullscreen: bool,
    np_open: bool,
    np_rect: Option<Rect>,
    queue_rect: Option<Rect>,
) -> bool {
    if fullscreen
        && !node_within_any(
            tree,
            node_by_key,
            idx,
            &[
                dom_anchors::keys::NP_FULLSCREEN,
                dom_anchors::keys::NP_FULLSCREEN_VIEW,
                dom_anchors::keys::CONTEXT_MENU,
                dom_anchors::keys::MODAL,
            ],
        )
    {
        return true;
    }
    if np_open
        && !node_within_any(
            tree,
            node_by_key,
            idx,
            &[
                dom_anchors::keys::NOW_PLAYING,
                dom_anchors::keys::NP_FULLSCREEN,
                dom_anchors::keys::NP_FULLSCREEN_VIEW,
                dom_anchors::keys::FOOTER,
                dom_anchors::keys::BAR,
                dom_anchors::keys::QUEUE_PANEL,
                dom_anchors::keys::QUEUE_WRAPPER,
                dom_anchors::keys::CONTEXT_MENU,
                dom_anchors::keys::MODAL,
            ],
        )
        && (node_within_any(
            tree,
            node_by_key,
            idx,
            &[
                dom_anchors::keys::MAIN_CONTAINER,
                dom_anchors::keys::CONTAINER_ROW,
                dom_anchors::keys::SIDEBAR,
                dom_anchors::keys::SIDEBAR_NAV,
                dom_anchors::keys::MAIN,
                dom_anchors::keys::MAIN_CONTENT,
                dom_anchors::keys::SCROLL_SLOT,
                dom_anchors::keys::HEADER,
            ],
        ) || np_rect.is_some_and(|nr| nr.contains_rect(host_rect)))
    {
        return true;
    }
    if let Some(qr) = queue_rect
        && !node_within_any(
            tree,
            node_by_key,
            idx,
            &[
                dom_anchors::keys::QUEUE_PANEL,
                dom_anchors::keys::QUEUE_WRAPPER,
                dom_anchors::keys::FOOTER,
                dom_anchors::keys::BAR,
                dom_anchors::keys::CONTEXT_MENU,
                dom_anchors::keys::MODAL,
            ],
        )
        && qr.contains_rect(host_rect)
    {
        return true;
    }
    false
}

#[cfg(test)]
pub(crate) fn test_node_occluded(
    tree: &HostTree,
    key: &str,
    fullscreen: bool,
    np_open: bool,
    np_rect: Option<Rect>,
    queue_rect: Option<Rect>,
) -> bool {
    let node_by_key: HashMap<&str, usize> = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.key.as_str(), i))
        .collect();
    let Some(&idx) = node_by_key.get(key) else {
        return false;
    };
    let Some([x, y, w, h]) = tree.nodes[idx].rect else {
        return false;
    };
    let host_rect = Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
    node_occluded_by_overlay(
        tree,
        &node_by_key,
        idx,
        host_rect,
        fullscreen,
        np_open,
        np_rect,
        queue_rect,
    )
}

/// Outlines plugins set on the app's elements, drawn over the page round
/// the element's box (clipped to any enclosing scroll container so outlines
/// never bleed over app chrome or Now Playing, honoring `outline-style`,
/// `opacity`, and `transform`). Read once per overlay; nothing is drawn while
/// no rule sets one.
fn paint_host_outlines(ctx: &egui::Context, s: &mut State) {
    let key = (s.overlay.version, s.frame.viewport);
    if s.outlines.as_ref().map(|(v, at, _)| (*v, *at)) != Some(key) {
        let list = host_outlines(&s.overlay, &s.vars, s.frame.viewport);
        s.outlines = Some((key.0, key.1, list));
    }
    let Some((_, _, outlines)) = s.outlines.as_ref() else {
        return;
    };
    if outlines.is_empty() {
        return;
    }
    let Some(tree) = s.sent.as_ref() else {
        return;
    };
    let vp_rect = Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(s.frame.viewport[0].max(1.0), s.frame.viewport[1].max(1.0)),
    );
    let node_by_key: HashMap<&str, usize> = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.key.as_str(), i))
        .collect();
    let np_rect = s
        .frame
        .now_playing
        .as_ref()
        .and_then(|np| np.rect)
        .map(|[x, y, w, h]| Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
    let queue_rect = s
        .frame
        .queue_panel
        .and_then(|(r, _)| r)
        .map(|[x, y, w, h]| Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
    let fullscreen = s.frame.shell.fullscreen;
    let np_open = s.frame.now_playing.is_some();
    // Clone outline specs + resolved rects/clips before calling `box_transform`
    // (which borrows the thread-local state).
    let work: Vec<(HostOutline, Rect, Rect)> = outlines
        .iter()
        .filter_map(|o| {
            let &idx = node_by_key.get(o.key.as_str())?;
            let [x, y, w, h] = tree.nodes[idx].rect?;
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let rect = Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
            if node_occluded_by_overlay(
                tree,
                &node_by_key,
                idx,
                rect,
                fullscreen,
                np_open,
                np_rect,
                queue_rect,
            ) {
                return None;
            }
            let clip = scroll_clip_for_node(tree, &node_by_key, idx, vp_rect);
            clip.is_positive().then_some((o.clone(), rect, clip))
        })
        .collect();
    // Note: `paint_host_outlines` is called with `&mut State`, so compute
    // transforms directly from `s` without re-entering `with()`.
    let base_painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::new("luna-host-outlines"),
    ));
    for (o, mut rect, clip) in work {
        let mut width = o.width;
        let mut offset = o.offset;
        let mut rad = o.radius;
        if let Some(h) = s.overlay.hosts.get(&o.key)
            && h.style.transform.is_some()
        {
            let written = css::resolve_vars(h.style.transform.as_deref().unwrap_or(""), &s.vars);
            let scale = super::theme_motion::transform_scale(&written).unwrap_or(1.0);
            let moved = translation(&written);
            if (scale - 1.0).abs() > 1e-4 || moved != egui::Vec2::ZERO {
                let c = rect.center();
                let new_size = rect.size() * scale;
                rect = Rect::from_center_size(c + moved, new_size);
                width *= scale;
                offset *= scale;
                let sc = |v: u8| (f32::from(v) * scale).clamp(0.0, 255.0).round() as u8;
                rad = egui::CornerRadius {
                    nw: sc(rad.nw),
                    ne: sc(rad.ne),
                    se: sc(rad.se),
                    sw: sc(rad.sw),
                };
            }
        }
        let outline_rect = rect.expand(offset + width / 2.0);
        if !outline_rect.expand(width).intersects(clip) {
            continue;
        }
        let color = if o.opacity < 1.0 {
            o.color.gamma_multiply(o.opacity)
        } else {
            o.color
        };
        if color.a() == 0 {
            continue;
        }
        // An outline follows the box's corners, grown by its offset.
        let grow = |c: u8| {
            (f32::from(c) + offset + width / 2.0)
                .clamp(0.0, 255.0)
                .round() as u8
        };
        let corners = if rad == egui::CornerRadius::ZERO {
            egui::CornerRadius::ZERO
        } else {
            egui::CornerRadius {
                nw: grow(rad.nw),
                ne: grow(rad.ne),
                sw: grow(rad.sw),
                se: grow(rad.se),
            }
        };
        let painter = base_painter.with_clip_rect(clip);
        match o.style {
            anchor_look::BorderStyle::Solid => {
                painter.rect_stroke(
                    outline_rect,
                    corners,
                    egui::Stroke::new(width, color),
                    egui::StrokeKind::Middle,
                );
            }
            anchor_look::BorderStyle::Dashed | anchor_look::BorderStyle::Dotted => {
                let loop_pts = rounded_outline(outline_rect, corners);
                anchor_look::paint_styled_polyline(
                    &painter, &loop_pts, true, width, color, o.style,
                );
            }
            anchor_look::BorderStyle::Double => {
                if width < 3.0 {
                    painter.rect_stroke(
                        outline_rect,
                        corners,
                        egui::Stroke::new(width, color),
                        egui::StrokeKind::Middle,
                    );
                } else {
                    let band = (width / 3.0).floor().max(1.0);
                    let outer_r = rect.expand(offset + width);
                    let grow_outer =
                        |c: u8| (f32::from(c) + offset + width).clamp(0.0, 255.0).round() as u8;
                    let outer_c = if rad == egui::CornerRadius::ZERO {
                        egui::CornerRadius::ZERO
                    } else {
                        egui::CornerRadius {
                            nw: grow_outer(rad.nw),
                            ne: grow_outer(rad.ne),
                            se: grow_outer(rad.se),
                            sw: grow_outer(rad.sw),
                        }
                    };
                    painter.rect_stroke(
                        outer_r,
                        outer_c,
                        egui::Stroke::new(band, color),
                        egui::StrokeKind::Inside,
                    );
                    let inner_r = rect.expand(offset + band);
                    let grow_inner =
                        |c: u8| (f32::from(c) + offset + band).clamp(0.0, 255.0).round() as u8;
                    let inner_c = if rad == egui::CornerRadius::ZERO {
                        egui::CornerRadius::ZERO
                    } else {
                        egui::CornerRadius {
                            nw: grow_inner(rad.nw),
                            ne: grow_inner(rad.ne),
                            se: grow_inner(rad.se),
                            sw: grow_inner(rad.sw),
                        }
                    };
                    painter.rect_stroke(
                        inner_r,
                        inner_c,
                        egui::Stroke::new(band, color),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            anchor_look::BorderStyle::None => {}
        }
    }
}

/// An anchor drawn over the page this frame, showing `r` (a theme's header
/// tab): the pointer there is over it for `:hover`.
pub fn float_host(key: &str, r: Rect) {
    if on() {
        with(|s| s.floats_now.push((key.to_string(), r)));
    }
}

/// `:hover` state and `mousemove` for plugins that use them: the element
/// under the pointer (a plugin element drawn this frame, else the deepest
/// anchor whose rect holds the pointer) and the pointer position, at most
/// ~30 times a second.
fn pointer_events(ctx: &egui::Context, s: &mut State, floats: &[(String, Rect)], scrolling: bool) {
    let under = s.pointer_node.take();
    let node = under.map(|h| h.id);
    let luna = &s.luna;
    if luna.is_none() && !cfg!(test) {
        return;
    }
    let pos = ctx.input(|i| i.pointer.hover_pos());
    let latest_pos = pos.or_else(|| ctx.input(|i| i.pointer.latest_pos()));
    let target = || {
        if let Some(id) = node {
            return DomTarget::Node(id);
        }
        if let Some(key) =
            pos.and_then(|p| float_under(s.sent.as_deref(), &s.sent_levels, floats, p))
        {
            return DomTarget::Host(key);
        }
        let key = pos.and_then(|p| {
            host_at(s.sent.as_deref()?, &s.sent_levels, p, |_| true).map(|n| n.key.clone())
        });
        DomTarget::Host(key.unwrap_or_default())
    };
    let mut hover_target = None;
    if s.overlay.hover {
        let t = target();
        if s.hover_sent.as_ref() != Some(&t) {
            let had_target = matches!(&s.hover_sent, Some(DomTarget::Node(_)))
                || matches!(&s.hover_sent, Some(DomTarget::Host(k)) if !k.is_empty());
            let passive_scroll =
                scrolling && had_target && s.hover_at.is_some_and(|(p, _)| p == pos);
            let wait = if passive_scroll {
                s.hover_at
                    .map(|(_, when)| when.elapsed())
                    .filter(|&e| e < SCROLL_SYNC_THROTTLE)
                    .map(|e| SCROLL_SYNC_THROTTLE - e)
            } else {
                None
            };
            if let Some(wait) = wait {
                ctx.request_repaint_after(wait);
            } else {
                emit(
                    luna,
                    DomEvent {
                        target: t.clone(),
                        kind: "hover".into(),
                        // Where the pointer is, for the events it fires crossing
                        // into the element (`mouseover`, `mouseenter`).
                        data: pos.map_or(serde_json::Value::Null, |p| {
                            let m = ctx.input(|i| i.modifiers);
                            json!({
                                "clientX": p.x, "clientY": p.y, "pageX": p.x, "pageY": p.y,
                                "screenX": p.x, "screenY": p.y, "button": 0, "buttons": 0,
                                "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
                            })
                        }),
                    },
                );
                s.hover_sent = Some(t.clone());
                s.hover_at = Some((pos, Instant::now()));
            }
        }
        hover_target = Some(t);
    }
    // A press held (`:active`): the primary button's press on the element
    // under the pointer and its release.
    if s.overlay.active {
        for (down, happened) in [
            (true, ctx.input(|i| i.pointer.primary_pressed())),
            (false, ctx.input(|i| i.pointer.primary_released())),
        ] {
            if happened {
                let t = if down {
                    hover_target.clone().unwrap_or_else(target)
                } else {
                    DomTarget::Host(String::new())
                };
                emit(
                    luna,
                    DomEvent {
                        target: t,
                        kind: "active".into(),
                        data: json!({ "down": down }),
                    },
                );
            }
        }
    }
    // A right-click anywhere reaches document-level `contextmenu` listeners
    // (element-hider) on the element under the pointer.
    let doc_listens = |kind: &str| {
        s.overlay
            .hosts
            .get("")
            .is_some_and(|h| h.listens.iter().any(|l| l == kind))
    };
    let host_listens = |key: &str, kind: &str| {
        s.overlay
            .hosts
            .get(key)
            .is_some_and(|h| h.listens.iter().any(|l| l == kind))
    };
    if doc_listens("contextmenu")
        && !s.contextmenu_sent
        && node.is_none()
        && let Some(p) = pos
        && ctx.input(|i| i.pointer.secondary_clicked())
    {
        let t = hover_target.clone().unwrap_or_else(target);
        let m = ctx.input(|i| i.modifiers);
        emit(
            luna,
            DomEvent {
                target: t,
                kind: "contextmenu".into(),
                data: json!({
                    "clientX": p.x, "clientY": p.y, "pageX": p.x, "pageY": p.y, "button": 2,
                    "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
                }),
            },
        );
    }
    // A left click no widget sent goes to the element under the pointer
    // when a `click` listener there or up the tree hears it: the page's
    // listeners hear a click on any element, as in a browser (a plugin's
    // menu closing on a click outside it, AltPlay's page closing on a
    // sidebar link). One that may stop it went with its release.
    if !s.click_sent
        && !s.click_heard
        && let Some(p) = pos
        && ctx.input(|i| i.pointer.primary_clicked())
    {
        let t = hover_target.clone().unwrap_or_else(target);
        let heard = doc_listens("click")
            || match &t {
                DomTarget::Host(key) => host_listens(key, "click"),
                DomTarget::Node(_) => false,
            };
        if heard {
            let m = ctx.input(|i| i.modifiers);
            emit(
                luna,
                DomEvent {
                    target: t,
                    kind: "click".into(),
                    data: json!({
                        "clientX": p.x, "clientY": p.y, "pageX": p.x, "pageY": p.y,
                        "button": 0, "buttons": 0, "detail": 1,
                        "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
                    }),
                },
            );
        }
    }
    // Window focus loss mid-drag cancels any active pointer press cleanly.
    let focused_now = ctx.input(|i| i.focused && i.viewport().focused.unwrap_or(true));
    if !focused_now && !s.active_presses.is_empty() {
        let p = latest_pos.unwrap_or_default();
        let m = ctx.input(|i| i.modifiers);
        let cancelled = std::mem::take(&mut s.active_presses);
        let doc_cancel = doc_listens("pointercancel");
        for active in cancelled {
            if active.want_ptr || doc_cancel {
                emit(
                    luna,
                    DomEvent {
                        target: active.target,
                        kind: "pointercancel".into(),
                        data: json!({
                            "clientX": p.x, "clientY": p.y, "pageX": p.x, "pageY": p.y,
                            "button": active.button, "buttons": 0,
                            "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
                        }),
                    },
                );
            }
        }
        s.press_at = None;
    }
    s.window_focused = focused_now;

    // Document-level and per-element `pointerdown` / `mousedown` / `pointerup` /
    // `mouseup` across primary (0), middle (1), and secondary (2) mouse buttons.
    // Active presses are tracked so drag releases outside the pressed element
    // still deliver `pointerup` / `mouseup` to the element that began the drag.
    let doc_ptr = doc_listens("pointerdown") || doc_listens("pointerup");
    let doc_mouse = doc_listens("mousedown") || doc_listens("mouseup");
    let buttons_mask = ctx.input(|i| {
        u8::from(i.pointer.button_down(egui::PointerButton::Primary))
            | (u8::from(i.pointer.button_down(egui::PointerButton::Secondary)) << 1)
            | (u8::from(i.pointer.button_down(egui::PointerButton::Middle)) << 2)
    });
    for (egui_btn, dom_button, btn_bit) in [
        (egui::PointerButton::Primary, 0u8, 1u8),
        (egui::PointerButton::Middle, 1u8, 4u8),
        (egui::PointerButton::Secondary, 2u8, 2u8),
    ] {
        let pressed = ctx.input(|i| i.pointer.button_pressed(egui_btn));
        let released = ctx.input(|i| i.pointer.button_released(egui_btn));
        if pressed && let Some(p) = latest_pos {
            let t = hover_target.clone().unwrap_or_else(target);
            let target_ptr = match &t {
                DomTarget::Node(_) => under.is_some_and(|h| h.pointer_press),
                DomTarget::Host(k) => {
                    !k.is_empty()
                        && (host_listens(k, "pointerdown") || host_listens(k, "pointerup"))
                }
            };
            let target_mouse = match &t {
                DomTarget::Node(_) => under.is_some_and(|h| h.mouse_press),
                DomTarget::Host(k) => {
                    !k.is_empty() && (host_listens(k, "mousedown") || host_listens(k, "mouseup"))
                }
            };
            let want_ptr = doc_ptr || target_ptr;
            let want_mouse = doc_mouse || target_mouse;
            if want_ptr || want_mouse {
                let m = ctx.input(|i| i.modifiers);
                let mut data = json!({
                    "clientX": p.x, "clientY": p.y, "pageX": p.x, "pageY": p.y,
                    "button": dom_button,
                    "buttons": buttons_mask | btn_bit,
                    "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
                });
                if dom_button == 0 {
                    if let Some((key, offset)) = &s.text_point {
                        data["textPoint"] = json!({ "key": key, "offset": offset });
                    }
                    s.press_at = Some(p);
                }
                if want_ptr {
                    emit(
                        luna,
                        DomEvent {
                            target: t.clone(),
                            kind: "pointerdown".into(),
                            data: data.clone(),
                        },
                    );
                }
                if want_mouse {
                    emit(
                        luna,
                        DomEvent {
                            target: t.clone(),
                            kind: "mousedown".into(),
                            data,
                        },
                    );
                }
                s.active_presses.retain(|a| a.button != dom_button);
                s.active_presses.push(ActivePress {
                    button: dom_button,
                    target: t,
                    target_ptr,
                    target_mouse,
                    want_ptr,
                    want_mouse,
                });
            }
        }
        if released {
            let active = s
                .active_presses
                .iter()
                .position(|a| a.button == dom_button)
                .map(|idx| s.active_presses.remove(idx));
            let p = latest_pos.or(s.press_at).unwrap_or_default();
            let hovered_now = pos.map(|_| hover_target.clone().unwrap_or_else(target));
            let (release_target, want_ptr, want_mouse) = if let Some(active) = active {
                let prefer_active = (active.target_ptr || active.target_mouse)
                    && hovered_now.as_ref() != Some(&active.target);
                let rt = if prefer_active {
                    active.target
                } else {
                    hovered_now.unwrap_or(active.target)
                };
                (rt, active.want_ptr, active.want_mouse)
            } else if let Some(t) = hovered_now {
                let target_ptr = match &t {
                    DomTarget::Node(_) => under.is_some_and(|h| h.pointer_press),
                    DomTarget::Host(k) => !k.is_empty() && host_listens(k, "pointerup"),
                };
                let target_mouse = match &t {
                    DomTarget::Node(_) => under.is_some_and(|h| h.mouse_press),
                    DomTarget::Host(k) => !k.is_empty() && host_listens(k, "mouseup"),
                };
                (t, doc_ptr || target_ptr, doc_mouse || target_mouse)
            } else {
                (DomTarget::Host(String::new()), false, false)
            };
            if want_ptr || want_mouse {
                let m = ctx.input(|i| i.modifiers);
                let mut data = json!({
                    "clientX": p.x, "clientY": p.y, "pageX": p.x, "pageY": p.y,
                    "button": dom_button,
                    "buttons": buttons_mask & !btn_bit,
                    "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
                });
                if dom_button == 0 {
                    if let Some((key, offset)) = &s.text_point {
                        data["textPoint"] = json!({ "key": key, "offset": offset });
                    }
                    data["dragged"] = json!(
                        s.press_at
                            .take()
                            .is_some_and(|at| at.distance(p) > DRAG_POINTS)
                    );
                }
                if want_ptr {
                    emit(
                        luna,
                        DomEvent {
                            target: release_target.clone(),
                            kind: "pointerup".into(),
                            data: data.clone(),
                        },
                    );
                }
                if want_mouse {
                    emit(
                        luna,
                        DomEvent {
                            target: release_target,
                            kind: "mouseup".into(),
                            data,
                        },
                    );
                }
            }
        }
    }
    s.text_point = None;
    // Moves go out while a document-level listener wants them (oneko), or
    // to a plugin element under the pointer that listens itself. Only emit
    // the specific move event type(s) that are actually listened for.
    let node_moves = under.is_some_and(|h| h.moves);
    let doc_listens_move = |kind: &str| {
        s.overlay
            .hosts
            .get("")
            .is_some_and(|h| h.listens.iter().any(|l| l == kind))
    };
    let want_pointer = node_moves || doc_listens_move("pointermove");
    let want_mouse = node_moves || doc_listens_move("mousemove");
    if (want_pointer || want_mouse)
        && let Some(p) = pos
    {
        let due = s
            .mouse_sent
            .is_none_or(|(at, when)| at != p && when.elapsed() >= Duration::from_millis(33));
        if due {
            let t = hover_target.unwrap_or_else(target);
            let mut data = json!({
                "clientX": p.x, "clientY": p.y, "pageX": p.x, "pageY": p.y,
                "screenX": p.x, "screenY": p.y, "x": p.x, "y": p.y,
                "movementX": s.mouse_sent.map_or(0.0, |(at, _)| p.x - at.x),
                "movementY": s.mouse_sent.map_or(0.0, |(at, _)| p.y - at.y),
            });
            if let (DomTarget::Node(_), Some(hit)) = (&t, under) {
                let r = hit.rect;
                data["rect"] = json!([r.min.x, r.min.y, r.width(), r.height()]);
            }
            if want_pointer && want_mouse {
                for kind in ["pointermove", "mousemove"] {
                    emit(
                        luna,
                        DomEvent {
                            target: t.clone(),
                            kind: kind.into(),
                            data: data.clone(),
                        },
                    );
                }
            } else {
                let kind = if want_pointer {
                    "pointermove"
                } else {
                    "mousemove"
                };
                emit(
                    luna,
                    DomEvent {
                        target: t,
                        kind: kind.into(),
                        data,
                    },
                );
            }
            s.mouse_sent = Some((p, Instant::now()));
        } else if s.mouse_sent.is_some_and(|(at, _)| at != p) {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }
}

/// Hand an input event to the runtime (and, in tests, keep it).
fn emit(luna: &Option<Luna>, event: DomEvent) {
    #[cfg(test)]
    TEST_EVENTS.with(|e| e.borrow_mut().push(event.clone()));
    if let Some(luna) = luna {
        luna.dom_event(event);
    }
}

#[cfg(test)]
thread_local! {
    static TEST_EVENTS: std::cell::RefCell<Vec<DomEvent>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The input events sent since the last call (tests).
#[cfg(test)]
pub(crate) fn take_test_events() -> Vec<DomEvent> {
    TEST_EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}
/// A plugin element is under the pointer (the first call in a frame is the
/// deepest, as children draw before their parents finish), carrying per-node
/// listener flags for pointer moves and pointer/mouse presses.
pub fn pointer_over_node_flags(
    id: u64,
    rect: Rect,
    moves: bool,
    pointer_press: bool,
    mouse_press: bool,
) {
    if id & super::plugin_slots::MEASURE_ID != 0 {
        return;
    }
    if in_page(|p| {
        if p.pointer_node.is_none() {
            p.pointer_node = Some((id, rect, moves));
        }
    })
    .is_some()
    {
        return;
    }
    with(|s| {
        if s.pointer_node.is_none() {
            s.pointer_node = Some(PointerHit {
                id,
                rect,
                moves,
                pointer_press,
                mouse_press,
            });
        }
    });
}

/// A plugin element is under the pointer (the first call in a frame is the
/// deepest, as children draw before their parents finish). `moves`: it
/// listens for pointer moves itself (star-ratings' hover preview).
pub fn pointer_over_node(id: u64, rect: Rect, moves: bool) {
    pointer_over_node_flags(id, rect, moves, false, false);
}

/// The deepest plugin element under the pointer so far this frame: id,
/// drawn box, listens for moves.
pub fn pointer_node() -> Option<(u64, Rect, bool)> {
    if let Some(n) = in_page(|p| p.pointer_node) {
        return n;
    }
    with(|s| s.pointer_node.map(|h| (h.id, h.rect, h.moves)))
}

/// The last rect the anchor `key` was described with.
pub fn host_rect(key: &str) -> Option<Rect> {
    if IN_PAGE.with(Cell::get) {
        return None;
    }
    with(|s| {
        let [x, y, w, h] = s.sent.as_ref()?.nodes.iter().find(|n| n.key == key)?.rect?;
        Some(Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)))
    })
}

/// The trees differ only in rects.
fn same_but_rects(a: &HostTree, b: &HostTree) -> bool {
    a.viewport == b.viewport
        && a.path == b.path
        && a.laid_out == b.laid_out
        && a.node_rects.len() == b.node_rects.len()
        && a.node_rects
            .iter()
            .zip(&b.node_rects)
            .all(|(x, y)| x.0 == y.0)
        && a.nodes.len() == b.nodes.len()
        && a.nodes.iter().zip(&b.nodes).all(|(x, y)| {
            x.key == y.key
                && x.parent == y.parent
                && x.tag == y.tag
                && x.attrs == y.attrs
                && x.text == y.text
                && x.value == y.value
                && x.rect.is_some() == y.rect.is_some()
        })
}

/// The frames differ only in `player.position` (1 Hz playback clock tick).
/// `frame` is compared as it is, with `position` put back after.
fn only_position_moved(last: &Frame, frame: &mut Frame) -> bool {
    let (Some(was), Some(now)) = (&last.player, &mut frame.player) else {
        return false;
    };
    if was.position == now.position {
        return false;
    }
    let pos = std::mem::replace(&mut now.position, was.position);
    let same = last == frame;
    if let Some(now) = &mut frame.player {
        now.position = pos;
    }
    same
}

/// The frames differ only in the now-playing cover's lean. `frame` is
/// compared as it is, with the lean put back after.
fn only_tilt_moved(last: &Frame, frame: &mut Frame) -> bool {
    let (Some(was), Some(now)) = (&last.now_playing, &mut frame.now_playing) else {
        return false;
    };
    if was.tilt == now.tilt {
        return false;
    }
    let tilt = std::mem::replace(&mut now.tilt, was.tilt);
    let same = last == frame;
    if let Some(now) = &mut frame.now_playing {
        now.tilt = tilt;
    }
    same
}

/// Whether `next` differs from `last` only because the main area or play queue
/// scrolled (no route, viewport, shell, sidebar, player, now-playing, modal,
/// context menu, or filter change).
fn same_but_scroll(last: &Frame, next: &Frame) -> bool {
    let scrolled = last.main_scroll != next.main_scroll
        || (!last.queue_rows.is_empty()
            && !next.queue_rows.is_empty()
            && last.queue_rows.first().map(|r| r.rect) != next.queue_rows.first().map(|r| r.rect));
    if !scrolled {
        return false;
    }
    let same_page_head = match (&last.page, &next.page) {
        (Some(a), Some(b)) => {
            a.page_id == b.page_id
                && a.test == b.test
                && a.title == b.title
                && a.filter.as_ref().map(|f| &f.value) == b.filter.as_ref().map(|f| &f.value)
                && a.settings.is_some() == b.settings.is_some()
                && a.credits.is_some() == b.credits.is_some()
        }
        (None, None) => true,
        _ => false,
    };
    last.viewport == next.viewport
        && last.path == next.path
        && last.light == next.light
        && last.reduced_motion == next.reduced_motion
        && last.shell == next.shell
        && last.sidebar == next.sidebar
        && last.player == next.player
        && last.now_playing == next.now_playing
        && last.queue_title == next.queue_title
        && last.queue_header_buttons == next.queue_header_buttons
        && last.queue_panel == next.queue_panel
        && last.queue_sidebar == next.queue_sidebar
        && last.context_menu == next.context_menu
        && last.modal == next.modal
        && last.under_now_playing == next.under_now_playing
        && last.node_rects == next.node_rects
        && same_page_head
}

/// The trees have the same anchors in the same boxes (what `:hover` is
/// worked out from), whatever their text and attributes.
fn same_boxes(a: &HostTree, b: &HostTree) -> bool {
    a.nodes.len() == b.nodes.len()
        && a.nodes
            .iter()
            .zip(&b.nodes)
            .all(|(x, y)| x.key == y.key && x.rect == y.rect)
}

/// TIDAL's `location.pathname` for a page.
pub fn tidal_path(page: &Page) -> String {
    // The same paths the gate gives TIDAL's router actions.
    crate::plugins::gate::page_path(page)
}

fn page_root(page: &Page) -> dom_anchors::Page {
    let (id, test) = match page {
        Page::LikedSongs | Page::TopSongs => ("mycollection_tracks", Some("my-tracks-page")),
        Page::Albums => ("mycollection_albums", None),
        Page::Artists => ("mycollection_artists", None),
        Page::Playlists => ("mycollection_playlists", None),
        Page::Mixes => ("mycollection_mixes", None),
        Page::Videos => ("mycollection_videos", None),
        Page::Downloaded => ("mycollection_downloaded", None),
        Page::SaveForLater => ("mycollection_save_for_later", None),
        Page::Purchases => ("mycollection_purchases", None),
        Page::Uploads => ("your_uploads", None),
        Page::Home => ("home", None),
        // TIDAL's search results box; KoreanSearch puts its section first in it.
        Page::Search => ("search", Some("search-results-top")),
        Page::Album(_) => ("album", None),
        Page::AlbumCredits(_) => ("album_credits", None),
        Page::Playlist(_) => ("playlist", None),
        Page::Artist(_) => ("artist", None),
        Page::Mix(_) | Page::Radio(_) => ("mix", None),
        Page::ArtistTopTracks(_) => ("artist_top_tracks", None),
        Page::ArtistSection(..) => ("artist_section", None),
        Page::Feed => ("feed", None),
        Page::Shelf(_) if *page == super::explore::page() => ("explore", None),
        Page::Shelf(_) => ("view", None),
        Page::Queue => ("queue", None),
        Page::Settings => ("settings", None),
        // TidaLuna's own settings page.
        Page::Plugins => {
            return dom_anchors::Page {
                page_id: Some("settings".into()),
                ..dom_anchors::Page::default()
            };
        }
        Page::Profile(_) => ("profile", None),
        Page::MyActivity | Page::TopArtists => ("my_activity", None),
        #[allow(unreachable_patterns)]
        _ => ("page", None),
    };
    dom_anchors::Page {
        page_id: Some(id.into()),
        test: test.map(str::to_string),
        feed: matches!(page, Page::Home),
        ..dom_anchors::Page::default()
    }
}

// ---- Notes from the views -------------------------------------------------

/// Note something about this frame (skipped while Luna is off).
#[inline]
pub fn note(f: impl FnOnce(&mut Frame)) {
    if on() {
        with(|s| f(&mut s.frame));
    }
}

/// The rect of a player bar part.
#[inline]
pub fn player_part(part: PlayerPart, r: Rect) {
    note(|f| {
        if let Some(p) = f.player.as_mut() {
            p.rects[part as usize] = rect(r);
        }
    });
}

/// The page's `h1` (`title` painted in `r`), with the slots after it.
/// Returns where the run of title and plugin elements ends: TIDAL's own
/// controls after the title (the collection's "...") move along by what
/// plugins put there, as in its flex row (LuckyLP's shuffle sits between
/// "Albums" and "...").
///
/// `alone`: nothing follows the title in the page (a grid page), so what
/// plugins append to the page itself belongs beside it too.
pub fn page_title(ui: &mut egui::Ui, title: &str, r: Rect, alone: bool) -> f32 {
    if !on() {
        return r.right();
    }
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.title = Some(title.to_string());
            p.title_rect = rect(r);
        }
    });
    // The elements follow the title with no gap of their own (their
    // margins make it): in TIDAL "..." moves right by exactly the width of
    // what LuckyLP inserts.
    let mut x = r.right();
    // A collection page's title is its header's only element: what
    // follows it is the header's.
    let mut anchors = vec![
        (dom_anchors::keys::PAGE_TITLE, Position::Append),
        (dom_anchors::keys::PAGE_TITLE, Position::After),
        (dom_anchors::keys::PAGE_TITLE_HEADER, Position::Append),
    ];
    if alone {
        anchors.push((dom_anchors::keys::PAGE, Position::Append));
    }
    for (key, position) in anchors {
        if let Some(used) = super::plugin_slots::at(
            ui,
            key,
            position,
            egui::pos2(x, r.center().y),
            egui::Align2::LEFT_CENTER,
        ) {
            x = used.right();
        }
    }
    x
}

/// Artist links with the names plugins wrote over their DOM links (a
/// translation, uwu-ifier), `key(i)` being the `i`th link's anchor; the
/// links themselves unchanged while no plugin touched them.
/// Zero-allocation scratch-key lookup for track-row artist names: borrows
/// `artists` directly with no heap allocations unless a plugin rewrites or
/// hides an artist link.
pub fn row_artist_names<'a>(
    artists: &'a [crate::api::models::ArtistRef],
    list: &str,
    index: usize,
) -> Cow<'a, [crate::api::models::ArtistRef]> {
    if !on() {
        return Cow::Borrowed(artists);
    }
    let mut changed = false;
    for (i, a) in artists.iter().enumerate() {
        if with_row_artist_key(list, index, i, |k| {
            hidden(k) || matches!(text(k, &a.name), Cow::Owned(_))
        }) {
            changed = true;
            break;
        }
    }
    if !changed {
        return Cow::Borrowed(artists);
    }
    artist_names(artists, |i| {
        dom_anchors::keys::row_cell(list, index, &format!("artist:{i}"))
    })
}

pub fn artist_names<'a>(
    artists: &'a [crate::api::models::ArtistRef],
    key: impl Fn(usize) -> String,
) -> Cow<'a, [crate::api::models::ArtistRef]> {
    if !on() {
        return Cow::Borrowed(artists);
    }
    let written: Vec<Option<String>> = artists
        .iter()
        .enumerate()
        .map(|(i, a)| match text(&key(i), &a.name) {
            Cow::Owned(name) => Some(name),
            Cow::Borrowed(_) => None,
        })
        .collect();
    // An artist link a plugin hid (`display: none`) is not listed.
    let gone: Vec<bool> = (0..artists.len()).map(|i| hidden(&key(i))).collect();
    if written.iter().all(Option::is_none) && !gone.contains(&true) {
        return Cow::Borrowed(artists);
    }
    Cow::Owned(
        artists
            .iter()
            .zip(written)
            .zip(gone)
            .filter(|(_, gone)| !gone)
            .map(|((a, name), _)| {
                let mut a = a.clone();
                if let Some(name) = name {
                    a.name = name;
                }
                a
            })
            .collect(),
    )
}

/// The page's `h1` as a plugin left it (a translation, uwu-ifier), else
/// `native`. The anchor keeps the native title ([`page_title`]).
pub fn page_title_text(native: &str) -> Cow<'_, str> {
    // A title a plugin hid shows no words.
    if shown(dom_anchors::keys::PAGE_TITLE) != Shown::Drawn {
        return Cow::Borrowed("");
    }
    text(dom_anchors::keys::PAGE_TITLE, native)
}

/// An album or playlist header: its `_dataContainer_` and, when it has one,
/// the meta line (its box and its words') with the release date.
/// `badge`: the album's quality badge on that line, where drawn, and its
/// tier (`max`, `high`, `low`).
pub fn page_header(
    data: Rect,
    meta: Option<(Rect, Rect, &str)>,
    badge: Option<(Rect, &'static str)>,
) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.data = rect(data);
            p.meta = meta.map(|(r, words, date)| dom_anchors::MetaLine {
                rect: rect(r),
                words: rect(words),
                release_date: date.to_string(),
                badge: badge.map(|(r, tier)| dom_anchors::MetaBadge {
                    rect: rect(r),
                    tier,
                }),
            });
        }
    });
}

/// A header's meta line before the release date's was drawn at `pos`
/// (an album's "20 TRACKS (1:16:10)"): its count's words and, after them,
/// the length's in brackets, each with its box.
pub fn page_meta_count(pos: egui::Pos2, galley: &egui::Galley) {
    if !on() {
        return;
    }
    let words = galley.text();
    let part = |from: usize, to: usize| {
        let at = |i: usize| galley.pos_from_cursor(egui::text::CCursor::new(i));
        rect(at(from).union(at(to)).translate(pos.to_vec2()))
    };
    let chars = words.chars().count();
    let (count, time) = match words.rfind(" (") {
        Some(at) => {
            let split = words[..at].chars().count();
            (
                (words[..at].to_string(), part(0, split)),
                Some((words[at + 1..].to_string(), part(split + 1, chars))),
            )
        }
        None => ((words.to_string(), part(0, chars)), None),
    };
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.meta_counts.push(dom_anchors::MetaCount {
                rect: rect(Rect::from_min_size(pos, galley.size())),
                count,
                time,
            });
        }
    });
}

/// An album's or playlist's details box was drawn in `r` (a theme's box
/// round the title, byline and meta lines).
pub fn page_detail(r: Rect) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.detail = rect(r);
        }
    });
}

/// The album header's quality badge's words (TIDAL's `Max`, `High`, `Low`
/// for `tier`, or a plugin's), in capitals as TIDAL's sheet sets them, and
/// whether a plugin hid it.
pub fn page_quality_words(tier: &str) -> (String, bool) {
    let native = dom_anchors::MetaBadge {
        tier: match tier {
            "max" => "max",
            "high" => "high",
            _ => "low",
        },
        ..Default::default()
    }
    .words();
    let key = dom_anchors::keys::PAGE_QUALITY;
    (text(key, native).to_uppercase(), hidden(key))
}

/// The compact header pinned over an album, playlist or mix once its big
/// header has scrolled away (TIDAL's `_smallHeader_`).
pub fn page_small_header(bar: Rect) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.small_header = rect(bar);
        }
    });
}

/// The page's filter field, with the text typed so far.
pub fn page_filter(r: Rect, value: &str) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.filter = Some(dom_anchors::FilterInput {
                rect: rect(r),
                value: value.to_string(),
            });
        }
    });
}

/// Paints what a theme made of the anchor `key` (a box it styles) in `r`,
/// under the content drawn after: its solid fill, its gradients and borders
/// (corners as the theme rounds them, else `native`). False while no theme
/// styles the box, so nothing is drawn and the native look stays.
pub fn paint_themed_box(ui: &egui::Ui, key: &str, r: Rect, native: egui::CornerRadius) -> bool {
    // Styled, not merely listed: a plugin listening on `window` or for
    // events on the page lists every host (discord-utils' socket,
    // star-ratings and AltPlay hid the filter field's outline).
    let styled = |h: &HostOverride| !h.style.is_empty() || h.before.is_some() || h.after.is_some();
    if host(key, |h, _| styled(h).then_some(())).is_none() {
        return false;
    }
    if let Some(look) = anchor_look(key) {
        paint_look(ui, key, &look, r, native);
    }
    true
}

/// An outer `box-shadow` round `r`, outside it only, as a browser draws
/// one: a see-through box (the cotton candy family's glass card and track
/// Paints an outer `box-shadow` layer with full `f32` offset, blur, and spread
/// using the analytical GPU shader (with smooth CPU fallback).
pub(super) fn paint_outer_shadow_layer(
    painter: &egui::Painter,
    r: Rect,
    corner: egui::CornerRadius,
    layer: &super::theme_layout::BoxShadowLayer,
    opacity: f32,
) {
    if let Some(shape) = outer_shadow_layer_shape(r, corner, layer, opacity) {
        painter.add(shape);
    }
}

/// Shape for an outer `box-shadow` layer with full `f32` offset, blur, and spread.
pub(crate) fn outer_shadow_layer_shape(
    r: Rect,
    corner: egui::CornerRadius,
    layer: &super::theme_layout::BoxShadowLayer,
    opacity: f32,
) -> Option<egui::Shape> {
    super::shadow_shader::outer_shape(r, corner, layer, opacity)
}

/// list) shows the page through it, never its own shadow. Full colour over
/// the spread, then fading out across the blur.
fn paint_outer_shadow(
    painter: &egui::Painter,
    r: Rect,
    corner: egui::CornerRadius,
    shadow: egui::epaint::Shadow,
) {
    if super::shadow_shader::available() {
        let layer = super::theme_layout::BoxShadowLayer {
            offset_x: f32::from(shadow.offset[0]),
            offset_y: f32::from(shadow.offset[1]),
            blur: f32::from(shadow.blur),
            spread: f32::from(shadow.spread),
            color: shadow.color,
            inset: false,
        };
        paint_outer_shadow_layer(painter, r, corner, &layer, painter.opacity());
        return;
    }
    if let egui::Shape::Vec(rings) = outer_shadow_shape(r, corner, shadow) {
        for ring in rings {
            painter.add(ring);
        }
    }
}

/// [`paint_outer_shadow`]'s shape, for a panel that lays it under itself
/// (egui's own frame shadow also lies under the panel's inside, which
/// shows through a see-through card).
pub(crate) fn outer_shadow_shape(
    r: Rect,
    corner: egui::CornerRadius,
    shadow: egui::epaint::Shadow,
) -> egui::Shape {
    if super::shadow_shader::available() {
        let layer = super::theme_layout::BoxShadowLayer {
            offset_x: f32::from(shadow.offset[0]),
            offset_y: f32::from(shadow.offset[1]),
            blur: f32::from(shadow.blur),
            spread: f32::from(shadow.spread),
            color: shadow.color,
            inset: false,
        };
        return super::shadow_shader::outer_shape(r, corner, &layer, 1.0)
            .unwrap_or(egui::Shape::Noop);
    }
    outer_shadow_shape_f32(
        r,
        [
            f32::from(corner.nw),
            f32::from(corner.ne),
            f32::from(corner.se),
            f32::from(corner.sw),
        ],
        shadow,
    )
}

/// [`outer_shadow_shape`] with sub-pixel corner radii (`[nw, ne, se, sw]`) and
/// a continuous shared-vertex concentric ring mesh so small circular boxes
/// (`width: 2px; border-radius: 50%`) cast smooth round glows without integer
/// radius quantization or seams between rings.
pub(crate) fn outer_shadow_shape_f32(
    r: Rect,
    corner: [f32; 4],
    shadow: egui::epaint::Shadow,
) -> egui::Shape {
    let offset = egui::vec2(f32::from(shadow.offset[0]), f32::from(shadow.offset[1]));
    let (blur, spread) = (f32::from(shadow.blur), f32::from(shadow.spread));
    let depth = spread + blur;
    if (depth <= 0.0 && offset == egui::Vec2::ZERO) || shadow.color.a() == 0 {
        return egui::Shape::Noop;
    }
    let mut rings = Vec::new();
    // The rings go outward from the shadow's own box. What a moved shadow's
    // box shows past the casting box lies inside them.
    let edge = if spread > 0.0 || blur <= 0.0 {
        1.0
    } else {
        0.5
    };
    let band = shadow_band_f32(r, corner, offset, shadow.color, edge, blur);
    if !band.is_empty() {
        rings.push(egui::Shape::mesh(band));
    }
    let r = r.translate(offset);
    if depth <= 0.0 {
        return egui::Shape::Vec(rings);
    }
    let outline = if blur <= 0.0 && corner.iter().all(|&c| c <= 0.0) {
        vec![
            (r.left_top(), egui::vec2(-1.0, -1.0)),
            (r.right_top(), egui::vec2(1.0, -1.0)),
            (r.right_bottom(), egui::vec2(1.0, 1.0)),
            (r.left_bottom(), egui::vec2(-1.0, 1.0)),
        ]
    } else {
        outline_with_ways_out_f32(r, corner)
    };
    if outline.len() < 3 {
        return egui::Shape::Vec(rings);
    }
    let mut ds: Vec<f32> = if blur <= 0.0 {
        vec![0.0, spread]
    } else {
        let steps = (depth / 1.5).ceil().clamp(6.0, 32.0) as usize;
        let mut out = Vec::with_capacity(steps + 2);
        for k in 0..=steps {
            out.push(depth * k as f32 / steps as f32);
        }
        if spread > 0.0 && spread < depth {
            out.push(spread);
            out.sort_by(|a, b| a.total_cmp(b));
            out.dedup_by(|a, b| (*a - *b).abs() < 0.05);
        }
        out
    };
    if ds.len() < 2 {
        ds = vec![0.0, depth];
    }
    let coverage = |d: f32| -> f32 {
        if blur <= 0.0 {
            1.0
        } else if d <= spread {
            // Inside the spread box the blur still softens it, as CSS blurs
            // the spread box by a Gaussian of half the blur radius.
            normal_cdf((spread - d) / (blur / 2.0))
        } else {
            let t = ((d - spread) / blur.max(1.0)).clamp(0.0, 1.0);
            0.5 * (1.0 - t) * (1.0 - t)
        }
    };
    let n = outline.len() as u32;
    let mut mesh = egui::Mesh::default();
    mesh.vertices.reserve(ds.len() * outline.len());
    mesh.indices.reserve((ds.len() - 1) * outline.len() * 6);
    for &d in &ds {
        let col = shadow.color.gamma_multiply(coverage(d));
        for &(p, out) in &outline {
            mesh.colored_vertex(p + out * d, col);
        }
    }
    for k in 0..(ds.len() - 1) as u32 {
        let inner = k * n;
        let outer = (k + 1) * n;
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.add_triangle(inner + i, outer + i, outer + j);
            mesh.add_triangle(inner + i, outer + j, inner + j);
        }
    }
    rings.push(egui::Shape::mesh(mesh));
    egui::Shape::Vec(rings)
}

/// The standard normal distribution's share below `x` (Abramowitz and
/// Stegun's 7.1.26 for `erf`, within 1.5e-7).
fn normal_cdf(x: f32) -> f32 {
    let z = f64::from(x) / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z.abs());
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erf = 1.0 - poly * (-z * z).exp();
    let erf = if z < 0.0 { -erf } else { erf };
    (0.5 * (1.0 + erf)) as f32
}

/// The rounded outline of `r`, clockwise from its left edge's top, with the
/// way out at each point (`corner` is `[nw, ne, se, sw]` in points).
fn outline_with_ways_out_f32(r: Rect, corner: [f32; 4]) -> Vec<(egui::Pos2, egui::Vec2)> {
    /// Steps along a corner's quarter circle.
    const ARC: u16 = 8;
    let max_r = (r.width().min(r.height()) / 2.0).max(0.0);
    let at = |radius: f32, left: bool, top: bool, start: f32| {
        let radius = radius.clamp(0.0, max_r);
        let x = if left {
            r.left() + radius
        } else {
            r.right() - radius
        };
        let y = if top {
            r.top() + radius
        } else {
            r.bottom() - radius
        };
        (0..=ARC).map(move |i| {
            let a = (start + f32::from(i) / f32::from(ARC)) * std::f32::consts::FRAC_PI_2;
            let out = egui::vec2(a.cos(), a.sin());
            (egui::pos2(x, y) + out * radius, out)
        })
    };
    at(corner[0], true, true, 2.0)
        .chain(at(corner[1], false, true, 3.0))
        .chain(at(corner[2], false, false, 0.0))
        .chain(at(corner[3], true, false, 1.0))
        .collect()
}

/// What of a moved shadow's box lies past the casting box `r`: the outline
/// swept along `offset`. `edge` is the shadow's strength on its box's edge;
/// it grows inward across `blur`, as [`outer_shadow_shape`]'s rings fall off
/// outward, and only the sides the shadow moves towards have any.
fn shadow_band_f32(
    r: Rect,
    corner: [f32; 4],
    offset: egui::Vec2,
    color: Color32,
    edge: f32,
    blur: f32,
) -> egui::Mesh {
    let mut band = egui::Mesh::default();
    if offset == egui::Vec2::ZERO {
        return band;
    }
    let ink = |depth: f32| {
        let t = if blur > 0.0 {
            (depth.max(0.0) / blur).min(1.0)
        } else {
            1.0
        };
        color.gamma_multiply(1.0 - (1.0 - edge) * (1.0 - t) * (1.0 - t))
    };
    let outline = outline_with_ways_out_f32(r, corner);
    let far = color.gamma_multiply(edge);
    for (i, &(a, a_out)) in outline.iter().enumerate() {
        let (b, b_out) = outline[(i + 1) % outline.len()];
        let (a_depth, b_depth) = (a_out.dot(offset), b_out.dot(offset));
        if a_depth <= 0.001 && b_depth <= 0.001 {
            continue;
        }
        let base = band.vertices.len() as u32;
        band.colored_vertex(a, ink(a_depth));
        band.colored_vertex(b, ink(b_depth));
        // A little past the shadow's edge, under the first ring's own soft
        // edge, or a pale line shows between them.
        band.colored_vertex(b + offset + b_out * 0.25, far);
        band.colored_vertex(a + offset + a_out * 0.25, far);
        band.add_triangle(base, base + 1, base + 2);
        band.add_triangle(base, base + 2, base + 3);
    }
    band
}

/// A theme's inset `box-shadow` on anchor `key` (its look's glow), inside
/// the box `r`: for a box painted by its own part rather than through its
/// look (the sidebar's card), over its fill and layers, under what it holds.
///
/// The boxes nested in it paint their backgrounds over it, as CSS paints
/// a child over its parent's inset shadow: an opaque one hides the glow
/// (Sugarcoat's opaque pink `aside#sidebar` over its wrapper's white
/// `inset 0 0 6em`), a see-through one lets that much of it through.
pub fn paint_glow(ui: &egui::Ui, key: &str, r: Rect, corner: egui::CornerRadius) {
    let Some(look) = anchor_look(key) else {
        return;
    };
    if !look.has_inset_shadow() {
        return;
    }
    underlay::claim_border_of(key);
    let through = nested(key)
        .iter()
        .filter_map(|k| fill(k))
        .map(|c| 1.0 - f32::from(c.a()) / 255.0)
        .product::<f32>();
    if through <= 0.0 {
        return;
    }
    let opacity = ui.painter().opacity() * through;
    let mut painted_any = false;
    for layer in look.box_shadows.iter().rev().filter(|l| l.inset) {
        painted_any = true;
        paint_inset_shadow_layer(ui.painter(), r, corner, layer, opacity);
    }
    if !painted_any && let Some((color, blur, spread)) = look.glow {
        paint_inset_glow_at(ui.painter(), r, corner, color, blur, spread, opacity);
    }
}

/// Paints a single inset `box-shadow` layer inside `r` via the analytical GPU
/// rounded-box shadow shader (or smooth per-vertex-alpha `Mesh` fallback).
pub(super) fn paint_inset_shadow_layer(
    painter: &egui::Painter,
    r: Rect,
    corner: egui::CornerRadius,
    layer: &super::theme_layout::BoxShadowLayer,
    opacity: f32,
) {
    if let Some(shape) = super::shadow_shader::inset_shape(r, corner, layer, opacity) {
        painter.add(shape);
    }
}

/// An inset `box-shadow` inside `r` at explicit `opacity`: delegates to the
/// single-quad analytical GPU rounded-box shadow shader (with smooth CPU mesh
/// fallback when OpenGL is unavailable).
pub(super) fn paint_inset_glow_at(
    painter: &egui::Painter,
    r: Rect,
    corner: egui::CornerRadius,
    color: Color32,
    blur: f32,
    spread: f32,
    opacity: f32,
) {
    let layer = super::theme_layout::BoxShadowLayer {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: blur.max(0.0),
        spread,
        color,
        inset: true,
    };
    paint_inset_shadow_layer(painter, r, corner, &layer, opacity);
}

/// The page's filter pill is drawn in `r`: paints a theme's box for it
/// (`._container_080b5dc._contentFilter_2d85a1d`, the cotton candy
/// family's tinted pill) and says whether a theme styled it, so the native
/// outline is left out.
pub fn filter_box(ui: &egui::Ui, r: Rect) -> bool {
    if !on() {
        return false;
    }
    let key = dom_anchors::keys::PAGE_FILTER_BOX;
    // Rules that reach the box without painting one (a font, a text
    // colour: Meteor Night, Minimalist Black, Giorgeous) leave TIDAL's own
    // outline (TIDAL 2.46.0, captured: its 1-point 10 % white frame under
    // them).
    paint_themed_box(ui, key, r, egui::CornerRadius::same(12))
        && (paints_box(key) || fill(key).is_some())
}

/// The top and bottom border widths a theme gives the page's filter pill
/// together: TIDAL's pill is its 40-point field inside a 1-point border
/// (42 in all), and a theme's border changes its height (the cotton candy
/// family's `border: 0 !important` leaves it 40). `None` where no theme
/// sets one.
pub fn filter_box_borders() -> Option<f32> {
    host(dom_anchors::keys::PAGE_FILTER_BOX, |h, vars| {
        if let Some(v) = h.style.border_width.as_deref() {
            let v = css::resolve_vars(v, vars);
            let v = v.trim().trim_end_matches("!important").trim();
            let lengths: Vec<f32> = css::words(v)
                .iter()
                .filter_map(|w| css::border_length(w, 14.0, [0.0, 0.0]))
                .collect();
            return match lengths.as_slice() {
                [a] | [a, _] => Some(2.0 * a),
                [t, _, b, ..] => Some(t + b),
                [] => None,
            };
        }
        let v = css::resolve_vars(h.style.border.as_deref()?, vars);
        Some(css::border(&v).map_or(0.0, |(w, _)| 2.0 * w))
    })
}

/// The open play queue panel is drawn in `r` (`over_now_playing` while the
/// now-playing view is behind it): gives it TIDAL's side panel anchors and
/// paints a theme's box for it (`._container_b3e8f28`: the cotton candy
/// family's tinted glass, radiant-lyrics' darkening). Whether a theme
/// styled it, so the native fill, border and shadow are left out.
pub fn queue_panel(ui: &egui::Ui, r: Rect, over_now_playing: bool) -> bool {
    if !on() {
        return false;
    }
    note(|f| f.queue_panel = Some((rect(r), over_now_playing)));
    underlay::part_painted(ui, dom_anchors::keys::QUEUE_WRAPPER);
    paint_themed_box(
        ui,
        dom_anchors::keys::QUEUE_PANEL,
        r,
        egui::CornerRadius::same(12),
    )
}

/// TIDAL's own grey glass on the play queue panel survived a theme's rules
/// (see [`HostOverride::glass`]): the theme's own fill lies under it.
/// A theme takes the anchor's backdrop filter away (`backdrop-filter:
/// none`): what lies behind the box shows through it unblurred.
pub fn backdrop_cleared(key: &str) -> bool {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.backdrop_filter.as_deref()?, vars);
        let v = v.trim().trim_end_matches("!important").trim();
        v.eq_ignore_ascii_case("none").then_some(())
    })
    .is_some()
}

pub fn queue_glass() -> bool {
    host(dom_anchors::keys::QUEUE_PANEL, |h, _| h.glass.then_some(())).is_some()
}

/// TIDAL's sidebar divider under a theme: `._sidebarWrapper_2f256ce::after
/// { background: var(--market-core-divider-20-dark-mode-color) }`, which
/// TIDAL 2.47.0 sets to `#ffffff14` on its dark-mode root whatever palette
/// a theme gives the app. The theme's own colour for that token where it
/// sets one. `None` while Luna is off.
pub fn sidebar_divider() -> Option<Color32> {
    if !on() {
        return None;
    }
    let own = root_token("--market-core-divider-20-dark-mode-color");
    Some(own.unwrap_or(Color32::from_white_alpha(0x14)))
}

/// TIDAL's `--market-core-text-10-color` for Market headings and icons:
/// white on TIDAL's own dark surfaces unless a theme overrides the token
/// with a readable colour, else the palette's primary text colour.
pub fn market_text(palette: &crate::theme::Palette) -> Color32 {
    if palette.tidal_dark() {
        root_token("--market-core-text-10-color")
            .filter(|c| c.a() > 0)
            .and_then(|c| readable_text(c, Color32::TRANSPARENT, palette.window))
            .unwrap_or(Color32::WHITE)
    } else {
        palette.text
    }
}

/// The colour a theme the user applied gives TIDAL's root token `name`
/// (`--market-core-text-20-color`), `None` where it leaves it to TIDAL.
pub fn root_token(name: &str) -> Option<Color32> {
    if !on() {
        return None;
    }
    with(|s| {
        let v = s.overlay.vars.get(name)?;
        let v = css::resolve_vars(v, &s.overlay.vars);
        css::color(v.trim().trim_end_matches("!important").trim())
    })
}

/// The play queue's fill under a theme that sets TIDAL's root
/// `--wave-color-solid-base-fill` and leaves its window black (Rose Pine,
/// the Catppuccin flavours): TIDAL 2.43.2 still reads that token for its
/// side panel, a third of the way from it to a mid grey (measured on
/// TIDAL running Rose Pine and Catppuccin Mocha, Macchiato and Frappe:
/// black gives TIDAL's own rgb(22, 22, 22)). `None` without such a token.
pub fn token_queue_fill() -> Option<Color32> {
    if !on() {
        return None;
    }
    let base = with(|s| {
        let v = s.overlay.vars.get("--wave-color-solid-base-fill")?;
        css::color(&css::resolve_vars(v, &s.overlay.vars))
    })?;
    Some(queue_fill_from(base))
}

/// An album's header art under a theme that sets TIDAL's base tokens: TIDAL
/// 2.47.0 multiplies the cover by `linear-gradient(var(--wave-color-
/// opacity-base-fill-thick), var(--wave-color-solid-base-fill))`
/// (`._dataContainer_66f4f40::before { background-blend-mode: multiply }`),
/// so the Catppuccin flavours' navy tints it where TIDAL's own tokens (60 %
/// black to black) darken it. The colours the cover is multiplied by at the
/// box's top and foot; `None` while no theme sets either token.
pub fn album_art_multiply() -> Option<(Color32, Color32)> {
    if !on() {
        return None;
    }
    with(|s| {
        let o = &s.overlay;
        let read = |k: &str| {
            o.vars
                .get(k)
                .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
        };
        let (top, foot) = (
            read("--wave-color-opacity-base-fill-thick"),
            read("--wave-color-solid-base-fill"),
        );
        if top.is_none() && foot.is_none() {
            return None;
        }
        // Over the cover, a layer of colour `c` multiplied in keeps
        // `1 - a + a * c` of it, channel by channel.
        let keep = |c: Color32| {
            let [r, g, b, a] = c.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0);
            let k = |x: f32| ((1.0 - a + a * x) * 255.0).round() as u8;
            Color32::from_rgb(k(r), k(g), k(b))
        };
        Some((
            keep(top.unwrap_or(Color32::from_black_alpha(153))),
            keep(foot.unwrap_or(Color32::BLACK)),
        ))
    })
}

/// [`album_art_multiply`] for a playlist's header art: TIDAL 2.47.0's
/// `._dataContainer_9f47346::before` multiplies the cover by
/// `linear-gradient(color-mix(in sRGB, var(--market-core-fill-black-color)
/// 40%, transparent), var(--market-core-fill-black-color))`: Sunken Tidal's
/// `rgb(30, 30, 30)` keeps the cover a grey's worth at the box's foot, where
/// TIDAL's own black ends it. `None` while no theme sets the colour.
pub fn playlist_art_multiply() -> Option<(Color32, Color32)> {
    if !on() {
        return None;
    }
    with(|s| {
        let o = &s.overlay;
        let v = o.vars.get("--market-core-fill-black-color")?;
        let v = css::resolve_vars(v, &o.vars);
        let c = css::color(v.trim().trim_end_matches("!important").trim())?;
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        // A layer of `c` at `alpha` multiplied over the cover keeps
        // `1 - a + a * c` of it, channel by channel.
        let at = |alpha: f32| {
            let a = f32::from(a) / 255.0 * alpha;
            let k = |x: u8| ((1.0 - a + a * f32::from(x) / 255.0) * 255.0).round() as u8;
            Color32::from_rgb(k(r), k(g), k(b))
        };
        Some((at(0.4), at(1.0)))
    })
}

/// The words of a list's heading row where a theme gives their token:
/// TIDAL colours them `var(--wave-color-opacity-contrast-fill-thick)`
/// (`._trackcells-sort_`), as it is (Sugarcoat's black). Tidalfast's own 60 %
/// of the text colour else.
pub fn list_heading_ink() -> Option<Color32> {
    on().then(|| {
        with(|s| {
            let o = &s.overlay;
            let token = o.vars.get("--wave-color-opacity-contrast-fill-thick")?;
            css::color(&css::resolve_vars(token, &o.vars))
        })
    })?
}

/// A library row's fill under the pointer and while its page is open, as
/// TIDAL 2.47.0's own rules give them whatever the theme's colours are:
/// `._contentItem_:hover { background-color: var(--market-core-surface-10-
/// color) }` (#141414 in dark mode, white in light) and `._contentItem_.
/// _selected_ { background-color: var(--market-core-fill-30-color) }`
/// (white at 15 % in dark mode, black at 15 % in light), or the values a
/// theme gives those tokens. TIDAL's mode is the app's, not the theme
/// palette's: a theme that paints the sidebar pink keeps dark mode's white
/// veil on the open playlist (measured on TIDAL running TidalCustomTheme,
/// Sugarcoat and Sunken Tidal). `None` while Luna is off.
pub fn library_row_fills() -> Option<(Color32, Color32)> {
    if !on() {
        return None;
    }
    Some(with(|s| {
        let light = s.frame.light;
        let vars = &s.overlay.vars;
        let mode = if light { "light" } else { "dark" };
        let token = |name: &str| {
            [
                format!("--market-core-{name}-color"),
                format!("--market-core-{name}-{mode}-mode-color"),
            ]
            .iter()
            .find_map(|k| css::color(&css::resolve_vars(vars.get(k)?, vars)))
        };
        let hover = token("surface-10").unwrap_or(if light {
            Color32::WHITE
        } else {
            Color32::from_rgb(0x14, 0x14, 0x14)
        });
        let selected = token("fill-30").unwrap_or(if light {
            Color32::from_black_alpha(38)
        } else {
            Color32::from_white_alpha(38)
        });
        (hover, selected)
    }))
}

/// The document's own fill under a theme: TIDAL 2.46.0's `body {
/// background: var(--wave-color-solid-base-fill) }`, as the theme sets
/// the token (Catppuccin Mocha's `#1e1e2e`). It shows where no box of the
/// app paints over the window: round the play queue, whose column `main`
/// (TIDAL's black page) does not reach. `None` without a theme or the
/// token, and while the main container paints a background of its own over
/// the body (the cotton candy family's).
pub fn body_fill() -> Option<Color32> {
    if !on() {
        return None;
    }
    with(|s| {
        let o = &s.overlay;
        let container = o
            .hosts
            .get(dom_anchors::keys::MAIN_CONTAINER)
            .is_some_and(|h| {
                has_bg_image(h.style.background_image.as_deref())
                    || style_color(&h.style, |s| s.background_color.as_ref(), &s.vars)
                        .is_some_and(|c| c.a() > 0)
            });
        if container
            || o.page.background_color.is_some()
            || has_bg_image(o.page.background_image.as_deref())
        {
            return None;
        }
        let v = o.vars.get("--wave-color-solid-base-fill")?;
        css::color(&css::resolve_vars(v, &o.vars))
    })
    .filter(|c| c.a() > 0)
}

/// What lies round the open play queue, where TIDAL's `main` (the page,
/// filled `page` here) stops: [`body_fill`], else what lies behind `main`
/// in TIDAL: the main container's fill, else the document's (`html`,
/// `body`, `#wimp`), else TIDAL's black, where that is not the page's own
/// colour (TIDAL 2.46.0 under Sunken Tidal, whose tokens make the page
/// grey: its queue's glass lies over black there, 23, not over grey).
/// `None` without a theme, and where the main container's picture or
/// gradient lies under the page.
pub fn queue_column_fill(page: Color32) -> Option<Color32> {
    if !on() {
        return None;
    }
    if let Some(body) = body_fill() {
        return Some(body);
    }
    let behind = with(|s| {
        let o = &s.overlay;
        if let Some(h) = o.hosts.get(dom_anchors::keys::MAIN_CONTAINER) {
            if has_bg_image(h.style.background_image.as_deref()) {
                return None;
            }
            if let Some(c) = style_color(&h.style, |s| s.background_color.as_ref(), &s.vars)
                .filter(|c| c.a() > 0)
            {
                return Some(c);
            }
        }
        if has_bg_image(o.page.background_image.as_deref()) {
            return None;
        }
        style_color(&o.page, |s| s.background_color.as_ref(), &s.vars)
            .filter(|c| c.a() > 0)
            .or_else(|| {
                let main_themed = o.hosts.get(dom_anchors::keys::MAIN).is_some_and(|h| {
                    style_color(&h.style, |s| s.background_color.as_ref(), &s.vars)
                        .is_some_and(|c| c.a() > 0)
                });
                main_themed.then_some(Color32::BLACK)
            })
    })?;
    (behind != page).then_some(behind)
}

/// The volume popup's fill under a theme: TIDAL fills it with
/// `--wave-color-solid-base-brighter` (Rose Pine's `#26233a`, Black Glow's
/// black, Tidal Light's `#eaebeb`). `None` without a theme or the token.
pub fn token_popup_fill() -> Option<Color32> {
    if !on() {
        return None;
    }
    with(|s| {
        let v = s.overlay.vars.get("--wave-color-solid-base-brighter")?;
        css::color(&css::resolve_vars(v, &s.overlay.vars))
    })
    .filter(|c| c.a() > 0)
    .map(Color32::to_opaque)
}

/// Whether TIDAL's shade over the page above the bar is drawn: TIDAL's own
/// `._player_8c80ae6::before` (a gradient from clear to black at 15 %
/// from 80 points above the bar to 12 below it), unless a theme hides that
/// box or gives it a background of its own (the cotton candy family's
/// `display: none`, Tidal TUI's `background: transparent`).
pub fn footer_shade() -> bool {
    host(dom_anchors::keys::FOOTER, |h, _| {
        let b = h.before.as_ref()?;
        let gone = b.hidden()
            || b.background_color.is_some()
            || b.background_image.is_some()
            || b.opacity
                .as_deref()
                .and_then(|o| o.trim().parse::<f32>().ok())
                .is_some_and(|o| o <= 0.0);
        Some(!gone)
    })
    .unwrap_or(true)
}

/// TIDAL's frosted chip under the back and forward arrows
/// (`div._container_bb78f1d { background:
/// var(--frosted-glass-floating-surface) }`): a theme's value of the token
/// (Tidal Light's `#dbdbdb59`), or TIDAL's own `#282828bf` under a theme
/// that leaves it, light or dark. Without a theme, the palette's chip.
pub fn frosted_chip(palette: &Palette) -> Color32 {
    let token = on()
        .then(|| {
            with(|s| {
                let v = s.overlay.vars.get("--frosted-glass-floating-surface")?;
                css::color(&css::resolve_vars(v, &s.overlay.vars))
            })
        })
        .flatten();
    match token {
        Some(c) => c,
        None if palette.themed => Color32::from_rgba_unmultiplied(40, 40, 40, 191),
        None => palette.chip(),
    }
}

/// The words TIDAL colours with `--wave-color-solid-contrast-fill` itself,
/// not with the body's colour: a track row's (its title and time, where no
/// rule names them) and a menu's. Measured in TIDAL with themes that set
/// the token apart from `--wave-color-text-main`: Mocha Blue's rows and
/// menu words are its blue while its body is lavender, Black Glow's rows
/// its 77 % white, Cotton Candy Nights' row its pink. `None` without a
/// theme that sets the token, or where it would not read over `under`.
pub fn token_contrast_text(under: Color32) -> Option<Color32> {
    if !on() {
        return None;
    }
    with(|s| {
        let v = s.overlay.vars.get("--wave-color-solid-contrast-fill")?;
        css::color(&css::resolve_vars(v, &s.overlay.vars))
    })
    .filter(|c| c.a() > 0)
    .and_then(|c| readable_text(c, Color32::TRANSPARENT, under))
    .or_else(|| {
        // A theme that darkens `--wave-color-text-main` or sets an unreadable
        // `--wave-color-solid-contrast-fill` without styling an unstyled dark
        // surface (`#2d2d2d`) keeps readable contrast over `under`.
        with(|s| {
            let contrast = s
                .overlay
                .vars
                .get("--wave-color-solid-contrast-fill")
                .and_then(|v| css::color(&css::resolve_vars(v, &s.overlay.vars)))
                .filter(|c| c.a() > 0);
            let text_main = s
                .overlay
                .vars
                .get("--wave-color-text-main")
                .and_then(|v| css::color(&css::resolve_vars(v, &s.overlay.vars)))
                .filter(|c| c.a() > 0);
            let unreadable = contrast
                .is_some_and(|c| readable_text(c, Color32::TRANSPARENT, under).is_none())
                || (contrast.is_none()
                    && text_main
                        .is_some_and(|c| readable_text(c, Color32::TRANSPARENT, under).is_none()));
            unreadable
                .then(|| {
                    readable_text(Color32::WHITE, Color32::TRANSPARENT, under)
                        .or_else(|| readable_text(Color32::BLACK, Color32::TRANSPARENT, under))
                })
                .flatten()
        })
    })
}

/// The colour of a context menu's words that TIDAL draws in its contrast
/// token (the heading's title, a submenu's heading), as the token stands
/// in the menu: a theme may set it on `._contextMenu_` alone (Cotton Candy
/// Nights' black over its pink gradient, where its root keeps white), or
/// name the title in a rule. Read off the menu title's stand-in; where
/// that is just the root's token, [`token_contrast_text`] over `under`.
fn menu_surface(under: Color32) -> Color32 {
    host(dom_anchors::keys::THEME_MENU, |h, vars| {
        style_color(&h.style, |s| s.background_color.as_ref(), vars)
            .filter(|c| c.a() > 0)
            .or_else(|| {
                h.before
                    .as_ref()
                    .and_then(|b| style_color(b, |s| s.background_color.as_ref(), vars))
                    .filter(|c| c.a() > 0)
            })
    })
    .or_else(|| host(dom_anchors::keys::THEME_MENU_BOX, pill_fill).filter(|c| c.a() > 0))
    .map_or(under, |c| opaque_over(c, opaque(under)))
}

pub fn menu_words(under: Color32) -> Option<Color32> {
    if !on() {
        return None;
    }
    let surface = menu_surface(under);
    let scoped = host(dom_anchors::keys::THEME_MENU_TITLE, |h, vars| {
        style_color(&h.style, |s| s.color.as_ref(), vars)
    })
    .filter(|c| c.a() > 0)
    .and_then(|c| readable_text(c, Color32::TRANSPARENT, surface));
    let root = with(|s| {
        let v = s.overlay.vars.get("--wave-color-solid-contrast-fill")?;
        css::color(&css::resolve_vars(v, &s.overlay.vars))
    });
    match scoped {
        Some(c) if Some(c) != root => Some(c),
        _ => token_contrast_text(surface),
    }
}

/// The colour of a menu row's words where the row has no anchor of its
/// own (a row opening a submenu, a submenu's rows): a theme's rule for
/// TIDAL's `span._actionTextInner_` (Cotton Candy Nights'
/// `color: black !important`, as its other rows take), else
/// [`menu_words`].
pub fn menu_row_words(under: Color32) -> Option<Color32> {
    if !on() {
        return None;
    }
    let surface = menu_surface(under);
    host(dom_anchors::keys::THEME_MENU_TEXT, |h, vars| {
        style_color(&h.style, |s| s.color.as_ref(), vars)
    })
    .filter(|c| c.a() > 0)
    .and_then(|c| readable_text(c, Color32::TRANSPARENT, surface))
    .or_else(|| menu_words(under))
}

/// Paints the fill of a menu row under the pointer in `r` that has no
/// anchor of its own (a row opening a submenu, a submenu's rows, Share's
/// links): the look a theme gives TIDAL's hovered row (its `:hover` rules
/// for `div._actionItem_` and its `button._actionText_`, Solo v2's 8 %
/// white, Tidal Light's greys), read off the hovered row's stand-in put over
/// `r`, else `native_fill` in TIDAL's 9-point corners.
pub fn paint_menu_hover(ui: &egui::Ui, r: Rect, native_fill: Color32) {
    use dom_anchors::keys::{THEME_MENU_HOVER_ROW, THEME_MENU_HOVER_TEXT};
    float_host(THEME_MENU_HOVER_TEXT, r);
    let corner = egui::CornerRadius::same(9);
    paint_part(ui, THEME_MENU_HOVER_ROW, r, corner, native_fill);
    if let Some(look) = anchor_look(THEME_MENU_HOVER_TEXT).filter(|l| l.paints_box()) {
        paint_look(ui, THEME_MENU_HOVER_TEXT, &look, r, corner);
    }
}

/// The colour a theme gives the icons of TIDAL's menu rows: the chevron
/// closing a row that opens a submenu (`chevron`), else a row's leading
/// icon (Share's links). Read off their `use` (Cotton Candy Nights'
/// `._contextMenu_ ._icon_ > use { fill: black }`, Solo v2's 68 % white),
/// else their `svg`. `None` while no theme fills them.
pub fn menu_icon(chevron: bool) -> Option<Color32> {
    use dom_anchors::keys::{
        THEME_MENU_CHEVRON, THEME_MENU_CHEVRON_USE, THEME_MENU_ICON, THEME_MENU_ICON_USE,
    };
    if !on() {
        return None;
    }
    let (glyph, svg) = if chevron {
        (THEME_MENU_CHEVRON_USE, THEME_MENU_CHEVRON)
    } else {
        (THEME_MENU_ICON_USE, THEME_MENU_ICON)
    };
    let fill = |key: &str| {
        host(key, |h, vars| {
            style_color(&h.style, |s| s.fill.as_ref(), vars)
        })
        .filter(|c| c.a() > 0)
    };
    fill(glyph).or_else(|| fill(svg))
}

/// [`token_queue_fill`]'s mix.
pub fn queue_fill_from(base: Color32) -> Color32 {
    let base = base.to_opaque();
    let ch = |c: u8| ((f32::from(c) * 2.0 + 66.0) / 3.0).round() as u8;
    Color32::from_rgb(ch(base.r()), ch(base.g()), ch(base.b()))
}

/// The text colours TIDAL's own rules give its sidebar and play queue
/// while a theme is applied: white names and headings, 55 % white labels
/// and 30 % white for the dimmest, whatever the theme's `--wave-*` tokens
/// say. TIDAL 2.43.2 writes those colours into its sidebar rules rather
/// than taking them from the token ramp: Rose Pine and Catppuccin (root
/// `--wave-color-solid-contrast-fill`, `-contrast-darker`) and the cotton
/// candy family (a dark root `--wave-color-solid-contrast-darker`) leave
/// them white and 55 % white there. Only a theme's rules for TIDAL's
/// market text in that panel recolour them (Tidal Light's
/// `._marketText_1lyag_1` black and `._marketText_1lyag_1._text20_1lyag_291`
/// 70 % black), read off its stand-ins there. Without a theme `palette` is
/// returned as is.
pub fn tidal_panel_text(palette: Palette, panel: SidePanel) -> Palette {
    if !on() {
        return palette;
    }
    let (accent, warning) = match panel {
        SidePanel::Queue => {
            with(|s| queue_playing_colors(&s.overlay, palette.accent, palette.warning))
        }
        SidePanel::Sidebar => (palette.accent, palette.warning),
    };
    // A theme of root tokens alone keeps TIDAL's words but its accent and
    // yellow quality token reach the queue's playing song.
    if !palette.themed {
        return Palette {
            accent,
            warning,
            ..palette
        };
    }
    let viewport = viewport();
    let (text, secondary, dim) = with(|s| {
        let version = s.overlay.version;
        if let Some((v, at, boxes)) = &s.theme_boxes
            && *v == version
            && *at == viewport
            && let Some(roles) = boxes.panel_text[panel as usize]
        {
            return roles;
        }
        let roles = tidal_text_roles(&s.overlay, panel);
        let boxes = match &mut s.theme_boxes {
            Some((v, at, boxes)) if *v == version && *at == viewport => boxes,
            slot => &mut slot.insert((version, viewport, ThemeBoxes::default())).2,
        };
        boxes.panel_text[panel as usize] = Some(roles);
        roles
    });
    Palette {
        text,
        secondary,
        dim,
        accent,
        warning,
        ..palette
    }
}

/// The colours TIDAL gives the play queue's playing song under a theme: a
/// theme's rule for its title that beats TIDAL's own for the playing one
/// (TIDAL's market text there, the cotton candy family's white) overrides
/// both lossless and Max; otherwise the theme's accent and rainbow-yellow
/// tokens apply, which the queue reads whatever the window (Rose Pine's
/// foam, Tidalify's red, Minimalist Black's green, Lunallena's mint). A
/// catch-all `* { color }` (Meteor Night's white) does not beat TIDAL's rule.
fn queue_playing_colors(
    o: &DomOverlay,
    default_accent: Color32,
    default_warning: Color32,
) -> (Color32, Color32) {
    let role = o
        .hosts
        .get(dom_anchors::keys::QUEUE_ROLE_PLAYING)
        .and_then(|h| style_color(&h.style, |s| s.color.as_ref(), &o.vars).filter(|c| c.a() > 0));
    if let Some(color) = role {
        let color = opaque(color);
        return (color, color);
    }
    let var = |name: &str| {
        o.vars
            .get(name)
            .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
            .filter(|c| c.a() > 0)
            .map(opaque)
    };
    (
        var("--wave-color-solid-accent-fill").unwrap_or(default_accent),
        var("--wave-color-solid-rainbow-yellow-fill").unwrap_or(default_warning),
    )
}

/// One of TIDAL's side panels, whose words [`tidal_panel_text`] colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidePanel {
    Sidebar = 0,
    Queue = 1,
}

fn tidal_text_roles(o: &DomOverlay, panel: SidePanel) -> (Color32, Color32, Color32) {
    use dom_anchors::keys;
    let role = |key: &str| {
        let h = o.hosts.get(key)?;
        style_color(&h.style, |s| s.color.as_ref(), &o.vars).filter(|c| c.a() > 0)
    };
    let (text_key, secondary_key) = match panel {
        SidePanel::Sidebar => (keys::SIDEBAR_TEXT, keys::SIDEBAR_SECONDARY),
        SidePanel::Queue => (keys::QUEUE_ROLE_TEXT, keys::QUEUE_ROLE_SECONDARY),
    };
    // TIDAL's white text and its 55 % and 30 % whites, which let the
    // panel's colour show through (`rgba(255, 255, 255, 0.55)` on a nav row),
    // unless the theme's rules colour TIDAL's market text in the panel.
    let text = role(text_key);
    (
        text.unwrap_or(Color32::WHITE),
        role(secondary_key).unwrap_or(Color32::from_white_alpha(140)),
        text.map_or(Color32::from_white_alpha(77), |c| c.gamma_multiply(0.55)),
    )
}

/// Paints a play queue row in `r` (`current` for the playing song's,
/// `hovered` under the pointer): the whole look a theme gives TIDAL's
/// `div._container_aab70e3[data-test=playqueue-item]` in that state (its
/// fill, `:hover` fill, corners, borders, shadows), else the row's own
/// `native_fill` in `native` corners. The hovered row's stand-in is put
/// over it, so the pointer there is over it for `:hover`.
pub fn paint_queue_row(
    ui: &egui::Ui,
    r: Rect,
    current: bool,
    hovered: bool,
    native: egui::CornerRadius,
    native_fill: Color32,
) {
    use dom_anchors::keys::{QUEUE_ROLE_HOVER_ROW, QUEUE_ROLE_PLAYING_ROW, QUEUE_ROLE_ROW};
    let key = if current {
        QUEUE_ROLE_PLAYING_ROW
    } else if hovered {
        QUEUE_ROLE_HOVER_ROW
    } else {
        QUEUE_ROLE_ROW
    };
    if hovered {
        float_host(key, r);
    }
    paint_part(ui, key, r, native, native_fill);
}

/// The colour a theme's rules give TIDAL's queue artist line
/// (`span._artistText_ ._text20_ ._marketText_`, read off its stand-in),
/// whatever the window: Blur's `[class*="_marketText_"] { color: #ffffffee
/// !important }` makes TIDAL 2.46.0's artist names near white on its dark
/// queue. A catch-all `* { color }` does not reach it (TIDAL's own rule
/// for the line). `None` while no theme rule colours the line.
pub fn queue_artist_rule() -> Option<Color32> {
    if !on() {
        return None;
    }
    host(dom_anchors::keys::QUEUE_ROLE_SECONDARY, |h, vars| {
        style_color(&h.style, |s| s.color.as_ref(), vars)
    })
    .filter(|c| c.a() > 0)
}

/// The page's track list is drawn in `r` (all its rows, scrolled or not):
/// paints a theme's panel behind them (the cotton candy family's
/// translucent, bordered `TRACK_LIST` box).
pub fn list_panel(ui: &egui::Ui, r: Rect) {
    if !on() {
        return;
    }
    // A playlist's filter sits inside TIDAL's `div._items_8615603` with
    // the list (TIDAL 2.46.0, captured: the cotton candy family's glass
    // panel runs round both, its padding round them). The filter, drawn
    // first, kept a paint slot under it for the panel.
    let playlist = with(|s| {
        s.frame
            .page
            .as_ref()
            .is_some_and(|p| p.page_id.as_deref() == Some("playlist"))
    });
    let filter = ui
        .data(|d| d.get_temp::<FilterSlot>(egui::Id::new(FILTER_SLOT)))
        .filter(|f| {
            playlist
                && f.pass == ui.ctx().cumulative_pass_nr()
                && f.layer == ui.layer_id()
                && f.rect.bottom() <= r.top() + 1.0
        });
    // TIDAL's panel is the list's module box: its padding and border lie
    // round the list (the cotton candy family's 11.2 and 12.6 inside a
    // 2-point border: the glass 15 points out from the album's songs).
    let key = dom_anchors::keys::LIST_PANEL;
    let pad = anchor_look(key)
        .and_then(|l| l.pad())
        .unwrap_or([0.0; 4])
        .map(|p| p.clamp(0.0, 32.0));
    let border = underlay::quiet(|| outline_sides(key, Color32::TRANSPARENT))
        .map_or([0.0; 4], |(sides, _)| sides.map(|w| w.clamp(0.0, 8.0)));
    // What is inside lies on whole pixels from a moved box's top (see
    // `list_panel_inset`): the box keeps its own place round it.
    let top = anchor_look(key).map_or(pad[0] + border[0], |l| {
        list_panel_inset(ui, pad[0] + border[0], l.moved())
    });
    let round = |inner: Rect| {
        Rect::from_min_max(
            inner.min - egui::vec2(pad[3] + border[3], top),
            inner.max + egui::vec2(pad[1] + border[1], pad[2] + border[2]),
        )
    };
    let panel = match &filter {
        Some(f) => round(f.rect.union(r)),
        None => round(r),
    };
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.list_panel = rect(panel);
        }
    });
    match filter {
        Some(f) => paint_box_into(ui, f.slot, dom_anchors::keys::LIST_PANEL, panel),
        None => {
            paint_themed_box(
                ui,
                dom_anchors::keys::LIST_PANEL,
                panel,
                egui::CornerRadius::ZERO,
            );
        }
    }
    // Its child `div` sits on top of it, as in TIDAL's markup.
    paint_themed_box(
        ui,
        dom_anchors::keys::LIST_PANEL_INNER,
        r,
        egui::CornerRadius::ZERO,
    );
}

/// How far TIDAL's flow moves a page's song list for a theme's rules on
/// the list's module box (`.ALBUM_ITEMS`, `.TRACK_LIST`): the box's own top
/// padding and border lie above the list, and its `transform` moves the box
/// and the list together. Sugarcoat's `translateY(-1.1em)` over
/// `padding-top: 1.4em` and a 2-point border lays its songs 6.2 lower in
/// TIDAL 2.46.0 than with no theme (the parity checker's replay); the
/// cotton candy family's own 11.2 padding under the same move, 2.2 higher.
/// [`list_panel`] lays the box round the list so moved. On a playlist the
/// box also holds the filter field above the list: the field moves so
/// (`above_filter`, asked where the field is laid), and the list with it.
pub fn list_panel_push(ui: &egui::Ui, above_filter: bool) -> f32 {
    let filtered = with(|s| {
        s.frame
            .page
            .as_ref()
            .is_some_and(|p| p.page_id.as_deref() == Some("playlist"))
    });
    if !on() || filtered != above_filter {
        return 0.0;
    }
    let gap = header_module_gap();
    let key = dom_anchors::keys::LIST_PANEL;
    let Some(look) = anchor_look(key) else {
        return gap;
    };
    let pad = look.pad().map_or(0.0, |p| p[0].clamp(0.0, 32.0));
    let border = underlay::quiet(|| outline_sides(key, Color32::TRANSPARENT))
        .map_or(0.0, |(s, _)| s[0].clamp(0.0, 8.0));
    gap + (list_panel_inset(ui, pad + border, look.moved()) + look.translate.y).clamp(-64.0, 64.0)
}

/// TIDAL's `--pageBottomMargin`: the room under each of a page's modules.
const PAGE_BOTTOM_MARGIN: f32 = 48.0;

/// How much farther down than TIDAL's own room a theme's bottom margin on
/// an album's header module (`.ALBUM_HEADER`, 48 under by
/// `--pageBottomMargin`) lays the songs' module after it: Tidalify's
/// `._defaultStyles_a1b9da9 { margin-bottom: 65px !important }` 17.
fn header_module_gap() -> f32 {
    margins(dom_anchors::keys::PAGE_HEADER_MODULE)[2].map_or(0.0, |m| {
        (m - PAGE_BOTTOM_MARGIN).clamp(-PAGE_BOTTOM_MARGIN, 64.0)
    })
}

/// How far below the top of the list's module box what is inside it is
/// drawn: `inset`, its top padding and border. Chromium paints what is
/// inside a box with a `transform` on whole device pixels from the box
/// (the transform keeps the box's own fractional place): under the
/// cotton candy family's `translateY(-1.1em)` the album's songs lie 97.19
/// below the box's top and are painted 97 below it (TIDAL 2.47.0, the
/// parity checker's replay), their lines 0.19 to 0.41 of a pixel from
/// where the layout puts them. A table with a `transform` of its own is
/// its own such box, and keeps its place.
fn list_panel_inset(ui: &egui::Ui, inset: f32, translate: egui::Vec2) -> f32 {
    if translate == egui::Vec2::ZERO || list_inner_shift() != 0.0 {
        return inset;
    }
    let ppp = ui.ctx().pixels_per_point();
    (inset * ppp).round() / ppp
}

/// How far a theme's `transform` moves the songs' table in its module box
/// (`div._tableContainer_556e9aa`, the box's child): the table moves, the
/// box stays (the cotton candy family's `translateY(-1.6em)` on a
/// playlist's table: its header 22.4 nearer the filter field in TIDAL
/// 2.46.0 than the field's 40-point margin keeps it).
pub fn list_inner_shift() -> f32 {
    if !on() {
        return 0.0;
    }
    anchor_look(dom_anchors::keys::LIST_PANEL_INNER).map_or(0.0, |l| l.moved().y.clamp(-64.0, 64.0))
}

const FILTER_SLOT: &str = "plugin-dom-filter-panel-slot";

/// The paint slot a page's filter kept under itself this pass.
#[derive(Clone, Copy)]
struct FilterSlot {
    pass: u64,
    layer: egui::LayerId,
    slot: egui::layers::ShapeIdx,
    rect: Rect,
}

/// A page's filter field is about to be drawn in `r`: keeps a paint slot
/// under it, which [`list_panel`] fills with the list's panel when TIDAL
/// holds the filter in that panel (a playlist's). Call before painting
/// the field.
pub fn filter_panel_slot(ui: &egui::Ui, r: Rect) {
    // Nothing kept while no theme styles the panel: the page draws as
    // without Luna.
    let styled = |h: &HostOverride| !h.style.is_empty() || h.before.is_some() || h.after.is_some();
    if !on()
        || host(dom_anchors::keys::LIST_PANEL, |h, _| {
            styled(h).then_some(())
        })
        .is_none()
    {
        return;
    }
    let slot = ui.painter().add(egui::Shape::Noop);
    let entry = FilterSlot {
        pass: ui.ctx().cumulative_pass_nr(),
        layer: ui.layer_id(),
        slot,
        rect: r,
    };
    ui.data_mut(|d| d.insert_temp(egui::Id::new(FILTER_SLOT), entry));
}

/// [`paint_themed_box`] for anchor `key` in `r`, laid into the paint slot
/// `slot` kept earlier (under what was drawn since).
fn paint_box_into(ui: &egui::Ui, slot: egui::layers::ShapeIdx, key: &str, r: Rect) {
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    let scratch = egui::LayerId::new(
        layer.order,
        egui::Id::new("plugin-dom-box-into")
            .with(layer.id)
            .with(key),
    );
    let scratch_ui = egui::Ui::new(
        ctx.clone(),
        scratch.id,
        egui::UiBuilder::new().layer_id(scratch).max_rect(r),
    );
    paint_themed_box(&scratch_ui, key, r, egui::CornerRadius::ZERO);
    let shapes = ctx.graphics_mut(|g| {
        let list = g.entry(scratch);
        let shapes: Vec<egui::Shape> = list.all_entries().map(|c| c.shape.clone()).collect();
        for i in 0..shapes.len() {
            list.reset_shape(egui::layers::ShapeIdx(i));
        }
        shapes
    });
    ui.painter().set(slot, egui::Shape::Vec(shapes));
}

/// A collection page's grid of cards is the box `r` (all its rows, its
/// padding included): gives it TIDAL's `section._grid_97562f5` anchor and
/// paints the theme's box for it under the cards (the cotton candy
/// family's glass panel). Nothing without a theme rule for it.
pub fn collection_grid(ui: &egui::Ui, r: Rect) {
    if !on() {
        return;
    }
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.grid = rect(r);
        }
    });
    let key = dom_anchors::keys::CARD_GRID;
    if let Some(look) = anchor_look(key) {
        paint_look(ui, key, &look, r, egui::CornerRadius::ZERO);
    }
}

/// What a theme made of a collection page's grid of cards (TIDAL 2.46.0's
/// `section._grid_97562f5`, a `box-sizing: border-box` grid), laid out in
/// a column `room` wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridBox {
    /// Its padding and border, top right bottom left: room inside the box,
    /// round the cards, which narrows them (the cotton candy singles'
    /// `padding: 1.3em .8em .9em 1em` and 2-point border: six 227.6-point
    /// cards across TIDAL's 1475-point grid, not 232).
    pub padding: [f32; 4],
    pub border: [f32; 4],
    /// The box's width: the column's, less its side margins, then its
    /// `max-width` and `min-width` (`%` of the column; the singles'
    /// `calc(100.2% - var(--playQueueWidth) * .85)`: 1474.9 of 1472).
    pub width: f32,
    /// Where the box lies from the column's left and from where the cards
    /// start with no theme: its left margin and its `transform`; down, its
    /// top margin beyond the 36 points of the filter field's bottom margin
    /// it collapses with.
    pub offset: egui::Vec2,
    /// Its `row-gap` and `column-gap` (the `gap` shorthand's), when set.
    pub row_gap: Option<f32>,
    pub column_gap: Option<f32>,
}

impl GridBox {
    /// The grid with no theme: the column's whole width.
    pub fn plain(room: f32) -> Self {
        GridBox {
            padding: [0.0; 4],
            border: [0.0; 4],
            width: room,
            offset: egui::Vec2::ZERO,
            row_gap: None,
            column_gap: None,
        }
    }
}

/// The collection grid's box ([`GridBox`]) in a column `room` wide.
pub fn collection_grid_box(room: f32) -> GridBox {
    let plain = GridBox::plain(room);
    if !on() {
        return plain;
    }
    let key = dom_anchors::keys::CARD_GRID;
    let padding = anchor_look(key)
        .and_then(|look| look.pad())
        .unwrap_or([0.0; 4])
        .map(|p| p.clamp(0.0, 64.0));
    let border = underlay::quiet(|| outline_sides(key, Color32::TRANSPARENT))
        .map_or([0.0; 4], |(sides, _)| sides.map(|w| w.clamp(0.0, 16.0)));
    let viewport = viewport();
    host(key, |h, vars| {
        let s = &h.style;
        let len = |v: Option<&String>, reference: f32| {
            v.and_then(|v| css::length(&css::resolve_vars(v, vars), 14.0, reference, viewport))
                .filter(|n| n.is_finite())
        };
        let [top, right, _, left] =
            super::theme_layout::margins(s, vars, 14.0, viewport).map(|m| m.clamp(-200.0, 200.0));
        let mut width = room - left - right;
        if let Some(max) = len(s.max_width.as_ref(), room) {
            width = width.min(max);
        }
        if let Some(min) = len(s.min_width.as_ref(), room) {
            width = width.max(min);
        }
        underlay::claim_transform();
        let translate = s.transform.as_deref().map_or(egui::Vec2::ZERO, |t| {
            translation(&css::resolve_vars(t, vars))
        });
        let gap = s
            .gap
            .as_deref()
            .map(|g| css::resolve_vars(g, vars))
            .unwrap_or_default();
        let words = css::words(&gap);
        let gap_len = |w: Option<&&str>| {
            w.and_then(|w| css::length(w, 14.0, 0.0, viewport))
                .map(|n| n.clamp(0.0, 200.0))
        };
        let row_gap = len(s.row_gap.as_ref(), 0.0)
            .map(|n| n.clamp(0.0, 200.0))
            .or_else(|| gap_len(words.first()));
        let column_gap = len(s.column_gap.as_ref(), 0.0)
            .map(|n| n.clamp(0.0, 200.0))
            .or_else(|| gap_len(words.get(1).or(words.first())));
        Some(GridBox {
            padding,
            border,
            width: width.clamp(1.0, room * 2.0 + 1.0),
            offset: egui::vec2(left, (top - 36.0).max(0.0)) + translate,
            row_gap,
            column_gap,
        })
    })
    .unwrap_or(GridBox {
        padding,
        border,
        ..plain
    })
}

/// What a theme made of a collection grid's cells (TIDAL 2.46.0's
/// `div._staticCell_d3a8e6a`, each holding a card in the grid's track):
/// the cell's margins, padding, `max-width` and `max-height` and its
/// `transform`, read from the first cell (one rule boxes them all).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellBox {
    pub margins: [f32; 4],
    pub padding: [f32; 4],
    /// `max-width` and `max-height`: lengths, or shares (`%`) of the
    /// track's width and height (negative here: `-0.9` for `90%`).
    pub max_width: Option<f32>,
    pub max_height: Option<f32>,
    pub translate: egui::Vec2,
}

impl CellBox {
    /// The cell's width in a track `track` wide: what its margins leave,
    /// at most its `max-width`.
    pub fn width(&self, track: f32) -> f32 {
        let room = track - self.margins[1] - self.margins[3];
        let max = self
            .max_width
            .map_or(f32::INFINITY, |m| if m < 0.0 { -m * track } else { m });
        room.min(max).max(1.0)
    }

    /// The cell's height in a row `row` tall when its box is `tall`: at
    /// most its `max-height`.
    pub fn height(&self, row: f32, tall: f32) -> f32 {
        let max = self
            .max_height
            .map_or(f32::INFINITY, |m| if m < 0.0 { -m * row } else { m });
        tall.min(max).max(1.0)
    }
}

/// The collection grid's cells' box ([`CellBox`]); `None` while no theme
/// styles them, so the cards fill their tracks as they do with no theme.
pub fn collection_cell_box() -> Option<CellBox> {
    if !on() {
        return None;
    }
    let key = dom_anchors::keys::card_cell(0);
    let look = anchor_look(&key)?;
    let viewport = viewport();
    host(&key, |h, vars| {
        let s = &h.style;
        let share = |v: Option<&String>| {
            let v = css::resolve_vars(v?, vars);
            let v = v.trim().trim_end_matches("!important").trim();
            if let Some(p) = v
                .strip_suffix('%')
                .and_then(|p| p.trim().parse::<f32>().ok())
            {
                return Some(-(p / 100.0).clamp(0.0, 4.0));
            }
            css::length(v, 14.0, 0.0, viewport).filter(|n| n.is_finite() && *n > 0.0)
        };
        Some(CellBox {
            margins: super::theme_layout::margins(s, vars, 14.0, viewport)
                .map(|m| m.clamp(-200.0, 200.0)),
            padding: look.pad().unwrap_or([0.0; 4]).map(|p| p.clamp(0.0, 64.0)),
            max_width: share(s.max_width.as_ref()),
            max_height: share(s.max_height.as_ref()),
            translate: look.moved(),
        })
    })
}

/// A collection grid's cell is drawn at `r`, round the card drawn next:
/// notes it for that card and paints the theme's box for it (the cotton
/// candy singles' glass cells).
pub fn collection_cell(ui: &egui::Ui, r: Rect) {
    if !on() {
        return;
    }
    let mut index = None;
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.next_cell = rect(r);
            index = Some(p.cards.len());
        }
    });
    let Some(index) = index else {
        return;
    };
    let key = dom_anchors::keys::card_cell(index);
    // Every cell is laid out by the first one's box
    // ([`collection_cell_box`]): its padding is applied.
    underlay::claim_layout_of(&key);
    if let Some(look) = anchor_look(&key) {
        paint_look(ui, &key, &look, r, egui::CornerRadius::ZERO);
    }
}

/// What a theme made of a My Collection page's box (TIDAL 2.46.0's
/// `div._defaultStyles_a1b9da9._container_d43f21d`, the page anchor
/// there): the column's width, its top against TIDAL's own 24-point top
/// margin, and its `transform`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageBox {
    pub width: f32,
    pub top: f32,
    pub translate: egui::Vec2,
}

/// The My Collection page's column ([`PageBox`]): `natural` wide with no
/// theme (TIDAL's `max-width: 1472px`), centred in `room` (TIDAL's
/// `main`). A theme's `max-width`, then its `min-width` (which wins), its
/// top margin and its translation (`margin: auto; min-width: calc(96vw -
/// var(--sidebarWidth))`: 1811.5 points of a 1897-point `main`, at its
/// top). `None` off the collection's pages or with no theme rule for it.
pub fn collection_page(natural: f32, room: f32) -> Option<PageBox> {
    if !on() {
        return None;
    }
    let collection = with(|s| {
        s.frame
            .page
            .as_ref()
            .and_then(|p| p.page_id.as_deref())
            .is_some_and(|id| id.starts_with("mycollection_"))
    });
    if !collection {
        return None;
    }
    let viewport = viewport();
    let key = dom_anchors::keys::PAGE;
    let set = margins(key);
    host(key, |h, vars| {
        let s = &h.style;
        let len = |v: Option<&String>| {
            v.and_then(|v| css::length(&css::resolve_vars(v, vars), 14.0, room, viewport))
                .filter(|n| n.is_finite() && *n > 0.0)
        };
        let max = len(s.max_width.as_ref());
        let min = len(s.min_width.as_ref());
        underlay::claim_transform();
        let translate = s.transform.as_deref().map_or(egui::Vec2::ZERO, |t| {
            translation(&css::resolve_vars(t, vars))
        });
        let top = set[0].map_or(0.0, |t| t.clamp(-200.0, 200.0) - 24.0);
        if max.is_none() && min.is_none() && translate == egui::Vec2::ZERO && top == 0.0 {
            return None;
        }
        let mut width = natural;
        if let Some(max) = max {
            width = width.min(max);
        }
        if let Some(min) = min {
            width = width.max(min);
        }
        Some(PageBox {
            width: width.clamp(1.0, room.max(1.0) * 2.0),
            top,
            translate,
        })
    })
}

/// The thumbnail of track row `index` of `list` is drawn in `r`: gives it
/// its anchors and returns what a theme's rules for them ask (corners,
/// filters, opacity, shadows). `None` while no theme styles them.
pub fn row_image(list: &str, index: usize, r: Rect) -> Option<CoverStyle> {
    if !on() {
        return None;
    }
    with(|s| {
        if let Some(row) = last_table(&mut s.frame.lists, list)
            .and_then(|l| l.rows.iter_mut().rev().find(|row| row.index == index))
        {
            row.image_rect = rect(r);
        }
    });
    if let Some(hit) = theme_boxes(|b| b.row_cover.get(list).and_then(|r| r.get(&index)).cloned()) {
        return hit;
    }
    let made = cover_style_uncached(&[
        dom_anchors::keys::row_cell(list, index, "image"),
        dom_anchors::keys::row_cell(list, index, "image-img"),
    ]);
    theme_boxes(|b| {
        b.row_cover
            .entry(list.to_string())
            .or_default()
            .insert(index, made.clone());
    });
    made
}

/// The text colours a theme gives a track row's cells, each `None` where it
/// leaves the cell alone.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowText {
    pub title: Option<Color32>,
    pub artist: Option<Color32>,
    pub album: Option<Color32>,
    pub time: Option<Color32>,
    /// A playlist's Added by cell.
    pub added_by: Option<Color32>,
    /// A playlist's Date added cell.
    pub added: Option<Color32>,
}

/// What a theme colours in a track row's cells (`[id^="titleCell"]`,
/// `[id^="contributionText"]`, `[id^="albumText"]`, `[id^="timeColumn"]`,
/// `[class*=_titleText_]`, `._tableRow_ { color }`), read from the cells'
/// anchors in `list` once per overlay version, `text`/`window` being the
/// palette's: a colour that would not read over the window is left out.
/// `None` while no theme colours them.
pub fn row_text(list: &str, index: usize, window: Color32) -> Option<RowText> {
    if !on() {
        return None;
    }
    if let Some(hit) = theme_boxes(|b| {
        b.row_text
            .get(list)
            .and_then(|rows| rows.get(&index))
            .filter(|(cached_window, _)| *cached_window == window)
            .map(|(_, text)| *text)
    }) {
        return hit;
    }
    // The anchors carry only the declarations written for them, so a colour
    // set on the cell (or the row) is looked for on the way up from the
    // text itself, as a browser inherits it.
    let own = |key: &str| {
        host(key, |h, vars| {
            style_color(&h.style, |s| s.color.as_ref(), vars)
        })
        .filter(|c| c.a() > 0)
    };
    let row = with_row_key(list, index, own);
    let read = |cells: &[&str]| {
        cells
            .iter()
            .find_map(|cell| with_row_cell_key(list, index, cell, own))
            .or(row)
            .and_then(|c| readable_text(c, Color32::TRANSPARENT, window))
    };
    // TIDAL's row itself is in the theme's contrast token, which its title
    // and time take where no rule names them (its artist and album links
    // keep their own colour: Black Glow's stay white).
    let row_token = || token_contrast_text(window);
    let made = RowText {
        title: read(&["title-text", "title-wrap", "title"]).or_else(row_token),
        artist: read(&["artist:0", "artist"]),
        album: read(&["album-link", "album"]),
        time: read(&["duration-time", "duration"]).or_else(row_token),
        added_by: read(&["added-by"]),
        added: read(&["added-time", "date-added"]),
    };
    let made = (made != RowText::default()).then_some(made);
    theme_boxes(|b| {
        if let Some(rows) = b.row_text.get_mut(list) {
            rows.insert(index, (window, made));
        } else {
            b.row_text
                .insert(list.to_string(), HashMap::from([(index, (window, made))]));
        }
    });
    made
}

/// The colour a theme gives the playing row's title (row `index` of
/// `list`), read off the title's own anchor only. TIDAL 2.46.0 draws it
/// through its own rule for the song's quality class
/// (`span._titleText_._textHigh_bbc1075`, the accent token), which a
/// colour set on the row or its cells does not reach (Meteor Night's
/// `* { color }` leaves it TIDAL's cyan) and a rule naming the title does
/// (the cotton candy family's `._textHigh_bbc1075`, Mocha Blue's
/// `[class*="active"]`). `None` while no rule names it: the accent stays.
pub fn playing_title(list: &str, index: usize, window: Color32) -> Option<Color32> {
    if !on() || !has_host_styles() {
        return None;
    }
    with_row_cell_key(list, index, "title-text", |key| {
        host(key, |h, vars| {
            style_color(&h.style, |s| s.color.as_ref(), vars)
        })
    })
    .filter(|c| c.a() > 0)
    .and_then(|c| readable_text(c, Color32::TRANSPARENT, window))
}

/// Cached borders for a track row's virtual-list wrapper boxes (`slot`, `inner`).
pub type RowWrapperBorder = ([f32; 4], Color32, f32, bool);
pub type RowWrapperBorders = [Option<RowWrapperBorder>; 2];
type RowGlyphColors = (Option<Color32>, Option<Color32>);
type RowDecorCache =
    std::collections::HashMap<String, std::collections::HashMap<usize, (Color32, RowDecor)>>;

/// Cached borders of a track row's virtual-list wrapper boxes (`slot` and
/// `inner`), resolved at most once per `(overlay, list, row)` without heap
/// allocation on hit.
pub fn row_wrapper_borders_cached(list: &str, index: usize) -> RowWrapperBorders {
    if !on() || !has_host_styles() {
        return [None; 2];
    }
    if let Some(hit) = theme_boxes(|b| {
        b.row_wrapper_borders
            .get(list)
            .and_then(|rows| rows.get(&index).copied())
    }) {
        return hit;
    }
    let slot = with_row_cell_key(list, index, "slot", box_border)
        .map(|(sides, color, radius)| (sides, color, radius, true));
    let inner = with_row_cell_key(list, index, "inner", box_border)
        .map(|(sides, color, radius)| (sides, color, radius, false));
    let made = [slot, inner];
    theme_boxes(|b| {
        if let Some(rows) = b.row_wrapper_borders.get_mut(list) {
            rows.insert(index, made);
        } else {
            b.row_wrapper_borders
                .insert(list.to_string(), HashMap::from([(index, made)]));
        }
    });
    made
}

/// Cached corners of a track row's hover/picked fill (`index-col`, `image-col`,
/// `title`, `context`), resolved once per `(overlay, list, row)`.
pub fn row_fill_corners_cached(list: &str, index: usize) -> egui::CornerRadius {
    if !on() || !has_host_styles() {
        return egui::CornerRadius::same(5);
    }
    if let Some(hit) = theme_boxes(|b| {
        b.row_fill_corners
            .get(list)
            .and_then(|rows| rows.get(&index).copied())
    }) {
        return hit;
    }
    let corner = |r: Option<f32>| r.map_or(5, |r| r.clamp(0.0, 255.0).round() as u8);
    let first = corner(
        with_row_cell_key(list, index, "index-col", radius)
            .or_else(|| with_row_cell_key(list, index, "image-col", radius))
            .or_else(|| with_row_cell_key(list, index, "title", radius)),
    );
    let last = corner(with_row_cell_key(list, index, "context", radius));
    let made = egui::CornerRadius {
        nw: first,
        sw: first,
        ne: last,
        se: last,
    };
    theme_boxes(|b| {
        if let Some(rows) = b.row_fill_corners.get_mut(list) {
            rows.insert(index, made);
        } else {
            b.row_fill_corners
                .insert(list.to_string(), HashMap::from([(index, made)]));
        }
    });
    made
}

/// Cached `(icon_fill, button_color)` for a track row action glyph (`menu`,
/// `add`, `favorite`), resolved once per `(overlay, list, row, name)`.
pub fn row_glyph_cached(
    list: &str,
    index: usize,
    name: &'static str,
) -> (Option<Color32>, Option<Color32>) {
    if !on() || !has_host_styles() {
        return (None, None);
    }
    if let Some(hit) = theme_boxes(|b| {
        b.row_glyph
            .get(list)
            .and_then(|rows| rows.get(&(index, name)).copied())
    }) {
        return hit;
    }
    let icon = with_row_cell_suffix_key(list, index, name, "-icon", |k| icon_fill(k, k));
    let btn = if icon.is_some() {
        None
    } else {
        with_row_cell_key(list, index, name, color)
    };
    let made = (icon, btn);
    theme_boxes(|b| {
        if let Some(rows) = b.row_glyph.get_mut(list) {
            rows.insert((index, name), made);
        } else {
            b.row_glyph
                .insert(list.to_string(), HashMap::from([((index, name), made)]));
        }
    });
    made
}

/// Cached per-row paint decoration (fill, inset edge, outline sides, border
/// image, hidden) resolved once per `(overlay, list, row)` instead of re-parsing
/// CSS vars and gradients on every scroll frame.
#[derive(Clone, Debug, Default)]
pub struct RowDecor {
    pub fill: Option<Color32>,
    pub inset_edge: Option<(f32, Color32)>,
    pub outline: Option<([f32; 4], Color32)>,
    pub border_image: Option<Arc<super::theme_gradient::Angled>>,
    pub hidden: bool,
}

/// Cached row decoration (`fill`, `inset_edge`, `outline_sides`, `border_image`,
/// `hidden`) for `row:<list>:<index>`.
pub fn row_decor_cached(list: &str, index: usize, accent: Color32) -> RowDecor {
    if !on() || !has_host_styles() {
        return RowDecor::default();
    }
    if let Some(hit) = theme_boxes(|b| {
        b.row_decor
            .get(list)
            .and_then(|rows| rows.get(&index))
            .filter(|(a, _)| *a == accent)
            .map(|(_, d)| d.clone())
    }) {
        if hit.fill.is_some() || hit.outline.is_some() {
            with_row_key(list, index, |key| {
                if hit.fill.is_some() {
                    underlay::claim_fill_of(key);
                }
                if hit.outline.is_some() {
                    underlay::claim_border_of(key);
                }
            });
        }
        return hit;
    }
    let made = with_row_key(list, index, |key| {
        let fill = fill(key);
        let inset_edge = inset_edge(key);
        let outline = outline_sides(key, accent);
        let border_image = if outline.is_some() {
            border_image(key)
        } else {
            None
        };
        let hidden = hidden(key);
        RowDecor {
            fill,
            inset_edge,
            outline,
            border_image,
            hidden,
        }
    });
    theme_boxes(|b| {
        if let Some(rows) = b.row_decor.get_mut(list) {
            rows.insert(index, (accent, made.clone()));
        } else {
            b.row_decor.insert(
                list.to_string(),
                HashMap::from([(index, (accent, made.clone()))]),
            );
        }
    });
    made
}

// Reusable thread-local scratch buffer for building `row:<list>:<index>` and
// `row:<list>:<index>:<cell>` anchor keys without allocating a `String` per lookup.
thread_local! {
    static ROW_KEY_SCRATCH: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

pub fn with_row_key<R>(list: &str, index: usize, f: impl FnOnce(&str) -> R) -> R {
    use std::fmt::Write as _;
    let mut buf = ROW_KEY_SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    buf.clear();
    let _ = write!(buf, "row:{list}:{index}");
    let out = f(&buf);
    ROW_KEY_SCRATCH.with(|s| *s.borrow_mut() = buf);
    out
}

pub fn with_row_cell_key<R>(list: &str, index: usize, cell: &str, f: impl FnOnce(&str) -> R) -> R {
    use std::fmt::Write as _;
    let mut buf = ROW_KEY_SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    buf.clear();
    let _ = write!(buf, "row:{list}:{index}:{cell}");
    let out = f(&buf);
    ROW_KEY_SCRATCH.with(|s| *s.borrow_mut() = buf);
    out
}

fn with_row_cell_suffix_key<R>(
    list: &str,
    index: usize,
    cell: &str,
    suffix: &str,
    f: impl FnOnce(&str) -> R,
) -> R {
    use std::fmt::Write as _;
    let mut buf = ROW_KEY_SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    buf.clear();
    let _ = write!(buf, "row:{list}:{index}:{cell}{suffix}");
    let out = f(&buf);
    ROW_KEY_SCRATCH.with(|s| *s.borrow_mut() = buf);
    out
}

fn with_row_artist_key<R>(
    list: &str,
    index: usize,
    artist_idx: usize,
    f: impl FnOnce(&str) -> R,
) -> R {
    use std::fmt::Write as _;
    let mut buf = ROW_KEY_SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    buf.clear();
    let _ = write!(buf, "row:{list}:{index}:artist:{artist_idx}");
    let out = f(&buf);
    ROW_KEY_SCRATCH.with(|s| *s.borrow_mut() = buf);
    out
}

/// What a theme made of a row the sidebar draws itself (a navigation row,
/// a library row): its fill (`Some(transparent)` when the theme clears
/// TIDAL's own), corner radius and the colour of its icon and words.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavStyle {
    pub fill: Option<Color32>,
    pub radius: Option<f32>,
    pub color: Option<Color32>,
    /// The colour of a library row's second line.
    pub secondary: Option<Color32>,
    /// The size and weight a theme gives a library row's name (Tidal TUI's
    /// `[class*="title"] { font-weight: var(--font-weight) }`: TIDAL's 500).
    pub title_size: Option<f32>,
    pub title_weight: Option<u16>,
    /// The colour the theme gives a library row's name itself (the cotton
    /// candy family's `#sidebar ._marketText_` rules): it wins over TIDAL's
    /// accent on the playing playlist's name too.
    pub title_color: Option<Color32>,
    /// A theme's rule gives the name the colour around it (`color:
    /// var(--SBTXT)` with no value: `unset`), which TIDAL's accent on the
    /// playing playlist's name does not beat either.
    pub title_inherits: bool,
}

/// A theme's style for the sidebar row anchored at `key` in its current
/// state (the anchor carries `_selected_` while the page is open, and a
/// `:hover` rule shows while the pointer is over it), read once per overlay
/// version. `None` without Luna or a theme rule for the row.
pub fn nav_style(key: &str) -> Option<NavStyle> {
    let mut style = nav_style_now(key)?;
    // A theme's hover fill and words fade in by the row's `transition`.
    let (fill, color) = host(key, |h, _| {
        Some((
            moving(&h.style, "background-color"),
            moving(&h.style, "color"),
        ))
    })
    .unwrap_or((None, None));
    style.fill = host_moved(key, "nav-fill", style.fill, fill, |m| &mut m.colors);
    style.color = host_moved(key, "nav-color", style.color, color, |m| &mut m.colors);
    Some(style)
}

/// [`nav_style`] as the cascade has it now, before transitions.
fn nav_style_now(key: &str) -> Option<NavStyle> {
    if !on() {
        return None;
    }
    // The row's whole look, of which the sidebar's parts read these.
    let look = anchor_look(key)?;
    if look.fill.is_some() {
        look.claim_fill();
    }
    let style = NavStyle {
        fill: look.fill,
        radius: look.corners.map(|c| f32::from(c.nw)),
        color: look.words(),
        ..NavStyle::default()
    };
    (style != NavStyle::default()).then_some(style)
}

/// The box of the "All playlists" heading in a dark sidebar: TIDAL's
/// `background-color: var(--market-core-fill-black-color)`, or a theme's
/// fill. The sidebar is that black with no theme, and a theme that colours
/// the sidebar alone shows a black band there.
pub fn library_heading_box(dark: bool) -> Option<Color32> {
    if !on() || !dark || with(|s| s.overlay.hosts.is_empty()) {
        return None;
    }
    let tidal = with(|s| {
        let v = css::resolve_vars("var(--market-core-fill-black-color, #000)", &s.vars);
        css::colors_in(&v).first().copied()
    })
    .unwrap_or(Color32::BLACK);
    Some(surface(dom_anchors::keys::LIB_HEADING, tidal)).filter(|c| c.a() > 0)
}

/// The "All playlists" heading is drawn in `r`: gives it TIDAL's anchors
/// and returns the colour a theme's rules give its words (the cotton candy
/// family's `[class="_sectionHeader_ca54638"] ._titleText_1d0e44e`), or
/// `around` (the sidebar's words) where a rule leaves it the colour around
/// it (Tidal TUI's `._titleText_1d0e44e { color }` with no value). A colour
/// on the box does not reach the words, which have TIDAL's own (2.47.0,
/// computed). `None` keeps TIDAL's grey, as under Rose Pine.
pub fn library_heading(r: Rect, around: Color32) -> Option<Color32> {
    if !on() {
        return None;
    }
    note(|f| f.sidebar.heading = rect(r));
    let title = dom_anchors::keys::LIB_HEADING_TITLE;
    let inherits = host(title, |h, _| {
        h.style
            .color
            .as_deref()
            .map(|c| c.trim().eq_ignore_ascii_case("inherit"))
    })
    .unwrap_or(false);
    color(title)
        .or_else(|| inherits.then_some(around))
        .filter(|c| c.a() > 0)
}

/// A library row is drawn in `r` (`selected` while its page is open,
/// `playing` while its playlist plays): gives
/// it its anchor and returns what a theme's rules for it ask
/// (`._contentItem_ { background; color }`, its `:hover` and `_selected_`
/// states). `None` while Luna is off or no theme styles the row.
pub fn library_row(r: Rect, selected: bool, playing: bool) -> Option<NavStyle> {
    if !on() {
        return None;
    }
    let mut index = 0;
    note(|f| {
        index = f.sidebar.rows.len();
        f.sidebar.rows.push((rect(r), selected));
        if playing {
            f.sidebar.playing = Some(index);
        }
    });
    let mut style = nav_style(&dom_anchors::keys::lib_row(index)).unwrap_or_default();
    // The theme's colours for the row's name and second line (the cotton
    // candy family's `#sidebar ._marketText_` rules, Sugarcoat's
    // `._marketText_` and `._text20_`) win over the row's.
    style.title_color = nav_style(&dom_anchors::keys::lib_row_title(index)).and_then(|t| t.color);
    style.title_inherits = host(&dom_anchors::keys::lib_row_title(index), |h, _| {
        h.style
            .color
            .as_deref()
            .map(|c| c.trim().eq_ignore_ascii_case("inherit"))
    })
    .unwrap_or(false);
    if let Some(c) = style.title_color {
        style.color = Some(c);
    }
    style.secondary = nav_style(&dom_anchors::keys::lib_row_subtitle(index)).and_then(|t| t.color);
    let title = dom_anchors::keys::lib_row_title(index);
    style.title_size = font_size(&title);
    style.title_weight = font_weight(&title);
    (style != NavStyle::default()).then_some(style)
}

/// How the library row about to be noted shows (a plugin's `display: none`
/// or `visibility: hidden` on its `._contentItem_`).
pub fn next_library_row_shown() -> Shown {
    if !on() {
        return Shown::Drawn;
    }
    let index = with(|s| s.frame.sidebar.rows.len());
    shown(&dom_anchors::keys::lib_row(index))
}

/// The words of the library row [`library_row`] noted last: notes the
/// native name and second line as its spans' text, and returns what to
/// draw: a plugin's text for each (uwu-ifier, translators), nothing for one
/// it hid.
pub fn library_row_words<'a>(title: &'a str, subtitle: &'a str) -> (Cow<'a, str>, Cow<'a, str>) {
    if !on() {
        return (Cow::Borrowed(title), Cow::Borrowed(subtitle));
    }
    let index = with(|s| {
        let i = s.frame.sidebar.rows.len().checked_sub(1)?;
        let words = &mut s.frame.sidebar.row_words;
        if words.len() <= i {
            words.resize(i + 1, Default::default());
        }
        words[i] = (title.to_string(), subtitle.to_string());
        Some(i)
    });
    let Some(i) = index else {
        return (Cow::Borrowed(title), Cow::Borrowed(subtitle));
    };
    let words = |key: String, native: &'a str| {
        if shown(&key) == Shown::Drawn {
            text(&key, native)
        } else {
            Cow::Borrowed("")
        }
    };
    (
        words(dom_anchors::keys::lib_row_title(i), title),
        words(dom_anchors::keys::lib_row_subtitle(i), subtitle),
    )
}

/// The library row [`library_row`] noted last has its name in `title` and
/// its second line in `subtitle`: their own boxes in the page, as TIDAL lays
/// out the row's `_textContent_` column, instead of the whole row's.
pub fn library_row_text(title: Rect, subtitle: Rect) {
    if !on() {
        return;
    }
    note(|f| {
        let Some(i) = f.sidebar.rows.len().checked_sub(1) else {
            return;
        };
        let text = &mut f.sidebar.row_text;
        if text.len() <= i {
            text.resize(i + 1, None);
        }
        text[i] = rect(title).zip(rect(subtitle));
    });
}

/// Paints the library row [`library_row`] noted last in `r`: the theme's
/// whole box for its anchor (fill, gradients, corners, borders, shadows,
/// in its `:hover` and `_selected_` states), else the row's `native_fill`
/// in `native` corners.
pub fn paint_library_row(
    ui: &egui::Ui,
    r: Rect,
    native: egui::CornerRadius,
    native_fill: Color32,
) -> Option<Arc<AnchorLook>> {
    let index = on()
        .then(|| with(|s| s.frame.sidebar.rows.len().checked_sub(1)))
        .flatten();
    match index {
        Some(i) => paint_part(ui, &dom_anchors::keys::lib_row(i), r, native, native_fill),
        None => {
            if native_fill.a() > 0 {
                ui.painter().rect_filled(r, native, native_fill);
            }
            None
        }
    }
}

/// One of Explore's icon links, `title`, is drawn in `hit`, its words in `text`: gives
/// it its anchor and returns what a theme's rules for it ask
/// (`a._item_8056dae[data-test^="page-link-"] { background; color }`, its
/// `:hover`, and the colour on its words and icon). `None` while Luna is off
/// or no theme styles the link.
pub fn page_link(hit: Rect, text: Rect, title: &str) -> Option<NavStyle> {
    if !on() {
        return None;
    }
    let mut index = 0;
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            index = p.page_links.len();
            p.page_links
                .push((rect(hit), rect(text), title.to_string()));
        }
    });
    let mut style = nav_style(&dom_anchors::keys::page_link(index)).unwrap_or_default();
    style.color = nav_style(&dom_anchors::keys::page_link_text(index))
        .and_then(|t| t.color)
        .or(style.color);
    (style != NavStyle::default()).then_some(style)
}

/// Paints a part in `r` with its own `fill` (worked out from the theme's
/// rules: a hover shade) in `corner`, and round it the rest of the box the
/// theme gives its anchor `key` (a shadow, gradients, borders, a glow).
fn paint_with_look(
    ui: &egui::Ui,
    key: Option<String>,
    r: Rect,
    corner: egui::CornerRadius,
    fill: Color32,
) {
    let look = key.and_then(|k| {
        anchor_look(&k)
            .filter(|l| paints_beyond_fill(l))
            .map(|l| (k, l))
    });
    match look {
        Some((key, look)) => paint_look_with_fill(ui, &key, &look, r, corner, fill),
        None => {
            if fill.a() > 0 {
                ui.painter().rect_filled(r, corner, fill);
            }
        }
    }
}

/// Paints the Explore link [`page_link`] noted last in `r`: `fill` in
/// `corner`, with the theme's shadow, gradients, borders and glow for it.
pub fn paint_page_link(ui: &egui::Ui, r: Rect, corner: egui::CornerRadius, fill: Color32) {
    let key = on()
        .then(|| {
            with(|s| {
                s.frame
                    .page
                    .as_ref()
                    .and_then(|p| p.page_links.len().checked_sub(1))
            })
        })
        .flatten()
        .map(dom_anchors::keys::page_link);
    paint_with_look(ui, key, r, corner, fill);
}

/// Paints the Explore pill [`cloud_pill`] noted last in `r`: `fill` in
/// `corner`, with the theme's shadow, gradients, borders and glow for it.
pub fn paint_cloud_pill(ui: &egui::Ui, r: Rect, corner: egui::CornerRadius, fill: Color32) {
    let key = on()
        .then(|| {
            with(|s| {
                s.frame
                    .page
                    .as_ref()
                    .and_then(|p| p.cloud_pills.len().checked_sub(1))
            })
        })
        .flatten()
        .map(dom_anchors::keys::cloud_btn);
    paint_with_look(ui, key, r, corner, fill);
}

/// A row of Explore's pills is drawn in `r`: its pills ([`cloud_pill`])
/// follow in it.
pub fn cloud_row(r: Rect) {
    if !on() {
        return;
    }
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.cloud_rows.push(rect(r));
        }
    });
}

/// One of Explore's pills is drawn in `r`, in the last [`cloud_row`]:
/// what a theme makes of it. TIDAL fills the pill with
/// `--wave-color-opacity-contrast-fill-thin` (20 % white, the grey over its
/// black window), so under a theme the page shows through it (the cotton
/// candy family's pale pills, Rose Pine's own token) unless the theme's
/// rules fill the pill themselves (the Nights family's `--card`, Black
/// Glow's `a { background: none }`); its words are the page's. `None`
/// without a theme: the pill keeps its own grey.
pub fn cloud_pill(r: Rect, palette: &Palette) -> Option<NavStyle> {
    if !on() {
        return None;
    }
    let mut index = None;
    note(|f| {
        if let Some(p) = f.page.as_mut()
            && let Some(row) = p.cloud_rows.len().checked_sub(1)
        {
            index = Some(p.cloud_pills.len());
            p.cloud_pills.push((row, rect(r)));
        }
    });
    let rules = index.and_then(|i| nav_style(&dom_anchors::keys::cloud_btn(i)));
    let token = with(|s| {
        let o = &s.overlay;
        o.vars
            .get("--wave-color-opacity-contrast-fill-thin")
            .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
    });
    // A theme of root tokens alone (Rose Pine) reaches the pill through its
    // token; other pages' plugins leave it.
    if !palette.themed && rules.is_none() && token.is_none() {
        return None;
    }
    let mut style = rules.unwrap_or_default();
    if style.fill.is_none() {
        style.fill = Some(token.unwrap_or(Color32::from_white_alpha(51)));
    }
    if style.color.is_none() && palette.themed {
        // TIDAL's Explore pill (`a._button_3357ce6._subtitle_9a4d361`) uses
        // `--wave-color-solid-contrast-fill` or inherited `body`/`#main` text
        // colour, not `--wave-color-text-main` (Sugarcoat sets
        // `--wave-color-text-main: black` while keeping light Explore pills).
        // A theme that paints `#main` solid or sets `#main` text uses
        // `palette.text`; one that only clears `#main` over a light backdrop
        // keeps TIDAL's light pill ink.
        let explicit = with(|s| {
            let o = &s.overlay;
            o.vars
                .get("--wave-color-solid-contrast-fill")
                .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
                .filter(|c| c.a() > 0)
                .or_else(|| {
                    o.page
                        .color
                        .as_deref()
                        .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
                        .filter(|c| c.a() > 0)
                })
        });
        let main_styled = solid_fill(dom_anchors::keys::MAIN).is_some()
            || with(|s| {
                s.overlay
                    .hosts
                    .get(dom_anchors::keys::MAIN)
                    .is_some_and(|h| h.style.color.is_some())
            });
        style.color = explicit.or_else(|| main_styled.then_some(palette.text));
    }
    Some(style)
}

/// What a theme made of the top bar's search pill: the pill's fill and
/// corners (`div._searchField_` and its `.searchFieldWithinSearchFieldWithPopover`
/// wrapper) and the colour of its typed text and glyph (`input`'s `color`).
/// A text colour that would not read over the fill gives way to black or
/// white, whichever does. `None` while no theme styles the pill.
pub fn search_style(palette: &Palette) -> Option<NavStyle> {
    use dom_anchors::keys::{SEARCH, SEARCH_FIELD, SEARCH_INPUT};
    let mut style = nav_style(SEARCH_FIELD).unwrap_or_default();
    let wrap = nav_style(SEARCH);
    // A field the theme clears shows the wrapper's fill, or nothing.
    style.fill = style
        .fill
        .filter(|f| f.a() > 0)
        .or(wrap.and_then(|w| w.fill))
        .or(style.fill);
    style.radius = style.radius.or(wrap.and_then(|w| w.radius));
    style.color = nav_style(SEARCH_INPUT)
        .and_then(|i| i.color)
        .or(style.color);
    // The pill's own fill when the theme gives none (the typed text must
    // read over what is really there).
    let fill = style
        .fill
        .filter(|f| f.a() > 0)
        .unwrap_or_else(|| palette.chip());
    if let Some(ink) = style.color {
        style.color = Some(readable_over(ink, fill, palette.window));
    }
    (style != NavStyle::default()).then_some(style)
}

/// A field's typed words `ink` over its `fill` (on `under`): the theme's
/// colour, or black or white, whichever reads, where it would not.
pub fn readable_over(ink: Color32, fill: Color32, under: Color32) -> Color32 {
    readable_text(ink, fill, under).unwrap_or_else(|| {
        if luminance(opaque_over(fill, opaque(under))) > 0.4 {
            Color32::BLACK
        } else {
            Color32::WHITE
        }
    })
}

/// Paints the top bar's search pill in `r`: `fill` (the pill's colour as
/// [`search_style`] has it, else the native one) in `corner`, inside the
/// rest of the look a theme gives TIDAL's popover wrapper and its
/// `div._searchField_b2eb7f7` (outer shadow, gradients and pictures,
/// borders, inset glow), and the box it gives the input inside
/// (`input._searchField_4b7fbda`, 2 points in top and bottom, no corners of
/// its own): Blur's `[class*="_searchField_"]` white lies on both in TIDAL.
/// Only the pill's fill and corners were drawn.
pub fn paint_search_pill(ui: &egui::Ui, r: Rect, corner: f32, fill: Color32) {
    use dom_anchors::keys::{SEARCH, SEARCH_FIELD, SEARCH_INPUT};
    let corner = egui::CornerRadius::same(corner.clamp(0.0, 255.0).round() as u8);
    let more = |key: &str| anchor_look(key).filter(|l| paints_beyond_fill(l));
    let (wrap, field) = (more(SEARCH), more(SEARCH_FIELD));
    let inset_rect = |rect: Rect, b: [f32; 4]| {
        let min_x = (rect.min.x + b[3]).min(rect.center().x);
        let max_x = (rect.max.x - b[1]).max(min_x);
        let min_y = (rect.min.y + b[0]).min(rect.center().y);
        let max_y = (rect.max.y - b[2]).max(min_y);
        Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y))
    };
    let shrink_corner = |c: egui::CornerRadius, b: [f32; 4]| {
        let sub = |rad: u8, d: f32| (f32::from(rad) - d).max(0.0).round() as u8;
        egui::CornerRadius {
            nw: sub(c.nw, b[0].max(b[3])),
            ne: sub(c.ne, b[0].max(b[1])),
            sw: sub(c.sw, b[2].max(b[3])),
            se: sub(c.se, b[2].max(b[1])),
        }
    };
    let look_border = |key: &str, look: Option<&Arc<AnchorLook>>| {
        let look = look?;
        if let Some((sides, color)) = look.sides {
            return (color.a() > 0).then_some(sides);
        }
        underlay::quiet(|| outline_sides(key, Color32::TRANSPARENT))
            .and_then(|(s, c)| (c.a() > 0).then_some(s))
    };
    let wrap_border = look_border(SEARCH, wrap.as_ref()).unwrap_or([0.0; 4]);
    if let Some(look) = &wrap {
        paint_look_with_fill(ui, SEARCH, look, r, corner, Color32::TRANSPARENT);
    }
    let has_wrap_border = wrap_border.iter().any(|&w| w > 0.0);
    let field_rect = if has_wrap_border {
        inset_rect(r, wrap_border)
    } else {
        r
    };
    let field_corner = if has_wrap_border {
        shrink_corner(corner, wrap_border)
    } else {
        corner
    };
    match &field {
        Some(look) => paint_look_with_fill(ui, SEARCH_FIELD, look, field_rect, field_corner, fill),
        None => {
            ui.painter().rect_filled(field_rect, field_corner, fill);
        }
    }
    if anchor_look(SEARCH_INPUT).is_some_and(|l| l.paints_box()) {
        let field_border = look_border(SEARCH_FIELD, field.as_ref()).unwrap_or([0.0; 4]);
        let inner = if field_border.iter().any(|&w| w > 0.0) {
            inset_rect(field_rect, field_border)
        } else {
            field_rect
        };
        let inset = (inner.height() / 2.0).min(2.0);
        paint_anchor_box(
            ui,
            SEARCH_INPUT,
            inner.shrink2(egui::vec2(0.0, inset)),
            egui::CornerRadius::ZERO,
        );
    }
}

/// A header pill: Play (`primary`) or Shuffle, with the label it shows;
/// `r` is `None` while a plugin keeps it out of the page.
pub fn page_button(primary: bool, r: Option<Rect>, label: &str) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            let button = Some(dom_anchors::HeaderButton {
                rect: r.and_then(rect),
                label: label.to_string(),
            });
            if primary {
                p.play = button;
            } else {
                p.shuffle = button;
            }
        }
    });
}

/// A navigation row (`a[data-test=<test>]`) was drawn in `r`, or left out
/// (`None`).
pub fn nav_row_drawn(test: &str, r: Option<Rect>) {
    if on() {
        with(|s| s.nav_rows.push((test.to_string(), r)));
    }
}

/// Where the navigation row `test` was drawn this frame: `Some(None)` when
/// a plugin left it out, `None` when it was not drawn by the row code.
pub fn nav_row_rect(test: &str) -> Option<Option<Rect>> {
    with(|s| {
        s.nav_rows
            .iter()
            .rev()
            .find(|(t, _)| t == test)
            .map(|(_, r)| *r)
    })
}

/// A captioned header button (TIDAL's `data-test` `test`) with the caption
/// it shows; `r` is `None` while a plugin keeps it out of the page, `icon`
/// and `caption` where its icon and caption line are drawn.
pub fn page_action(
    test: &str,
    label: &str,
    r: Option<Rect>,
    icon: Option<Rect>,
    caption: Option<Rect>,
    checked: Option<bool>,
) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.actions.push(dom_anchors::HeaderAction {
                test: test.to_string(),
                label: label.to_string(),
                rect: r.and_then(rect),
                icon: icon.and_then(rect),
                caption: caption.and_then(rect),
                checked,
            });
        }
    });
}

/// Tidalfast's Download header button (`data-test=download-button`),
/// forwarding to [`page_action`] for collection album/playlist headers.
pub fn page_action_download(
    label: &str,
    r: Option<Rect>,
    icon: Option<Rect>,
    caption: Option<Rect>,
) {
    page_action(
        dom_anchors::keys::DOWNLOAD_ACTION_TEST,
        label,
        r,
        icon,
        caption,
        None,
    );
}

/// Tidalfast's Save as playlist header button (`data-test=save-as-playlist-button`),
/// forwarding to [`page_action`] for collection mix/radio headers.
pub fn page_action_save_as_playlist(
    label: &str,
    r: Option<Rect>,
    icon: Option<Rect>,
    caption: Option<Rect>,
) {
    page_action(
        dom_anchors::keys::SAVE_AS_PLAYLIST_ACTION_TEST,
        label,
        r,
        icon,
        caption,
        None,
    );
}

/// An artist's fan count was drawn in `r`, as `label` says it.
pub fn artist_fans(r: Rect, label: &str) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.artist_meta.get_or_insert_default().fans = Some((label.to_string(), rect(r)));
        }
    });
}

/// An artist's biography was drawn in `r`: its paragraphs, plain, and
/// "Read more" with its box while it is cut.
pub fn artist_biography(r: Rect, paragraphs: Vec<String>, read_more: Option<(&str, Rect)>) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            let meta = p.artist_meta.get_or_insert_default();
            meta.biography = Some((rect(r), paragraphs));
            meta.read_more = read_more.map(|(words, r)| (words.to_string(), rect(r)));
        }
    });
}

/// The heading of a section that is not a shelf, with its View all.
pub fn section_heading(r: Rect, title: &str, title_rect: Rect, view_all: Option<(&str, Rect)>) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.section_heading = Some(dom_anchors::SectionHeading {
                rect: rect(r),
                title: title.to_string(),
                title_rect: rect(title_rect),
                view_all: view_all.map(|(words, r)| (words.to_string(), rect(r))),
            });
        }
    });
}

/// A search filter was drawn in `r` (`None`: a plugin hid it).
pub fn search_pill(test: &'static str, label: &str, r: Option<Rect>, lit: bool) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.search_pills.push(dom_anchors::SearchPill {
                test,
                label: label.to_string(),
                rect: r.and_then(rect),
                lit,
            });
        }
    });
}

/// A row of the search page's top results was drawn (`rect: None`: a plugin
/// hid it).
pub fn search_hit(hit: dom_anchors::SearchHit) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.search_hits.push(hit);
        }
    });
}

/// A box in the anchors' terms.
pub fn anchor_rect(r: Rect) -> Option<crate::luna::dom::Rect> {
    rect(r)
}

/// An artist's pinned header: its name and its buttons' words, in TIDAL's
/// order, without boxes (where they are drawn is noted by
/// [`pinned_artist_bar`] and [`pinned_artist_drawn`]).
pub fn pinned_artist(title: &str, buttons: &[(&'static str, &str)]) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.pinned_artist = Some(dom_anchors::PinnedArtist {
                title: title.to_string(),
                buttons: buttons
                    .iter()
                    .map(|(test, label)| dom_anchors::PinnedButton {
                        test,
                        label: label.to_string(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            });
        }
    });
}

/// The pinned header shows: its bar, picture and name.
pub fn pinned_artist_bar(bar: Rect, cover: Rect, title: Option<Rect>) {
    note(|f| {
        if let Some(pinned) = f.page.as_mut().and_then(|p| p.pinned_artist.as_mut()) {
            pinned.rect = rect(bar);
            pinned.cover = rect(cover);
            pinned.title_rect = title.and_then(rect);
        }
    });
}

/// A button of the pinned header was drawn.
pub fn pinned_artist_drawn(test: &str, r: Rect, icon: Option<Rect>, caption: Option<Rect>) {
    note(|f| {
        if let Some(button) = f
            .page
            .as_mut()
            .and_then(|p| p.pinned_artist.as_mut())
            .and_then(|pinned| pinned.buttons.iter_mut().find(|b| b.test == test))
        {
            button.rect = rect(r);
            button.icon = icon.and_then(rect);
            button.caption = caption.and_then(rect);
        }
    });
}

/// The label of a header pill as a plugin left it on the pill's DOM label
/// (a translation plugin), else `native`.
pub fn pill_label<'a>(primary: bool, native: &'a str) -> Cow<'a, str> {
    let key = if primary {
        dom_anchors::keys::PAGE_PLAY_LABEL
    } else {
        dom_anchors::keys::PAGE_SHUFFLE_LABEL
    };
    // A label a plugin hid leaves the pill and its icon.
    if shown(key) != Shown::Drawn {
        return Cow::Borrowed("");
    }
    text(key, native)
}

/// What the applied theme paints on a header pill: its fill, its label's
/// colour (the label's own, else the button's) and its border. `None`
/// while Luna is off or no theme styles the pill: the native pill stays.
pub fn header_pill(primary: bool) -> Option<HeaderPill> {
    let (key, label) = if primary {
        (
            dom_anchors::keys::PAGE_PLAY,
            dom_anchors::keys::PAGE_PLAY_LABEL,
        )
    } else {
        (
            dom_anchors::keys::PAGE_SHUFFLE,
            dom_anchors::keys::PAGE_SHUFFLE_LABEL,
        )
    };
    // TIDAL's own CSS colours the button, not its label: the label only
    // inherits, so any theme rule on it wins (Meteor Night's catch-all
    // `* { color: white }` leaves TIDAL's white Play with a white label,
    // its words invisible). A theme's colour on the button itself loses
    // to TIDAL's own rule unless the theme paints the pill too.
    let fill = host(key, pill_fill);
    let pill = HeaderPill {
        fill,
        ink: color(label).or_else(|| fill.and_then(|_| color(key))),
        border: host(key, |h, vars| {
            css::border(&css::resolve_vars(h.style.border.as_deref()?, vars))
                .filter(|(width, color)| *width > 0.0 && color.a() > 0)
        }),
        // The theme's corners (the cotton candy family's `.9em`, Tidal
        // TUI's square `border-radius: var(--border-radius)` with that
        // variable undefined): TIDAL's own pill is fully round.
        radius: radius(key),
    };
    (pill.fill.is_some() || pill.ink.is_some() || pill.border.is_some() || pill.radius.is_some())
        .then_some(pill)
}

/// The colour a theme fills a header pill's icon with (`._icon_77f3f89 >
/// use { fill }`, or the icon's own `fill` or `color`), else `None`: the
/// icon takes the label's colour.
pub fn pill_icon(primary: bool) -> Option<Color32> {
    use dom_anchors::keys::{
        PAGE_PLAY_ICON, PAGE_PLAY_ICON_USE, PAGE_SHUFFLE_ICON, PAGE_SHUFFLE_ICON_USE,
    };
    let (icon, icon_use) = if primary {
        (PAGE_PLAY_ICON, PAGE_PLAY_ICON_USE)
    } else {
        (PAGE_SHUFFLE_ICON, PAGE_SHUFFLE_ICON_USE)
    };
    icon_fill(icon, icon_use)
}

/// The colour a theme fills one of TIDAL's sprite icons with: its `use`'s
/// `fill`, else the `svg`'s own `fill` or `color`.
pub fn icon_fill(icon: &str, icon_use: &str) -> Option<Color32> {
    let fill = |key: &str| {
        host(key, |h, vars| {
            style_color(&h.style, |s| s.fill.as_ref(), vars)
                .or_else(|| style_color(&h.style, |s| s.color.as_ref(), vars))
        })
    };
    fill(icon_use).or_else(|| fill(icon))
}

/// The colour a theme fills the glyph of the bar's button `key` with: its
/// `svg`'s, which beats the button's `color` as TIDAL's `fill: currentColor`
/// gives way to a theme's `fill`. `None` without one.
pub fn bar_icon(key: &str) -> Option<Color32> {
    if !on() {
        return None;
    }
    let (_, icon, icon_use) = dom_anchors::keys::BAR_ICONS
        .iter()
        .find(|(button, ..)| *button == key)?;
    icon_fill(icon, icon_use)
}

/// The colour a theme gives one of the sidebar's icons (`key`, its `svg`):
/// its `fill`, else its `color` (preserving explicit `transparent` so glyph
/// replacement themes can hide native icons). `None` without one.
pub fn sidebar_icon(key: &str) -> Option<Color32> {
    if !on() {
        return None;
    }
    icon_fill(key, key)
}

/// A header pill's label font: the theme's size and weight on the label
/// (Tidal TUI's 14-point labels), else `native`.
pub fn pill_font(primary: bool, native: egui::FontId, weight: u16) -> egui::FontId {
    themed_font(
        if primary {
            dom_anchors::keys::PAGE_PLAY_LABEL
        } else {
            dom_anchors::keys::PAGE_SHUFFLE_LABEL
        },
        native,
        weight,
    )
}

/// A pill's fill: its `background-color`, or where that is see-through
/// and a gradient paints the pill (the cotton candy family's turning
/// `linear-gradient(var(--rotate), ...)` of near shades), the gradient's
/// mean colour.
fn pill_fill(h: &HostOverride, vars: &BTreeMap<String, String>) -> Option<Color32> {
    let solid = style_color(&h.style, |s| s.background_color.as_ref(), vars);
    if let Some(c) = solid.filter(|c| c.a() > 0) {
        return Some(c);
    }
    // A see-through fill and no picture: no pill (Abyss Neptune's
    // `background-color: transparent !important` leaves Play its words).
    let Some(image) = h.style.background_image.as_deref() else {
        return solid;
    };
    let image = css::resolve_vars(image, vars);
    let stops = css::colors_in(&image);
    if stops.is_empty() {
        return solid;
    }
    let mut sum = [0u32; 4];
    for c in &stops {
        for (s, v) in sum.iter_mut().zip(c.to_array()) {
            *s += u32::from(v);
        }
    }
    let n = stops.len() as u32;
    let [r, g, b, a] = sum.map(|s| (s / n) as u8);
    Some(Color32::from_rgba_premultiplied(r, g, b, a))
}

/// A theme's look for the player bar's quality badge at TIDAL's `quality`:
/// TIDAL's badge is a box with its gradient layers inside it, of which its
/// sheet shows the tier's (`._gradientMax_` on a Max badge,
/// [`dom_anchors::shown_quality_gradient`]), and themes paint either (the
/// cotton candy family and radiant-lyrics fill and round the gradient,
/// Tidal Light the badge). The label's colour comes through [`color`] as
/// before. `None` keeps the native pill.
pub fn quality_badge(quality: &str) -> Option<ThemedBadge> {
    if !on() {
        return None;
    }
    let gradient = dom_anchors::shown_quality_gradient(quality);
    if let Some(hit) = theme_boxes(|b| b.badge.get(gradient).copied()) {
        return hit;
    }
    let made = quality_badge_uncached(gradient);
    theme_boxes(|b| b.badge.insert(gradient, made));
    made
}

/// What a theme paints on the player bar's and the page's boxes, parsed
/// once per overlay version (the shelves ask for every visible card on
/// every frame).
#[derive(Debug, Default)]
struct ThemeBoxes {
    /// By the gradient layer that shows.
    badge: std::collections::HashMap<&'static str, Option<ThemedBadge>>,
    grid: std::collections::HashMap<String, Option<GridCardStyle>>,
    covers: std::collections::HashMap<usize, Option<CoverStyle>>,
    /// What the theme makes of each track row's thumbnail, by list and row.
    row_cover:
        std::collections::HashMap<String, std::collections::HashMap<usize, Option<CoverStyle>>>,
    /// The text colours rules give a track row's cells, by list and row:
    /// a theme colours every row alike, but a plugin may colour one
    /// (scroll-to-playing's playing row).
    row_text: std::collections::HashMap<
        String,
        std::collections::HashMap<usize, (Color32, Option<RowText>)>,
    >,
    /// Cached track-row wrapper borders (`slot`, `inner`) by list and row.
    row_wrapper_borders:
        std::collections::HashMap<String, std::collections::HashMap<usize, RowWrapperBorders>>,
    /// Cached track-row hover/picked corner radii by list and row.
    row_fill_corners:
        std::collections::HashMap<String, std::collections::HashMap<usize, egui::CornerRadius>>,
    /// Cached track-row action glyph colours by list and `(row, glyph_name)`.
    row_glyph: std::collections::HashMap<
        String,
        std::collections::HashMap<(usize, &'static str), RowGlyphColors>,
    >,
    /// Cached track-row fill/inset/border/border-image/hidden state by list and row.
    row_decor: RowDecorCache,
    /// Cached `border-image` gradients by anchor key.
    border_images: std::collections::HashMap<String, Option<Arc<super::theme_gradient::Angled>>>,
    /// The text, secondary and dim colours TIDAL's sidebar and play queue
    /// take ([`tidal_panel_text`]).
    panel_text: [Option<(Color32, Color32, Color32)>; 2],
    /// Every anchor's whole look ([`anchor_look`]).
    looks: std::collections::HashMap<String, Option<Arc<AnchorLook>>>,
    /// Structural dedup for [`AnchorLook`] parses across hosts with identical
    /// `HostOverride` values (e.g. 20 virtualized track rows entering at once).
    looks_by_hash: std::collections::HashMap<u64, (String, Option<AnchorLook>)>,
}

fn theme_boxes<R>(f: impl FnOnce(&mut ThemeBoxes) -> R) -> R {
    let viewport = viewport();
    with(|s| {
        let version = s.overlay.version;
        let boxes = match &mut s.theme_boxes {
            Some((v, at, boxes)) if *v == version && *at == viewport => boxes,
            slot => &mut slot.insert((version, viewport, ThemeBoxes::default())).2,
        };
        f(boxes)
    })
}

fn quality_badge_uncached(gradient: &'static str) -> Option<ThemedBadge> {
    use dom_anchors::keys::QUALITY_BADGE;
    let layer = |key: &str| host(key, pill_fill).filter(|c| c.a() > 0);
    let radius = |key: &str| {
        host(key, |h, vars| {
            let v = css::resolve_vars(h.style.border_radius.as_deref()?, vars);
            css::length(&v, 14.0, 0.0, [0.0, 0.0])
        })
    };
    // Its own picture, not a `::before` that shows only under the pointer
    // (the cotton candy family's `._high_:before`).
    let pictured = |key: &str| {
        host(key, |h, _| {
            Some(
                h.style
                    .background_image
                    .as_deref()
                    .is_some_and(|v| v != "none"),
            )
        })
        .unwrap_or(false)
    };
    let badge = ThemedBadge {
        fill: layer(QUALITY_BADGE),
        layer: layer(gradient),
        radius: radius(gradient).or_else(|| radius(QUALITY_BADGE)),
        boxed: pictured(QUALITY_BADGE),
        gradient: pictured(gradient).then_some(gradient),
    };
    (badge.fill.is_some() || badge.layer.is_some() || badge.boxed || badge.gradient.is_some())
        .then_some(badge)
}

/// A card of a shelf or grid drawn at `r` (an artist's when `artist`):
/// its anchor's key, for [`grid_card_style`]. `None` while Luna is off.
pub fn grid_card(r: Rect, artist: bool) -> Option<String> {
    if !on() {
        return None;
    }
    let mut key = None;
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            key = Some(dom_anchors::keys::card(p.cards.len()));
            let item = p.next_card.take();
            let cell = p.next_cell.take();
            p.cards.push(dom_anchors::GridCard {
                rect: rect(r),
                artist,
                cover: None,
                shelf: p.open_shelf,
                item,
                words: None,
                play: None,
                cell,
                explicit: None,
            });
        }
    });
    key
}

/// The box of the card `key` that [`grid_card`] noted at its grid cell: a
/// My Collection card is as tall as what it holds, as TIDAL's is in a row
/// that runs on below it.
pub fn grid_card_box(key: &str, r: Rect) {
    let Some(index) = key
        .strip_prefix("card:")
        .and_then(|i| i.parse::<usize>().ok())
    else {
        return;
    };
    note(|f| {
        if let Some(card) = f.page.as_mut().and_then(|p| p.cards.get_mut(index)) {
            card.rect = rect(r);
        }
    });
}

/// A shelf's card laid out at `r` with its cover at `cover` but not on
/// screen (below the fold, or scrolled out of its shelf). TIDAL's page holds
/// every card of every shelf, so plugins find this one as they find a drawn
/// one: its anchors are given the boxes the layout gave it, its words the
/// lines a drawn card puts them on, and nothing is painted or measured.
/// Outside a shelf (a long grid) nothing is noted. Returns the card's key.
pub fn unseen_card(
    r: Rect,
    cover: Rect,
    artist: bool,
    title: &str,
    subtitle: &str,
) -> Option<String> {
    if !on() || with(|s| s.frame.page.as_ref().is_none_or(|p| p.open_shelf.is_none())) {
        return None;
    }
    let key = grid_card(r, artist)?;
    let index: usize = key.strip_prefix("card:")?.parse().ok()?;
    let line = |top: f32| {
        Rect::from_min_size(
            egui::pos2(cover.left(), top),
            egui::vec2(cover.width(), 20.0),
        )
    };
    let play = if artist {
        Rect::from_center_size(cover.center(), egui::Vec2::splat(36.0))
    } else {
        Rect::from_center_size(
            egui::pos2(cover.left() + 26.0, cover.bottom() - 26.0),
            egui::Vec2::splat(36.0),
        )
    };
    note(|f| {
        if let Some(card) = f.page.as_mut().and_then(|p| p.cards.get_mut(index)) {
            card.cover = rect(cover);
            card.play = rect(play);
            card.words = Some(dom_anchors::CardWords {
                title: title.to_string(),
                title_rect: rect(line(cover.bottom() + 11.0)),
                subtitle: subtitle.to_string(),
                subtitle_rect: (!subtitle.is_empty())
                    .then(|| rect(line(cover.bottom() + 33.0)))
                    .flatten(),
                meta: String::new(),
                meta_rect: None,
            });
        }
    });
    Some(key)
}

/// The card whose anchor is `key` shows its play button at `r` under the
/// pointer: notes where, and says whether it may be drawn (a plugin did
/// not hide it).
pub fn card_play(key: Option<&str>, r: Rect) -> bool {
    let Some(i) = key.and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok()) else {
        return true;
    };
    note(|f| {
        if let Some(card) = f.page.as_mut().and_then(|p| p.cards.get_mut(i)) {
            card.play = rect(r);
        }
    });
    !hidden(&dom_anchors::keys::card_play(i))
}

/// Home's vibe tab `name` (TIDAL's `static`, `editorial`, `uploads`)
/// with the app's words `label`, drawn at `r` (none: a plugin took it away),
/// the one shown when `selected`.
pub fn vibe_tab(name: &str, label: &str, r: Option<Rect>, selected: bool) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.vibe_tabs.push(dom_anchors::VibeTab {
                name: name.to_string(),
                label: label.to_string(),
                rect: r.and_then(rect),
                selected,
            });
        }
    });
}

/// What the card about to be drawn shows (its kind and id, the artists its
/// subtitle names): its anchor then carries TIDAL's card id and links.
pub fn next_card(item: dom_anchors::CardItem) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.next_card = Some(item);
        }
    });
}

/// [`next_card`] said what the card about to be drawn shows.
pub fn next_card_waits() -> bool {
    with(|s| s.frame.page.as_ref().is_some_and(|p| p.next_card.is_some()))
}

/// Forgets what [`next_card`] said when no card took it (one scrolled out
/// of its shelf is not drawn).
pub fn drop_next_card() {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.next_card = None;
        }
    });
}

/// A card's words as a plugin left them: the title and subtitle to draw
/// (`None`: hidden), from the card's text anchors.
pub struct CardText<'a> {
    pub title: Option<Cow<'a, str>>,
    pub subtitle: Option<Cow<'a, str>>,
}

/// The words to draw for the card whose anchor is `key` (from
/// [`grid_card`]): `title` and `subtitle` as the app has them, or what a
/// plugin wrote over them (each artist's link of a subtitle naming
/// artists, joined as the app joins them), or nothing where a plugin hid
/// them.
pub fn card_text<'a>(key: Option<&str>, title: &'a str, subtitle: &'a str) -> CardText<'a> {
    let Some(i) = key.and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok()) else {
        return CardText {
            title: Some(Cow::Borrowed(title)),
            subtitle: Some(Cow::Borrowed(subtitle)),
        };
    };
    use dom_anchors::keys;
    let title =
        (!hidden(&keys::card_title_link(i))).then(|| text(&keys::card_title_link(i), title));
    if hidden(&keys::card_subtitle(i)) {
        return CardText {
            title,
            subtitle: None,
        };
    }
    let artists = with(|s| {
        s.frame
            .page
            .as_ref()
            .and_then(|p| p.cards.get(i))
            .and_then(|c| c.item.as_ref())
            .map_or(0, |item| item.artists.len())
    });
    let subtitle = if artists > 1 {
        let parts: Vec<(String, bool)> = (0..artists)
            .map(|n| {
                let key = keys::card_subtitle_part(i, n);
                (
                    host(&key, |h, _| h.text.clone()).unwrap_or_default(),
                    hidden(&key),
                )
            })
            .collect();
        if parts.iter().all(|(t, h)| t.is_empty() && !h) {
            Some(Cow::Borrowed(subtitle))
        } else {
            let natives: Vec<&str> = subtitle.split(", ").collect();
            let words = parts
                .iter()
                .enumerate()
                .filter(|(_, (_, h))| !h)
                .map(|(n, (t, _))| {
                    if t.is_empty() {
                        natives.get(n).copied().unwrap_or_default()
                    } else {
                        t.as_str()
                    }
                });
            Some(Cow::Owned(crate::api::models::join_names(words)))
        }
    } else {
        let part = keys::card_subtitle_part(i, 0);
        (!hidden(&part)).then(|| text(&part, subtitle))
    };
    CardText { title, subtitle }
}

/// The card whose anchor is `key` drew `title` in `title_rect` and
/// `subtitle` in `subtitle_rect` (the app's own words).
pub fn card_words(
    key: Option<&str>,
    title: &str,
    title_rect: Rect,
    subtitle: &str,
    subtitle_rect: Rect,
) {
    let Some(i) = key.and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok()) else {
        return;
    };
    note(|f| {
        if let Some(card) = f.page.as_mut().and_then(|p| p.cards.get_mut(i)) {
            card.words = Some(dom_anchors::CardWords {
                title: title.to_string(),
                title_rect: rect(title_rect),
                subtitle: subtitle.to_string(),
                subtitle_rect: (!subtitle.is_empty())
                    .then(|| rect(subtitle_rect))
                    .flatten(),
                meta: String::new(),
                meta_rect: None,
            });
        }
    });
}

/// The card whose anchor is `key` drew the meta line `meta` (a collection
/// cell's year or track count) in `r`, after its words ([`card_words`]).
pub fn card_meta(key: Option<&str>, meta: &str, r: Rect) {
    let Some(i) = key.and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok()) else {
        return;
    };
    note(|f| {
        if let Some(words) = f
            .page
            .as_mut()
            .and_then(|p| p.cards.get_mut(i))
            .and_then(|c| c.words.as_mut())
        {
            words.meta = meta.to_string();
            words.meta_rect = rect(r);
        }
    });
}

/// The card whose anchor is `key` drew its explicit badge at `r`.
pub fn card_explicit(key: Option<&str>, r: Option<Rect>) {
    let Some(i) = key.and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok()) else {
        return;
    };
    note(|f| {
        if let Some(card) = f.page.as_mut().and_then(|p| p.cards.get_mut(i)) {
            card.explicit = r.and_then(rect);
        }
    });
}

/// The meta line to draw for the card whose anchor is `key`: `meta` as the
/// app has it, what a plugin wrote over it, or nothing where a plugin hid
/// it.
pub fn card_meta_text<'a>(key: Option<&str>, meta: &'a str) -> Option<Cow<'a, str>> {
    let Some(i) = key.and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok()) else {
        return Some(Cow::Borrowed(meta));
    };
    let words = dom_anchors::keys::card_meta_text(i);
    (!hidden(&dom_anchors::keys::card_meta(i)) && !hidden(&words)).then(|| text(&words, meta))
}

/// The index the shelf about to be registered by [`shelf_row`] will have,
/// while Luna is on: its header's anchors are keyed by it.
pub fn next_shelf_index() -> Option<usize> {
    on().then(|| with(|s| s.frame.page.as_ref().map_or(0, |p| p.shelves.len())))
}

/// The header of the shelf about to be registered by [`shelf_row`], as
/// drawn (the app's own words).
pub fn shelf_header(mut header: dom_anchors::ShelfHeader) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            header.page_module = p.next_shelf_page_module.take();
            p.next_shelf_header = Some(header);
        }
    });
}

/// Index of the next [`section_header`] anchor that will be recorded this frame.
pub fn next_section_header_index() -> Option<usize> {
    on().then(|| with(|s| s.frame.page.as_ref().map(|p| p.section_headers.len())))
        .flatten()
}

/// Records the outer box of an artist page's modules section
/// (`div._moduleContainer_c7ad3d9`).
pub fn artist_modules_rect(r: Rect) {
    if !on() {
        return;
    }
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.artist_modules_rect = rect(r);
        }
    });
}

/// The header of a module that is not a shelf, as drawn (Explore's Genres
/// over its pills): on a page of TIDAL's modules it is that module's
/// `div._headers_`.
pub fn section_header(header: dom_anchors::ShelfHeader) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.section_headers.push(header);
        }
    });
}

/// The shelf about to be drawn is a module of TIDAL's page (an album's),
/// `words` being TIDAL's own title for it: its header has that module's
/// markup and words ([`dom_anchors::ShelfHeader::page_module`]); the words
/// drawn stay the app's unless a plugin changes them.
pub fn shelf_page_module(words: &str) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.next_shelf_page_module = Some(words.to_string());
        }
    });
}

/// A shortcut tile of the home page drawn at `r` with its picture at
/// `image` and the app's words `title` and `subtitle`: its box's key, for
/// [`grid_card_style`], [`paint_host_layers`] and [`tile_words`]. `None`
/// while Luna is off.
pub fn home_tile(
    r: Rect,
    image: Rect,
    owned: bool,
    kind: dom_anchors::TileKind,
    title: &str,
    subtitle: &str,
) -> Option<String> {
    if !on() {
        return None;
    }
    let mut key = None;
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            key = Some(dom_anchors::keys::tile_item(p.tiles.len()));
            p.tiles.push(dom_anchors::Tile {
                rect: rect(r),
                image: rect(image),
                owned,
                kind,
                title: title.to_string(),
                title_rect: None,
                subtitle: subtitle.to_string(),
                subtitle_rect: None,
                play: None,
            });
        }
    });
    key
}

pub fn tile_rects(key: Option<&str>, title: Rect, subtitle: Option<Rect>) {
    let Some(i) = key.and_then(|k| k.strip_prefix("tile-item:")?.parse::<usize>().ok()) else {
        return;
    };
    note(|f| {
        if let Some(tile) = f.page.as_mut().and_then(|p| p.tiles.get_mut(i)) {
            tile.title_rect = rect(title);
            tile.subtitle_rect = subtitle.and_then(rect);
        }
    });
}

/// The words to draw for the tile `key` (from [`home_tile`]): its name and
/// second line as the app has them, what a plugin wrote over them, or
/// nothing where a plugin hid them. An artist's tile has no second line in
/// TIDAL's page: the app's own is drawn as it is.
pub fn tile_words<'a>(
    key: Option<&str>,
    kind: dom_anchors::TileKind,
    title: &'a str,
    subtitle: &'a str,
) -> (Option<Cow<'a, str>>, Option<Cow<'a, str>>) {
    use dom_anchors::keys;
    let Some(i) = key.and_then(|k| k.strip_prefix("tile-item:")?.parse::<usize>().ok()) else {
        return (Some(Cow::Borrowed(title)), Some(Cow::Borrowed(subtitle)));
    };
    let words = keys::tile_text(i);
    if hidden(&words) {
        return (None, None);
    }
    if kind == dom_anchors::TileKind::Artist {
        return (Some(text(&words, title)), Some(Cow::Borrowed(subtitle)));
    }
    let name = keys::tile_title(i);
    let second = keys::tile_subtitle(i);
    (
        (!hidden(&name)).then(|| text(&name, title)),
        (!hidden(&second)).then(|| text(&second, subtitle)),
    )
}

/// The tile whose anchor is `key` shows its play button at `r` under the
/// pointer: notes where, and says whether it may be drawn (a plugin did
/// not hide it).
pub fn tile_play(key: Option<&str>, r: Rect) -> bool {
    let Some(i) = key.and_then(|k| k.strip_prefix("tile-item:")?.parse::<usize>().ok()) else {
        return true;
    };
    note(|f| {
        if let Some(tile) = f.page.as_mut().and_then(|p| p.tiles.get_mut(i)) {
            tile.play = rect(r);
        }
    });
    !hidden(&dom_anchors::keys::tile_play(i))
}

/// The picture a plugin put in the `img` of the tile `key` (from
/// [`home_tile`]), as [`picture`].
pub fn tile_picture(key: &str) -> Option<String> {
    let index = key.rsplit(':').next()?.parse().ok()?;
    picture(|| dom_anchors::keys::tile_img(index))
}

/// The picture a plugin put in the cover `img` of the card `key`
/// (`card:<index>`), as [`picture`].
pub fn card_picture(key: &str) -> Option<String> {
    let index = key.strip_prefix("card:")?.parse().ok()?;
    picture(|| dom_anchors::keys::card_cover_img(index))
}

/// A theme's text colour for the words of the tile `key` (from
/// [`home_tile`]): the cotton candy family's `._marketText_ { color: white }`
/// nested in its tile rule.
pub fn home_tile_text_color(key: &str) -> Option<Color32> {
    let index = key.strip_prefix("tile-item:")?;
    color(&format!("tile-text:{index}:title"))
        .filter(|c| c.a() > 0)
        .or_else(|| color(&format!("tile-text:{index}")))
        .filter(|c| c.a() > 0)
}

/// A theme takes the part's own fill away and gives it none
/// (`background: transparent`, `background: none`): the part paints none,
/// as TIDAL's element shows what lies behind it.
pub fn clears_fill(key: &str) -> bool {
    host(key, |h, vars| {
        let s = &h.style;
        let no_picture = s.background_image.as_deref().is_none_or(|v| {
            v.trim()
                .trim_end_matches("!important")
                .trim()
                .eq_ignore_ascii_case("none")
        });
        let clear = match style_color(s, |s| s.background_color.as_ref(), vars) {
            Some(c) => c.a() == 0,
            None => s.background_image.is_some(),
        };
        Some(clear && no_picture)
    })
    .unwrap_or(false)
}

/// Whether a theme paints the box `key` (gradients, borders, glass).
/// Pure query: does not claim `key`.
pub fn paints_box(key: &str) -> bool {
    if !on() {
        return false;
    }
    let viewport = viewport();
    with(|s| {
        cached_box_layers(s, key, viewport, false).is_some_and(|l| !l.is_empty())
            || s.host(key)
                .is_some_and(|h| backdrop_of(h, &s.vars).is_some())
    })
}

/// What a theme made of the home page's feed (`div._feed_412931c`, the
/// page anchor on Home) when it draws a box round it: the width its
/// `max-width` gives the feed's content, and its padding (top, right,
/// bottom, left) between the box's edge and the content (the cotton candy
/// family's glass card, `calc(88vw - var(--sidebarWidth) -
/// (var(--playQueueWidth) * .9))` wide, 2.2em in from its left, of the
/// feed's 14-point text). Its `translateY(-2.95em)` is not followed: it
/// lifts the feed's tabs under the header, where the page is clipped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeedCard {
    pub width: Option<f32>,
    pub padding: [f32; 4],
}

/// The feed's card (see [`FeedCard`]); `None` while no theme draws a box
/// for it, so Home keeps its own column.
pub fn feed_card() -> Option<FeedCard> {
    if !on() {
        return None;
    }
    let key = dom_anchors::keys::PAGE;
    if !paints_box(key) {
        return None;
    }
    let viewport = viewport();
    host(key, |h, vars| {
        let s = &h.style;
        let len = |v: Option<&String>| {
            v.and_then(|v| css::length(&css::resolve_vars(v, vars), 14.0, viewport[0], viewport))
                .filter(|n| n.is_finite())
        };
        let width = len(s.max_width.as_ref())
            .or_else(|| len(s.min_width.as_ref()))
            .filter(|w| *w > 200.0);
        underlay::claim_layout();
        let base = s
            .padding
            .as_deref()
            .map_or([0.0; 4], |v| css::sides(&css::resolve_vars(v, vars), 14.0));
        let padding = [
            len(s.padding_top.as_ref()).unwrap_or(base[0]),
            len(s.padding_right.as_ref()).unwrap_or(base[1]),
            len(s.padding_bottom.as_ref()).unwrap_or(base[2]),
            len(s.padding_left.as_ref()).unwrap_or(base[3]),
        ]
        .map(|n| n.clamp(0.0, 120.0));
        Some(FeedCard { width, padding })
    })
}

/// The feed's card is drawn round Home's content in `r`: paints the
/// theme's box for it (fill, gradients, border, corners, shadows).
pub fn paint_feed_card(ui: &egui::Ui, r: Rect) {
    paint_themed_box(ui, dom_anchors::keys::PAGE, r, egui::CornerRadius::same(16));
}

/// How tall the next shortcut tile is: a theme's `min-height` on the tile's
/// box (the cotton candy family's `4.5em`) when it is taller than `natural`.
pub fn home_tile_height(natural: f32) -> f32 {
    if !on() {
        return natural;
    }
    let index = with(|s| s.frame.page.as_ref().map_or(0, |p| p.tiles.len()));
    let key = dom_anchors::keys::tile_item(index);
    host(&key, |h, vars| {
        let v = css::resolve_vars(h.style.min_height.as_deref()?, vars);
        css::length(&v, 14.0, 0.0, [0.0, 0.0])
    })
    .map_or(natural, |h| natural.max(h.min(160.0)))
}

/// What a theme made of a library row's art (`._thumbnail_f82abfa`: the
/// cotton candy family's 2 px coloured outline, rounded corners).
#[derive(Clone, Debug, PartialEq)]
pub struct ThumbStyle {
    /// The picture a plugin put in the art's `img` ([`picture`]).
    pub picture: Option<String>,
    pub radius: Option<f32>,
    pub outline: Option<(f32, Color32)>,
    /// The `filter` on the art or its picture (`sepia(.9) hue-rotate(...)`).
    pub filter: Option<crate::css_filter::ColorFilter>,
    /// A plugin hid the art or its picture: nothing is painted.
    pub hidden: bool,
}

/// A library row's art is drawn in `r`: gives it its anchor and returns what
/// a theme's rules for it ask. `None` while no theme styles it.
pub fn thumbnail(r: Rect) -> Option<ThumbStyle> {
    if !on() {
        return None;
    }
    let mut index = 0;
    note(|f| {
        index = f.sidebar.thumbs.len();
        f.sidebar.thumbs.push(rect(r));
    });
    let key = dom_anchors::keys::thumb(index);
    let filter = {
        let mut filters = String::new();
        for key in [&key, &dom_anchors::keys::thumb_img(index)] {
            host(key, |h, vars| {
                underlay::claim_filter();
                if let Some(f) = h.style.filter.as_deref() {
                    filters.push(' ');
                    filters.push_str(&css::resolve_vars(f, vars));
                }
                Some(())
            });
        }
        crate::css_filter::ColorFilter::parse(&filters)
    };
    if hidden(&key) || hidden(&dom_anchors::keys::thumb_img(index)) {
        return Some(ThumbStyle {
            picture: None,
            radius: None,
            outline: None,
            filter: None,
            hidden: true,
        });
    }
    let picture = picture(|| dom_anchors::keys::thumb_img(index));
    let themed = host(&key, |h, vars| {
        let radius = h
            .style
            .border_radius
            .as_deref()
            .and_then(|v| css::length(&css::resolve_vars(v, vars), 14.0, 0.0, [0.0, 0.0]));
        let outline = h
            .style
            .outline
            .as_deref()
            .and_then(|o| css::border(&css::resolve_vars(o, vars)))
            .filter(|(w, c)| *w > 0.0 && c.a() > 0);
        (radius.is_some() || outline.is_some() || filter.is_some()).then_some(ThumbStyle {
            picture: None,
            radius,
            outline,
            filter: filter.clone(),
            hidden: false,
        })
    });
    match (themed, picture) {
        (Some(style), picture) => Some(ThumbStyle { picture, ..style }),
        (None, Some(picture)) => Some(ThumbStyle {
            picture: Some(picture),
            radius: None,
            outline: None,
            filter: None,
            hidden: false,
        }),
        (None, None) => None,
    }
}

/// A Featured promotion as drawn, in the shelf being drawn.
pub fn promo_card(mut promo: dom_anchors::PromoCard) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            promo.shelf = p.open_shelf;
            p.promos.push(promo);
        }
    });
}

/// A shelf's row of cards drawn at `r`: its key, for [`shelf_spacing`].
pub fn shelf_row(r: Rect) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.shelves.push(rect(r));
            let module = p.next_shelf_module.take().unwrap_or_default();
            p.shelf_modules.push(module);
            let header = p.next_shelf_header.take();
            p.shelf_headers.push(header);
            p.open_shelf = None;
        }
    });
}

/// Paints the box a theme draws round the row of cards of the shelf about
/// to be registered by [`shelf_row`], `r` being the row's box: Meteor
/// Night's glass `[class*="card"]` matches TIDAL's `._cardContainer_` and
/// boxes each whole row in TIDAL. Negative side margins widen the box
/// (Sunken Tidal's `margin: 0 -100vh` band across the page). False while
/// no theme styles the row, so nothing is drawn.
pub fn paint_shelf_box(ui: &egui::Ui, r: Rect) -> bool {
    if !on() {
        return false;
    }
    let index = with(|s| s.frame.page.as_ref().map_or(0, |p| p.shelves.len()));
    let key = dom_anchors::keys::shelf(index);
    let viewport = viewport();
    let [left, right] = host(&key, |h, vars| {
        let s = &h.style;
        let base = s
            .margin
            .as_deref()
            .map_or([0.0; 4], |v| css::sides(&css::resolve_vars(v, vars), 14.0));
        let side = |v: Option<&String>, fallback: f32| {
            v.and_then(|v| css::length(&css::resolve_vars(v, vars), 14.0, 0.0, viewport))
                .filter(|n| n.is_finite())
                .unwrap_or(fallback)
        };
        let wider = |m: f32| (-m).clamp(0.0, viewport[0].max(0.0));
        Some([
            wider(side(s.margin_left.as_ref(), base[3])),
            wider(side(s.margin_right.as_ref(), base[1])),
        ])
    })
    .unwrap_or([0.0; 2]);
    let r = Rect::from_min_max(
        egui::pos2(r.left() - left, r.top()),
        egui::pos2(r.right() + right, r.bottom()),
    );
    paint_themed_box(ui, &key, r, egui::CornerRadius::ZERO)
}

/// TIDAL's module id of the shelf about to be drawn (`YOUR_FAVORITE_ARTISTS`),
/// which its row's `data-test` carries.
pub fn shelf_module(id: &str) {
    if id.is_empty() {
        return;
    }
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.next_shelf_module = Some(id.to_string());
        }
    });
}

/// The height a theme gives the cover box of the card about to be drawn
/// (`[data-test="horizontal-list--YOUR_FAVORITE_ARTISTS-scroll"]
/// [class*="_imageContainer_"] { height: 300px }`), in points: the cover
/// is that tall and as wide as the card, and an artist's portrait is no
/// longer a circle. `None` without a theme's height: the cover stays square.
pub fn card_cover_height() -> Option<f32> {
    if !on() {
        return None;
    }
    let index = with(|s| s.frame.page.as_ref().map_or(0, |p| p.cards.len()));
    let viewport = viewport();
    host(&dom_anchors::keys::card_cover(index), |h, vars| {
        let v = css::resolve_vars(h.style.height.as_deref()?, vars);
        css::length(&v, 14.0, 0.0, viewport).filter(|px| px.is_finite() && *px >= 16.0)
    })
    .map(|px| px.min(1000.0))
}

/// What a theme's rules on the shelf about to be drawn (`._cardContainer_`:
/// the cotton candy family's `column-gap: 1.02em; padding-top: .6em;
/// margin-bottom: -.55em`) ask of its spacing, in points. `None` without a
/// theme's rules, so the shelf stays as drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShelfSpacing {
    pub column_gap: Option<f32>,
    pub above: f32,
    pub below: f32,
}

pub fn shelf_spacing() -> Option<ShelfSpacing> {
    if !on() {
        return None;
    }
    let index = with(|s| s.frame.page.as_ref().map_or(0, |p| p.shelves.len()));
    // The cards drawn until [`shelf_row`] belong to this shelf.
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.open_shelf = Some(index);
        }
    });
    let key = dom_anchors::keys::shelf(index);
    host(&key, |h, vars| {
        let len = |v: Option<&str>| {
            let v = css::resolve_vars(v?, vars);
            css::length(&v, 14.0, 0.0, [0.0, 0.0])
        };
        let column_gap = len(h.style.column_gap.as_deref());
        let above = len(h.style.padding_top.as_deref()).unwrap_or(0.0);
        let below = len(h.style.margin_bottom.as_deref()).unwrap_or(0.0);
        (column_gap.is_some() || above != 0.0 || below != 0.0).then_some(ShelfSpacing {
            column_gap: column_gap.map(|g| g.clamp(0.0, 64.0)),
            above: above.clamp(0.0, 64.0),
            below: below.clamp(-32.0, 64.0),
        })
    })
}

/// The cover of the card `key` (from [`grid_card`]) is drawn in `r`: gives
/// it its anchors (TIDAL's `._imageContainer_`, `._imageWrapper_` and the
/// picture) and returns what a theme made of them. `None` while no theme
/// styles them, so the cover stays as drawn.
pub fn grid_card_cover(key: &str, r: Rect) -> Option<CoverStyle> {
    use dom_anchors::keys::{card_cover, card_cover_img, card_cover_wrapper};
    let index: usize = key.strip_prefix("card:")?.parse().ok()?;
    note(|f| {
        if let Some(card) = f.page.as_mut().and_then(|p| p.cards.get_mut(index)) {
            card.cover = rect(r);
        }
    });
    if let Some(hit) = theme_boxes(|b| b.covers.get(&index).cloned()) {
        return hit;
    }
    let made = cover_style_uncached(&[
        card_cover(index),
        card_cover_wrapper(index),
        card_cover_img(index),
    ]);
    theme_boxes(|b| b.covers.insert(index, made.clone()));
    made
}

/// The art of an album, playlist or mix header is drawn in `r`: gives it
/// TIDAL's anchors (`._coverArtContainer_ > ._coverArt_ > img`) and returns
/// what a theme made of them (Tidal Light's soft shadow). `None` while no
/// theme styles them, so the art stays as drawn.
/// The header byline's picture drawn at `r` (see
/// [`dom_anchors::keys::BYLINE_PIC`]).
pub fn byline_picture(r: Rect, url: Option<&str>) {
    if !on() {
        return;
    }
    note(|f| {
        if let Some(p) = f.page.as_mut()
            && let Some(r) = rect(r)
        {
            p.byline_picture = Some((r, url.map(str::to_string)));
        }
    });
}

/// The pinned header's cover is drawn in `r`: gives an album's its
/// anchors (TIDAL's `._smallHeader_ > ._coverArt_ > img`) and returns what
/// a theme made of them, with the room its `margin-right` asks after it
/// (Giorgeous's and Sunken Tidal's larger cover, 15 points from the
/// title). `None` while no theme styles it, and on other pages, whose
/// pinned header TIDAL builds otherwise.
pub fn small_header_cover(r: Rect) -> Option<(CoverStyle, f32)> {
    use dom_anchors::keys::{PAGE_SMALL_HEADER_COVER, PAGE_SMALL_HEADER_COVER_IMG};
    if !on() {
        return None;
    }
    let mut album = false;
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.small_header_cover = rect(r);
            album = p.page_id.as_deref() == Some("album");
        }
    });
    if !album {
        return None;
    }
    let slot = usize::MAX - 9;
    let style = match theme_boxes(|b| b.covers.get(&slot).cloned()) {
        Some(hit) => hit,
        None => {
            let made = cover_style_uncached(&[
                PAGE_SMALL_HEADER_COVER.to_string(),
                PAGE_SMALL_HEADER_COVER_IMG.to_string(),
            ]);
            theme_boxes(|b| b.covers.insert(slot, made.clone()));
            made
        }
    };
    let after = margins(PAGE_SMALL_HEADER_COVER)[1].unwrap_or(0.0);
    match style {
        Some(style) => Some((style, after)),
        None if after != 0.0 => Some((CoverStyle::plain(), after)),
        None => None,
    }
}

pub fn hero_cover(r: Rect, radio: bool) -> Option<CoverStyle> {
    use dom_anchors::keys::{HERO_COVER, HERO_COVER_ART, HERO_COVER_IMG};
    if !on() {
        return None;
    }
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.hero = rect(r);
            p.hero_radio = radio;
        }
    });
    // A radio's art and a playlist's have other classes than an album's:
    // kept apart.
    let playlist = with(|s| {
        s.frame
            .page
            .as_ref()
            .is_some_and(|p| p.page_id.as_deref() == Some("playlist"))
    });
    let slot = if radio {
        usize::MAX - 1
    } else if playlist {
        usize::MAX - 8
    } else {
        usize::MAX
    };
    if let Some(hit) = theme_boxes(|b| b.covers.get(&slot).cloned()) {
        return hit;
    }
    let made = cover_style_uncached(&[
        HERO_COVER.to_string(),
        HERO_COVER_ART.to_string(),
        HERO_COVER_IMG.to_string(),
    ]);
    theme_boxes(|b| b.covers.insert(slot, made.clone()));
    made
}

/// A profile page's picture is drawn in `r`: gives it its anchors and
/// returns what a theme made of them (the cotton candy family's tinted,
/// lifted, rounded square that straightens under the pointer). `None`
/// while no theme styles it, so the picture stays as drawn.
pub fn profile_picture(r: Rect) -> Option<CoverStyle> {
    use dom_anchors::keys::{PROFILE_PIC, PROFILE_PIC_IMG};
    if !on() {
        return None;
    }
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.profile_picture = rect(r);
        }
    });
    let slot = usize::MAX - 2;
    if let Some(hit) = theme_boxes(|b| b.covers.get(&slot).cloned()) {
        return hit;
    }
    let made = cover_style_uncached(&[PROFILE_PIC.to_string(), PROFILE_PIC_IMG.to_string()]);
    theme_boxes(|b| b.covers.insert(slot, made.clone()));
    made
}

/// What a theme made of the player bar's cover (`slot` 0) or the now
/// playing view's art (`slot` 1): its corners, shadows, opacity and `filter`
/// (a colour change, `blur()`, `drop-shadow()`), from the rules for the
/// picture and its boxes. `None` while no theme styles it, so the cover is
/// drawn as it was.
pub fn playing_cover_style(slot: usize) -> Option<CoverStyle> {
    use dom_anchors::keys::{COVER, COVER_IMG, NP_ARTWORK, NP_ARTWORK_IMG};
    if !on() {
        return None;
    }
    let key = usize::MAX - 3 - slot;
    if let Some(hit) = theme_boxes(|b| b.covers.get(&key).cloned()) {
        return hit;
    }
    let boxes: [&str; 2] = if slot == 0 {
        [COVER, COVER_IMG]
    } else {
        [NP_ARTWORK, NP_ARTWORK_IMG]
    };
    let made = cover_style_uncached(&boxes.map(str::to_string));
    theme_boxes(|b| b.covers.insert(key, made.clone()));
    made
}

/// What a theme's rules on a card's cover (`img`, `[class*="image"]`,
/// `[class*="_card_"] [class*="_imageContainer_"]`) come to: the three
/// boxes sit on one another, so the innermost corner radius shows, each box's
/// shadow and opacity stack, and the outer box's `transform: scale()` grows
/// the whole cover (Lunallena's hover zoom).
#[derive(Clone, Debug, PartialEq)]
pub struct CoverStyle {
    /// Corner radius in points; none keeps the app's own.
    pub radius: Option<f32>,
    /// Per-corner radii (`nw`, `ne`, `se`, `sw`) when a theme sets corners.
    pub corners: Option<egui::CornerRadius>,
    pub opacity: f32,
    pub scale: f32,
    /// `translate` / `translateX` / `translateY` of the boxes' transforms,
    /// in points, applied after the scale (the profile picture's lift).
    pub offset: egui::Vec2,
    pub shadows: Vec<egui::Shadow>,
    /// Full floating-point CSS `box-shadow` and `drop-shadow()` layers for
    /// analytical `shadow_shader` rendering.
    pub box_shadows: Vec<super::theme_layout::BoxShadowLayer>,
    /// The colour functions of the boxes' `filter`s, outermost first
    /// (`sepia(.95) hue-rotate(256deg)`), as one filter.
    pub filter: Option<crate::css_filter::ColorFilter>,
    /// The transition of the boxes' `transform` / `opacity` / `filter`:
    /// the cover moves to a new style (a hover) over it instead of at once.
    pub transition: Option<crate::motion::Transition>,
    /// An artist's picture where a theme's rule beats TIDAL's circle on it
    /// (`._artistVariant_ ._round_`): the corner radius of the picture's
    /// boxes inside its container (Tidal TUI's `[class*="image"] {
    /// border-radius: var(--border-radius) !important }`, no value: square).
    /// `None` keeps the circle.
    pub portrait: Option<f32>,
}

/// A percentage `border-radius` of half or more: TIDAL's circle.
fn circle_radius(value: &str) -> bool {
    value
        .trim()
        .trim_end_matches("!important")
        .trim()
        .strip_suffix('%')
        .and_then(|p| p.trim().parse::<f32>().ok())
        .is_some_and(|p| p >= 50.0)
}

impl CoverStyle {
    /// A cover as drawn: no theme's corners, shadows, filter or transform.
    pub fn plain() -> Self {
        Self {
            radius: None,
            corners: None,
            opacity: 1.0,
            scale: 1.0,
            offset: egui::Vec2::ZERO,
            shadows: Vec::new(),
            box_shadows: Vec::new(),
            filter: None,
            transition: None,
            portrait: None,
        }
    }
}

fn cover_style_uncached(boxes: &[String]) -> Option<CoverStyle> {
    let viewport = viewport();
    let mut style = CoverStyle::plain();
    let mut filters = String::new();
    let mut any = false;
    let mut hidden = false;
    // The radii of the boxes inside the outermost, for an artist's picture:
    // any circle left there keeps it round.
    let mut circle = false;
    let mut inner_radius: Option<f32> = None;
    // Outermost first: a later radius is the one that shows.
    for (depth, key) in boxes.iter().enumerate() {
        let seen = host(key, |h, vars| {
            if h.hidden() {
                // `display: none` / `visibility: hidden` on the cover or a
                // box around it (element-hider on an artist card's picture):
                // nothing of the cover is painted.
                hidden = true;
                return Some(());
            }
            let s = &h.style;
            let mut found = false;
            // A radius named by a variable TIDAL defines and Tidalfast does
            // not (Lunallena's `var(--market-core-radius-100)`) is left to
            // the boxes outside it. TIDAL's own circle on an artist's
            // picture (a percentage) is the native shape, not a theme's.
            let radius = s
                .border_radius
                .as_deref()
                .map(|r| css::resolve_vars(r, vars))
                .filter(|r| !r.contains("var("));
            if let Some(r) = radius {
                if circle_radius(&r) {
                    circle |= depth > 0;
                } else {
                    let radii =
                        super::theme_layout::radii(s.border_radius.as_deref(), vars, viewport);
                    let nw = f32::from(radii.nw);
                    style.radius = Some(nw);
                    style.corners = Some(radii);
                    if depth > 0 {
                        inner_radius = Some(inner_radius.map_or(nw, |m| m.max(nw)));
                    }
                    found = true;
                }
            }
            if let Some(o) = s
                .opacity
                .as_deref()
                .and_then(|v| css::opacity(&css::resolve_vars(v, vars)))
            {
                style.opacity *= o;
                found = true;
            }
            underlay::claim_filter();
            if let Some(raw_filter) = s.filter.as_deref() {
                let resolved_filter = resolve_vars_cow(raw_filter, vars);
                if let Some(o) = function_factor(&resolved_filter, "opacity") {
                    style.opacity *= o.clamp(0.0, 1.0);
                    found = true;
                }
                filters.push(' ');
                filters.push_str(&resolved_filter);
            }
            if let Some(t) = ["transform", "opacity", "filter", "border-radius"]
                .iter()
                .find_map(|p| super::theme_motion::transition_for(s, p))
            {
                style.transition = Some(t);
            }
            if let Some(raw_transform) = s.transform.as_deref() {
                underlay::claim_transform();
                let resolved_xf = resolve_vars_cow(raw_transform, vars);
                if let Some(k) = super::theme_motion::transform_scale(&resolved_xf)
                    .or_else(|| function_factor(&resolved_xf, "scale"))
                {
                    style.scale *= k.clamp(0.5, 2.0);
                    found = true;
                }
                let moved = translation_in(&resolved_xf, 14.0, viewport);
                if moved != egui::Vec2::ZERO {
                    style.offset += moved;
                    found = true;
                }
            }
            let layers =
                super::theme_layout::box_shadows(s.box_shadow.as_deref(), vars, viewport, 14.0);
            if !layers.is_empty() {
                for l in &layers {
                    if !l.inset {
                        style.shadows.push(egui::epaint::Shadow {
                            offset: [
                                l.offset_x.clamp(-64.0, 64.0).round() as i8,
                                l.offset_y.clamp(-64.0, 64.0).round() as i8,
                            ],
                            blur: l.blur.clamp(0.0, 96.0).round() as u8,
                            spread: l.spread.clamp(0.0, 64.0).round() as u8,
                            color: l.color,
                        });
                    }
                }
                style.box_shadows.extend(layers);
                found = true;
            }
            found.then_some(())
        });
        any |= seen.is_some();
    }
    if !circle {
        style.portrait = inner_radius;
    }
    style.filter = crate::css_filter::ColorFilter::parse(&filters);
    any |= style.filter.is_some();
    // `drop-shadow()` is the picture's shape, shadowed: a box shadow of the
    // same size and colour behind it (the variables are resolved already).
    let none = BTreeMap::new();
    for args in crate::css_filter::drop_shadows(&filters) {
        let layers = super::theme_layout::box_shadows(Some(args), &none, viewport, 14.0);
        for l in layers {
            if !l.inset {
                style.shadows.push(egui::epaint::Shadow {
                    offset: [
                        l.offset_x.clamp(-64.0, 64.0).round() as i8,
                        l.offset_y.clamp(-64.0, 64.0).round() as i8,
                    ],
                    blur: l.blur.clamp(0.0, 96.0).round() as u8,
                    spread: l.spread.clamp(0.0, 64.0).round() as u8,
                    color: l.color,
                });
            }
            style.box_shadows.push(l);
            any = true;
        }
    }
    if hidden {
        style.opacity = 0.0;
        style.shadows.clear();
        style.box_shadows.clear();
        style.transition = None;
    }
    any.then_some(style)
}

/// The `translate`, `translateX` and `translateY` in a `transform`, in
/// points (lengths in `em` are of TIDAL's 14-point text).
fn translation(transform: &str) -> egui::Vec2 {
    translation_in(transform, 14.0, [0.0, 0.0])
}

/// [`translation`] with `em` and `viewport` for viewport-relative units.
fn translation_in(transform: &str, em: f32, viewport: [f32; 2]) -> egui::Vec2 {
    let lower = transform.to_ascii_lowercase();
    let mut total = egui::Vec2::ZERO;
    let mut rest = lower.as_str();
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .trim()
            .rsplit([' ', ')'])
            .next()
            .unwrap_or("")
            .trim();
        let Some(close) = anchor_look::matching_paren(&rest[open..]) else {
            break;
        };
        let args = anchor_look::split_top_args(&rest[open + 1..open + close]);
        let len = |v: &str| css::length(v.trim(), em, 0.0, viewport).unwrap_or(0.0);
        match name {
            "translate" | "translate3d" => {
                total.x += args.first().map_or(0.0, |a| len(a));
                total.y += args.get(1).map_or(0.0, |a| len(a));
            }
            "translatex" => total.x += args.first().map_or(0.0, |a| len(a)),
            "translatey" => total.y += args.first().map_or(0.0, |a| len(a)),
            _ => {}
        }
        rest = &rest[open + close + 1..];
    }
    total
}

/// The number (or percentage) in `name(...)` of a `filter` or `transform`
/// value (`grayscale(0%) opacity(50%)`, `scale(1.03)`).
fn function_factor(value: &str, name: &str) -> Option<f32> {
    let lower = value.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find(name) {
        let before = rest[..at].chars().next_back();
        rest = &rest[at + name.len()..];
        if before.is_some_and(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let Some(args) = rest.strip_prefix('(') else {
            continue;
        };
        let arg = args.split([')', ',']).next()?.trim();
        let n = match arg.strip_suffix('%') {
            Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
            None => arg.parse::<f32>().ok()?,
        };
        return n.is_finite().then_some(n);
    }
    None
}

/// The artist's name in the artist page's header, as drawn.
pub fn artist_name(r: Rect) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.artist_name = rect(r);
        }
    });
}

/// The artist page's header box, where the portrait is painted.
pub fn artist_header(r: Rect) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.artist_header = rect(r);
        }
    });
}

/// A theme's box for a card (`[class="_card_38c6c04"]`, Meteor Night's
/// `[data-test="grid-item"]` glass): its fill and corners, and the padding
/// that insets the card's cover and words. Its gradients, glass and border
/// are [`paint_host_layers`]'. `None` when no theme paints the card.
pub fn grid_card_style(key: &str) -> Option<GridCardStyle> {
    if !on() {
        return None;
    }
    if let Some(hit) = theme_boxes(|b| b.grid.get(key).copied()) {
        return hit;
    }
    let made = grid_card_style_uncached(key);
    theme_boxes(|b| b.grid.insert(key.to_string(), made));
    made
}

fn grid_card_style_uncached(key: &str) -> Option<GridCardStyle> {
    let vp = viewport();
    host(key, |h, vars| {
        if h.hidden() {
            return None;
        }
        let has_backdrop = h.style.backdrop_filter.as_deref().is_some_and(|v| {
            super::backdrop::Backdrop::parse(&resolve_vars_cow(v, vars)).is_some()
        }) || backdrop_of(h, vars).is_some();
        let fill = if has_backdrop {
            unveiled_fill(h, vars)
        } else {
            style_color(&h.style, |s| s.background_color.as_ref(), vars)
        }
        .filter(|c| c.a() > 0);
        let image = h
            .style
            .background_image
            .as_deref()
            .is_some_and(|v| !v.trim().eq_ignore_ascii_case("none"));
        let border = h
            .style
            .border
            .as_deref()
            .and_then(|b| css::border(&css::resolve_vars(b, vars)))
            .is_some_and(|(w, c)| w > 0.0 && c.a() > 0);
        if fill.is_none() && !image && !border && !has_backdrop {
            return None;
        }
        let corners = super::theme_layout::radii(h.style.border_radius.as_deref(), vars, vp);
        let radius = h
            .style
            .border_radius
            .as_deref()
            .and_then(|v| css::length(&css::resolve_vars(v, vars), 14.0, 0.0, vp))
            .unwrap_or_else(|| f32::from(corners.nw));
        // At most a fifth of a card's side, so the cover stays a cover.
        underlay::claim_layout();
        let padding = h
            .style
            .padding
            .as_deref()
            .map_or([0.0; 4], |v| css::sides(&css::resolve_vars(v, vars), 14.0))
            .map(|p| p.clamp(0.0, 24.0));
        Some(GridCardStyle {
            fill,
            radius,
            corners,
            padding,
            has_backdrop,
        })
    })
}

/// A theme's box for a card (see [`grid_card_style`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridCardStyle {
    pub fill: Option<Color32>,
    /// Corner radius in points.
    pub radius: f32,
    /// Full per-corner radii (`nw`, `ne`, `se`, `sw`).
    pub corners: egui::CornerRadius,
    /// [top, right, bottom, left] in points.
    pub padding: [f32; 4],
    /// Whether the card declares an active `backdrop-filter` (painted via
    /// [`paint_host_layers`]).
    pub has_backdrop: bool,
}

/// A theme's fills for the quality badge (see [`quality_badge`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThemedBadge {
    /// The badge's own background.
    pub fill: Option<Color32>,
    /// The tier gradient's, over it.
    pub layer: Option<Color32>,
    /// Corner radius in points (the gradient's, else the badge's).
    pub radius: Option<f32>,
    /// The badge's look goes beyond a flat fill (Tidal Light's gradient,
    /// border and shadows): drawn whole.
    pub boxed: bool,
    /// The tier gradient's anchor, when it paints a look of its own.
    pub gradient: Option<&'static str>,
}

/// A theme's colours for a header pill (see [`header_pill`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeaderPill {
    pub fill: Option<Color32>,
    pub ink: Option<Color32>,
    pub border: Option<(f32, Color32)>,
    pub radius: Option<f32>,
}

/// The account button in the top bar.
/// The account button is drawn at `r`, its picture from `src`.
pub fn profile(r: Rect, src: Option<&str>) {
    note(|f| {
        f.shell.profile = rect(r);
        f.shell.profile_src = src.map(str::to_string);
    });
}

/// Tests: a plugin's `element.click()` on the native widget `key`.
#[cfg(test)]
pub fn test_click(key: &str) {
    with(|s| s.click_pending.push(key.to_string()));
}

/// A plugin clicked the native widget `key` with `element.click()`: true
/// once per click.
pub fn take_click(key: &str) -> bool {
    with(|s| {
        let before = s.click_pending.len();
        s.click_pending.retain(|k| k != key);
        s.click_pending.len() != before
    })
}

/// The injected header group placed immediately before a track table's
/// `:time-col` header. Resolves each `:time-col` in `sent` to its preceding
/// host sibling (matching [`before_anchor`]) so playlists (`:added-col`),
/// album-column tables (`:album-col`), and albums (`:artist-col`) all match
/// generically. Falls back to well-known preceding column keys before `sent`
/// is populated.
fn extra_header_slot<'a>(
    o: &'a DomOverlay,
    sent: Option<&HostTree>,
) -> Option<&'a crate::luna::dom::Injected> {
    if o.injected.is_empty() {
        return None;
    }
    if let Some(tree) = sent {
        let mut best: Option<&crate::luna::dom::Injected> = None;
        for node in &tree.nodes {
            if !node.key.ends_with(":time-col") {
                continue;
            }
            let prev = tree
                .nodes
                .iter()
                .take_while(|n| n.key != node.key)
                .filter(|n| n.parent == node.parent)
                .last();
            let (anchor, position) = match prev {
                Some(p) => (p.key.as_str(), Position::After),
                None => (node.parent.as_deref().unwrap_or(""), Position::Prepend),
            };
            if let Some(inj) = o
                .injected
                .iter()
                .find(|i| i.anchor == anchor && i.position == position && !i.nodes.is_empty())
                && best.is_none_or(|b| inj.nodes.len() > b.nodes.len())
            {
                best = Some(inj);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    o.injected
        .iter()
        .filter(|i| {
            !i.nodes.is_empty()
                && ((i.position == Position::After
                    && (i.anchor.ends_with(":added-col")
                        || i.anchor.ends_with(":album-col")
                        || i.anchor.ends_with(":artist-col")
                        || i.anchor.ends_with(":title-col")
                        || i.anchor.ends_with(":bpm-col")
                        || i.anchor.ends_with(":key-col")))
                    || (i.position == Position::Before && i.anchor.ends_with(":time-col")))
        })
        .max_by_key(|i| i.nodes.len())
}

/// The columns plugins put before the time column: header cells inserted
/// before `span[role=columnheader]._timeColumn_`, each its `min-width` (0
/// without one), in order.
fn extra_column_mins(
    o: &DomOverlay,
    sent: Option<&HostTree>,
) -> (Vec<f32>, Option<(String, Position)>) {
    let Some(inj) = extra_header_slot(o, sent) else {
        return (Vec::new(), None);
    };
    let mins = inj
        .nodes
        .iter()
        .map(|n| {
            let read = |v: &Option<String>| css::length(v.as_deref()?, 12.0, 0.0, [0.0, 0.0]);
            read(&n.style.min_width)
                .unwrap_or(0.0)
                .max(read(&n.style.width).unwrap_or(0.0))
        })
        .collect();
    (mins, Some((inj.anchor.clone(), inj.position)))
}

fn recompute_extra_cols(s: &mut State) {
    let (cols, header) = extra_column_mins(&s.overlay, s.sent.as_deref());
    s.extra_cols = cols;
    s.extra_header = header;
}

/// Fast check: whether Luna is on and at least one plugin injected DOM nodes.
#[inline]
pub fn has_injected() -> bool {
    if !on() {
        return false;
    }
    if let Some(has) = in_page(|p| !p.overlay.injected.is_empty()) {
        return has;
    }
    with(|s| s.overlay.version != 0 && !s.overlay.injected.is_empty())
}

/// The widths of the columns plugins insert before the time column, in
/// order. A heading cloned from TIDAL's time heading (Tidal Tags) is as
/// wide as the time column, `time`, or its own `min-width` where that is
/// more: Tidal Tags' BITRATE 100, SAMPLE RATE 110 and DEPTH (40) the time
/// column's. Empty without plugins that add columns.
pub fn extra_column_widths(time: f32) -> Vec<f32> {
    if !on() {
        return Vec::new();
    }
    with(|s| s.extra_cols.iter().map(|min| min.max(time)).collect())
}

/// What track rows put before their buttons last frame becomes the width
/// the buttons column grows by this frame.
fn rotate_row_actions(ctx: &egui::Context, s: &mut State) {
    let now = std::mem::take(&mut s.row_actions_now);
    if (now - s.row_actions).abs() > 0.5 {
        s.row_actions = now;
        ctx.request_repaint();
    }
}

/// A row drew `width` points of plugin elements before its buttons
/// (quick-queue's button, see-through until the row is hovered).
pub fn note_row_actions(width: f32) {
    if on() {
        with(|s| s.row_actions_now = s.row_actions_now.max(width));
    }
}

/// How much wider plugins make the track table's buttons column: TIDAL's
/// is as wide as its widest row's buttons, so every row's other columns
/// make room (quick-queue moves the artist and time columns left).
pub fn row_actions_width() -> f32 {
    if !on() {
        return 0.0;
    }
    with(|s| s.row_actions)
}

/// How wide the extra columns are together (0 without plugins that add
/// them), beside a time column `time` wide.
#[inline]
pub fn extra_columns(time: f32) -> f32 {
    if !on() {
        return 0.0;
    }
    with(|s| s.extra_cols.iter().map(|min| min.max(time)).sum())
}

/// Where plugin nodes inserted just before the host element `key` are
/// reported: after its previous sibling, else first in its parent.
pub fn before_anchor(key: &str) -> Option<(String, Position)> {
    with(|s| {
        let tree = s.sent.as_ref()?;
        let me = tree.nodes.iter().find(|n| n.key == key)?;
        let prev = tree
            .nodes
            .iter()
            .take_while(|n| n.key != key)
            .filter(|n| n.parent == me.parent)
            .last();
        Some(match prev {
            Some(p) => (p.key.clone(), Position::After),
            None => (me.parent.clone().unwrap_or_default(), Position::Prepend),
        })
    })
}

/// Elements injected just before `key`, drawn as a row at `point`.
pub fn slot_before(
    ui: &mut egui::Ui,
    key: &str,
    point: egui::Pos2,
    align: egui::Align2,
) -> Option<Rect> {
    let (anchor, position) = before_anchor(key)?;
    super::plugin_slots::at(ui, &anchor, position, point, align)
}

/// The heading cells plugins inserted before the time heading, as columns
/// [`extra_column_widths`] wide from `point`, in the headings' `look`.
pub fn extra_header(
    ui: &mut egui::Ui,
    point: egui::Pos2,
    widths: &[f32],
    look: super::plugin_slots::Look,
) {
    if !on() {
        return;
    }
    let Some((anchor, position)) = with(|s| s.extra_header.clone()) else {
        return;
    };
    super::plugin_slots::columns(ui, &anchor, position, point, widths, look);
}

/// The cells plugins inserted before a row's duration, as columns
/// [`extra_column_widths`] wide from `point`, in the row's `look`.
pub fn extra_cells(
    ui: &mut egui::Ui,
    duration_key: &str,
    point: egui::Pos2,
    widths: &[f32],
    look: super::plugin_slots::Look,
) {
    if let Some((anchor, position)) = before_anchor(duration_key) {
        super::plugin_slots::columns(ui, &anchor, position, point, widths, look);
    }
}

/// Where a table drew the headings a plugin may look for.
pub struct ListHeadings {
    /// The time heading (`:time-col`, which Tidal Tags clones).
    pub time: Option<Rect>,
    pub album: Option<Rect>,
    pub added: Option<Rect>,
    /// BPM and KEY, on a table that shows them.
    pub bpm: Option<Rect>,
    pub key: Option<Rect>,
}

/// The table drawn last under the app's list id `list`: the app names
/// every list of songs given one by one `tracks`, and a page can draw
/// several (Home's top tracks and recommendations, a page's song
/// shelves), each a table of its own (`tracks`, `tracks#2`, ...).
fn last_table<'a>(
    lists: &'a mut [dom_anchors::TrackList],
    list: &str,
) -> Option<&'a mut dom_anchors::TrackList> {
    lists.iter_mut().rev().find(|l| table_of(&l.id, list))
}

/// Whether the table `id` is (one of) the app's list `list`.
fn table_of(id: &str, list: &str) -> bool {
    id.strip_prefix(list)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('#'))
}

/// The table under `list` this pass's drawing adds to: a new one when
/// `fresh` says the last one is done (another table's heading or rows).
fn table_slot(
    lists: &mut Vec<dom_anchors::TrackList>,
    list: &str,
    fresh: impl Fn(&dom_anchors::TrackList) -> bool,
) -> usize {
    let tables = lists.iter().filter(|l| table_of(&l.id, list)).count();
    match lists.iter().rposition(|l| table_of(&l.id, list)) {
        Some(pos) if !fresh(&lists[pos]) => pos,
        _ => {
            lists.push(dom_anchors::TrackList {
                id: if tables == 0 {
                    list.to_string()
                } else {
                    format!("{list}#{}", tables + 1)
                },
                ..Default::default()
            });
            lists.len() - 1
        }
    }
}

/// The column headings above `list`'s rows (`list:<l>:header`), each where
/// the table drew it.
pub fn list_header(list: &str, header: Rect, headings: ListHeadings) {
    if !on() {
        return;
    }
    with(|s| {
        s.row_table = None;
        // A heading after a table's heading or rows starts another table.
        let pos = table_slot(&mut s.frame.lists, list, |l| {
            l.header_rect.is_some() || !l.rows.is_empty()
        });
        let l = &mut s.frame.lists[pos];
        l.header_rect = rect(header);
        l.time_header_rect = headings.time.and_then(rect);
        l.album_header_rect = headings.album.and_then(rect);
        l.added_header_rect = headings.added.and_then(rect);
        l.bpm_header_rect = headings.bpm.and_then(rect);
        l.key_header_rect = headings.key.and_then(rect);
    });
}

/// A visible track row of `list`. `fill` adds the row's facts; rows
/// outside the clip rect are skipped. Also scrolls the row into view when
/// a plugin asked for it.
pub fn row(ui: &egui::Ui, list: &str, index: usize, r: Rect, fill: impl FnOnce(&mut TrackRow)) {
    if !on() || !ui.clip_rect().intersects(r) {
        return;
    }
    let (pos, scroll) = with(|s| {
        // A table draws its rows in order: a row at or above the last
        // one's index is another table's under the same name.
        let pos = table_slot(&mut s.frame.lists, list, |l| {
            l.rows.last().is_some_and(|last| last.index >= index)
        });
        let table = s.frame.lists[pos].id.as_str();
        let hit = if let Some(pending) = s.scroll_pending.as_deref() {
            let matched = with_row_key(table, index, |k| k == pending)
                || (table != list && with_row_key(list, index, |k| k == pending));
            if matched {
                s.scroll_pending = None;
            }
            matched
        } else {
            false
        };
        if let Some((ref mut l_buf, ref mut idx, ref mut t_buf)) = s.row_table {
            l_buf.clear();
            l_buf.push_str(list);
            *idx = index;
            t_buf.clear();
            t_buf.push_str(table);
        } else {
            s.row_table = Some((list.to_string(), index, table.to_string()));
        }
        (pos, hit)
    });
    let mut row = TrackRow {
        index,
        rect: rect(r),
        ..TrackRow::default()
    };
    fill(&mut row);
    with(|s| {
        let l = &mut s.frame.lists[pos];
        l.rect = Some(match l.rect {
            Some([x, y, w, h]) => {
                let top = y.min(r.top());
                let bottom = (y + h).max(r.bottom());
                [x.min(r.left()), top, w.max(r.width()), bottom - top]
            }
            None => [r.left(), r.top(), r.width(), r.height()],
        });
        l.rows.push(row);
    });
    if scroll {
        ui.scroll_to_rect(r, Some(egui::Align::Center));
    }
}

/// The title cell of a row [`row`] described: until it is known the cell
/// has the row's rect, so elements a plugin positions in the cell
/// (star-ratings' `right: 32px` stars) would land at the row's right end,
/// outside the cell they are clipped to.
pub fn row_title_rect(list: &str, index: usize, r: Rect) {
    if !on() {
        return;
    }
    with(|s| {
        if let Some(row) = last_table(&mut s.frame.lists, list)
            .and_then(|l| l.rows.iter_mut().rev().find(|row| row.index == index))
        {
            row.title_rect = rect(r);
        }
    });
}

/// Notes something more about the row [`row`] described in `list` at
/// `index` (the boxes of its words).
pub fn row_note(list: &str, index: usize, f: impl FnOnce(&mut dom_anchors::TrackRow)) {
    if !on() {
        return;
    }
    with(|s| {
        if let Some(row) = last_table(&mut s.frame.lists, list)
            .and_then(|l| l.rows.iter_mut().rev().find(|row| row.index == index))
        {
            f(row);
        }
    });
}

/// Where a row [`row`] described drew its index column (`None`: it has
/// none) and its "…", add to playlist and heart buttons.
pub fn row_controls(list: &str, index: usize, number: Option<Rect>, buttons: [Option<Rect>; 3]) {
    if !on() {
        return;
    }
    with(|s| {
        if let Some(row) = last_table(&mut s.frame.lists, list)
            .and_then(|l| l.rows.iter_mut().rev().find(|row| row.index == index))
        {
            row.number_rect = number.and_then(rect);
            row.buttons = buttons.map(|b| b.and_then(rect));
        }
    });
}

/// The Added by and Date added cells a row [`row`] described shows (each
/// `None` while its column is not drawn), as the words the cells hold.
pub fn row_added(list: &str, index: usize, added_by: Option<&str>, added: Option<&str>) {
    if !on() {
        return;
    }
    with(|s| {
        if let Some(row) = last_table(&mut s.frame.lists, list)
            .and_then(|l| l.rows.iter_mut().rev().find(|row| row.index == index))
        {
            row.added_by = added_by.map(str::to_string);
            row.added = added.map(str::to_string);
        }
    });
}

/// The id at the end of a `tidal:<kind>:<id>` URI.
pub fn uri_id(uri: &str) -> String {
    uri.rsplit(':').next().unwrap_or(uri).to_string()
}

/// Artists as DOM links.
pub fn artist_links(artists: &[crate::api::models::ArtistRef]) -> Vec<dom_anchors::Link> {
    artists
        .iter()
        .map(|a| dom_anchors::Link {
            id: a.id.clone().unwrap_or_default(),
            name: a.name.clone(),
        })
        .collect()
}

/// Which table under `list` holds row `index` right now: after [`row`]
/// has placed it in this pass, that table's id; before it, the table
/// `table_slot` will choose for it (`tracks`, or `tracks#2` for a
/// second table on the same page).
pub fn row_table(list: &str, index: usize) -> String {
    if !on() {
        return list.to_string();
    }
    with(|s| {
        if let Some((l, i, table)) = &s.row_table
            && l == list
            && *i == index
        {
            return table.clone();
        }
        // Before the row is placed: where `row` will put it.
        let tables = s
            .frame
            .lists
            .iter()
            .filter(|t| table_of(&t.id, list))
            .count();
        match s.frame.lists.iter().rev().find(|t| table_of(&t.id, list)) {
            Some(last) if last.rows.last().is_some_and(|r| r.index >= index) => {
                format!("{list}#{}", tables + 1)
            }
            Some(last) => last.id.clone(),
            None => list.to_string(),
        }
    })
}

/// The name of the table row `index` of `context` is drawn in: the list
/// id, or for a page's later table of songs given one by one its own name
/// (`tracks#2`), as [`row`] places it. Each table's rows read their own
/// table's elements.
pub fn row_list(context: &crate::model::RowContext, index: usize) -> Cow<'_, str> {
    let list = list_id(context);
    // Only a list of songs given one by one shares its name with other
    // tables; an album's, a playlist's or the queue's rows are its own.
    if !on() || !matches!(context, crate::model::RowContext::Uris(_)) {
        return Cow::Borrowed(list);
    }
    Cow::Owned(row_table(list, index))
}

/// A stable list id for a row context (`album:<id>`, `queue`, ...),
/// borrowed from it: each drawn row asks for it a dozen times.
pub fn list_id(context: &crate::model::RowContext) -> &str {
    use crate::model::RowContext;
    match context {
        RowContext::Context { uri, .. }
        | RowContext::View {
            context_uri: uri, ..
        } => uri.strip_prefix("tidal:").unwrap_or(uri),
        RowContext::Uris(_) => "tracks",
        RowContext::Queue => "queue",
    }
}

/// A song row's facts for its `tracklist-row` anchor.
pub fn fill_row(
    row: &mut TrackRow,
    item: &crate::api::models::PlayableItem,
    selected: bool,
    playing: bool,
) {
    row.track_id = item
        .id()
        .map(str::to_string)
        .unwrap_or_else(|| uri_id(item.uri()));
    row.title = item.name().to_string();
    row.duration = Some(item.duration_ms() as f32 / 1000.0);
    row.selected = selected;
    row.playing = playing;
    let crate::api::models::PlayableItem::Track(t) = item;
    row.explicit = t.explicit;
    row.artists = artist_links(&t.artists);
    row.album = t.album.as_ref().map(|a| dom_anchors::Link {
        id: a.id.clone(),
        name: a.name.clone(),
    });
}

/// The label of the next row of the open context menu as a plugin left it
/// on the row's DOM label (a translation, uwu-ifier), else `native`.
pub fn next_menu_label(native: &str) -> Cow<'_, str> {
    if !on() {
        return Cow::Borrowed(native);
    }
    let key = with(|s| {
        dom_anchors::keys::menu_item(s.frame.context_menu.as_ref().map_or(0, |m| m.items.len()))
    });
    text(&format!("{key}:label"), native)
}

/// A theme's style for the next row of the open context menu (see
/// [`nav_style`]): the row's own (`._actionItem_`) and, for the words, the
/// colour on its label (`._actionTextInner_`). `None` while Luna is off or
/// no theme styles the row.
pub fn next_menu_row_style() -> Option<NavStyle> {
    if !on() {
        return None;
    }
    let key = with(|s| {
        dom_anchors::keys::menu_item(s.frame.context_menu.as_ref().map_or(0, |m| m.items.len()))
    });
    let row = nav_style(&key);
    let label_key = format!("{key}:label");
    let label = nav_style(&label_key).and_then(|l| l.color);
    match (row, label) {
        (None, None) => None,
        (row, label) => {
            let mut style = row.unwrap_or_default();
            style.color = label.or(style.color);
            Some(style)
        }
    }
}

/// The app's language this frame (see `State::locale`).
pub fn set_locale(locale: crate::i18n::Locale) {
    with(|s| s.locale = locale);
}

/// The open context menu is about a `subject` (`track`, `album`, ...):
/// TIDAL names some rows by it (Credits is `show-track-info` or
/// `show-album-info`).
pub fn menu_subject(subject: &'static str) {
    if on() {
        with(|s| s.menu_subject = Some(subject));
    }
}

/// TIDAL 2.46.0's `data-test` of each context menu row (its bundle's menu
/// items), by Tidalfast's English label and, where TIDAL tells them apart,
/// the menu's subject. Rows TIDAL does not have get none, as a plugin's
/// rows in TIDAL's menu have none.
const TIDAL_MENU_IDS: &[(Option<&str>, &str, &str)] = &[
    (None, "Play next", "play-next"),
    (None, "Play now", "play-now"),
    (None, "Add to queue", "add-to-queue"),
    (None, "Add to playlist", "add-to-playlist"),
    (
        None,
        "Add to My Collection",
        "add-to-remove-from-collection",
    ),
    (
        None,
        "Remove from My Collection",
        "add-to-remove-from-collection",
    ),
    (None, "Save for Later", "save-for-later"),
    (None, "Remove from Save for Later", "save-for-later"),
    (None, "Go to track radio", "track-radio"),
    (None, "Go to artist radio", "artist-radio"),
    (None, "Go to album", "go-to-album"),
    (None, "Go to artist", "go-to-artist"),
    (Some("album"), "Credits", "show-album-info"),
    (None, "Credits", "show-track-info"),
    (None, "Share", "share"),
    (None, "Copy link", "copy-share-link"),
    (None, "Copy embed code", "share-embed"),
    (None, "Invite as collaborator", "share-invite-collaborator"),
    (None, "Bio", "artist-info"),
    (Some("track"), "Block", "block-track"),
    (None, "Block", "block-artist"),
    (None, "Unblock", "unblock"),
    (None, "Follow", "toggle-follow"),
    (None, "Unfollow", "toggle-follow"),
    (None, "Remove from playlist", "contextmenu-delete"),
    (None, "Edit playlist", "playlist-edit"),
    (None, "Delete playlist", "delete-playlist"),
    (None, "Make private", "toggle-playlist-public"),
    (None, "Make public", "toggle-playlist-public"),
    (None, "Move to folder", "move-to-folder"),
    (None, "Collaborators", "playlist-collaborators"),
    (None, "Create new playlist", "create-new-playlist"),
    (None, "Create folder", "create-folder"),
    (None, "Shuffle", "shuffle"),
];

/// The `data-test` TIDAL gives the menu row labelled `label` (in
/// `locale`), if it has that row.
fn tidal_menu_id(
    locale: crate::i18n::Locale,
    subject: Option<&str>,
    label: &str,
) -> Option<&'static str> {
    TIDAL_MENU_IDS
        .iter()
        .find(|(about, english, _)| {
            about.is_none_or(|a| Some(a) == subject)
                && crate::i18n::gettext(locale, english) == label
        })
        .map(|(_, _, id)| *id)
}

/// A row of an open context menu: becomes a `[data-type=contextmenu-item]`
/// whose link's `data-test` is TIDAL's for that row (`TIDAL_MENU_IDS`).
/// Clicks go to plugins listening on the item (track-radio).
/// The context menu's header as drawn in `ui`.
pub fn menu_header(ui: &egui::Ui, header: dom_anchors::MenuHeader) {
    if !on() {
        return;
    }
    let layer = ui.layer_id();
    let mine = with(|s| {
        let menu = s.frame.context_menu.get_or_insert_with(Default::default);
        if *s.menu_layer.get_or_insert(layer) == layer {
            menu.header = Some(header);
            true
        } else {
            false
        }
    });
    if mine {
        underlay::part_painted(ui, dom_anchors::keys::CONTEXT_MENU_BOX);
        underlay::claim_words_of(dom_anchors::keys::CONTEXT_MENU_TITLE);
    }
}

pub fn menu_item(ui: &mut egui::Ui, label: &str, enabled: bool, response: &egui::Response) {
    if !on() {
        return;
    }
    let r = response.rect;
    // The menu's box is TIDAL's `div._contextMenu_`: everything drawn in the
    // menu so far (the header with the song's cover and title, the rows)
    // inside the frame's 4-point padding. A submenu's rows, a popup of
    // their own, leave it as it is.
    let layer = ui.layer_id();
    let content = ui
        .min_rect()
        .union(r)
        .expand(f32::from(super::widgets::MENU_INSET));
    let (index, mine) = with(|s| {
        let playlist = s.next_playlist.take();
        let menu = s.frame.context_menu.get_or_insert_with(Default::default);
        let mine = *s.menu_layer.get_or_insert(layer) == layer;
        if mine {
            let grown = match menu.rect {
                Some([x, y, w, h]) => {
                    content.union(Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)))
                }
                None => content,
            };
            menu.rect = rect(grown).or(menu.rect);
        }
        let action = tidal_menu_id(s.locale, s.menu_subject, label).unwrap_or_default();
        menu.items.push(dom_anchors::MenuItem {
            action: action.to_string(),
            label: label.to_string(),
            disabled: !enabled,
            rect: rect(r),
            playlist,
        });
        (menu.items.len() - 1, mine)
    });
    if mine {
        underlay::part_painted(ui, dom_anchors::keys::CONTEXT_MENU_BOX);
    }
    let key = dom_anchors::keys::menu_item(index);
    host_clicks(ui, &key, response);
    host_clicks(ui, &format!("{key}:a"), response);
    // Plugin marks appended to either the row link (`:a`) or its label (`:label`).
    let mut trailing = r.right_center() - egui::vec2(10.0, 0.0);
    for suffix in ["a", "label"] {
        if let Some(used) = super::plugin_slots::at(
            ui,
            &format!("{key}:{suffix}"),
            Position::Append,
            trailing,
            egui::Align2::RIGHT_CENTER,
        ) && used.width() > 0.0
        {
            trailing.x -= used.width() + 6.0;
        }
    }
}

/// A confirm dialog is on screen: `modal/SHOW_CONFIRM` goes to the plugins
/// when it opens (TIDAL's payload: `mode`, `value`, `additionalValues`), and
/// `div[data-test=confirm-modal]` describes it. `buttons` are the labels and
/// rects left to right, the last one primary.
pub fn confirm_modal(
    rect_of: Rect,
    title: &str,
    body: &str,
    payload: serde_json::Value,
    buttons: &[(&str, Rect)],
) {
    if !on() {
        return;
    }
    with(|s| {
        if !s.modal_open
            && let Some(luna) = &s.luna
        {
            luna.event(crate::luna::LunaEvent::Action {
                kind: "modal/SHOW_CONFIRM".into(),
                payload,
            });
        }
        s.modal_open = true;
        s.frame.modal = Some(dom_anchors::ConfirmModal {
            rect: rect(rect_of),
            title: title.to_string(),
            body: body.to_string(),
            buttons: buttons
                .iter()
                .map(|(label, r)| (label.to_string(), rect(*r)))
                .collect(),
            is_dialog: false,
        });
    });
}

/// Records an open general modal dialog (`ReactModal__Content`) so themes
/// styling dialogs reach it, without firing `modal/SHOW_CONFIRM` or replacing
/// an active duplicate-track confirm modal.
pub fn dialog_modal(rect_of: Rect) {
    if !on() {
        return;
    }
    with(|s| {
        if s.frame.modal.is_none() {
            s.frame.modal = Some(dom_anchors::ConfirmModal {
                rect: rect(rect_of),
                is_dialog: true,
                ..dom_anchors::ConfirmModal::default()
            });
        }
    });
}

/// Records the open search dropdown popover (`div[data-test=query-suggestions]`).
pub fn search_popover(rect_of: Rect) {
    if !on() {
        return;
    }
    with(|s| {
        s.frame.shell.search_popover = rect(rect_of);
    });
}

/// The next menu row drawn is an Add to playlist entry for the playlist
/// `uuid` (its link gets `data-track--playlist-uuid`).
pub fn next_menu_playlist(uuid: &str) {
    if on() {
        with(|s| s.next_playlist = Some(uuid.to_string()));
    }
}

/// A plugin's `scrollTo` on `key`, once per request.
pub fn take_scroll_top(key: &str) -> Option<f32> {
    if !on() {
        return None;
    }
    with(|s| match &s.scroll_top_pending {
        Some((k, top)) if k == key => {
            let top = *top;
            s.scroll_top_pending = None;
            Some(top)
        }
        _ => None,
    })
}

/// `main`'s scroll position and content height (scroll-to-playing looks
/// for the scroll container by them); `scroll` goes to listeners when it moves.
pub fn main_scroll(ui: &egui::Ui, top: f32, height: f32, viewport: Rect) {
    if !on() {
        return;
    }
    let moved = with(|s| {
        s.frame.main_scroll = Some([top, height.max(viewport.height())]);
        let moved = s.main_top.is_some_and(|t| (t - top).abs() > 0.5);
        s.main_top = Some(top);
        moved
    });
    if moved && (listens(dom_anchors::keys::MAIN, "scroll") || listens("", "scroll")) {
        send(
            DomTarget::Host(dom_anchors::keys::MAIN.into()),
            "scroll",
            json!({ "scrollTop": top, "scrollHeight": height }),
        );
    }
    let _ = ui;
}

/// The rect where the page itself is drawn (the scroll area).
pub fn page_rect(r: Rect) {
    note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.rect = rect(r);
        }
    });
}

// ---- Reading the overlay ---------------------------------------------------

/// The plugins' overlay, `None` while Luna is off.
pub fn overlay() -> Option<Arc<DomOverlay>> {
    if let Some(o) = in_page(|p| p.overlay.clone()) {
        return Some(o);
    }
    if !on() {
        return None;
    }
    let o = with(|s| s.overlay.clone());
    (o.version != 0).then_some(o)
}

/// A plugin's `ImageOverrides` replacement for a TIDAL artwork URL
/// (`https://resources.tidal.com/images/<8/4/4/4/12>/...`), if active.
pub fn image_override(url: &str) -> Option<String> {
    let overlay = overlay()?;
    if overlay.image_overrides.is_empty() {
        return None;
    }
    let rest = url
        .strip_prefix("https://resources.tidal.com/images/")
        .or_else(|| url.strip_prefix("http://resources.tidal.com/images/"))?;
    let mut parts = rest.split('/');
    let (a, b, c, d, e) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    if !(a.len() == 8
        && b.len() == 4
        && c.len() == 4
        && d.len() == 4
        && e.len() == 12
        && [a, b, c, d, e]
            .iter()
            .all(|s| s.bytes().all(|ch| ch.is_ascii_hexdigit())))
    {
        return None;
    }
    let uuid = format!("{a}-{b}-{c}-{d}-{e}").to_ascii_lowercase();
    overlay
        .image_overrides
        .get(&uuid)
        .filter(|u| {
            u.starts_with("https://") || u.starts_with("http://") || u.starts_with("data:image/")
        })
        .cloned()
}

pub(crate) fn viewport() -> [f32; 2] {
    if let Some(v) = in_page(|p| p.viewport) {
        return v;
    }
    with(|s| s.frame.viewport)
}

/// The shell geometry the applied theme sets (a floating player bar, a
/// sidebar card), `None` while Luna is off or no theme moves the shell.
/// Resolved once per overlay change and window size.
pub fn theme_layout(ctx: &egui::Context) -> Option<Arc<super::theme_layout::ThemeLayout>> {
    if !on() {
        return None;
    }
    let size = ctx.content_rect().size();
    with(|s| {
        if s.overlay.hosts.is_empty() {
            return None;
        }
        let key = (
            s.overlay.version,
            [size.x.round() as u32, size.y.round() as u32],
        );
        if s.layout.as_ref().is_none_or(|(k, _)| *k != key) {
            let hosts = &s.overlay.hosts;
            let mut layout = super::theme_layout::resolve(
                hosts.get(dom_anchors::keys::FOOTER),
                hosts.get(dom_anchors::keys::SIDEBAR),
                hosts.get(dom_anchors::keys::HEADER),
                hosts.get(dom_anchors::keys::MAIN),
                &s.vars,
                [size.x, size.y],
            );
            layout.flow = super::theme_layout::flow(
                super::theme_layout::FlowHosts {
                    bar: hosts.get(dom_anchors::keys::BAR),
                    content_area: hosts.get(dom_anchors::keys::CONTENT_AREA),
                    header: hosts.get(dom_anchors::keys::HEADER),
                    header_bar: hosts.get(dom_anchors::keys::HEADER_BAR),
                    main: hosts.get(dom_anchors::keys::MAIN),
                    main_content: hosts.get(dom_anchors::keys::MAIN_CONTENT),
                    queue_wrapper: hosts.get(dom_anchors::keys::QUEUE_WRAPPER),
                    queue_panel: hosts.get(dom_anchors::keys::QUEUE_PANEL),
                    sidebar: hosts.get(dom_anchors::keys::SIDEBAR),
                    sidebar_nav: hosts.get(dom_anchors::keys::SIDEBAR_NAV),
                },
                &s.vars,
                [size.x, size.y],
            );
            layout.queue_wrapper_margin = super::theme_layout::queue_wrapper_margin(
                hosts.get(dom_anchors::keys::QUEUE_WRAPPER),
                &s.vars,
                [size.x, size.y],
            );
            layout.queue = super::theme_layout::queue_box(
                hosts.get(dom_anchors::keys::QUEUE_WRAPPER),
                hosts.get(dom_anchors::keys::QUEUE_PANEL),
                &s.vars,
                [size.x, size.y],
            );
            s.layout = Some((key, (!layout.is_empty()).then(|| Arc::new(layout))));
        }
        s.layout.as_ref().and_then(|(_, l)| l.clone())
    })
}

fn host<R>(
    key: &str,
    f: impl FnOnce(&HostOverride, &BTreeMap<String, String>) -> Option<R>,
) -> Option<R> {
    if !on() {
        return None;
    }
    underlay::reading(key, || with(|s| s.host(key).and_then(|h| f(h, &s.vars))))
}

/// A native part paints `key`'s box from the theme itself (it took the
/// look's fill, shadow or glow by hand): the box is not painted for it.
pub fn claim_box(key: &str) {
    underlay::claim_key(key);
}

/// A native part paints `key`'s background fill from the theme itself.
pub fn claim_fill_of(key: &str) {
    underlay::claim_fill_of(key);
}

/// A native part paints `key`'s borders or glow from the theme itself.
pub fn claim_border_of(key: &str) {
    underlay::claim_border_of(key);
}

/// A native part paints `key`'s `background-image` / `::before` / `::after`
/// layers from the theme itself (without claiming fill or borders).
pub fn claim_layers_of(key: &str) {
    underlay::claim_layers_of(key);
}

/// A native part paints `key`'s GPU `backdrop-filter` from the theme itself.
pub fn claim_backdrop_of(key: &str) {
    underlay::claim_backdrop_of(key);
}

/// A native part paints `key`'s text/icon colour from the theme itself, so the
/// underlay pass does not re-tint the element's shapes.
pub fn claim_words_of(key: &str) {
    underlay::claim_words_of(key);
}

/// The margins a theme gives the anchor, top right bottom left, in points
/// (`em` of TIDAL's 14-point words): `None` on a side no rule sets, which
/// keeps the part's own room.
pub fn margins(key: &str) -> [Option<f32>; 4] {
    let viewport = viewport();
    host(key, |h, vars| {
        let s = &h.style;
        let shorthand = s.margin.is_some();
        let set = [
            shorthand || s.margin_top.is_some(),
            shorthand || s.margin_right.is_some(),
            shorthand || s.margin_bottom.is_some(),
            shorthand || s.margin_left.is_some(),
        ];
        if !set.contains(&true) {
            return None;
        }
        let all = super::theme_layout::margins(s, vars, super::theme_layout::EM, viewport);
        Some(std::array::from_fn(|i| set[i].then_some(all[i])))
    })
    .unwrap_or([None; 4])
}

/// The height a theme gives the anchor's `::before` box, in points: a
/// percentage of `reference` (its containing block's height), else a length
/// (Sunken Tidal's `[class*="dataContainer"]:before { height: 100% }`
/// stretches TIDAL's 450-point header art down the page's box).
pub fn before_height(key: &str, reference: f32) -> Option<f32> {
    let viewport = viewport();
    host(key, |h, _| {
        let height = h.before.as_ref()?.height.as_deref()?;
        super::plugin_slots::css::length(height, super::theme_layout::EM, reference, viewport)
    })
    .filter(|h| h.is_finite() && *h >= 0.0)
}

/// The height a theme gives the anchor's own box when it is a length, in
/// points (`em` of TIDAL's 14-point words; Cotton Candy Nights' `#mainHeader
/// { height: 2em }`); `None` for a percentage or none.
pub fn own_height(key: &str) -> Option<f32> {
    let viewport = viewport();
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.height.as_deref()?, vars);
        css::length(&v, super::theme_layout::EM, f32::NAN, viewport)
    })
    .filter(|h| h.is_finite() && *h >= 0.0)
}

/// The blur a theme's `filter` gives the anchor's `::before` box, in
/// points (`blur(10px)`): `Some(0.0)` when its filter has no blur
/// (`filter: none`), `None` when no theme sets the filter.
pub fn before_blur(key: &str) -> Option<f32> {
    host(key, |h, vars| {
        let filter = css::resolve_vars(h.before.as_ref()?.filter.as_deref()?, vars);
        Some(
            crate::css_filter::ColorFilter::parse(&filter)
                .and_then(|f| f.blur_sigma())
                .filter(|s| s.is_finite())
                .map_or(0.0, |s| s.clamp(0.0, 200.0)),
        )
    })
}

/// What a theme's own rules on the anchor's `::before` do to the header art
/// TIDAL paints there: its `background-image` the cover alone
/// (`var(--img)` or a `url()`, no gradient: Abyss Neptune's
/// `background-image: var(--img)`), which leaves TIDAL's veil out, and the
/// `brightness()` in its `filter`, which darkens the whole box. `None` when
/// the theme does neither.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeforeArt {
    pub cover_alone: bool,
    pub brightness: f32,
}

impl BeforeArt {
    /// `shade`, the colours the cover is multiplied by at its box's top and
    /// foot, as this rule leaves them.
    pub fn shade(self, shade: (Color32, Color32)) -> (Color32, Color32) {
        let (top, foot) = if self.cover_alone {
            (Color32::WHITE, Color32::WHITE)
        } else {
            shade
        };
        let b = self.brightness.clamp(0.0, 1.0);
        let dim = |c: Color32| {
            let k = |v: u8| (f32::from(v) * b).round() as u8;
            Color32::from_rgb(k(c.r()), k(c.g()), k(c.b()))
        };
        (dim(top), dim(foot))
    }
}

/// See [`BeforeArt`].
pub fn before_art(key: &str) -> Option<BeforeArt> {
    host(key, |h, vars| {
        let b = h.before.as_ref()?;
        let cover_alone = b.background_image.as_deref().is_some_and(|v| {
            let v = v.to_ascii_lowercase();
            covers_art(&v) && !v.contains("gradient(")
        });
        let brightness = b
            .filter
            .as_deref()
            .and_then(|f| backdrop_brightness(&css::resolve_vars(f, vars)))
            .unwrap_or(1.0);
        (cover_alone || brightness < 1.0).then_some(BeforeArt {
            cover_alone,
            brightness,
        })
    })
}

/// A `::before` picture value that paints the cover: a `url()`, or TIDAL's
/// `var(--img)` (the cover's own variable on the header art box).
fn covers_art(value: &str) -> bool {
    value.contains("url(") || value.contains("var(--img")
}

/// A plugin took the anchor's TIDAL class starting `prefix` away
/// (`_selected_`: the row no longer shows as the open page).
pub fn class_removed(key: &str, prefix: &str) -> bool {
    host(key, |h, _| {
        h.removed
            .iter()
            .any(|c| c.starts_with(prefix))
            .then_some(())
    })
    .is_some()
}

/// A plugin hid the anchor (`display: none`, `visibility: hidden`).
#[inline]
pub fn hidden(key: &str) -> bool {
    host(key, |h, _| h.hidden().then_some(())).is_some()
}

/// How plugins' CSS lets a native part show, as CSS defines it. The runtime
/// hides an anchor with the element round it (`display: none` on an
/// ancestor, an inherited `visibility: hidden`), so the part's own key says
/// it all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Drawn as usual.
    Drawn,
    /// `visibility: hidden`: keeps its room, paints nothing, takes no input.
    Invisible,
    /// `display: none`: takes no room at all.
    Gone,
}

/// How the native part for anchor `key` shows. One check of a bool while
/// Luna is off.
#[inline]
pub fn shown(key: &str) -> Shown {
    host(key, |h, _| {
        let s = &h.style;
        if s.display.as_deref().is_some_and(|d| d.trim() == "none") {
            Some(Shown::Gone)
        } else if h.hidden() {
            Some(Shown::Invisible)
        } else {
            None
        }
    })
    .unwrap_or(Shown::Drawn)
}

/// Draws the native part for anchor `key` with `add`, as plugins' CSS lets
/// it show: not at all when it is gone (no room, no input; `None`), with its
/// room kept but nothing painted and no input when it is invisible. Every
/// native part that is one of TIDAL's elements goes through here (or
/// [`shown`] where its room is laid out by hand), so element-hider's "Hide
/// This Element" works on any of them.
pub fn anchored<R>(
    ui: &mut egui::Ui,
    key: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    match shown(key) {
        Shown::Drawn => Some(add(ui)),
        Shown::Gone => None,
        Shown::Invisible => Some(
            ui.scope(|ui| {
                ui.set_invisible();
                add(ui)
            })
            .inner,
        ),
    }
}

/// The text a plugin wrote over an anchor's, else `native`.
pub fn text<'a>(key: &str, native: &'a str) -> Cow<'a, str> {
    match host(key, |h, _| h.text.clone()) {
        Some(t) => Cow::Owned(t),
        None => Cow::Borrowed(native),
    }
}

/// An attribute a plugin set on an anchor (`img.src = ...`), if it did.
pub fn attr(key: &str, name: &str) -> Option<String> {
    host(key, |h, _| {
        h.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    })
}

/// Whether a plugin set the `src` of one of TIDAL's elements in `o`.
fn sets_pictures(o: &DomOverlay) -> bool {
    o.hosts
        .values()
        .any(|h| h.attrs.iter().any(|(n, _)| n == "src"))
}

/// The picture a plugin put in one of TIDAL's `<img>` elements in place of
/// TIDAL's (`img.src = ...`: uwu-ifier's nekos on every image, AltPlay's
/// cover of the song it plays), when the art loader can fetch it. Every
/// native picture that is an `img` in TIDAL draws through here, `key` being
/// that `img`'s anchor. The key is only built while some plugin set a
/// picture, and the art loader fetches and decodes a picture only when it
/// is painted, at the size painted, so pictures no plugin changed cost
/// nothing more.
pub fn picture<K: AsRef<str>>(key: impl FnOnce() -> K) -> Option<String> {
    if !on() || !with(|s| s.pictures) {
        return None;
    }
    attr(key().as_ref(), "src")
        .filter(|src| src.starts_with("https://") || src.starts_with("http://"))
}

fn style_color(
    style: &Style,
    value: impl Fn(&Style) -> Option<&String>,
    vars: &BTreeMap<String, String>,
) -> Option<Color32> {
    // A part that asks for an anchor's `background-color` paints its box,
    // whether or not the theme gives one (its picture may follow).
    thread_local! {
        static FILL_ONLY: Style = Style {
            background_color: Some(String::new()),
            ..Style::default()
        };
    }
    if FILL_ONLY.with(|only| value(only).is_some()) {
        underlay::claim_fill();
    }
    // And one that asks for its `color` colours its words.
    thread_local! {
        static COLOR_ONLY: Style = Style {
            color: Some(String::new()),
            ..Style::default()
        };
    }
    if COLOR_ONLY.with(|only| value(only).is_some()) {
        underlay::claim_words();
    }
    let v = value(style)?;
    css::color(&resolve_vars_cow(v, vars))
}

/// A plugin's background colour for an anchor (first gradient colour of a
/// background image).
pub fn fill(key: &str) -> Option<Color32> {
    let (value, spec) = host(key, |h, vars| {
        Some((host_fill(h, vars), moving(&h.style, "background-color")))
    })?;
    host_moved(key, "background-color", value, spec, |m| &mut m.colors)
}

/// The transition an anchor's style gives `property`, if it has any.
fn moving(style: &Style, property: &str) -> Option<super::css_motion::Transition> {
    style.transition.as_ref()?;
    super::css_motion::transition(style, property)
}

/// The anchor's own `background-color` when a theme sets one that is
/// opaque: unlike [`fill`] it ignores the first colour of a gradient and
/// the translucent window colour [`surface`] gives pages a picture covers.
pub fn solid_fill(key: &str) -> Option<Color32> {
    host(key, |h, vars| {
        style_color(&h.style, |s| s.background_color.as_ref(), vars).filter(|c| c.a() == 255)
    })
}

/// Whether a CSS `background-image` property specifies an actual image or
/// gradient rather than `none` (which `background` shorthand expansion emits).
fn has_bg_image(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        let trimmed = v.trim().trim_end_matches("!important").trim();
        !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none")
    })
}

/// [`fill`] for one host's override.
pub(crate) fn host_fill(h: &HostOverride, vars: &BTreeMap<String, String>) -> Option<Color32> {
    let own = own_fill(h, vars);
    if own.is_some_and(|c| c.a() > 0) {
        return own;
    }
    h.style
        .background_image
        .as_deref()
        .filter(|v| has_bg_image(Some(v)))
        .and_then(|image| {
            css::colors_in(&css::resolve_vars(image, vars))
                .first()
                .copied()
        })
        .or(own)
}

/// The box's own `background-color`, with what its `backdrop-filter:
/// brightness()` does to the page under it folded in (see [`fold_veil`]).
/// A part that draws the filter itself ([`super::backdrop`], an anchor
/// look's) takes the theme's colour as it is ([`unveiled_fill`]).
fn own_fill(h: &HostOverride, vars: &BTreeMap<String, String>) -> Option<Color32> {
    let c = style_color(&h.style, |s| s.background_color.as_ref(), vars)?;
    Some(match backdrop_veil(h, vars) {
        Some(veil) if c.a() > 0 => fold_veil(c, veil),
        _ => c,
    })
}

/// The box's own `background-color` as the theme gives it, for a part that
/// draws its backdrop filter under it.
fn unveiled_fill(h: &HostOverride, vars: &BTreeMap<String, String>) -> Option<Color32> {
    style_color(&h.style, |s| s.background_color.as_ref(), vars)
}

/// Whether `key` (or an unplaced `::before`/`::after` glass on `key`) resolves
/// to a non-trivial CSS `backdrop-filter`. Does not claim `key` from `underlay`.
pub fn has_backdrop(key: &str) -> bool {
    if !on() {
        return false;
    }
    underlay::quiet(|| {
        with(|s| {
            let h = s.host(key)?;
            if h.hidden() {
                return None;
            }
            let vars = &s.vars;
            std::iter::once(&h.style)
                .chain(
                    [h.before.as_ref(), h.after.as_ref()]
                        .into_iter()
                        .flatten()
                        .filter(|p| !p.hidden() && !underlay::placed(p)),
                )
                .find_map(|st| {
                    let f = resolve_vars_cow(st.backdrop_filter.as_deref()?, vars);
                    super::backdrop::Backdrop::parse_cached(&f)
                })
        })
        .is_some()
    })
}

/// Paints a native icon centred in `rect`, resolving any theme `fill` or `color`
/// from `key`'s [`AnchorLook`] (falling back to `fallback`) and claiming the
/// anchor's words/icon tint from `underlay` when overridden. Returns the
/// resolved colour actually painted.
pub fn paint_themed_icon(
    ui: &egui::Ui,
    key: &str,
    icon: crate::theme::Icon,
    rect: Rect,
    size: f32,
    fallback: Color32,
) -> Color32 {
    let color = if on() {
        let resolved = anchor_look(key)
            .and_then(|l| l.icon.or(l.text))
            .filter(|c| c.a() > 0);
        if let Some(c) = resolved {
            underlay::claim_words_of(key);
            c
        } else {
            fallback
        }
    } else {
        fallback
    };
    crate::theme::paint_icon(ui, icon, rect, size, color);
    color
}

/// Paints all theme box layers for a native card anchor (`key`) in `rect` with
/// `fallback` native corners: GPU `backdrop-filter`, outer shadows, fill,
/// `background-image` / `::before` / `::after` layers, inset shadows, and
/// borders / `border-image` (unlike [`paint_host_layers`], borders and shadows
/// are never dropped when callers paint cards).
pub fn paint_card_layers(ui: &egui::Ui, key: &str, rect: Rect, fallback: egui::CornerRadius) {
    if !on() {
        return;
    }
    if let Some(look) = anchor_look(key)
        && look.paints_box()
    {
        anchor_look::paint_look(ui, key, &look, rect, fallback);
        return;
    }
    paint_host_layers_rounded(ui, key, rect, Some(fallback));
}

/// A part's backdrop filter where it is drawn, and its own fill for over
/// it (the theme's colour, no veil folded in): the player bar lays its
/// fill so. `None` while Luna is off or the box has no such filter.
pub fn backdrop_fill(key: &str) -> Option<(Arc<super::backdrop::Backdrop>, Option<Color32>)> {
    let look = anchor_look(key)?;
    let backdrop = look.backdrop.clone()?;
    underlay::claim_backdrop_of(key);
    underlay::claim_fill_of(key);
    Some((backdrop, look.fill))
}

/// The filter of TIDAL's bar glass and search pill.
const NAV_BLUR: &str = "var(--frosted-glass-nav-blur, blur(20px) saturate(180%))";

fn nav_blur_cached() -> Option<Arc<super::backdrop::Backdrop>> {
    let avail = super::backdrop::available();
    if !avail {
        return None;
    }
    with(|s| {
        let version = s.overlay.version;
        if let Some((v, a, cached)) = &s.nav_blur
            && *v == version
            && *a == avail
        {
            return cached.clone();
        }
        let parsed =
            super::backdrop::Backdrop::parse(&resolve_vars_cow(NAV_BLUR, &s.vars)).map(Arc::new);
        s.nav_blur = Some((version, avail, parsed.clone()));
        parsed
    })
}

/// TIDAL's bar glass with only its colour cleared: the glass is the bar's
/// `::after`, `backdrop-filter: var(--frosted-glass-nav-blur)` in TIDAL's
/// sheet, and a theme's `background: transparent` for it (Tidal Light's)
/// leaves that filter, so the page shows blurred through the bar, under the
/// bar's own fill. `None` for a glass the theme keeps ([`footer_glass`]),
/// one it colours, and one whose filter it set: that is its own rule.
pub fn bar_glass_backdrop() -> Option<(Arc<super::backdrop::Backdrop>, Option<Color32>)> {
    if !on() || !super::backdrop::available() {
        return None;
    }
    let own = host(dom_anchors::keys::FOOTER, |h, vars| {
        let after = h.after.as_ref()?;
        let clear = style_color(after, |s| s.background_color.as_ref(), vars)
            .is_some_and(|c| c.a() == 0)
            && !has_bg_image(after.background_image.as_deref());
        if !clear || after.backdrop_filter.is_some() || after.hidden() || h.hidden() {
            return None;
        }
        Some(unveiled_fill(h, vars).unwrap_or(Color32::TRANSPARENT))
    })?;
    let backdrop = nav_blur_cached()?;
    Some((backdrop, Some(own)))
}

/// The `backdrop-filter` of a box (or of its `::before` / `::after`, a
/// glass laid over the whole box), resolved, where backdrop filters are
/// drawn; `None` elsewhere and for a filter that changes nothing.
pub(crate) fn backdrop_of(
    h: &HostOverride,
    vars: &BTreeMap<String, String>,
) -> Option<super::backdrop::Backdrop> {
    if !super::backdrop::available() || h.hidden() {
        return None;
    }
    std::iter::once(&h.style)
        .chain(
            [h.before.as_ref(), h.after.as_ref()]
                .into_iter()
                .flatten()
                .filter(|p| !p.hidden() && !underlay::placed(p)),
        )
        .find_map(|s| {
            let f = resolve_vars_cow(s.backdrop_filter.as_deref()?, vars);
            super::backdrop::Backdrop::parse(&f)
        })
}

/// The veil a box's `backdrop-filter` lays over what shows through it.
/// Darker (`brightness()` under 1) is exactly black laid over at `1 - b`.
/// Lighter or more saturated (the cotton candy family's feed card and
/// track list, `saturate(1.2) brightness(1.1)`) multiplies what is behind,
/// which no single veil does for every colour: the veil is the faintest
/// one that turns the window's colour into what the filter makes of it,
/// so the window under the box is TIDAL's colour and what lies on it
/// (Twilight's stars) keeps most of its own. A white veil turned
/// Twilight's navy track list grey and the cotton candy family's pink one
/// a greyer pink.
fn backdrop_veil(h: &HostOverride, vars: &BTreeMap<String, String>) -> Option<Color32> {
    let filter = css::resolve_vars(h.style.backdrop_filter.as_deref()?, vars);
    if let Some(b) = backdrop_brightness(&filter)
        && b < 1.0
    {
        let tint = Color32::from_black_alpha(((1.0 - b).clamp(0.0, 1.0) * 255.0).round() as u8);
        return (tint.a() > 0).then_some(tint);
    }
    let window = vars
        .get("--wave-color-solid-base-fill")
        .and_then(|v| css::color(&css::resolve_vars(v, vars)))
        .filter(|c| c.a() == 255)?;
    let behind = [window.r(), window.g(), window.b()];
    let target = crate::css_filter::ColorFilter::parse(&filter)?.apply_color(behind);
    veil_towards(behind, target)
}

/// The faintest colour that, laid over `behind`, makes `target` to within
/// one level a channel: the smallest alpha at which the colour stays within
/// 0 to 255 in every channel. `None` when they are that close already.
fn veil_towards(behind: [u8; 3], target: [u8; 3]) -> Option<Color32> {
    let mut alpha: f32 = 0.0;
    for (b, t) in behind.iter().zip(target) {
        let d = f32::from(t) - f32::from(*b);
        let (b, d) = (f32::from(*b), d.signum() * (d.abs() - 1.0).max(0.0));
        let need = if d > 0.0 {
            d / (255.0 - b)
        } else if d < 0.0 {
            -d / b
        } else {
            0.0
        };
        alpha = alpha.max(need);
    }
    let a8 = (alpha.clamp(0.0, 1.0) * 255.0).ceil();
    if a8 < 1.0 {
        return None;
    }
    let alpha = a8 / 255.0;
    let ch = |i: usize| {
        let b = f32::from(behind[i]);
        (b + (f32::from(target[i]) - b) / alpha)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Some(Color32::from_rgba_unmultiplied(
        ch(0),
        ch(1),
        ch(2),
        a8 as u8,
    ))
}

/// `fill` with `veil` under it, as one colour over the page: the backdrop
/// filter changes only what shows through the box, never its own colour
/// (an opaque box, Sugarcoat's hot-pink sidebar, is not darkened; it was
/// drawn under a black veil at 25 %).
fn fold_veil(fill: Color32, veil: Color32) -> Color32 {
    let keep = 1.0 - f32::from(fill.a()) / 255.0;
    let ch = |f: u8, v: u8| (f32::from(f) + f32::from(v) * keep).round().min(255.0) as u8;
    Color32::from_rgba_premultiplied(
        ch(fill.r(), veil.r()),
        ch(fill.g(), veil.g()),
        ch(fill.b(), veil.b()),
        ch(fill.a(), veil.a()),
    )
}

/// The `url(...)` of a plugin's `background-image` on an anchor.
pub fn background_url(key: &str) -> Option<String> {
    host(key, |h, vars| {
        let image = css::resolve_vars(h.style.background_image.as_deref()?, vars);
        let start = image.find("url(")? + 4;
        let end = image[start..].find(')')? + start;
        let url = image[start..end]
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        (!url.is_empty() && css::safe_uri(url)).then(|| url.to_string())
    })
}

/// A plugin's border on an anchor (`border` style), or `fallback` when a
/// plugin only added classes to it (scroll-to-playing marks the playing
/// row that way), so the mark shows natively.
pub fn outline(key: &str, fallback: Color32) -> Option<(f32, Color32)> {
    host(key, |h, vars| {
        if let Some(b) = h.style.border.as_deref() {
            return css::border(&css::resolve_vars(b, vars));
        }
        (!h.classes.is_empty()).then_some((2.0, fallback))
    })
}

/// [`outline`] side by side, top right bottom left: a theme's border on
/// some sides only (`border-style: solid none none none`, the cotton candy
/// family's line over each track row) is drawn on those sides.
pub fn outline_sides(key: &str, fallback: Color32) -> Option<([f32; 4], Color32)> {
    let (width, color) = outline(key, fallback)?;
    underlay::claim_border_of(key);
    let sides = host(key, |h, vars| {
        let v = css::resolve_vars(h.style.border_width.as_deref()?, vars);
        let lengths: Vec<f32> = css::words(&v)
            .iter()
            .filter_map(|w| css::border_length(w, 14.0, [0.0, 0.0]))
            .collect();
        match lengths.as_slice() {
            [a] => Some([*a; 4]),
            [v, h] => Some([*v, *h, *v, *h]),
            [t, h, b] => Some([*t, *h, *b, *h]),
            [t, r, b, l, ..] => Some([*t, *r, *b, *l]),
            [] => None,
        }
    });
    Some((sides.unwrap_or([width; 4]), color))
}

/// The gradient a theme's `border-image` paints a box's border with (the
/// cotton candy family's track rows: `border-image: linear-gradient(to
/// right, ...) 1`, a line that fades in and out), `None` without one.
pub fn border_image(key: &str) -> Option<Arc<super::theme_gradient::Angled>> {
    if !on() {
        return None;
    }
    if let Some(hit) = theme_boxes(|b| b.border_images.get(key).cloned()) {
        return hit;
    }
    let made = host(key, |h, vars| {
        let v = css::resolve_vars(h.style.border_image.as_deref()?, vars);
        super::theme_gradient::parse_any_cached(&v)
    });
    theme_boxes(|b| {
        b.border_images.insert(key.to_string(), made.clone());
    });
    made
}

/// A theme's own border on a box that has no look of its own in Tidalfast
/// (the wrappers TIDAL's virtual list holds a track row in): only a
/// `border` style counts, never the classes [`outline`] marks, as its
/// sides, colour and corner radius.
pub fn box_border(key: &str) -> Option<([f32; 4], Color32, f32)> {
    host(key, |h, _| h.style.border.as_ref().map(|_| ()))?;
    let (sides, color) = outline_sides(key, Color32::TRANSPARENT)?;
    underlay::claim_border_of(key);
    Some((sides, color, radius(key).unwrap_or(0.0)))
}

/// A plugin's inset edge on an anchor: a sharp `box-shadow: inset Xpx 0 0
/// <colour>` (scroll-to-playing's 3-point bar down the playing row's left),
/// as its width (negative for the right edge) and colour.
pub fn inset_edge(key: &str) -> Option<(f32, Color32)> {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.box_shadow.as_deref()?, vars);
        let v = v.trim().trim_end_matches("!important").trim().to_string();
        css::split_top(&v, ',').into_iter().find_map(|layer| {
            let words = css::words(layer.trim());
            if !words.iter().any(|w| w.eq_ignore_ascii_case("inset")) {
                return None;
            }
            let mut lengths = Vec::new();
            let mut colour = None;
            for w in words.iter().filter(|w| !w.eq_ignore_ascii_case("inset")) {
                if let Some(n) = css::length(w, 14.0, 0.0, [0.0, 0.0]) {
                    lengths.push(n);
                } else if let Some(c) = css::color(w) {
                    colour = Some(c);
                }
            }
            let x = *lengths.first()?;
            let rest_zero = lengths.iter().skip(1).all(|n| n.abs() < 0.01);
            (x.abs() >= 0.5 && rest_zero)
                .then_some(())
                .and(colour.filter(|c| c.a() > 0))
                .map(|c| (x.clamp(-32.0, 32.0), c))
        })
    })
}

/// A plugin's text colour for an anchor.
pub fn color(key: &str) -> Option<Color32> {
    let (value, spec) = host(key, |h, vars| {
        Some((
            style_color(&h.style, |s| s.color.as_ref(), vars),
            moving(&h.style, "color"),
        ))
    })?;
    host_moved(key, "color", value, spec, |m| &mut m.colors)
}

/// Whether a theme sets `box-sizing: content-box` on anchor `key`, so its
/// border and padding lie outside a height TIDAL gives it (TIDAL's own
/// `*, ::before, ::after { box-sizing: border-box }` holds them inside).
pub fn content_box(key: &str) -> bool {
    host(key, |h, _| {
        h.style
            .box_sizing
            .as_deref()
            .map(|b| b.trim().trim_end_matches("!important").trim() == "content-box")
    })
    .unwrap_or(false)
}

/// The widest a theme lets anchor `key`'s contents be, in points: its
/// `max-width`, less its padding and border `inset` (left and right) where
/// `box-sizing: border-box` holds them inside it.
pub fn content_max_width(key: &str, inset: f32) -> Option<f32> {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.max_width.as_deref()?, vars);
        let max = css::length(
            v.trim().trim_end_matches("!important").trim(),
            14.0,
            0.0,
            [0.0, 0.0],
        )?;
        let border_box = h
            .style
            .box_sizing
            .as_deref()
            .is_some_and(|b| b.trim().trim_end_matches("!important").trim() == "border-box");
        Some(if border_box {
            (max - inset).max(0.0)
        } else {
            max
        })
    })
}

/// The width a plugin gave an anchor, in points (`width`, held between its
/// `min-width` and `max-width`).
pub fn width(key: &str) -> Option<f32> {
    host(key, |h, vars| {
        let read = |v: &Option<String>| {
            let v = css::resolve_vars(v.as_deref()?, vars);
            css::length(&v, 14.0, 0.0, [0.0, 0.0])
        };
        let width = read(&h.style.width)?;
        let width = read(&h.style.min_width).map_or(width, |min| width.max(min));
        Some(read(&h.style.max_width).map_or(width, |max| width.min(max)))
    })
}

/// The height a theme gave an anchor, in points (`height`, held between
/// its `min-height` and `max-height`).
pub fn height(key: &str) -> Option<f32> {
    host(key, |h, vars| {
        let read = |v: &Option<String>| {
            let v = css::resolve_vars(v.as_deref()?, vars);
            css::length(&v, 14.0, 0.0, [0.0, 0.0])
        };
        let height = read(&h.style.height)?;
        let height = read(&h.style.min_height).map_or(height, |min| height.max(min));
        Some(read(&h.style.max_height).map_or(height, |max| height.min(max)))
    })
}

/// The box a theme's `width` and `height` give anchor `key`, each held by
/// its `min-` side, in points: `native` for what no rule sets.
pub fn box_size(key: &str, native: egui::Vec2) -> egui::Vec2 {
    host(key, |h, vars| {
        let read = |v: &Option<String>| {
            let v = css::resolve_vars(v.as_deref()?, vars);
            css::length(&v, 14.0, 0.0, [0.0, 0.0])
        };
        let side = |size: &Option<String>, min: &Option<String>, native: f32| {
            let side = read(size).unwrap_or(native);
            read(min)
                .map_or(side, |min| side.max(min))
                .clamp(0.0, 256.0)
        };
        Some(egui::vec2(
            side(&h.style.width, &h.style.min_width, native.x),
            side(&h.style.height, &h.style.min_height, native.y),
        ))
    })
    .unwrap_or(native)
}

/// A theme's gap between anchor `key`'s columns in points (`column-gap`,
/// else `gap`'s column side, its last value).
pub fn column_gap(key: &str) -> Option<f32> {
    host(key, |h, vars| {
        let read = |v: &str| {
            let v = css::resolve_vars(v, vars);
            css::length(&v, 14.0, 0.0, [0.0, 0.0])
        };
        h.style.column_gap.as_deref().and_then(read).or_else(|| {
            let gap = css::resolve_vars(h.style.gap.as_deref()?, vars);
            read(gap.split_whitespace().last()?)
        })
    })
    .map(|gap| gap.clamp(0.0, 64.0))
}

/// A plugin's `padding-right` and `min-width` for an anchor, in points
/// (radiant-lyrics' Lyrics tab: room on its right for its sparkle).
pub fn padding_right_and_min_width(key: &str) -> (Option<f32>, Option<f32>) {
    host(key, |h, vars| {
        let read = |v: &Option<String>| {
            let v = css::resolve_vars(v.as_deref()?, vars);
            css::length(&v, 14.0, 0.0, [0.0, 0.0])
        };
        Some((read(&h.style.padding_right), read(&h.style.min_width)))
    })
    .unwrap_or((None, None))
}

/// A plugin's `display` for an anchor (`flex`, `grid`, ...), trimmed of
/// `!important`.
pub fn display(key: &str) -> Option<String> {
    host(key, |h, _| {
        let v = h.style.display.as_deref()?;
        Some(v.trim().trim_end_matches("!important").trim().to_string())
    })
}

/// A plugin's `border-radius` for an anchor, corner by corner
/// (radiant-lyrics' `12px 12px 0 0` on the Lyrics tab while its menu hangs
/// under it).
pub fn corners(key: &str) -> Option<egui::CornerRadius> {
    let viewport = viewport();
    host(key, |h, vars| {
        let value = h.style.border_radius.as_deref()?;
        Some(super::theme_layout::radii(Some(value), vars, viewport))
    })
}

/// A plugin's opacity for an anchor.
pub fn opacity(key: &str) -> Option<f32> {
    let (value, spec) = host(key, |h, _| {
        Some((
            h.style.opacity.as_deref().and_then(css::opacity),
            moving(&h.style, "opacity"),
        ))
    })?;
    host_moved(key, "opacity", value, spec, |m| &mut m.numbers)
}

/// A plugin's `mask-image` for an anchor, its variables resolved
/// (radiant-lyrics fades TIDAL's lyrics box in at its top and out at its
/// foot), which `plugin_slots::apply_mask` paints.
pub fn mask_image(key: &str) -> Option<String> {
    host(key, |h, vars| {
        let v = h.style.mask_image.as_deref()?;
        Some(css::resolve_vars(v, vars))
    })
}

/// A plugin's CSS `order` integer for an anchor, if set.
pub fn css_order(key: &str) -> Option<i32> {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.order.as_deref()?, vars);
        v.trim().trim_end_matches("!important").trim().parse().ok()
    })
}

/// A plugin's CSS `width` and `height` lengths for an anchor, resolved against
/// `reference` and the current viewport.
pub fn css_size(key: &str, reference: egui::Vec2) -> (Option<f32>, Option<f32>) {
    let vp = viewport();
    host(key, |h, vars| {
        let em = own_em(&h.style, vars);
        let parse = |raw: Option<&String>, basis: f32| {
            let v = css::resolve_vars(raw?, vars);
            let clean = v.trim().trim_end_matches("!important").trim();
            css::length(clean, em, basis, vp).filter(|n| n.is_finite() && *n >= 0.0)
        };
        Some((
            parse(h.style.width.as_ref(), reference.x),
            parse(h.style.height.as_ref(), reference.y),
        ))
    })
    .unwrap_or((None, None))
}

/// Whether an anchor establishes a CSS containing block (`position` other than
/// `static`).
pub fn is_positioned(key: &str) -> bool {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.position.as_deref()?, vars);
        let clean = v.trim().trim_end_matches("!important").trim();
        Some(matches!(
            clean,
            "relative" | "absolute" | "fixed" | "sticky"
        ))
    })
    .unwrap_or(false)
}

/// A plugin's corner radius for an anchor, in points.
pub fn radius(key: &str) -> Option<f32> {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.border_radius.as_deref()?, vars);
        css::length(&v, own_em(&h.style, vars), 0.0, [0.0, 0.0])
    })
}

/// The text size `em` in a box's own lengths means: its own `font-size`
/// (`em` and `%` of TIDAL's 14-point text), else that 14.
fn own_em(style: &Style, vars: &BTreeMap<String, String>) -> f32 {
    style
        .font_size
        .as_deref()
        .and_then(|v| css::length(&css::resolve_vars(v, vars), 14.0, 14.0, [0.0, 0.0]))
        .filter(|n| *n > 0.0)
        .unwrap_or(14.0)
}

/// What a theme does to the box of TIDAL's context menus, besides its
/// colour (which the palette's `overlay` carries).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuLook {
    /// Nothing paints the box: the menu's own background is see-through
    /// and neither its `::before` nor the popover round it has a fill (Tidal
    /// TUI's `[role="menu"] { background-color: var(--tui-main) }` with
    /// that variable undefined): the rows float over the page.
    pub clear: bool,
    /// The menu keeps its drop shadow (`box-shadow: none` takes it).
    pub shadow: bool,
    /// The theme's corners.
    pub radius: Option<f32>,
}

/// [`MenuLook`] while a theme styles the menu box, else `None`.
/// Where a plugin or theme puts the open menu's box (`[data-test=
/// contextmenu]`'s parent): its `left` and `top`, in window points, the
/// other taken from where the menu opens under `button`. A plugin that
/// opens TIDAL's menu for a right-click and moves it to the pointer
/// (`style.left`) has the menu there. `None` while nothing places it.
pub fn menu_box_place(button: Rect) -> Option<Rect> {
    let viewport = viewport();
    host(dom_anchors::keys::CONTEXT_MENU_BOX, |h, vars| {
        let len = |v: &Option<String>| {
            let v = css::resolve_vars(v.as_deref()?, vars);
            css::length(&v, 14.0, 0.0, viewport).filter(|n| n.is_finite())
        };
        let (x, y) = (len(&h.style.left), len(&h.style.top));
        if x.is_none() && y.is_none() {
            return None;
        }
        Some(Rect::from_min_size(
            egui::pos2(x.unwrap_or(button.left()), y.unwrap_or(button.bottom())),
            egui::Vec2::ZERO,
        ))
    })
}

pub fn menu_look() -> Option<MenuLook> {
    if !on() {
        return None;
    }
    with(|s| menu_look_in(&s.overlay, &s.vars))
}

fn menu_look_in(o: &DomOverlay, vars: &BTreeMap<String, String>) -> Option<MenuLook> {
    let h = o.hosts.get(dom_anchors::keys::THEME_MENU)?;
    let own = style_color(&h.style, |s| s.background_color.as_ref(), vars);
    let before = h
        .before
        .as_ref()
        .and_then(|b| style_color(b, |s| s.background_color.as_ref(), vars))
        .filter(|c| c.a() > 0);
    let popover = o
        .hosts
        .get(dom_anchors::keys::THEME_MENU_BOX)
        .and_then(|b| pill_fill(b, vars))
        .filter(|c| c.a() > 0);
    let clear = own.is_some_and(|c| c.a() == 0) && before.is_none() && popover.is_none();
    let shadow = !h.style.box_shadow.as_deref().is_some_and(|v| {
        css::resolve_vars(v, vars)
            .trim()
            .eq_ignore_ascii_case("none")
    });
    let look = MenuLook {
        clear,
        shadow,
        radius: radius_of(&h.style, vars),
    };
    (look.clear || !look.shadow || look.radius.is_some()).then_some(look)
}

fn radius_of(style: &Style, vars: &BTreeMap<String, String>) -> Option<f32> {
    let v = css::resolve_vars(style.border_radius.as_deref()?, vars);
    css::length(&v, 14.0, 0.0, [0.0, 0.0])
}

/// The text size a theme gives an anchor, in points (`em` and `%` of
/// TIDAL's 14-point body text). `None` without a size, or for `inherit`
/// with nothing to inherit: the native size stays.
pub fn font_size(key: &str) -> Option<f32> {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.font_size.as_deref()?, vars);
        css::length(&v, 14.0, 14.0, [0.0, 0.0]).filter(|s| *s > 0.0)
    })
}

/// The text weight a theme gives an anchor (`700`, `bold`).
pub fn font_weight(key: &str) -> Option<u16> {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.font_weight.as_deref()?, vars);
        (!matches!(v.trim(), "inherit" | "")).then(|| css::weight(v.trim()))
    })
}

/// The app's font at `size` in the weight CSS `weight` names.
pub fn font_at(size: f32, weight: u16) -> egui::FontId {
    match weight {
        w if w >= 700 => crate::theme::bold(size),
        w if w >= 600 => crate::theme::semibold(size),
        w if w >= 500 => crate::theme::medium(size),
        _ => crate::theme::regular(size),
    }
}

/// A theme's text size and weight for an anchor laid over the native
/// `font` (TIDAL's heading or label), or `font` as it is: the size alone
/// keeps the native weight and the weight alone the native size.
pub fn themed_font(key: &str, font: egui::FontId, weight: u16) -> egui::FontId {
    if !on() {
        return font;
    }
    let size = font_size(key);
    let w = font_weight(key);
    if size.is_none() && w.is_none() {
        return font;
    }
    font_at(size.unwrap_or(font.size), w.unwrap_or(weight))
}

/// A menu row's font: TIDAL's 12-point semibold, or the size and weight a
/// theme gives its `._actionTextInner_` words (Tidal TUI: 14, weight 500).
pub fn menu_text_font() -> egui::FontId {
    themed_font(
        dom_anchors::keys::THEME_MENU_TEXT,
        crate::theme::semibold(12.0),
        600,
    )
}

/// A page title's font (an album's, an artist's): bold at `size`, or the
/// size and weight a theme gives TIDAL's headline text (Tidal TUI: 14,
/// its `var(--font-size)` undefined), else its `h1` (Lunallena: 30).
pub fn headline_font(size: f32) -> egui::FontId {
    heading_font(
        dom_anchors::keys::THEME_HEADLINE,
        dom_anchors::keys::THEME_H1,
        size,
    )
}

/// TIDAL's large titles that are not a page's `h1` (whose words
/// [`headline_font`] and the rest read): the `h2` in an album's, playlist's
/// or mix's header, and an artist's name (`h2[data-test=artist-name]`). A
/// theme styles them apart: Lunallena's lime `h1` leaves an album's title
/// white in TIDAL, Giorgeous' `h2` sets it in large green capitals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Title {
    Header,
    ArtistName,
}

impl Title {
    /// The title's words and the heading round them.
    fn keys(self) -> (&'static str, &'static str) {
        use dom_anchors::keys::*;
        match self {
            Title::Header => (THEME_TITLE_TEXT, THEME_TITLE),
            Title::ArtistName => (THEME_ARTIST_NAME, THEME_ARTIST_NAME),
        }
    }
}

/// TIDAL's header title text size (`.wave-text-title-bold`).
const TIDAL_TITLE_SIZE: f32 = 32.0;

/// The look of an album's or playlist's own header title, TIDAL 2.46.0's
/// `h2` in the header's details box (see `dom_anchors::header_title_markup`),
/// where the page has one: a theme's rules for that element come first.
fn header_title_look(title: Title) -> Option<Arc<AnchorLook>> {
    if title != Title::Header {
        return None;
    }
    let own = with(|s| {
        s.last_frame
            .as_ref()
            .and_then(|f| f.page.as_ref())
            .and_then(|p| p.page_id.as_deref())
            .is_some_and(|id| matches!(id, "album" | "playlist"))
    });
    own.then(|| anchor_look(dom_anchors::keys::PAGE_TITLE))
        .flatten()
}

/// [`headline_font`] for `title`.
pub fn title_font(title: Title, size: f32) -> egui::FontId {
    let (text, heading) = title.keys();
    let own = header_title_look(title);
    // TIDAL's own 32 is the native size, which the header shrinks to fit.
    match own
        .as_ref()
        .and_then(|l| l.font_size)
        .filter(|s| (s - TIDAL_TITLE_SIZE).abs() > 0.01)
    {
        Some(themed) => {
            let weight = own.as_ref().and_then(|l| l.font_weight).unwrap_or(700);
            font_at(themed, weight)
        }
        None => match own.as_ref().and_then(|l| l.font_weight) {
            Some(weight) => font_at(heading_font(text, heading, size).size, weight),
            None => heading_font(text, heading, size),
        },
    }
}

/// [`headline_color`] for `title`.
pub fn title_color(title: Title, native: Color32) -> Color32 {
    let (text, heading) = title.keys();
    header_title_look(title)
        .and_then(|l| l.words())
        .or_else(|| heading_color(text, heading))
        .unwrap_or(native)
}

/// Where a theme moves `title` (`transform: translate()` on the header's
/// title, `em` of its 32 points), else nothing.
pub fn title_offset(title: Title) -> egui::Vec2 {
    header_title_look(title).map_or(egui::Vec2::ZERO, |l| l.moved())
}

/// [`headline_case`] for `title`.
pub fn title_case(title: Title, text: &str) -> Cow<'_, str> {
    if !on() {
        return Cow::Borrowed(text);
    }
    let (words, heading) = title.keys();
    let upper = header_title_look(title)
        .and_then(|l| l.uppercase)
        .or_else(|| uppercase(words))
        .or_else(|| uppercase(heading))
        .unwrap_or(false);
    cased(text, upper)
}

/// The CSS `filter` on `key` (colour matrix and `opacity()`), claiming it so
/// underlay does not double-filter the anchor.
pub fn host_filter(key: &str) -> Option<(Option<crate::css_filter::ColorFilter>, f32)> {
    if !on() {
        return None;
    }
    host(key, |h, vars| {
        let raw = h.style.filter.as_deref()?;
        underlay::claim_filter();
        let resolved = css::resolve_vars(raw, vars);
        let filter = crate::css_filter::ColorFilter::parse(&resolved);
        let opacity = underlay::filter_opacity(&resolved);
        (filter.is_some() || (opacity - 1.0).abs() > 1e-4).then_some((filter, opacity))
    })
}

/// [`headline_galley`] for `title`.
fn title_spacing(title: Title) -> Option<f32> {
    if !on() {
        return None;
    }
    let (words, heading) = title.keys();
    let own = match title {
        Title::Header if header_title_look(title).is_some() => {
            spacing(dom_anchors::keys::PAGE_TITLE)
        }
        Title::ArtistName => spacing(dom_anchors::keys::ARTIST_NAME),
        _ => None,
    };
    own.or_else(|| spacing(words))
        .or_else(|| (heading != words).then(|| spacing(heading)).flatten())
        .or_else(|| {
            (title == Title::ArtistName)
                .then(|| spacing(dom_anchors::keys::THEME_H2))
                .flatten()
        })
}

fn spaced_galley(
    ui: &egui::Ui,
    text: String,
    font: egui::FontId,
    color: Color32,
    letter_spacing: Option<f32>,
) -> Arc<egui::Galley> {
    match letter_spacing {
        Some(spacing) => {
            let mut job = egui::text::LayoutJob::single_section(
                text,
                egui::TextFormat {
                    font_id: font,
                    color,
                    extra_letter_spacing: spacing,
                    ..Default::default()
                },
            );
            job.wrap.max_width = f32::INFINITY;
            ui.painter().layout_job(job)
        }
        None => ui.painter().layout_no_wrap(text, font, color),
    }
}

pub fn title_galley(
    ui: &egui::Ui,
    title: Title,
    text: String,
    font: egui::FontId,
    color: Color32,
) -> Arc<egui::Galley> {
    let text = match title_case(title, &text) {
        Cow::Owned(upper) => upper,
        Cow::Borrowed(_) => text,
    };
    spaced_galley(ui, text, font, color, title_spacing(title))
}

/// A section title's font ("Your favorite artists", the play queue's
/// title), as [`headline_font`] for TIDAL's section headings and their
/// `h2`.
pub fn subheadline_font(size: f32) -> egui::FontId {
    heading_font(
        dom_anchors::keys::THEME_SUBHEADLINE,
        dom_anchors::keys::THEME_H2,
        size,
    )
}

/// Bold at `size`, or the size and weight a theme gives the heading's
/// words (`text`), else the heading element round them (`heading`).
fn heading_font(text: &str, heading: &str, size: f32) -> egui::FontId {
    let font = crate::theme::bold(size);
    if !on() {
        return font;
    }
    let size = font_size(text).or_else(|| font_size(heading));
    let weight = font_weight(text).or_else(|| font_weight(heading));
    if size.is_none() && weight.is_none() {
        return font;
    }
    font_at(size.unwrap_or(font.size), weight.unwrap_or(700))
}

/// A page title's colour: a theme's for TIDAL's headline words or its
/// `h1` (Lunallena's green), else `native`.
pub fn headline_color(native: Color32) -> Color32 {
    heading_color(
        dom_anchors::keys::THEME_HEADLINE,
        dom_anchors::keys::THEME_H1,
    )
    .unwrap_or(native)
}

/// A section title's colour, as [`headline_color`] for TIDAL's section
/// headings and their `h2`.
pub fn subheadline_color(native: Color32) -> Color32 {
    heading_color(
        dom_anchors::keys::THEME_SUBHEADLINE,
        dom_anchors::keys::THEME_H2,
    )
    .unwrap_or(native)
}

fn heading_color(text: &str, heading: &str) -> Option<Color32> {
    if !on() {
        return None;
    }
    color(text).or_else(|| color(heading)).filter(|c| c.a() > 0)
}

/// The `letter-spacing` a theme gives page titles, in points (Tidal TUI's
/// 6px, or an `h1` rule).
pub fn headline_spacing() -> Option<f32> {
    if !on() {
        return None;
    }
    spacing(dom_anchors::keys::THEME_HEADLINE).or_else(|| spacing(dom_anchors::keys::THEME_H1))
}

/// The `letter-spacing` a theme gives section headings and their `h2`.
pub fn subheadline_spacing() -> Option<f32> {
    if !on() {
        return None;
    }
    spacing(dom_anchors::keys::THEME_SUBHEADLINE).or_else(|| spacing(dom_anchors::keys::THEME_H2))
}

/// The `letter-spacing` a theme gives the play queue's `h2` title.
pub fn queue_title_spacing() -> Option<f32> {
    if !on() {
        return None;
    }
    spacing(dom_anchors::keys::QUEUE_TITLE).or_else(|| spacing(dom_anchors::keys::THEME_H2))
}

/// The `letter-spacing` a theme gives `key`'s words, in points.
fn spacing(key: &str) -> Option<f32> {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.letter_spacing.as_deref()?, vars);
        css::length(&v, 14.0, 0.0, [0.0, 0.0]).filter(|s| *s != 0.0)
    })
}

/// Whether a theme's `text-transform` on `key` sets its words in capitals:
/// `Some(true)` for `uppercase`, `Some(false)` for a value that stops
/// them (`none`), `None` without one or for `inherit` (the words take the
/// element round them).
fn uppercase(key: &str) -> Option<bool> {
    host(key, |h, vars| {
        let v = css::resolve_vars(h.style.text_transform.as_deref()?, vars);
        let v = v.trim().to_ascii_lowercase();
        match v.as_str() {
            "" | "inherit" | "unset" => None,
            _ => Some(v == "uppercase"),
        }
    })
}

/// `text` in capitals when `upper`.
fn cased(text: &str, upper: bool) -> Cow<'_, str> {
    if upper {
        Cow::Owned(text.to_uppercase())
    } else {
        Cow::Borrowed(text)
    }
}

/// A page title's words as a theme's `text-transform` for TIDAL's
/// headline text or its `h1` sets them.
pub fn headline_case(text: &str) -> Cow<'_, str> {
    if !on() {
        return Cow::Borrowed(text);
    }
    let upper = uppercase(dom_anchors::keys::THEME_HEADLINE)
        .or_else(|| uppercase(dom_anchors::keys::THEME_H1))
        .unwrap_or(false);
    cased(text, upper)
}

/// A section title's words as a theme's `text-transform` for TIDAL's
/// section headings or their `h2` sets them (Giorgeous' and Sunken
/// Tidal's `h2 { text-transform: uppercase }`: "YOUR FAVORITE ARTISTS").
pub fn subheadline_case(text: &str) -> Cow<'_, str> {
    if !on() {
        return Cow::Borrowed(text);
    }
    let upper = uppercase(dom_anchors::keys::THEME_SUBHEADLINE)
        .or_else(|| uppercase(dom_anchors::keys::THEME_H2))
        .unwrap_or(false);
    cased(text, upper)
}

/// The colour a theme's rules give the play queue's title (Giorgeous'
/// green `h2`, TidalCustomTheme's dark red market text), if any.
pub fn queue_title_color() -> Option<Color32> {
    if !on() {
        return None;
    }
    color(dom_anchors::keys::QUEUE_TITLE).filter(|c| c.a() > 0)
}

/// The title and artist colours a theme's rules give one row of the floating
/// play queue (`queue-item:<id>:title`, `:title-link`, `:artist:0`, `:artists`),
/// each `None` where no rule names it.
pub fn queue_row_colors(key: &str, current: bool) -> (Option<Color32>, Option<Color32>) {
    if !on() {
        return (None, None);
    }
    let own = |suffix: &str| {
        let full = if suffix.is_empty() {
            key.to_string()
        } else {
            format!("{key}:{suffix}")
        };
        color(&full).filter(|c| c.a() > 0)
    };
    let row = (!current).then(|| own("")).flatten();
    let title = own("title").or_else(|| own("title-link")).or(row);
    let artist = own("artist:0").or_else(|| own("artists")).or(row);
    (title, artist)
}

/// The play queue's title as a theme's `text-transform` for its `h2`
/// sets it (Giorgeous' "PLAY QUEUE").
pub fn queue_title_case(text: &str) -> Cow<'_, str> {
    if !on() {
        return Cow::Borrowed(text);
    }
    cased(
        text,
        uppercase(dom_anchors::keys::QUEUE_TITLE).unwrap_or(false),
    )
}

/// A page title laid out in `font` with the theme's letter spacing and
/// `text-transform`.
pub fn headline_galley(
    ui: &egui::Ui,
    text: String,
    font: egui::FontId,
    color: Color32,
) -> Arc<egui::Galley> {
    let text = match headline_case(&text) {
        Cow::Owned(upper) => upper,
        Cow::Borrowed(_) => text,
    };
    spaced_galley(ui, text, font, color, headline_spacing())
}

/// A section heading laid out in `font` with the theme's letter spacing and
/// `text-transform`.
pub fn subheadline_galley(
    ui: &egui::Ui,
    text: String,
    font: egui::FontId,
    color: Color32,
) -> Arc<egui::Galley> {
    let text = match subheadline_case(&text) {
        Cow::Owned(upper) => upper,
        Cow::Borrowed(_) => text,
    };
    spaced_galley(ui, text, font, color, subheadline_spacing())
}

/// The play queue heading laid out in `font` with the theme's letter spacing
/// and `text-transform`.
pub fn queue_title_galley(
    ui: &egui::Ui,
    text: String,
    font: egui::FontId,
    color: Color32,
) -> Arc<egui::Galley> {
    let text = match queue_title_case(&text) {
        Cow::Owned(upper) => upper,
        Cow::Borrowed(_) => text,
    };
    spaced_galley(ui, text, font, color, queue_title_spacing())
}

/// Plugins listen for `kind` on the anchor (or the document for `""`).
#[inline]
pub fn listens(key: &str, kind: &str) -> bool {
    host(key, |h, _| {
        h.listens.iter().any(|l| l == kind).then_some(())
    })
    .is_some()
}

/// The family an element's `font-family` value draws in, as a number
/// [`font_by_id`] turns back into the family: the first of its list that is
/// loaded (by a plugin, or installed on the computer), else its first
/// family if a plugin loaded that. `None` draws in the app's face.
pub fn element_font_id(value: &str) -> Option<u32> {
    with(|s| {
        // Not picked yet (the families were bound before this value was
        // seen): the first of its list that is loaded, a generic family
        // (`monospace`) being its system face.
        let name = match s.element_fonts.get(value.trim()) {
            Some(name) => name.clone(),
            None => pick_family(&css::family_list(value), &mut |name| {
                s.font_names.iter().any(|n| n == name)
            })?,
        };
        s.font_names
            .iter()
            .position(|n| *n == name)
            .map(|i| i as u32)
    })
}

/// The family [`element_font_id`] numbered, at the CSS `weight` (its
/// bold face for 700), if egui's fonts in `ctx` have it now.
///
/// egui aborts the app (panic=abort) when it lays out text in a family its
/// fonts lack, so a family is handed out only after egui's current fonts
/// are asked: one they lack (a window made again, fonts being swapped) is
/// `None`, the app's face, for that frame. It locks `ctx`: never call it
/// inside `ui.fonts_mut` or another closure that holds the context.
pub fn font_by_id(ctx: &egui::Context, id: u32, weight: u16) -> Option<egui::FontFamily> {
    let weight = match weight {
        w if w >= 700 => fastframe_fonts::Weight::Bold,
        w if w >= 600 => fastframe_fonts::Weight::SemiBold,
        w if w >= 500 => fastframe_fonts::Weight::Medium,
        _ => fastframe_fonts::Weight::Regular,
    };
    let name = with(|s| s.font_names.get(id as usize).cloned())?;
    // The regular face is the family's own name (the same faces).
    let regular = egui::FontFamily::Name(name.as_str().into());
    let wanted = if matches!(weight, fastframe_fonts::Weight::Regular) {
        regular.clone()
    } else {
        egui::FontFamily::Name(crate::theme::weighted_family(&name, weight).into())
    };
    ctx.fonts(|f| {
        let has = |family: &egui::FontFamily| f.definitions().families.contains_key(family);
        [wanted, regular].into_iter().find(has)
    })
}

// ---- Input back to plugins ---------------------------------------------------

/// Send an input event to the plugins' listeners.
pub fn send(target: DomTarget, kind: &str, data: serde_json::Value) {
    if matches!(target, DomTarget::Node(id) if id & super::plugin_slots::MEASURE_ID != 0) {
        return;
    }
    if kind == "click" && on() {
        with(|s| s.click_heard = true);
    }
    let mut event = Some(DomEvent {
        target,
        kind: kind.to_string(),
        data,
    });
    if in_page(|p| p.events.extend(event.take())).is_some() {
        return;
    }
    let Some(event) = event else {
        return;
    };
    if !on() {
        return;
    }
    with(|s| emit(&s.luna, event));
}

/// [`send`] for a key typed in a plugin's text field, waiting briefly for
/// the listeners (`KEY_WAIT`): whether one cancelled it, so the field
/// leaves the key as Chromium does. In a plugin's own page the event goes
/// with the page's others, unanswered.
pub fn send_key_verdict(target: DomTarget, data: serde_json::Value) -> bool {
    let mut event = Some(DomEvent {
        target,
        kind: "keystroke".into(),
        data,
    });
    if in_page(|p| p.events.extend(event.take())).is_some() || !on() {
        return false;
    }
    let Some(event) = event else {
        return false;
    };
    #[cfg(test)]
    {
        TEST_EVENTS.with(|e| e.borrow_mut().push(event.clone()));
        if let Some(cancelled) = TEST_KEY_VERDICT.with(std::cell::Cell::get) {
            return cancelled;
        }
    }
    let luna = with(|s| s.luna.clone());
    luna.is_some_and(|l| l.dom_event_verdict(event, KEY_WAIT) == Some(true))
}

/// Whether this right-click's `contextmenu` already went to the plugins,
/// with its press (`secondary_press`).
pub fn contextmenu_sent() -> bool {
    on() && with(|s| s.contextmenu_sent)
}

/// The window's input before egui reads it: a secondary-button press where
/// plugins listen for `contextmenu` sends them the event at once (Chromium
/// sends it with the press on Linux and macOS) and waits briefly for the
/// listeners. When one cancelled it (`preventDefault()`, or
/// `stopPropagation()` before TIDAL's root, where TIDAL opens its menu:
/// downloadmanager's own menus, a plugin taking over right-clicks), egui
/// never sees the press or its release, so the app's own menu does not
/// open, as TIDAL's does not.
///
/// A left click on an app element where a plugin's `click` listener runs
/// before TIDAL's root does the same with its release
/// ([`HostOverride::cancels_click`]): when the listener stopped the click
/// there (TidalEQ keeps Credits open), egui sees a release that is no
/// click, so the app does not act on it, as TIDAL's handler never runs.
/// Elsewhere a click waits for nothing. So does a key, outside a text field,
/// while a plugin's `keydown` listener hears keys before TIDAL's shortcuts
/// ([`DomOverlay::keys_first`]): a key it stopped there (AltPlay's Space
/// while it plays) never reaches the app.
pub fn filter_raw_input(raw: &mut egui::RawInput) {
    if !on() {
        return;
    }
    let (mut dropping, keys_first) =
        with(|s| (s.secondary_dropped, s.overlay.keys_first && !s.typing));
    let mut events = Vec::with_capacity(raw.events.len());
    for e in std::mem::take(&mut raw.events) {
        if keys_first
            && let egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = e
        {
            if !key_press(key, repeat, modifiers) {
                events.push(e);
            }
            continue;
        }
        let egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        } = e
        else {
            events.push(e);
            continue;
        };
        match (button, pressed) {
            (egui::PointerButton::Secondary, true) => {
                dropping = secondary_press(pos, modifiers);
                if !dropping {
                    events.push(e);
                }
            }
            (egui::PointerButton::Secondary, false) => {
                with(|s| s.secondary_released = true);
                if !std::mem::take(&mut dropping) {
                    events.push(e);
                }
            }
            (egui::PointerButton::Primary, true) => {
                with(|s| {
                    // Only where the pointer rested: last frame's widgets
                    // say what is there (a plugin's own button, say).
                    let rested = s.last_hover_pos.is_some_and(|p| p.distance(pos) < 0.5);
                    s.primary_press = rested.then(|| click_target(s, pos)).flatten();
                });
                events.push(e);
            }
            (egui::PointerButton::Primary, false) if primary_release(pos, modifiers) => {
                // Further than a click may travel, released there and back:
                // the press ends without a click, all within this frame.
                let away = pos + egui::vec2(1.0e5, 1.0e5);
                events.push(egui::Event::PointerMoved(away));
                events.push(egui::Event::PointerButton {
                    pos: away,
                    button,
                    pressed,
                    modifiers,
                });
                events.push(egui::Event::PointerMoved(pos));
            }
            _ => events.push(e),
        }
    }
    raw.events = events;
    with(|s| s.secondary_dropped = dropping);
}

/// How long a right-click waits for the plugins' `contextmenu` listeners
/// before the app's menu opens all the same.
const CONTEXTMENU_WAIT: Duration = Duration::from_millis(150);

/// How long a left click waits for the plugins' `click` listeners that may
/// cancel it before the app acts on it all the same.
const CLICK_WAIT: Duration = Duration::from_millis(50);

/// What a press at `pos` goes to, from last frame's layout: the plugin
/// element under the pointer, an anchor drawn over the page, or the
/// deepest app element there.
fn target_at(s: &State, pos: egui::Pos2) -> DomTarget {
    if let Some(hit) = s.last_pointer_node.filter(|h| h.rect.contains(pos)) {
        DomTarget::Node(hit.id)
    } else if let Some(key) = float_under(s.sent.as_deref(), &s.sent_levels, &s.last_floats, pos) {
        DomTarget::Host(key)
    } else {
        let key = s
            .sent
            .as_deref()
            .and_then(|t| host_at(t, &s.sent_levels, pos, |_| true))
            .map(|n| n.key.clone());
        DomTarget::Host(key.unwrap_or_default())
    }
}

/// The app element at `pos` whose click a plugin's listener may stop
/// ([`HostOverride::cancels_click`]): the one egui's hovered widget draws
/// ([`host_clicks`]), or else the deepest app element laid out there last
/// frame (AltPlay's document capture listener takes the player bar's next
/// button over, which draws no such widget).
fn click_target(s: &State, pos: egui::Pos2) -> Option<String> {
    if let Some(key) = &s.click_hover {
        return Some(key.clone());
    }
    match target_at(s, pos) {
        DomTarget::Host(key) if s.overlay.hosts.get(&key).is_some_and(|h| h.cancels_click) => {
            Some(key)
        }
        _ => None,
    }
}

/// Whether this frame's left click went to the plugins with its release.
pub fn click_sent() -> bool {
    on() && with(|s| s.click_sent)
}

/// A primary release at `pos`: when it ends a click on an app element where
/// a plugin's `click` listener may cancel it, sends the click and waits
/// briefly for the listeners; whether one stopped it before TIDAL's root.
fn primary_release(pos: egui::Pos2, m: egui::Modifiers) -> bool {
    let Some((luna, event)) = with(|s| {
        let pressed = s.primary_press.take()?;
        // Released on the element it went down on.
        let key = click_target(s, pos).filter(|k| *k == pressed)?;
        s.click_sent = true;
        let event = DomEvent {
            target: DomTarget::Host(key),
            kind: "click".into(),
            data: json!({
                "clientX": pos.x, "clientY": pos.y, "pageX": pos.x, "pageY": pos.y,
                "button": 0, "buttons": 0, "detail": 1,
                "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
            }),
        };
        #[cfg(test)]
        TEST_EVENTS.with(|e| e.borrow_mut().push(event.clone()));
        Some((s.luna.clone(), event))
    }) else {
        return false;
    };
    #[cfg(test)]
    if let Some(cancelled) = TEST_CLICK_VERDICT.with(std::cell::Cell::get) {
        return cancelled;
    }
    let started = Instant::now();
    let target = event.target.clone();
    let cancelled = luna.is_some_and(|l| l.dom_event_verdict(event, CLICK_WAIT) == Some(true));
    log::debug!(target: "luna", "click on {target:?}: cancelled {cancelled} in {:?}", started.elapsed());
    cancelled
}

/// How long a key waits for the plugins' `keydown` listeners that may stop
/// it before the app acts on it all the same.
const KEY_WAIT: Duration = Duration::from_millis(50);

/// A key pressed outside a text field while a plugin's listener hears keys
/// before TIDAL's shortcuts: sends its `keydown` and waits briefly for the
/// listeners; whether one stopped it before it bubbled to the document.
fn key_press(key: egui::Key, repeat: bool, m: egui::Modifiers) -> bool {
    let Some((luna, event)) = with(|s| {
        s.keydowns_sent = true;
        let event = DomEvent {
            target: DomTarget::Host(String::new()),
            kind: "keydown".into(),
            data: key_data(key, repeat, m),
        };
        #[cfg(test)]
        TEST_EVENTS.with(|e| e.borrow_mut().push(event.clone()));
        Some((s.luna.clone(), event))
    }) else {
        return false;
    };
    #[cfg(test)]
    if let Some(cancelled) = TEST_KEY_VERDICT.with(std::cell::Cell::get) {
        return cancelled;
    }
    let started = Instant::now();
    let cancelled = luna.is_some_and(|l| l.dom_event_verdict(event, KEY_WAIT) == Some(true));
    log::debug!(target: "luna", "keydown {key:?}: cancelled {cancelled} in {:?}", started.elapsed());
    cancelled
}

/// A secondary press at `pos`: when a plugin listens for `contextmenu` on
/// what is there, sends the event; whether a listener cancelled it.
fn secondary_press(pos: egui::Pos2, m: egui::Modifiers) -> bool {
    let Some((luna, event)) = with(|s| {
        let target = target_at(s, pos);
        let heard = |listens: &[String]| listens.iter().any(|l| l == "contextmenu");
        let listened = s.overlay.hosts.get("").is_some_and(|h| heard(&h.listens))
            || match &target {
                DomTarget::Host(key) => s.overlay.hosts.get(key).is_some_and(|h| heard(&h.listens)),
                DomTarget::Node(id) => {
                    fn find(
                        nodes: &[crate::luna::dom::VNode],
                        id: u64,
                    ) -> Option<&crate::luna::dom::VNode> {
                        nodes.iter().find_map(|n| {
                            if n.id == id {
                                Some(n)
                            } else {
                                find(&n.children, id)
                            }
                        })
                    }
                    s.overlay
                        .injected
                        .iter()
                        .any(|i| find(&i.nodes, *id).is_some_and(|n| heard(&n.listens)))
                }
            };
        if !listened {
            return None;
        }
        s.contextmenu_sent = true;
        let event = DomEvent {
            target,
            kind: "contextmenu".into(),
            data: json!({
                "clientX": pos.x, "clientY": pos.y, "pageX": pos.x, "pageY": pos.y,
                "button": 2, "buttons": 2,
                "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
            }),
        };
        #[cfg(test)]
        TEST_EVENTS.with(|e| e.borrow_mut().push(event.clone()));
        Some((s.luna.clone(), event))
    }) else {
        return false;
    };
    #[cfg(test)]
    if let Some(cancelled) = TEST_VERDICT.with(std::cell::Cell::get) {
        return cancelled;
    }
    luna.is_some_and(|l| l.dom_event_verdict(event, CONTEXTMENU_WAIT) == Some(true))
}

#[cfg(test)]
thread_local! {
    /// What [`secondary_press`] hears back in tests without a runtime.
    static TEST_VERDICT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// What [`primary_release`] hears back in tests without a runtime.
    static TEST_CLICK_VERDICT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// What [`key_press`] hears back in tests without a runtime.
    static TEST_KEY_VERDICT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Tests: the plugins' answer to a key's `keydown`.
#[cfg(test)]
pub(crate) fn test_key_verdict(cancelled: Option<bool>) {
    TEST_KEY_VERDICT.with(|v| v.set(cancelled));
}

/// Tests: the plugins' answer to a left click's `click`.
#[cfg(test)]
pub(crate) fn test_click_verdict(cancelled: Option<bool>) {
    TEST_CLICK_VERDICT.with(|v| v.set(cancelled));
}

/// Tests: the app element under the resting pointer whose click a plugin
/// may cancel.
#[cfg(test)]
pub(crate) fn test_click_hover() -> Option<String> {
    with(|s| s.click_hover.clone())
}

/// Tests: the plugins' answer to a right-click's `contextmenu`.
#[cfg(test)]
pub(crate) fn test_contextmenu_verdict(cancelled: Option<bool>) {
    TEST_VERDICT.with(|v| v.set(cancelled));
}

/// Track hover for enter/leave: `Some(true)` on entering, `Some(false)` on
/// leaving, `None` when nothing changed.
pub fn hover_change(key: HoverKey, hovered: bool) -> Option<bool> {
    if matches!(key, HoverKey::Node(id) if id & super::plugin_slots::MEASURE_ID != 0) {
        return None;
    }
    let mut key = Some(key);
    if let Some(r) = in_page(|p| {
        let key = key.take()?;
        let was = p.hovered.contains(&key);
        if hovered {
            p.hovered_now.insert(key);
        }
        match (was, hovered) {
            (false, true) => Some(true),
            (true, false) => Some(false),
            _ => None,
        }
    }) {
        return r;
    }
    let key = key?;
    with(|s| {
        let was = s.hovered.contains(&key);
        if hovered {
            s.hovered_now.insert(key);
        }
        match (was, hovered) {
            (false, true) => Some(true),
            (true, false) => Some(false),
            _ => None,
        }
    })
}

fn pointer_data(ui: &egui::Ui) -> serde_json::Value {
    let (pos, m) = ui.input(|i| (i.pointer.hover_pos().unwrap_or_default(), i.modifiers));
    json!({
        "clientX": pos.x, "clientY": pos.y, "button": 0,
        "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
    })
}

/// Click, double-click and right-click on a host anchor, when listened.
/// Returns whether a plugin heard the click.
pub fn host_clicks(ui: &egui::Ui, key: &str, response: &egui::Response) -> bool {
    if !on() {
        return false;
    }
    // Under the pointer, where a plugin may cancel a click: the next press
    // here waits for its verdict (`filter_raw_input`).
    if response.hovered() && host(key, |h, _| Some(h.cancels_click)) == Some(true) {
        with(|s| s.click_hover_now = Some(key.to_string()));
    }
    let mut heard = false;
    for (happened, kind) in [
        (response.clicked(), "click"),
        (response.double_clicked(), "dblclick"),
        (response.secondary_clicked(), "contextmenu"),
    ] {
        if happened && listens(key, kind) {
            // A right-click whose `contextmenu` went with the press, or a
            // click that went with its release.
            if (kind == "contextmenu" && contextmenu_sent()) || (kind == "click" && click_sent()) {
                heard = true;
                continue;
            }
            let mut data = pointer_data(ui);
            if kind == "contextmenu" {
                data["button"] = json!(2);
            }
            send(DomTarget::Host(key.to_string()), kind, data);
            heard = true;
        }
    }
    heard
}

/// Wheel over a host anchor goes to the plugins when they listen for it
/// (VolumeScroll on the volume slider); returns `true` when it did, and the
/// scroll is then taken from egui so the native widget leaves it alone.
pub fn wheel(ui: &egui::Ui, key: &str, r: Rect) -> bool {
    if !listens(key, "wheel") || !ui.rect_contains_pointer(r) {
        return false;
    }
    let (delta, shift) = (wheel_delta(ui.ctx()), ui.input(|i| i.modifiers.shift));
    if delta == egui::Vec2::ZERO {
        return true;
    }
    // egui: positive y scrolls up; DOM: positive deltaY scrolls down.
    send(
        DomTarget::Host(key.to_string()),
        "wheel",
        json!({ "deltaX": -delta.x, "deltaY": -delta.y, "deltaMode": 0, "shiftKey": shift }),
    );
    take_wheel(ui.ctx());
    true
}

/// This frame's mouse wheel in DOM pixels (a line is 100, as browsers do).
pub fn wheel_delta(ctx: &egui::Context) -> egui::Vec2 {
    ctx.input(|i| {
        i.events.iter().fold(egui::Vec2::ZERO, |sum, e| match e {
            egui::Event::MouseWheel { unit, delta, .. } => {
                sum + *delta
                    * match unit {
                        egui::MouseWheelUnit::Point => 1.0,
                        _ => 100.0,
                    }
            }
            _ => sum,
        })
    })
}

/// Take this frame's wheel from egui so nothing else scrolls with it.
pub fn take_wheel(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        i.smooth_scroll_delta = egui::Vec2::ZERO;
        i.events
            .retain(|e| !matches!(e, egui::Event::MouseWheel { .. }));
    });
}

/// keydown/keyup on the window go to `document` listeners (NativeFullscreen's
/// F11, PlayerKeyScroller's Shift+arrows, Deleter's Delete).
fn forward_keys(ctx: &egui::Context) {
    // Pressed keys that went before the frame ([`key_press`]) go no more.
    let sent = with(|s| std::mem::take(&mut s.keydowns_sent));
    let down = listens("", "keydown") && !sent;
    let up = listens("", "keyup");
    if !down && !up {
        return;
    }
    let events: Vec<(egui::Key, bool, bool, egui::Modifiers)> = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => Some((*key, *pressed, *repeat, *modifiers)),
                _ => None,
            })
            .collect()
    });
    // Typing into a text field is not for the document's shortcuts.
    if events.is_empty() || ctx.egui_wants_keyboard_input() {
        return;
    }
    for (key, pressed, repeat, m) in events {
        if (pressed && !down) || (!pressed && !up) {
            continue;
        }
        send(
            DomTarget::Host(String::new()),
            if pressed { "keydown" } else { "keyup" },
            key_data(key, repeat, m),
        );
    }
}

/// A key event's `key`, `code`, `repeat` and modifier fields.
fn key_data(key: egui::Key, repeat: bool, m: egui::Modifiers) -> serde_json::Value {
    let (dom_key, code) = dom_key(key, m.shift);
    json!({
        "key": dom_key, "code": code, "repeat": repeat,
        "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
    })
}

/// DOM `key` and `code` for an egui key.
pub fn dom_key(key: egui::Key, shift: bool) -> (String, String) {
    let name = key.name();
    if name.len() == 1 && name.chars().all(|c| c.is_ascii_alphabetic()) {
        let k = if shift {
            name.to_string()
        } else {
            name.to_ascii_lowercase()
        };
        return (k, format!("Key{}", name.to_ascii_uppercase()));
    }
    if name.len() == 1 && name.chars().all(|c| c.is_ascii_digit()) {
        return (name.to_string(), format!("Digit{name}"));
    }
    match key {
        egui::Key::Space => (" ".into(), "Space".into()),
        egui::Key::Enter => ("Enter".into(), "Enter".into()),
        egui::Key::Escape => ("Escape".into(), "Escape".into()),
        egui::Key::ArrowLeft => ("ArrowLeft".into(), "ArrowLeft".into()),
        egui::Key::ArrowRight => ("ArrowRight".into(), "ArrowRight".into()),
        egui::Key::ArrowUp => ("ArrowUp".into(), "ArrowUp".into()),
        egui::Key::ArrowDown => ("ArrowDown".into(), "ArrowDown".into()),
        _ => (name.to_string(), name.to_string()),
    }
}

// ---- Theme ------------------------------------------------------------------

/// The user's palette with what plugins changed (`--wave-color-*` tokens,
/// the page's background and text colour, the colour rules give TIDAL's
/// words). Returns the palette unchanged while Luna is off or nothing is overridden, so the
/// user's theme comes back when plugins stop.
/// Whether a Luna theme is currently styling the app's palette (false when
/// Luna is off or running plugins only without a theme).
pub fn is_themed() -> bool {
    if !on() {
        return false;
    }
    with(|s| s.theme.as_ref().is_some_and(|(_, _, p)| p.themed))
}

/// Whether any Luna theme or stylesheet has active visual overrides (palette
/// changes, host CSS rules, or root CSS variables). False when Luna is off or
/// enabled with no active theme/styles.
pub fn has_visual_theme() -> bool {
    if !on() {
        return false;
    }
    with(|s| {
        s.has_host_styles
            || !s.overlay.vars.is_empty()
            || s.theme.as_ref().is_some_and(|(_, _, p)| p.themed)
    })
}

/// Resolved Luna theme scrollbar appearance preserving full RGB colours,
/// border, corner radius, width, and persistent/dormant visibility.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarTheme {
    pub hidden: bool,
    pub width: Option<f32>,
    pub thumb: Option<Color32>,
    pub thumb_hover: Option<Color32>,
    pub track: Option<Color32>,
    pub border_color: Option<Color32>,
    pub border_width: f32,
    pub corner_radius: Option<egui::CornerRadius>,
    pub always_visible: bool,
}

/// Returns the active Luna theme's resolved [`ScrollbarTheme`] (preserving full
/// RGB colours, radius, border, and dormant visibility), or `None` while Luna
/// is off or no theme styles scrollbars.
pub fn scrollbar_theme() -> Option<ScrollbarTheme> {
    if !on() {
        return None;
    }
    with(|s| {
        let sb = s.overlay.scrollbar.as_ref()?;
        Some(resolve_scrollbar_theme(sb, &s.vars, s.frame.viewport))
    })
}

fn resolve_scrollbar_theme(
    sb: &crate::luna::dom::ScrollbarOverlay,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> ScrollbarTheme {
    let clean = |v: &str| {
        v.trim()
            .trim_end_matches("!important")
            .trim()
            .to_ascii_lowercase()
    };
    let width_kw = sb.width.as_deref().map(clean);
    let bar_hidden = sb.bar.as_ref().is_some_and(|b| {
        b.hidden()
            || b.width
                .as_deref()
                .and_then(|w| {
                    let r = resolve_vars_cow(w, vars);
                    css::length(strip_important(&r), 14.0, 14.0, viewport)
                })
                .is_some_and(|w| w <= 0.0)
    });
    let hidden = width_kw.as_deref() == Some("none") || bar_hidden;
    let width = if hidden {
        Some(0.0)
    } else if let Some(w) = sb
        .bar
        .as_ref()
        .and_then(|b| b.width.as_deref())
        .and_then(|w| {
            let r = resolve_vars_cow(w, vars);
            css::length(strip_important(&r), 14.0, 14.0, viewport)
        })
        .filter(|w| w.is_finite() && *w > 0.0)
    {
        Some(w.clamp(2.0, 14.0))
    } else if width_kw.as_deref() == Some("thin") {
        Some(6.0)
    } else {
        None
    };
    let style_bg = |st: &Style| -> Option<Color32> {
        let raw = st.background_color.as_deref()?;
        let r = resolve_vars_cow(raw, vars);
        css::color(&r)
    };
    let mut thumb = sb.thumb.as_ref().and_then(style_bg);
    let thumb_hover = sb.thumb_hover.as_ref().and_then(style_bg);
    let mut track = sb
        .track
        .as_ref()
        .and_then(style_bg)
        .or_else(|| sb.bar.as_ref().and_then(style_bg));
    if let Some(sc) = sb.color.as_deref() {
        let r = resolve_vars_cow(sc, vars);
        let stripped = strip_important(&r);
        if !stripped.eq_ignore_ascii_case("auto") {
            let mut toks = css::words_iter(stripped);
            if let (Some(t), Some(tr)) = (toks.next(), toks.next()) {
                if thumb.is_none() {
                    thumb = css::color(t);
                }
                if track.is_none() {
                    track = css::color(tr);
                }
            }
        }
    }
    let (border_width, border_color) = sb
        .thumb
        .as_ref()
        .and_then(|st| anchor_look::parse_border_sides(st, vars, viewport, 14.0))
        .and_then(|bs| {
            bs.uniform_solid().or_else(|| {
                bs.uniform_color_solid()
                    .map(|(s, c)| (s[0].max(s[1]).max(s[2]).max(s[3]), c))
            })
        })
        .map_or((0.0, None), |(w, c)| (w, Some(c)));
    let corner_radius = sb
        .thumb
        .as_ref()
        .and_then(|st| st.border_radius.as_deref())
        .or_else(|| sb.track.as_ref().and_then(|st| st.border_radius.as_deref()))
        .map(|raw| super::theme_layout::radii(Some(raw), vars, viewport))
        .filter(|r| *r != egui::CornerRadius::ZERO);
    let always_visible =
        !hidden && (thumb.is_some_and(|c| c.a() >= 128) || track.is_some_and(|c| c.a() > 0));
    ScrollbarTheme {
        hidden,
        width,
        thumb,
        thumb_hover,
        track,
        border_color,
        border_width,
        corner_radius,
        always_visible,
    }
}

/// Applies a Luna theme's global scrollbar rules (`scrollbar-width`,
/// `scrollbar-color`, `::-webkit-scrollbar` / `-track` / `-thumb` /
/// `-thumb:hover`) to Tidalfast's native [`egui::style::ScrollStyle`].
pub fn themed_scroll_style(base: egui::style::ScrollStyle) -> egui::style::ScrollStyle {
    if !on() {
        return base;
    }
    with(|s| {
        let Some(sb) = s.overlay.scrollbar.as_ref() else {
            return base;
        };
        apply_scrollbar_overlay(base, sb, &s.vars, s.frame.viewport)
    })
}

fn apply_scrollbar_overlay(
    mut style: egui::style::ScrollStyle,
    sb: &crate::luna::dom::ScrollbarOverlay,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> egui::style::ScrollStyle {
    let resolved = resolve_scrollbar_theme(sb, vars, viewport);
    if resolved.hidden {
        style.bar_width = 0.0;
        style.floating_width = 0.0;
        style.dormant_handle_opacity = 0.0;
        style.active_handle_opacity = 0.0;
        style.interact_handle_opacity = 0.0;
        style.dormant_background_opacity = 0.0;
        style.active_background_opacity = 0.0;
        style.interact_background_opacity = 0.0;
        return style;
    }
    if let Some(w) = resolved.width {
        let is_thin = sb.bar.as_ref().and_then(|b| b.width.as_deref()).is_none()
            && sb
                .width
                .as_deref()
                .is_some_and(|kw| strip_important(kw).eq_ignore_ascii_case("thin"));
        style.bar_width = w;
        style.floating_width = if is_thin { 5.0 } else { w };
    }
    if let Some(tc) = resolved.thumb {
        let a = (f32::from(tc.a()) / 255.0).clamp(0.0, 1.0);
        // Keep subtle translucent thumbs auto-hiding when dormant, while
        // themes declaring prominent/opaque scrollbar thumbs stay visible.
        style.dormant_handle_opacity = if a >= 0.5 {
            (a * 0.65).clamp(0.0, 1.0)
        } else {
            0.0
        };
        style.active_handle_opacity = a;
        style.interact_handle_opacity = resolved.thumb_hover.map_or_else(
            || (a * 1.4).clamp(a, 1.0),
            |hc| (f32::from(hc.a()) / 255.0).clamp(0.0, 1.0),
        );
    } else if let Some(hc) = resolved.thumb_hover {
        style.interact_handle_opacity = (f32::from(hc.a()) / 255.0).clamp(0.0, 1.0);
    }
    if let Some(tr) = resolved.track {
        let a = (f32::from(tr.a()) / 255.0).clamp(0.0, 1.0);
        style.dormant_background_opacity = if a > 0.0 {
            (a * 0.5).clamp(0.0, 1.0)
        } else {
            0.0
        };
        style.active_background_opacity = (a * 0.8).clamp(0.0, 1.0);
        style.interact_background_opacity = a;
    }
    if resolved.always_visible && resolved.track.is_some_and(|c| c.a() >= 128) {
        style.floating = false;
    }
    style
}

pub fn themed_palette(base: Palette) -> Palette {
    if !on() {
        return base;
    }
    with(|s| {
        let version = s.overlay.version;
        if let Some((v, b, themed)) = &s.theme
            && *v == version
            && *b == base
        {
            return *themed;
        }
        let themed = themed(&base, &s.overlay);
        let same_vars = s.theme.as_ref().is_some_and(|(_, prev_base, prev_themed)| {
            *prev_base == base && *prev_themed == themed
        }) && s.vars_root_version == Some(s.overlay.root_theme_version);
        s.theme = Some((version, base, themed));
        if same_vars {
            return themed;
        }
        let mut vars = wave_tokens(&themed);
        // Do not overwrite `--wave-color-solid-contrast-fill` with themed
        // `p.text` when the theme did not declare it on `:root` (keeps
        // unstyled dark menus like `sugarcoat` / `tidalcustomtheme`
        // `menu-title` readable against TIDAL's dark surface).
        if !s
            .overlay
            .vars
            .contains_key("--wave-color-solid-contrast-fill")
        {
            let [r, g, b, _] = base.text.to_srgba_unmultiplied();
            vars.insert(
                "--wave-color-solid-contrast-fill".into(),
                format!("#{r:02x}{g:02x}{b:02x}"),
            );
        }
        vars.extend(s.overlay.vars.iter().map(|(k, v)| (k.clone(), v.clone())));
        s.vars = Arc::new(vars);
        s.vars_root_version = Some(s.overlay.root_theme_version);
        s.page_layers = None;
        s.box_layers = None;
        s.nav_blur = None;
        s.moving_layers.clear();
        s.moving_templates.clear();
        s.theme_boxes = None;
        themed
    })
}

/// TIDAL's `--wave-*` design tokens as this palette paints them, so plugin
/// and theme CSS that reads them (`color-mix(in srgb, var(--wave-color-solid-base-brighter), ...)`,
/// a theme's `--gray-6: var(--wave-color-solid-base-brighter)`) resolves to
/// the app's colours. Names follow TIDAL's web app (2.43).
pub fn wave_tokens(p: &Palette) -> BTreeMap<String, String> {
    let hex = |c: Color32| {
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("rgba({r}, {g}, {b}, {:.3})", f32::from(a) / 255.0)
        }
    };
    let alpha = |c: Color32, a: f32| {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        format!("rgba({r}, {g}, {b}, {a})")
    };
    // TIDAL's own Dark palette has TIDAL's own steps (TIDAL 2.46.0's root:
    // bright #18181b, brighter #242429, brightest #303036), one above the
    // panel and surface shades Tidalfast paints with: the play queue's
    // `color-mix(in srgb, var(--wave-color-solid-base-brighter), ...)`
    // under the cotton candy family and Blur is that grey in TIDAL.
    let (bright, brighter, brightest) = if p.tidal_dark() {
        ("#18181b".into(), "#242429".into(), "#303036".into())
    } else {
        (hex(p.panel), hex(p.surface), hex(p.surface_hover))
    };
    let mut out: Vec<(String, String)> = [
        ("--wave-color-solid-base-fill", hex(p.window)),
        ("--wave-color-solid-base-base", hex(p.window)),
        ("--wave-color-solid-base-darkest", hex(p.window)),
        ("--wave-color-solid-base-bright", bright),
        ("--wave-color-solid-base-brighter", brighter),
        ("--wave-color-solid-base-brightest", brightest),
        ("--wave-color-solid-accent-fill", hex(p.accent)),
        ("--wave-color-solid-accent-base", hex(p.accent)),
        ("--wave-color-solid-accent-bright", hex(p.accent_hover)),
        ("--wave-color-solid-accent-brighter", hex(p.accent_hover)),
        (
            "--wave-color-solid-accent-dark",
            hex(blend(p.accent, Color32::BLACK, 0.2)),
        ),
        (
            "--wave-color-solid-accent-darker",
            hex(blend(p.accent, Color32::BLACK, 0.4)),
        ),
        (
            "--wave-color-solid-accent-darkest",
            hex(blend(p.accent, Color32::BLACK, 0.6)),
        ),
        (
            "--wave-color-solid-contrast-fill",
            if p.themed {
                "#ffffff".into()
            } else {
                hex(p.text)
            },
        ),
        (
            "--wave-color-solid-contrast-dark",
            hex(blend(p.text, p.secondary, 0.5)),
        ),
        ("--wave-color-solid-contrast-darker", hex(p.secondary)),
        ("--wave-color-solid-contrast-darkest", hex(p.dim)),
        ("--wave-color-solid-warning-fill", hex(p.danger)),
        ("--wave-color-solid-rainbow-red-fill", hex(p.danger)),
        ("--wave-color-solid-rainbow-yellow-fill", hex(p.warning)),
        ("--wave-color-background", hex(p.window)),
        ("--wave-color-background-elevated", hex(p.overlay)),
        ("--wave-color-background-hover", hex(p.surface_hover)),
        ("--wave-color-background-active", hex(p.surface_active)),
        ("--wave-color-border", hex(p.outline)),
        ("--wave-color-text", hex(p.text)),
        ("--wave-color-text-main", hex(p.text)),
        ("--wave-color-text-secondary", hex(p.secondary)),
        ("--wave-color-text-tertiary", hex(p.dim)),
        ("--wave-color-text-disabled", hex(p.dim)),
        ("--wave-color-text-placeholder", hex(p.dim)),
        ("--wave-color-text-link", hex(p.accent)),
        ("--wave-color-text-danger", hex(p.danger)),
        ("--wave-font-weight--bold", "700".into()),
        ("--wave-font-weight--demi", "600".into()),
        ("--wave-font-weight--medium", "500".into()),
        ("--wave-spacing--extra-extra-small", "4px".into()),
        ("--wave-spacing--extra-small", "8px".into()),
        ("--wave-spacing--small", "8px".into()),
        ("--wave-spacing--regular", "16px".into()),
        ("--wave-spacing--medium", "20px".into()),
        ("--wave-spacing--large", "24px".into()),
        ("--wave-spacing--extra-large", "40px".into()),
        ("--wave-spacing--extra-extra-large", "64px".into()),
        ("--wave-border-radius--none", "0px".into()),
        ("--wave-border-radius--extra-small", "4px".into()),
        ("--wave-border-radius--small", format!("{}px", p.radius)),
        ("--wave-border-radius--regular", "12px".into()),
        ("--wave-border-radius--full", "1000px".into()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    // Opacity ramps: `--wave-color-opacity-<colour>-<weight>` (and TIDAL's
    // older `-fill-` spelling) at TIDAL's `--wave-opacity--*` steps.
    const STEPS: [(&str, f32); 6] = [
        ("transparent", 0.0),
        ("ultra-thin", 0.05),
        ("thin", 0.1),
        ("regular", 0.4),
        ("thick", 0.6),
        ("ultra-thick", 0.8),
    ];
    for (step, a) in STEPS {
        if step != "transparent" {
            out.push((format!("--wave-opacity--{step}"), format!("{a}")));
        }
        for (name, c) in [
            ("contrast", p.text),
            ("base", p.window),
            ("accent", p.accent),
            ("special", p.warning),
        ] {
            out.push((
                format!("--wave-color-opacity-{name}-fill-{step}"),
                alpha(c, a),
            ));
            out.push((format!("--wave-color-opacity-{name}-{step}"), alpha(c, a)));
        }
    }
    // TIDAL 2.49 `--market-core-*` and `--frosted-glass-*` design tokens for
    // both Dark and Light palettes so `var()` / `color-mix()` resolve cleanly.
    let (surf5, surf10, surf20, surf30) = if p.dark {
        if p.tidal_dark() {
            (
                "#080808".into(),
                "#141414".into(),
                "#1c1c1c".into(),
                "#2d2d2d".into(),
            )
        } else {
            (
                hex(blend(p.window, p.panel, 0.5)),
                hex(p.panel),
                hex(p.surface),
                hex(p.overlay),
            )
        }
    } else {
        (hex(p.window), hex(p.panel), hex(p.surface), hex(p.overlay))
    };
    let (fill10, fill20, fill30, fill40, fill50) = if p.dark {
        (
            "rgba(255, 255, 255, 0.95)",
            "rgba(255, 255, 255, 0.35)",
            "rgba(255, 255, 255, 0.15)",
            "rgba(255, 255, 255, 0.08)",
            "rgba(255, 255, 255, 0.05)",
        )
    } else {
        (
            "rgba(0, 0, 0, 0.9)",
            "rgba(0, 0, 0, 0.42)",
            "rgba(0, 0, 0, 0.15)",
            "rgba(0, 0, 0, 0.05)",
            "rgba(0, 0, 0, 0.03)",
        )
    };
    let (text10, text20, text30) = if p.dark && p.tidal_dark() {
        (
            "rgba(255, 255, 255, 0.95)".into(),
            "rgba(255, 255, 255, 0.55)".into(),
            "rgba(255, 255, 255, 0.3)".into(),
        )
    } else {
        (hex(p.text), hex(p.secondary), hex(p.dim))
    };
    let market_tokens: [(&str, String); 34] = [
        ("--market-core-surface-5-color", surf5),
        ("--market-core-surface-10-color", surf10.clone()),
        ("--market-core-surface-20-color", surf20.clone()),
        ("--market-core-surface-30-color", surf30.clone()),
        ("--market-core-surface-10-dark-mode-color", "#141414".into()),
        ("--market-core-surface-20-dark-mode-color", "#1c1c1c".into()),
        ("--market-core-surface-30-dark-mode-color", "#2d2d2d".into()),
        (
            "--market-core-surface-10-light-mode-color",
            "#ffffff".into(),
        ),
        (
            "--market-core-surface-20-light-mode-color",
            "#ffffff".into(),
        ),
        (
            "--market-core-surface-30-light-mode-color",
            "#ffffff".into(),
        ),
        ("--market-core-fill-10-color", fill10.into()),
        ("--market-core-fill-20-color", fill20.into()),
        ("--market-core-fill-30-color", fill30.into()),
        ("--market-core-fill-40-color", fill40.into()),
        ("--market-core-fill-50-color", fill50.into()),
        (
            "--market-core-fill-10-dark-mode-color",
            "rgba(255, 255, 255, 0.95)".into(),
        ),
        (
            "--market-core-fill-30-dark-mode-color",
            "rgba(255, 255, 255, 0.15)".into(),
        ),
        (
            "--market-core-fill-10-light-mode-color",
            "rgba(0, 0, 0, 0.9)".into(),
        ),
        (
            "--market-core-fill-30-light-mode-color",
            "rgba(0, 0, 0, 0.15)".into(),
        ),
        (
            "--market-core-fill-black-color",
            if p.dark {
                hex(p.window)
            } else {
                "#000000".into()
            },
        ),
        (
            "--market-core-fill-white-color",
            if p.dark {
                "#ffffff".into()
            } else {
                hex(p.window)
            },
        ),
        ("--market-core-text-10-color", text10),
        ("--market-core-text-20-color", text20),
        ("--market-core-text-30-color", text30),
        (
            "--market-core-divider-10-dark-mode-color",
            "rgba(255, 255, 255, 0.3)".into(),
        ),
        (
            "--market-core-divider-20-dark-mode-color",
            "rgba(255, 255, 255, 0.08)".into(),
        ),
        (
            "--market-core-divider-10-light-mode-color",
            "rgba(0, 0, 0, 0.3)".into(),
        ),
        (
            "--market-core-divider-20-light-mode-color",
            "rgba(0, 0, 0, 0.05)".into(),
        ),
        (
            "--market-core-divider-10-color",
            if p.dark {
                "rgba(255, 255, 255, 0.3)".into()
            } else {
                "rgba(0, 0, 0, 0.3)".into()
            },
        ),
        ("--market-core-divider-20-color", hex(p.hairline())),
        (
            "--market-core-teal-text-color",
            if p.dark {
                "#16d8a7".into()
            } else {
                "#0c785d".into()
            },
        ),
        (
            "--market-core-yellow-text-dark-mode-color",
            "#ffbf00".into(),
        ),
        (
            "--market-core-yellow-text-light-mode-color",
            "#8a6600".into(),
        ),
        (
            "--frosted-glass-floating-surface",
            if p.dark {
                "rgba(40, 40, 40, 0.75)".into()
            } else {
                "rgba(219, 219, 219, 0.35)".into()
            },
        ),
    ];
    for (k, v) in market_tokens {
        out.push((k.to_string(), v));
    }
    out.push((
        "--market-core-yellow-text-color".into(),
        if p.dark {
            "#ffbf00".into()
        } else {
            "#8a6600".into()
        },
    ));
    out.push((
        "--market-core-red-text-color".into(),
        if p.dark {
            "#ff5a76".into()
        } else {
            "#bf0020".into()
        },
    ));
    out.push((
        "--market-core-blue-text-color".into(),
        if p.dark {
            "#4a95ff".into()
        } else {
            "#005ad9".into()
        },
    ));
    out.push((
        "--frosted-glass-nav-blur".into(),
        "blur(20px) saturate(180%)".into(),
    ));
    out.into_iter().collect()
}

/// TIDAL tokens and plugin variables for resolving `var()`.
pub fn vars() -> Arc<BTreeMap<String, String>> {
    if let Some(v) = in_page(|p| p.vars.clone()) {
        return v;
    }
    with(|s| s.vars.clone())
}

/// [`themed_palette`]'s mapping, pure: TIDAL's design tokens a theme sets
/// (`--wave-color-solid-base-fill` and the rest of the ramp, text, accent,
/// warning), the page's background and text colour, the text colour themes
/// give TIDAL's `[data-wave-color]` text roles (over the tokens).
pub fn themed(base: &Palette, o: &DomOverlay) -> Palette {
    let mut p = *base;
    let var = |names: &[&str]| {
        names.iter().find_map(|n| {
            let v = o.vars.get(*n)?;
            let c = css::color(&css::resolve_vars(v, &o.vars))?;
            (c.a() > 0).then_some(c)
        })
    };
    let host_color = |key: &str| {
        let v = o.hosts.get(key)?.style.color.as_deref()?;
        css::color(&css::resolve_vars(v, &o.vars)).filter(|c| c.a() > 0)
    };
    let page_bg = o
        .page
        .background_color
        .as_deref()
        .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
        .filter(|c| c.a() > 0)
        // A body fill of TIDAL's own black (Black Glow's `body, html {
        // background-color: #000 }`) leaves TIDAL's window as it was: it
        // does not make the theme's token ramp TIDAL's surfaces.
        .filter(|c| !(base.tidal_dark() && *c == base.window));
    // TIDAL's main container sits behind the sidebar and the page: a theme
    // that paints it (and clears those) gives the window its colour.
    let container_bg = o
        .hosts
        .get(dom_anchors::keys::MAIN_CONTAINER)
        .and_then(|h| h.style.background_color.as_deref())
        .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
        .filter(|c| c.a() >= 128);
    // `#main`, the page itself: a theme that paints it (TidalCustomTheme's
    // pink) and names no token puts the page's text on that colour.
    let main_bg = o
        .hosts
        .get(dom_anchors::keys::MAIN)
        .and_then(|h| h.style.background_color.as_deref())
        .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
        .filter(|c| c.a() >= 128);
    // TIDAL 2.43.2 paints its window, sidebar, cards, hovers, menus and
    // accents in its own colours, not from the root `--wave-*` tokens: under
    // Rose Pine, the Catppuccin flavours, Black Glow and the other token
    // themes its window stays black, its hovers grey and its playing
    // playlist teal, and only the page's words take the theme's
    // `--wave-color-solid-contrast-fill` (the body's colour). The tokens
    // stand for TIDAL's surfaces only where the theme paints the window
    // itself (Tidal Light's white `[class^="_main"]`, the cotton candy
    // family's main container), whose own rules read them.
    let painted = painted_container(o)
        .or(container_bg)
        .or(main_bg)
        .or(page_bg);
    // TIDAL 2.43.2 fills its window (the page and the sidebar) with its own
    // `--market-core-fill-black-color`, so a theme that sets that variable
    // (Sunken's `rgb(30, 30, 30)`) repaints the window while TIDAL's other
    // surfaces (queue, menus, hovers) keep their own colours. One that turns
    // the window light or dark against the base is a painted window.
    let market_black = var(&["--market-core-fill-black-color"])
        .map(opaque)
        .filter(|c| painted.is_none() && *c != base.window);
    let same_side = |c: &Color32| (luminance(*c) < 0.5) == base.dark;
    let own_window = market_black.filter(same_side);
    let painted = painted.or(market_black.filter(|c| !same_side(c)));
    let has_light_base_ramp = !base.dark
        && var(&[
            "--wave-color-solid-base-fill",
            "--wave-color-solid-base-base",
            "--wave-color-background",
            "--wave-color-solid-base-darkest",
        ])
        .is_some();
    let tokens = painted.is_some() || has_light_base_ramp;
    let ramp = |names: &[&str]| if tokens { var(names) } else { None };
    if let Some(c) = ramp(&[
        "--wave-color-solid-base-fill",
        "--wave-color-solid-base-base",
        "--wave-color-background",
        "--wave-color-solid-base-darkest",
    ])
    .or(painted)
    {
        p.window = opaque(c);
        p.panel = blend(p.window, base.text, 0.03);
        p.dark = luminance(p.window) < 0.5;
        // A window that changed between light and dark takes the other
        // base's text until the theme names its own.
        let flipped = p.dark != base.dark;
        let other = if p.dark {
            Palette::dark()
        } else {
            Palette::light()
        };
        if flipped {
            p.text = other.text;
            p.secondary = other.secondary;
            p.dim = other.dim;
        }
        let toward = p.text;
        p.surface = blend(p.window, toward, 0.08);
        p.surface_hover = blend(p.window, toward, 0.12);
        p.surface_active = blend(p.window, toward, 0.17);
        // TIDAL's menus keep their own #2d2d2d in its dark mode, whatever
        // the page's colours are (Sugarcoat's pale page, Meteor Night's
        // navy), unless a theme's rule or token says otherwise (below).
        p.overlay = if base.dark {
            Palette::TIDAL_MENU
        } else {
            p.window
        };
        p.outline = blend(p.window, toward, 0.14);
    }
    if let Some(c) = own_window {
        p.window = c;
    }
    if let Some(c) = ramp(&["--wave-color-solid-base-bright"]) {
        p.panel = opaque_over(c, p.window);
    }
    if let Some(c) = ramp(&[
        "--wave-color-solid-base-brighter",
        "--wave-color-solid-base-brighter-fill",
    ]) {
        p.surface = opaque_over(c, p.window);
        p.surface_hover = blend(p.surface, p.text, 0.05);
        p.surface_active = blend(p.surface, p.text, 0.1);
        p.overlay = p.surface;
    }
    if let Some(c) = ramp(&["--wave-color-solid-base-brightest"]) {
        p.surface_hover = opaque_over(c, p.window);
        p.overlay = p.surface_hover;
    }
    if let Some(c) = ramp(&["--wave-color-background-hover"]) {
        p.surface_hover = opaque_over(c, p.window);
    }
    if let Some(c) = ramp(&["--wave-color-background-active"]) {
        p.surface_active = opaque_over(c, p.window);
    }
    if let Some(c) = ramp(&["--wave-color-background-elevated"]) {
        p.overlay = opaque_over(c, p.window);
    }
    if let Some(c) = ramp(&["--wave-color-border"]) {
        p.outline = opaque_over(c, p.window);
    }
    // Explicit `:root` `--market-core-*` surface and divider tokens apply on
    // both dark and light palettes (TIDAL 2.49 reads these directly for panels,
    // cards, menus, and hairlines).
    let is_dark = p.dark;
    let mode_surf = |lvl: &str| {
        if is_dark {
            var(&[
                &format!("--market-core-surface-{lvl}-color"),
                &format!("--market-core-surface-{lvl}-dark-mode-color"),
            ])
        } else {
            var(&[
                &format!("--market-core-surface-{lvl}-color"),
                &format!("--market-core-surface-{lvl}-light-mode-color"),
            ])
        }
    };
    if let Some(c) = mode_surf("10") {
        p.panel = opaque_over(c, p.window);
    }
    if let Some(c) = mode_surf("20") {
        p.surface = opaque_over(c, p.window);
        p.surface_hover = blend(p.surface, p.text, 0.05);
        p.surface_active = blend(p.surface, p.text, 0.1);
    }
    if let Some(c) = mode_surf("30") {
        p.overlay = opaque_over(c, p.window);
        p.own_menu = true;
    }
    let divider_token = if p.dark {
        var(&[
            "--market-core-divider-20-color",
            "--market-core-divider-20-dark-mode-color",
            "--market-core-divider-10-dark-mode-color",
        ])
    } else {
        var(&[
            "--market-core-divider-20-color",
            "--market-core-divider-20-light-mode-color",
            "--market-core-divider-10-light-mode-color",
        ])
    };
    if let Some(c) = divider_token {
        p.outline = opaque_over(c, p.window);
    }
    let page_text = o
        .page
        .color
        .as_deref()
        .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
        .filter(|c| c.a() > 0);
    // The text role's stand-in (`span.wave-text-body-medium`) takes what a
    // rule gives TIDAL's words, and outranks the root tokens: a plugin that
    // colours every word (cover-colored-ui's `span { color: var(--its-own)
    // !important }`) does so over a theme's text token too, whatever its
    // variable is called.
    if let Some(c) = host_color(dom_anchors::keys::THEME_TEXT)
        .or_else(|| {
            var(&[
                "--wave-color-text-main",
                "--wave-color-text",
                "--wave-color-solid-contrast-fill",
                "--market-core-text-10-color",
            ])
        })
        .or(page_text)
    {
        p.text = opaque_over(c, p.window);
        // Under a theme that leaves TIDAL's window, its grey words stay.
        if tokens {
            p.secondary = blend(p.text, p.window, 0.45);
            p.dim = blend(p.text, p.window, 0.55);
        }
    }
    // A theme's `[data-wave-color=textSecondary]` colour reaches in TIDAL
    // only the few words that carry the attribute: under TIDAL's own window
    // its card subtitles, tabs, bar words and placeholders keep their grey
    // (Lunallena's accent, Synthwave '77's magenta). It stands for the grey
    // words only where the theme paints the window, whose rules recolour
    // them too, and there it outranks the root tokens as the text role's
    // stand-in does.
    if let Some(c) = tokens
        .then(|| host_color(dom_anchors::keys::THEME_SECONDARY))
        .flatten()
        .or_else(|| {
            ramp(&[
                "--wave-color-text-secondary",
                "--wave-color-solid-contrast-darker",
                "--wave-color-opacity-contrast-fill-ultra-thick",
            ])
        })
        .or_else(|| var(&["--market-core-text-20-color"]))
    {
        p.secondary = opaque_over(c, p.window);
    }
    if let Some(c) = ramp(&[
        "--wave-color-text-tertiary",
        "--wave-color-solid-contrast-darkest",
    ])
    .or_else(|| var(&["--market-core-text-30-color"]))
    {
        p.dim = opaque_over(c, p.window);
    }
    // Themes painting their own window (dark or light) apply their explicit
    // `:root` accent token to `p.accent` (contrast-guarded by `readable()`),
    // while dark themes that do not set an accent token keep TIDAL's teal/gold
    // semantics in `Palette::playing_name()`.
    if let Some(c) = ramp(&[
        "--wave-color-solid-accent-fill",
        "--wave-color-solid-accent-base",
        "--wave-color-accent",
    ]) {
        p.accent = opaque(c);
        p.accent_hover = ramp(&["--wave-color-solid-accent-bright"])
            .map(opaque)
            .unwrap_or_else(|| blend(p.accent, Color32::WHITE, 0.3));
        p.on_accent = if luminance(p.accent) > 0.5 {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
    }
    if let Some(c) = ramp(&[
        "--wave-color-solid-warning-fill",
        "--wave-color-text-danger",
        "--wave-color-solid-rainbow-red-fill",
    ]) {
        p.danger = opaque(c);
    }
    if let Some(c) = ramp(&["--wave-color-solid-rainbow-yellow-fill"]) {
        p.warning = opaque(c);
    }
    // Menus: what a theme gives TIDAL's context menu, or the popover round
    // it when the menu itself is see-through (the cotton candy family's
    // gradient: its mean colour).
    if let Some(c) = o
        .hosts
        .get(dom_anchors::keys::THEME_MENU)
        .and_then(|h| h.style.background_color.as_deref())
        .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
        .filter(|c| c.a() > 0)
        // A see-through menu painted by its `::before` (Lunallena's glass).
        .or_else(|| {
            o.hosts
                .get(dom_anchors::keys::THEME_MENU)?
                .before
                .as_ref()
                .and_then(|b| b.background_color.as_deref())
                .and_then(|v| css::color(&css::resolve_vars(v, &o.vars)))
                .filter(|c| c.a() > 0)
        })
        .or_else(|| {
            o.hosts
                .get(dom_anchors::keys::THEME_MENU_BOX)
                .and_then(|h| pill_fill(h, &o.vars))
                .filter(|c| c.a() > 0)
        })
    {
        p.overlay = opaque_over(c, p.window);
        p.own_menu = true;
    }
    if let Some(r) = o
        .vars
        .get("--wave-border-radius--small")
        .and_then(|v| css::length(&css::resolve_vars(v, &o.vars), 14.0, 0.0, [0.0, 0.0]))
    {
        p.radius = r.clamp(0.0, 24.0).round() as u8;
    }
    readable(&mut p, base);
    p.themed = p != *base;
    p.own_surfaces = (p.window == base.window || own_window == Some(p.window))
        && p.panel == base.panel
        && p.surface == base.surface
        && p.surface_hover == base.surface_hover
        && p.overlay == base.overlay;
    p
}

/// Applies CSS `mix-blend-mode` on the first matching anchor in `keys` when
/// compositing `fg` over a known background `bg` colour. Returns `fg`
/// unchanged while Luna is off or when no blend mode (or `normal`) is set.
pub fn blend_over(keys: &[&str], fg: Color32, bg: Color32) -> Color32 {
    if !on() {
        return fg;
    }
    let mode = keys.iter().find_map(|key| {
        host(key, |h, vars| {
            let raw = h.style.mix_blend_mode.as_deref()?;
            let resolved = css::resolve_vars(raw, vars);
            let clean = resolved.trim().trim_end_matches("!important").trim();
            (!clean.is_empty() && !clean.eq_ignore_ascii_case("normal"))
                .then(|| clean.to_ascii_lowercase())
        })
    });
    match mode.as_deref() {
        Some(m) => blend_css_mode(m, fg, bg),
        None => fg,
    }
}

pub(crate) fn blend_css_mode(mode: &str, fg: Color32, bg: Color32) -> Color32 {
    css_blend::blend_rgb(mode, fg, bg)
}

/// The colour a theme's main container (`._mainContainer_`, `#main`, `#wimp`
/// shell, or `body`/`html` page) shows when its `background-image` has a layer
/// that covers the viewport (e.g. an opaque gradient over a dark fallback
/// colour): that layer with the ones above it laid on. A gradient counts as
/// its average colour, a radial one at half strength (it fades out). `None`
/// when no layer covers, so a container of translucent glows over its colour
/// keeps that colour.
fn painted_container(o: &DomOverlay) -> Option<Color32> {
    let candidates = [
        o.hosts
            .get(dom_anchors::keys::MAIN_CONTAINER)
            .and_then(|h| h.style.background_image.as_deref()),
        o.hosts
            .get(dom_anchors::keys::MAIN)
            .and_then(|h| h.style.background_image.as_deref()),
        o.hosts
            .get(dom_anchors::keys::SHELL)
            .and_then(|h| h.style.background_image.as_deref()),
        o.page.background_image.as_deref(),
    ];
    candidates
        .into_iter()
        .flatten()
        .find_map(|image| painted_image_color(image, &o.vars))
}

fn painted_image_color(image: &str, vars: &BTreeMap<String, String>) -> Option<Color32> {
    let value = css::resolve_vars(&super::theme_gradient::keep_spin(image, vars), vars);
    let layers: Vec<PageLayer> = css::split_top(&value, ',')
        .iter()
        .filter_map(|layer| page_layer(layer.trim()))
        .collect();
    // The first layer listed is the top one.
    let average = |stops: &[Color32], strength: f32| {
        let colours: Vec<[u8; 4]> = stops.iter().map(|c| c.to_srgba_unmultiplied()).collect();
        let weight = colours.iter().map(|c| f32::from(c[3])).sum::<f32>();
        let channel = |i: usize| {
            let sum = colours
                .iter()
                .map(|c| f32::from(c[i]) * f32::from(c[3]))
                .sum::<f32>();
            (sum / weight.max(1.0)).round() as u8
        };
        let alpha = weight / colours.len().max(1) as f32 / 255.0;
        (
            Color32::from_rgb(channel(0), channel(1), channel(2)),
            alpha * strength,
        )
    };
    let flat = |layer: &PageLayer| match layer {
        PageLayer::Color(c) => Some((opaque(*c), c.a() as f32 / 255.0)),
        PageLayer::Linear { stops, .. } => Some(average(stops, 1.0)),
        PageLayer::Angled(g) => {
            let stops: Vec<Color32> = g.stops.iter().map(|(_, c)| *c).collect();
            Some(average(&stops, 1.0))
        }
        PageLayer::Radial { stops, .. } => Some(average(stops, 0.5)),
        PageLayer::Conic(c) => {
            let stops: Vec<Color32> = c.stops.iter().map(|(_, col)| *col).collect();
            Some(average(&stops, 1.0))
        }
        // Dots leave the colour under them as it is.
        PageLayer::Url(_) | PageLayer::Dot { .. } => None,
    };
    let covers = |layer: &PageLayer| match layer {
        PageLayer::Color(c) => c.a() == 255,
        PageLayer::Linear { stops, .. } => stops.iter().all(|c| c.a() == 255),
        PageLayer::Angled(g) => g.stops.iter().all(|(_, c)| c.a() == 255),
        PageLayer::Conic(c) => c.stops.iter().all(|(_, col)| col.a() == 255),
        PageLayer::Radial { .. } | PageLayer::Url(_) | PageLayer::Dot { .. } => false,
    };
    let top = layers.iter().position(covers)?;
    let (mut shown, _) = flat(&layers[top])?;
    for layer in layers[..top].iter().rev() {
        if let Some((c, a)) = flat(layer) {
            shown = blend(shown, c, a.clamp(0.0, 1.0));
        }
    }
    Some(shown)
}

/// Text stays legible on the themed window: a theme written for
/// backgrounds Tidalfast does not draw (images under TIDAL's own hashed
/// containers, CoverTheme's colours) could otherwise leave dark text on a
/// dark window. Roles below their contrast floor fall back.
fn readable(p: &mut Palette, base: &Palette) {
    let fallback = if luminance(p.window) < 0.5 {
        Palette::dark()
    } else {
        Palette::light()
    };
    let text_ok = contrast(p.text, p.window) >= 3.0;
    if !text_ok {
        p.text = if contrast(base.text, p.window) >= 3.0 {
            base.text
        } else {
            fallback.text
        };
    }
    if !text_ok || contrast(p.secondary, p.window) < 2.0 {
        p.secondary = blend(p.text, p.window, 0.4);
    }
    if !text_ok || contrast(p.dim, p.window) < 1.6 {
        p.dim = blend(p.text, p.window, 0.55);
    }
    if contrast(p.accent, p.window) < 1.5 {
        p.accent = if contrast(base.accent, p.window) >= 1.5 {
            base.accent
        } else {
            fallback.accent
        };
        p.accent_hover = blend(p.accent, Color32::WHITE, 0.3);
        p.on_accent = if luminance(p.accent) > 0.5 {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
    }
}

/// A theme's text colour, kept when it reads over `background` (laid over
/// `under` when see-through): contrast 2.5 or more. Themes colour TIDAL's
/// text for boxes Tidalfast does not paint (the cotton candy themes' light
/// card behind the player bar's title), which would leave it dark on dark.
pub fn readable_text(text: Color32, background: Color32, under: Color32) -> Option<Color32> {
    let bg = opaque_over(background, opaque(under));
    let fg = opaque_over(text, bg);
    (contrast(fg, bg) >= 2.5).then_some(text)
}

/// WCAG contrast ratio of two opaque colours (1 to 21).
pub(crate) fn contrast(a: Color32, b: Color32) -> f32 {
    let lum = |c: Color32| {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        let lin = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn opaque(c: Color32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgb(r, g, b)
}

pub(crate) fn opaque_over(c: Color32, under: Color32) -> Color32 {
    let a = c.a() as f32 / 255.0;
    blend(under, opaque(c), a)
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let a = a.to_srgba_unmultiplied();
    let b = b.to_srgba_unmultiplied();
    let ch = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8;
    Color32::from_rgb(ch(0), ch(1), ch(2))
}

fn luminance(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

/// The resolved CSS `filter` a theme sets on TIDAL's Now Playing backdrop
/// (`div._background_42cea4e`, falling back to legacy `.now-playing-background-image`),
/// claiming each anchor only when a color/blur filter is actually handled here.
pub fn now_playing_backdrop_filter() -> Option<(
    Arc<super::backdrop::Backdrop>,
    crate::css_filter::ColorFilter,
)> {
    if !on() {
        return None;
    }
    let read = |key: &str| {
        host(key, |h, vars| {
            let raw = h.style.filter.as_deref()?;
            let resolved = resolve_vars_cow(raw, vars);
            let color = crate::css_filter::ColorFilter::parse(&resolved)?;
            let gpu = super::backdrop::Backdrop::parse_cached(&resolved)?;
            underlay::claim_filter();
            Some((gpu, color))
        })
    };
    let primary = read(dom_anchors::keys::NP_BACKGROUND);
    let legacy = read(dom_anchors::keys::NP_BG_IMAGE);
    primary.or(legacy)
}

/// Whether the active theme renders Now Playing over a light surface rather
/// than TIDAL's default dark cover backdrop (via a brightening/inverting CSS
/// `filter` on the backdrop, or an opaque light `#nowPlaying` fill with the
/// cover hidden).
pub fn now_playing_is_light_themed(ctx: &egui::Context) -> bool {
    if !on() {
        return false;
    }
    let bright_filter = |key: &str| {
        underlay::quiet(|| {
            host(key, |h, vars| {
                let raw = h.style.filter.as_deref()?;
                let resolved = resolve_vars_cow(raw, vars);
                let filter = crate::css_filter::ColorFilter::parse(&resolved)?;
                let [r, g, b] = filter.apply_color([96, 96, 96]);
                Some(luminance(Color32::from_rgb(r, g, b)) > 0.55)
            })
        })
        .unwrap_or(false)
    };
    if bright_filter(dom_anchors::keys::NP_BACKGROUND)
        || bright_filter(dom_anchors::keys::NP_BG_IMAGE)
    {
        return true;
    }
    if [
        dom_anchors::keys::NP_BACKGROUND,
        dom_anchors::keys::NP_BG_IMAGE,
    ]
    .into_iter()
    .any(hidden)
    {
        let np_host = dom_anchors::now_playing_host(window_fullscreen(ctx));
        if underlay::quiet(|| fill(np_host)).is_some_and(|c| c.a() >= 128 && luminance(c) > 0.55) {
            return true;
        }
    }
    false
}

/// The fill for a native surface whose host a plugin restyled: the
/// plugin's background, else `native`. A page painted by a plugin
/// ([`paint_page`]) shows through the main area and sidebar.
/// The player bar's colour when a theme fills `#footerPlayer` itself:
/// TIDAL lays its own glass (`#282828` at 75 %) over that fill (see
/// [`footer_glass`]). Measured: Tidal Amoled's black bar shows rgb(31,
/// 31, 31) in TIDAL, Minimalist Black's `#181818` rgb(36, 36, 36). `fill`
/// is the theme's colour, `under` what lies beneath a see-through one.
pub fn footer_under_glass(fill: Color32, under: Color32) -> Color32 {
    if footer_glass() {
        tidal_bar_glass(fill, under)
    } else {
        fill
    }
}

/// Whether TIDAL's own bar glass lies over a theme's look for the bar.
/// The glass is the bar's `::after` (TIDAL 2.46.0: `background:
/// #282828bf; backdrop-filter: blur(20px) saturate(180%); z-index: -1;
/// inset: 0`): it covers the bar's own background, colour and pictures
/// (Sugarcoat's and Cotton Candy's radial glow under it), unless the
/// theme clears the background or backdrop filter of that `::after` or
/// hides it (TidalCustomTheme's `[class^="_player_"]:after { background:
/// none; backdrop-filter: none }` leaves its pink bar pink in TIDAL). The
/// bar's `::before` is TIDAL's shadow above the bar, not the glass: a
/// theme that hides it (Sunken Tidal, the cotton candy family) or draws a
/// line in it (Lunallena) keeps the glass.
pub fn footer_glass() -> bool {
    if !on() {
        return false;
    }
    host(dom_anchors::keys::FOOTER, |h, vars| {
        let cleared = h.after.as_ref().is_some_and(|a| {
            a.background_color.is_some()
                || a.background_image.is_some()
                || a.backdrop_filter.is_some()
                || a.display.is_some()
        });
        Some(!cleared && own_fill(h, vars).is_some())
    })
    .unwrap_or(false)
}

/// A theme's box for a bar that stays on the window's edge: `#footerPlayer`
/// moved by a `transform`, wider or narrower by a `width`, its border taking
/// room from what it holds (Tidal Light's `width: 100.3%`,
/// `translate(-2px, 2px)` and 2 px border). TIDAL's bar holds its parts, so
/// they go with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FooterBox {
    translate: egui::Vec2,
    width: Option<f32>,
    border: [f32; 4],
}

impl FooterBox {
    /// The bar's box, and the room for its parts: `content` is that room
    /// with no theme, `margin` the bar's padding on either side of it.
    pub fn place(&self, content: Rect, margin: f32) -> (Rect, Rect) {
        let mut outer = content.expand2(egui::vec2(margin, 0.0));
        if let Some(width) = self.width {
            outer.max.x = outer.min.x + width;
        }
        let outer = outer.translate(self.translate);
        let [_, right, _, left] = self.border;
        let inner = Rect::from_min_max(
            egui::pos2(outer.left() + left + margin, outer.top()),
            egui::pos2(outer.right() - right - margin, outer.bottom()),
        );
        (outer, inner)
    }
}

/// The theme's [`FooterBox`], `None` while it leaves the bar's box alone.
pub fn footer_box(viewport: egui::Vec2) -> Option<FooterBox> {
    use dom_anchors::keys::FOOTER;
    let translate = anchor_look(FOOTER).map_or(egui::Vec2::ZERO, |l| l.moved());
    let width = host(FOOTER, |h, vars| {
        let v = css::resolve_vars(h.style.width.as_deref()?, vars);
        css::length(&v, 14.0, viewport.x, [viewport.x, viewport.y])
    })
    .filter(|w| *w > 0.0);
    let border = underlay::quiet(|| outline_sides(FOOTER, Color32::TRANSPARENT))
        .map_or([0.0; 4], |(sides, _)| sides);
    (translate != egui::Vec2::ZERO || width.is_some() || border[1] > 0.0 || border[3] > 0.0)
        .then_some(FooterBox {
            translate,
            width,
            border,
        })
}

/// Whether `key` has a visible themed top border, without claiming its border
/// for underlay suppression.
pub fn has_top_border(key: &str) -> bool {
    if !on() {
        return false;
    }
    let viewport = viewport();
    underlay::quiet(|| {
        if let Some((sides, color)) = host(key, |h, vars| {
            anchor_look::some_sides(&h.style, vars, viewport)
        }) {
            return sides[0] > 0.0 && color.a() > 0;
        }
        outline_sides(key, Color32::TRANSPARENT)
            .is_some_and(|(sides, color)| sides[0] > 0.0 && color.a() > 0)
    })
}

/// What TIDAL's bar glass paints over the bar's own look.
pub const TIDAL_BAR_GLASS: Color32 = Color32::from_rgba_premultiplied(30, 30, 30, 191);

/// TIDAL's bar glass, `#282828` at 75 %, over `fill` laid on `under`.
pub fn tidal_bar_glass(fill: Color32, under: Color32) -> Color32 {
    let base = crate::motion::blend(
        under.to_opaque(),
        fill.to_opaque(),
        f32::from(fill.a()) / 255.0,
    );
    crate::motion::blend(base, Color32::from_rgb(40, 40, 40), 0.75)
}

pub fn surface(key: &str, native: Color32) -> Color32 {
    if !on() {
        return native;
    }
    let page_painted = see_through();
    // The boxes in it paint their fills over its own, as CSS paints them: a
    // box made see-through (`background: unset`) shows what they paint
    // (CoverTheme clears the sidebar's wrapper and tints `aside#sidebar` in
    // it 30 % grey), a box the theme leaves alone shows the ones it fills
    // (TidalCustomTheme paints `#sidebar` its sidebar pink), and a box it
    // fills is covered by them (Sugarcoat's wrapper glass under its opaque
    // pink `aside`); see-through fills add up.
    let own = stacked_fill(key);
    if let Some(c) = own {
        return c;
    }
    let see_through = matches!(
        key,
        dom_anchors::keys::MAIN | dom_anchors::keys::MAIN_CONTAINER | dom_anchors::keys::SIDEBAR
    );
    if page_painted && see_through {
        native.gamma_multiply(0.35)
    } else {
        native
    }
}

/// Whether a plugin made `key`'s text selectable (`user-select: text`).
pub fn selectable(key: &str) -> bool {
    on() && with(|s| s.overlay.hosts.get(key).is_some_and(|h| h.selectable))
}

/// The `::selection` colours on `key`: highlight and text, each when set.
pub fn selection_colors(key: &str) -> (Option<Color32>, Option<Color32>) {
    if !on() {
        return (None, None);
    }
    with(|s| {
        let Some(st) = s.overlay.hosts.get(key).and_then(|h| h.selection.as_ref()) else {
            return (None, None);
        };
        (
            style_color(st, |s| s.background_color.as_ref(), &s.vars),
            style_color(st, |s| s.color.as_ref(), &s.vars),
        )
    })
}

/// The pointer is `offset` UTF-16 units into `key`'s text this frame: a
/// press or release now tells plugins where in the text it was, and the
/// runtime selects the characters between press and release.
pub fn text_point(key: &str, offset: usize) {
    if on() {
        with(|s| s.text_point = Some((key.to_string(), offset)));
    }
}

/// Whether the page has a background picture or plugin layer behind it.
pub fn page_see_through() -> bool {
    see_through()
}

/// Whether the main area and sidebar show what is painted under them: a
/// picture on the page or the main container, or a plugin layer behind the
/// page (spinny-cover's cover).
fn see_through() -> bool {
    on() && (with(|s| {
        has_bg_image(s.overlay.page.background_image.as_deref())
            || s.overlay
                .hosts
                .get(dom_anchors::keys::MAIN_CONTAINER)
                .is_some_and(|h| has_bg_image(h.style.background_image.as_deref()))
    }) || super::plugin_slots::has_backdrop())
}

/// TIDAL's boxes inside the box a native surface draws, which share its
/// rect: each paints its own background over the one round it, so
/// see-through fills add up (spinny-cover's 30 % on the sidebar wrapper
/// and again on `aside#sidebar` in it).
fn nested(key: &str) -> &'static [&'static str] {
    use dom_anchors::keys::*;
    match key {
        // `#sidebar-content` is the navigation block alone (TIDAL 2.46.0),
        // not a box the size of the sidebar.
        SIDEBAR => &[SIDEBAR_NAV],
        MAIN => &[MAIN_CONTENT],
        _ => &[],
    }
}

/// `key`'s fill with the fills of the boxes [`nested`] in it laid over it,
/// as CSS paints them; `None` when none of them has one.
fn stacked_fill(key: &str) -> Option<Color32> {
    std::iter::once(key)
        .chain(nested(key).iter().copied())
        .filter_map(fill)
        .reduce(layered)
}

/// `top` painted over `under` (premultiplied, in the gamma space browsers
/// and the painter blend in).
fn layered(under: Color32, top: Color32) -> Color32 {
    let keep = 1.0 - top.a() as f32 / 255.0;
    let ch = |t: u8, u: u8| (t as f32 + u as f32 * keep).round().min(255.0) as u8;
    Color32::from_rgba_premultiplied(
        ch(top.r(), under.r()),
        ch(top.g(), under.g()),
        ch(top.b(), under.b()),
        ch(top.a(), under.a()),
    )
}

/// The fill of a box over the page's content whose theme asks for a
/// `backdrop-filter: blur()`. A blur of the content behind is not drawn, and
/// a see-through glass would show that content's text plainly, so the glass
/// colour is laid over `base` (the window's colour) and the fill is opaque.
/// A box without a backdrop blur keeps `fill`.
pub fn frosted(key: &str, fill: Color32, base: Color32) -> Color32 {
    if !on() || fill.a() == 255 {
        return fill;
    }
    let blurs = with(|s| {
        let h = s.overlay.hosts.get(key)?;
        let f = css::resolve_vars(h.style.backdrop_filter.as_deref()?, &s.vars);
        super::plugin_slots::blur_points(&f, s.frame.viewport)
    })
    .is_some();
    if !blurs {
        return fill;
    }
    let (f, b) = (egui::Rgba::from(fill), egui::Rgba::from(base));
    let through = 1.0 - f.a();
    Color32::from(egui::Rgba::from_rgba_premultiplied(
        f.r() + b.r() * through,
        f.g() + b.g() * through,
        f.b() + b.b() * through,
        1.0,
    ))
}

/// The theme's shell geometry for (overlay version, window size).
type LayoutCache = (
    (u64, [u32; 2]),
    Option<Arc<super::theme_layout::ThemeLayout>>,
);

fn overlay_has_host_styles(o: &DomOverlay) -> bool {
    o.hosts
        .iter()
        .any(|(k, h)| !k.is_empty() && h.has_visual_override())
}

pub(super) fn hash_host(h: &HostOverride) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    h.hash(&mut hasher);
    hasher.finish()
}

/// Parsed box layers by anchor key, plus a structural `HostOverride` hash
/// table so identical scrolled-in rows share one `Arc<Vec<BoxLayer>>`.
#[derive(Default)]
struct BoxLayerMap {
    by_key: HashMap<String, Arc<Vec<BoxLayer>>>,
    by_hash: HashMap<u64, (String, Arc<Vec<BoxLayer>>)>,
}

impl BoxLayerMap {
    #[cfg(test)]
    fn get(&self, key: &str) -> Option<&Arc<Vec<BoxLayer>>> {
        self.by_key.get(key)
    }

    fn retain_unchanged(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.by_key.retain(|k, _| keep(k));
        self.by_hash.retain(|_, (k, _)| keep(k));
    }
}

type BoxLayerCache = (BoxLayerMap, BoxLayerMap);

fn resolve_box_layers(
    s: &mut State,
    key: &str,
    viewport: [f32; 2],
    painting: bool,
) -> Option<Arc<Vec<BoxLayer>>> {
    let host = s.host(key)?;
    let slot = if painting {
        &s.box_layers.as_ref()?.3.1
    } else {
        &s.box_layers.as_ref()?.3.0
    };
    if let Some(hit) = slot.by_key.get(key) {
        return Some(hit.clone());
    }
    let h = hash_host(host);
    let reused = slot
        .by_hash
        .get(&h)
        .and_then(|(sample, layers)| (s.host(sample) == Some(host)).then(|| layers.clone()));
    if let Some(layers) = reused {
        let slot = if painting {
            &mut s.box_layers.as_mut()?.3.1
        } else {
            &mut s.box_layers.as_mut()?.3.0
        };
        slot.by_key.insert(key.to_string(), layers.clone());
        return Some(layers);
    }
    let vars = s.vars.clone();
    let built = Arc::new(box_layers(host, &vars, viewport));
    let slot = if painting {
        &mut s.box_layers.as_mut()?.3.1
    } else {
        &mut s.box_layers.as_mut()?.3.0
    };
    slot.by_key.insert(key.to_string(), built.clone());
    slot.by_hash
        .entry(h)
        .or_insert_with(|| (key.to_string(), built.clone()));
    Some(built)
}

fn cached_box_layers(
    s: &mut State,
    key: &str,
    viewport: [f32; 2],
    painting: bool,
) -> Option<Arc<Vec<BoxLayer>>> {
    let version = s.overlay.version;
    let avail = super::backdrop::available();
    if s.box_layers
        .as_ref()
        .is_none_or(|(v, at, a, _)| *v != version || *at != viewport || *a != avail)
    {
        s.box_layers = Some((version, viewport, avail, BoxLayerCache::default()));
        s.moving_layers.clear();
        s.moving_templates.clear();
    }
    resolve_box_layers(s, key, viewport, painting)
}

pub(super) fn has_border_layer(key: &str) -> bool {
    if !on() {
        return false;
    }
    let viewport = viewport();
    with(|s| {
        cached_box_layers(s, key, viewport, false).is_some_and(|layers| {
            layers.iter().any(|l| {
                matches!(
                    l,
                    BoxLayer::Border(..)
                        | BoxLayer::Sides(..)
                        | BoxLayer::BorderSides(..)
                        | BoxLayer::BorderImage(..)
                )
            })
        })
    })
}

pub fn has_paint_layers(key: &str) -> bool {
    if !on() {
        return false;
    }
    let viewport = viewport();
    with(|s| {
        cached_box_layers(s, key, viewport, false).is_some_and(|layers| {
            layers.iter().any(|l| {
                !matches!(
                    l,
                    BoxLayer::Border(..)
                        | BoxLayer::Sides(..)
                        | BoxLayer::BorderSides(..)
                        | BoxLayer::BorderImage(..)
                        | BoxLayer::Corners(..)
                )
            })
        })
    })
}

/// An anchor's box layers made with the values an animation gave its
/// registered custom properties (name, CSS value), and those values.
type MovingLayers = (Vec<(String, String)>, Arc<Vec<BoxLayer>>);

/// One thing a theme paints on an anchor's box, in painting order.
#[derive(Clone, Debug, PartialEq)]
pub enum BoxLayer {
    /// `backdrop-filter: blur()`: the page's picture, blurred, behind.
    Frost(f32),
    /// What the box's `backdrop-filter: brightness()` does to the window
    /// under it, as a colour laid over (a box with no fill of its own).
    /// Left out, as [`BoxLayer::Frost`] is, where the filter is drawn
    /// ([`super::backdrop`]).
    Veil(Color32, egui::CornerRadius),
    /// The backdrop filter of a see-through box, drawn on the GPU
    /// ([`super::backdrop`]) in place of [`BoxLayer::Frost`] and
    /// [`BoxLayer::Veil`].
    Backdrop(Arc<super::backdrop::Backdrop>),
    /// A `::before`/`::after` fill (the box's own fill is [`surface`]'s).
    Fill(Color32, egui::CornerRadius),
    /// A gradient or colour layer of a `background-image`.
    Paint(PageLayer),
    /// A `url()` layer, with the style that sizes and places it.
    Image(Box<Style>),
    /// A `border` drawn round the box: width, colour, corner radii.
    Border(f32, Color32, egui::CornerRadius),
    /// A border on some sides only, top right bottom left, and its colour.
    Sides([f32; 4], Color32),
    /// A rich 4-side border with per-side colors and/or dashed/dotted/double styles.
    BorderSides(Box<anchor_look::BorderSides>, egui::CornerRadius),
    /// A `border-image` gradient painted across the element's border strips.
    BorderImage([f32; 4], Arc<super::theme_gradient::Angled>),
    /// The box's own corners, rounding its linear gradients (put last, and
    /// only when the box has both).
    Corners(egui::CornerRadius),
    /// A linear gradient on a `background-size` wider than the box (the
    /// cotton candy tiles' `600%`): the box shows a window of it, at
    /// `start` (0 to 1 along the gradient) unless an animation moves it.
    Window {
        layer: PageLayer,
        scale: f32,
        start: f32,
    },
    /// A gradient on a `background-size` smaller than the box on a side, or
    /// set in points (the now-playing view's `800px 800px` glows): the
    /// gradient fills one tile, repeated over the box from where
    /// `background-position` puts one.
    Tiled(Box<Tile>),
    /// A `background-attachment: fixed` layer: anchored to the viewport rect
    /// and clipped to the host box (and its rounded corners).
    Fixed(Box<BoxLayer>),
}

/// A gradient layer drawn as tiles ([`BoxLayer::Tiled`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// The gradient, as it fills one tile.
    pub layer: PageLayer,
    /// The tile's width and height.
    pub size: [TileLen; 2],
    /// Where one tile's top left corner lies: points from the box's, or a
    /// fraction of the room the tile leaves (CSS `background-position`).
    pub at: [TileLen; 2],
    /// Raw resolved per-layer `background-position` entry (for full 1/2/3/4-
    /// value CSS edge offsets, negative offsets, `em`/`rem`/`vw`/`vh`/`calc()`).
    pub pos_raw: Option<String>,
    /// `background-repeat` across and down (CSS's `repeat` by default).
    pub repeat: [bool; 2],
}

/// One side of a tile's size or place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileLen {
    /// Points.
    Px(f32),
    /// A fraction: of the box (a size), of the room the tile leaves (a
    /// place).
    Frac(f32),
    /// `auto`: the box's own (a size).
    Auto,
}

impl TileLen {
    /// A size word (`450px`, `50%`, `2em`, `10vw`, `calc(...)`, `auto`, `0`).
    fn size_in(word: &str, viewport: [f32; 2]) -> Option<Self> {
        let w = word
            .trim()
            .trim_end_matches("!important")
            .trim()
            .to_ascii_lowercase();
        let number = |v: &str| v.trim().parse::<f32>().ok().filter(|n| n.is_finite());
        if w == "auto" {
            Some(Self::Auto)
        } else if let Some(p) = w.strip_suffix('%') {
            number(p)
                .filter(|n| *n >= 0.0)
                .map(|n| Self::Frac(n / 100.0))
        } else if let Some(p) = w.strip_suffix("px") {
            number(p).filter(|n| *n >= 0.0).map(Self::Px)
        } else if w == "0" {
            Some(Self::Px(0.0))
        } else {
            css::length(&w, 14.0, 0.0, viewport)
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map(Self::Px)
        }
    }

    /// A signed position token (`-10px`, `50%`, `2em`, `10vw`, `calc(...)`).
    fn pos_in(word: &str, viewport: [f32; 2]) -> Option<Self> {
        let w = word
            .trim()
            .trim_end_matches("!important")
            .trim()
            .to_ascii_lowercase();
        let number = |v: &str| v.trim().parse::<f32>().ok().filter(|n| n.is_finite());
        if let Some(p) = w.strip_suffix('%') {
            number(p).map(|n| Self::Frac(n / 100.0))
        } else if let Some(p) = w.strip_suffix("px") {
            number(p).map(Self::Px)
        } else if w == "0" || w == "+0" || w == "-0" {
            Some(Self::Px(0.0))
        } else {
            css::length(&w, 14.0, 0.0, viewport)
                .filter(|n| n.is_finite())
                .map(Self::Px)
        }
    }

    /// The length on a side `room` long (the box's for a size, the room
    /// left for a place).
    fn of(self, room: f32) -> f32 {
        match self {
            Self::Px(v) => v,
            Self::Frac(f) => room * f,
            Self::Auto => room,
        }
    }
}

fn strip_important(value: &str) -> &str {
    let trimmed = value.trim();
    css::strip_suffix_ignore_ascii_case(trimmed, "!important")
        .unwrap_or(trimmed)
        .trim()
}

/// The tile of a box's `index`th gradient layer when its `background-size`
/// entry makes it smaller than the box on a side, sets it in lengths, or
/// sizes/positions a radial/conic layer outside full-box default; `None` for
/// one the box's size (`auto`, `cover`, `100%`) without custom placement.
fn tile_of(
    layer: &PageLayer,
    size: Option<&str>,
    position: Option<&str>,
    index: usize,
    viewport: [f32; 2],
) -> Option<[TileLen; 2]> {
    if !matches!(
        layer,
        PageLayer::Linear { .. }
            | PageLayer::Angled(_)
            | PageLayer::Radial { .. }
            | PageLayer::Conic(_)
    ) {
        return None;
    }
    let clean_size = size.map(strip_important).filter(|s| !s.is_empty());
    let parsed = clean_size.and_then(|s| {
        let list = css::split_top(s, ',');
        let entry = strip_important(list.get(index % list.len().max(1))?);
        let mut words = css::words_iter(entry);
        let w = TileLen::size_in(words.next()?, viewport)?;
        let h = match words.next() {
            Some(word) => TileLen::size_in(word, viewport)?,
            None => TileLen::Auto,
        };
        Some([w, h])
    });
    let small = |l: TileLen| match l {
        TileLen::Px(_) => true,
        TileLen::Frac(f) => f < 1.0,
        TileLen::Auto => false,
    };
    if let Some([w, h]) = parsed {
        if small(w) || small(h) {
            return Some([w, h]);
        }
        // For radial and conic layers, explicit `background-size` > 100%
        // (e.g. `200% 200%`) also scales the gradient tile cleanly via `Tiled`.
        let larger = |l: TileLen| matches!(l, TileLen::Frac(f) if (f - 1.0).abs() > 1e-3);
        if matches!(layer, PageLayer::Radial { .. } | PageLayer::Conic(_))
            && (larger(w) || larger(h))
        {
            return Some([w, h]);
        }
    }
    // Non-zero `background-position` on radial/conic layers shifts the layer
    // via a full-box tile.
    if matches!(layer, PageLayer::Radial { .. } | PageLayer::Conic(_))
        && let Some(pos) = position.map(strip_important).filter(|p| !p.is_empty())
    {
        let list = css::split_top(pos, ',');
        let entry = strip_important(list.get(index % list.len().max(1)).copied().unwrap_or(""));
        if !entry.is_empty()
            && !matches!(
                entry.to_ascii_lowercase().as_str(),
                "0" | "0 0" | "0px 0px" | "0% 0%" | "left top" | "top left"
            )
        {
            return Some(parsed.unwrap_or([TileLen::Auto, TileLen::Auto]));
        }
    }
    None
}

/// Where the `index`th layer's tile lies (`background-position`: `0 0`,
/// `400px 400px`, `center left`, `right 20%`, negative/unit lengths): the top
/// left by default.
fn tile_at(position: Option<&str>, index: usize, viewport: [f32; 2]) -> [TileLen; 2] {
    let start = [TileLen::Frac(0.0), TileLen::Frac(0.0)];
    let Some(clean) = position.map(strip_important).filter(|p| !p.is_empty()) else {
        return start;
    };
    let list = css::split_top(clean, ',');
    let Some(entry) = list.get(index % list.len().max(1)) else {
        return start;
    };
    let entry = strip_important(entry);
    let words: Vec<&str> = css::words_iter(entry).collect();
    let place = |w: &str| {
        if w.eq_ignore_ascii_case("left") || w.eq_ignore_ascii_case("top") {
            Some(TileLen::Frac(0.0))
        } else if w.eq_ignore_ascii_case("center") {
            Some(TileLen::Frac(0.5))
        } else if w.eq_ignore_ascii_case("right") || w.eq_ignore_ascii_case("bottom") {
            Some(TileLen::Frac(1.0))
        } else {
            TileLen::pos_in(w, viewport)
        }
    };
    match words.as_slice() {
        [one] => match place(one) {
            Some(y) if one.eq_ignore_ascii_case("top") || one.eq_ignore_ascii_case("bottom") => {
                [TileLen::Frac(0.5), y]
            }
            Some(x) => [x, TileLen::Frac(0.5)],
            None => start,
        },
        [first, second] => match (place(first), place(second)) {
            // `top left`, `bottom center`, `center left`, `center right` swap axes.
            (Some(a), Some(b))
                if first.eq_ignore_ascii_case("top")
                    || first.eq_ignore_ascii_case("bottom")
                    || second.eq_ignore_ascii_case("left")
                    || second.eq_ignore_ascii_case("right") =>
            {
                [b, a]
            }
            (Some(a), Some(b)) => [a, b],
            _ => start,
        },
        _ => start,
    }
}

/// `background-repeat` for the `index`th layer, across and down.
fn tile_repeat(repeat: Option<&str>, index: usize) -> [bool; 2] {
    let Some(clean) = repeat.map(strip_important).filter(|r| !r.is_empty()) else {
        return [true, true];
    };
    let list = css::split_top(clean, ',');
    let Some(entry) = list.get(index % list.len().max(1)) else {
        return [true, true];
    };
    let (rx, ry) = super::plugin_slots::parse_bg_repeat(Some(strip_important(entry)));
    [rx, ry]
}

/// The most tiles one layer is drawn as; a finer pattern keeps the layer
/// stretched over the box, as before.
const MAX_TILES: usize = 64;

/// Paints `layer` inside `tile_rect` and clips its geometry to the host box
/// `host_rect` + optional rounded `corners` (with AA feathering when rounded).
fn paint_layer_clipped(
    painter: &egui::Painter,
    tile_rect: Rect,
    layer: &PageLayer,
    host_rect: Rect,
    corners: Option<egui::CornerRadius>,
) {
    let rounded = corners.filter(|c| *c != egui::CornerRadius::ZERO);
    let Some(cr) = rounded else {
        paint_layer_on(painter, tile_rect, layer);
        return;
    };
    let emit_clipped = |mesh: egui::Mesh| {
        let clipped = clip_mesh_rounded(&mesh, host_rect, cr);
        if !clipped.vertices.is_empty() {
            painter.add(clipped);
        }
    };
    match layer {
        PageLayer::Url(_) => {}
        PageLayer::Color(c) => {
            let mut m = egui::Mesh::default();
            m.add_colored_rect(tile_rect, *c);
            emit_clipped(m);
        }
        PageLayer::Linear { stops, horizontal } => {
            if stops.len() < 2 {
                return;
            }
            let mut m = egui::Mesh::default();
            let n = stops.len() - 1;
            for (i, c) in stops.iter().enumerate() {
                let t = i as f32 / n as f32;
                let (a, b) = if *horizontal {
                    let x = tile_rect.left() + tile_rect.width() * t;
                    (
                        egui::pos2(x, tile_rect.top()),
                        egui::pos2(x, tile_rect.bottom()),
                    )
                } else {
                    let y = tile_rect.top() + tile_rect.height() * t;
                    (
                        egui::pos2(tile_rect.left(), y),
                        egui::pos2(tile_rect.right(), y),
                    )
                };
                m.colored_vertex(a, *c);
                m.colored_vertex(b, *c);
                if i > 0 {
                    let k = (i as u32) * 2;
                    m.add_triangle(k - 2, k - 1, k);
                    m.add_triangle(k - 1, k, k + 1);
                }
            }
            emit_clipped(m);
        }
        PageLayer::Angled(g) => {
            if let Some(m) = super::theme_gradient::mesh(tile_rect, None, g, g.angle, g.position) {
                emit_clipped(m);
            }
        }
        PageLayer::Conic(c) => {
            if let Some(m) = conic_box_mesh(c, c.from_deg, tile_rect, None, None) {
                emit_clipped(m);
            }
        }
        PageLayer::Radial {
            center,
            stops,
            at,
            ellipse,
            size,
            extent,
            repeating,
            lengths,
        } => {
            let middle = egui::pos2(
                tile_rect.left() + tile_rect.width() * center[0],
                tile_rect.top() + tile_rect.height() * center[1],
            );
            let radii = radial_extent(tile_rect, middle, *ellipse, *size, *extent);
            if let Some(m) = radial_mesh_full(
                tile_rect,
                middle,
                radii,
                stops,
                at,
                *repeating,
                lengths.as_deref(),
                None,
            ) {
                emit_clipped(m);
            }
        }
        PageLayer::Dot {
            at,
            radius,
            color,
            tile,
        } => {
            paint_dots_rounded(
                painter,
                tile_rect,
                *at,
                *radius,
                *color,
                *tile,
                Some((host_rect, cr)),
            );
        }
    }
}

/// Paints `tile` over `rect`: its gradient once per tile, the tiles clipped to
/// the box's edges and rounded `corners`.
fn paint_tiled(ui: &egui::Ui, rect: Rect, tile: &Tile, corners: Option<egui::CornerRadius>) {
    let (w, h) = (
        tile.size[0].of(rect.width()),
        tile.size[1].of(rect.height()),
    );
    if !(w >= 1.0 && h >= 1.0 && w.is_finite() && h.is_finite()) {
        return;
    }
    let (x0, y0) = if let Some(raw) = tile.pos_raw.as_deref() {
        let off = super::plugin_slots::resolve_bg_position(
            Some(raw),
            rect.size(),
            egui::vec2(w, h),
            14.0,
            viewport(),
        );
        (rect.left() + off.x, rect.top() + off.y)
    } else {
        (
            rect.left() + tile.at[0].of(rect.width() - w),
            rect.top() + tile.at[1].of(rect.height() - h),
        )
    };
    // The tiles' starts on one axis: from the first that reaches into the
    // box to the last that starts inside it, or the one tile.
    let starts = |origin: f32, size: f32, lo: f32, hi: f32, repeat: bool| -> Vec<f32> {
        if !repeat {
            return vec![origin];
        }
        let first = origin - ((origin - lo) / size).ceil() * size;
        let n = ((hi - first) / size).ceil().max(0.0) as usize;
        (0..n.min(MAX_TILES + 1))
            .map(|i| first + size * i as f32)
            .collect()
    };
    let xs = starts(x0, w, rect.left(), rect.right(), tile.repeat[0]);
    let ys = starts(y0, h, rect.top(), rect.bottom(), tile.repeat[1]);
    let clip = rect.intersect(ui.clip_rect());
    if xs.len() * ys.len() > MAX_TILES {
        paint_layer_clipped(ui.painter(), rect, &tile.layer, rect, corners);
        return;
    }
    let painter = ui.painter().with_clip_rect(clip);
    for &y in &ys {
        for &x in &xs {
            let one = Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
            if one.intersects(clip) {
                paint_layer_clipped(&painter, one, &tile.layer, rect, corners);
            }
        }
    }
}

/// The product of the `brightness()` functions in a `backdrop-filter`
/// (`blur(.8em) brightness(.75) saturate(1.1)` is 0.75); `None` without one.
fn backdrop_brightness(filter: &str) -> Option<f32> {
    let mut found = None;
    let mut rest = filter;
    while let Some(at) = rest.find("brightness(") {
        let args = &rest[at + "brightness(".len()..];
        let end = args.find(')')?;
        let v = args[..end].trim();
        let b = match v.strip_suffix('%') {
            Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
            None => v.parse::<f32>().ok()?,
        };
        found = Some(found.unwrap_or(1.0) * b);
        rest = &args[end..];
    }
    found
}

/// What themes paint on an anchor's box beyond its fill colour: frosted
/// glass (`backdrop-filter: blur()`) over a picture the page paints
/// behind, the box's `background-image` layers (gradients and `url()`
/// images) and its `::before`/`::after` boxes (fill and image), under the
/// native content drawn after. Parsed once per overlay change; nothing
/// while Luna is off or no theme touches the anchor.
pub fn paint_host_layers(ui: &egui::Ui, key: &str, rect: Rect) {
    paint_host_layers_rounded(ui, key, rect, None);
}

/// [`paint_host_layers`] for a box whose corners are the app's own (`fallback`)
/// when the theme sets none: its gradients follow them.
pub fn paint_host_layers_rounded(
    ui: &egui::Ui,
    key: &str,
    rect: Rect,
    fallback: Option<egui::CornerRadius>,
) {
    paint_layers(ui, key, rect, fallback, false, None);
}

/// [`paint_host_layers`] with `glass` laid over the box's own colour and
/// pictures and under its borders, as TIDAL lays its bar glass (the bar's
/// `::after`, `z-index: -1`, inset 0) over a theme's look for the bar.
pub fn paint_host_layers_under_glass(ui: &egui::Ui, key: &str, rect: Rect, glass: Color32) {
    paint_layers(ui, key, rect, None, false, Some(glass));
}

/// [`paint_host_layers_rounded`] for a box whose backdrop filter was drawn
/// already, before its fill (an anchor look's): its stand-ins for the
/// filter ([`BoxLayer::Frost`], [`BoxLayer::Veil`]) are left out.
pub fn paint_layers_over_backdrop(
    ui: &egui::Ui,
    key: &str,
    rect: Rect,
    fallback: Option<egui::CornerRadius>,
) {
    underlay::claim_backdrop_of(key);
    paint_layers(ui, key, rect, fallback, true, None);
}

/// The native part reading an anchor now lays it out by the theme's
/// padding.
pub fn layout_read() {
    underlay::claim_layout();
}

/// The part drawing in `ui` draws `key` and what it holds: what themes
/// give those elements and no part paints is painted in `ui`'s layer.
pub fn part_layer(ui: &egui::Ui, key: &str) {
    underlay::part_painted(ui, key);
}

/// Marks `key`'s `text-shadow` as already painted by a native part (e.g.
/// [`super::quality_pill`]) so `underlay` does not double-paint it.
pub(super) fn claim_text_shadow(key: &str) {
    underlay::claim_text_shadow_of(key);
}

pub(super) fn paint_host_layers_split(
    ui: &egui::Ui,
    key: &str,
    rect: Rect,
    fallback: Option<egui::CornerRadius>,
    over_backdrop: bool,
    include_under: bool,
    include_borders: bool,
) {
    paint_own_layers_filtered(
        ui,
        key,
        rect,
        fallback,
        over_backdrop,
        None,
        include_under,
        include_borders,
    );
}

pub(super) fn paint_look_layers(
    ui: &egui::Ui,
    key: &str,
    rect: Rect,
    fallback: Option<egui::CornerRadius>,
    over_backdrop: bool,
) {
    paint_own_layers_filtered(ui, key, rect, fallback, over_backdrop, None, true, true);
    underlay::part_painted(ui, key);
}

fn paint_layers(
    ui: &egui::Ui,
    key: &str,
    rect: Rect,
    fallback: Option<egui::CornerRadius>,
    over_backdrop: bool,
    glass: Option<Color32>,
) {
    let include_borders = fallback.is_some();
    underlay::claim_layers_of(key);
    if include_borders && has_border_layer(key) {
        underlay::claim_border_of(key);
    }
    paint_own_layers_filtered(
        ui,
        key,
        rect,
        fallback,
        over_backdrop,
        glass,
        true,
        include_borders,
    );
    underlay::part_painted(ui, key);
}

#[allow(clippy::too_many_arguments)]
fn paint_own_layers_filtered(
    ui: &egui::Ui,
    key: &str,
    rect: Rect,
    fallback: Option<egui::CornerRadius>,
    over_backdrop: bool,
    glass: Option<Color32>,
    include_under: bool,
    include_borders: bool,
) {
    if !on() {
        return;
    }
    let painting = underlay::painting();
    let layers = with(|s| {
        let version = s.overlay.version;
        let viewport = s.frame.viewport;
        let avail = super::backdrop::available();
        if s.box_layers
            .as_ref()
            .is_none_or(|(v, at, a, _)| *v != version || *at != viewport || *a != avail)
        {
            s.box_layers = Some((version, viewport, avail, BoxLayerCache::default()));
            s.moving_layers.clear();
            s.moving_templates.clear();
        }
        let host = s.host(key)?;
        let vars = s.vars.clone();
        // Registered custom properties an animation of the box moves, when
        // its pictures read variables: those layers are made again for each
        // new value (the last kept), the others once per overlay.
        let reads = |st: &Style| {
            st.background_image
                .as_deref()
                .is_some_and(|i| i.contains("var("))
        };
        let moving = (host.style.animation.is_some()
            && (reads(&host.style)
                || host.before.as_ref().is_some_and(reads)
                || host.after.as_ref().is_some_and(reads)))
        .then(|| {
            super::theme_motion::custom_values_at(
                ui.ctx(),
                key,
                &host.style,
                &s.overlay.keyframes,
                &vars,
                host.anim_gen,
            )
        })
        .filter(|v| !v.is_empty());
        if let Some(values) = moving {
            if let Some((at, layers)) = s.moving_layers.get(key)
                && *at == values
            {
                return Some(layers.clone());
            }
            type MovedVarsCache = (
                std::sync::Weak<BTreeMap<String, String>>,
                BTreeMap<String, String>,
            );
            thread_local! {
                static MOVED_VARS: RefCell<Option<MovedVarsCache>> =
                    const { RefCell::new(None) };
            }
            let vars_ptr = Arc::as_ptr(&vars);
            let (weak, mut buf) = match MOVED_VARS.with(|cell| cell.borrow_mut().take()) {
                Some((w, m)) if w.strong_count() > 0 && std::ptr::eq(w.as_ptr(), vars_ptr) => {
                    (w, m)
                }
                _ => (Arc::downgrade(&vars), (*vars).clone()),
            };
            let mut saved: Vec<(String, Option<String>)> = Vec::with_capacity(values.len());
            for (k, v) in &values {
                let prev = buf.insert(k.clone(), v.clone());
                saved.push((k.clone(), prev));
            }
            let layers = if let Some(template) = s.moving_templates.get(key)
                && template.matches(&values)
            {
                Arc::new(template.materialize(host, &buf, viewport))
            } else if let Some(template) = MovingTemplate::build(host, &vars, &values, viewport) {
                let built = Arc::new(template.materialize(host, &buf, viewport));
                s.moving_templates.insert(key.to_string(), template);
                built
            } else {
                Arc::new(box_layers(host, &buf, viewport))
            };
            for (k, prev) in saved.into_iter().rev() {
                match prev {
                    Some(v) => {
                        buf.insert(k, v);
                    }
                    None => {
                        buf.remove(&k);
                    }
                }
            }
            MOVED_VARS.with(|cell| {
                *cell.borrow_mut() = Some((weak, buf));
            });
            s.moving_layers
                .insert(key.to_string(), (values, layers.clone()));
            return Some(layers);
        }
        resolve_box_layers(s, key, viewport, painting)
    });
    let Some(layers) = layers.filter(|l| !l.is_empty() || glass.is_some()) else {
        return;
    };
    let corners = layers.iter().find_map(|l| match l {
        BoxLayer::Corners(c) => Some(*c),
        _ => None,
    });
    let corners = corners.or(fallback);
    // A box the theme gives no corners keeps the element's own (TIDAL's
    // rounded menu under Catppuccin Mocha Blue's 1 px border): its fills
    // and border follow the part's corners, not square ones.
    let own_corners = with(|s| s.host(key).is_some_and(|h| h.style.border_radius.is_some()));
    let round = |r: egui::CornerRadius| match fallback {
        Some(native) if !own_corners && r == egui::CornerRadius::ZERO => native,
        _ => r,
    };
    // Where an animation has the wide gradients' windows now.
    fn layer_drifts(l: &BoxLayer) -> bool {
        match l {
            BoxLayer::Window { .. } => true,
            BoxLayer::Paint(PageLayer::Angled(g)) => g.size != [1.0, 1.0],
            BoxLayer::Fixed(inner) => layer_drifts(inner),
            _ => false,
        }
    }
    let drift = layers
        .iter()
        .any(layer_drifts)
        .then(|| {
            with(|s| {
                let host = s.host(key)?;
                super::theme_motion::background_position_at(
                    ui.ctx(),
                    key,
                    &host.style,
                    &s.overlay.keyframes,
                    host.anim_gen,
                )
            })
        })
        .flatten();
    // The glass goes over the colour and pictures, under the borders.
    let mut glass = glass;
    let mut lay_glass = |ui: &egui::Ui| {
        if let Some(c) = glass.take() {
            // The glass filters what lies under it, the box's colour and
            // pictures: 180 % more saturated in TIDAL, its radial glows
            // blurred.
            if let Some(filter) = nav_blur_cached() {
                let corners = corners.unwrap_or_default();
                super::backdrop::paint(ui.painter(), rect, corners, &filter);
            }
            ui.painter()
                .rect_filled(rect, corners.unwrap_or_default(), c);
        }
    };
    for layer in layers.iter() {
        let is_border = matches!(
            layer,
            BoxLayer::Border(..)
                | BoxLayer::Sides(..)
                | BoxLayer::BorderSides(..)
                | BoxLayer::BorderImage(..)
        );
        if is_border && include_under {
            lay_glass(ui);
        }
        if (is_border && !include_borders) || (!is_border && !include_under) {
            continue;
        }
        let windowed;
        let layer = match layer {
            BoxLayer::Window {
                layer,
                scale,
                start,
            } => {
                let horizontal = matches!(
                    layer,
                    PageLayer::Linear {
                        horizontal: true,
                        ..
                    }
                );
                let pos = drift.map_or(*start, |(x, y)| along_position(horizontal, x, y));
                windowed = BoxLayer::Paint(window_at(layer, *scale, pos));
                &windowed
            }
            other => other,
        };
        match layer {
            BoxLayer::Window { .. } => {}
            BoxLayer::Corners(_) => {}
            BoxLayer::Tiled(tile) => paint_tiled(ui, rect, tile, corners),
            BoxLayer::Fixed(inner) => {
                paint_fixed_box_layer(ui, rect, corners.map(&round), inner, key, drift)
            }
            BoxLayer::Paint(PageLayer::Angled(g)) => {
                let angle = with(|s| {
                    let name = g.spin.as_deref()?;
                    let host = s.host(key)?;
                    super::theme_motion::angle_at(
                        ui.ctx(),
                        key,
                        &host.style,
                        &s.overlay.keyframes,
                        name,
                        g.angle,
                        host.anim_gen,
                    )
                })
                .unwrap_or(g.angle);
                let position = drift.map_or(g.position, |(x, y)| [x, y]);
                super::theme_gradient::paint(ui.painter(), rect, corners, g, angle, position);
            }
            BoxLayer::Paint(PageLayer::Conic(c)) => {
                let from_deg = with(|s| {
                    let name = c.spin.as_deref()?;
                    let host = s.host(key)?;
                    super::theme_motion::angle_at(
                        ui.ctx(),
                        key,
                        &host.style,
                        &s.overlay.keyframes,
                        name,
                        c.from_deg,
                        host.anim_gen,
                    )
                })
                .unwrap_or(c.from_deg);
                if let Some(mesh) = conic_box_mesh(c, from_deg, rect, corners, None) {
                    ui.painter().add(mesh);
                }
            }
            BoxLayer::Paint(PageLayer::Linear { stops, horizontal }) if corners.is_some() => {
                paint_linear_rounded(
                    ui.painter(),
                    rect,
                    stops,
                    *horizontal,
                    corners.unwrap_or_default(),
                );
            }
            BoxLayer::Paint(PageLayer::Radial {
                center,
                stops,
                at,
                ellipse,
                size,
                extent,
                repeating,
                lengths,
            }) => {
                let middle = egui::pos2(
                    rect.left() + rect.width() * center[0],
                    rect.top() + rect.height() * center[1],
                );
                let radii = radial_extent(rect, middle, *ellipse, *size, *extent);
                paint_radial_full(
                    ui.painter(),
                    rect,
                    middle,
                    radii,
                    stops,
                    at,
                    *repeating,
                    lengths.as_deref(),
                    corners,
                );
            }
            BoxLayer::Paint(PageLayer::Dot {
                at,
                radius,
                color,
                tile,
            }) => {
                paint_dots_rounded(
                    ui.painter(),
                    rect,
                    *at,
                    *radius,
                    *color,
                    *tile,
                    corners
                        .filter(|c| *c != egui::CornerRadius::ZERO)
                        .map(|c| (rect, c)),
                );
            }
            BoxLayer::Frost(radius) => {
                if !over_backdrop {
                    frost(ui, rect, *radius, corners);
                }
            }
            BoxLayer::Veil(c, r) => {
                if !over_backdrop {
                    ui.painter().rect_filled(rect, round(*r), *c);
                }
            }
            BoxLayer::Backdrop(b) => {
                if !over_backdrop {
                    let r = corners.map_or(egui::CornerRadius::ZERO, round);
                    super::backdrop::paint(ui.painter(), rect, r, b);
                }
            }
            BoxLayer::Fill(c, r) => {
                ui.painter().rect_filled(rect, round(*r), *c);
            }
            BoxLayer::Paint(l) => paint_layer(ui, rect, l),
            BoxLayer::Image(style) => super::plugin_slots::paint_style_image_rounded(
                ui,
                rect,
                style,
                corners.map_or(egui::CornerRadius::ZERO, round),
            ),
            BoxLayer::Sides(sides, color) => anchor_look::paint_sides_styled(
                ui.painter(),
                rect,
                corners.map_or(egui::CornerRadius::ZERO, round),
                &anchor_look::BorderSides::solid(*sides, *color),
            ),
            BoxLayer::BorderSides(bs, radius) => {
                anchor_look::paint_sides_styled(ui.painter(), rect, round(*radius), bs);
            }
            BoxLayer::BorderImage(sides, grad) => {
                anchor_look::paint_border_image(ui.painter(), rect, *sides, grad);
            }
            BoxLayer::Border(width, color, radius) => {
                ui.painter().rect_stroke(
                    rect,
                    round(*radius),
                    egui::Stroke::new(*width, *color),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
    lay_glass(ui);
}

enum ImageLayerSlot {
    Static(BoxLayer),
    Dynamic {
        raw: String,
        sz: Option<String>,
        ps: Option<String>,
        rp: Option<String>,
    },
}

/// Pre-split representation of a box whose `background-image` reads animated
/// `@property` variables: static layers (radial/linear gradients, backdrop,
/// borders, pseudos) are parsed once per overlay version while only the
/// individual image layers that reference an animated variable re-parse on
/// animation ticks.
struct MovingTemplate {
    var_names: Vec<String>,
    prefix: Vec<BoxLayer>,
    images: Vec<ImageLayerSlot>,
    suffix: Vec<BoxLayer>,
    radius: egui::CornerRadius,
}

impl MovingTemplate {
    fn matches(&self, values: &[(String, String)]) -> bool {
        self.var_names.len() == values.len()
            && self.var_names.iter().zip(values).all(|(a, (b, _))| a == b)
    }

    fn build(
        h: &HostOverride,
        vars: &BTreeMap<String, String>,
        values: &[(String, String)],
        viewport: [f32; 2],
    ) -> Option<Self> {
        if h.hidden() {
            return None;
        }
        let image = h.style.background_image.as_deref()?;
        let var_names: Vec<String> = values.iter().map(|(k, _)| k.clone()).collect();
        let mentions_moved = |text: &str| var_names.iter().any(|name| text.contains(name.as_str()));
        // If any static custom property itself expands to a moved variable, or
        // any non-background-image property / pseudo references one, fall back
        // to full `box_layers`.
        if vars.values().any(|v| mentions_moved(v)) {
            return None;
        }
        let style_other_mentions = |s: &Style| {
            [
                s.background_color.as_deref(),
                s.backdrop_filter.as_deref(),
                s.border.as_deref(),
                s.border_color.as_deref(),
                s.border_width.as_deref(),
                s.border_image.as_deref(),
                s.border_radius.as_deref(),
                s.background_size.as_deref(),
                s.background_position.as_deref(),
                s.background_repeat.as_deref(),
                s.opacity.as_deref(),
                s.filter.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(mentions_moved)
        };
        if h.style.background_blend_mode.is_some()
            || h.style.background_attachment.is_some()
            || style_other_mentions(&h.style)
            || h.before.as_ref().is_some_and(|p| {
                p.background_image.as_deref().is_some_and(mentions_moved) || style_other_mentions(p)
            })
            || h.after.as_ref().is_some_and(|p| {
                p.background_image.as_deref().is_some_and(mentions_moved) || style_other_mentions(p)
            })
        {
            return None;
        }
        // Only split when `background-image` itself contains top-level layers
        // (and not a single outer `var()` that expands into a comma list).
        let raw_layers = css::split_top(image, ',');
        if raw_layers.len() < 2 {
            return None;
        }
        // Build `prefix` and `suffix` by running `box_layers` on a clone without
        // `background_image`? Even simpler and exact: compute prefix (backdrop/
        // frost/veil), split image layers, then compute suffix (pseudos + borders).
        let mut h_no_img = h.clone();
        h_no_img.style.background_image = None;
        let radius = super::theme_layout::radii(h.style.border_radius.as_deref(), vars, viewport);
        let mut prefix = Vec::new();
        let pseudo: Vec<&Style> = [h.before.as_ref(), h.after.as_ref()]
            .into_iter()
            .flatten()
            .filter(|p| !p.hidden())
            .filter(|p| !underlay::placed(p) && (!underlay::painting() || p.has_content()))
            .collect();
        let fill_alpha = underlay::quiet(|| {
            style_color(&h.style, |s| s.background_color.as_ref(), vars).map(|c| c.a())
        });
        let see_through = fill_alpha.is_none_or(|a| a == 0);
        let translucent = fill_alpha.is_none_or(|a| a < 255);
        let drawn = translucent.then(|| backdrop_of(h, vars)).flatten();
        if let Some(backdrop) = drawn.as_ref() {
            prefix.push(BoxLayer::Backdrop(Arc::new(backdrop.clone())));
        } else if !super::backdrop::available()
            && translucent
            && let Some(r) = std::iter::once(&h.style)
                .chain(pseudo.iter().copied())
                .find_map(|s| {
                    let f = resolve_vars_cow(s.backdrop_filter.as_deref()?, vars);
                    super::plugin_slots::blur_points(&f, viewport)
                })
        {
            prefix.push(BoxLayer::Frost(r));
        }
        if drawn.is_none()
            && see_through
            && let Some(tint) = backdrop_veil(h, vars)
        {
            prefix.push(BoxLayer::Veil(tint, radius));
        }
        let size_resolved = h
            .style
            .background_size
            .as_deref()
            .map(|v| resolve_vars_cow(v, vars));
        let pos_resolved = h
            .style
            .background_position
            .as_deref()
            .map(|v| resolve_vars_cow(v, vars));
        let rep_resolved = h
            .style
            .background_repeat
            .as_deref()
            .map(|v| resolve_vars_cow(v, vars));
        let split_list = |opt: Option<&str>| -> Vec<String> {
            let Some(raw) = opt.map(strip_important).filter(|s| !s.is_empty()) else {
                return Vec::new();
            };
            css::split_top(raw, ',')
                .into_iter()
                .map(|e| strip_important(e).to_string())
                .collect()
        };
        let sizes = split_list(size_resolved.as_deref());
        let positions = split_list(pos_resolved.as_deref());
        let repeats = split_list(rep_resolved.as_deref());
        let cyclic = |list: &[String], i: usize| -> Option<String> {
            (!list.is_empty())
                .then(|| list[i % list.len()].clone())
                .filter(|s| !s.is_empty())
        };
        let mut images = Vec::with_capacity(raw_layers.len());
        let mut any_static = false;
        let mut any_dynamic = false;
        for (index, raw_layer) in raw_layers.iter().enumerate().rev() {
            let raw_layer = strip_important(raw_layer);
            if raw_layer.is_empty() || raw_layer.eq_ignore_ascii_case("none") {
                continue;
            }
            let sz = cyclic(&sizes, index);
            let ps = cyclic(&positions, index);
            let rp = cyclic(&repeats, index);
            if mentions_moved(raw_layer) {
                any_dynamic = true;
                images.push(ImageLayerSlot::Dynamic {
                    raw: raw_layer.to_string(),
                    sz,
                    ps,
                    rp,
                });
            } else {
                let resolved =
                    css::resolve_vars(&super::theme_gradient::keep_spin(raw_layer, vars), vars);
                let mut parsed = Vec::new();
                push_image_layer(
                    &h.style,
                    strip_important(&resolved),
                    sz.as_deref(),
                    ps.as_deref(),
                    rp.as_deref(),
                    viewport,
                    &mut parsed,
                );
                for layer in parsed {
                    any_static = true;
                    images.push(ImageLayerSlot::Static(layer));
                }
            }
        }
        if !any_static || !any_dynamic {
            return None;
        }
        let mut full_no_img = box_layers(&h_no_img, vars, viewport);
        // Strip the prefix already captured above and any trailing Corners
        // marker (re-emitted dynamically in `materialize`).
        if full_no_img.len() >= prefix.len() {
            full_no_img.drain(..prefix.len());
        }
        full_no_img.retain(|l| !matches!(l, BoxLayer::Corners(_)));
        Some(Self {
            var_names,
            prefix,
            images,
            suffix: full_no_img,
            radius,
        })
    }

    fn materialize(
        &self,
        h: &HostOverride,
        vars: &BTreeMap<String, String>,
        viewport: [f32; 2],
    ) -> Vec<BoxLayer> {
        let mut out =
            Vec::with_capacity(self.prefix.len() + self.images.len() + self.suffix.len() + 1);
        out.extend(self.prefix.iter().cloned());
        for slot in &self.images {
            match slot {
                ImageLayerSlot::Static(layer) => out.push(layer.clone()),
                ImageLayerSlot::Dynamic { raw, sz, ps, rp } => {
                    let resolved =
                        css::resolve_vars(&super::theme_gradient::keep_spin(raw, vars), vars);
                    push_image_layer(
                        &h.style,
                        strip_important(&resolved),
                        sz.as_deref(),
                        ps.as_deref(),
                        rp.as_deref(),
                        viewport,
                        &mut out,
                    );
                }
            }
        }
        out.extend(self.suffix.iter().cloned());
        if self.radius != egui::CornerRadius::ZERO && out.iter().any(layer_needs_corners) {
            out.push(BoxLayer::Corners(self.radius));
        }
        out
    }
}

fn layer_needs_corners(l: &BoxLayer) -> bool {
    match l {
        BoxLayer::Fixed(inner) => layer_needs_corners(inner),
        BoxLayer::Paint(
            PageLayer::Linear { .. }
            | PageLayer::Angled(_)
            | PageLayer::Radial { .. }
            | PageLayer::Conic(_)
            | PageLayer::Dot { .. },
        )
        | BoxLayer::Window { .. }
        | BoxLayer::Backdrop(_)
        | BoxLayer::Tiled(_)
        | BoxLayer::Frost(_)
        | BoxLayer::Image(_) => true,
        _ => false,
    }
}

/// Paints a `background-attachment: fixed` layer anchored to the viewport rect
/// and clipped to the host box `rect` (and its rounded `corners`).
fn paint_fixed_box_layer(
    ui: &egui::Ui,
    rect: Rect,
    corners: Option<egui::CornerRadius>,
    inner: &BoxLayer,
    key: &str,
    drift: Option<(f32, f32)>,
) {
    let vp_rect = ui.ctx().content_rect();
    if !vp_rect.is_positive() {
        return;
    }
    let clip = rect.intersect(ui.clip_rect());
    if !clip.is_positive() {
        return;
    }
    let painter = ui.painter().with_clip_rect(clip);
    match inner {
        BoxLayer::Fixed(nested) => paint_fixed_box_layer(ui, rect, corners, nested, key, drift),
        BoxLayer::Window {
            layer,
            scale,
            start,
        } => {
            let horizontal = matches!(
                layer,
                PageLayer::Linear {
                    horizontal: true,
                    ..
                }
            );
            let pos = drift.map_or(*start, |(x, y)| along_position(horizontal, x, y));
            let windowed = window_at(layer, *scale, pos);
            paint_layer_clipped(&painter, vp_rect, &windowed, rect, corners);
        }
        BoxLayer::Paint(PageLayer::Angled(g)) => {
            let angle = with(|s| {
                let name = g.spin.as_deref()?;
                let host = s.host(key)?;
                super::theme_motion::angle_at(
                    ui.ctx(),
                    key,
                    &host.style,
                    &s.overlay.keyframes,
                    name,
                    g.angle,
                    host.anim_gen,
                )
            })
            .unwrap_or(g.angle);
            let position = drift.map_or(g.position, |(x, y)| [x, y]);
            if let Some(m) = super::theme_gradient::mesh(vp_rect, None, g, angle, position) {
                let final_mesh = match corners.filter(|c| *c != egui::CornerRadius::ZERO) {
                    Some(cr) => clip_mesh_rounded(&m, rect, cr),
                    None => m,
                };
                if !final_mesh.vertices.is_empty() {
                    painter.add(final_mesh);
                }
            }
        }
        BoxLayer::Paint(PageLayer::Conic(c)) => {
            let from_deg = with(|s| {
                let name = c.spin.as_deref()?;
                let host = s.host(key)?;
                super::theme_motion::angle_at(
                    ui.ctx(),
                    key,
                    &host.style,
                    &s.overlay.keyframes,
                    name,
                    c.from_deg,
                    host.anim_gen,
                )
            })
            .unwrap_or(c.from_deg);
            if let Some(m) = conic_box_mesh(c, from_deg, vp_rect, None, None) {
                let final_mesh = match corners.filter(|c| *c != egui::CornerRadius::ZERO) {
                    Some(cr) => clip_mesh_rounded(&m, rect, cr),
                    None => m,
                };
                if !final_mesh.vertices.is_empty() {
                    painter.add(final_mesh);
                }
            }
        }
        BoxLayer::Paint(layer) => paint_layer_clipped(&painter, vp_rect, layer, rect, corners),
        BoxLayer::Tiled(tile) => {
            let (w, h) = (
                tile.size[0].of(vp_rect.width()),
                tile.size[1].of(vp_rect.height()),
            );
            if !(w >= 1.0 && h >= 1.0 && w.is_finite() && h.is_finite()) {
                return;
            }
            let (x0, y0) = if let Some(raw) = tile.pos_raw.as_deref() {
                let off = super::plugin_slots::resolve_bg_position(
                    Some(raw),
                    vp_rect.size(),
                    egui::vec2(w, h),
                    14.0,
                    viewport(),
                );
                (vp_rect.left() + off.x, vp_rect.top() + off.y)
            } else {
                (
                    vp_rect.left() + tile.at[0].of(vp_rect.width() - w),
                    vp_rect.top() + tile.at[1].of(vp_rect.height() - h),
                )
            };
            let starts = |origin: f32, size: f32, lo: f32, hi: f32, repeat: bool| -> Vec<f32> {
                if !repeat {
                    return vec![origin];
                }
                let first = origin - ((origin - lo) / size).ceil() * size;
                let n = ((hi - first) / size).ceil().max(0.0) as usize;
                (0..n.min(MAX_TILES + 1))
                    .map(|i| first + size * i as f32)
                    .collect()
            };
            let xs = starts(x0, w, clip.left(), clip.right(), tile.repeat[0]);
            let ys = starts(y0, h, clip.top(), clip.bottom(), tile.repeat[1]);
            if xs.len() * ys.len() > MAX_TILES {
                paint_layer_clipped(&painter, vp_rect, &tile.layer, rect, corners);
                return;
            }
            for &y in &ys {
                for &x in &xs {
                    let one = Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
                    if one.intersects(clip) {
                        paint_layer_clipped(&painter, one, &tile.layer, rect, corners);
                    }
                }
            }
        }
        BoxLayer::Image(style) => {
            let mut child = egui::Ui::new(
                ui.ctx().clone(),
                ui.id().with("fixed-bg").with(key),
                egui::UiBuilder::new()
                    .layer_id(ui.layer_id())
                    .max_rect(vp_rect),
            );
            child.set_clip_rect(clip);
            super::plugin_slots::paint_style_image_rounded(
                &child,
                vp_rect,
                style,
                egui::CornerRadius::ZERO,
            );
        }
        _ => {}
    }
}

/// Parses one resolved `background-image` layer entry into `out`.
fn push_image_layer(
    style: &Style,
    layer: &str,
    sz: Option<&str>,
    ps: Option<&str>,
    rp: Option<&str>,
    viewport: [f32; 2],
    out: &mut Vec<BoxLayer>,
) {
    if layer.is_empty() || layer.eq_ignore_ascii_case("none") {
        return;
    }
    if contains_ascii_icase(layer, "url(") {
        let mut one = style.clone();
        one.background_image = Some(layer.to_string());
        one.background_size = sz.map(str::to_string);
        one.background_position = ps.map(str::to_string);
        one.background_repeat = rp.map(str::to_string);
        out.push(BoxLayer::Image(Box::new(one)));
    } else if let Some(l) = page_layer(layer)
        && l != PageLayer::Color(Color32::TRANSPARENT)
    {
        if let Some(size) = tile_of(&l, sz, ps, 0, viewport) {
            out.push(BoxLayer::Tiled(Box::new(Tile {
                layer: l,
                size,
                at: tile_at(ps, 0, viewport),
                pos_raw: ps.map(str::to_string),
                repeat: tile_repeat(rp, 0),
            })));
            return;
        }
        let l = sized(l, 0, sz, ps);
        match gradient_scale(&l, sz) {
            Some(scale) => {
                let horizontal = matches!(
                    l,
                    PageLayer::Linear {
                        horizontal: true,
                        ..
                    }
                );
                let start = ps
                    .and_then(super::theme_motion::parse_position)
                    .map_or(0.0, |(x, y)| along_position(horizontal, x, y));
                out.push(BoxLayer::Window {
                    layer: l,
                    scale,
                    start,
                });
            }
            None => out.push(BoxLayer::Paint(l)),
        }
    }
}

/// The layers of [`paint_host_layers`] for one anchor.
/// Runs inside the bridge's state: nothing here may reach it again.
pub fn box_layers(
    h: &HostOverride,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Vec<BoxLayer> {
    let mut out = Vec::new();
    if h.hidden() {
        return out;
    }
    // Always skip `underlay::placed(p)` pseudo-elements (even when
    // `!underlay::painting()`) so positioned `::before`/`::after` boxes are
    // never stretched full-rect by native parts.
    let pseudo: Vec<&Style> = [h.before.as_ref(), h.after.as_ref()]
        .into_iter()
        .flatten()
        .filter(|p| !p.hidden())
        .filter(|p| !underlay::placed(p) && (!underlay::painting() || p.has_content()))
        .collect();
    // A box with no fill or a translucent fill (`alpha < 255`) whose backdrop
    // filter is drawn ([`super::backdrop`]) paints the filtered backdrop first
    // before its own fill and gradient layers.
    let fill_alpha = underlay::quiet(|| {
        style_color(&h.style, |s| s.background_color.as_ref(), vars).map(|c| c.a())
    });
    let see_through = fill_alpha.is_none_or(|a| a == 0);
    let translucent = fill_alpha.is_none_or(|a| a < 255);
    let drawn = translucent.then(|| backdrop_of(h, vars)).flatten();
    if let Some(backdrop) = drawn.as_ref() {
        out.push(BoxLayer::Backdrop(Arc::new(backdrop.clone())));
    } else if !super::backdrop::available()
        && translucent
        && let Some(r) = std::iter::once(&h.style)
            .chain(pseudo.iter().copied())
            .find_map(|s| {
                let f = resolve_vars_cow(s.backdrop_filter.as_deref()?, vars);
                super::plugin_slots::blur_points(&f, viewport)
            })
    {
        out.push(BoxLayer::Frost(r));
    }
    // One to four corners (`0 20px 20px 0`, a sidebar card's).
    let radius = super::theme_layout::radii(h.style.border_radius.as_deref(), vars, viewport);
    // `backdrop-filter: brightness()` changes what shows through the box
    // before its own background is laid on: with a fill of its own the veil
    // is folded into that fill ([`own_fill`]), else it is laid over here.
    if drawn.is_none()
        && see_through
        && let Some(tint) = backdrop_veil(h, vars)
    {
        out.push(BoxLayer::Veil(tint, radius));
    }
    image_layers(&h.style, vars, viewport, &mut out);
    let host_clips = h.style.overflow.as_deref().is_some_and(|o| {
        let o = strip_important(o);
        o.eq_ignore_ascii_case("hidden") || o.eq_ignore_ascii_case("clip")
    });
    for p in pseudo.iter().copied() {
        let opacity = p.opacity.as_deref().and_then(css::opacity).unwrap_or(1.0);
        let (filter, filter_alpha) = p
            .filter
            .as_deref()
            .map(|raw| {
                let resolved = resolve_vars_cow(raw, vars);
                (
                    crate::css_filter::ColorFilter::parse(&resolved),
                    underlay::filter_opacity(&resolved),
                )
            })
            .unwrap_or((None, 1.0));
        let alpha = opacity * filter_alpha;
        let start = out.len();
        if let Some(c) = p
            .background_color
            .as_deref()
            .and_then(|v| css::color(&resolve_vars_cow(v, vars)))
            .filter(|c| c.a() > 0)
        {
            let p_radius = match p.border_radius.as_deref() {
                Some(v) => {
                    let clean = strip_important(v);
                    if clean.eq_ignore_ascii_case("inherit") {
                        radius
                    } else {
                        super::theme_layout::radii(Some(v), vars, viewport)
                    }
                }
                None if host_clips => radius,
                None => egui::CornerRadius::ZERO,
            };
            out.push(BoxLayer::Fill(c, p_radius));
        }
        // A see-through box shows none of its pictures either.
        if alpha > 0.0 {
            image_layers(p, vars, viewport, &mut out);
        }
        if filter.is_some() || (alpha - 1.0).abs() > 1e-4 {
            for layer in &mut out[start..] {
                filter_box_layer(layer, filter.as_ref(), alpha);
            }
        }
    }
    // Borders go over the fills (including `border-image` and 4-side styles).
    for s in std::iter::once(&h.style).chain(pseudo.iter().copied()) {
        let em = s
            .font_size
            .as_deref()
            .and_then(|v| css::length(&resolve_vars_cow(v, vars), 14.0, 14.0, viewport))
            .filter(|n| *n > 0.0)
            .unwrap_or(14.0);
        if let Some(raw_img) = s.border_image.as_deref() {
            let resolved_img = css::resolve_vars(raw_img, vars);
            if let Some(grad) = super::theme_gradient::parse_any_cached(&resolved_img)
                && let Some(widths) = anchor_look::border_widths_for_image(s, vars, viewport, em)
            {
                out.push(BoxLayer::BorderImage(widths, grad));
                continue;
            }
        }
        let Some(bs) = anchor_look::parse_border_sides(s, vars, viewport, em) else {
            continue;
        };
        let r = s.border_radius.as_deref().map_or(radius, |v| {
            // `border-radius: inherit` on a `::before` (Snusehunden's).
            if strip_important(v).eq_ignore_ascii_case("inherit") {
                radius
            } else {
                super::theme_layout::radii(Some(v), vars, viewport)
            }
        });
        if let Some((width, color)) = bs.uniform_solid() {
            out.push(BoxLayer::Border(width, color, r));
        } else if let Some((sides, color)) = bs.uniform_color_solid() {
            out.push(BoxLayer::Sides(sides, color));
        } else {
            out.push(BoxLayer::BorderSides(Box::new(bs), r));
        }
    }
    if radius != egui::CornerRadius::ZERO && out.iter().any(layer_needs_corners) {
        out.push(BoxLayer::Corners(radius));
    }
    out
}

fn page_layer_is_translucent(layer: &PageLayer) -> bool {
    match layer {
        PageLayer::Color(c) => c.a() > 0 && c.a() < 255,
        PageLayer::Linear { stops, .. } | PageLayer::Radial { stops, .. } => {
            stops.iter().any(|c| c.a() < 255)
        }
        PageLayer::Angled(g) => g.stops.iter().any(|(_, c)| c.a() < 255),
        PageLayer::Conic(c) => c.stops.iter().any(|(_, col)| col.a() < 255),
        PageLayer::Dot { color, .. } => color.a() > 0,
        PageLayer::Url(_) => false,
    }
}

fn box_layer_is_translucent(layer: &BoxLayer) -> bool {
    match layer {
        BoxLayer::Fixed(inner) => box_layer_is_translucent(inner),
        BoxLayer::Paint(p) => page_layer_is_translucent(p),
        BoxLayer::Tiled(t) => page_layer_is_translucent(&t.layer),
        BoxLayer::Window { layer, .. } => page_layer_is_translucent(layer),
        BoxLayer::Fill(c, _) => c.a() > 0 && c.a() < 255,
        _ => false,
    }
}

/// Paints translucent fills (`0 < alpha < 255`), translucent gradient layers,
/// and non-hidden `::before`/`::after` layers of `key` over `rect` (used by
/// `now_playing::backdrop_layers` so translucent washes and pseudo-element
/// overlays paint above the blurred cover art while opaque theme backgrounds
/// stay suppressed beneath it).
pub(super) fn paint_translucent_and_pseudo_layers(
    ui: &egui::Ui,
    key: &str,
    rect: Rect,
    corners: egui::CornerRadius,
) {
    if !on() || !rect.is_positive() {
        return;
    }
    let collected = underlay::quiet(|| {
        with(|s| {
            let h = s.host(key)?;
            if h.hidden() {
                return None;
            }
            let vars = &s.vars;
            let vp = s.frame.viewport;
            let translucent_fill = style_color(&h.style, |st| st.background_color.as_ref(), vars)
                .filter(|c| c.a() > 0 && c.a() < 255);
            let mut bg_layers = Vec::new();
            image_layers(&h.style, vars, vp, &mut bg_layers);
            bg_layers.retain(box_layer_is_translucent);

            let radius = super::theme_layout::radii(h.style.border_radius.as_deref(), vars, vp);
            let mut pseudo_layers = Vec::new();
            for p in [h.before.as_ref(), h.after.as_ref()]
                .into_iter()
                .flatten()
                .filter(|p| !p.hidden() && !underlay::placed(p))
            {
                let opacity = p.opacity.as_deref().and_then(css::opacity).unwrap_or(1.0);
                let (filter, filter_alpha) = p
                    .filter
                    .as_deref()
                    .map(|raw| {
                        let resolved = resolve_vars_cow(raw, vars);
                        (
                            crate::css_filter::ColorFilter::parse(&resolved),
                            underlay::filter_opacity(&resolved),
                        )
                    })
                    .unwrap_or((None, 1.0));
                let alpha = opacity * filter_alpha;
                if alpha <= 0.0 {
                    continue;
                }
                let start = pseudo_layers.len();
                if let Some(c) = p
                    .background_color
                    .as_deref()
                    .and_then(|v| css::color(&resolve_vars_cow(v, vars)))
                    .filter(|c| c.a() > 0)
                {
                    let p_radius = p.border_radius.as_deref().map_or(corners, |v| {
                        if strip_important(v).eq_ignore_ascii_case("inherit") {
                            if radius != egui::CornerRadius::ZERO {
                                radius
                            } else {
                                corners
                            }
                        } else {
                            super::theme_layout::radii(Some(v), vars, vp)
                        }
                    });
                    pseudo_layers.push(BoxLayer::Fill(c, p_radius));
                }
                image_layers(p, vars, vp, &mut pseudo_layers);
                if filter.is_some() || (alpha - 1.0).abs() > 1e-4 {
                    for layer in &mut pseudo_layers[start..] {
                        filter_box_layer(layer, filter.as_ref(), alpha);
                    }
                }
            }
            if translucent_fill.is_none() && bg_layers.is_empty() && pseudo_layers.is_empty() {
                return None;
            }
            Some((translucent_fill, bg_layers, pseudo_layers))
        })
    });
    let Some((translucent_fill, bg_layers, pseudo_layers)) = collected else {
        return;
    };
    let cr_opt = (corners != egui::CornerRadius::ZERO).then_some(corners);
    if let Some(c) = translucent_fill {
        ui.painter().rect_filled(rect, corners, c);
    }
    for layer in bg_layers.iter().chain(pseudo_layers.iter()) {
        match layer {
            BoxLayer::Fill(c, r) => {
                let r = if *r == egui::CornerRadius::ZERO {
                    corners
                } else {
                    *r
                };
                ui.painter().rect_filled(rect, r, *c);
            }
            BoxLayer::Tiled(tile) => paint_tiled(ui, rect, tile, cr_opt),
            BoxLayer::Fixed(inner) => paint_fixed_box_layer(ui, rect, cr_opt, inner, key, None),
            BoxLayer::Window {
                layer,
                scale,
                start,
            } => {
                let windowed = window_at(layer, *scale, *start);
                paint_layer_clipped(ui.painter(), rect, &windowed, rect, cr_opt);
            }
            BoxLayer::Paint(p) => paint_layer_clipped(ui.painter(), rect, p, rect, cr_opt),
            BoxLayer::Image(style) => {
                super::plugin_slots::paint_style_image_rounded(ui, rect, style, corners);
            }
            _ => {}
        }
    }
}

fn apply_color_filter(
    c: Color32,
    filter: Option<&crate::css_filter::ColorFilter>,
    opacity: f32,
) -> Color32 {
    if c.a() == 0 {
        return c;
    }
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let [r, g, b] = match filter {
        Some(f) => f.apply_color([r, g, b]),
        None => [r, g, b],
    };
    let a = (f32::from(a) * opacity).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn filter_page_layer(
    layer: &mut PageLayer,
    filter: Option<&crate::css_filter::ColorFilter>,
    opacity: f32,
) {
    match layer {
        PageLayer::Color(c) => *c = apply_color_filter(*c, filter, opacity),
        PageLayer::Linear { stops, .. } | PageLayer::Radial { stops, .. } => {
            for c in stops {
                *c = apply_color_filter(*c, filter, opacity);
            }
        }
        PageLayer::Angled(g) => {
            for (_, c) in &mut g.stops {
                *c = apply_color_filter(*c, filter, opacity);
            }
            if let Some(lengths) = &mut g.lengths {
                for (_, c) in lengths {
                    *c = apply_color_filter(*c, filter, opacity);
                }
            }
        }
        PageLayer::Conic(c) => {
            for (_, col) in &mut c.stops {
                *col = apply_color_filter(*col, filter, opacity);
            }
        }
        PageLayer::Dot { color, .. } => *color = apply_color_filter(*color, filter, opacity),
        PageLayer::Url(_) => {}
    }
}

fn filter_box_layer(
    layer: &mut BoxLayer,
    filter: Option<&crate::css_filter::ColorFilter>,
    opacity: f32,
) {
    match layer {
        BoxLayer::Fill(c, _) => *c = apply_color_filter(*c, filter, opacity),
        BoxLayer::Paint(p) => filter_page_layer(p, filter, opacity),
        BoxLayer::Tiled(t) => filter_page_layer(&mut t.layer, filter, opacity),
        BoxLayer::Window { layer, .. } => filter_page_layer(layer, filter, opacity),
        BoxLayer::Fixed(inner) => filter_box_layer(inner, filter, opacity),
        _ => {}
    }
}

/// A style's `background-image` layers, bottom first, with CSS variables
/// resolved on `background-size`, `background-position`, `background-repeat`,
/// `background-blend-mode`, and `background-attachment`, and comma-separated
/// lists split cyclically per layer (`i % len`).
fn image_layers(
    style: &Style,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
    out: &mut Vec<BoxLayer>,
) {
    let Some(image) = style.background_image.as_deref() else {
        return;
    };
    let value = css::resolve_vars(&super::theme_gradient::keep_spin(image, vars), vars);
    let size_resolved = style
        .background_size
        .as_deref()
        .map(|v| resolve_vars_cow(v, vars));
    let pos_resolved = style
        .background_position
        .as_deref()
        .map(|v| resolve_vars_cow(v, vars));
    let rep_resolved = style
        .background_repeat
        .as_deref()
        .map(|v| resolve_vars_cow(v, vars));
    let blend_resolved = style
        .background_blend_mode
        .as_deref()
        .map(|v| resolve_vars_cow(v, vars));
    let attach_resolved = style
        .background_attachment
        .as_deref()
        .map(|v| resolve_vars_cow(v, vars));
    let split_list = |opt: Option<&str>| -> Vec<String> {
        let Some(raw) = opt.map(strip_important).filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        css::split_top(raw, ',')
            .into_iter()
            .map(|e| strip_important(e).to_string())
            .collect()
    };
    let sizes = split_list(size_resolved.as_deref());
    let positions = split_list(pos_resolved.as_deref());
    let repeats = split_list(rep_resolved.as_deref());
    let blends = blend_resolved
        .as_deref()
        .map(css_blend::parse_blend_modes)
        .unwrap_or_default();
    let attachments = split_list(attach_resolved.as_deref());
    fn cyclic(list: &[String], i: usize) -> Option<&str> {
        (!list.is_empty())
            .then(|| list[i % list.len()].as_str())
            .filter(|s| !s.is_empty())
    }
    let mut running_backdrop = underlay::quiet(|| {
        style_color(style, |s| s.background_color.as_ref(), vars).unwrap_or(Color32::TRANSPARENT)
    });
    for (index, layer) in css::split_top(&value, ',').iter().enumerate().rev() {
        let layer = strip_important(layer);
        if layer.is_empty() || layer.eq_ignore_ascii_case("none") {
            continue;
        }
        let sz = cyclic(&sizes, index);
        let ps = cyclic(&positions, index);
        let rp = cyclic(&repeats, index);
        let bm = cyclic(&blends, index);
        let is_fixed = cyclic(&attachments, index).is_some_and(|a| a.eq_ignore_ascii_case("fixed"));
        let push_wrapped = |out: &mut Vec<BoxLayer>, item: BoxLayer| {
            if is_fixed {
                out.push(BoxLayer::Fixed(Box::new(item)));
            } else {
                out.push(item);
            }
        };
        if contains_ascii_icase(layer, "url(") {
            let mut one = style.clone();
            one.background_image = Some(layer.to_string());
            one.background_size = sz.map(str::to_string);
            one.background_position = ps.map(str::to_string);
            one.background_repeat = rp.map(str::to_string);
            push_wrapped(out, BoxLayer::Image(Box::new(one)));
        } else if let Some(mut l) = page_layer(layer)
            && l != PageLayer::Color(Color32::TRANSPARENT)
        {
            if let Some(mode) = bm
                && !css_blend::is_normal(mode)
                && running_backdrop.a() > 0
            {
                css_blend::blend_page_layer(&mut l, mode, running_backdrop);
            }
            if let Some(rep) = css_blend::layer_representative_color(&l) {
                running_backdrop =
                    css_blend::composite_over(bm.unwrap_or("normal"), rep, running_backdrop);
            }
            if let Some(size) = tile_of(&l, sz, ps, 0, viewport) {
                push_wrapped(
                    out,
                    BoxLayer::Tiled(Box::new(Tile {
                        layer: l,
                        size,
                        at: tile_at(ps, 0, viewport),
                        pos_raw: ps.map(str::to_string),
                        repeat: tile_repeat(rp, 0),
                    })),
                );
                continue;
            }
            let l = sized(l, 0, sz, ps);
            match gradient_scale(&l, sz) {
                Some(scale) => {
                    let horizontal = matches!(
                        l,
                        PageLayer::Linear {
                            horizontal: true,
                            ..
                        }
                    );
                    let start = ps
                        .and_then(super::theme_motion::parse_position)
                        .map_or(0.0, |(x, y)| along_position(horizontal, x, y));
                    push_wrapped(
                        out,
                        BoxLayer::Window {
                            layer: l,
                            scale,
                            start,
                        },
                    );
                }
                None => push_wrapped(out, BoxLayer::Paint(l)),
            }
        }
    }
}

/// A gradient at an angle takes its per-layer `background-size` and
/// `background-position`; a dot takes its tile entry; radial, conic, and linear
/// layers take their per-layer entries cleanly too.
fn sized(layer: PageLayer, index: usize, size: Option<&str>, position: Option<&str>) -> PageLayer {
    let entry_of = |prop: Option<&str>| -> Option<String> {
        let raw = strip_important(prop?);
        if raw.is_empty() {
            return None;
        }
        let list = css::split_top(raw, ',');
        let e = strip_important(list.get(index % list.len().max(1))?);
        (!e.is_empty()).then(|| e.to_string())
    };
    let sz = entry_of(size);
    let ps = entry_of(position);
    match layer {
        // Its own of the box's comma-separated sizes.
        PageLayer::Dot {
            at, radius, color, ..
        } => PageLayer::Dot {
            at,
            radius,
            color,
            tile: tile_size(sz.as_deref(), 0),
        },
        PageLayer::Angled(mut g) => {
            g.size = super::theme_gradient::size_of(sz.as_deref());
            g.position = ps
                .as_deref()
                .and_then(super::theme_motion::parse_position)
                .map_or([0.0, 0.0], |(x, y)| [x, y]);
            PageLayer::Angled(g)
        }
        PageLayer::Radial {
            mut center,
            stops,
            at,
            ellipse,
            size: rsize,
            mut extent,
            repeating,
            lengths,
        } => {
            if let Some(sz_str) = sz.as_deref() {
                let f = super::theme_gradient::size_of(Some(sz_str));
                if (f[0] - 1.0).abs() > 1e-3 || (f[1] - 1.0).abs() > 1e-3 {
                    let pos = ps
                        .as_deref()
                        .and_then(super::theme_motion::parse_position)
                        .unwrap_or((0.0, 0.0));
                    center = [
                        (1.0 - f[0]) * pos.0 + center[0] * f[0],
                        (1.0 - f[1]) * pos.1 + center[1] * f[1],
                    ];
                    if let Some([ex, ey]) = extent {
                        let scale_e = |e: Extent, k: f32| match e {
                            Extent::Px(p) => Extent::Px(p),
                            Extent::Frac(v) => Extent::Frac(v * k),
                        };
                        extent = Some([scale_e(ex, f[0]), scale_e(ey, f[1])]);
                    }
                }
            }
            PageLayer::Radial {
                center,
                stops,
                at,
                ellipse,
                size: rsize,
                extent,
                repeating,
                lengths,
            }
        }
        PageLayer::Conic(mut c) => {
            if let Some(sz_str) = sz.as_deref() {
                let f = super::theme_gradient::size_of(Some(sz_str));
                if (f[0] - 1.0).abs() > 1e-3 || (f[1] - 1.0).abs() > 1e-3 {
                    let pos = ps
                        .as_deref()
                        .and_then(super::theme_motion::parse_position)
                        .unwrap_or((0.0, 0.0));
                    c.center = [
                        (1.0 - f[0]) * pos.0 + c.center[0] * f[0],
                        (1.0 - f[1]) * pos.1 + c.center[1] * f[1],
                    ];
                }
            }
            PageLayer::Conic(c)
        }
        other => other,
    }
}

/// A linear gradient on a box with `background-size: 600% 600%` (the cotton
/// candy family's moving tiles) shows a window of it, a sixth long, that
/// the animation slides along; at its start position that is the gradient's
/// first sixth, so the box is mostly the first colours. Other layers and
/// sizes of 100% or less are as they were.
#[cfg(test)]
fn window_gradient(layer: PageLayer, size: Option<&str>) -> PageLayer {
    match gradient_scale(&layer, size) {
        Some(scale) => window_at(&layer, scale, 0.0),
        None => layer,
    }
}

/// How many times longer than the box a linear gradient is made by
/// `background-size` (`600%` is 6), when it is longer.
fn gradient_scale(layer: &PageLayer, size: Option<&str>) -> Option<f32> {
    let PageLayer::Linear { stops, horizontal } = layer else {
        return None;
    };
    let mut parts = size.unwrap_or("").split_whitespace();
    let first = parts.next();
    let along = if *horizontal {
        first
    } else {
        parts.next().or(first)
    };
    let scale = along
        .and_then(|v| v.strip_suffix('%'))
        .and_then(|v| v.parse::<f32>().ok())
        .map_or(1.0, |p| p / 100.0);
    (scale > 1.0 && scale.is_finite() && stops.len() >= 2).then_some(scale)
}

/// Where along a gradient a `background-position` of `x`, `y` (fractions)
/// puts the window: a horizontal gradient follows `x`, the others (drawn
/// from top to bottom, angled ones included) follow both, as the diagonal
/// does at 45 degrees.
fn along_position(horizontal: bool, x: f32, y: f32) -> f32 {
    if horizontal { x } else { (x + y) / 2.0 }
}

/// The window of a gradient `scale` times the box that sits at `pos`: 0 is
/// the gradient's start, 1 its end.
pub(crate) fn window_at(layer: &PageLayer, scale: f32, pos: f32) -> PageLayer {
    let PageLayer::Linear { stops, horizontal } = layer else {
        return layer.clone();
    };
    let visible = 1.0 / scale.min(50.0);
    let last = (stops.len() - 1) as f32;
    let first = pos.clamp(0.0, 1.0) * last * (1.0 - visible);
    let windowed = (0..stops.len())
        .map(|i| {
            let at = (first + visible * i as f32).min(last);
            let (lo, t) = (at.floor() as usize, at.fract());
            let hi = (lo + 1).min(stops.len() - 1);
            stops[lo].lerp_to_gamma(stops[hi], t)
        })
        .collect();
    PageLayer::Linear {
        stops: windowed,
        horizontal: *horizontal,
    }
}

/// Frosted glass: the page's picture (a theme's or plugin's `url()`
/// background), blurred, inside `rect` (clipped to rounded `corners`). Over
/// plain colours and gradients a blur changes nothing, so nothing is drawn.
fn frost(ui: &egui::Ui, rect: Rect, radius: f32, corners: Option<egui::CornerRadius>) {
    let Some(o) = overlay() else {
        return;
    };
    let url = with(|s| {
        if s.page_layers.as_ref().is_none_or(|(v, _)| *v != o.version) {
            s.page_layers = Some((o.version, Arc::new(page_layers(&o, &s.vars))));
        }
        s.page_layers.as_ref().and_then(|(_, l)| {
            l.1.iter().find_map(|l| match l {
                PageLayer::Url(u) => Some(u.url.clone()),
                _ => None,
            })
        })
    });
    let Some(url) = url else {
        return;
    };
    let screen = ui.ctx().content_rect();
    let Some(texture) = super::plugin_slots::blurred_texture(ui.ctx(), &url, screen.size(), radius)
    else {
        return;
    };
    let clip = rect.intersect(screen);
    if clip.width() <= 0.0 || clip.height() <= 0.0 {
        return;
    }
    let uv = Rect::from_min_max(
        egui::pos2(
            (clip.min.x - screen.min.x) / screen.width(),
            (clip.min.y - screen.min.y) / screen.height(),
        ),
        egui::pos2(
            (clip.max.x - screen.min.x) / screen.width(),
            (clip.max.y - screen.min.y) / screen.height(),
        ),
    );
    let mut mesh = egui::Mesh::with_texture(texture);
    mesh.add_rect_with_uv(clip, uv, Color32::WHITE);
    if let Some(c) = corners.filter(|c| *c != egui::CornerRadius::ZERO) {
        mesh = clip_mesh_rounded(&mesh, rect, c);
    }
    if !mesh.vertices.is_empty() {
        ui.painter().add(mesh);
    }
}

/// A theme removed the picture TIDAL paints in the anchor's `::before`
/// (`background-image: none`, `--img: none`, `display: none`): the
/// playlist and album header art.
pub fn before_image_removed(key: &str) -> bool {
    host(key, |h, _| {
        let b = h.before.as_ref()?;
        // Any picture layers of the theme's own take the place of TIDAL's
        // gradient and cover (`var(--img)`): `none`, or a gradient alone
        // (Cotton Candy Nights Single's clear one), leaves no cover; the
        // cover's own `var(--img)` keeps it (Abyss Neptune's).
        (b.hidden()
            || b.background_image
                .as_deref()
                .is_some_and(|v| !covers_art(&v.to_ascii_lowercase())))
        .then_some(())
    })
    .is_some()
}

/// The document's own fill, under every box of the app: TIDAL's `body {
/// background: var(--wave-color-solid-base-fill) }` (the theme's token,
/// else TIDAL's own from the palette), with a theme's own fill for the
/// page laid over it.
fn document_fill(o: &DomOverlay) -> Color32 {
    let vars = with(|s| s.vars.clone());
    let color = |v: &str| css::color(&css::resolve_vars(v, &vars));
    let token = vars
        .get("--wave-color-solid-base-fill")
        .and_then(|v| color(v))
        .map_or(Color32::BLACK, opaque);
    o.page
        .background_color
        .as_deref()
        .and_then(color)
        .map_or(token, |own| layered(token, own))
}

/// The outer `box-shadow` a theme gives TIDAL's title bar
/// (`div._bar_5b9ac59`, `z-index: 1000` in the main container's column),
/// cast from `bar` over everything under it, as TIDAL lays it over its
/// sidebar and page (Meteor Night's glass shadow on `[class^="_bar_"]`
/// darkens the top of the page). Drawn on a layer over the app's panels,
/// under its menus and popups, and cut to `window`.
pub fn paint_title_bar_shadow(ctx: &egui::Context, window: Rect, bar: Rect) {
    let Some(look) = anchor_look(dom_anchors::keys::BAR) else {
        return;
    };
    let corner = look.corners_for(bar, egui::CornerRadius::ZERO);
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("title-bar-shadow"));
    let painter = ctx.layer_painter(layer).with_clip_rect(window);
    if look.has_outer_shadow() {
        super::shadow_shader::paint_outer_shadows(&painter, bar, corner, &look.box_shadows, 1.0);
    } else if let Some(shadow) = look.shadow {
        painter.add(outer_shadow_shape(bar, corner, shadow));
    }
}

/// Paint the page background plugins set on `html`/`body`/`#wimp`
/// (StarryNight's sky, CoverTheme's cover gradients) behind the panels.
pub fn paint_page(ui: &egui::Ui) {
    let Some(o) = overlay() else {
        return;
    };
    // Plugin layers behind the panels (negative z-index) sit between the
    // page's own background (`html`, `body`: the canvas) and every box of
    // the app, which CSS paints over them: `#wimp`, then the main
    // container, each with its own background.
    let behind = super::plugin_slots::has_backdrop();
    // The canvas itself first, where the page lets it show: a theme that
    // clears `#main` (Solo v2's see-through `#main` over a main container
    // with no picture is TIDAL's black body there; eframe's grey ground
    // showed through in Tidalfast) or lays a picture under it.
    let clear = stacked_fill(dom_anchors::keys::MAIN).is_some_and(|c| c.a() < 255);
    if clear || see_through() {
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, document_fill(&o));
    }
    paint_page_image(ui, &o, !behind);
    if !behind {
        return;
    }
    super::plugin_slots::backdrop(ui);
    let vars = with(|s| s.vars.clone());
    if let Some(c) = o
        .wimp_fill
        .as_deref()
        .and_then(|v| css::color(&css::resolve_vars(v, &vars)))
    {
        ui.painter().rect_filled(ui.max_rect(), 0.0, c);
    }
    // The container holds the sidebar and the page, not the title bar or
    // the player bar (last frame's box; none while the now-playing view
    // covers it).
    let container = with(|s| s.last_frame.as_ref().and_then(|f| f.shell.main))
        .map(|[x, y, w, h]| Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)));
    if let Some(rect) = container {
        paint_container(ui, rect);
    }
}

/// The main container's fill and box layers over `rect`.
fn paint_container(ui: &egui::Ui, rect: Rect) {
    let container = dom_anchors::keys::MAIN_CONTAINER;
    if let Some(c) = fill(container) {
        ui.painter().rect_filled(rect, 0.0, c);
    }
    paint_host_layers(ui, container, rect);
}

/// `container`: paint the main container ON TOP of the page's picture (with
/// no plugin layer behind the page; see [`paint_page`]).
fn paint_page_image(ui: &egui::Ui, o: &DomOverlay, container: bool) {
    // CSS stacking order: paint `html`/`body`/`#wimp` (`o.page`) first, then
    // paint `MAIN_CONTAINER` on top of it.
    if has_bg_image(o.page.background_image.as_deref()) {
        // The page's CSS is read once per overlay change, not every frame.
        let parsed: Arc<PageLayers> = with(|s| {
            if s.page_layers.as_ref().is_none_or(|(v, _)| *v != o.version) {
                s.page_layers = Some((o.version, Arc::new(page_layers(o, &s.vars))));
            }
            s.page_layers
                .as_ref()
                .map(|(_, l)| l.clone())
                .unwrap_or_default()
        });
        let (fill, layers) = &*parsed;
        let r = ui.max_rect();
        if let Some(c) = fill {
            ui.painter().rect_filled(r, 0.0, *c);
        }
        // CSS paints the first layer on top.
        for layer in layers.iter().rev() {
            match layer {
                // The page's own animation turns or slides a gradient.
                PageLayer::Angled(g) => {
                    let angle = g
                        .spin
                        .as_deref()
                        .and_then(|name| {
                            super::theme_motion::angle(
                                ui.ctx(),
                                "page",
                                &o.page,
                                &o.keyframes,
                                name,
                                g.angle,
                            )
                        })
                        .unwrap_or(g.angle);
                    let position = if g.size == [1.0, 1.0] {
                        None
                    } else {
                        super::theme_motion::background_position(
                            ui.ctx(),
                            "page",
                            &o.page,
                            &o.keyframes,
                        )
                    };
                    let position = position.map_or(g.position, |(x, y)| [x, y]);
                    super::theme_gradient::paint(ui.painter(), r, None, g, angle, position);
                }
                PageLayer::Conic(c) => {
                    let from_deg = c
                        .spin
                        .as_deref()
                        .and_then(|name| {
                            super::theme_motion::angle(
                                ui.ctx(),
                                "page",
                                &o.page,
                                &o.keyframes,
                                name,
                                c.from_deg,
                            )
                        })
                        .unwrap_or(c.from_deg);
                    if let Some(mesh) = conic_box_mesh(c, from_deg, r, None, None) {
                        ui.painter().add(mesh);
                    }
                }
                other => paint_layer(ui, r, other),
            }
        }
    }
    // The main container over the page background and behind the sidebar and
    // content (cotton candy's white glass and gradients).
    if container {
        paint_container(ui, ui.max_rect());
    }
}

/// A `url(...)` page background layer with its CSS sizing, positioning, and
/// repeat properties (deserializes both legacy plain URL strings and objects).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PageUrl {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<String>,
}

impl<'de> serde::Deserialize<'de> for PageUrl {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Bare(String),
            Full {
                url: String,
                #[serde(default)]
                size: Option<String>,
                #[serde(default)]
                position: Option<String>,
                #[serde(default)]
                repeat: Option<String>,
            },
        }
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Bare(url) => Self {
                url,
                size: None,
                position: None,
                repeat: None,
            },
            Wire::Full {
                url,
                size,
                position,
                repeat,
            } => Self {
                url,
                size,
                position,
                repeat,
            },
        })
    }
}

/// One `background-image` layer of the page, parsed.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PageLayer {
    Url(PageUrl),
    Color(Color32),
    Linear {
        stops: Vec<Color32>,
        horizontal: bool,
    },
    /// A linear gradient at an angle, with stop positions, longer than its
    /// box, or turning with an animation (see [`super::theme_gradient`]).
    Angled(super::theme_gradient::Angled),
    /// A `conic-gradient(...)` / `repeating-conic-gradient(...)`.
    Conic(ConicGradient),
    /// Centre as fractions of the page (0 left/top, 1 right/bottom).
    Radial {
        center: [f32; 2],
        stops: Vec<Color32>,
        /// Where each stop sits along the gradient ray (0 the centre, 1 the
        /// ending shape), CSS's missing positions filled in. Theme
        /// previews saved before these three fields existed read as a
        /// circle with its stops spread evenly, as they were drawn then.
        #[serde(default)]
        at: Vec<f32>,
        /// `ellipse` (CSS's default) or `circle` (false).
        #[serde(default)]
        ellipse: bool,
        #[serde(default)]
        size: RadialSize,
        /// The ending shape's radii given as lengths (`60% 60%`, `circle
        /// 120px`), in place of `size`.
        #[serde(default)]
        extent: Option<[Extent; 2]>,
        /// True for `repeating-radial-gradient(...)`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        repeating: bool,
        /// Stop positions given as lengths (`px`, `em`, `rem`, `calc(...)`),
        /// stored as `[px, frac]` resolved against the ending shape ray at
        /// paint time; `None` when stops are purely percentage-based.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lengths: Option<Vec<Option<[f32; 2]>>>,
    },
    /// A radial gradient whose colour ends a few points from its centre
    /// (`hsla(...) 1px, transparent 0`): a dot, once per `background-size`
    /// tile (Cotton Candy Nights' stars), not a glow over the whole box.
    Dot {
        /// Centre as fractions of the tile.
        at: [f32; 2],
        radius: f32,
        color: Color32,
        /// The tile in points; `None` is one dot in the box.
        tile: Option<[f32; 2]>,
    },
}

/// How big a radial gradient's ending shape is (`farthest-corner`, the
/// default, and the other three keywords).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RadialSize {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    #[default]
    FarthestCorner,
}

/// A radius of a radial gradient's ending shape given as a length: in
/// points, or a fraction of the box's width (x) or height (y).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Extent {
    Px(f32),
    Frac(f32),
}

impl Extent {
    fn of(word: &str) -> Option<Self> {
        let word = word.trim();
        if let Some(p) = word.strip_suffix('%') {
            return p
                .trim()
                .parse::<f32>()
                .ok()
                .map(|p| Extent::Frac(p / 100.0));
        }
        if let Some(px) = word.strip_suffix("px") {
            return px.trim().parse::<f32>().ok().map(Extent::Px);
        }
        if word == "0" {
            return Some(Extent::Px(0.0));
        }
        css::length(word, 14.0, 0.0, [1280.0, 800.0]).map(Extent::Px)
    }

    fn points(self, side: f32) -> f32 {
        match self {
            Extent::Px(p) => p,
            Extent::Frac(f) => f * side,
        }
    }
}

/// Strip a standard or `-webkit-` (repeating) radial-gradient wrapper, returning
/// `(repeating, inner_args)`.
fn strip_radial_func(lower: &str) -> Option<(bool, &str)> {
    let trimmed = lower.trim();
    for (prefix, repeating) in [
        ("repeating-radial-gradient(", true),
        ("-webkit-repeating-radial-gradient(", true),
        ("radial-gradient(", false),
        ("-webkit-radial-gradient(", false),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.strip_suffix(')').map(|inner| (repeating, inner));
        }
    }
    None
}

/// Parse one radial stop position token (`%`, `px`, `em`, `rem`, `vw`, `vh`,
/// `calc(...)`) as `[px, frac]` where resolved position is `px / ray + frac`.
fn parse_radial_stop_len(tok: &str, font: f32, viewport: [f32; 2]) -> Option<[f32; 2]> {
    let t = tok.trim();
    if let Some(p) = t.strip_suffix('%') {
        return p
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|p| [0.0, p / 100.0]);
    }
    if t == "0" {
        return Some([0.0, 0.0]);
    }
    if t.starts_with("calc(") {
        let px0 = css::length(t, font, 0.0, viewport)?;
        let px100 = css::length(t, font, 100.0, viewport)?;
        return Some([px0, (px100 - px0) / 100.0]);
    }
    css::length(t, font, 0.0, viewport).map(|px| [px, 0.0])
}

/// A `radial-gradient(...)` or `repeating-radial-gradient(...)` with its shape,
/// size, position and stops (including length stops and CSS Images 4
/// double-position stops `color p1 p2`), as CSS reads them; `None` otherwise.
fn radial(layer: &str) -> Option<PageLayer> {
    let lower = layer.trim().to_ascii_lowercase();
    let (repeating, inner) = strip_radial_func(&lower)?;
    let parts = css::split_top(inner, ',');
    let (head, stops) = match parts.first() {
        Some(first) if css::colors_in(first).is_empty() => (first.trim(), &parts[1..]),
        _ => ("", &parts[..]),
    };
    let (shape, at) = match head.split_once("at ") {
        Some((shape, at)) => (shape, at),
        None => (head, ""),
    };
    let ellipse = !shape.split_whitespace().any(|w| w == "circle");
    // Radii as lengths: one for a circle, two for an ellipse.
    let extents: Vec<Extent> = shape.split_whitespace().filter_map(Extent::of).collect();
    let extent = match extents.as_slice() {
        [x, y] if ellipse => Some([*x, *y]),
        [r] if !ellipse => Some([*r, *r]),
        _ => None,
    };
    let size = shape
        .split_whitespace()
        .find_map(|w| match w {
            "closest-side" => Some(RadialSize::ClosestSide),
            "farthest-side" => Some(RadialSize::FarthestSide),
            "closest-corner" => Some(RadialSize::ClosestCorner),
            "farthest-corner" => Some(RadialSize::FarthestCorner),
            _ => None,
        })
        .unwrap_or(RadialSize::FarthestCorner);
    // Keywords either way round, as CSS reads them: `center left` is the
    // left edge's middle, `top center` the top edge's.
    let (x, y) = super::theme_motion::parse_position(at).unwrap_or((0.5, 0.5));
    let mut colors = Vec::new();
    let mut given: Vec<Option<f32>> = Vec::new();
    let mut len_specs: Vec<Option<[f32; 2]>> = Vec::new();
    let mut has_px = false;
    for stop in stops {
        let stop = stop.trim();
        let Some(color) = css::colors_in(stop).first().copied() else {
            continue;
        };
        // A function's word ends at its `)` (`rgb(85, 50, 103, .02)70%`
        // is a colour at 70 %, as CSS tokenises it). Support both single and
        // CSS Images 4 double-position stops (`color p1 p2`).
        let words = super::plugin_slots::css::words(stop);
        let mut positions: Vec<[f32; 2]> = Vec::new();
        for tok in words.iter().skip(1) {
            if let Some(spec) = parse_radial_stop_len(tok, 14.0, [1280.0, 800.0]) {
                positions.push(spec);
            }
        }
        if positions.is_empty() {
            colors.push(color);
            given.push(None);
            len_specs.push(None);
        } else {
            for spec in positions {
                if spec[0].abs() > 1e-6 {
                    has_px = true;
                    given.push(None);
                } else {
                    given.push(Some(spec[1]));
                }
                colors.push(color);
                len_specs.push(Some(spec));
            }
        }
    }
    if colors.len() < 2 {
        return None;
    }
    Some(PageLayer::Radial {
        center: [x, y],
        stops: colors,
        at: stop_positions(&given),
        ellipse,
        size,
        extent,
        repeating,
        lengths: has_px.then_some(len_specs),
    })
}

/// CSS's gradient stop positions: the first at 0 and the last at 1 when not
/// given, those without one spread evenly between their neighbours, and
/// none before the one ahead of it.
fn stop_positions(given: &[Option<f32>]) -> Vec<f32> {
    let n = given.len();
    let mut at: Vec<Option<f32>> = given.to_vec();
    if let Some(first) = at.first_mut() {
        first.get_or_insert(0.0);
    }
    if let Some(last) = at.last_mut() {
        last.get_or_insert(1.0);
    }
    let mut highest = f32::MIN;
    for p in at.iter_mut().flatten() {
        highest = highest.max(*p);
        *p = highest;
    }
    let mut i = 1;
    while i < n {
        if at[i].is_some() {
            i += 1;
            continue;
        }
        let start = i - 1;
        let end = (i..n).find(|&j| at[j].is_some()).unwrap_or(n - 1);
        let (from, to) = (at[start].unwrap_or(0.0), at[end].unwrap_or(1.0));
        for (k, slot) in at.iter_mut().enumerate().take(end).skip(i) {
            *slot = Some(from + (to - from) * (k - start) as f32 / (end - start) as f32);
        }
        i = end;
    }
    at.into_iter().map(|p| p.unwrap_or(0.0)).collect()
}

/// The ending shape's radii for a gradient centred at `c` in `r`: its
/// lengths when given, else its size keyword's.
fn radial_extent(
    r: Rect,
    c: egui::Pos2,
    ellipse: bool,
    size: RadialSize,
    extent: Option<[Extent; 2]>,
) -> egui::Vec2 {
    match extent {
        Some([x, y]) => {
            egui::vec2(x.points(r.width()), y.points(r.height())).max(egui::Vec2::splat(0.5))
        }
        None => radial_radii(r, c, ellipse, size),
    }
}

/// A `radial-gradient()` layer of a box's background, painted in `r`
/// (inside `corners`) as CSS paints it; `None` for any other layer.
#[cfg(test)]
pub(crate) fn radial_box_mesh(
    layer: &str,
    r: Rect,
    corners: Option<egui::CornerRadius>,
) -> Option<egui::Mesh> {
    radial_box_mesh_masked(layer, r, corners, 14.0, [0.0, 0.0], None)
}

/// Parsed radial-gradient geometry and stops evaluated against `r` (supporting
/// `%`, `px`, `em`, `rem`, and `calc(...)` stop positions).
struct ResolvedRadial {
    center: egui::Pos2,
    radii: egui::Vec2,
    stops: Vec<Color32>,
    at: Vec<f32>,
    repeating: bool,
}

fn resolve_radial_for_rect(
    layer: &str,
    r: Rect,
    font: f32,
    viewport: [f32; 2],
) -> Option<ResolvedRadial> {
    let lower = layer.trim().to_ascii_lowercase();
    let (repeating, inner) = strip_radial_func(&lower)?;
    let parts = css::split_top(inner, ',');
    let (head, raw_stops) = match parts.first() {
        Some(first) if css::colors_in(first).is_empty() => (first.trim(), &parts[1..]),
        _ => ("", &parts[..]),
    };
    let (shape, at_str) = match head.split_once("at ") {
        Some((shape, at)) => (shape, at),
        None => (head, ""),
    };
    let ellipse = !shape.split_whitespace().any(|w| w == "circle");
    let lengths: Vec<Extent> = shape.split_whitespace().filter_map(Extent::of).collect();
    let extent = match lengths.as_slice() {
        [x, y] if ellipse => Some([*x, *y]),
        [rad] if !ellipse => Some([*rad, *rad]),
        _ => None,
    };
    let size = shape
        .split_whitespace()
        .find_map(|w| match w {
            "closest-side" => Some(RadialSize::ClosestSide),
            "farthest-side" => Some(RadialSize::FarthestSide),
            "closest-corner" => Some(RadialSize::ClosestCorner),
            "farthest-corner" => Some(RadialSize::FarthestCorner),
            _ => None,
        })
        .unwrap_or(RadialSize::FarthestCorner);
    let (cx, cy) = super::theme_motion::parse_position(at_str).unwrap_or((0.5, 0.5));
    let center = egui::pos2(r.left() + r.width() * cx, r.top() + r.height() * cy);
    let radii = radial_extent(r, center, ellipse, size, extent);
    let ref_len = radii.x.max(0.5);
    let mut colors = Vec::new();
    let mut given: Vec<Option<f32>> = Vec::new();
    for stop in raw_stops {
        let stop = stop.trim();
        let Some(color) = css::colors_in(stop).first().copied() else {
            continue;
        };
        let words = super::plugin_slots::css::words(stop);
        let pos_of = |tok: &str| css::length(tok, font, ref_len, viewport).map(|px| px / ref_len);
        let mut positions: Vec<f32> = Vec::new();
        for tok in words.iter().skip(1) {
            if let Some(p) = pos_of(tok) {
                positions.push(p);
            }
        }
        if positions.is_empty() {
            colors.push(color);
            given.push(None);
        } else {
            for p in positions {
                colors.push(color);
                given.push(Some(p));
            }
        }
    }
    if colors.len() < 2 {
        return None;
    }
    Some(ResolvedRadial {
        center,
        radii,
        stops: colors,
        at: stop_positions(&given),
        repeating,
    })
}

/// A parsed `radial-gradient(...)` `mask-image` evaluated on a box: maps any
/// point's normalized elliptical distance from `center` to mask alpha `0..=1`.
pub(crate) struct RadialMask {
    pub center: egui::Pos2,
    pub radii: egui::Vec2,
    pub stops: Vec<(f32, f32)>,
}

impl RadialMask {
    pub(crate) fn alpha_at_t(&self, t: f32) -> f32 {
        let Some(&(first_t, first_a)) = self.stops.first() else {
            return 1.0;
        };
        if t <= first_t {
            return first_a;
        }
        for pair in self.stops.windows(2) {
            let ((t0, a0), (t1, a1)) = (pair[0], pair[1]);
            if t <= t1 {
                if (t1 - t0).abs() <= 1e-6 {
                    return a1;
                }
                let f = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
                return a0 + (a1 - a0) * f;
            }
        }
        self.stops.last().map_or(1.0, |s| s.1)
    }

    fn rings_up_to(&self, reach: f32) -> Vec<f32> {
        let mut out = vec![0.0];
        for &(t, _) in &self.stops {
            if t > 0.0 && t < reach {
                out.push(t);
            }
        }
        out.push(reach + 0.01);
        out.sort_by(|a, b| a.total_cmp(b));
        out.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        out
    }
}

/// Whether `value` is a single-layer `radial-gradient(...)` suitable for
/// [`parse_radial_mask`].
pub(crate) fn is_radial_mask(value: &str) -> bool {
    let v = value.trim();
    (css::starts_with_ignore_ascii_case(v, "radial-gradient(")
        || css::starts_with_ignore_ascii_case(v, "-webkit-radial-gradient("))
        && css::split_top_iter(v, ',').nth(1).is_none()
}

/// Parse a `radial-gradient(...)` `mask-image` for `r`.
pub(crate) fn parse_radial_mask(
    value: &str,
    r: Rect,
    font: f32,
    viewport: [f32; 2],
) -> Option<RadialMask> {
    if !is_radial_mask(value) {
        return None;
    }
    let resolved = resolve_radial_for_rect(value, r, font, viewport)?;
    let stops = resolved
        .at
        .into_iter()
        .zip(resolved.stops)
        .map(|(t, c)| (t.max(0.0), f32::from(c.a()) / 255.0))
        .collect();
    Some(RadialMask {
        center: resolved.center,
        radii: resolved.radii,
        stops,
    })
}

/// A parsed `linear-gradient(...)` `mask-image` evaluated on a box: maps any
/// point along the gradient axis to mask alpha in `0..=1`.
#[derive(Clone, Debug)]
pub(crate) struct LinearMask {
    pub center: egui::Pos2,
    pub dir: egui::Vec2,
    pub len: f32,
    pub stops: Vec<(f32, f32)>,
}

impl LinearMask {
    pub(crate) fn alpha_at_t(&self, t: f32) -> f32 {
        let Some(&(first_t, first_a)) = self.stops.first() else {
            return 1.0;
        };
        if t <= first_t {
            return first_a;
        }
        for pair in self.stops.windows(2) {
            let ((t0, a0), (t1, a1)) = (pair[0], pair[1]);
            if t <= t1 {
                if (t1 - t0).abs() <= 1e-6 {
                    return a1;
                }
                let f = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
                return a0 + (a1 - a0) * f;
            }
        }
        self.stops.last().map_or(1.0, |s| s.1)
    }

    pub(crate) fn alpha_at(&self, p: egui::Pos2) -> f32 {
        let t = ((p - self.center).dot(self.dir) / self.len + 0.5).clamp(0.0, 1.0);
        self.alpha_at_t(t)
    }
}

/// Whether `value` is a single-layer `linear-gradient(...)` suitable for
/// [`parse_linear_mask`].
pub(crate) fn is_linear_mask(value: &str) -> bool {
    let v = value.trim();
    (css::starts_with_ignore_ascii_case(v, "linear-gradient(")
        || css::starts_with_ignore_ascii_case(v, "-webkit-linear-gradient("))
        && css::split_top_iter(v, ',').nth(1).is_none()
}

/// Parse a `linear-gradient(...)` `mask-image` for `r`, supporting any angle
/// and both `%` and `px` stop positions.
pub(crate) fn parse_linear_mask(value: &str, r: Rect) -> Option<LinearMask> {
    if !is_linear_mask(value) || r.width() <= 0.0 || r.height() <= 0.0 {
        return None;
    }
    let v = value.trim();
    let normalized = if css::starts_with_ignore_ascii_case(v, "-webkit-") {
        &v["-webkit-".len()..]
    } else {
        v
    };
    let parsed = super::theme_gradient::parse_any_cached(normalized)?;
    if parsed.stops.len() < 2 {
        return None;
    }
    let rad = (parsed.angle - 90.0).to_radians();
    let dir = egui::vec2(rad.cos(), rad.sin());
    let len = r.width() * dir.x.abs() + r.height() * dir.y.abs();
    if len <= 1e-4 {
        return None;
    }
    let sized = super::theme_gradient::for_line(&parsed, len);
    let stops: Vec<(f32, f32)> = sized
        .stops
        .iter()
        .map(|&(t, c)| (t.clamp(0.0, 1.0), f32::from(c.a()) / 255.0))
        .collect();
    // Skip masks that are completely opaque everywhere (no visual change).
    if stops.iter().all(|&(_, a)| a >= 0.999) {
        return None;
    }
    Some(LinearMask {
        center: r.center(),
        dir,
        len,
        stops,
    })
}

fn lerp_vertex(a: egui::epaint::Vertex, b: egui::epaint::Vertex, t: f32) -> egui::epaint::Vertex {
    egui::epaint::Vertex {
        pos: a.pos.lerp(b.pos, t),
        uv: a.uv.lerp(b.uv, t),
        color: a.color.lerp_to_gamma(b.color, t),
    }
}

/// Slice a single triangle along the line `dot(p - center, dir) = d`, returning
/// 1 to 3 sub-triangles so every vertex lies cleanly on or beside stop planes.
fn slice_tri_by_plane(
    tri: [egui::epaint::Vertex; 3],
    center: egui::Pos2,
    dir: egui::Vec2,
    d: f32,
    out: &mut Vec<[egui::epaint::Vertex; 3]>,
) {
    let s = [
        (tri[0].pos - center).dot(dir) - d,
        (tri[1].pos - center).dot(dir) - d,
        (tri[2].pos - center).dot(dir) - d,
    ];
    let pos = [s[0] > 1e-4, s[1] > 1e-4, s[2] > 1e-4];
    let neg = [s[0] < -1e-4, s[1] < -1e-4, s[2] < -1e-4];
    if !pos.iter().any(|&b| b) || !neg.iter().any(|&b| b) {
        out.push(tri);
        return;
    }
    // Find the lone vertex on one side of the plane.
    let lone = if pos.iter().filter(|&&b| b).count() == 1 {
        pos.iter().position(|&b| b).unwrap()
    } else if neg.iter().filter(|&&b| b).count() == 1 {
        neg.iter().position(|&b| b).unwrap()
    } else {
        out.push(tri);
        return;
    };
    let i0 = lone;
    let i1 = (lone + 1) % 3;
    let i2 = (lone + 2) % 3;
    let t01 = (s[i0] / (s[i0] - s[i1])).clamp(0.0, 1.0);
    let t02 = (s[i0] / (s[i0] - s[i2])).clamp(0.0, 1.0);
    let p01 = lerp_vertex(tri[i0], tri[i1], t01);
    let p02 = lerp_vertex(tri[i0], tri[i2], t02);
    out.push([tri[i0], p01, p02]);
    out.push([p01, tri[i1], tri[i2]]);
    out.push([p01, tri[i2], p02]);
}

/// Modulate any vertex/textured `egui::Mesh` in-place by a [`LinearMask`],
/// slicing triangles along all stop planes so hard and soft stops render
/// crisply at any angle without altering z-order.
pub(crate) fn mask_mesh_linear(mesh: &egui::Mesh, mask: &LinearMask) -> egui::Mesh {
    let mut tris: Vec<[egui::epaint::Vertex; 3]> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|c| {
            let a = *mesh.vertices.get(c[0] as usize)?;
            let b = *mesh.vertices.get(c[1] as usize)?;
            let d = *mesh.vertices.get(c[2] as usize)?;
            Some([a, b, d])
        })
        .collect();
    if tris.is_empty() {
        return mesh.clone();
    }
    let mut planes: Vec<f32> = mask
        .stops
        .iter()
        .map(|&(t, _)| t)
        .filter(|&t| t > 1e-4 && t < 1.0 - 1e-4)
        .collect();
    planes.sort_by(|a, b| a.total_cmp(b));
    planes.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let mut next = Vec::new();
    for t in planes {
        let d = (t - 0.5) * mask.len;
        next.clear();
        for tri in &tris {
            slice_tri_by_plane(*tri, mask.center, mask.dir, d, &mut next);
        }
        std::mem::swap(&mut tris, &mut next);
    }
    let mut out = egui::Mesh::with_texture(mesh.texture_id);
    out.vertices.reserve(tris.len() * 3);
    out.indices.reserve(tris.len() * 3);
    for tri in tris {
        let mut a = tri[0];
        let mut b = tri[1];
        let mut c = tri[2];
        let aa = mask.alpha_at(a.pos);
        let ab = mask.alpha_at(b.pos);
        let ac = mask.alpha_at(c.pos);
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

/// Convert a solid filled rounded rectangle into a linear-gradient masked mesh.
pub(crate) fn rect_to_linear_masked_mesh(
    r: Rect,
    corners: egui::CornerRadius,
    fill: Color32,
    mask: &LinearMask,
) -> Option<egui::Mesh> {
    if fill.a() == 0 || !r.is_positive() {
        return None;
    }
    let mut base = egui::Mesh::default();
    base.add_colored_rect(r, fill);
    let clipped = if corners == egui::CornerRadius::ZERO {
        base
    } else {
        clip_mesh_rounded(&base, r, corners)
    };
    let masked = mask_mesh_linear(&clipped, mask);
    (!masked.vertices.is_empty()).then_some(masked)
}

/// Build an expanded rect and smooth Gaussian radial alpha mask approximating
/// `filter: blur(sigma)` on a decorative box fill or gradient so blurred
/// ambient glows feather smoothly to zero instead of painting a hard edge.
pub(crate) fn blur_radial_mask(r: Rect, sigma: f32) -> (Rect, RadialMask) {
    let sigma = sigma.max(1.0);
    let pad = sigma * 1.5;
    let expanded = r.expand(pad);
    let rx = (r.width() * 0.5).max(0.5);
    let ry = (r.height() * 0.5).max(0.5);
    let base_r = rx.min(ry);
    let reach = base_r + pad;
    // Closed-form 2D Gaussian integral at the disk's centre: prevents small
    // heavily-blurred shapes from appearing over-saturated at their centre.
    let peak = (1.0 - (-(base_r * base_r) / (2.0 * sigma * sigma)).exp()).clamp(0.08, 1.0);
    const STEPS: usize = 12;
    let mut stops = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        let t = i as f32 / STEPS as f32;
        let d = t * reach;
        let tail = if t > 0.82 {
            1.0 - ((t - 0.82) / 0.18).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let a = (normal_cdf((base_r - d) / sigma) * peak * tail).clamp(0.0, 1.0);
        stops.push((t, a));
    }
    if let Some(last) = stops.last_mut() {
        last.1 = 0.0;
    }
    (
        expanded,
        RadialMask {
            center: r.center(),
            radii: egui::vec2(rx + pad, ry + pad),
            stops,
        },
    )
}

/// Clip a vertex-coloured or textured mesh against a rounded rectangle
/// (`overflow: hidden` with `border-radius`), adding a 1 px anti-aliasing outer
/// fringe strip on rounded corners so edges have zero stair-stepping.
pub(crate) fn clip_mesh_rounded(mesh: &egui::Mesh, r: Rect, c: egui::CornerRadius) -> egui::Mesh {
    if !r.is_positive() {
        return egui::Mesh::with_texture(mesh.texture_id);
    }
    if c == egui::CornerRadius::ZERO {
        let outline = rounded_outline(r, c);
        return clip_mesh(mesh, &outline);
    }
    let half_aa = 0.5_f32.min(r.width() * 0.25).min(r.height() * 0.25);
    let inner = rounded_outline_inset(r, c, half_aa);
    let offsets = outward_feather_offsets(&inner, half_aa * 2.0);
    clip_mesh_with_aa(mesh, &inner, &offsets)
}

/// A `radial-gradient()` layer of a box's background with full CSS length
/// stops (`px`, `em`, `rem`, `calc(...)`) and optional radial mask modulation.
pub(crate) fn radial_box_mesh_masked(
    layer: &str,
    r: Rect,
    corners: Option<egui::CornerRadius>,
    font: f32,
    viewport: [f32; 2],
    mask: Option<&RadialMask>,
) -> Option<egui::Mesh> {
    let resolved = resolve_radial_for_rect(layer, r, font, viewport)?;
    let Some(mask) = mask else {
        return radial_mesh_full(
            r,
            resolved.center,
            resolved.radii,
            &resolved.stops,
            &resolved.at,
            resolved.repeating,
            None,
            corners,
        );
    };
    let sample_radial = |p: egui::Pos2| -> Color32 {
        let d = p - resolved.center;
        let mut t = ((d.x / resolved.radii.x).powi(2) + (d.y / resolved.radii.y).powi(2)).sqrt();
        if resolved.repeating {
            let first = resolved.at[0];
            let last = *resolved.at.last().unwrap_or(&1.0);
            let span = last - first;
            if span > 1e-4 {
                t = (t - first).rem_euclid(span) + first;
            }
        }
        if t <= resolved.at[0] {
            return resolved.stops[0];
        }
        for i in 0..resolved.at.len() - 1 {
            let (t0, t1) = (resolved.at[i], resolved.at[i + 1]);
            if t <= t1 {
                let f = if (t1 - t0).abs() <= 1e-6 {
                    1.0
                } else {
                    ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
                };
                return resolved.stops[i].lerp_to_gamma(resolved.stops[i + 1], f);
            }
        }
        *resolved.stops.last().unwrap_or(&Color32::TRANSPARENT)
    };
    radial_masked_mesh(r, corners, mask, &resolved.at, sample_radial)
}

/// A parsed CSS `conic-gradient(...)` / `repeating-conic-gradient(...)`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ConicGradient {
    /// Starting angle in CSS degrees (`0deg` = top / 12 o'clock, clockwise).
    pub from_deg: f32,
    /// Optional custom property animated via `@keyframes` (`__spin(--spin)`).
    pub spin: Option<String>,
    /// Center as fractions of the box `[0..1, 0..1]`.
    pub center: [f32; 2],
    /// Colour stops at normalized fractions `0.0..=1.0` around the full circle.
    pub stops: Vec<(f32, Color32)>,
    pub repeating: bool,
}

fn parse_conic_stop_pos(tok: &str) -> Option<f32> {
    let t = tok.trim();
    if let Some(p) = t.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|v| v / 100.0);
    }
    if let Some(d) = css::strip_suffix_ignore_ascii_case(t, "deg") {
        return d.trim().parse::<f32>().ok().map(|v| v / 360.0);
    }
    if let Some(turn) = css::strip_suffix_ignore_ascii_case(t, "turn") {
        return turn.trim().parse::<f32>().ok();
    }
    if let Some(rad) = css::strip_suffix_ignore_ascii_case(t, "rad") {
        return rad
            .trim()
            .parse::<f32>()
            .ok()
            .map(|v| v / std::f32::consts::TAU);
    }
    if let Some(g) = css::strip_suffix_ignore_ascii_case(t, "grad") {
        return g.trim().parse::<f32>().ok().map(|v| v / 400.0);
    }
    (t == "0").then_some(0.0)
}

/// Parse a CSS `conic-gradient(...)` or `repeating-conic-gradient(...)`.
pub(crate) fn parse_conic(layer: &str) -> Option<ConicGradient> {
    let trimmed = layer.trim();
    let (repeating, inner) = if let Some(inner) = css::func_ci(trimmed, "conic-gradient") {
        (false, inner)
    } else {
        let inner = css::func_ci(trimmed, "repeating-conic-gradient")?;
        (true, inner)
    };
    let parts = css::split_top(inner, ',');
    let (head, raw_stops) = match parts.first() {
        Some(first) if css::colors_in(first).is_empty() => (first.trim(), &parts[1..]),
        _ => ("", &parts[..]),
    };
    let (from_part, at_part) = if let Some(at_idx) = css::find_ignore_ascii_case(head, "at ") {
        (head[..at_idx].trim(), head[at_idx + 3..].trim())
    } else {
        (head, "")
    };
    let mut from_deg = 0.0f32;
    let mut spin = None;
    if let Some(rest) = css::find_ignore_ascii_case(from_part, "from")
        .map(|i| from_part[i + 4..].trim())
        .filter(|s| !s.is_empty())
    {
        if let Some(name) = rest
            .strip_prefix("__spin(")
            .and_then(|s| s.strip_suffix(')'))
        {
            spin = Some(name.trim().to_string());
        } else if let Some(deg) = super::theme_gradient::angle(rest) {
            from_deg = deg;
        }
    }
    let (cx, cy) = super::theme_motion::parse_position(at_part).unwrap_or((0.5, 0.5));
    let mut colors = Vec::new();
    let mut given: Vec<Option<f32>> = Vec::new();
    for stop in raw_stops {
        let stop = stop.trim();
        let Some(color) = css::colors_in(stop).first().copied() else {
            continue;
        };
        let words = super::plugin_slots::css::words(stop);
        let mut positions: Vec<f32> = Vec::new();
        for tok in words.iter().skip(1) {
            if let Some(p) = parse_conic_stop_pos(tok) {
                positions.push(p);
            }
        }
        if positions.is_empty() {
            colors.push(color);
            given.push(None);
        } else {
            for p in positions {
                colors.push(color);
                given.push(Some(p));
            }
        }
    }
    if colors.len() < 2 {
        return None;
    }
    let at = stop_positions(&given);
    let stops: Vec<(f32, Color32)> = at.into_iter().zip(colors).collect();
    Some(ConicGradient {
        from_deg,
        spin,
        center: [cx, cy],
        stops,
        repeating,
    })
}

impl ConicGradient {
    fn color_at(&self, mut frac: f32) -> Color32 {
        let Some(&(first_t, first_c)) = self.stops.first() else {
            return Color32::TRANSPARENT;
        };
        let &(last_t, last_c) = self.stops.last().unwrap();
        if self.repeating {
            let span = last_t - first_t;
            if span > 1e-4 {
                frac = (frac - first_t).rem_euclid(span) + first_t;
            }
        }
        if frac <= first_t {
            return first_c;
        }
        if frac >= last_t {
            return last_c;
        }
        for pair in self.stops.windows(2) {
            let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
            if frac <= t1 {
                if (t1 - t0).abs() <= 1e-6 {
                    return c1;
                }
                let f = ((frac - t0) / (t1 - t0)).clamp(0.0, 1.0);
                return c0.lerp_to_gamma(c1, f);
            }
        }
        last_c
    }
}

/// Build a mesh for a `conic-gradient(...)` clipped to `corners` and optionally
/// modulated by a `radial-gradient(...)` `mask-image`.
pub(crate) fn conic_box_mesh(
    conic: &ConicGradient,
    from_deg: f32,
    r: Rect,
    corners: Option<egui::CornerRadius>,
    mask: Option<&RadialMask>,
) -> Option<egui::Mesh> {
    if conic.stops.is_empty() || r.width() <= 0.0 || r.height() <= 0.0 {
        return None;
    }
    const SEGMENTS: usize = 72;
    let c = egui::pos2(
        r.left() + r.width() * conic.center[0],
        r.top() + r.height() * conic.center[1],
    );
    // Angular sample points in [0.0, 1.0] combining a uniform sweep with every
    // stop (and both sides of any hard-edge duplicate stop).
    let mut angles: Vec<(f32, Color32)> = Vec::with_capacity(SEGMENTS + conic.stops.len() * 2 + 2);
    for i in 0..=SEGMENTS {
        let f = i as f32 / SEGMENTS as f32;
        angles.push((f, conic.color_at(f)));
    }
    for (idx, &(f, col)) in conic.stops.iter().enumerate() {
        if (0.0..=1.0).contains(&f) {
            // Hard stop: two consecutive stops at the exact same angle keep
            // left and right colours distinct on either side of the ray.
            let prev_same = idx > 0 && (conic.stops[idx - 1].0 - f).abs() <= 1e-5;
            if prev_same {
                angles.push((f + 1e-5, col));
            } else {
                angles.push((f, col));
            }
        }
    }
    angles.sort_by(|a, b| a.0.total_cmp(&b.0));
    angles.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6 && a.1 == b.1);

    let ray_dir = |frac: f32| -> egui::Vec2 {
        // CSS conic: 0deg points up (12 o'clock), increasing clockwise.
        let deg = from_deg + frac * 360.0 - 90.0;
        let rad = deg.to_radians();
        egui::vec2(rad.cos(), rad.sin())
    };
    let corners_pts = [
        r.left_top(),
        r.right_top(),
        r.left_bottom(),
        r.right_bottom(),
    ];
    let mut mesh = egui::Mesh::default();
    if let Some(m) = mask {
        let same_center = (m.center - c).length() < 0.5;
        let reach = corners_pts
            .iter()
            .map(|p| {
                let d = *p - m.center;
                ((d.x / m.radii.x).powi(2) + (d.y / m.radii.y).powi(2)).sqrt()
            })
            .fold(0.0f32, f32::max);
        let rings = m.rings_up_to(reach);
        for pair in rings.windows(2) {
            let (r0, r1) = (pair[0], pair[1]);
            let (a0, a1) = (m.alpha_at_t(r0), m.alpha_at_t(r1));
            if a0 <= 0.0 && a1 <= 0.0 {
                continue;
            }
            for seg in angles.windows(2) {
                let ((f0, col0), (f1, col1)) = (seg[0], seg[1]);
                let (d0, d1) = (ray_dir(f0), ray_dir(f1));
                let pt = |rad_t: f32, d: egui::Vec2| {
                    m.center + egui::vec2(d.x * m.radii.x, d.y * m.radii.y) * rad_t
                };
                let (p00, p10) = (pt(r0, d0), pt(r1, d0));
                let (p01, p11) = (pt(r0, d1), pt(r1, d1));
                let sample = |p: egui::Pos2, fallback: Color32| {
                    if same_center {
                        fallback
                    } else {
                        let v = p - c;
                        let deg = v.y.atan2(v.x).to_degrees() + 90.0 - from_deg;
                        conic.color_at(deg.rem_euclid(360.0) / 360.0)
                    }
                };
                let base = mesh.vertices.len() as u32;
                mesh.colored_vertex(p00, sample(p00, col0).gamma_multiply(a0));
                mesh.colored_vertex(p10, sample(p10, col0).gamma_multiply(a1));
                mesh.colored_vertex(p11, sample(p11, col1).gamma_multiply(a1));
                mesh.colored_vertex(p01, sample(p01, col1).gamma_multiply(a0));
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
            }
        }
    } else {
        let reach = corners_pts
            .iter()
            .map(|p| (*p - c).length())
            .fold(0.0f32, f32::max)
            + 1.0;
        for seg in angles.windows(2) {
            let ((f0, col0), (f1, col1)) = (seg[0], seg[1]);
            let p0 = c + ray_dir(f0) * reach;
            let p1 = c + ray_dir(f1) * reach;
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(c, col0.lerp_to_gamma(col1, 0.5));
            mesh.colored_vertex(p0, col0);
            mesh.colored_vertex(p1, col1);
            mesh.add_triangle(base, base + 1, base + 2);
        }
    }
    if mesh.vertices.is_empty() {
        return None;
    }
    Some(clip_mesh_rounded(
        &mesh,
        r,
        corners.unwrap_or(egui::CornerRadius::ZERO),
    ))
}

/// Build a mesh over `r` clipped to `corners`, modulated by `mask`, sampling
/// base colour via `color_at(p)`.
fn radial_masked_mesh(
    r: Rect,
    corners: Option<egui::CornerRadius>,
    mask: &RadialMask,
    extra_rings: &[f32],
    color_at: impl Fn(egui::Pos2) -> Color32,
) -> Option<egui::Mesh> {
    const SEGMENTS: usize = 64;
    let reach = [
        r.left_top(),
        r.right_top(),
        r.left_bottom(),
        r.right_bottom(),
    ]
    .iter()
    .map(|p| {
        let d = *p - mask.center;
        ((d.x / mask.radii.x).powi(2) + (d.y / mask.radii.y).powi(2)).sqrt()
    })
    .fold(0.0f32, f32::max);
    let mut rings = mask.rings_up_to(reach);
    for &t in extra_rings {
        if t > 0.0 && t < reach {
            rings.push(t);
        }
    }
    rings.sort_by(|a, b| a.total_cmp(b));
    rings.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let mut mesh = egui::Mesh::default();
    for pair in rings.windows(2) {
        let (r0, r1) = (pair[0], pair[1]);
        let (a0, a1) = (mask.alpha_at_t(r0), mask.alpha_at_t(r1));
        if a0 <= 0.0 && a1 <= 0.0 {
            continue;
        }
        let base = mesh.vertices.len() as u32;
        for s in 0..SEGMENTS {
            let a = s as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            let dir = egui::vec2(a.cos() * mask.radii.x, a.sin() * mask.radii.y);
            let p0 = mask.center + dir * r0;
            let p1 = mask.center + dir * r1;
            mesh.colored_vertex(p0, color_at(p0).gamma_multiply(a0));
            mesh.colored_vertex(p1, color_at(p1).gamma_multiply(a1));
        }
        for s in 0..SEGMENTS as u32 {
            let next = (s + 1) % SEGMENTS as u32;
            let i0 = base + s * 2;
            let i1 = base + next * 2;
            mesh.add_triangle(i0, i0 + 1, i1 + 1);
            mesh.add_triangle(i0, i1 + 1, i1);
        }
    }
    if mesh.vertices.is_empty() {
        return None;
    }
    Some(clip_mesh_rounded(
        &mesh,
        r,
        corners.unwrap_or(egui::CornerRadius::ZERO),
    ))
}

/// Solid fill modulated by a `radial-gradient(...)` `mask-image`.
pub(crate) fn radial_masked_fill_mesh(
    r: Rect,
    corners: Option<egui::CornerRadius>,
    color: Color32,
    mask: &RadialMask,
) -> Option<egui::Mesh> {
    if color.a() == 0 {
        return None;
    }
    radial_masked_mesh(r, corners, mask, &[], |_| color)
}

/// Linear gradient modulated by a `radial-gradient(...)` `mask-image`.
pub(crate) fn radial_masked_linear_mesh(
    r: Rect,
    corners: Option<egui::CornerRadius>,
    g: &super::theme_gradient::Angled,
    angle: f32,
    mask: &RadialMask,
) -> Option<egui::Mesh> {
    if g.stops.is_empty() || r.width() <= 0.0 || r.height() <= 0.0 {
        return None;
    }
    let rad = (angle - 90.0).to_radians();
    let dir = egui::vec2(rad.cos(), rad.sin());
    let len = r.width() * dir.x.abs() + r.height() * dir.y.abs();
    if len <= 1e-4 {
        return None;
    }
    let sized = super::theme_gradient::for_line(g, len);
    let c = r.center();
    radial_masked_mesh(r, corners, mask, &[], |p| {
        let proj = (p - c).dot(dir) / len + 0.5;
        super::theme_gradient::color_at(&sized, proj.clamp(0.0, 1.0))
    })
}

/// The ending shape's radii for a gradient centred at `c` in `r`.
fn radial_radii(r: Rect, c: egui::Pos2, ellipse: bool, size: RadialSize) -> egui::Vec2 {
    let near_far = |a: f32, b: f32| (a.abs().min(b.abs()), a.abs().max(b.abs()));
    let (dx_near, dx_far) = near_far(c.x - r.left(), r.right() - c.x);
    let (dy_near, dy_far) = near_far(c.y - r.top(), r.bottom() - c.y);
    let sides = match size {
        RadialSize::ClosestSide | RadialSize::ClosestCorner => egui::vec2(dx_near, dy_near),
        RadialSize::FarthestSide | RadialSize::FarthestCorner => egui::vec2(dx_far, dy_far),
    };
    let corner = matches!(size, RadialSize::ClosestCorner | RadialSize::FarthestCorner);
    let radii = match (ellipse, corner) {
        // An ellipse through the corner, in the sides' proportions.
        (true, true) => sides * std::f32::consts::SQRT_2,
        (true, false) => sides,
        (false, true) => egui::Vec2::splat(sides.length()),
        (false, false) => egui::Vec2::splat(match size {
            RadialSize::ClosestSide => dx_near.min(dy_near),
            _ => dx_far.max(dy_far),
        }),
    };
    radii.max(egui::Vec2::splat(0.5))
}

/// The largest radius, in points, a radial gradient's colour may end at to
/// be drawn as a dot.
const DOT_MAX: f32 = 12.0;

/// A radial gradient that is a dot: one colour ending at a length in `px`
/// of at most [`DOT_MAX`], then transparent.
fn radial_dot(layer: &str) -> Option<PageLayer> {
    let lower = layer.to_ascii_lowercase();
    let inner = lower.strip_prefix("radial-gradient(")?.strip_suffix(')')?;
    let parts = css::split_top(inner, ',');
    let (head, stops) = match parts.first() {
        Some(first) if css::colors_in(first).is_empty() => (Some(first.trim()), &parts[1..]),
        _ => (None, &parts[..]),
    };
    let [first, rest @ ..] = stops else {
        return None;
    };
    let (color, length) = first.trim().rsplit_once(' ')?;
    let radius = length
        .trim()
        .strip_suffix("px")?
        .trim()
        .parse::<f32>()
        .ok()?;
    let color = css::color(color.trim())?;
    let clear = |s: &str| css::colors_in(s).iter().all(|c| c.a() == 0);
    if !(0.0..=DOT_MAX).contains(&radius) || rest.is_empty() || !rest.iter().all(|s| clear(s)) {
        return None;
    }
    // `circle at 10% 20%`, or keywords in either order.
    let (x, y) = head
        .and_then(|h| h.split_once("at "))
        .and_then(|(_, at)| super::theme_motion::parse_position(at))
        .unwrap_or((0.5, 0.5));
    Some(PageLayer::Dot {
        at: [x, y],
        radius,
        color,
        tile: None,
    })
}

/// The `i`th of a box's `background-size` values (the list repeats), as a
/// tile in points when both lengths are in `px`.
fn tile_size(size: Option<&str>, i: usize) -> Option<[f32; 2]> {
    let list = css::split_top(size?, ',');
    let one = list.get(i % list.len().max(1))?;
    let px = |v: &str| v.strip_suffix("px")?.parse::<f32>().ok();
    let mut words = one.split_whitespace();
    let w = px(words.next()?)?;
    let h = words.next().map_or(Some(w), px)?;
    (w >= 1.0 && h >= 1.0).then_some([w, h])
}

pub(crate) type PageLayers = (Option<Color32>, Vec<PageLayer>);

/// The page's background colour and image layers, `var()`s resolved.
pub(crate) fn page_layers(o: &DomOverlay, vars: &BTreeMap<String, String>) -> PageLayers {
    let fill = o
        .page
        .background_color
        .as_deref()
        .and_then(|v| css::color(&css::resolve_vars(v, vars)));
    let Some(image) = o.page.background_image.as_deref() else {
        return (fill, Vec::new());
    };
    let value = css::resolve_vars(&super::theme_gradient::keep_spin(image, vars), vars);
    let size_resolved = o
        .page
        .background_size
        .as_deref()
        .map(|v| resolve_vars_cow(v, vars));
    let pos_resolved = o
        .page
        .background_position
        .as_deref()
        .map(|v| resolve_vars_cow(v, vars));
    let rep_resolved = o
        .page
        .background_repeat
        .as_deref()
        .map(|v| resolve_vars_cow(v, vars));
    let entry_at = |prop: Option<&str>, idx: usize| -> Option<String> {
        let list = css::split_top(prop?, ',');
        let item = list.get(idx % list.len().max(1))?.trim();
        (!item.is_empty()).then(|| item.to_string())
    };
    let layers = css::split_top(&value, ',')
        .iter()
        .enumerate()
        .filter_map(|(index, layer)| Some((index, page_layer(layer.trim())?)))
        .map(|(index, layer)| {
            let layer = sized(
                layer,
                index,
                size_resolved.as_deref(),
                pos_resolved.as_deref(),
            );
            match layer {
                PageLayer::Url(mut u) => {
                    u.size = entry_at(size_resolved.as_deref(), index);
                    u.position = entry_at(pos_resolved.as_deref(), index);
                    u.repeat = entry_at(rep_resolved.as_deref(), index);
                    PageLayer::Url(u)
                }
                other => other,
            }
        })
        .collect();
    (fill, layers)
}

fn page_layer(layer: &str) -> Option<PageLayer> {
    let lower = layer.to_ascii_lowercase();
    if let Some(url) = lower.find("url(").map(|i| &layer[i + 4..]) {
        let url = url
            .split(')')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        return css::safe_uri(url).then(|| {
            PageLayer::Url(PageUrl {
                url: url.to_string(),
                size: None,
                position: None,
                repeat: None,
            })
        });
    }
    if let Some(g) = super::theme_gradient::parse(layer) {
        return Some(PageLayer::Angled(g));
    }
    if let Some(c) = parse_conic(layer) {
        return Some(PageLayer::Conic(c));
    }
    if let Some(dot) = radial_dot(layer) {
        return Some(dot);
    }
    let colors = css::colors_in(layer);
    match colors.as_slice() {
        [] => None,
        [c] => Some(PageLayer::Color(*c)),
        _ if lower.starts_with("radial-gradient(")
            || lower.starts_with("-webkit-radial-gradient(")
            || lower.starts_with("repeating-radial-gradient(")
            || lower.starts_with("-webkit-repeating-radial-gradient(") =>
        {
            radial(layer)
        }
        _ => Some(PageLayer::Linear {
            horizontal: lower.contains("to right") || lower.contains("90deg"),
            stops: colors,
        }),
    }
}

/// Paint one parsed background layer over the page.
pub(crate) fn paint_layer(ui: &egui::Ui, r: Rect, layer: &PageLayer) {
    match layer {
        PageLayer::Url(u) => {
            super::plugin_slots::paint_url_background(
                ui,
                r,
                &u.url,
                u.size.as_deref(),
                u.position.as_deref(),
                u.repeat.as_deref(),
                egui::CornerRadius::ZERO,
            );
        }
        other => paint_layer_on(ui.painter(), r, other),
    }
}

/// [`paint_layer`] with `painter` (its clip); a picture is left out.
fn paint_layer_on(painter: &egui::Painter, r: Rect, layer: &PageLayer) {
    match layer {
        PageLayer::Url(_) => {}
        PageLayer::Color(c) => {
            painter.rect_filled(r, 0.0, *c);
        }
        PageLayer::Linear { stops, horizontal } => paint_linear(painter, r, stops, *horizontal),
        PageLayer::Angled(g) => {
            super::theme_gradient::paint(painter, r, None, g, g.angle, g.position);
        }
        PageLayer::Conic(c) => {
            if let Some(mesh) = conic_box_mesh(c, c.from_deg, r, None, None) {
                painter.add(mesh);
            }
        }
        PageLayer::Radial {
            center,
            stops,
            at,
            ellipse,
            size,
            extent,
            repeating,
            lengths,
        } => {
            let center = egui::pos2(
                r.left() + r.width() * center[0],
                r.top() + r.height() * center[1],
            );
            let radii = radial_extent(r, center, *ellipse, *size, *extent);
            paint_radial_full(
                painter,
                r,
                center,
                radii,
                stops,
                at,
                *repeating,
                lengths.as_deref(),
                None,
            );
        }
        PageLayer::Dot {
            at,
            radius,
            color,
            tile,
        } => paint_dots(painter, r, *at, *radius, *color, *tile),
    }
}

/// Whether `p` lies inside the rounded rectangle `(r, c)`.
fn point_in_rounded_rect(p: egui::Pos2, r: Rect, c: egui::CornerRadius) -> bool {
    if !r.contains(p) {
        return false;
    }
    if c == egui::CornerRadius::ZERO {
        return true;
    }
    let [nw, ne, se, sw] = clamped_radii(r, c);
    let ok = |rad: f32, cx: f32, cy: f32, zone: bool| {
        !zone || rad <= 0.0 || p.distance_sq(egui::pos2(cx, cy)) <= rad * rad
    };
    ok(
        nw,
        r.left() + nw,
        r.top() + nw,
        p.x < r.left() + nw && p.y < r.top() + nw,
    ) && ok(
        ne,
        r.right() - ne,
        r.top() + ne,
        p.x > r.right() - ne && p.y < r.top() + ne,
    ) && ok(
        se,
        r.right() - se,
        r.bottom() - se,
        p.x > r.right() - se && p.y > r.bottom() - se,
    ) && ok(
        sw,
        r.left() + sw,
        r.bottom() - sw,
        p.x < r.left() + sw && p.y > r.bottom() - sw,
    )
}

/// A dot once per tile over `r`, tiles from its top left corner.
fn paint_dots(
    painter: &egui::Painter,
    r: Rect,
    at: [f32; 2],
    radius: f32,
    color: Color32,
    tile: Option<[f32; 2]>,
) {
    paint_dots_rounded(painter, r, at, radius, color, tile, None);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DotMeshKey {
    r: [u32; 4],
    at: [u32; 2],
    radius: u32,
    tile: [u32; 2],
    clip_rounded: Option<([u32; 4], egui::CornerRadius)>,
    visible: [u32; 4],
}

const DOT_MESH_CACHE_CAP: usize = 32;
const RADIAL_MESH_CACHE_CAP: usize = 96;
const LINEAR_ROUNDED_MESH_CACHE_CAP: usize = 96;

#[derive(Clone, Copy, PartialEq, Eq)]
struct RadialMeshKey {
    r: [u32; 4],
    center: [u32; 2],
    radii: [u32; 2],
    corner: Option<egui::CornerRadius>,
    repeating: bool,
    stops_hash: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LinearRoundedMeshKey {
    r: [u32; 4],
    horizontal: bool,
    corner: egui::CornerRadius,
    stops_hash: u64,
}

fn hash_radial_stops(stops: &[Color32], at: &[f32], lengths: Option<&[Option<[f32; 2]>]>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    stops.len().hash(&mut h);
    for c in stops {
        c.to_array().hash(&mut h);
    }
    at.len().hash(&mut h);
    for a in at {
        a.to_bits().hash(&mut h);
    }
    if let Some(lens) = lengths {
        lens.len().hash(&mut h);
        for l in lens {
            l.map(|[a, b]| [a.to_bits(), b.to_bits()]).hash(&mut h);
        }
    }
    h.finish()
}

fn hash_linear_stops(stops: &[Color32]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    stops.len().hash(&mut h);
    for c in stops {
        c.to_array().hash(&mut h);
    }
    h.finish()
}

type DotMeshEntry = (DotMeshKey, Arc<egui::Mesh>);
type DotTintedEntry = (DotMeshKey, Color32, Arc<egui::Mesh>);
type RadialMeshEntry = (RadialMeshKey, Vec<Color32>, Vec<f32>, Arc<egui::Mesh>);
type LinearRoundedMeshEntry = (LinearRoundedMeshKey, Vec<Color32>, Arc<egui::Mesh>);

thread_local! {
    static DOT_MESH_CACHE: RefCell<Vec<DotMeshEntry>> =
        const { RefCell::new(Vec::new()) };
    static DOT_TINTED_CACHE: RefCell<Vec<DotTintedEntry>> =
        const { RefCell::new(Vec::new()) };
    static RADIAL_MESH_CACHE: RefCell<Vec<RadialMeshEntry>> =
        const { RefCell::new(Vec::new()) };
    static LINEAR_ROUNDED_MESH_CACHE: RefCell<Vec<LinearRoundedMeshEntry>> =
        const { RefCell::new(Vec::new()) };
}

/// [`paint_dots`] clipped to an optional rounded host outline so starfield
/// dots do not spill outside a rounded card or panel's corners.
fn paint_dots_rounded(
    painter: &egui::Painter,
    r: Rect,
    at: [f32; 2],
    radius: f32,
    color: Color32,
    tile: Option<[f32; 2]>,
    clip_rounded: Option<(Rect, egui::CornerRadius)>,
) {
    if color.a() == 0 || radius <= 0.0 {
        return;
    }
    let clip_box = clip_rounded.map_or(r, |(hr, _)| r.intersect(hr));
    let visible = painter.clip_rect().intersect(clip_box);
    if !visible.is_positive() {
        return;
    }
    let Some([w, h]) = tile else {
        let (w, h) = (r.width(), r.height());
        if w < 4.0 || h < 4.0 {
            return;
        }
        let c = egui::pos2(r.left() + w * at[0], r.top() + h * at[1]);
        if let Some((hr, cr)) = clip_rounded
            && cr != egui::CornerRadius::ZERO
            && !point_in_rounded_rect(c, hr, cr)
        {
            return;
        }
        painter
            .with_clip_rect(visible)
            .circle_filled(c, radius.max(0.5), color);
        return;
    };
    // A tile this small is a texture, not stars: nothing a dot would show.
    if w < 4.0 || h < 4.0 {
        return;
    }
    let rect_bits = |b: Rect| {
        [
            b.min.x.to_bits(),
            b.min.y.to_bits(),
            b.max.x.to_bits(),
            b.max.y.to_bits(),
        ]
    };
    let key = DotMeshKey {
        r: rect_bits(r),
        at: [at[0].to_bits(), at[1].to_bits()],
        radius: radius.to_bits(),
        tile: [w.to_bits(), h.to_bits()],
        clip_rounded: clip_rounded.map(|(hr, cr)| (rect_bits(hr), cr)),
        visible: rect_bits(visible),
    };
    let template = DOT_MESH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
            let entry = cache.remove(pos);
            let mesh = Arc::clone(&entry.1);
            cache.push(entry);
            return mesh;
        }
        let draw_r = radius.max(0.5);
        let outer_r = draw_r + 0.5;
        let segs: usize = if draw_r <= 1.25 {
            4
        } else if draw_r <= 2.5 {
            6
        } else if draw_r <= 8.0 {
            12
        } else {
            20
        };
        let mut unit = [(0.0_f32, 0.0_f32); 20];
        for (i, slot) in unit[..segs].iter_mut().enumerate() {
            let a = (i as f32) * std::f32::consts::TAU / (segs as f32);
            *slot = (a.cos(), a.sin());
        }
        let ox = w * at[0];
        let oy = h * at[1];
        let col_start = ((visible.left() - outer_r - r.left() - ox) / w)
            .floor()
            .max(0.0) as i32;
        let col_end = ((visible.right() + outer_r - r.left() - ox) / w)
            .ceil()
            .max(0.0) as i32;
        let row_start = ((visible.top() - outer_r - r.top() - oy) / h)
            .floor()
            .max(0.0) as i32;
        let row_end = ((visible.bottom() + outer_r - r.top() - oy) / h)
            .ceil()
            .max(0.0) as i32;
        let cols = (col_end - col_start + 1).max(0) as usize;
        let rows = (row_end - row_start + 1).max(0) as usize;
        let est = cols.saturating_mul(rows).min(8192);
        // Batch every visible dot of the tiled layer into a single template Mesh
        // (WHITE inner vertices, TRANSPARENT AA fringe) so animated color/alpha
        // frames recolor in-place without repeating trig or clipping.
        let mut mesh = egui::Mesh::default();
        mesh.vertices.reserve(est * (1 + segs * 2));
        mesh.indices.reserve(est * (segs * 9));
        let solid = Color32::WHITE;
        let clear = Color32::TRANSPARENT;
        let s = segs as u32;
        for row in row_start..=row_end {
            let y = r.top() + (row as f32) * h;
            if y >= r.bottom() {
                break;
            }
            let cy = y + oy;
            for col in col_start..=col_end {
                let x = r.left() + (col as f32) * w;
                if x >= r.right() {
                    break;
                }
                let c = egui::pos2(x + ox, cy);
                if let Some((hr, cr)) = clip_rounded
                    && cr != egui::CornerRadius::ZERO
                    && !point_in_rounded_rect(c, hr, cr)
                {
                    continue;
                }
                let center = mesh.vertices.len() as u32;
                mesh.colored_vertex(c, solid);
                let inner0 = center + 1;
                for &(ux, uy) in &unit[..segs] {
                    mesh.colored_vertex(egui::pos2(c.x + ux * draw_r, c.y + uy * draw_r), solid);
                }
                let outer0 = inner0 + s;
                for &(ux, uy) in &unit[..segs] {
                    mesh.colored_vertex(egui::pos2(c.x + ux * outer_r, c.y + uy * outer_r), clear);
                }
                for i in 0..s {
                    let next = (i + 1) % s;
                    mesh.add_triangle(center, inner0 + i, inner0 + next);
                    mesh.add_triangle(inner0 + i, outer0 + i, outer0 + next);
                    mesh.add_triangle(inner0 + i, outer0 + next, inner0 + next);
                }
            }
        }
        let arc = Arc::new(mesh);
        if cache.len() >= DOT_MESH_CACHE_CAP {
            cache.remove(0);
        }
        cache.push((key, Arc::clone(&arc)));
        arc
    });
    if !template.indices.is_empty() {
        if color == Color32::WHITE {
            painter
                .with_clip_rect(visible)
                .add(egui::Shape::Mesh(template));
            return;
        }
        let tinted = DOT_TINTED_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some(pos) = cache.iter().position(|(k, c, _)| *k == key && *c == color) {
                let entry = cache.remove(pos);
                let mesh = Arc::clone(&entry.2);
                cache.push(entry);
                return Some(mesh);
            }
            None
        });
        if let Some(mesh) = tinted {
            painter.with_clip_rect(visible).add(egui::Shape::Mesh(mesh));
            return;
        }
        let mut mesh = (*template).clone();
        for v in &mut mesh.vertices {
            if v.color != Color32::TRANSPARENT {
                v.color = color;
            }
        }
        let arc = Arc::new(mesh);
        DOT_TINTED_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= DOT_MESH_CACHE_CAP {
                cache.remove(0);
            }
            cache.push((key, color, Arc::clone(&arc)));
        });
        painter.with_clip_rect(visible).add(egui::Shape::Mesh(arc));
    }
}

fn paint_linear(painter: &egui::Painter, r: Rect, stops: &[Color32], horizontal: bool) {
    let mut mesh = egui::Mesh::default();
    let n = stops.len() - 1;
    for (i, c) in stops.iter().enumerate() {
        let t = i as f32 / n as f32;
        let (a, b) = if horizontal {
            let x = r.left() + r.width() * t;
            (egui::pos2(x, r.top()), egui::pos2(x, r.bottom()))
        } else {
            let y = r.top() + r.height() * t;
            (egui::pos2(r.left(), y), egui::pos2(r.right(), y))
        };
        mesh.colored_vertex(a, *c);
        mesh.colored_vertex(b, *c);
        if i > 0 {
            let k = (i as u32) * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    painter.add(mesh);
}

/// A linear gradient inside a rounded box: each band between two stops is
/// the rounded outline cut to the band, its vertices coloured by the
/// gradient, with a 1 px anti-aliasing outer fringe on rounded corners.
fn paint_linear_rounded(
    painter: &egui::Painter,
    r: Rect,
    stops: &[Color32],
    horizontal: bool,
    corners: egui::CornerRadius,
) {
    if stops.len() < 2 || r.width() <= 0.0 || r.height() <= 0.0 {
        return;
    }
    let key = LinearRoundedMeshKey {
        r: [
            r.min.x.to_bits(),
            r.min.y.to_bits(),
            r.max.x.to_bits(),
            r.max.y.to_bits(),
        ],
        horizontal,
        corner: corners,
        stops_hash: hash_linear_stops(stops),
    };
    let hit = LINEAR_ROUNDED_MESH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(pos) = cache
            .iter()
            .position(|(k, s, _)| *k == key && s.as_slice() == stops)
        {
            let entry = cache.remove(pos);
            let mesh = Arc::clone(&entry.2);
            cache.push(entry);
            return Some(mesh);
        }
        None
    });
    if let Some(mesh) = hit {
        painter.add(egui::Shape::Mesh(mesh));
        return;
    }
    let half_aa = if corners == egui::CornerRadius::ZERO {
        0.0
    } else {
        0.5_f32.min(r.width() * 0.25).min(r.height() * 0.25)
    };
    let outline = if half_aa > 0.0 {
        rounded_outline_inset(r, corners, half_aa)
    } else {
        rounded_outline(r, corners)
    };
    let (lo, len) = if horizontal {
        (r.left(), r.width())
    } else {
        (r.top(), r.height())
    };
    let along = |p: egui::Pos2| if horizontal { p.x } else { p.y };
    let n = stops.len() - 1;
    let color_at = |v: f32| {
        let k = ((v - lo) / len).clamp(0.0, 1.0) * n as f32;
        let i = (k.floor() as usize).min(n - 1);
        stops[i].lerp_to_gamma(stops[i + 1], k - i as f32)
    };
    let mut mesh = egui::Mesh::default();
    let mut scratch = Vec::with_capacity(outline.len() + 4);
    let mut poly = Vec::with_capacity(outline.len() + 4);
    for band in 0..n {
        let (a, b) = (
            lo + len * band as f32 / n as f32,
            lo + len * (band + 1) as f32 / n as f32,
        );
        clip_band_into(&outline, along, a, b, &mut scratch, &mut poly);
        if poly.len() < 3 {
            continue;
        }
        let first = mesh.vertices.len() as u32;
        for p in &poly {
            mesh.colored_vertex(*p, color_at(along(*p)));
        }
        for i in 1..poly.len() as u32 - 1 {
            mesh.add_triangle(first, first + i, first + i + 1);
        }
    }
    if half_aa > 0.0 && outline.len() >= 3 {
        let offsets = outward_feather_offsets(&outline, half_aa * 2.0);
        let mut splits: Vec<f32> = Vec::with_capacity(n + 2);
        let m = outline.len();
        for i in 0..m {
            let j = (i + 1) % m;
            let (p0, p1) = (outline[i], outline[j]);
            let (o0, o1) = (offsets[i], offsets[j]);
            let (v0, v1) = (along(p0), along(p1));
            let dv = v1 - v0;
            splits.clear();
            splits.push(0.0);
            if dv.abs() > 1e-6 {
                let (vmin, vmax) = (v0.min(v1), v0.max(v1));
                for band in 1..n {
                    let s = lo + len * band as f32 / n as f32;
                    if s > vmin && s < vmax {
                        let u = (s - v0) / dv;
                        if u > 1e-5 && u < 1.0 - 1e-5 {
                            splits.push(u);
                        }
                    }
                }
            }
            splits.push(1.0);
            splits.sort_by(f32::total_cmp);
            for pair in splits.windows(2) {
                let (ua, ub) = (pair[0], pair[1]);
                if ub - ua < 1e-6 {
                    continue;
                }
                let pa = p0.lerp(p1, ua);
                let pb = p0.lerp(p1, ub);
                let ca = color_at(v0 + dv * ua);
                let cb = color_at(v0 + dv * ub);
                if ca.a() == 0 && cb.a() == 0 {
                    continue;
                }
                let oa = o0 + (o1 - o0) * ua;
                let ob = o0 + (o1 - o0) * ub;
                let base = mesh.vertices.len() as u32;
                mesh.colored_vertex(pa, ca);
                mesh.colored_vertex(pb, cb);
                mesh.colored_vertex(pb + ob, Color32::TRANSPARENT);
                mesh.colored_vertex(pa + oa, Color32::TRANSPARENT);
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
            }
        }
    }
    let arc = Arc::new(mesh);
    LINEAR_ROUNDED_MESH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= LINEAR_ROUNDED_MESH_CACHE_CAP {
            cache.remove(0);
        }
        cache.push((key, stops.to_vec(), Arc::clone(&arc)));
    });
    painter.add(egui::Shape::Mesh(arc));
}

/// `poly` (convex) cut to `a <= along(p) <= b`, reusing `scratch` and `out`.
pub(super) fn clip_band_into(
    poly: &[egui::Pos2],
    along: impl Fn(egui::Pos2) -> f32,
    a: f32,
    b: f32,
    scratch: &mut Vec<egui::Pos2>,
    out: &mut Vec<egui::Pos2>,
) {
    scratch.clear();
    out.clear();
    let n = poly.len();
    if n == 0 {
        return;
    }
    for i in 0..n {
        let p = poly[i];
        let q = poly[(i + 1) % n];
        let (ap, aq) = (along(p), along(q));
        let (pk, qk) = (ap >= a, aq >= a);
        if pk {
            scratch.push(p);
        }
        if pk != qk {
            let t = (a - ap) / (aq - ap);
            scratch.push(p + (q - p) * t);
        }
    }
    let m = scratch.len();
    if m == 0 {
        return;
    }
    for i in 0..m {
        let p = scratch[i];
        let q = scratch[(i + 1) % m];
        let (ap, aq) = (along(p), along(q));
        let (pk, qk) = (ap <= b, aq <= b);
        if pk {
            out.push(p);
        }
        if pk != qk {
            let t = (b - ap) / (aq - ap);
            out.push(p + (q - p) * t);
        }
    }
}

/// `poly` (convex) cut to `a <= along(p) <= b`.
#[cfg(test)]
pub(super) fn clip_band(
    poly: &[egui::Pos2],
    along: impl Fn(egui::Pos2) -> f32,
    a: f32,
    b: f32,
) -> Vec<egui::Pos2> {
    let mut scratch = Vec::with_capacity(poly.len() + 2);
    let mut out = Vec::with_capacity(poly.len() + 2);
    clip_band_into(poly, along, a, b, &mut scratch, &mut out);
    out
}

/// CSS proportional corner radius clamping so adjacent radii never overlap.
fn clamped_radii(r: Rect, c: egui::CornerRadius) -> [f32; 4] {
    let (w, h) = (r.width().max(0.0), r.height().max(0.0));
    let mut rad = [
        f32::from(c.nw),
        f32::from(c.ne),
        f32::from(c.se),
        f32::from(c.sw),
    ];
    let mut scale = 1.0_f32;
    for &(sum, span) in &[
        (rad[0] + rad[1], w),
        (rad[2] + rad[3], w),
        (rad[0] + rad[3], h),
        (rad[1] + rad[2], h),
    ] {
        if sum > span && sum > 0.0 {
            scale = scale.min(span / sum);
        }
    }
    for v in &mut rad {
        *v *= scale;
    }
    rad
}

fn rounded_outline_radii(r: Rect, rad: [f32; 4]) -> Vec<egui::Pos2> {
    let mut out = Vec::new();
    let mut push_dedup = |p: egui::Pos2| {
        if out
            .last()
            .is_none_or(|prev: &egui::Pos2| prev.distance_sq(p) >= 1e-6)
        {
            out.push(p);
        }
    };
    let mut arc = |centre: egui::Pos2, radius: f32, from: f32| {
        if radius < 0.5 {
            push_dedup(centre);
            return;
        }
        let steps = ((radius * 0.75).ceil() as u32).clamp(12, 32);
        for i in 0..=steps {
            let a = (from + 90.0 * i as f32 / steps as f32).to_radians();
            push_dedup(centre + egui::vec2(a.cos(), a.sin()) * radius);
        }
    };
    arc(r.left_top() + egui::vec2(rad[0], rad[0]), rad[0], 180.0);
    arc(r.right_top() + egui::vec2(-rad[1], rad[1]), rad[1], 270.0);
    arc(r.right_bottom() + egui::vec2(-rad[2], -rad[2]), rad[2], 0.0);
    arc(r.left_bottom() + egui::vec2(rad[3], -rad[3]), rad[3], 90.0);
    if out.len() > 1 && out.last().unwrap().distance_sq(out[0]) < 1e-6 {
        out.pop();
    }
    out
}

/// A rounded rectangle's outline as points, clockwise from the top left, with
/// radius-adaptive curve smoothness (`12..=32` segments per rounded corner).
pub(super) fn rounded_outline(r: Rect, c: egui::CornerRadius) -> Vec<egui::Pos2> {
    rounded_outline_radii(r, clamped_radii(r, c))
}

/// A rounded rectangle's outline inset by `inset` logical pixels so an outer
/// `2 * inset` anti-aliasing fringe centers cleanly on the mathematical edge.
pub(super) fn rounded_outline_inset(r: Rect, c: egui::CornerRadius, inset: f32) -> Vec<egui::Pos2> {
    if inset <= 0.0 || !r.is_positive() {
        return rounded_outline(r, c);
    }
    let inset = inset.min(r.width() * 0.49).min(r.height() * 0.49);
    let mut rad = clamped_radii(r, c);
    for v in &mut rad {
        *v = (*v - inset).max(0.0);
    }
    rounded_outline_radii(r.shrink(inset), rad)
}

/// Mitered outward feather offset vectors for each vertex of a clockwise
/// screen-space convex polygon `outline` extruded by `feather` logical pixels.
pub(super) fn outward_feather_offsets(outline: &[egui::Pos2], feather: f32) -> Vec<egui::Vec2> {
    let n = outline.len();
    if n < 3 || feather <= 0.0 {
        return vec![egui::Vec2::ZERO; n];
    }
    let edge_normal = |a: egui::Pos2, b: egui::Pos2| -> egui::Vec2 {
        let d = b - a;
        let len = d.length();
        if len <= 1e-6 {
            egui::Vec2::ZERO
        } else {
            // Clockwise in screen space (+x right, +y down): outward is (+dy, -dx).
            egui::vec2(d.y / len, -d.x / len)
        }
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let prev = outline[(i + n - 1) % n];
        let cur = outline[i];
        let next = outline[(i + 1) % n];
        let n0 = edge_normal(prev, cur);
        let n1 = edge_normal(cur, next);
        let sum = n0 + n1;
        if sum.length_sq() <= 1e-8 {
            out.push(if n1.length_sq() > 0.0 { n1 } else { n0 } * feather);
        } else {
            let denom = (1.0 + n0.dot(n1)).max(0.25);
            out.push(sum * (feather / denom));
        }
    }
    out
}

/// Paint a radial or repeating radial gradient inside optional rounded corners.
#[allow(clippy::too_many_arguments)]
fn paint_radial_full(
    painter: &egui::Painter,
    r: Rect,
    center: egui::Pos2,
    radii: egui::Vec2,
    stops: &[Color32],
    at: &[f32],
    repeating: bool,
    lengths: Option<&[Option<[f32; 2]>]>,
    corner: Option<egui::CornerRadius>,
) {
    let key = RadialMeshKey {
        r: [
            r.min.x.to_bits(),
            r.min.y.to_bits(),
            r.max.x.to_bits(),
            r.max.y.to_bits(),
        ],
        center: [center.x.to_bits(), center.y.to_bits()],
        radii: [radii.x.to_bits(), radii.y.to_bits()],
        corner,
        repeating,
        stops_hash: hash_radial_stops(stops, at, lengths),
    };
    let hit = if lengths.is_none() {
        RADIAL_MESH_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some(pos) = cache
                .iter()
                .position(|(k, s, a, _)| *k == key && s.as_slice() == stops && a.as_slice() == at)
            {
                let entry = cache.remove(pos);
                let mesh = Arc::clone(&entry.3);
                cache.push(entry);
                return Some(mesh);
            }
            None
        })
    } else {
        None
    };
    if let Some(mesh) = hit {
        let clip = painter.clip_rect().intersect(r);
        painter.with_clip_rect(clip).add(egui::Shape::Mesh(mesh));
        return;
    }
    if let Some(mesh) = radial_mesh_full(r, center, radii, stops, at, repeating, lengths, corner) {
        let clip = painter.clip_rect().intersect(r);
        if lengths.is_none() {
            let arc = Arc::new(mesh);
            RADIAL_MESH_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if cache.len() >= RADIAL_MESH_CACHE_CAP {
                    cache.remove(0);
                }
                cache.push((key, stops.to_vec(), at.to_vec(), Arc::clone(&arc)));
            });
            painter.with_clip_rect(clip).add(egui::Shape::Mesh(arc));
        } else {
            painter.with_clip_rect(clip).add(mesh);
        }
    }
}

#[cfg(test)]
fn radial_mesh(
    r: Rect,
    center: egui::Pos2,
    radii: egui::Vec2,
    stops: &[Color32],
    at: &[f32],
    corner: Option<egui::CornerRadius>,
) -> Option<egui::Mesh> {
    radial_mesh_full(r, center, radii, stops, at, false, None, corner)
}

/// A radial or repeating radial gradient as a mesh: rings at its stops round
/// `center`, `radii` the ending shape (an ellipse), each stop at its place
/// along the ray (supporting length stops and repeating cycles); past the last
/// stop its colour goes on to the box's corners. With `corner`, it is clipped
/// with a 1 px anti-aliasing outer fringe.
#[allow(clippy::too_many_arguments)]
fn radial_mesh_full(
    r: Rect,
    center: egui::Pos2,
    radii: egui::Vec2,
    stops: &[Color32],
    at: &[f32],
    repeating: bool,
    lengths: Option<&[Option<[f32; 2]>]>,
    corner: Option<egui::CornerRadius>,
) -> Option<egui::Mesh> {
    const SEGMENTS: u32 = 64;
    const MAX_REPEAT_CYCLES: i32 = 128;
    if stops.is_empty() || radii.x <= 0.0 || radii.y <= 0.0 {
        return None;
    }
    // The farthest corner in units of the ending shape.
    let reach = [
        r.left_top(),
        r.right_top(),
        r.left_bottom(),
        r.right_bottom(),
    ]
    .iter()
    .map(|p| {
        let d = *p - center;
        ((d.x / radii.x).powi(2) + (d.y / radii.y).powi(2)).sqrt()
    })
    .fold(0.0, f32::max);
    // Resolve length stops (`px`, `em`, `rem`, `calc(...)`) against the ending
    // shape ray; fall back to `at` or even spacing for legacy previews.
    let resolved_storage;
    let resolved_at: &[f32] = if let Some(lens) = lengths
        && lens.len() == stops.len()
    {
        let ref_len = radii.x.max(0.5);
        let given: Vec<Option<f32>> = lens
            .iter()
            .map(|spec| spec.map(|[px, frac]| px / ref_len + frac))
            .collect();
        resolved_storage = stop_positions(&given);
        &resolved_storage
    } else if at.len() == stops.len() {
        at
    } else {
        resolved_storage = stop_positions(&vec![None; stops.len()]);
        &resolved_storage
    };
    let mut rings: Vec<(f32, Color32)> = if repeating && stops.len() >= 2 {
        let first_pos = resolved_at[0];
        let last_pos = *resolved_at.last().unwrap();
        let period = last_pos - first_pos;
        if period > 1e-4 {
            let k_start = if first_pos > 0.0 {
                -((first_pos / period).ceil() as i32)
            } else {
                0
            };
            let mut raw = Vec::new();
            let mut cycles = 0i32;
            let mut k = k_start;
            while cycles < MAX_REPEAT_CYCLES {
                let offset = k as f32 * period;
                if first_pos + offset > reach + 0.01 {
                    break;
                }
                for (c, p) in stops.iter().zip(resolved_at.iter()) {
                    raw.push((p + offset, *c));
                }
                k += 1;
                cycles += 1;
            }
            // Clip negative-radius samples to r = 0 with exact color at center.
            let mut clipped = Vec::with_capacity(raw.len() + 1);
            for idx in 0..raw.len() {
                let (p, c) = raw[idx];
                if p >= 0.0 {
                    if clipped.is_empty() && idx > 0 {
                        let (p0, c0) = raw[idx - 1];
                        if p0 < 0.0 && (p - p0).abs() > 1e-6 {
                            let t = (-p0 / (p - p0)).clamp(0.0, 1.0);
                            clipped.push((0.0, c0.lerp_to_gamma(c, t)));
                        }
                    }
                    clipped.push((p, c));
                }
            }
            if clipped.is_empty() {
                stops
                    .iter()
                    .zip(resolved_at.iter())
                    .map(|(c, p)| (p.max(0.0), *c))
                    .collect()
            } else {
                clipped
            }
        } else {
            stops
                .iter()
                .zip(resolved_at.iter())
                .map(|(c, p)| (p.max(0.0), *c))
                .collect()
        }
    } else {
        stops
            .iter()
            .zip(resolved_at.iter())
            .map(|(c, p)| (p.max(0.0), *c))
            .collect()
    };
    if let Some(&(last, color)) = rings.last()
        && last < reach
    {
        rings.push((reach + 0.01, color));
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, rings[0].1);
    let mut count = 0u32;
    // The first colour fills out to its stop when that is past the centre.
    let first = usize::from(rings[0].0 <= 0.0);
    for &(scale, color) in &rings[first..] {
        for s in 0..SEGMENTS {
            let a = s as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            let p = center + egui::vec2(a.cos() * radii.x, a.sin() * radii.y) * scale;
            mesh.colored_vertex(p, color);
        }
        count += 1;
    }
    if count == 0 {
        return None;
    }
    for s in 0..SEGMENTS {
        let next = (s + 1) % SEGMENTS;
        mesh.add_triangle(0, 1 + s, 1 + next);
    }
    for ring in 1..count {
        let base = 1 + (ring - 1) * SEGMENTS;
        let outer = base + SEGMENTS;
        for s in 0..SEGMENTS {
            let next = (s + 1) % SEGMENTS;
            mesh.add_triangle(base + s, outer + s, outer + next);
            mesh.add_triangle(base + s, outer + next, base + next);
        }
    }
    Some(match corner {
        Some(corner) => clip_mesh_rounded(&mesh, r, corner),
        None => mesh,
    })
}

/// `mesh` cut to the convex `outline` (clockwise on screen), colours and UVs
/// interpolated along cut edges. Triangles wholly inside are kept as they are.
pub(super) fn clip_mesh(mesh: &egui::Mesh, outline: &[egui::Pos2]) -> egui::Mesh {
    clip_mesh_inner(mesh, outline, None)
}

/// Like [`clip_mesh`], also emitting a 1 px anti-aliasing outer fringe strip
/// (alpha 0 at outer boundary, preserving inner color and UV) along every
/// clipped polygon edge that sits on `outline`.
fn clip_mesh_with_aa(
    mesh: &egui::Mesh,
    outline: &[egui::Pos2],
    offsets: &[egui::Vec2],
) -> egui::Mesh {
    clip_mesh_inner(mesh, outline, Some(offsets))
}

fn clip_mesh_inner(
    mesh: &egui::Mesh,
    outline: &[egui::Pos2],
    aa_offsets: Option<&[egui::Vec2]>,
) -> egui::Mesh {
    let side = |p: egui::Pos2, a: egui::Pos2, b: egui::Pos2| {
        let (edge, to) = (b - a, p - a);
        edge.x * to.y - edge.y * to.x
    };
    struct Edge {
        a: egui::Pos2,
        b: egui::Pos2,
        oa: egui::Vec2,
        ob: egui::Vec2,
        dir: egui::Vec2,
        normal: egui::Vec2,
        len: f32,
    }
    // Pre-filter degenerate edges once and compute the outline's AABB so
    // triangles wholly outside the box are rejected without clipping.
    let mut edges: Vec<Edge> = Vec::with_capacity(outline.len());
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let n_out = outline.len();
    for (i, &a) in outline.iter().enumerate() {
        min_x = min_x.min(a.x);
        min_y = min_y.min(a.y);
        max_x = max_x.max(a.x);
        max_y = max_y.max(a.y);
        let j = (i + 1) % n_out;
        let b = outline[j];
        let d = b - a;
        let len = d.length();
        if len > 0.01 {
            let dir = d / len;
            let normal = egui::vec2(dir.y, -dir.x);
            let (oa, ob) = aa_offsets.map_or((egui::Vec2::ZERO, egui::Vec2::ZERO), |offs| {
                (offs[i], offs[j])
            });
            edges.push(Edge {
                a,
                b,
                oa,
                ob,
                dir,
                normal,
                len,
            });
        }
    }
    if edges.is_empty() {
        return egui::Mesh::with_texture(mesh.texture_id);
    }
    let with_aa = aa_offsets.is_some();
    let inside: Vec<bool> = mesh
        .vertices
        .iter()
        .map(|v| {
            v.pos.x >= min_x
                && v.pos.x <= max_x
                && v.pos.y >= min_y
                && v.pos.y <= max_y
                && edges.iter().all(|e| {
                    let s = side(v.pos, e.a, e.b);
                    if with_aa { s > 0.02 * e.len } else { s >= 0.0 }
                })
        })
        .collect();
    let mut out = egui::Mesh::with_texture(mesh.texture_id);
    let mut kept: Vec<Option<u32>> = vec![None; mesh.vertices.len()];
    // Reuse polygon clip buffers across every triangle and edge instead of
    // allocating a new `Vec` per `(triangle, outline_edge)` pair.
    let mut poly: Vec<(egui::Pos2, egui::Pos2, Color32)> = Vec::with_capacity(16);
    let mut cut: Vec<(egui::Pos2, egui::Pos2, Color32)> = Vec::with_capacity(16);
    let mut touched: Vec<usize> = Vec::with_capacity(8);
    for tri in mesh.indices.as_chunks::<3>().0 {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ids.iter().all(|&i| inside[i]) {
            for &i in &ids {
                let at = *kept[i].get_or_insert_with(|| {
                    out.vertices.push(mesh.vertices[i]);
                    out.vertices.len() as u32 - 1
                });
                out.indices.push(at);
            }
            continue;
        }
        let v0 = mesh.vertices[ids[0]];
        let v1 = mesh.vertices[ids[1]];
        let v2 = mesh.vertices[ids[2]];
        if (v0.pos.x < min_x && v1.pos.x < min_x && v2.pos.x < min_x)
            || (v0.pos.x > max_x && v1.pos.x > max_x && v2.pos.x > max_x)
            || (v0.pos.y < min_y && v1.pos.y < min_y && v2.pos.y < min_y)
            || (v0.pos.y > max_y && v1.pos.y > max_y && v2.pos.y > max_y)
        {
            continue;
        }
        poly.clear();
        poly.push((v0.pos, v0.uv, v0.color));
        poly.push((v1.pos, v1.uv, v1.color));
        poly.push((v2.pos, v2.uv, v2.color));
        touched.clear();
        for (edge_idx, e) in edges.iter().enumerate() {
            let mut all_in = true;
            let mut any_in = false;
            let mut near_edge = false;
            for &(p, _, _) in &poly {
                let s = side(p, e.a, e.b);
                if s >= 0.0 {
                    any_in = true;
                    if with_aa && s <= 0.02 * e.len {
                        near_edge = true;
                    }
                } else {
                    all_in = false;
                    near_edge = true;
                }
            }
            if with_aa && near_edge {
                touched.push(edge_idx);
            }
            if all_in {
                continue;
            }
            if !any_in {
                poly.clear();
                break;
            }
            cut.clear();
            let n = poly.len();
            for i in 0..n {
                let (p, puv, pc) = poly[i];
                let (q, quv, qc) = poly[(i + 1) % n];
                let (ps, qs) = (side(p, e.a, e.b), side(q, e.a, e.b));
                if ps >= 0.0 {
                    cut.push((p, puv, pc));
                }
                if (ps >= 0.0) != (qs >= 0.0) {
                    let t = ps / (ps - qs);
                    cut.push((
                        p + (q - p) * t,
                        puv + (quv - puv) * t,
                        pc.lerp_to_gamma(qc, t),
                    ));
                }
            }
            std::mem::swap(&mut poly, &mut cut);
            if poly.is_empty() {
                break;
            }
        }
        if poly.len() < 3 {
            continue;
        }
        let first = out.vertices.len() as u32;
        for &(pos, uv, color) in &poly {
            out.vertices.push(egui::epaint::Vertex { pos, uv, color });
        }
        for i in 1..poly.len() as u32 - 1 {
            out.add_triangle(first, first + i, first + i + 1);
        }
        if with_aa && !touched.is_empty() {
            let pn = poly.len();
            for i in 0..pn {
                let (p, puv, pc) = poly[i];
                let (q, quv, qc) = poly[(i + 1) % pn];
                if (pc.a() == 0 && qc.a() == 0) || p.distance_sq(q) <= 1e-6 {
                    continue;
                }
                for &edge_idx in &touched {
                    let e = &edges[edge_idx];
                    if (p - e.a).dot(e.normal).abs() > 0.02 || (q - e.a).dot(e.normal).abs() > 0.02
                    {
                        continue;
                    }
                    let pp = (p - e.a).dot(e.dir);
                    let pq = (q - e.a).dot(e.dir);
                    if pp < -0.02
                        || pp > e.len + 0.02
                        || pq < -0.02
                        || pq > e.len + 0.02
                        || (pp - pq).abs() <= 1e-4
                    {
                        continue;
                    }
                    let tp = (pp / e.len).clamp(0.0, 1.0);
                    let tq = (pq / e.len).clamp(0.0, 1.0);
                    let op = e.oa + (e.ob - e.oa) * tp;
                    let oq = e.oa + (e.ob - e.oa) * tq;
                    let base = out.vertices.len() as u32;
                    out.vertices.push(egui::epaint::Vertex {
                        pos: p,
                        uv: puv,
                        color: pc,
                    });
                    out.vertices.push(egui::epaint::Vertex {
                        pos: q,
                        uv: quv,
                        color: qc,
                    });
                    out.vertices.push(egui::epaint::Vertex {
                        pos: q + oq,
                        uv: quv,
                        color: Color32::TRANSPARENT,
                    });
                    out.vertices.push(egui::epaint::Vertex {
                        pos: p + op,
                        uv: puv,
                        color: Color32::TRANSPARENT,
                    });
                    out.add_triangle(base, base + 1, base + 2);
                    out.add_triangle(base, base + 2, base + 3);
                    break;
                }
            }
        }
    }
    out
}

// ---- Fonts --------------------------------------------------------------------

/// The page's font: the one a theme gives the document (`html`, `body`,
/// `#wimp`), else the one it gives TIDAL's text, read from the text role's
/// stand-in (`span.wave-text-body-medium`). Tidal TUI sets its monospace
/// only on elements (`[class*="wave-text"]`, `[class*="Text"]`, `button`),
/// which in TIDAL is every word on the page.
pub(crate) fn page_font_family(o: &DomOverlay) -> Option<&str> {
    o.page.font_family.as_deref().or_else(|| {
        o.hosts
            .get(dom_anchors::keys::THEME_TEXT)?
            .style
            .font_family
            .as_deref()
    })
}

/// Load the fonts plugins declared (custom-fonts) off the UI thread and
/// install them once per change; put the user's fonts back when they go.
/// The fonts of plugin windows' pages (their `@font-face` rules, an icon
/// font a linked sheet declares, the families their elements name) are
/// loaded with them: every window draws with the same fonts. Called by the
/// app's pass and by each plugin window's.
pub(crate) fn fonts_tick(ctx: &egui::Context) {
    let installed = crate::theme::plugin_families(ctx);
    with(|s| {
        if let Some((names, element_fonts)) = s.fonts_next.take() {
            s.font_names = names;
            s.element_fonts = element_fonts;
        }
        // Families this context's fonts were never given, or lost: a
        // window made again (compact mode, the title bar setting, back
        // from the tray) is a new context holding only the app's fonts.
        // They are loaded and installed again; until then plugin text is
        // drawn in the app's face.
        if !s.font_names.iter().all(|n| installed.contains(n)) {
            s.fonts_key = None;
            s.font_names.clear();
            s.element_fonts.clear();
        }
    });
    let done = with(|s| {
        if let Some(rx) = &s.fonts_loading
            && let Ok(result) = rx.try_recv()
        {
            s.fonts_loading = None;
            return Some(result);
        }
        // The `font-family` values plugin elements carry, read once per
        // overlay version and kept while Luna runs: elements that come and
        // go (radiant-lyrics' lines) must not reload the fonts each time; a
        // family is loaded once, when it is first named.
        // The open plugin windows' pages, as of their overlay versions.
        let pages: Vec<Arc<DomOverlay>> =
            PAGES.with(|p| p.borrow().iter().map(|(_, o)| o.clone()).collect());
        let version = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            s.overlay.version.hash(&mut h);
            for p in &pages {
                p.version.hash(&mut h);
            }
            if pages.is_empty() {
                s.overlay.version
            } else {
                h.finish()
            }
        };
        let has_host_label_fonts = s.overlay.hosts.values().any(|h| {
            [h.before.as_ref(), h.after.as_ref()]
                .into_iter()
                .flatten()
                .any(|p| {
                    p.content.as_deref().is_some_and(|c| !c.trim().is_empty())
                        && (p.font_family.is_some() || h.style.font_family.is_some())
                })
        });
        let elements = match &s.element_families {
            Some((v, list)) if *v == version => list.clone(),
            prev if s.overlay.injected.is_empty() && pages.is_empty() && !has_host_label_fonts => {
                let list = prev
                    .as_ref()
                    .map(|(_, list)| list.clone())
                    .unwrap_or_else(|| Arc::new(Vec::new()));
                s.element_families = Some((version, list.clone()));
                list
            }
            _ => {
                fn walk(
                    n: &crate::luna::dom::VNode,
                    seen: &mut std::collections::BTreeSet<String>,
                ) {
                    if let Some(f) = n.style.font_family.as_deref() {
                        seen.insert(f.trim().to_string());
                    } else if n.tag == "button" {
                        // The browser's own font for buttons.
                        seen.insert(super::plugin_slots::BUTTON_FONT.to_string());
                    }
                    for c in &n.children {
                        walk(c, seen);
                    }
                }
                let mut seen: std::collections::BTreeSet<String> = s
                    .element_families
                    .as_ref()
                    .map(|(_, list)| list.iter().cloned().collect())
                    .unwrap_or_default();
                for i in s
                    .overlay
                    .injected
                    .iter()
                    .chain(pages.iter().flat_map(|p| &p.injected))
                {
                    for n in &i.nodes {
                        walk(n, &mut seen);
                    }
                }
                for h in s.overlay.hosts.values() {
                    for p in [h.before.as_ref(), h.after.as_ref()].into_iter().flatten() {
                        if p.content.as_deref().is_some_and(|c| !c.trim().is_empty())
                            && let Some(raw) =
                                p.font_family.as_deref().or(h.style.font_family.as_deref())
                        {
                            let resolved = css::resolve_vars(raw, &s.vars);
                            let clean = resolved.trim().trim_end_matches("!important").trim();
                            if !clean.is_empty() && !clean.eq_ignore_ascii_case("inherit") {
                                seen.insert(clean.to_string());
                            }
                        }
                    }
                }
                let list = Arc::new(seen.into_iter().collect::<Vec<_>>());
                s.element_families = Some((version, list.clone()));
                list
            }
        };
        // MUI's font, once a plugin's settings in `@luna/ui`'s look were
        // drawn.
        let elements = if super::luna_settings::font_wanted()
            && !elements.iter().any(|e| e == super::luna_settings::MUI_FONT)
        {
            let mut more = (*elements).clone();
            more.push(super::luna_settings::MUI_FONT.to_string());
            Arc::new(more)
        } else {
            elements
        };
        let o = &s.overlay;
        // Hash declared fonts by reference first so unchanged frames never
        // clone `o.fonts` (`Vec<FontFace>` with web/data URLs) on every tick.
        let family = page_font_family(o).map(str::trim).unwrap_or("");
        let has_page_fonts = pages.iter().any(|p| !p.fonts.is_empty());
        let key =
            if o.fonts.is_empty() && !has_page_fonts && family.is_empty() && elements.is_empty() {
                0
            } else {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                for f in &o.fonts {
                    f.family.hash(&mut h);
                    f.src.hash(&mut h);
                }
                if has_page_fonts {
                    let mut extra = Vec::new();
                    for f in pages.iter().flat_map(|p| &p.fonts) {
                        if !o
                            .fonts
                            .iter()
                            .chain(extra.iter().copied())
                            .any(|g| g.family == f.family && g.src == f.src)
                        {
                            f.family.hash(&mut h);
                            f.src.hash(&mut h);
                            extra.push(f);
                        }
                    }
                }
                family.hash(&mut h);
                elements.hash(&mut h);
                h.finish() | 1
            };
        if s.fonts_key == Some(key) || (s.fonts_key.is_none() && key == 0) {
            return None;
        }
        s.fonts_key = Some(key);
        if key == 0 {
            return Some((Vec::new(), None, HashMap::new()));
        }
        // The fonts plugins declared, then those plugin windows' pages
        // declared (each source once).
        let mut fonts = o.fonts.clone();
        for f in pages.iter().flat_map(|p| &p.fonts) {
            if !fonts.iter().any(|g| g.family == f.family && g.src == f.src) {
                fonts.push(f.clone());
            }
        }
        let primary = page_font_family(o).and_then(css::first_family);
        // The families the page lists, in order, for installed fonts no
        // `@font-face` declares (a theme's `font-family: "Comic Sans MS"`).
        let listed = page_font_family(o)
            .map(css::family_list)
            .unwrap_or_default();
        let (tx, rx) = channel();
        let waker = ctx.clone();
        s.fonts_loading = Some(rx);
        std::thread::Builder::new()
            .name("luna-fonts".into())
            .spawn(move || {
                // Every face a family declares, each with its weight: the
                // page's bold is the family's bold face.
                type Declared = Vec<(String, Vec<(crate::fonts::CutSpec, Vec<u8>)>)>;
                let mut declared: Declared = Vec::new();
                for f in &fonts {
                    let Some(bytes) = font_bytes(&f.src) else {
                        // Once per change of the fonts plugins declare.
                        log::warn!(
                            "Luna: left out font {:?}: no source loaded as a font",
                            f.family
                        );
                        continue;
                    };
                    let cut = face_weight(f.weight.as_deref());
                    match declared.iter_mut().find(|(name, _)| *name == f.family) {
                        Some((_, cuts)) => cuts.push((cut, bytes)),
                        None => declared.push((f.family.clone(), vec![(cut, bytes)])),
                    }
                }
                let mut loaded: LoadedFonts = declared
                    .into_iter()
                    .filter_map(|(name, cuts)| Some((name, faces_at_weights(cuts)?)))
                    .collect();
                let mut primary = primary;
                // The first named family a plugin loaded, else the first
                // one installed on the computer, as a browser picks.
                {
                    let installed = |name: &str| crate::fonts::installed_faces(name);
                    let picked = pick_family(&listed, &mut |name| {
                        loaded.iter().any(|(l, _)| l == name) || installed(name).is_some()
                    });
                    if let Some(name) = picked {
                        if !loaded.iter().any(|(l, _)| *l == name)
                            && let Some(faces) = installed(&name)
                        {
                            loaded.push((name.clone(), faces));
                        }
                        primary = Some(name);
                    }
                }
                // An element's own `font-family` draws in the first of its
                // list that a plugin loaded or the computer has, as in a
                // browser: `system-ui` is the system's face, `"Comic Sans
                // MS"` the installed font.
                let mut element_fonts = HashMap::new();
                for value in elements.iter() {
                    let list = css::family_list(value);
                    let installed = |name: &str| crate::fonts::installed_faces(name);
                    let picked = pick_family(&list, &mut |name| {
                        loaded.iter().any(|(l, _)| l == name) || installed(name).is_some()
                    });
                    if let Some(name) = picked {
                        if !loaded.iter().any(|(l, _)| *l == name)
                            && let Some(faces) = installed(&name)
                        {
                            loaded.push((name.clone(), faces));
                        }
                        element_fonts.insert(value.clone(), name);
                    }
                }
                // Plugin families fall back to the system's symbol face
                // (`theme::install_plugin_fonts`), mapped here, off the UI
                // thread.
                if !loaded.is_empty() {
                    crate::fonts::warm_symbols();
                }
                let _ = tx.send((loaded, primary, element_fonts));
                waker.request_repaint();
            })
            .ok();
        None
    });
    if let Some((fonts, primary, element_fonts)) = done {
        let primary = primary.filter(|p| fonts.iter().any(|(n, _)| n == p));
        // Elements draw in the new families from the next frame on, once
        // egui has them (a family egui does not have yet panics), and only
        // in those it can parse (the others are left out).
        let names: Vec<String> = fonts
            .iter()
            .filter(|(_, faces)| faces.iter().all(|d| font_parses(&d.font, d.index)))
            .map(|(n, _)| n.clone())
            .collect();
        let element_fonts = element_fonts
            .into_iter()
            .filter(|(_, name)| names.contains(name))
            .collect();
        with(|s| {
            s.fonts_next = Some((names, element_fonts));
        });
        crate::theme::install_plugin_fonts(ctx, &fonts, primary.as_deref());
        // Plugin windows draw with them from their next pass.
        for id in PAGES.with(|p| p.borrow().iter().map(|(id, _)| *id).collect::<Vec<_>>()) {
            ctx.request_repaint_of(super::plugin_windows::viewport_id(id));
        }
    }
}

/// The family a browser draws a page in: the first of the `font-family` list
/// that exists (`has`), a generic one (`monospace`) being the first of its
/// system's usual faces that exists. The list ends at a generic family, as
/// a browser always has one: a theme that names a font its user has not
/// installed and then `monospace` is drawn in the system's monospace face,
/// not in the app's own.
fn pick_family(list: &[css::Family], has: &mut dyn FnMut(&str) -> bool) -> Option<String> {
    for family in list {
        match family {
            css::Family::Named(name) => {
                if has(name) {
                    return Some(name.clone());
                }
            }
            css::Family::Generic(generic) => {
                return generic
                    .candidates()
                    .iter()
                    .find(|name| has(name))
                    .map(|name| (*name).to_string());
            }
        }
    }
    None
}

/// A declared `font-weight` as a cut: `700`, `bold`, or a range `100 900`
/// (a variable face, drawn at any weight inside it). None is regular.
fn face_weight(spec: Option<&str>) -> crate::fonts::CutSpec {
    let spec = spec.map(str::trim).unwrap_or("");
    let numbers: Vec<f32> = spec
        .split_whitespace()
        .filter_map(|n| n.parse::<f32>().ok())
        .collect();
    match numbers.as_slice() {
        [lo, hi, ..] if lo < hi => (*lo, Some((*lo, *hi))),
        [one, ..] => (*one, None),
        [] if spec == "bold" => (700.0, None),
        [] => (400.0, None),
    }
}

/// The faces of one declared family at the interface's four weights: the
/// cut each weight asks for, a variable one set to the weight. Faces that
/// share a source are held once per weight they are drawn at.
fn faces_at_weights(
    cuts: Vec<(crate::fonts::CutSpec, Vec<u8>)>,
) -> Option<[Arc<egui::FontData>; 4]> {
    let specs: Vec<crate::fonts::CutSpec> = cuts.iter().map(|(spec, _)| *spec).collect();
    let mut out: Vec<Arc<egui::FontData>> = Vec::new();
    let mut made: Vec<(usize, Option<u32>, Arc<egui::FontData>)> = Vec::new();
    for weight in fastframe_fonts::Weight::ALL {
        let (at, wght) = crate::fonts::css_pick_weight(&specs, weight.value())?;
        let same = (at, wght.map(f32::to_bits));
        if let Some((_, _, held)) = made.iter().find(|(a, w, _)| (*a, *w) == same) {
            out.push(held.clone());
            continue;
        }
        let mut data = egui::FontData::from_owned(cuts[at].1.clone());
        if let Some(wght) = wght {
            data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", wght)]);
        }
        let data = Arc::new(data);
        made.push((same.0, same.1, data.clone()));
        out.push(data);
    }
    out.try_into().ok()
}

/// The bytes of a font source: a `url(data:...;base64,...)` holding a font
/// that parses whole. Nothing else is read: remote URLs are not fetched,
/// and local or network paths (`file:`, `//host/share`, `\\host\share`)
/// are refused (opening a UNC path makes Windows sign in to that server
/// with the user's credentials); installed fonts load by family name.
/// A font egui could not parse would panic the UI thread on every start
/// (saved themes apply again), so a broken one is left out.
pub(crate) fn font_bytes(src: &str) -> Option<Vec<u8>> {
    // A `src` lists sources in order (`url(a.woff2) format("woff2"),
    // url(a.ttf)`); the first that loads is used, as in a browser.
    let mut rest = src.trim();
    let mut urls = Vec::new();
    while let Some(i) = rest.find("url(") {
        let after = &rest[i + 4..];
        let end = after.find(')').unwrap_or(after.len());
        urls.push(after[..end].trim().trim_matches(|c| c == '"' || c == '\''));
        rest = &after[end..];
    }
    if urls.is_empty() {
        urls.push(src.trim().trim_matches(|c| c == '"' || c == '\''));
    }
    urls.into_iter().find_map(|u| {
        let raw = if let Some(data) = u.strip_prefix("data:") {
            let (meta, payload) = data.split_once(',')?;
            if !meta.ends_with(";base64") {
                return None;
            }
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(payload.trim())
                .ok()?
        } else {
            web_font(u)?
        };
        sfnt(raw).filter(|bytes| font_parses(bytes, 0))
    })
}

/// The TrueType or OpenType data in a font file: WOFF and WOFF2 unpacked
/// (the web's formats; radiant-lyrics' faces are WOFF2), anything else as
/// it is.
fn sfnt(bytes: Vec<u8>) -> Option<Vec<u8>> {
    match bytes.get(..4) {
        Some(b"wOF2") => wuff::decompress_woff2(&bytes).ok(),
        Some(b"wOFF") => wuff::decompress_woff1(&bytes).ok(),
        _ => Some(bytes),
    }
}

/// Bounded LRU cache for `@font-face` web font downloads (max 64 MiB total,
/// max 32 fonts) so switching themes or pages never leaks unbounded RAM.
struct WebFontCache {
    max_bytes: usize,
    max_entries: usize,
    seq: u64,
    total_bytes: usize,
    entries: HashMap<String, (Option<Vec<u8>>, u64)>,
}

impl WebFontCache {
    fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self {
            max_bytes,
            max_entries,
            seq: 0,
            total_bytes: 0,
            entries: HashMap::new(),
        }
    }

    fn get(&mut self, url: &str) -> Option<Option<Vec<u8>>> {
        let entry = self.entries.get_mut(url)?;
        self.seq = self.seq.wrapping_add(1);
        entry.1 = self.seq;
        Some(entry.0.clone())
    }

    fn insert(&mut self, url: String, data: Option<Vec<u8>>) {
        let bytes = data.as_ref().map_or(0, Vec::len);
        if bytes > self.max_bytes {
            return;
        }
        if let Some((old, _)) = self.entries.remove(&url) {
            self.total_bytes = self
                .total_bytes
                .saturating_sub(old.as_ref().map_or(0, Vec::len));
        }
        while (!self.entries.is_empty())
            && (self.entries.len() >= self.max_entries
                || self.total_bytes.saturating_add(bytes) > self.max_bytes)
        {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((old, _)) = self.entries.remove(&oldest_key) {
                self.total_bytes = self
                    .total_bytes
                    .saturating_sub(old.as_ref().map_or(0, Vec::len));
            }
        }
        self.seq = self.seq.wrapping_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(url, (data, self.seq));
    }
}

const WEB_FONT_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
const WEB_FONT_CACHE_MAX_ENTRIES: usize = 32;

/// Cached blocking HTTP client for `@font-face` fetches, keyed by proxy config
/// so connections are pooled and proxy updates take effect cleanly.
fn web_font_client(proxy: &crate::settings::ProxyConfig) -> Option<reqwest::blocking::Client> {
    static CLIENT: std::sync::LazyLock<
        std::sync::Mutex<Option<(crate::settings::ProxyConfig, reqwest::blocking::Client)>>,
    > = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));
    if let Ok(guard) = CLIENT.lock()
        && let Some((cached_proxy, client)) = guard.as_ref()
        && cached_proxy == proxy
    {
        return Some(client.clone());
    }
    let client = crate::http::blocking_builder(proxy)
        .ok()?
        .user_agent(concat!("Tidalfast-Luna/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(30))
        .connect_timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else if crate::luna::is_secure_source(attempt.url().as_str()) {
                attempt.follow()
            } else {
                attempt.error("not https")
            }
        }))
        .build()
        .ok()?;
    if let Ok(mut guard) = CLIENT.lock() {
        *guard = Some((proxy.clone(), client.clone()));
    }
    Some(client)
}

/// A font a plugin's `@font-face` names on the web, cached in a bounded LRU
/// (64 MiB / 32 fonts). Respects offline mode via [`crate::http::guard`] and
/// the user's configured proxy, HTTPS only (plain HTTP only from this computer),
/// every redirect held to it, and never a local or network path: opening a
/// UNC path makes Windows sign in to that server. Called off the UI thread.
fn web_font(url: &str) -> Option<Vec<u8>> {
    static FETCHED: std::sync::LazyLock<std::sync::Mutex<WebFontCache>> =
        std::sync::LazyLock::new(|| {
            std::sync::Mutex::new(WebFontCache::new(
                WEB_FONT_CACHE_MAX_BYTES,
                WEB_FONT_CACHE_MAX_ENTRIES,
            ))
        });
    if !crate::luna::is_secure_source(url) {
        return None;
    }
    if let Some(hit) = FETCHED.lock().ok()?.get(url) {
        return hit;
    }
    // Never cache an offline refusal so turning offline mode off can retry.
    if crate::http::guard().is_err() {
        return None;
    }
    let proxy = crate::settings::Settings::load(&crate::paths::AppDirs::discover().settings_file())
        .proxy_config()
        .unwrap_or_else(crate::settings::ProxyConfig::Invalid);
    let fetched = (|| {
        let client = web_font_client(&proxy)?;
        let response = client.get(url).send().ok()?.error_for_status().ok()?;
        crate::luna::read_capped(response, 40 * 1024 * 1024, "font").ok()
    })();
    if fetched.is_none() {
        log::warn!("Luna: could not fetch the font at {url}");
    }
    if let Ok(mut cache) = FETCHED.lock() {
        cache.insert(url.to_string(), fetched.clone());
    }
    fetched
}

/// Whether egui can load `bytes` as a font (face `index` of a collection).
pub(crate) fn font_parses(bytes: &[u8], index: u32) -> bool {
    bytes.len() <= 40 * 1024 * 1024 && skrifa::FontRef::from_index(bytes, index).is_ok()
}

/// The host tree as if it had been sent (anchor rects for slot tests).
#[cfg(test)]
pub(crate) fn test_viewport(viewport: [f32; 2]) {
    with(|s| s.frame.viewport = viewport);
}

/// Families as if they had been loaded and bound (after [`test_overlay`]).
#[cfg(test)]
pub(crate) fn test_font_families(names: &[&str]) {
    with(|s| {
        s.font_names = names.iter().map(|n| (*n).to_string()).collect();
        s.element_fonts.clear();
    });
}

#[cfg(test)]
thread_local! {
    static TREE_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many anchor trees this thread has built.
#[cfg(all(test, feature = "demo"))]
pub(crate) fn test_tree_builds() -> u64 {
    TREE_BUILDS.with(std::cell::Cell::get)
}

/// The anchor tree last sent to the runtime.
#[cfg(test)]
pub(crate) fn test_sent_tree() -> Option<HostTree> {
    with(|s| s.sent.as_deref().cloned())
}

/// The queue rows noted since the last call, taken.
#[cfg(test)]
pub(crate) fn test_take_queue_rows() -> Vec<dom_anchors::QueueRow> {
    with(|s| std::mem::take(&mut s.frame.queue_rows))
}

#[cfg(test)]
pub(crate) fn test_clear_underlay() {
    underlay::test_clear_claims();
    with(|s| {
        s.underlay = Default::default();
    });
}

#[cfg(test)]
pub(crate) fn test_underlay_flush(ctx: &egui::Context, tree: Arc<HostTree>) {
    with(|s| s.underlay.now = Some(tree));
    underlay::flush(ctx);
}

#[cfg(test)]
pub(crate) fn test_frame_reset(scroll_pending: Option<&str>) -> dom_anchors::Frame {
    with(|s| {
        s.row_table = None;
        s.scroll_pending = scroll_pending.map(str::to_string);
        std::mem::take(&mut s.frame)
    })
}

#[cfg(test)]
pub(crate) fn test_part_painted(ui: &egui::Ui, key: &str) {
    underlay::part_painted(ui, key);
}

#[cfg(test)]
pub(crate) fn test_host_labels_for(o: &DomOverlay, key: &str, tag: &str) -> Vec<String> {
    let mut tags = BTreeMap::new();
    tags.insert(key, (tag, false));
    host_labels(o, &tags, &o.vars, [1600.0, 900.0])
        .into_iter()
        .filter(|l| !l.text.is_empty())
        .map(|l| l.text)
        .collect()
}

/// The open context menu's rows noted this frame: label and `data-test`.
#[cfg(test)]
pub(crate) fn test_menu_rows() -> Vec<(String, String)> {
    with(|s| {
        s.frame
            .context_menu
            .as_ref()
            .map(|m| {
                m.items
                    .iter()
                    .map(|i| (i.label.clone(), i.action.clone()))
                    .collect()
            })
            .unwrap_or_default()
    })
}

#[cfg(test)]
pub(crate) fn test_sent(tree: HostTree) {
    with(|s| {
        s.sent_levels = stack_levels(&tree);
        s.sent = Some(Arc::new(tree));
        recompute_extra_cols(s);
    });
}

/// Where the pointer was last sent as hovering (`:hover` rules).
#[cfg(test)]
pub(crate) fn test_hover() -> Option<DomTarget> {
    with(|s| s.hover_sent.clone())
}

/// A new overlay for a test, keeping what moves (an overlay arriving while
/// transitions run).
#[cfg(test)]
pub(crate) fn test_underlay_flush_single_svg(ctx: &egui::Context, key: &str, r: Rect) {
    let icon_key = format!("{key}-icon");
    let tree = Arc::new(HostTree {
        nodes: vec![
            crate::luna::dom::HostNode {
                key: key.into(),
                tag: "i".into(),
                rect: rect(r),
                ..Default::default()
            },
            crate::luna::dom::HostNode {
                key: icon_key,
                parent: Some(key.into()),
                tag: "svg".into(),
                rect: rect(r),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    with(|s| s.underlay.now = Some(tree));
    underlay::flush(ctx);
}

#[cfg(test)]
pub(crate) fn test_overlay_keep(o: DomOverlay) {
    with(|s| {
        s.vars = o.vars.clone_arc();
        s.vars_root_version = None;
        s.has_host_styles = overlay_has_host_styles(&o);
        HAS_HOST_STYLES.with(|h| h.set(s.has_host_styles));
        s.root_theme_gen = s.root_theme_gen.wrapping_add(1);
        s.theme_gen = s.theme_gen.wrapping_add(1);
        s.underlay.clear_plan();
        s.underlay_flags = underlay::UnderlayFlags::from_overlay(&o);
        s.has_anchored_injected = o.injected.iter().any(|i| !i.anchor.is_empty());
        s.pictures = sets_pictures(&o);
        s.overlay = Arc::new(o);
    });
}

/// A plugin's `scrollTo` on the container `key`, as an overlay brings it.
#[cfg(test)]
pub(crate) fn test_scroll_top(key: &str, top: f32) {
    with(|s| s.scroll_top_pending = Some((key.to_string(), top)));
}

/// Starts a page in the frame being noted, as `begin_frame` does.
#[cfg(test)]
pub(crate) fn test_page_frame() {
    with(|s| s.frame.page = Some(dom_anchors::Page::default()));
}

/// The page frame as the app starts it for `page` (its id, Home's feed).
#[cfg(test)]
pub(crate) fn test_page_frame_for(page: &Page) {
    with(|s| s.frame.page = Some(page_root(page)));
}

#[cfg(test)]
pub(crate) fn test_page_frame_as(id: &str) {
    with(|s| {
        s.frame.page = Some(dom_anchors::Page {
            page_id: Some(id.into()),
            ..dom_anchors::Page::default()
        })
    });
}

/// The Feed row's counter noted this frame.
#[cfg(test)]
pub(crate) fn test_feed_counter() -> Option<dom_anchors::FeedCounter> {
    with(|s| s.frame.sidebar.feed_counter.clone())
}

/// How many pages of the Collection submenu were noted this frame.
#[cfg(test)]
pub(crate) fn test_submenu_pages() -> usize {
    with(|s| s.frame.sidebar.submenu.len())
}

/// The track list panel noted this frame.
#[cfg(test)]
pub(crate) fn test_list_panel() -> Option<[f32; 4]> {
    with(|s| s.frame.page.as_ref()?.list_panel)
}

/// The colour the painted `shapes` leave at `p` over `under`, as the GPU
/// paints them: a mesh's vertex colours (premultiplied, gamma) interpolated
/// at the point, a filled rectangle's colour, each laid over what is below
/// in order. Textures count as white, corners as square: for the gradients
/// and fills a background is.
#[cfg(test)]
pub(crate) fn test_colour_at(
    shapes: &[egui::epaint::ClippedShape],
    p: egui::Pos2,
    under: Color32,
) -> Color32 {
    fn channels(c: Color32) -> [f32; 4] {
        c.to_array().map(|x| f32::from(x) / 255.0)
    }
    fn over(out: &mut [f32; 4], s: [f32; 4]) {
        *out = std::array::from_fn(|k| s[k] + out[k] * (1.0 - s[3]));
    }
    fn lay(shape: &egui::Shape, p: egui::Pos2, out: &mut [f32; 4]) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| lay(s, p, out)),
            egui::Shape::Rect(r) => {
                if r.rect.contains(p) {
                    over(out, channels(r.fill));
                }
                // Its stroke over the fill, in the band its kind gives it
                // (a border, an inset glow's rings).
                let w = r.stroke.width;
                if w > 0.0 {
                    let (outer, inner) = match r.stroke_kind {
                        egui::StrokeKind::Inside => (r.rect, r.rect.shrink(w)),
                        egui::StrokeKind::Middle => {
                            (r.rect.expand(w / 2.0), r.rect.shrink(w / 2.0))
                        }
                        egui::StrokeKind::Outside => (r.rect.expand(w), r.rect),
                    };
                    if outer.contains(p) && !inner.contains(p) {
                        over(out, channels(r.stroke.color));
                    }
                }
            }
            egui::Shape::Mesh(mesh) => {
                let cross = |u: egui::Vec2, v: egui::Vec2| u.x * v.y - u.y * v.x;
                for tri in mesh.indices.as_chunks::<3>().0 {
                    let [a, b, c] = tri.map(|i| &mesh.vertices[i as usize]);
                    let area = cross(b.pos - a.pos, c.pos - a.pos);
                    if area.abs() < 1e-6 {
                        continue;
                    }
                    let wa = cross(b.pos - p, c.pos - p) / area;
                    let wb = cross(c.pos - p, a.pos - p) / area;
                    let wc = 1.0 - wa - wb;
                    if wa < -1e-4 || wb < -1e-4 || wc < -1e-4 {
                        continue;
                    }
                    let [ca, cb, cc] = [a, b, c].map(|v| channels(v.color));
                    over(
                        out,
                        std::array::from_fn(|k| ca[k] * wa + cb[k] * wb + cc[k] * wc),
                    );
                    // The triangles of one mesh do not overlap.
                    break;
                }
            }
            _ => {}
        }
    }
    let mut out = channels(under);
    for clipped in shapes {
        if clipped.clip_rect.contains(p) {
            lay(&clipped.shape, p, &mut out);
        }
    }
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_premultiplied(q(out[0]), q(out[1]), q(out[2]), q(out[3]))
}

#[cfg(test)]
pub(crate) fn test_overlay(overlay: Option<DomOverlay>) {
    match overlay {
        Some(o) => {
            ON.with(|on| on.set(true));
            with(|s| {
                s.vars = o.vars.clone_arc();
                s.vars_root_version = None;
                s.has_host_styles = overlay_has_host_styles(&o);
                HAS_HOST_STYLES.with(|h| h.set(s.has_host_styles));
                s.root_theme_gen = s.root_theme_gen.wrapping_add(1);
                s.theme_gen = s.theme_gen.wrapping_add(1);
                s.underlay.clear_plan();
                s.underlay_flags = underlay::UnderlayFlags::from_overlay(&o);
                s.has_anchored_injected = o.injected.iter().any(|i| !i.anchor.is_empty());
                s.pictures = sets_pictures(&o);
                s.overlay = Arc::new(o);
                recompute_extra_cols(s);
                s.box_layers = None;
                s.nav_blur = None;
                s.theme_boxes = None;
                s.moving_layers.clear();
                s.moving_templates.clear();
                s.test_overlay = true;
            });
        }
        None => {
            ON.with(|on| on.set(false));
            HAS_HOST_STYLES.with(|h| h.set(false));
            with(|s| *s = State::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new overlay that leaves the theme's parts as they were (a plugin's
    /// own element changed) keeps the looks resolved from the theme; one that
    /// changes an anchor's style, or a window of another size, gets new ones.
    #[test]
    fn a_plugin_elements_change_keeps_the_looks_a_look_change_does_not() {
        use crate::luna::dom::{HostOverride, Style};
        let key = dom_anchors::keys::FOOTER;
        let fill = |c: &str| HostOverride {
            style: Style {
                background_color: Some(c.into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let take = |o: &DomOverlay, viewport: [f32; 2]| {
            with(|s| {
                carry_looks(s, o);
                s.overlay = Arc::new(o.clone());
                s.frame.viewport = viewport;
            });
        };
        let size = [1280.0, 800.0];
        let mut o = DomOverlay {
            version: 5,
            theme_version: 2,
            ..DomOverlay::default()
        };
        o.hosts.insert(key.into(), fill("rgb(10, 20, 30)"));
        test_overlay(Some(o.clone()));
        with(|s| s.frame.viewport = size);
        let first = anchor_look(key).expect("a look");
        // A plugin's own element changed: the theme's version is the same.
        o.version = 6;
        take(&o, size);
        let kept = anchor_look(key).expect("a look");
        assert!(Arc::ptr_eq(&first, &kept), "the look was made again");
        // The anchor's style changed.
        o.version = 7;
        o.theme_version = 3;
        o.hosts.insert(key.into(), fill("rgb(40, 50, 60)"));
        take(&o, size);
        let changed = anchor_look(key).expect("a look");
        assert_eq!(changed.fill, Some(Color32::from_rgb(40, 50, 60)));
        // The same theme in a window of another size: made again.
        o.version = 8;
        take(&o, [1000.0, 800.0]);
        let resized = anchor_look(key).expect("a look");
        assert!(!Arc::ptr_eq(&changed, &resized));
        test_overlay(None);
    }

    /// A sent tree the window is done with is freed on the freeing thread,
    /// not kept: the last reference goes within a moment.
    #[test]
    fn a_tree_handed_to_the_freeing_thread_is_freed() {
        let tree = Arc::new(dom_anchors::sample_tree());
        let weak = Arc::downgrade(&tree);
        free_later(tree);
        let end = Instant::now() + Duration::from_secs(5);
        while weak.upgrade().is_some() {
            assert!(Instant::now() < end, "the tree was never freed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// An outline's corners and a box label's margins in `vw` follow the
    /// window: a resize leaves the overlay as it was, and what is drawn at
    /// the new size has the new window's lengths (both kept the ones
    /// resolved at the old size).
    #[test]
    fn an_outline_and_a_box_label_sized_in_vw_follow_the_window() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let key = dom_anchors::keys::FOOTER;
        let mut o = DomOverlay {
            version: 3,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    outline: Some("2px solid rgb(0, 200, 0)".into()),
                    border_radius: Some("1vw".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        // Tidal TUI's box labels, with a margin in `vw`.
        o.hosts.insert(
            "bar".into(),
            HostOverride {
                before: Some(Style {
                    content: Some("Playing".into()),
                    margin_left: Some("1vw".into()),
                    margin_top: Some("1vw".into()),
                    color: Some("#fff".into()),
                    ..Style::default()
                }),
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let node = |key: &str, rect: [f32; 4]| HostNode {
            key: key.into(),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        with(|s| {
            s.sent = Some(Arc::new(HostTree {
                nodes: vec![
                    node(key, [0.0, 300.0, 900.0, 90.0]),
                    node("bar", [100.0, 100.0, 200.0, 40.0]),
                ],
                ..HostTree::default()
            }));
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // The ring's corner and where the label's words start.
        let drawn = |size: [f32; 2]| {
            with(|s| s.frame.viewport = size);
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                with(|s| {
                    paint_host_outlines(ui.ctx(), s);
                    paint_host_labels(ui.ctx(), s);
                });
            });
            output.textures_delta.clear();
            let ring = output.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.stroke.color == Color32::from_rgb(0, 200, 0) => {
                    Some(r.corner_radius.nw)
                }
                _ => None,
            });
            let words = output.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.pos),
                _ => None,
            });
            (ring, words)
        };
        // 1vw, and half the ring's width; the label 1vw in and down.
        let wide = (Some(14), Some(egui::pos2(112.8, 112.8)));
        assert_eq!(drawn([1280.0, 800.0]), wide);
        assert_eq!(
            drawn([1000.0, 400.0]),
            (Some(11), Some(egui::pos2(110.0, 110.0))),
            "the old window's lengths"
        );
        assert_eq!(drawn([1280.0, 800.0]), wide);
        with(|s| s.sent = None);
        test_overlay(None);
    }

    /// What a part drew inside an element a theme hides is taken out of
    /// the pass, in the elements it holds too; the rest stays.
    #[test]
    fn what_is_drawn_in_a_hidden_element_is_taken_out() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let inside = Color32::from_rgb(9, 8, 7);
        let outside = Color32::from_rgb(7, 8, 9);
        let mut o = DomOverlay {
            version: 9,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "hide-test:wrap".into(),
            HostOverride {
                style: Style {
                    display: Some("none".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let node = |key: &str, parent: Option<&str>, rect: Option<[f32; 4]>| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect,
            ..HostNode::default()
        };
        let tree = Arc::new(HostTree {
            nodes: vec![
                node("hide-test:root", None, Some([0.0, 0.0, 400.0, 300.0])),
                // The hidden wrapper has no box of its own noted.
                node("hide-test:wrap", Some("hide-test:root"), None),
                node(
                    "hide-test:held",
                    Some("hide-test:wrap"),
                    Some([10.0, 20.0, 100.0, 40.0]),
                ),
            ],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let at = |x: f32, y: f32, w: f32, h: f32| {
                Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
            };
            ui.painter()
                .rect_filled(at(20.0, 30.0, 50.0, 14.0), 0, inside);
            ui.painter()
                .rect_filled(at(200.0, 30.0, 50.0, 14.0), 0, outside);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        let fills: Vec<Color32> = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == inside || r.fill == outside => Some(r.fill),
                _ => None,
            })
            .collect();
        assert_eq!(fills, vec![outside]);
        test_overlay(None);
    }

    /// An element as large as the view behind the rest (TIDAL's blurred
    /// now-playing backdrop, `[data-test=player-blur-bg]`) holds only what
    /// lies in no smaller element beside it: hidden or filtered, it takes
    /// out or dims its own picture, not the cover drawn over it by the
    /// same part.
    #[test]
    fn a_backdrop_hidden_or_filtered_leaves_what_lies_over_it() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let backdrop = Color32::from_rgb(90, 80, 70);
        let cover = Color32::from_rgb(200, 200, 200);
        let node = |key: &str, parent: Option<&str>, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        let root = "bg-test:view";
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(root, None, [0.0, 0.0, 600.0, 400.0]),
                node("bg-test:backdrop", Some(root), [0.0, 0.0, 600.0, 400.0]),
                node("bg-test:cover", Some(root), [200.0, 100.0, 200.0, 200.0]),
            ],
            ..HostTree::default()
        });
        for (style, want_backdrop) in [
            (
                Style {
                    display: Some("none".into()),
                    ..Style::default()
                },
                None,
            ),
            (
                Style {
                    filter: Some("brightness(0.5)".into()),
                    ..Style::default()
                },
                Some(Color32::from_rgb(45, 40, 35)),
            ),
        ] {
            let mut o = DomOverlay {
                version: 101,
                ..DomOverlay::default()
            };
            o.hosts.insert(
                "bg-test:backdrop".into(),
                HostOverride {
                    style,
                    ..HostOverride::default()
                },
            );
            test_overlay(Some(o));
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                // The view's part draws the backdrop, then the cover over it.
                underlay::part_painted(ui, root);
                let at = |x: f32, y: f32, w: f32, h: f32| {
                    Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
                };
                ui.painter()
                    .rect_filled(at(0.0, 0.0, 600.0, 400.0), 0, backdrop);
                ui.painter()
                    .rect_filled(at(220.0, 120.0, 160.0, 160.0), 0, cover);
                with(|s| s.underlay.now = Some(Arc::clone(&tree)));
                underlay::flush(ui.ctx());
            });
            output.textures_delta.clear();
            let found = |size: f32| {
                output.shapes.iter().find_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if r.rect.width() == size => Some(r.fill),
                    _ => None,
                })
            };
            assert_eq!(found(160.0), Some(cover), "the cover stays as it is");
            match want_backdrop {
                None => assert!(
                    found(600.0).is_none_or(|c| c == Color32::TRANSPARENT),
                    "the hidden backdrop is gone"
                ),
                Some(dim) => assert_eq!(found(600.0), Some(dim), "the backdrop is dimmed"),
            }
            test_overlay(None);
        }
    }

    /// A theme that takes a part's fill away and gives none clears it; one
    /// that gives a colour or a picture, or says nothing, does not.
    #[test]
    fn a_cleared_fill_is_told_from_a_given_one() {
        use crate::luna::dom::{HostOverride, Style};
        let key = "clear-test:part";
        let cleared = |color: Option<&str>, image: Option<&str>, version: u64| {
            let mut o = DomOverlay {
                version,
                ..DomOverlay::default()
            };
            o.hosts.insert(
                key.into(),
                HostOverride {
                    style: Style {
                        background_color: color.map(str::to_string),
                        background_image: image.map(str::to_string),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
            test_overlay(Some(o));
            clears_fill(key)
        };
        assert!(cleared(Some("transparent"), None, 11));
        assert!(cleared(Some("rgba(0, 0, 0, 0)"), Some("none"), 12));
        assert!(cleared(None, Some("none"), 13));
        assert!(!cleared(Some("rgb(1, 2, 3)"), None, 14));
        assert!(!cleared(
            Some("transparent"),
            Some("linear-gradient(red, blue)"),
            15
        ));
        assert!(!cleared(None, None, 16));
        test_overlay(None);
    }

    /// What a part drew inside an element a theme moves goes with it, and
    /// what lies outside stays; an element whose part moves it itself is
    /// left to that part.
    #[test]
    fn what_is_drawn_in_a_moved_element_moves_with_it() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let inside = Color32::from_rgb(9, 8, 7);
        let outside = Color32::from_rgb(7, 8, 9);
        let taken = Color32::from_rgb(8, 8, 8);
        let moved = || HostOverride {
            style: Style {
                transform: Some("translate(10px, 4px)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let mut o = DomOverlay {
            version: 31,
            ..DomOverlay::default()
        };
        o.hosts.insert("move-test:free".into(), moved());
        o.hosts.insert("move-test:taken".into(), moved());
        test_overlay(Some(o));
        let node = |key: &str, parent: Option<&str>, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        let root = "move-test:root";
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(root, None, [0.0, 0.0, 400.0, 300.0]),
                node("move-test:free", Some(root), [10.0, 20.0, 100.0, 40.0]),
                node("move-test:taken", Some(root), [10.0, 120.0, 100.0, 40.0]),
            ],
            ..HostTree::default()
        });
        underlay::claim_transform_of("move-test:taken");
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let at = |x: f32, y: f32| Rect::from_min_size(egui::pos2(x, y), egui::vec2(50.0, 14.0));
            ui.painter().rect_filled(at(20.0, 30.0), 0, inside);
            ui.painter().rect_filled(at(200.0, 30.0), 0, outside);
            ui.painter().rect_filled(at(20.0, 130.0), 0, taken);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        let at = |fill: Color32| {
            output.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect.min),
                _ => None,
            })
        };
        assert_eq!(at(inside), Some(egui::pos2(30.0, 34.0)));
        assert_eq!(at(outside), Some(egui::pos2(200.0, 30.0)));
        assert_eq!(at(taken), Some(egui::pos2(20.0, 130.0)));
        test_overlay(None);
    }

    /// A moved element no part lays out takes the theme's margin, border
    /// and padding too (TIDAL 2.47.0, measured: a table with a 14-point
    /// margin, 12.6 of padding and a 2-point border under `translateX(
    /// -2.2em)` has its rows 2.2 left of where they are with no theme);
    /// what another part drew in its own box over the element stays.
    #[test]
    fn a_moved_element_is_laid_out_and_leaves_other_parts_alone() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let own = Color32::from_rgb(9, 8, 7);
        let other = Color32::from_rgb(7, 8, 9);
        let mut o = DomOverlay {
            version: 61,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "own-test:list".into(),
            HostOverride {
                style: Style {
                    transform: Some("translateX(-20px)".into()),
                    background_color: Some("rgb(1, 2, 3)".into()),
                    margin: Some("10px".into()),
                    padding: Some("5px 6px".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let node = |key: &str, parent: Option<&str>, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        let root = "own-test:root";
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(root, None, [0.0, 0.0, 600.0, 400.0]),
                node("own-test:list", Some(root), [40.0, 20.0, 400.0, 300.0]),
                // A bar over the list's lower end, drawn by its own part.
                node("own-test:bar", Some(root), [0.0, 250.0, 600.0, 60.0]),
            ],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let at = |x: f32, y: f32| Rect::from_min_size(egui::pos2(x, y), egui::vec2(50.0, 14.0));
            ui.painter().rect_filled(at(60.0, 30.0), 0, own);
            underlay::part_painted(ui, "own-test:bar");
            ui.painter().rect_filled(at(60.0, 270.0), 0, other);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        fn find(shape: &egui::Shape, fill: Color32) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect.min),
                egui::Shape::Vec(all) => all.iter().find_map(|s| find(s, fill)),
                _ => None,
            }
        }
        let at = |fill: Color32| output.shapes.iter().find_map(|c| find(&c.shape, fill));
        // The box lies round the padding, and moves by the move and the
        // margin: its words lie the padding farther in.
        assert_eq!(
            at(Color32::from_rgb(1, 2, 3)),
            Some(egui::pos2(40.0 - 6.0 - 20.0 + 10.0, 20.0 - 5.0 + 10.0)),
            "the element's own box"
        );
        assert_eq!(
            at(own),
            Some(egui::pos2(60.0 - 20.0 + 10.0 + 6.0, 30.0 + 10.0 + 5.0)),
            "the move, the margin and the padding"
        );
        assert_eq!(at(other), Some(egui::pos2(60.0, 270.0)), "the bar's own");
        test_overlay(None);
    }

    /// A `::before` or `::after` placed by its sides and size is a box
    /// there, not a layer over its whole element: one a theme makes, and
    /// one of TIDAL's own a theme only restyles (a tab's line under it,
    /// `button._button_wl3o7_17::after`, across the tab's bottom), which
    /// keeps TIDAL's place. Where TIDAL makes no such box, a rule without
    /// `content` draws nothing.
    #[test]
    fn a_placed_pseudo_element_is_a_box_of_its_own() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let red = Color32::from_rgb(200, 10, 10);
        let green = Color32::from_rgb(10, 200, 10);
        let blue = Color32::from_rgb(10, 10, 200);
        let mut o = DomOverlay {
            version: 71,
            ..DomOverlay::default()
        };
        // A theme's own box: a 2-point line along the bottom.
        o.hosts.insert(
            "ps-test:made".into(),
            HostOverride {
                before: Some(Style {
                    content: Some("\"\"".into()),
                    position: Some("absolute".into()),
                    left: Some("0".into()),
                    bottom: Some("0".into()),
                    width: Some("100%".into()),
                    height: Some("2px".into()),
                    background_color: Some("rgb(200, 10, 10)".into()),
                    ..Style::default()
                }),
                ..HostOverride::default()
            },
        );
        // TIDAL's own box, recoloured and given a height.
        let restyled = |color: &str| HostOverride {
            after: Some(Style {
                height: Some("3px".into()),
                background_color: Some(color.into()),
                ..Style::default()
            }),
            ..HostOverride::default()
        };
        o.hosts
            .insert("ps-test:tab".into(), restyled("rgb(10, 200, 10)"));
        o.hosts
            .insert("ps-test:plain".into(), restyled("rgb(10, 10, 200)"));
        test_overlay(Some(o));
        let node = |key: &str, tag: &'static str, class: &str, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: (key != "ps-test:root").then(|| "ps-test:root".to_string()),
            tag: tag.into(),
            attrs: if class.is_empty() {
                Vec::new()
            } else {
                vec![("class".into(), class.to_string().into())]
            },
            rect: Some(rect),
            ..HostNode::default()
        };
        let tree = Arc::new(HostTree {
            nodes: vec![
                node("ps-test:root", "div", "", [0.0, 0.0, 600.0, 400.0]),
                node("ps-test:made", "div", "", [10.0, 10.0, 200.0, 100.0]),
                node(
                    "ps-test:tab",
                    "button",
                    "_button_wl3o7_17",
                    [10.0, 150.0, 80.0, 40.0],
                ),
                // No such box in TIDAL: a name the table has none for.
                node(
                    "ps-test:plain",
                    "div",
                    "_trackContent_7b758a9",
                    [10.0, 250.0, 80.0, 40.0],
                ),
            ],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        fn find(shape: &egui::Shape, fill: Color32) -> Option<Rect> {
            match shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                egui::Shape::Vec(all) => all.iter().find_map(|s| find(s, fill)),
                _ => None,
            }
        }
        let at = |fill: Color32| output.shapes.iter().find_map(|c| find(&c.shape, fill));
        let boxed = |x: f32, y: f32, w: f32, h: f32| {
            Some(Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)))
        };
        assert_eq!(at(red), boxed(10.0, 108.0, 200.0, 2.0), "the theme's own");
        assert_eq!(
            at(green),
            boxed(10.0, 187.0, 80.0, 3.0),
            "TIDAL's, restyled"
        );
        assert_eq!(at(blue), None, "no such box in TIDAL");
        test_overlay(None);
    }

    /// A moved element whose box a part paints is still laid out by the
    /// theme's padding where no part reads that padding (a shelf's 1.1em
    /// under `translateX(-1em)`: its cards 3.4 right of where they are with
    /// no theme, TIDAL 2.47.0); a part that reads the padding lays it out
    /// itself.
    #[test]
    fn padding_no_part_reads_moves_what_a_moved_element_holds() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let free = Color32::from_rgb(9, 8, 7);
        let read = Color32::from_rgb(7, 8, 9);
        let padded = || HostOverride {
            style: Style {
                transform: Some("translateX(-14px)".into()),
                padding_left: Some("15px".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let mut o = DomOverlay {
            version: 81,
            ..DomOverlay::default()
        };
        o.hosts.insert("pad-test:free".into(), padded());
        o.hosts.insert("pad-test:read".into(), padded());
        test_overlay(Some(o));
        let node = |key: &str, parent: Option<&str>, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        let root = "pad-test:root";
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(root, None, [0.0, 0.0, 600.0, 400.0]),
                node("pad-test:free", Some(root), [40.0, 20.0, 400.0, 100.0]),
                node("pad-test:read", Some(root), [40.0, 220.0, 400.0, 100.0]),
            ],
            ..HostTree::default()
        });
        // A part paints both boxes; one of them reads the padding too.
        underlay::claim_key("pad-test:free");
        underlay::claim_key("pad-test:read");
        underlay::claim_layout_of("pad-test:read");
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let at = |x: f32, y: f32| Rect::from_min_size(egui::pos2(x, y), egui::vec2(50.0, 14.0));
            ui.painter().rect_filled(at(60.0, 30.0), 0, free);
            ui.painter().rect_filled(at(60.0, 230.0), 0, read);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        let at = |fill: Color32| {
            output.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect.min),
                _ => None,
            })
        };
        assert_eq!(at(free), Some(egui::pos2(60.0 - 14.0 + 15.0, 30.0)));
        assert_eq!(at(read), Some(egui::pos2(60.0 - 14.0, 230.0)));
        test_overlay(None);
    }

    /// Every collection cell is laid out by the first one's box, so the
    /// theme's padding on a later cell is not applied again to what a moved
    /// cell holds (the cotton candy singles' cells: `padding: 1.2em` under
    /// `translatex(.5em)`).
    #[test]
    fn a_later_collection_cells_padding_is_applied_once() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let inside = Color32::from_rgb(9, 8, 7);
        let mut o = DomOverlay {
            version: 91,
            ..DomOverlay::default()
        };
        for i in 0..2 {
            o.hosts.insert(
                dom_anchors::keys::card_cell(i),
                HostOverride {
                    style: Style {
                        transform: Some("translateX(7px)".into()),
                        padding: Some("17px".into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
        }
        test_overlay(Some(o));
        note(|f| f.page = Some(dom_anchors::Page::default()));
        let cell = |i: usize| {
            Rect::from_min_size(
                egui::pos2(20.0 + 300.0 * i as f32, 20.0),
                egui::vec2(240.0, 300.0),
            )
        };
        let node = |key: String, rect: Rect| HostNode {
            key,
            tag: "div".into(),
            rect: super::rect(rect),
            ..HostNode::default()
        };
        let tree = Arc::new(HostTree {
            nodes: (0..2)
                .map(|i| node(dom_anchors::keys::card_cell(i), cell(i)))
                .collect(),
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for i in 0..2 {
                collection_cell(ui, cell(i));
                grid_card(cell(i).shrink(17.0), false);
            }
            let at =
                Rect::from_min_size(cell(1).min + egui::vec2(30.0, 30.0), egui::vec2(50.0, 14.0));
            ui.painter().rect_filled(at, 0, inside);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        let at = output.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.fill == inside => Some(r.rect.min),
            _ => None,
        });
        assert_eq!(at, Some(cell(1).min + egui::vec2(30.0 + 7.0, 30.0)));
        test_overlay(None);
    }

    /// A plugin that moves the open menu's box (`style.left`, as
    /// right-click-context-menu does to bring TIDAL's menu to the pointer)
    /// has the menu drawn there; with nothing set it opens under its
    /// button as before.
    #[test]
    fn a_menu_opens_where_a_plugin_puts_its_box() {
        use crate::luna::dom::{HostOverride, Style};
        let open_at = |left: Option<&str>| {
            let mut o = DomOverlay {
                version: 111,
                ..DomOverlay::default()
            };
            if let Some(left) = left {
                o.hosts.insert(
                    dom_anchors::keys::CONTEXT_MENU_BOX.into(),
                    HostOverride {
                        style: Style {
                            left: Some(left.into()),
                            ..Style::default()
                        },
                        ..HostOverride::default()
                    },
                );
            }
            test_overlay(Some(o));
            let ctx = egui::Context::default();
            let id = egui::Id::new("menu-place-test");
            let mut at = None;
            for _ in 0..3 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let button = ui.put(
                        Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(30.0, 20.0)),
                        egui::Button::new("..."),
                    );
                    super::super::widgets::menu_popup(&button)
                        .id(id)
                        .open(true)
                        .show(|ui| ui.label("Play next"));
                });
                output.textures_delta.clear();
                at = egui::Popup::position_of_id(&ctx, id)
                    .or_else(|| ctx.memory(|m| m.area_rect(id)).map(|r| r.min));
            }
            test_overlay(None);
            at
        };
        let native = open_at(None).expect("the menu opens");
        assert!(
            (native.x - 40.0).abs() < 1.0,
            "under its button: {native:?}"
        );
        let moved = open_at(Some("300px")).expect("the menu opens");
        assert!(
            (moved.x - 300.0).abs() < 1.0,
            "where the plugin put it: {moved:?}"
        );
        assert!((moved.y - native.y).abs() < 1.0, "at the same height");
    }

    /// The colours of what a part drew inside an element a theme filters
    /// are filtered, and what lies outside is not.
    #[test]
    fn what_is_drawn_in_a_filtered_element_is_filtered() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let grey = Color32::from_rgb(200, 200, 200);
        let mut o = DomOverlay {
            version: 41,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "filter-test:dim".into(),
            HostOverride {
                style: Style {
                    filter: Some("brightness(0.5) opacity(50%)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let node = |key: &str, parent: Option<&str>, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        let root = "filter-test:root";
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(root, None, [0.0, 0.0, 400.0, 300.0]),
                node("filter-test:dim", Some(root), [10.0, 20.0, 100.0, 40.0]),
            ],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let at = |x: f32, y: f32| Rect::from_min_size(egui::pos2(x, y), egui::vec2(50.0, 14.0));
            ui.painter().rect_filled(at(20.0, 30.0), 0, grey);
            ui.painter().rect_filled(at(200.0, 30.0), 0, grey);
            // "The words' own colour" is no colour to filter.
            ui.painter()
                .rect_filled(at(21.0, 44.0), 0, Color32::PLACEHOLDER);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        assert!(
            output.shapes.iter().any(|c| matches!(&c.shape,
                egui::Shape::Rect(r) if r.fill == Color32::PLACEHOLDER)),
            "the stand-in colour is kept"
        );
        let fill_at = |x: f32| {
            output.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.rect.min.x == x && r.rect.width() == 50.0 => {
                    Some(r.fill.to_srgba_unmultiplied())
                }
                _ => None,
            })
        };
        let dim = fill_at(20.0).expect("the filtered box");
        assert!(
            (99..=101).contains(&dim[0]) && dim[0] == dim[1] && dim[1] == dim[2],
            "half as bright: {dim:?}"
        );
        assert!((126..=129).contains(&dim[3]), "half see-through: {dim:?}");
        assert_eq!(fill_at(200.0), Some([200, 200, 200, 255]));
        test_overlay(None);
    }

    /// Words drawn in an element a theme colours take the colour, where no
    /// part colours them from the theme and the element holds no other
    /// element: an element that holds others leaves its words to them, and
    /// a claimed one to its part.
    #[test]
    fn words_in_an_element_a_theme_colours_take_the_colour() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let pink = Color32::from_rgb(250, 10, 200);
        let coloured = || HostOverride {
            style: Style {
                color: Some("rgb(250, 10, 200)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let mut o = DomOverlay {
            version: 51,
            ..DomOverlay::default()
        };
        o.hosts.insert("ink-test:row".into(), coloured());
        o.hosts.insert("ink-test:title".into(), coloured());
        o.hosts.insert("ink-test:taken".into(), coloured());
        test_overlay(Some(o));
        let node = |key: &str, parent: Option<&str>, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        let root = "ink-test:root";
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(root, None, [0.0, 0.0, 600.0, 300.0]),
                node("ink-test:row", Some(root), [10.0, 20.0, 400.0, 40.0]),
                // An element in the row: the row's words are its elements'.
                node(
                    "ink-test:cell",
                    Some("ink-test:row"),
                    [300.0, 20.0, 100.0, 40.0],
                ),
                // An element with words of its own.
                node("ink-test:title", Some(root), [10.0, 70.0, 400.0, 30.0]),
                node("ink-test:taken", Some(root), [10.0, 120.0, 400.0, 40.0]),
            ],
            ..HostTree::default()
        });
        underlay::claim_words_of("ink-test:taken");
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let write = |x: f32, y: f32| {
                ui.painter().text(
                    egui::pos2(x, y),
                    egui::Align2::LEFT_TOP,
                    "Words",
                    egui::FontId::proportional(14.0),
                    Color32::WHITE,
                );
            };
            write(20.0, 30.0);
            write(310.0, 30.0);
            write(20.0, 75.0);
            write(20.0, 130.0);
            write(20.0, 230.0);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        let ink_at = |x: f32, y: f32| {
            output.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.pos == egui::pos2(x, y) => Some(t.override_text_color),
                _ => None,
            })
        };
        assert_eq!(
            ink_at(20.0, 75.0),
            Some(Some(pink)),
            "the title's own words"
        );
        assert_eq!(ink_at(20.0, 30.0), Some(None), "words in a row of elements");
        assert_eq!(ink_at(310.0, 30.0), Some(None), "a smaller element's words");
        assert_eq!(ink_at(20.0, 130.0), Some(None), "a part colours these");
        assert_eq!(ink_at(20.0, 230.0), Some(None), "outside");
        test_overlay(None);
    }

    /// An icon a theme colours and no part reads is drawn in the colour: its
    /// own `color`, or the `fill` of what it holds; each shape as
    /// see-through as it was, a claimed icon left to its part.
    #[test]
    fn an_icon_a_theme_colours_takes_the_colour() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let pink = Color32::from_rgb(250, 10, 200);
        let green = Color32::from_rgb(10, 200, 50);
        let mut o = DomOverlay {
            version: 52,
            ..DomOverlay::default()
        };
        let coloured = || HostOverride {
            style: Style {
                color: Some("rgb(250, 10, 200)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        o.hosts.insert("icon-test:own".into(), coloured());
        o.hosts.insert("icon-test:taken".into(), coloured());
        o.hosts.insert(
            "icon-test:use".into(),
            HostOverride {
                style: Style {
                    fill: Some("rgb(10, 200, 50)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let node =
            |key: &str, parent: Option<&str>, tag: &'static str, rect: Option<[f32; 4]>| HostNode {
                key: key.into(),
                parent: parent.map(str::to_string),
                tag: tag.into(),
                rect,
                ..HostNode::default()
            };
        let root = "icon-test:root";
        let at = |x: f32| Some([x, 10.0, 20.0, 20.0]);
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(root, None, "div", Some([0.0, 0.0, 600.0, 100.0])),
                node("icon-test:own", Some(root), "svg", at(10.0)),
                node("icon-test:sprite", Some(root), "svg", at(110.0)),
                node("icon-test:use", Some("icon-test:sprite"), "use", None),
                node("icon-test:taken", Some(root), "svg", at(210.0)),
                node("icon-test:plain", Some(root), "svg", at(310.0)),
            ],
            ..HostTree::default()
        });
        underlay::claim_words_of("icon-test:taken");
        let faint = Color32::from_white_alpha(128);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let draw = |x: f32, colour: Color32| {
                ui.painter().line_segment(
                    [egui::pos2(x, 20.0), egui::pos2(x + 12.0, 20.0)],
                    egui::Stroke::new(1.0, colour),
                );
            };
            draw(14.0, Color32::WHITE);
            draw(114.0, faint);
            draw(214.0, Color32::WHITE);
            draw(314.0, Color32::WHITE);
            draw(414.0, Color32::WHITE);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        let ink_at = |x: f32| {
            output.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::LineSegment { points, stroke } if points[0].x == x => {
                    Some(stroke.color)
                }
                _ => None,
            })
        };
        assert_eq!(ink_at(14.0), Some(pink), "the icon's own colour");
        assert_eq!(
            ink_at(114.0),
            Some(green.gamma_multiply(128.0 / 255.0)),
            "the fill of what it holds, as see-through as it was"
        );
        assert_eq!(ink_at(214.0), Some(Color32::WHITE), "a part colours this");
        assert_eq!(ink_at(314.0), Some(Color32::WHITE), "no colour given");
        assert_eq!(ink_at(414.0), Some(Color32::WHITE), "outside");
        test_overlay(None);
    }

    /// A background clipped to an element's words is not its box's fill.
    #[test]
    fn a_background_clipped_to_the_words_is_no_box() {
        use crate::luna::dom::{HostOverride, Style};
        let key = "clip-test:input";
        let host = |clip: Option<&str>| HostOverride {
            style: Style {
                background_color: Some("rgb(1, 0, 12)".into()),
                background_clip: clip.map(str::to_string),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let look = |clip: Option<&str>, version: u64| {
            let mut o = DomOverlay {
                version,
                ..DomOverlay::default()
            };
            o.hosts.insert(key.into(), host(clip));
            test_overlay(Some(o));
            anchor_look(key).map(|l| l.fill)
        };
        assert_eq!(look(None, 7), Some(Some(Color32::from_rgb(1, 0, 12))));
        assert_eq!(look(Some("text"), 8), None, "the words' paint, not a fill");
        test_overlay(None);
    }

    /// A theme's box on an element no native part paints from is painted
    /// at the end of the pass, under what the pass drew inside the element
    /// and over what it drew round it; one a part paints itself is left
    /// to that part.
    #[test]
    fn a_box_no_part_paints_goes_under_its_elements_content() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let red = Color32::from_rgb(200, 0, 0);
        let blue = Color32::from_rgb(0, 0, 200);
        let behind = Color32::from_rgb(1, 2, 3);
        let content = Color32::from_rgb(4, 5, 6);
        let fill = |c: &str| HostOverride {
            style: Style {
                background_color: Some(c.into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let mut o = DomOverlay {
            version: 5,
            ..DomOverlay::default()
        };
        o.hosts
            .insert("underlay-test:free".into(), fill("rgb(200, 0, 0)"));
        o.hosts
            .insert("underlay-test:taken".into(), fill("rgb(0, 0, 200)"));
        test_overlay(Some(o));
        let node = |key: &str, parent: Option<&str>, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        let root = "underlay-test:root";
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(root, None, [0.0, 0.0, 400.0, 300.0]),
                node("underlay-test:free", Some(root), [10.0, 20.0, 100.0, 40.0]),
                node("underlay-test:taken", Some(root), [10.0, 80.0, 100.0, 40.0]),
            ],
            ..HostTree::default()
        });
        claim_box("underlay-test:taken");
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let at = |x: f32, y: f32, w: f32, h: f32| {
                Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
            };
            // The part's own fill, then the element's words.
            ui.painter()
                .rect_filled(at(0.0, 0.0, 400.0, 300.0), 0, behind);
            ui.painter()
                .rect_filled(at(20.0, 30.0, 50.0, 14.0), 0, content);
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        output.textures_delta.clear();
        fn fills(shape: &egui::Shape, out: &mut Vec<(Color32, egui::Pos2)>) {
            match shape {
                egui::Shape::Rect(r) => out.push((r.fill, r.rect.min)),
                egui::Shape::Vec(all) => all.iter().for_each(|s| fills(s, out)),
                _ => {}
            }
        }
        let mut drawn = Vec::new();
        output
            .shapes
            .iter()
            .for_each(|c| fills(&c.shape, &mut drawn));
        drawn.retain(|(c, _)| [red, blue, behind, content].contains(c));
        assert_eq!(
            drawn,
            vec![
                (behind, egui::pos2(0.0, 0.0)),
                (red, egui::pos2(10.0, 20.0)),
                (content, egui::pos2(20.0, 30.0)),
            ]
        );
        test_overlay(None);
    }

    /// A theme's `::before` words sit at the element's corner moved by the
    /// box's margins and `translate` (Tidal TUI's `Tabs`: `margin: -10px
    /// -8px`; `Playing`: `margin: 10px 4px; transform: translateY(-20px)`),
    /// in the element's colour when the box names none; a button has its
    /// label too (`▶` on Play), and a transparent label draws nothing.
    #[test]
    fn a_themes_box_labels_sit_where_its_margins_put_them() {
        use crate::luna::dom::{HostOverride, Style};
        let label = |before: Style, own: Style| HostOverride {
            style: own,
            before: Some(before),
            ..HostOverride::default()
        };
        let mut o = DomOverlay::default();
        o.hosts.insert(
            "nav".into(),
            label(
                Style {
                    content: Some("Tabs".into()),
                    margin: Some("-10px -8px".into()),
                    ..Style::default()
                },
                Style {
                    color: Some("rgb(200, 200, 200)".into()),
                    ..Style::default()
                },
            ),
        );
        o.hosts.insert(
            "bar".into(),
            label(
                Style {
                    content: Some("Playing".into()),
                    margin: Some("10px 4px".into()),
                    transform: Some("translateY(-20px)".into()),
                    color: Some("#fff".into()),
                    ..Style::default()
                },
                Style::default(),
            ),
        );
        o.hosts.insert(
            "play".into(),
            label(
                Style {
                    content: Some("▶".into()),
                    ..Style::default()
                },
                Style::default(),
            ),
        );
        o.hosts.insert(
            "next".into(),
            label(
                Style {
                    content: Some("⏭".into()),
                    ..Style::default()
                },
                Style {
                    color: Some("transparent".into()),
                    ..Style::default()
                },
            ),
        );
        // Tidalify's `._title_a453dad:after { content: 'LIFY' }`: after the
        // title bar's name.
        o.hosts.insert(
            "title".into(),
            HostOverride {
                after: Some(Style {
                    content: Some("LIFY".into()),
                    ..Style::default()
                }),
                ..HostOverride::default()
            },
        );
        // Tidal TUI's `Main`: `padding: 0 3px; margin: 64px 5px`, its words
        // inside the padding (TIDAL: the sidebar's edge + 8, 64 down).
        o.hosts.insert(
            "main".into(),
            label(
                Style {
                    content: Some("Main".into()),
                    margin: Some("64px 5px".into()),
                    padding: Some("0 3px".into()),
                    ..Style::default()
                },
                Style::default(),
            ),
        );
        // A picture for content is not words to write out.
        o.hosts.insert(
            "pic".into(),
            label(
                Style {
                    content: Some("url(\"data:image/svg+xml,%3Csvg\")".into()),
                    ..Style::default()
                },
                Style::default(),
            ),
        );
        let tags = BTreeMap::from([
            ("pic", ("div", false)),
            ("main", ("main", false)),
            ("title", ("div", true)),
            ("nav", ("div", false)),
            ("bar", ("div", false)),
            ("play", ("button", false)),
            ("next", ("button", false)),
        ]);
        let labels = host_labels(&o, &tags, &BTreeMap::new(), [1280.0, 800.0]);
        let find = |k: &str| labels.iter().find(|l| l.key == k);
        let nav = find("nav").expect("Tabs");
        assert_eq!(nav.offset, egui::vec2(-8.0, -10.0));
        assert_eq!(nav.color, Some(Color32::from_gray(200)));
        assert_eq!(nav.size, 14.0);
        let bar = find("bar").expect("Playing");
        assert_eq!(bar.offset, egui::vec2(4.0, -10.0));
        assert_eq!(find("main").expect("Main").offset, egui::vec2(8.0, 64.0));
        assert!(
            find("title").is_some_and(|l| l.after_words),
            "after the name"
        );
        assert!(!nav.after_words && !bar.after_words);
        assert!(
            find("play").is_some(),
            "a button's own label, as Chromium draws it"
        );
        assert!(find("next").is_none(), "a transparent label");
        assert!(find("pic").is_none(), "a picture is no label");
    }

    #[test]
    fn host_labels_center_translated_icons_parse_rotation_font_and_svg_url() {
        let mut o = DomOverlay {
            version: 696,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "play".into(),
            HostOverride {
                before: Some(Style {
                    content: Some("▶".into()),
                    position: Some("absolute".into()),
                    transform: Some("translate(3px, -3px)".into()),
                    font_family: Some("monospace".into()),
                    ..Style::default()
                }),
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "vol".into(),
            HostOverride {
                before: Some(Style {
                    content: Some("V".into()),
                    position: Some("absolute".into()),
                    transform: Some("translateX(-2px) rotate(180deg)".into()),
                    ..Style::default()
                }),
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "logo".into(),
            HostOverride {
                before: Some(Style {
                    content_image: Some("data:image/svg+xml,%3Csvg%3E%3C/svg%3E".into()),
                    transform: Some("translateX(-40px) scale(0.13)".into()),
                    ..Style::default()
                }),
                ..HostOverride::default()
            },
        );
        let tags = BTreeMap::from([
            ("play", ("button", false)),
            ("vol", ("button", false)),
            ("logo", ("div", false)),
        ]);
        let labels = host_labels(&o, &tags, &BTreeMap::new(), [1280.0, 800.0]);
        let play = labels.iter().find(|l| l.key == "play").expect("play label");
        assert!(
            play.center_x && play.center_y,
            "translated icon button stays centered"
        );
        assert_eq!(play.offset, egui::vec2(3.0, -3.0));
        assert_eq!(play.font_family.as_deref(), Some("monospace"));

        let vol = labels.iter().find(|l| l.key == "vol").expect("vol label");
        assert!(vol.center_x && vol.center_y);
        assert!((vol.rotation - std::f32::consts::PI).abs() < 1e-4);
        assert_eq!(vol.offset, egui::vec2(-2.0, 0.0));

        let logo = labels
            .iter()
            .find(|l| l.key == "logo")
            .expect("svg logo label");
        assert!(logo.text.is_empty());
        assert_eq!(
            logo.image_url.as_deref(),
            Some("data:image/svg+xml,%3Csvg%3E%3C/svg%3E")
        );
        assert!((logo.scale - 0.13).abs() < 1e-4);
        assert_eq!(logo.offset, egui::vec2(-40.0, 0.0));
    }

    /// An outline follows its box's corners: the cotton candy family rings
    /// each round navigation pill (`outline: 2px solid; border-radius:
    /// 2em`), which TIDAL draws round. Tidalfast drew square rings.
    #[test]
    fn a_host_outline_follows_its_boxs_corners() {
        use crate::luna::dom::{HostOverride, Style};
        let mut o = DomOverlay::default();
        o.hosts.insert(
            "pill".into(),
            HostOverride {
                style: Style {
                    outline: Some("2px solid #ffffff".into()),
                    border_radius: Some("20px".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        let outlines = host_outlines(&o, &BTreeMap::new(), [1280.0, 800.0]);
        assert_eq!(outlines.len(), 1);
        assert_eq!(outlines[0].radius, egui::CornerRadius::same(20));
    }

    /// A radial gradient in a rounded box stays inside its corners: the
    /// cotton candy family's track list panel (`border-radius: 1.1em`, a
    /// gradient darker at its edge) showed square dark corners outside its
    /// rounded border.
    #[test]
    fn a_radial_gradient_keeps_inside_rounded_corners() {
        let r = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 100.0));
        let corner = egui::CornerRadius::same(20);
        let mesh = radial_box_mesh(
            "radial-gradient(ellipse 70% 70% at 50% 50%, #ffffff00, #000000ff)",
            r,
            Some(corner),
        )
        .expect("the gradient");
        // Up to the rounded corner along its diagonal, and no further for
        // opaque interior vertices; transparent AA fringe vertices sit within
        // 0.55 px outside the rounded boundary.
        let out = 20.0 * (std::f32::consts::SQRT_2 - 1.0);
        let opaque_reach = mesh
            .vertices
            .iter()
            .filter(|v| v.color.a() > 0)
            .map(|v| v.pos.distance(egui::pos2(0.0, 0.0)))
            .fold(f32::MAX, f32::min);
        assert!((opaque_reach - out).abs() < 0.75, "{opaque_reach}");
        let (min, max) = mesh.vertices.iter().filter(|v| v.color.a() > 0).fold(
            (egui::Pos2::new(f32::MAX, f32::MAX), egui::Pos2::ZERO),
            |(min, max), v| (min.min(v.pos), max.max(v.pos)),
        );
        assert!(min.distance(r.min) < 0.8 && max.distance(r.max) < 0.8);
        assert!(
            mesh.vertices.iter().any(|v| v.color.a() == 0),
            "rounded clipped mesh should emit a transparent AA outer fringe"
        );
        assert!(
            mesh.vertices.iter().all(|v| r.expand(0.6).contains(v.pos)),
            "AA fringe vertices must remain within 0.6 px of the box"
        );
    }

    /// A pill's corners meet on its middle line, and the top ones are as
    /// round as the bottom ones.
    #[test]
    fn a_pills_four_corners_are_all_pulled_in() {
        let r = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 40.0));
        let corner = egui::CornerRadius::same(20);
        // By the corners' own circles, no opaque vertex is left in a corner,
        // and outer AA fringe vertices sit within 0.55 px of the radius.
        let mesh = radial_box_mesh(
            "radial-gradient(ellipse 60% 170% at 60% 107%, #e6e6e6 0%, #fff 50%, #eee 100%)",
            r,
            Some(corner),
        )
        .expect("the gradient");
        assert!(!mesh.vertices.is_empty());
        for v in &mesh.vertices {
            let max_d = if v.color.a() == 0 { 20.6 } else { 20.01 };
            for (beyond, centre) in [(v.pos.x < 20.0, 20.0), (v.pos.x > 100.0, 100.0)] {
                if beyond {
                    let d = v.pos.distance(egui::pos2(centre, 20.0));
                    assert!(d <= max_d, "{:?} a={} d={d}", v.pos, v.color.a());
                }
            }
        }
    }

    /// A browser clips a rounded box's gradient: what reaches the rounded
    /// edge has the colour the gradient has there. Points pulled in to the
    /// edge kept theirs, a rim of the strong middle along it.
    #[test]
    fn a_radial_in_a_pill_is_cut_at_the_edge_not_pressed_to_it() {
        let r = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 40.0));
        let corner = egui::CornerRadius::same(20);
        let mesh = radial_box_mesh(
            "radial-gradient(ellipse 60% 60% at 100% 100%, #ff000080 10%, #ff000000 40%)",
            r,
            Some(corner),
        )
        .expect("the gradient");
        assert!(!mesh.vertices.is_empty());
        assert!(mesh.vertices.iter().any(|v| v.color.a() > 60));
        for v in mesh.vertices.iter().filter(|v| v.color.a() > 0) {
            let d = v.pos - r.right_bottom();
            let t = (d.x / 72.0).hypot(d.y / 24.0);
            let want = 128.0 * (1.0 - ((t - 0.1) / 0.3).clamp(0.0, 1.0));
            assert!(
                (f32::from(v.color.a()) - want).abs() <= 24.0,
                "{:?} {} {want}",
                v.pos,
                v.color.a()
            );
        }
    }

    /// A shadow moved off its box shows past it, strongest by the box, and
    /// a hard one (no blur) shows at all.
    #[test]
    fn a_moved_shadow_fills_what_it_shows_past_its_box() {
        let r = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 40.0));
        let corner = egui::CornerRadius::same(20);
        let meshes = |blur: u8| {
            let shape = outer_shadow_shape(
                r,
                corner,
                egui::epaint::Shadow {
                    offset: [0, 4],
                    blur,
                    spread: 0,
                    color: Color32::BLACK,
                },
            );
            let egui::Shape::Vec(shapes) = shape else {
                panic!("no shadow");
            };
            shapes
                .into_iter()
                .filter_map(|s| match s {
                    egui::Shape::Mesh(m) => Some(m),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        // Under the box's bottom edge, down to the shadow's.
        let alpha_at = |mesh: &egui::Mesh, x: f32, y: f32| {
            mesh.vertices
                .iter()
                .find(|v| (v.pos.x - x).abs() < 25.0 && (v.pos.y - y).abs() < 0.01)
                .map(|v| v.color.a())
        };
        let soft = meshes(12);
        let band = soft.first().expect("the band");
        let (near, far) = (
            alpha_at(band, 100.0, 40.0).expect("along the box"),
            alpha_at(band, 100.0, 44.25).expect("along the shadow's edge"),
        );
        assert!((i32::from(far) - 128).abs() <= 2, "{far}");
        assert!(near > far, "{near} {far}");
        assert!(band.vertices.iter().all(|v| v.pos.y >= 19.9), "up");
        let hard = meshes(0);
        assert_eq!(
            alpha_at(hard.first().expect("a hard shadow"), 100.0, 44.25),
            Some(255)
        );
    }

    /// An elliptical radial gradient with its stop positions, drawn in a
    /// rounded box, keeps every ring inside the corners, and its stops'
    /// places along the ray are those of the plain gradient.
    #[test]
    fn a_radial_centred_outside_its_box_stays_in_its_corners() {
        let r = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 40.0));
        let corner = egui::CornerRadius::same(20);
        let mesh = radial_box_mesh(
            "radial-gradient(ellipse 60% 170% at 60% 107%, #e6e6e6 0%, #fff 50%, #eee 100%)",
            r,
            Some(corner),
        )
        .expect("the gradient");
        assert!(!mesh.vertices.is_empty());
        let outline = rounded_outline(r, corner);
        for v in &mesh.vertices {
            let tol = if v.color.a() == 0 { 0.6 } else { 0.01 };
            for (i, &a) in outline.iter().enumerate() {
                let b = outline[(i + 1) % outline.len()];
                let (edge, to) = (b - a, v.pos - a);
                assert!(
                    edge.x * to.y - edge.y * to.x >= -tol * edge.length(),
                    "{:?} a={}",
                    v.pos,
                    v.color.a()
                );
            }
        }
    }

    #[test]
    fn an_ellipse_radial_follows_rounded_corners() {
        let r = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 100.0));
        let corner = egui::CornerRadius::same(20);
        let Some(PageLayer::Radial {
            center,
            stops,
            at,
            ellipse,
            size,
            ..
        }) = page_layer("radial-gradient(ellipse at 50% 50%, red, blue 40%, green)")
        else {
            panic!("not a radial gradient");
        };
        let middle = egui::pos2(r.width() * center[0], r.height() * center[1]);
        let radii = radial_radii(r, middle, ellipse, size);
        let rounded = radial_mesh(r, middle, radii, &stops, &at, Some(corner)).unwrap();
        let plain = radial_mesh(r, middle, radii, &stops, &at, None).unwrap();
        let inside = |p: egui::Pos2, pad: f32| {
            let c = egui::pos2(p.x.clamp(20.0, 180.0), p.y.clamp(20.0, 80.0));
            r.expand(pad).contains(p) && p.distance(c) <= 20.0 + pad
        };
        assert!(
            rounded
                .vertices
                .iter()
                .all(|v| inside(v.pos, if v.color.a() == 0 { 0.6 } else { 0.01 }))
        );
        assert!(plain.vertices.iter().any(|v| !inside(v.pos, 0.01)));
        // The blue ring at 40 % lies well inside the box and does not move.
        let blue = |m: &egui::Mesh| -> Vec<egui::Pos2> {
            m.vertices
                .iter()
                .filter(|v| v.color == Color32::BLUE)
                .map(|v| v.pos)
                .collect()
        };
        let kept = blue(&rounded);
        assert!(blue(&plain).iter().all(|p| kept.contains(p)));
        assert!(!blue(&plain).is_empty());
    }

    /// star-ratings and AltPlay listen for clicks on the page, which gives
    /// the filter pill's anchor an override with only `listens`: the
    /// Tracks and playlist filter lost its native outline, as if a theme
    /// had styled the box. Only a rule that styles it takes it away.
    #[test]
    fn a_listener_alone_keeps_the_filters_outline() {
        let key = dom_anchors::keys::PAGE_FILTER_BOX;
        let styled_with = |o: HostOverride| {
            test_overlay(Some(DomOverlay {
                version: 1,
                hosts: [(key.to_string(), o)].into_iter().collect(),
                ..DomOverlay::default()
            }));
            let ctx = egui::Context::default();
            let mut styled = false;
            for _ in 0..2 {
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    styled = filter_box(
                        ui,
                        Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 42.0)),
                    );
                })
                .textures_delta
                .clear();
            }
            test_overlay(None);
            styled
        };
        assert!(!styled_with(HostOverride {
            listens: vec!["click".into(), "mousedown".into()],
            ..HostOverride::default()
        }));
        // A font and a text colour reach the box without painting one:
        // TIDAL 2.46.0 keeps its outline under them (Meteor Night,
        // Minimalist Black, Giorgeous, captured).
        assert!(!styled_with(HostOverride {
            style: Style {
                font_family: Some("Doto, sans-serif".into()),
                color: Some("#ffffff".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        }));
        assert!(styled_with(HostOverride {
            style: Style {
                background_color: Some("#ff000033".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        }));
    }

    /// uwu-ifier and korean-translation rewrite every text node they meet.
    /// Of the texts Tidalfast gives plugins, the page's title, the play
    /// queue's heading, a menu row's label and the artist and album links
    /// of rows and the player bar were drawn native whatever the plugin
    /// wrote; they show its words now, and the DOM keeps the native ones.
    #[test]
    fn words_plugins_write_over_titles_menus_and_links_are_drawn() {
        use crate::api::models::ArtistRef;
        use crate::luna::dom::HostOverride;
        let written = |t: &str| HostOverride {
            text: Some(t.into()),
            ..HostOverride::default()
        };
        let list = "playlist:pl1";
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        for (key, t) in [
            (
                dom_anchors::keys::PAGE_TITLE.to_string(),
                "Wate nyight focus",
            ),
            (
                format!("{}:label", dom_anchors::keys::menu_item(0)),
                "재생 다음",
            ),
            (
                dom_anchors::keys::row_cell(list, 0, "artist:1"),
                "Khwuangbin",
            ),
        ] {
            o.hosts.insert(key, written(t));
        }
        test_overlay(Some(o));
        assert_eq!(page_title_text("Late night focus"), "Wate nyight focus");
        assert_eq!(next_menu_label("Play next"), "재생 다음");
        let artists = [
            ArtistRef {
                id: Some("a".into()),
                name: "Bonobo".into(),
                ..ArtistRef::default()
            },
            ArtistRef {
                id: Some("b".into()),
                name: "Khruangbin".into(),
                ..ArtistRef::default()
            },
        ];
        let shown = artist_names(&artists, |i| {
            dom_anchors::keys::row_cell(list, 0, &format!("artist:{i}"))
        });
        let names: Vec<&str> = shown.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Bonobo", "Khwuangbin"]);
        assert_eq!(shown[1].id.as_deref(), Some("b"), "the link stays");
        // A menu row draws the plugin's words.
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let palette = crate::theme::Palette::dark();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            super::super::widgets::menu_item(ui, &palette, None, "Play next");
        });
        out.textures_delta.clear();
        let drawn: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        test_overlay(None);
        assert!(drawn.iter().any(|t| t == "재생 다음"), "{drawn:?}");
        assert_eq!(page_title_text("Late night focus"), "Late night focus");
    }

    /// scroll-to-playing colours the playing row's text only. That row's
    /// colours were kept for the whole list, so every row turned turquoise.
    #[test]
    fn a_colour_on_one_rows_text_stays_on_that_row() {
        use crate::luna::dom::HostOverride;
        let list = "playlist:pl1";
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            dom_anchors::keys::row_cell(list, 0, "title-text"),
            HostOverride {
                style: Style {
                    color: Some("rgb(126, 251, 238)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let window = Color32::from_rgb(10, 10, 10);
        let playing = row_text(list, 0, window);
        let other = row_text(list, 1, window);
        let again = row_text(list, 0, window);
        test_overlay(None);
        assert_eq!(
            playing.and_then(|t| t.title),
            Some(Color32::from_rgb(126, 251, 238))
        );
        assert_eq!(other, None);
        assert_eq!(again, playing);
    }

    /// A family plugin elements name is loaded once: an element that goes
    /// away and comes back (radiant-lyrics' lines) does not reload the
    /// fonts, which rebuilds every glyph the app draws.
    #[test]
    fn element_fonts_reload_only_when_a_new_family_is_named() {
        use crate::luna::dom::{Injected, Position, VNode};
        let with_pill = |version: u64, pill: bool| DomOverlay {
            version,
            injected: if pill {
                vec![Injected {
                    anchor: "main".into(),
                    position: Position::Append,
                    nodes: vec![VNode {
                        id: 1,
                        tag: "span".into(),
                        style: Style {
                            font_family: Some("NoSuchFamily, monospace".into()),
                            ..Style::default()
                        },
                        ..VNode::default()
                    }],
                }]
            } else {
                Vec::new()
            },
            ..DomOverlay::default()
        };
        let ctx = egui::Context::default();
        let key = |o: DomOverlay| {
            with(|s| {
                s.vars = o.vars.clone_arc();
                s.overlay = Arc::new(o);
            });
            fonts_tick(&ctx);
            with(|s| s.fonts_key)
        };
        test_overlay(Some(with_pill(1, true)));
        let first = key(with_pill(1, true));
        let gone = key(with_pill(2, false));
        let back = key(with_pill(3, true));
        test_overlay(None);
        assert!(first.is_some_and(|k| k != 0), "{first:?}");
        assert_eq!(gone, first);
        assert_eq!(back, first);
    }

    /// While some rule uses `:hover`, sending new boxes asks for one more
    /// frame, so the element under a pointer that did not move is worked out
    /// from them (a list scrolled under it); without such rules it does not.
    #[test]
    fn new_boxes_recheck_hover_once_while_hover_rules_exist() {
        let delay = |hover: bool| {
            test_overlay(Some(DomOverlay {
                version: 1,
                hover,
                ..DomOverlay::default()
            }));
            let ctx = egui::Context::default();
            let mut out = None;
            // The first frame always asks for another; the last sends
            // boxes again (the bar moved under the still pointer, with a
            // new song, so it goes at once).
            for (step, y) in [500.0, 500.0, 500.0, 510.0].into_iter().enumerate() {
                note(|f| {
                    f.viewport = [800.0, 600.0];
                    f.player = Some(dom_anchors::PlayerBar {
                        rect: Some([0.0, y, 800.0, 90.0]),
                        title: if step == 3 { "Two" } else { "One" }.into(),
                        ..Default::default()
                    });
                });
                let input = egui::RawInput {
                    events: if step == 0 {
                        vec![egui::Event::PointerMoved(egui::pos2(400.0, 520.0))]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                };
                let mut o = ctx.run_ui(input, |ui| {
                    let _ = ui;
                    end_frame(&ctx);
                });
                o.textures_delta.clear();
                out = Some(o);
            }
            let out = out.unwrap();
            test_overlay(None);
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        assert_eq!(delay(true), std::time::Duration::ZERO);
        assert_ne!(delay(false), std::time::Duration::ZERO);
    }

    /// scroll-to-playing marks the playing row with `box-shadow: inset 3px 0
    /// 0 rgb(126, 251, 238)`: a 3-point bar down its left edge. A blurred or
    /// outer shadow is no such edge.
    #[test]
    fn a_sharp_inset_shadow_is_an_edge_bar() {
        use crate::luna::dom::HostOverride;
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        for (key, shadow) in [
            ("a", "inset 3px 0 0 rgb(126, 251, 238) !important"),
            ("b", "inset -2px 0 0 #ff0000"),
            ("c", "0 0 10px rgba(255,107,107,.6)"),
            ("d", "inset 0 0 12px #ff0000"),
        ] {
            o.hosts.insert(
                key.into(),
                HostOverride {
                    style: Style {
                        box_shadow: Some(shadow.into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
        }
        test_overlay(Some(o));
        let edges = ["a", "b", "c", "d"].map(inset_edge);
        test_overlay(None);
        assert_eq!(edges[0], Some((3.0, Color32::from_rgb(126, 251, 238))));
        assert_eq!(edges[1], Some((-2.0, Color32::from_rgb(255, 0, 0))));
        assert_eq!(edges[2], None);
        assert_eq!(edges[3], None);
    }

    /// A theme that declares a family's regular and bold faces gets both: its
    /// bold text is drawn in the bold file, not in the regular one (the
    /// last face declared used to stand for every weight).
    #[test]
    fn a_themes_bold_text_is_drawn_in_its_bold_face() {
        let regular = fastframe_fonts::INTER.to_vec();
        let bold = crate::theme::HANKEN.to_vec();
        let cuts = vec![
            (face_weight(Some("400")), regular.clone()),
            (face_weight(Some("bold")), bold.clone()),
        ];
        let faces = faces_at_weights(cuts).expect("faces");
        let bytes = |at: usize| faces[at].font.as_ref().to_vec();
        assert_eq!(bytes(0), regular, "regular");
        assert_eq!(bytes(3), bold, "bold");
        assert_eq!(bytes(2), bold, "semibold is nearer the bold");
        // And in the fonts egui draws with: the bold family leads with it.
        let ctx = egui::Context::default();
        crate::theme::install_plugin_fonts(
            &ctx,
            &[("Theme Sans".into(), faces)],
            Some("Theme Sans"),
        );
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let fonts = ctx.fonts(|f| f.definitions().clone());
        let lead = |weight: fastframe_fonts::Weight| {
            let key = fonts.families[&weight.family()][0].clone();
            fonts.font_data[&key].font.as_ref().to_vec()
        };
        assert_eq!(lead(fastframe_fonts::Weight::Regular), regular);
        assert_eq!(lead(fastframe_fonts::Weight::Bold), bold);
        // The named family is the regular face.
        let named = &fonts.families[&egui::FontFamily::Name("Theme Sans".into())][0];
        assert_eq!(fonts.font_data[named].font.as_ref(), &regular[..]);
    }

    /// A family a page declares with a 400 and a 900 face (Font Awesome
    /// Free: its solid icons are only in the 900 one) draws bold text in
    /// the 900 face, as CSS matches weights; the regular stays the 400.
    #[test]
    fn a_declared_black_face_draws_the_bold() {
        let regular = fastframe_fonts::INTER.to_vec();
        let black = include_bytes!("../../assets/fonts/NotoEmoji.ttf").to_vec();
        let faces = faces_at_weights(vec![
            ((400.0, None), regular.clone()),
            ((900.0, None), black.clone()),
        ])
        .unwrap();
        assert_eq!(
            faces[3].font.as_ref(),
            black.as_slice(),
            "bold is the 900 face"
        );
        assert_eq!(faces[0].font.as_ref(), regular.as_slice());
    }

    /// `font-weight` as an `@font-face` writes it: a number, a keyword, or a
    /// range for a variable face.
    #[test]
    fn a_declared_font_weight_reads_as_a_cut() {
        assert_eq!(face_weight(None), (400.0, None));
        assert_eq!(face_weight(Some("normal")), (400.0, None));
        assert_eq!(face_weight(Some("700")), (700.0, None));
        assert_eq!(face_weight(Some("bold")), (700.0, None));
        assert_eq!(face_weight(Some("100 900")), (100.0, Some((100.0, 900.0))));
        // A variable face is set to each weight: the same bytes, four weights.
        let faces = faces_at_weights(vec![(
            face_weight(Some("200 900")),
            crate::theme::HANKEN.to_vec(),
        )])
        .expect("faces");
        let wght: Vec<f32> = faces.iter().map(|f| f.tweak.coords.as_ref()[0].1).collect();
        assert_eq!(wght, [400.0, 500.0, 600.0, 700.0]);
    }

    /// Mocha Blue's `font-family` ends in `monospace` after three Fira Code
    /// names: where none is installed a browser draws the system's monospace
    /// face, and the page's face was left at the app's own.
    #[test]
    fn a_font_list_ending_in_a_generic_family_is_drawn_in_the_systems_face() {
        let list = css::family_list(
            "\"FiraCode Nerd Font Mono SemiBold\", \"FiraCode Nerd Font\", monospace !important",
        );
        assert_eq!(list.len(), 3);
        let installed = ["DejaVu Sans Mono", "Hanken"];
        let mut has = |name: &str| installed.contains(&name);
        assert_eq!(
            pick_family(&list, &mut has).as_deref(),
            Some("DejaVu Sans Mono")
        );
        // A named family that is installed comes first, and after the
        // generic one nothing is looked at.
        let installed = ["FiraCode Nerd Font", "Consolas"];
        let mut has = |name: &str| installed.contains(&name);
        assert_eq!(
            pick_family(&list, &mut has).as_deref(),
            Some("FiraCode Nerd Font")
        );
        let after = css::family_list("monospace, \"Hanken\"");
        let mut has = |name: &str| name == "Hanken";
        assert_eq!(pick_family(&after, &mut has), None);
        // `sans-serif` is the app's own face: nothing is picked for it.
        let sans = css::family_list("\"Nope\", sans-serif");
        assert_eq!(pick_family(&sans, &mut |_| false), None);
    }

    /// lyrics-everywhere's bubble says `font-family: system-ui, sans-serif`:
    /// a browser draws it in the system's interface face (Segoe UI on
    /// Windows), not in the app's.
    #[test]
    fn system_ui_is_the_systems_interface_face() {
        let list = css::family_list("system-ui, sans-serif");
        assert_eq!(list, [css::Family::Generic(css::Generic::SystemUi)]);
        let installed = ["Segoe UI", "Arial"];
        let mut has = |name: &str| installed.contains(&name);
        assert_eq!(pick_family(&list, &mut has).as_deref(), Some("Segoe UI"));
    }

    /// discord-utils listens on `window` (its socket's `offline`), which
    /// lists every host element in the overlay. The playlist filter's
    /// outline was left out as if a theme had styled its box.
    #[test]
    fn a_host_listed_only_for_listeners_keeps_its_native_look() {
        let mut overlay = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        overlay.hosts.insert(
            dom_anchors::keys::PAGE_FILTER_BOX.into(),
            HostOverride {
                listens: vec!["offline".into(), "unload".into()],
                ..HostOverride::default()
            },
        );
        test_overlay(Some(overlay.clone()));
        let ctx = egui::Context::default();
        let mut themed = None;
        ctx.run_ui(egui::RawInput::default(), |ui| {
            themed = Some(filter_box(
                ui,
                Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 40.0)),
            ));
        })
        .textures_delta
        .clear();
        assert_eq!(themed, Some(false), "nothing styled the filter's box");
        // A theme's fill does replace it.
        overlay
            .hosts
            .get_mut(dom_anchors::keys::PAGE_FILTER_BOX)
            .unwrap()
            .style
            .background_color = Some("#ff0000".into());
        test_overlay(Some(overlay));
        ctx.run_ui(egui::RawInput::default(), |ui| {
            themed = Some(filter_box(
                ui,
                Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 40.0)),
            ));
        })
        .textures_delta
        .clear();
        assert_eq!(themed, Some(true));
        test_overlay(None);
    }

    /// A theme's header tab is drawn over the page: under the pointer there
    /// it is the tab (its deepest anchor holding the pointer) that is
    /// hovered, though page anchors come later in the tree; elsewhere the
    /// page goes on as before.
    #[test]
    fn the_pointer_over_a_header_tab_hovers_the_tab_not_the_page_under_it() {
        let mut tree = dom_anchors::sample_tree();
        let over = egui::pos2(650.0, 62.0);
        // A card of the page reaching up under the tab.
        tree.nodes.push(crate::luna::dom::HostNode {
            key: dom_anchors::keys::card(0),
            parent: Some(dom_anchors::keys::PAGE.into()),
            tag: "div".into(),
            rect: Some([240.0, 0.0, 800.0, 400.0]),
            ..Default::default()
        });
        let tab = Rect::from_min_size(egui::pos2(400.0, 36.0), egui::vec2(600.0, 56.0));
        let floats = [(dom_anchors::keys::HEADER.to_string(), tab)];
        let key =
            float_under(Some(&tree), &[], &floats, over).expect("the tab is under the pointer");
        let parents: std::collections::HashMap<_, _> = tree
            .nodes
            .iter()
            .map(|n| (n.key.clone(), n.parent.clone()))
            .collect();
        let mut up = Some(key.clone());
        let mut in_header = false;
        while let Some(k) = up {
            in_header |= k == dom_anchors::keys::HEADER;
            up = parents.get(&k).cloned().flatten();
        }
        assert!(in_header, "{key} is in the header");
        assert_ne!(key, dom_anchors::keys::HEADER, "the deepest one: {key}");
        assert_eq!(
            float_under(Some(&tree), &[], &floats, egui::pos2(650.0, 300.0)),
            None,
            "below the tab the page is under the pointer"
        );
        assert_eq!(float_under(Some(&tree), &[], &[], over), None);
    }

    /// The hit test goes by paint order: the now-playing view's header and
    /// its tabs come before the view's content in the document, which is as
    /// big as the view, and are painted over it; the player bar is painted
    /// over the view.
    #[test]
    fn the_element_painted_on_top_is_the_one_under_the_pointer() {
        let node = |key: &str, parent: Option<&str>, b: Rect| HostNode {
            key: key.into(),
            parent: parent.map(Into::into),
            tag: "div".into(),
            rect: rect(b),
            ..HostNode::default()
        };
        let r = |x: f32, y: f32, w: f32, h: f32| {
            Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
        };
        let tab = "now-playing-tab:lyrics";
        let tree = HostTree {
            nodes: vec![
                node(
                    dom_anchors::keys::FOOTER,
                    None,
                    r(0.0, 700.0, 1280.0, 100.0),
                ),
                node(
                    "next",
                    Some(dom_anchors::keys::FOOTER),
                    r(600.0, 720.0, 40.0, 40.0),
                ),
                node(
                    dom_anchors::keys::NOW_PLAYING,
                    None,
                    r(0.0, 0.0, 1280.0, 800.0),
                ),
                node(
                    dom_anchors::keys::NP_HEADER,
                    Some(dom_anchors::keys::NOW_PLAYING),
                    r(900.0, 10.0, 380.0, 40.0),
                ),
                node(
                    tab,
                    Some(dom_anchors::keys::NP_HEADER),
                    r(1100.0, 10.0, 80.0, 40.0),
                ),
                node(
                    dom_anchors::keys::NP_CONTENT,
                    Some(dom_anchors::keys::NOW_PLAYING),
                    r(0.0, 0.0, 1280.0, 800.0),
                ),
            ],
            ..HostTree::default()
        };
        let levels = stack_levels(&tree);
        let at = |x: f32, y: f32| {
            host_at(&tree, &levels, egui::pos2(x, y), |_| true).map(|n| n.key.as_str())
        };
        assert_eq!(at(1120.0, 30.0), Some(tab));
        assert_eq!(at(620.0, 740.0), Some("next"));
        assert_eq!(at(300.0, 300.0), Some(dom_anchors::keys::NP_CONTENT));
    }
    use crate::luna::dom::{HostNode, HostTree};
    use std::sync::{Arc, Mutex};

    /// A dropped file that records the thread reading it.
    #[derive(Debug)]
    struct Watched {
        path: std::path::PathBuf,
        reader: Arc<Mutex<Option<std::thread::ThreadId>>>,
    }

    impl egui::DroppedFile for Watched {
        fn path(&self) -> &std::path::Path {
            &self.path
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            *self.reader.lock().unwrap() = Some(std::thread::current().id());
            std::fs::read(&self.path).map_err(|e| e.to_string())
        }
    }

    /// L12: dropped files are read and encoded off the UI thread (up to 64 MB
    /// each used to stall the frame that received the drop); the event
    /// carries name, type and bytes.
    #[test]
    fn dropped_files_are_read_off_the_ui_thread() {
        let path = std::env::temp_dir().join(format!("tidalfast-drop-{}.txt", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let reader = Arc::new(Mutex::new(None));
        let file: egui::DroppedFileHandle = Arc::new(Watched {
            path: path.clone(),
            reader: reader.clone(),
        });
        let (tx, rx) = std::sync::mpsc::channel();
        read_dropped_aside(vec![file], move |files| {
            let _ = tx.send(files);
        });
        let files = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_ne!(
            *reader.lock().unwrap(),
            Some(std::thread::current().id()),
            "read on the calling thread"
        );
        assert!(reader.lock().unwrap().is_some());
        assert_eq!(
            files,
            vec![
                json!({ "name": path.file_name().unwrap().to_string_lossy(), "type": "text/plain", "b64": "aGVsbG8=" })
            ]
        );
        let _ = std::fs::remove_file(&path);
    }

    fn tree(rect: [f32; 4], text: &str) -> HostTree {
        HostTree {
            nodes: vec![HostNode {
                key: "a".into(),
                tag: "div".into(),
                text: Some(text.into()),
                rect: Some(rect),
                ..HostNode::default()
            }],
            viewport: [100.0, 100.0],
            path: "/".into(),
            light: false,
            reduced_motion: false,
            laid_out: 0,
            node_rects: Vec::new(),
        }
    }

    #[test]
    fn rect_only_changes_are_told_apart() {
        let a = tree([0.0, 0.0, 10.0, 10.0], "x");
        assert!(same_but_rects(&a, &tree([0.0, 5.0, 10.0, 10.0], "x")));
        assert!(!same_but_rects(&a, &tree([0.0, 0.0, 10.0, 10.0], "y")));
    }

    #[test]
    fn the_collector_sends_changes_and_throttles_rects() {
        let ctx = egui::Context::default();
        // No runtime: drive the state machine through test_overlay.
        test_overlay(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        let frame = |y: f32, title: &str| {
            note(|f| {
                f.viewport = [800.0, 600.0];
                f.player = Some(dom_anchors::PlayerBar {
                    rect: Some([0.0, y, 800.0, 90.0]),
                    title: title.into(),
                    ..Default::default()
                });
            });
            end_frame(&ctx);
            with(|s| (s.sent.clone(), s.sent_at))
        };
        let (first, at1) = frame(500.0, "One");
        assert!(first.is_some());
        // Same frame again: nothing new.
        let (_, at2) = frame(500.0, "One");
        assert_eq!(at1, at2);
        // A rect moved right away: held back.
        let (held, at3) = frame(501.0, "One");
        assert_eq!(at3, at1);
        assert_eq!(held, first);
        // Text changed: goes at once.
        let (changed, at4) = frame(501.0, "Two");
        assert_ne!(at4, at1);
        assert!(
            changed
                .unwrap()
                .nodes
                .iter()
                .any(|n| n.text.as_deref() == Some("Two"))
        );
        test_overlay(None);
    }

    /// A plugin that changes a style and measures the element reads the
    /// new box on the next frame, as in a browser: radiant-lyrics widens
    /// its Lyrics tab and hangs its menu under it. A box that moved while
    /// nothing from plugins changed (a scroll) still waits for the rect
    /// throttle, and so does one moving after the boxes settled.
    #[test]
    fn boxes_a_plugin_changed_reach_the_runtime_by_the_next_frame() {
        let ctx = egui::Context::default();
        test_overlay(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        let frame = |width: f32| {
            note(|f| {
                f.viewport = [800.0, 600.0];
                f.player = Some(dom_anchors::PlayerBar {
                    rect: Some([0.0, 510.0, width, 90.0]),
                    title: "One".into(),
                    ..Default::default()
                });
            });
            end_frame(&ctx);
            let sent = with(|s| s.sent.clone()).unwrap();
            sent.nodes
                .iter()
                .find_map(|n| n.rect.filter(|r| r[1] == 510.0).map(|r| r[2]))
                .unwrap()
        };
        assert_eq!(frame(800.0), 800.0);
        // Nothing from plugins changed: a moved box waits for the throttle.
        assert_eq!(frame(801.0), 800.0);
        // A plugin restyles the bar; the frame that draws it lays it out
        // narrower, and that box goes out at once.
        with(|s| {
            let mut o = (*s.overlay).clone();
            o.version += 1;
            o.hosts.insert(
                dom_anchors::keys::FOOTER.into(),
                HostOverride {
                    style: Style {
                        width: Some("780px".into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
            let old = std::mem::replace(&mut s.overlay, Arc::new(o));
            s.boxes_moved |= old.may_move_boxes(&s.overlay);
        });
        assert_eq!(frame(780.0), 780.0);
        // Still settling (a layout taking a pass more): each frame's box,
        // and the tree says it was laid out with the new overlay.
        assert_eq!(frame(779.0), 779.0);
        assert_eq!(with(|s| s.sent.as_ref().unwrap().laid_out), 2);
        // Settled: back to the throttle.
        std::thread::sleep(SETTLE + Duration::from_millis(5));
        let after = frame(778.0);
        assert_eq!(frame(777.0), after);
        test_overlay(None);
    }

    /// Only an overlay that can move anchors asks for the extra pass that
    /// sends their settled boxes: restyling a plugin's own element (oneko's
    /// sprite every few steps), changing its words (total-play-time's
    /// count) or recolouring an anchor does not; an anchor's size or an
    /// element added does.
    #[test]
    fn only_overlays_that_can_move_anchors_ask_for_a_settling_pass() {
        use crate::luna::dom::{Injected, Position, VNode};
        let sprite = |x: &str, text: Option<&str>| DomOverlay {
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![VNode {
                    id: 7,
                    tag: "div".into(),
                    text: text.map(str::to_string),
                    style: Style {
                        transform: Some(format!("translate({x})")),
                        ..Style::default()
                    },
                    ..VNode::default()
                }],
            }],
            ..DomOverlay::default()
        };
        assert!(!sprite("1px", None).may_move_boxes(&sprite("2px", None)));
        assert!(!sprite("1px", None).may_move_boxes(&sprite("1px", Some("3:01"))));
        // `textContent = ...` replaces the text node: still only words.
        let words = |id: u64| {
            let mut o = sprite("1px", None);
            o.injected[0].nodes[0].children.push(VNode {
                id,
                tag: "#text".into(),
                text: Some(id.to_string()),
                ..VNode::default()
            });
            o
        };
        assert!(!words(20).may_move_boxes(&words(21)));
        let mut more = sprite("1px", None);
        more.injected[0].nodes.push(VNode {
            id: 8,
            tag: "span".into(),
            ..VNode::default()
        });
        assert!(sprite("1px", None).may_move_boxes(&more));
        let mut tab = sprite("1px", None);
        tab.hosts.insert(
            "toggle-lyrics".into(),
            HostOverride {
                style: Style {
                    min_width: Some("150px".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        assert!(sprite("1px", None).may_move_boxes(&tab));
        // Recolouring the anchor (radiant-lyrics' player bar tint) moves
        // nothing.
        let mut tinted = tab.clone();
        if let Some(h) = tinted.hosts.get_mut("toggle-lyrics") {
            h.style.background_color = Some("#123".into());
            h.style.opacity = Some("0.5".into());
        }
        assert!(!tab.may_move_boxes(&tinted));
    }

    /// The now-playing cover leans on every pass while the pointer moves
    /// over it. Its lean reaches plugins (3d-cover reads it) as often as
    /// pointer moves do, not a tree a pass: a lean held back asks for the
    /// pass that sends it, and anything else that changed goes at once.
    #[test]
    fn the_covers_lean_goes_out_as_often_as_pointer_moves() {
        let ctx = egui::Context::default();
        test_overlay(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        let pass = |tilt: f32, title: &str| {
            note(|f| {
                f.viewport = [800.0, 600.0];
                f.player = Some(dom_anchors::PlayerBar {
                    rect: Some([0.0, 510.0, 800.0, 90.0]),
                    title: title.into(),
                    ..Default::default()
                });
                f.now_playing = Some(dom_anchors::NowPlaying {
                    rect: Some([0.0, 0.0, 800.0, 510.0]),
                    artwork_rect: Some([250.0, 60.0, 300.0, 300.0]),
                    tilt: [tilt, 0.0],
                    ..Default::default()
                });
            });
            ctx.run_ui(egui::RawInput::default(), |ui| end_frame(ui.ctx()))
                .textures_delta
                .clear();
            // egui reports a pass's causes during the pass after it.
            let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
            let asked = ctx
                .repaint_causes()
                .iter()
                .any(|cause| cause.file.replace('\\', "/").ends_with("ui/plugin_dom.rs"));
            let sent = with(|s| s.sent.clone()).unwrap();
            let style = sent
                .nodes
                .iter()
                .find(|n| n.key == dom_anchors::keys::NP_ARTWORK_TILT)
                .and_then(|n| n.attrs.iter().find(|(k, _)| k == "style"))
                .map(|(_, v)| v.to_string())
                .unwrap_or_default();
            (style, asked)
        };
        let lean =
            |deg: &str| format!("transform: perspective(1000px) rotateX({deg}deg) rotateY(0deg);");
        assert_eq!(pass(1.0, "One"), (lean("1"), false));
        // The next passes come at the display's rate: the lean waits.
        assert_eq!(pass(2.0, "One"), (lean("1"), true));
        assert_eq!(pass(3.0, "One"), (lean("1"), true));
        // Another change goes at once, the newest lean with it.
        assert_eq!(pass(4.0, "Two").0, lean("4"));
        std::thread::sleep(TILT_THROTTLE + Duration::from_millis(5));
        assert_eq!(pass(5.0, "Two"), (lean("5"), false));
        test_overlay(None);
    }

    /// Under a theme's `:hover` rules, a tree sent because the player's
    /// clock moved asks for no second pass when nothing under the pointer
    /// can have changed: the pointer is outside the window, or every box is
    /// where it was. A box that moved under the pointer still gets one.
    #[test]
    fn hover_rules_ask_again_only_when_a_box_moved_under_the_pointer() {
        test_overlay(Some(DomOverlay {
            version: 1,
            hover: true,
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut pass = |pointer: Option<egui::Pos2>, y: f32, seconds: f32| {
            time += 1.0;
            let sent_before = with(|s| s.sent_at);
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    time: Some(time),
                    events: pointer
                        .map(|p| vec![egui::Event::PointerMoved(p)])
                        .unwrap_or_default(),
                    ..Default::default()
                },
                |ui| {
                    note(|f| {
                        f.viewport = [800.0, 600.0];
                        f.player = Some(dom_anchors::PlayerBar {
                            rect: Some([0.0, y, 800.0, 90.0]),
                            title: "One".into(),
                            playing: true,
                            position: seconds,
                            duration: 200.0,
                            ..Default::default()
                        });
                    });
                    end_frame(ui.ctx());
                },
            )
            .textures_delta
            .clear();
            assert_ne!(with(|s| s.sent_at), sent_before, "each pass sends a tree");
            // egui reports a pass's causes during the pass after it.
            let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
            ctx.repaint_causes()
                .iter()
                .any(|cause| cause.file.replace('\\', "/").ends_with("ui/plugin_dom.rs"))
        };
        assert!(!pass(None, 500.0, 1.0), "the first tree, no pointer");
        assert!(!pass(None, 500.0, 2.0), "the clock moved, no pointer");
        let inside = Some(egui::pos2(400.0, 520.0));
        assert!(!pass(inside, 500.0, 3.0), "the clock moved, same boxes");
        assert!(pass(inside, 510.0, 4.0), "the bar moved under the pointer");
        test_overlay(None);
    }

    /// A plugin's `@font-face` on the web loads as in a browser: fetched
    /// (HTTPS, or plain HTTP only from this computer) and unpacked from the
    /// web's WOFF format, the first of its `src` list that loads winning.
    /// radiant-lyrics' faces are WOFF2 files on its author's site; they were
    /// refused, so its lyrics were drawn in the app's face.
    #[test]
    fn a_web_font_is_fetched_and_unpacked() {
        use std::io::{Read, Write};
        let ttf: &[u8] = include_bytes!("../../assets/fonts/NotoEmoji.ttf");
        let woff = woff1(ttf);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = woff.clone();
        let server = std::thread::spawn(move || {
            // One request for the missing file, one for the font.
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut head = [0u8; 2048];
                let n = stream.read(&mut head).unwrap();
                let head = String::from_utf8_lossy(&head[..n]);
                if head.starts_with("GET /missing.woff2") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else {
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: font/woff\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            served.len()
                        )
                        .as_bytes(),
                    );
                    let _ = stream.write_all(&served);
                }
            }
        });
        let src = format!(
            "url(\"http://127.0.0.1:{port}/missing.woff2\") format(\"woff2\"), url(http://127.0.0.1:{port}/face.woff) format(\"woff\")"
        );
        let got = font_bytes(&src).expect("the WOFF face loads");
        server.join().unwrap();
        assert!(font_parses(&got, 0));
        assert_eq!(&got[..4], &ttf[..4], "unpacked to the font inside");
    }

    /// `ttf` as an uncompressed WOFF 1 file (tables stored as they are).
    fn woff1(ttf: &[u8]) -> Vec<u8> {
        let u16_at = |i: usize| u16::from_be_bytes([ttf[i], ttf[i + 1]]);
        let u32_at = |i: usize| u32::from_be_bytes([ttf[i], ttf[i + 1], ttf[i + 2], ttf[i + 3]]);
        let n = usize::from(u16_at(4));
        let tables: Vec<([u8; 4], u32, usize, usize)> = (0..n)
            .map(|k| {
                let e = 12 + 16 * k;
                let tag = [ttf[e], ttf[e + 1], ttf[e + 2], ttf[e + 3]];
                (
                    tag,
                    u32_at(e + 4),
                    u32_at(e + 8) as usize,
                    u32_at(e + 12) as usize,
                )
            })
            .collect();
        let pad = |len: usize| (len + 3) & !3;
        let sfnt_size = 12 + 16 * n + tables.iter().map(|t| pad(t.3)).sum::<usize>();
        let mut offset = 44 + 20 * n;
        let mut dir = Vec::new();
        let mut data = Vec::new();
        for (tag, checksum, at, len) in &tables {
            dir.extend_from_slice(tag);
            dir.extend_from_slice(&(offset as u32).to_be_bytes());
            dir.extend_from_slice(&(*len as u32).to_be_bytes());
            dir.extend_from_slice(&(*len as u32).to_be_bytes());
            dir.extend_from_slice(&checksum.to_be_bytes());
            data.extend_from_slice(&ttf[*at..at + len]);
            data.resize(data.len() + pad(*len) - len, 0);
            offset += pad(*len);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"wOFF");
        out.extend_from_slice(&ttf[..4]);
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(n as u16).to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&(sfnt_size as u32).to_be_bytes());
        out.extend_from_slice(&[0, 1, 0, 0]);
        out.extend_from_slice(&[0; 20]);
        out.extend_from_slice(&dir);
        out.extend_from_slice(&data);
        out
    }

    /// A theme's `@font-face` is only ever a whole font: a truncated one
    /// (which egui would panic on, on every start, as saved themes apply
    /// again) and any local or network path, or a web address that is not
    /// HTTPS, are refused.
    #[test]
    fn theme_fonts_must_parse_and_never_name_a_path() {
        use base64::Engine;
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        assert_eq!(font_bytes("url(data:font/ttf;base64,AAEAAA==)"), None);
        let good: &[u8] = include_bytes!("../../assets/fonts/NotoEmoji.ttf");
        assert_eq!(
            font_bytes(&format!("url(\"data:font/ttf;base64,{}\")", b64(good))).as_deref(),
            Some(good)
        );
        for src in [
            "url(//evil.example/share/a.ttf)",
            r"url(\\evil.example\share\a.ttf)",
            "url(file:////evil.example/share/a.ttf)",
            "url(file:///C:/Windows/Fonts/arial.ttf)",
            r"C:\Windows\Fonts\arial.ttf",
            "local(Arial)",
            "url(http://example.com/a.ttf)",
        ] {
            assert_eq!(font_bytes(src), None, "{src}");
        }
        // And a broken font reaching egui anyway is left out, not a panic.
        let ctx = egui::Context::default();
        let bad = Arc::new(egui::FontData::from_owned(vec![0, 1, 0, 0, 0, 0]));
        crate::theme::install_plugin_fonts(
            &ctx,
            &[("Bad".into(), [bad.clone(), bad.clone(), bad.clone(), bad])],
            Some("Bad"),
        );
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label("text after a bad theme font");
        });
        out.textures_delta.clear();
    }

    #[test]
    fn theme_pictures_load_only_from_the_web_or_data() {
        for ok in [
            "https://e.com/a.png",
            "http://e.com/a.png",
            "data:image/png;base64,AA",
        ] {
            assert!(css::safe_uri(ok), "{ok}");
        }
        for bad in [
            "file:///C:/x.png",
            "file:////host/share/x.png",
            "//host/share/x.png",
            r"\\host\share\x.png",
            r"C:\x.png",
            "http:////host/share",
            r"http://\\host\x",
            "bytes://x",
        ] {
            assert!(!css::safe_uri(bad), "{bad}");
        }
        assert_eq!(page_layer("url(file:///etc/x.png)"), None);
        assert_eq!(page_layer(r"url('\\host\s\x.png')"), None);
    }

    /// A track row's title cell is described with the cell's own box once
    /// the row knows it: star-ratings pins its stars `right: 32px` in that
    /// cell, which with the whole row's box landed at the row's far end,
    /// outside the cell they are clipped to (invisible).
    #[test]
    fn a_rows_title_cell_has_its_own_box() {
        test_overlay(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let row_rect = Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(1000.0, 48.0));
        let cell = Rect::from_min_size(egui::pos2(40.0, 100.0), egui::vec2(400.0, 48.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            note(|f| f.viewport = [1200.0, 800.0]);
            row(ui, "album:1", 0, row_rect, |r| {
                r.track_id = "7".into();
                r.title_rect = rect(row_rect);
            });
            row_title_rect("album:1", 0, cell);
            end_frame(ui.ctx());
        });
        out.textures_delta.clear();
        let sent = with(|s| s.sent.clone()).expect("a tree");
        test_overlay(None);
        let key = dom_anchors::keys::row_cell("album:1", 0, "title");
        let node = sent
            .nodes
            .iter()
            .find(|n| n.key == key)
            .expect("the title cell");
        assert_eq!(node.rect, Some([40.0, 100.0, 400.0, 48.0]));
    }

    /// A row of a page's second table of songs given one by one reads its
    /// own table's elements (`tracks#2`) once it is placed,
    /// so a theme's rule for that table's rows reaches them; the first
    /// table's rows read `tracks`.
    #[test]
    fn a_rows_lookups_name_its_own_table() {
        test_overlay(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let uris = crate::model::RowContext::Uris(std::sync::Arc::from(vec!["t".to_string()]));
        let at = |y: f32| Rect::from_min_size(egui::pos2(0.0, y), egui::vec2(1000.0, 48.0));
        let mut seen = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            for top in [100.0, 500.0] {
                for i in 0..2 {
                    row(ui, "tracks", i, at(top + 48.0 * i as f32), |_| {});
                    seen.push(row_list(&uris, i).into_owned());
                }
            }
        });
        out.textures_delta.clear();
        test_overlay(None);
        assert_eq!(seen, ["tracks", "tracks", "tracks#2", "tracks#2"]);
    }

    /// The app names every list of songs given one by one `tracks` (live
    /// Home's top tracks and recommendations, a page's song shelves): two
    /// on a page are two tables, each with all its rows at their boxes,
    /// not one table whose second rows' keys repeat the first's (the page
    /// script kept only the first of a repeated key).
    #[test]
    fn two_tables_of_songs_given_one_by_one_are_two_tables() {
        test_overlay(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let at = |y: f32| Rect::from_min_size(egui::pos2(0.0, y), egui::vec2(1000.0, 48.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            note(|f| f.viewport = [1200.0, 1000.0]);
            for (table, top) in [(0, 100.0), (1, 500.0)] {
                for i in 0..2 {
                    let r = at(top + 48.0 * i as f32);
                    row(ui, "tracks", i, r, |row| {
                        row.track_id = format!("{table}{i}");
                    });
                    row_title_rect("tracks", i, r.shrink(4.0));
                }
            }
            end_frame(ui.ctx());
        });
        out.textures_delta.clear();
        let sent = with(|s| s.sent.clone()).expect("a tree");
        test_overlay(None);
        let mut seen = std::collections::HashSet::new();
        for n in &sent.nodes {
            assert!(seen.insert(n.key.as_str()), "repeated key {}", n.key);
        }
        let rect_of = |key: &str| {
            sent.nodes
                .iter()
                .find(|n| n.key == key)
                .unwrap_or_else(|| panic!("{key}"))
                .rect
        };
        use dom_anchors::keys;
        assert_eq!(
            rect_of(&keys::row("tracks", 0)),
            Some([0.0, 100.0, 1000.0, 48.0])
        );
        assert_eq!(
            rect_of(&keys::row("tracks#2", 0)),
            Some([0.0, 500.0, 1000.0, 48.0])
        );
        assert_eq!(
            rect_of(&keys::row_cell("tracks#2", 1, "title")),
            Some([4.0, 552.0, 992.0, 40.0])
        );
        assert_eq!(
            rect_of(&keys::list("tracks")),
            Some([0.0, 100.0, 1000.0, 96.0])
        );
        assert_eq!(
            rect_of(&keys::list("tracks#2")),
            Some([0.0, 500.0, 1000.0, 96.0])
        );
    }

    /// A theme's hover fill on a row with `transition: background-color
    /// 1s linear` fades in and back out instead of jumping; a theme without
    /// a transition keeps nothing and jumps, as before.
    #[test]
    fn an_anchors_themed_fill_fades_by_its_transition() {
        let overlay = |fill: &str, transition: Option<&str>| DomOverlay {
            version: 1,
            hosts: BTreeMap::from([(
                "row:x:0".to_string(),
                HostOverride {
                    style: Style {
                        background_color: Some(fill.into()),
                        transition: transition.map(Into::into),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            )])
            .into(),
            ..DomOverlay::default()
        };
        let ctx = egui::Context::default();
        let at = |time: f64| {
            let mut got = None;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    with(|s| s.host_motion.begin(ui.ctx()));
                    got = fill("row:x:0");
                },
            );
            out.textures_delta.clear();
            got.unwrap()
        };
        let spec = Some("background-color 1 0 linear");
        test_overlay(Some(overlay("rgb(0, 0, 0)", spec)));
        assert_eq!(at(1.0), Color32::from_rgb(0, 0, 0));
        test_overlay_keep(overlay("rgb(200, 100, 0)", spec));
        assert_eq!(at(2.0), Color32::from_rgb(0, 0, 0), "starts where it was");
        assert_eq!(at(2.5), Color32::from_rgb(100, 50, 0));
        assert_eq!(at(3.1), Color32::from_rgb(200, 100, 0));
        // No transition: at once.
        test_overlay_keep(overlay("rgb(10, 10, 10)", None));
        assert_eq!(at(3.2), Color32::from_rgb(10, 10, 10));
        test_overlay(None);
    }

    /// spinny-cover: a cover behind the page (`z-index: -1`) and the same
    /// 30 % fill on `#wimp`, the main container, `main`, the header, the
    /// sidebar wrapper and the `aside` in it. CSS paints every one of those
    /// boxes over the cover, so the fills add up as in TIDAL: the sidebar's
    /// two, and `#wimp` and the container (only over its own box) painted
    /// after the cover, not under it.
    #[test]
    fn see_through_fills_stack_over_a_layer_behind_the_page() {
        use crate::luna::dom::{Injected, VNode};
        use dom_anchors::keys::*;
        let tint = "rgba(36, 36, 41, 0.3)";
        let host = || HostOverride {
            style: Style {
                background_color: Some(tint.into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let cover = VNode {
            id: 7,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                width: Some("100vw".into()),
                height: Some("100vh".into()),
                z_index: Some("-1".into()),
                background_color: Some("#ff0000".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        test_overlay(Some(DomOverlay {
            version: 1,
            wimp_fill: Some(tint.into()),
            hosts: [MAIN_CONTAINER, MAIN, HEADER, SIDEBAR, SIDEBAR_NAV]
                .into_iter()
                .map(|k| (k.to_string(), host()))
                .collect(),
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![cover],
            }],
            ..DomOverlay::default()
        }));
        test_viewport([800.0, 600.0]);
        let container = Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(800.0, 480.0));
        with(|s| {
            let mut frame = Frame::default();
            frame.shell.main = rect(container);
            s.last_frame = Some(frame);
        });
        let one = css::color(tint).unwrap();
        // The wrapper and the aside: two layers, as TIDAL paints them.
        assert_eq!(
            surface(SIDEBAR, Color32::BLACK),
            layered(one, one),
            "the sidebar's two boxes stack"
        );
        assert_eq!(surface(MAIN, Color32::BLACK), one);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| paint_page(ui),
        );
        out.textures_delta.clear();
        test_overlay(None);
        let rects: Vec<(Color32, Rect)> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) => Some((r.fill, r.rect)),
                _ => None,
            })
            .collect();
        let at = |pred: &dyn Fn(&(Color32, Rect)) -> bool| rects.iter().position(pred);
        let cover = at(&|(c, _)| c.r() > 200 && c.g() == 0).expect("the cover is drawn");
        let wimp = at(&|(c, r)| *c == one && r.height() > 590.0).expect("#wimp's fill");
        let main = at(&|(c, r)| *c == one && (*r == container)).expect("the container's fill");
        assert!(
            cover < wimp && wimp < main,
            "#wimp and the container paint over the cover: {rects:?}"
        );
    }

    /// quick-queue puts a 32-point button (see-through until the row is
    /// hovered) before every track row's buttons. TIDAL's buttons column is
    /// as wide as its widest row, so the title, artist and time columns of
    /// every row make room (the time 34 points left at 2137); they stayed.
    #[test]
    fn what_rows_put_before_their_buttons_widens_the_buttons_column() {
        test_overlay(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let columns =
            || super::super::widgets::tidal_columns(1472.0, true, false, true, false, false);
        let plain = columns();
        note_row_actions(32.0);
        with(|s| rotate_row_actions(&ctx, s));
        let widened = columns();
        let sum = |c: &super::super::widgets::TidalColumns| c.title + c.artist + c.album;
        assert!(
            (sum(&plain) - sum(&widened) - 32.0).abs() < 0.5,
            "{plain:?} vs {widened:?}"
        );
        // A frame with no such rows gives the room back.
        with(|s| rotate_row_actions(&ctx, s));
        assert!((sum(&columns()) - sum(&plain)).abs() < 0.5);
        test_overlay(None);
    }

    #[test]
    fn off_costs_nothing_and_notes_nothing() {
        test_overlay(None);
        let mut called = false;
        note(|_| called = true);
        assert!(!called);
        assert!(overlay().is_none());
        assert!(!hidden("footer-player"));
        assert_eq!(themed_palette(Palette::dark()), Palette::dark());
    }

    #[test]
    fn wave_tokens_and_page_colours_theme_the_palette() {
        let base = Palette::dark();
        let mut o = DomOverlay::default();
        assert_eq!(themed(&base, &o), base);
        o.vars
            .insert("--wave-color-solid-accent-fill".into(), "#ff0000".into());
        o.vars.insert("--sn-sky-top".into(), "#112233".into());
        o.page.background_color = Some("var(--sn-sky-top)".into());
        o.page.color = Some("rgb(250, 240, 230)".into());
        let p = themed(&base, &o);
        // Painted dark themes apply their explicit `:root` accent token.
        assert_eq!(p.accent, Color32::from_rgb(0xff, 0x00, 0x00));
        assert_eq!(p.window, Color32::from_rgb(0x11, 0x22, 0x33));
        assert_eq!(p.text, Color32::from_rgb(250, 240, 230));
        assert!(p.dark);
    }

    #[test]
    fn tidals_token_ramp_themes_every_role() {
        let base = Palette::dark();
        let mut o = DomOverlay::default();
        for (k, v) in [
            ("--ctp-base", "#1e1e2e"),
            ("--wave-color-solid-base-fill", "var(--ctp-base)"),
            ("--wave-color-solid-base-bright", "#181825"),
            ("--wave-color-solid-base-brighter", "#313244"),
            ("--wave-color-solid-base-brightest", "#45475a"),
            ("--wave-color-solid-contrast-fill", "#cdd6f4"),
            ("--wave-color-solid-contrast-darker", "#a6adc8"),
            ("--wave-color-solid-contrast-darkest", "#7f849c"),
            ("--wave-color-solid-warning-fill", "#f38ba8"),
        ] {
            o.vars.insert(k.into(), v.into());
        }
        let rgb = Color32::from_rgb;
        // The tokens alone: TIDAL 2.43.2 keeps its own window, cards, grey
        // words and accent, and only its page's words take the theme's
        // (TIDAL running the Catppuccin flavours and Rose Pine).
        let p = themed(&base, &o);
        assert_eq!(p.window, base.window);
        assert_eq!(p.surface, base.surface);
        assert_eq!(p.overlay, base.overlay);
        assert_eq!(p.secondary, base.secondary);
        assert_eq!(p.accent, base.accent);
        assert_eq!(p.text, rgb(0xcd, 0xd6, 0xf4));
        assert!(p.themed && p.own_surfaces && p.tidal_dark());
        // A theme that paints the window too: its rules read the ramp.
        o.page.background_color = Some("var(--wave-color-solid-base-fill)".into());
        let p = themed(&base, &o);
        assert_eq!(p.window, rgb(0x1e, 0x1e, 0x2e));
        assert_eq!(p.panel, rgb(0x18, 0x18, 0x25));
        assert_eq!(p.surface, rgb(0x31, 0x32, 0x44));
        assert_eq!(p.surface_hover, rgb(0x45, 0x47, 0x5a));
        assert_eq!(p.text, rgb(0xcd, 0xd6, 0xf4));
        assert_eq!(p.secondary, rgb(0xa6, 0xad, 0xc8));
        assert_eq!(p.dim, rgb(0x7f, 0x84, 0x9c));
        assert_eq!(p.danger, rgb(0xf3, 0x8b, 0xa8));
        assert!(p.themed && !p.tidal_dark());
        // TIDAL's fixed Dark shades give way to the theme's, but for its
        // menus' own grey, which no root token reaches.
        assert_eq!(p.menu_bg(), Palette::TIDAL_MENU);
        assert_eq!(p.hairline(), p.outline);
        // Tokens the theme left out come from the themed palette.
        let tokens = wave_tokens(&p);
        assert_eq!(tokens["--wave-color-solid-base-fill"], "#1e1e2e");
        assert_eq!(tokens["--wave-color-text-tertiary"], "#7f849c");
        assert!(tokens.contains_key("--wave-color-opacity-contrast-fill-thick"));
        // A light window on the dark base takes light text until told.
        let mut o = DomOverlay::default();
        o.vars
            .insert("--wave-color-solid-base-fill".into(), "#fafafa".into());
        o.page.background_color = Some("var(--wave-color-solid-base-fill)".into());
        let p = themed(&base, &o);
        assert!(!p.dark);
        assert_eq!(p.text, Palette::light().text);
    }

    #[test]
    fn a_theme_never_leaves_text_unreadable() {
        // Cotton candy's colourway alone: near-black text and accent made
        // for backgrounds drawn elsewhere, over the dark window.
        let base = Palette::dark();
        let mut o = DomOverlay::default();
        o.vars.insert(
            "--wave-color-solid-contrast-fill".into(),
            "rgb(2, 0, 14)".into(),
        );
        o.vars
            .insert("--wave-color-solid-accent-fill".into(), "#000".into());
        let p = themed(&base, &o);
        assert_eq!(p.text, base.text);
        assert_eq!(p.accent, base.accent);
        assert!(contrast(p.secondary, p.window) >= 2.0);
    }

    /// Sugarcoat's main container: a black `background-color` under pastel
    /// glows over a pale grey that covers it, with the dark `text-main` and
    /// `text-secondary` it gives the whole app. The window is the pale
    /// colour the layers make, so that dark text stays dark and reads
    /// (the navigation rows, the player bar's artist), where against the black
    /// colour it was thrown out for white that vanished into the pink.
    /// Glows alone, with nothing covering the black, leave the window black.
    #[test]
    fn a_container_painted_over_its_colour_gives_the_window_the_painted_colour() {
        use crate::luna::dom::{HostOverride, Style};
        let base = Palette::dark();
        let container = |image: &str| {
            let mut o = DomOverlay::default();
            o.vars
                .insert("--wave-color-text-main".into(), "black".into());
            o.vars.insert(
                "--wave-color-text-secondary".into(),
                "rgba(0, 0, 0, 0.732)".into(),
            );
            o.vars
                .insert("--cover-Vibrant".into(), "255, 96, 157".into());
            let style = Style {
                background_color: Some("rgb(0, 0, 0)".into()),
                background_image: Some(image.into()),
                ..Style::default()
            };
            o.hosts.insert(
                dom_anchors::keys::MAIN_CONTAINER.into(),
                HostOverride {
                    style,
                    ..HostOverride::default()
                },
            );
            o
        };
        let glows = "linear-gradient(180deg, rgba(255, 255, 255, 0.275), rgba(255, 255, 255, 0.35)), \
             radial-gradient(ellipse at top left, rgb(var(--cover-Vibrant), 0.3), transparent 70%), \
             radial-gradient(ellipse at center right, rgb(var(--cover-Vibrant), 0.7), rgba(248, 224, 255, 0) 70%)";
        let covered = themed(
            &base,
            &container(&format!(
                "{glows}, linear-gradient(180deg, rgb(219, 219, 219))"
            )),
        );
        assert!(!covered.dark, "a pale window: {:?}", covered.window);
        assert!(luminance(covered.window) > 0.7, "{:?}", covered.window);
        assert!(
            luminance(covered.text) < 0.1,
            "the theme's dark text: {:?}",
            covered.text
        );
        assert!(contrast(covered.text, covered.window) >= 7.0);
        assert!(
            contrast(covered.secondary, covered.window) >= 4.5,
            "the navigation rows' text: {:?} on {:?}",
            covered.secondary,
            covered.window
        );
        // Nothing covers the black: it stays the window, and the theme's
        // dark text is replaced as before.
        let open = themed(&base, &container(glows));
        assert!(open.dark);
        assert_eq!(open.window, Color32::BLACK);
        assert_eq!(open.text, base.text);
    }

    #[test]
    fn keys_map_to_dom_names() {
        assert_eq!(dom_key(egui::Key::F11, false), ("F11".into(), "F11".into()));
        assert_eq!(dom_key(egui::Key::A, false), ("a".into(), "KeyA".into()));
        assert_eq!(
            dom_key(egui::Key::ArrowLeft, true),
            ("ArrowLeft".into(), "ArrowLeft".into())
        );
    }

    #[test]
    fn paths_follow_tidal() {
        assert_eq!(tidal_path(&Page::Album("5".into())), "/album/5");
        assert_eq!(tidal_path(&Page::Home), "/");
    }

    /// What a frame notes about the sidebar's art starts afresh with the next
    /// frame: the notes are kept for reuse, and a list that only grew made
    /// every frame differ from the last (a repaint loop at rest).
    #[test]
    fn the_sidebar_art_noted_is_one_frames() {
        test_overlay(Some(DomOverlay::default()));
        let ctx = egui::Context::default();
        for _ in 0..3 {
            thumbnail(Rect::NOTHING);
            thumbnail(Rect::NOTHING);
            assert_eq!(with(|s| s.frame.sidebar.thumbs.len()), 2);
            end_frame(&ctx);
        }
        assert!(with(|s| s.frame.sidebar.thumbs.is_empty()));
        test_overlay(None);
    }

    /// A gradient in a rounded box leaves the corners out (the cotton candy
    /// family's cards and tiles were square) and is cut cleanly by bands.
    #[test]
    fn a_gradient_follows_the_boxes_rounded_corners() {
        let r = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 60.0));
        let square = rounded_outline(r, egui::CornerRadius::ZERO);
        assert_eq!(square.len(), 4, "no radius, no arc points");
        let round = rounded_outline(r, egui::CornerRadius::same(10));
        assert!(
            round
                .iter()
                .all(|p| p.x + p.y >= 10.0 * (2.0 - 2f32.sqrt()) - 0.01),
            "the top left corner is cut"
        );
        let band = clip_band(&round, |p| p.y, 0.0, 30.0);
        assert!(band.len() >= 4);
        assert!(band.iter().all(|p| p.y >= -0.001 && p.y <= 30.001));
        assert!(
            clip_band(&round, |p| p.y, 70.0, 80.0).is_empty(),
            "a band outside the box is empty"
        );
    }

    /// A gradient on `background-size: 600% 600%` (the cotton candy family's
    /// moving tiles) shows its first sixth, not the whole ramp: a tile is
    /// mostly its first colour, not pink over blue.
    #[test]
    fn an_oversized_gradient_shows_its_first_sixth() {
        let (pink, blue) = (Color32::from_rgb(255, 0, 128), Color32::from_rgb(0, 0, 255));
        let ramp = || PageLayer::Linear {
            stops: vec![pink, blue],
            horizontal: false,
        };
        let PageLayer::Linear { stops, .. } = window_gradient(ramp(), Some("600% 600%")) else {
            panic!("still linear");
        };
        assert_eq!(stops, vec![pink, pink.lerp_to_gamma(blue, 1.0 / 6.0)]);
        assert_eq!(window_gradient(ramp(), None), ramp());
        assert_eq!(window_gradient(ramp(), Some("100% 100%")), ramp());
    }

    /// The page ids the anchor tree keys its markup on are the ones these
    /// pages give, the pages the demo does not show too: a mix's and a
    /// radio's `mix` (`data-type=page`), the Feed's `feed`, an album's
    /// credits page's `album_credits` (the album's header), Explore's
    /// `explore` and the pages it opens' `view` (module headers), and the
    /// collection's `mycollection_` pages (the collection's grid and title).
    #[test]
    fn the_page_ids_the_tree_keys_on_are_the_pages() {
        let id = |page: Page| page_root(&page).page_id.expect("an id");
        assert_eq!(id(Page::Mix("m".into())), "mix");
        assert_eq!(id(Page::Radio("tidal:track:1".into())), "mix");
        assert_eq!(id(Page::Feed), "feed");
        assert_eq!(id(Page::AlbumCredits("1".into())), "album_credits");
        assert_eq!(id(super::super::explore::page()), "explore");
        assert_eq!(id(Page::Shelf("pages/genre_hip_hop".into())), "view");
        for page in [
            Page::Mixes,
            Page::Videos,
            Page::Downloaded,
            Page::SaveForLater,
            Page::Purchases,
        ] {
            assert!(id(page.clone()).starts_with("mycollection_"), "{page:?}");
        }
        assert_eq!(id(Page::Uploads), "your_uploads");
        assert_eq!(id(Page::Profile("7".into())), "profile");
    }

    /// The search page is TIDAL's results box for plugins (KoreanSearch puts
    /// its section first in `[data-test=search-results-top]`).
    #[test]
    fn the_search_page_is_the_results_box() {
        let page = page_root(&Page::Search);
        assert_eq!(page.test.as_deref(), Some("search-results-top"));
        assert_eq!(page_root(&Page::Home).test, None);
    }

    /// Cotton Candy Nights' colourways draw stars on the main container: a
    /// radial gradient per star whose colour ends at `1px`, tiled by a
    /// `background-size` per layer, their alpha a registered property the
    /// app does not resolve. Each was a glow over the whole window, opaque
    /// white, which made the window light and its text dark (Milky Way's
    /// sidebar names went black on the black sidebar). They are dots now,
    /// one per tile, and leave the window's colour alone.
    #[test]
    fn a_one_pixel_radial_gradient_is_a_tiled_dot_not_a_glow() {
        let star = "radial-gradient(circle at 10% 20%, hsla(0, 0%, 100%, ) 1px, transparent 0)";
        assert_eq!(
            page_layer(star),
            Some(PageLayer::Dot {
                at: [0.1, 0.2],
                radius: 1.0,
                color: Color32::WHITE,
                tile: None,
            })
        );
        let size = Some("100% 100%, 450px 240px, 350px");
        assert_eq!(
            sized(page_layer(star).unwrap(), 1, size, None),
            PageLayer::Dot {
                at: [0.1, 0.2],
                radius: 1.0,
                color: Color32::WHITE,
                tile: Some([450.0, 240.0]),
            }
        );
        assert_eq!(tile_size(size, 2), Some([350.0, 350.0]));
        assert_eq!(tile_size(size, 0), None, "a percentage is the box");
        assert_eq!(tile_size(size, 4), Some([450.0, 240.0]), "the list repeats");
        // Keywords either way round.
        let corner = "radial-gradient(circle at top right, #fff 2px, transparent 3px)";
        assert!(matches!(
            page_layer(corner),
            Some(PageLayer::Dot { at: [1.0, 0.0], .. })
        ));
        // Glows stay glows: a stop in percent, a large radius, or a second
        // colour.
        for glow in [
            "radial-gradient(ellipse at top left, rgb(10, 0, 23), transparent 70%)",
            "radial-gradient(circle at 50% 50%, #fff 40px, transparent 0)",
            "radial-gradient(circle, #fff 1px, #f00 2px)",
        ] {
            assert!(
                matches!(page_layer(glow), Some(PageLayer::Radial { .. })),
                "{glow}"
            );
        }

        // The main container's colour is the black under the stars.
        let mut o = DomOverlay::default();
        let mut host = HostOverride::default();
        host.style.background_image = Some(format!(
            "{star}, {}, linear-gradient(180deg, rgb(0, 0, 0), rgb(0, 0, 0))",
            star.replace("10% 20%", "70% 10%")
        ));
        o.hosts
            .insert(dom_anchors::keys::MAIN_CONTAINER.to_string(), host);
        assert_eq!(painted_container(&o), Some(Color32::BLACK));
    }

    /// CoverTheme clears the sidebar's wrapper (`[class^="_sidebarWrapper"]
    /// { background: unset }`) and tints `aside#sidebar` inside it 30 %
    /// grey: the sidebar is that grey over the cover gradients, as in TIDAL,
    /// not the clear wrapper with no tint at all.
    #[test]
    fn a_cleared_box_shows_the_fill_of_the_box_inside_it() {
        let host = |color: &str| {
            let mut h = HostOverride::default();
            h.style.background_color = Some(color.into());
            h
        };
        let mut o = DomOverlay::default();
        o.hosts
            .insert(dom_anchors::keys::SIDEBAR.into(), host("transparent"));
        o.hosts.insert(
            dom_anchors::keys::SIDEBAR_NAV.into(),
            host("rgba(36, 36, 41, 0.3)"),
        );
        test_overlay(Some(o));
        let shown = surface(dom_anchors::keys::SIDEBAR, Color32::BLACK);
        test_overlay(None);
        assert_eq!(shown, Color32::from_rgba_unmultiplied(36, 36, 41, 77));
    }

    /// CoverTheme's glows are CSS ellipses through the farthest corner
    /// that fade out at 70 % of the way: in a 2000 x 1000 box the one at the
    /// top left is clear from 1980 points right of its corner (and 990
    /// below), not a circle as wide as the diagonal fading to its end,
    /// which lit the whole window.
    /// A stop's position written against its colour's `)` is still its
    /// position (the cotton candy family's `rgb(var(--DMitty),0.02)70%`):
    /// TIDAL's ring ends at 70 %, Tidalfast's ran on to the edge.
    #[test]
    fn a_radial_stop_position_glued_to_its_colour_counts() {
        let layer = "radial-gradient(circle at center, rgb(10, 20, 30), rgb(200, 100, 50, 0.5)40%, transparent 90%)";
        let Some(PageLayer::Radial { at, .. }) = page_layer(layer) else {
            panic!("not a radial gradient");
        };
        assert_eq!(at, vec![0.0, 0.4, 0.9]);
    }

    #[test]
    fn a_radial_gradient_is_an_ellipse_with_its_stop_positions() {
        let layer = "radial-gradient(ellipse at top left, rgb(10, 20, 30, 0.5), transparent 70%)";
        let Some(PageLayer::Radial {
            center,
            stops,
            at,
            ellipse,
            size,
            ..
        }) = page_layer(layer)
        else {
            panic!("not a radial gradient");
        };
        assert_eq!(center, [0.0, 0.0]);
        assert_eq!(at, vec![0.0, 0.7]);
        assert!(ellipse);
        assert_eq!(size, RadialSize::FarthestCorner);
        let r = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2000.0, 1000.0));
        let radii = radial_radii(r, r.min, ellipse, size);
        assert!((radii.x - 2828.4).abs() < 1.0 && (radii.y - 1414.2).abs() < 1.0);
        let mesh = radial_mesh(r, r.min, radii, &stops, &at, None).unwrap();
        // The ring where it turns clear crosses the axes at 70 %.
        let clear: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.color == Color32::TRANSPARENT && v.pos.y.abs() < 0.01)
            .map(|v| v.pos.x)
            .collect();
        assert!(clear.iter().any(|x| (x - 1980.0).abs() < 1.0), "{clear:?}");
        let down: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.color == Color32::TRANSPARENT && v.pos.x.abs() < 0.01 && v.pos.y > 0.0)
            .map(|v| v.pos.y)
            .collect();
        assert!(down.iter().any(|y| (y - 990.0).abs() < 1.0), "{down:?}");

        // Circles, sizes and stops without positions, as CSS fills them in.
        let Some(PageLayer::Radial {
            center,
            at,
            ellipse,
            size,
            ..
        }) = page_layer(
            "radial-gradient(circle closest-side at 25% 75%, red, green, blue 80%, white)",
        )
        else {
            panic!("not a radial gradient");
        };
        assert_eq!(center, [0.25, 0.75]);
        assert!(!ellipse);
        assert_eq!(size, RadialSize::ClosestSide);
        assert_eq!(at, vec![0.0, 0.4, 0.8, 1.0]);
        let radii = radial_radii(r, egui::pos2(500.0, 750.0), ellipse, size);
        assert_eq!(radii, egui::Vec2::splat(250.0));
    }

    /// A tidal-genres pill (`font-family: Consolas, monospace`) drawn in
    /// one frame of `ctx`, which also loads and installs the fonts as
    /// `begin_frame` does: the families its text was laid out in.
    fn pill_families(ctx: &egui::Context) -> Vec<egui::FontFamily> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            fonts_tick(ui.ctx());
            super::super::plugin_slots::inline(ui, "main", crate::luna::dom::Position::Prepend);
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Hip-Hop/Rap" => {
                    Some(t.galley.job.sections[0].format.font_id.family.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// An overlay with one tidal-genres pill in `family`, and a font
    /// named "Consolas" declared in a `data:` URL (the system's Consolas
    /// on Windows, the same everywhere for the test).
    fn pill_overlay(family: &str) -> DomOverlay {
        use crate::luna::dom::{FontSource, Injected, Position, VNode};
        use base64::Engine;
        let inter = base64::engine::general_purpose::STANDARD.encode(fastframe_fonts::INTER);
        DomOverlay {
            version: 1,
            fonts: vec![FontSource {
                family: "Consolas".into(),
                src: format!("url(data:font/ttf;base64,{inter})"),
                weight: None,
            }]
            .into(),
            injected: vec![Injected {
                anchor: "main".into(),
                position: Position::Prepend,
                nodes: vec![VNode {
                    id: 1,
                    tag: "span".into(),
                    style: Style {
                        font_family: Some(family.into()),
                        ..Style::default()
                    },
                    children: vec![VNode {
                        id: 2,
                        tag: "#text".into(),
                        text: Some("Hip-Hop/Rap".into()),
                        ..VNode::default()
                    }],
                    ..VNode::default()
                }],
            }],
            ..DomOverlay::default()
        }
    }

    /// Frames of `ctx` until the pill is drawn in `want` (the fonts load
    /// on a thread of their own), at most two seconds.
    fn pill_until(ctx: &egui::Context, want: &egui::FontFamily) -> Vec<egui::FontFamily> {
        let mut drawn = Vec::new();
        for _ in 0..200 {
            drawn = pill_families(ctx);
            if drawn.contains(want) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drawn
    }

    /// A window replaced while Luna runs (compact mode, the title bar
    /// setting, back from the tray) is a new egui context holding only the
    /// app's fonts. The families plugins had loaded stayed bound, so the
    /// first genre pill drawn in one aborted the app: `FontFamily::Name(
    /// "Consolas") is not bound to any fonts`. The new window draws it in
    /// the app's face until the fonts are installed in it, then in its own.
    #[test]
    fn plugin_fonts_are_installed_again_in_a_new_window() {
        let consolas = egui::FontFamily::Name("Consolas".into());
        test_overlay(Some(pill_overlay("Consolas, monospace")));
        let first = egui::Context::default();
        crate::theme::install(&first);
        let before = pill_until(&first, &consolas);
        // The window is closed and another one made, as `App::attach` does.
        drop(first);
        let second = egui::Context::default();
        crate::theme::install(&second);
        let at_once = pill_families(&second);
        let after = pill_until(&second, &consolas);
        test_overlay(None);
        assert_eq!(
            before,
            std::slice::from_ref(&consolas),
            "in the plugin's font"
        );
        assert_eq!(
            at_once,
            [crate::theme::regular(12.0).family],
            "the app's face"
        );
        assert_eq!(after, [consolas], "and in it again in the new window");
    }

    /// Plugin text is handed to egui in a named family only when egui's
    /// fonts have it: a family listed as loaded that egui does not have is
    /// drawn in the app's face for that frame, never aborting the app.
    #[test]
    fn a_family_egui_lacks_draws_in_the_apps_face() {
        test_overlay(Some(pill_overlay("Consolas, monospace")));
        test_font_families(&["Consolas"]);
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut drawn = Vec::new();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                super::super::plugin_slots::inline(ui, "main", crate::luna::dom::Position::Prepend);
            });
            out.textures_delta.clear();
            drawn = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Hip-Hop/Rap" => {
                        Some(t.galley.job.sections[0].format.font_id.family.clone())
                    }
                    _ => None,
                })
                .collect();
        }
        test_overlay(None);
        assert_eq!(
            drawn,
            [crate::theme::regular(12.0).family],
            "the app's face"
        );
    }

    /// The settings of a plugin drawn in `@luna/ui`'s look use MUI's font
    /// once it is loaded: one listed as loaded that egui does not have is
    /// the app's face, as for plugin text.
    #[test]
    fn mui_text_in_a_family_egui_lacks_draws_in_the_apps_face() {
        use super::super::luna_settings::{Mui, title_block};
        test_overlay(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        test_font_families(&["Roboto"]);
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mui = Mui::new(&crate::theme::Palette::dark());
        let mut drawn = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                title_block(ui, &mui, "Scrobbling", "", 300.0);
            });
            out.textures_delta.clear();
            drawn = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Scrobbling" => {
                        Some(t.galley.job.sections[0].format.font_id.family.clone())
                    }
                    _ => None,
                })
                .collect();
        }
        test_overlay(None);
        assert_eq!(drawn, [crate::theme::regular(12.0).family]);
    }

    /// A theme that makes TIDAL's context menu see-through and paints it
    /// with a `::before` glass (`[role=menu] { background-color:
    /// transparent } [role=menu]::before { background-color: rgba(0, 0, 0,
    /// 0.5); backdrop-filter: blur(..) }`) shows the page through the
    /// glass, as TIDAL does. The menu's own colour was laid under the
    /// glass first, opaque: a black menu. A menu the theme gives a colour
    /// keeps it under the box.
    #[test]
    fn a_see_through_menus_glass_lies_over_the_page() {
        let key = dom_anchors::keys::THEME_MENU;
        let menu_fills = |own: &str| {
            let mut o = DomOverlay {
                version: 9,
                ..DomOverlay::default()
            };
            o.hosts.insert(
                key.to_string(),
                HostOverride {
                    style: Style {
                        background_color: Some(own.into()),
                        ..Style::default()
                    },
                    before: Some(Style {
                        position: Some("absolute".into()),
                        top: Some("0".into()),
                        right: Some("0".into()),
                        bottom: Some("0".into()),
                        left: Some("0".into()),
                        background_color: Some("rgba(0, 0, 0, 0.5)".into()),
                        ..Style::default()
                    }),
                    ..HostOverride::default()
                },
            );
            test_overlay(Some(o));
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let palette = crate::theme::Palette::dark();
            let mut fills = Vec::new();
            for _ in 0..3 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    super::super::widgets::menu_frame(&palette).show(ui, |ui| {
                        ui.set_min_size(egui::vec2(200.0, 100.0));
                    });
                    anchor_look::paint_menu_boxes(ui.ctx(), palette.menu_bg());
                });
                out.textures_delta.clear();
                fills.clear();
                let mut walk = vec![];
                walk.extend(out.shapes.iter().map(|c| c.shape.clone()));
                while let Some(shape) = walk.pop() {
                    match shape {
                        egui::Shape::Vec(v) => walk.extend(v),
                        egui::Shape::Rect(r) if r.rect.width() >= 200.0 && r.fill.a() > 0 => {
                            fills.push(r.fill);
                        }
                        _ => {}
                    }
                }
            }
            test_overlay(None);
            fills
        };
        let see_through = menu_fills("transparent");
        assert!(
            see_through.iter().all(|c| c.a() < 255),
            "nothing opaque under the glass: {see_through:?}"
        );
        // Nor egui's frame shadow, which lies under the whole box: only
        // the glass is seen over the page.
        assert_eq!(see_through, [Color32::from_black_alpha(128)]);
        let coloured = menu_fills("rgb(10, 20, 30)");
        assert!(coloured.iter().any(|c| c.a() == 255), "{coloured:?}");
    }

    /// A theme's border on a box it gives no corners (Catppuccin Mocha
    /// Blue's `[role=menu] { border: 1px solid }`) follows the part's own
    /// corners, as TIDAL's rounded menu keeps its radius under the border;
    /// it was drawn square over the rounded menu. Corners the theme sets
    /// still win.
    #[test]
    fn a_border_without_corners_of_its_own_follows_the_parts() {
        let key = dom_anchors::keys::THEME_MENU;
        let border_corners = |radius: Option<&str>| {
            let mut o = DomOverlay {
                version: 9,
                ..DomOverlay::default()
            };
            o.hosts.insert(
                key.to_string(),
                HostOverride {
                    style: Style {
                        border: Some("1px solid rgb(69, 71, 90)".into()),
                        border_radius: radius.map(str::to_string),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
            test_overlay(Some(o));
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let r = Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(200.0, 300.0));
                paint_host_layers_rounded(ui, key, r, Some(egui::CornerRadius::same(12)));
            });
            out.textures_delta.clear();
            test_overlay(None);
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.stroke.color == Color32::from_rgb(69, 71, 90) => {
                        Some(r.corner_radius)
                    }
                    _ => None,
                })
                .expect("the border")
        };
        assert_eq!(border_corners(None), egui::CornerRadius::same(12));
        assert_eq!(border_corners(Some("4px")), egui::CornerRadius::same(4));
        assert_eq!(border_corners(Some("0")), egui::CornerRadius::ZERO);
    }

    #[test]
    fn translucent_menu_surface_composites_over_under_for_contrast() {
        let mut o = DomOverlay {
            version: 10,
            ..DomOverlay::default()
        };
        o.vars.insert(
            "--wave-color-solid-contrast-fill".into(),
            "rgb(255, 255, 255)".into(),
        );
        o.hosts.insert(
            dom_anchors::keys::THEME_MENU.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgba(255, 255, 255, 0.15)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            dom_anchors::keys::THEME_MENU_TEXT.into(),
            HostOverride {
                style: Style {
                    color: Some("rgb(240, 240, 240)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let under = Color32::from_rgb(24, 24, 24);
        let words = menu_words(under);
        let row = menu_row_words(under);
        test_overlay(None);
        assert_eq!(words, Some(Color32::WHITE));
        assert_eq!(row, Some(Color32::from_rgb(240, 240, 240)));
    }

    #[test]
    fn granular_claims_paints_box_is_pure_and_fill_border_layers_are_independent() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let key = "test-granular-card";
        let mut o = DomOverlay {
            version: 101,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(20, 30, 40)".into()),
                    border: Some("2px solid rgb(220, 40, 40)".into()),
                    background_image: Some(
                        "linear-gradient(rgb(10, 20, 30), rgb(40, 50, 60))".into(),
                    ),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        // Pure predicates must not claim fill, border, or layers.
        assert!(paints_box(key));
        let look = anchor_look::anchor_look(key).expect("anchor_look");
        assert!(look.paints_box());
        assert!(!underlay::fill_claimed(key));
        assert!(!underlay::border_claimed(key));
        assert!(!underlay::layers_claimed(key));

        // fill_or claims fill only, leaving border unpainted by the native part for underlay.
        let fill = underlay::reading(key, || look.fill_or(Color32::BLACK));
        assert_eq!(fill, Color32::from_rgb(20, 30, 40));
        assert!(underlay::fill_claimed(key));
        assert!(!underlay::border_claimed(key));
        assert!(!underlay::layers_claimed(key));

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let r = Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(120.0, 80.0));
        let tree = Arc::new(HostTree {
            viewport: [800.0, 600.0],
            nodes: vec![HostNode {
                key: key.into(),
                tag: "div".into(),
                rect: Some([r.min.x, r.min.y, r.width(), r.height()]),
                ..HostNode::default()
            }],
            ..HostTree::default()
        });
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter()
                .rect_filled(r, 0.0, Color32::from_rgb(20, 30, 40));
            test_part_painted(ui, key);
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();
        // Because fill was claimed but border was not, underlay painted the border without overwriting fill.
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(21.0, 21.0), Color32::BLACK),
            Color32::from_rgb(220, 40, 40)
        );
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(60.0, 60.0), Color32::BLACK),
            Color32::from_rgb(20, 30, 40)
        );

        // Now test paint_host_layers: claims layers ONLY, leaving fill and border for underlay.
        test_clear_underlay();
        let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_host_layers(ui, key, r);
            assert!(!underlay::fill_claimed(key));
            assert!(!underlay::border_claimed(key));
            assert!(underlay::layers_claimed(key));
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out2.textures_delta.clear();
        assert_eq!(
            test_colour_at(&out2.shapes, egui::pos2(21.0, 21.0), Color32::BLACK),
            Color32::from_rgb(220, 40, 40)
        );

        // AnchorLook::paint_box claims only the properties actually present/painted.
        let border_only_key = "test-border-only";
        let mut o2 = DomOverlay {
            version: 109,
            ..DomOverlay::default()
        };
        o2.hosts.insert(
            border_only_key.into(),
            HostOverride {
                style: Style {
                    border: Some("1px solid rgb(100, 200, 100)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o2));
        test_clear_underlay();
        let look2 = anchor_look::anchor_look(border_only_key).expect("border look");
        let mut out3 = ctx.run_ui(egui::RawInput::default(), |ui| {
            anchor_look::paint_look(ui, border_only_key, &look2, r, egui::CornerRadius::ZERO);
        });
        out3.textures_delta.clear();
        assert!(!underlay::fill_claimed(border_only_key));
        assert!(underlay::border_claimed(border_only_key));
        assert!(!underlay::layers_claimed(border_only_key));

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn shell_fill_and_shell_borders_distinction() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let border_col = Color32::from_rgb(250, 20, 30);
        let border_css = "2px solid rgb(250, 20, 30)";
        let un_suppressed = [
            dom_anchors::keys::MAIN,
            dom_anchors::keys::HEADER,
            dom_anchors::keys::BAR,
            dom_anchors::keys::MAIN_CONTAINER,
            dom_anchors::keys::SIDEBAR_NAV,
        ];
        let suppressed = dom_anchors::keys::QUEUE_PANEL;

        let mut o = DomOverlay {
            version: 102,
            ..DomOverlay::default()
        };
        for key in un_suppressed.into_iter().chain([suppressed]) {
            o.hosts.insert(
                key.into(),
                HostOverride {
                    style: Style {
                        background_color: Some("rgb(30, 30, 35)".into()),
                        border: Some(border_css.into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
        }
        test_overlay(Some(o));
        test_clear_underlay();

        let all_keys: Vec<&str> = un_suppressed.into_iter().chain([suppressed]).collect();
        let nodes: Vec<HostNode> = all_keys
            .iter()
            .enumerate()
            .map(|(i, key)| HostNode {
                key: (*key).into(),
                tag: "div".into(),
                rect: Some([20.0 + i as f32 * 120.0, 20.0, 100.0, 100.0]),
                ..HostNode::default()
            })
            .collect();
        let tree = Arc::new(HostTree {
            viewport: [1000.0, 400.0],
            nodes,
            ..HostTree::default()
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (i, key) in all_keys.iter().enumerate() {
                let r = Rect::from_min_size(
                    egui::pos2(20.0 + i as f32 * 120.0, 20.0),
                    egui::vec2(100.0, 100.0),
                );
                ui.painter()
                    .rect_filled(r, 0.0, Color32::from_rgb(10, 10, 10));
                test_part_painted(ui, key);
            }
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();

        for (i, key) in all_keys.iter().enumerate() {
            let x = 20.0 + i as f32 * 120.0;
            let edge = test_colour_at(&out.shapes, egui::pos2(x + 1.0, 21.0), Color32::BLACK);
            if *key == suppressed {
                assert_ne!(
                    edge, border_col,
                    "{key} border should stay suppressed by SHELL_BORDERS"
                );
            } else {
                assert_eq!(
                    edge, border_col,
                    "{key} border must not be suppressed by SHELL_BORDERS"
                );
            }
        }
        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn same_rect_parent_and_child_preserve_both_borders() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let mut o = DomOverlay {
            version: 103,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "hero-cover".into(),
            HostOverride {
                style: Style {
                    border: Some("3px solid rgb(240, 40, 40)".into()),
                    box_sizing: Some("border-box".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "hero-cover-art".into(),
            HostOverride {
                style: Style {
                    border: Some("2px solid rgb(40, 240, 40)".into()),
                    background_color: Some("rgb(15, 15, 15)".into()),
                    box_sizing: Some("border-box".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "progress-bar".into(),
            HostOverride {
                style: Style {
                    border: Some("2px solid rgb(40, 120, 240)".into()),
                    box_sizing: Some("content-box".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        let cover_rect = Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(120.0, 120.0));
        let bar_rect = Rect::from_min_size(egui::pos2(200.0, 30.0), egui::vec2(100.0, 8.0));
        let tree = Arc::new(HostTree {
            viewport: [600.0, 400.0],
            nodes: vec![
                HostNode {
                    key: "hero-cover".into(),
                    tag: "div".into(),
                    rect: Some([20.0, 20.0, 120.0, 120.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "hero-cover-art".into(),
                    parent: Some("hero-cover".into()),
                    tag: "div".into(),
                    rect: Some([20.0, 20.0, 120.0, 120.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "progress-bar".into(),
                    tag: "div".into(),
                    rect: Some([200.0, 30.0, 100.0, 8.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "progress-indicator".into(),
                    parent: Some("progress-bar".into()),
                    tag: "div".into(),
                    rect: Some([200.0, 30.0, 60.0, 8.0]),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let font = crate::theme::regular(12.0);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            // Paint a label inside hero-cover-art (no full opaque cover rect hiding `before` fill)
            // plus an opaque fill inside progress-bar.
            ui.painter().text(
                egui::pos2(80.0, 80.0),
                egui::Align2::CENTER_CENTER,
                "ART",
                font.clone(),
                Color32::WHITE,
            );
            ui.painter()
                .rect_filled(bar_rect, 0.0, Color32::from_rgb(5, 5, 5));
            test_part_painted(ui, "hero-cover");
            test_part_painted(ui, "progress-bar");
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();

        // Parent border-box outer border (3 px at [20..23]) and child inset border (2 px at [23..25]) both remain visible.
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(21.5, 21.5), Color32::BLACK),
            Color32::from_rgb(240, 40, 40)
        );
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(24.0, 24.0), Color32::BLACK),
            Color32::from_rgb(40, 240, 40)
        );
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(60.0, 60.0), Color32::BLACK),
            Color32::from_rgb(15, 15, 15)
        );
        // content-box parent border expands 2 px outside [200..300, 30..38].
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(199.0, 34.0), Color32::BLACK),
            Color32::from_rgb(40, 120, 240)
        );

        // Even with an opaque native cover rect drawn on top of `before`, both borders stay visible.
        test_clear_underlay();
        let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter()
                .rect_filled(cover_rect, 0.0, Color32::from_rgb(5, 5, 5));
            test_part_painted(ui, "hero-cover");
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out2.textures_delta.clear();
        assert_eq!(
            test_colour_at(&out2.shapes, egui::pos2(21.5, 21.5), Color32::BLACK),
            Color32::from_rgb(240, 40, 40)
        );
        assert_eq!(
            test_colour_at(&out2.shapes, egui::pos2(24.0, 24.0), Color32::BLACK),
            Color32::from_rgb(40, 240, 40)
        );

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn inked_wrapper_colours_text_when_child_has_no_rect_or_svg_only() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let mut o = DomOverlay {
            version: 104,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "label-wrap".into(),
            HostOverride {
                style: Style {
                    color: Some("rgb(250, 50, 50)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "icon-wrap".into(),
            HostOverride {
                style: Style {
                    color: Some("rgb(50, 250, 50)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "split-wrap".into(),
            HostOverride {
                style: Style {
                    color: Some("rgb(50, 50, 250)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        let tree = Arc::new(HostTree {
            viewport: [400.0, 300.0],
            nodes: vec![
                HostNode {
                    key: "label-wrap".into(),
                    tag: "button".into(),
                    rect: Some([20.0, 20.0, 140.0, 28.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "label-span".into(),
                    parent: Some("label-wrap".into()),
                    tag: "span".into(),
                    text: Some("A".into()),
                    rect: None,
                    ..HostNode::default()
                },
                HostNode {
                    key: "icon-wrap".into(),
                    tag: "button".into(),
                    rect: Some([20.0, 70.0, 140.0, 28.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "icon-svg".into(),
                    parent: Some("icon-wrap".into()),
                    tag: "svg".into(),
                    rect: Some([22.0, 74.0, 16.0, 16.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "split-wrap".into(),
                    tag: "div".into(),
                    rect: Some([20.0, 120.0, 140.0, 28.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "split-child".into(),
                    parent: Some("split-wrap".into()),
                    tag: "span".into(),
                    rect: Some([24.0, 122.0, 80.0, 24.0]),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let orig = Color32::from_rgb(200, 200, 200);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = crate::theme::regular(14.0);
            ui.painter().text(
                egui::pos2(40.0, 26.0),
                egui::Align2::LEFT_TOP,
                "A",
                font.clone(),
                orig,
            );
            ui.painter().text(
                egui::pos2(50.0, 76.0),
                egui::Align2::LEFT_TOP,
                "B",
                font.clone(),
                orig,
            );
            ui.painter().text(
                egui::pos2(40.0, 126.0),
                egui::Align2::LEFT_TOP,
                "C",
                font,
                orig,
            );
            test_part_painted(ui, "label-wrap");
            test_part_painted(ui, "icon-wrap");
            test_part_painted(ui, "split-wrap");
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();

        let text_color = |ch: &str| -> Color32 {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == ch => Some(
                        t.override_text_color
                            .unwrap_or_else(|| t.galley.job.sections[0].format.color),
                    ),
                    _ => None,
                })
                .expect("text shape")
        };
        assert_eq!(text_color("A"), Color32::from_rgb(250, 50, 50));
        assert_eq!(text_color("B"), Color32::from_rgb(50, 250, 50));
        assert_eq!(text_color("C"), orig);

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn look_dump_status_tracks_seen_across_frame_and_resets_on_begin_frame() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let mut o = DomOverlay {
            version: 105,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "seen-box".into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(90, 110, 130)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();
        with(|s| s.underlay.begin_frame());

        let tree = Arc::new(HostTree {
            viewport: [400.0, 300.0],
            nodes: vec![HostNode {
                key: "seen-box".into(),
                tag: "div".into(),
                rect: Some([20.0, 20.0, 100.0, 60.0]),
                ..HostNode::default()
            }],
            ..HostTree::default()
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 60.0)),
                0.0,
                Color32::BLACK,
            );
            test_part_painted(ui, "seen-box");
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();

        let status = with(|s| s.underlay.status("seen-box"));
        assert_eq!(status, [false, true, true]);

        with(|s| s.underlay.begin_frame());
        let after_begin = with(|s| s.underlay.status("seen-box"));
        assert_eq!(after_begin, [false, false, false]);

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn box_layers_memoize_per_overlay_version_and_viewport() {
        use crate::luna::dom::{HostOverride, Style};
        let key = "memo-box";
        let mut o = DomOverlay {
            version: 106,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    background_image: Some("linear-gradient(rgb(1, 2, 3), rgb(4, 5, 6))".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o.clone()));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        with(|s| s.frame.viewport = [1200.0, 800.0]);

        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_host_layers(
                ui,
                key,
                Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 50.0)),
            );
        });
        out.textures_delta.clear();
        let first_ptr = with(|s| {
            let bl = s.box_layers.as_ref().expect("box_layers cached");
            assert_eq!(bl.0, 106);
            assert_eq!(bl.1, [1200.0, 800.0]);
            Arc::as_ptr(bl.3.0.get(key).expect("entry"))
        });

        let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_host_layers(
                ui,
                key,
                Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 50.0)),
            );
        });
        out2.textures_delta.clear();
        let second_ptr =
            with(|s| Arc::as_ptr(s.box_layers.as_ref().unwrap().3.0.get(key).unwrap()));
        assert_eq!(first_ptr, second_ptr, "cache hit must reuse the exact Arc");

        // Changing viewport invalidates box_layers.
        with(|s| s.frame.viewport = [1440.0, 900.0]);
        let mut out3 = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_host_layers(
                ui,
                key,
                Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 50.0)),
            );
        });
        out3.textures_delta.clear();
        with(|s| {
            let bl = s.box_layers.as_ref().unwrap();
            assert_eq!(bl.1, [1440.0, 900.0]);
        });

        // Bumping overlay version invalidates box_layers.
        o.version = 107;
        test_overlay(Some(o));
        with(|s| assert!(s.box_layers.is_none()));
        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn underlay_flush_4800_nodes_scales_linearly() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let mut o = DomOverlay {
            version: 108,
            ..DomOverlay::default()
        };
        let mut nodes = Vec::with_capacity(4800);
        for g in 0..600 {
            let y = (g as f32) * 32.0;
            let parent_key = format!("card:{g}");
            let img_key = format!("card:{g}:img");
            let label_key = format!("card:{g}:label");
            o.hosts.insert(
                parent_key.clone(),
                HostOverride {
                    style: Style {
                        background_color: Some("rgb(24, 24, 28)".into()),
                        border: Some("1px solid rgb(60, 60, 70)".into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
            o.hosts.insert(
                label_key.clone(),
                HostOverride {
                    style: Style {
                        color: Some("rgb(220, 220, 230)".into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
            nodes.push(HostNode {
                key: parent_key.clone(),
                tag: "div".into(),
                rect: Some([20.0, y, 400.0, 28.0]),
                ..HostNode::default()
            });
            nodes.push(HostNode {
                key: img_key,
                parent: Some(parent_key.clone()),
                tag: "img".into(),
                rect: Some([24.0, y + 2.0, 24.0, 24.0]),
                ..HostNode::default()
            });
            nodes.push(HostNode {
                key: label_key,
                parent: Some(parent_key.clone()),
                tag: "span".into(),
                text: Some("Title".into()),
                rect: Some([56.0, y + 4.0, 120.0, 20.0]),
                ..HostNode::default()
            });
            for k in 0..5 {
                nodes.push(HostNode {
                    key: format!("card:{g}:meta:{k}"),
                    parent: Some(parent_key.clone()),
                    tag: "span".into(),
                    rect: Some([180.0 + k as f32 * 40.0, y + 6.0, 32.0, 16.0]),
                    ..HostNode::default()
                });
            }
        }
        assert_eq!(nodes.len(), 4800);
        test_overlay(Some(o));
        test_clear_underlay();

        let tree = Arc::new(HostTree {
            viewport: [1280.0, 20_000.0],
            nodes,
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let font = crate::theme::regular(12.0);
        let start = Instant::now();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            for g in 0..600 {
                let y = (g as f32) * 32.0;
                let k = format!("card:{g}");
                ui.painter().rect_filled(
                    Rect::from_min_size(egui::pos2(20.0, y), egui::vec2(400.0, 28.0)),
                    0.0,
                    Color32::from_rgb(10, 10, 10),
                );
                test_part_painted(ui, &k);
                ui.painter().text(
                    egui::pos2(60.0, y + 6.0),
                    egui::Align2::LEFT_TOP,
                    "Title",
                    font.clone(),
                    Color32::WHITE,
                );
            }
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(5),
            "4800-node underlay flush took too long: {elapsed:?}"
        );

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn backdrop_claim_prevents_double_paint_and_updates_status() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let _gpu = crate::ui::backdrop::force(true);
        let key = "test-backdrop-box";
        let mut o = DomOverlay {
            version: 110,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgba(20, 30, 40, 0.5)".into()),
                    backdrop_filter: Some("blur(8px)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let r = Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(120.0, 80.0));
        let tree = Arc::new(HostTree {
            viewport: [400.0, 300.0],
            nodes: vec![HostNode {
                key: key.into(),
                tag: "div".into(),
                rect: Some([r.min.x, r.min.y, r.width(), r.height()]),
                ..HostNode::default()
            }],
            ..HostTree::default()
        });

        let count_callbacks = |shapes: &[egui::epaint::ClippedShape]| -> usize {
            let mut n = 0usize;
            let mut stack: Vec<&egui::Shape> = shapes.iter().map(|c| &c.shape).collect();
            while let Some(s) = stack.pop() {
                match s {
                    egui::Shape::Callback(_) => n += 1,
                    egui::Shape::Vec(v) => stack.extend(v.iter()),
                    _ => {}
                }
            }
            n
        };

        // Case 1: backdrop_fill claims backdrop and fill, so underlay must not emit a second backdrop callback.
        let mut out1 = ctx.run_ui(egui::RawInput::default(), |ui| {
            if let Some((bd, fill)) = backdrop_fill(key) {
                crate::ui::backdrop::paint(ui.painter(), r, egui::CornerRadius::ZERO, &bd);
                if let Some(fill) = fill {
                    ui.painter().rect_filled(r, 0.0, fill);
                }
            }
            test_part_painted(ui, key);
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out1.textures_delta.clear();
        assert!(underlay::backdrop_claimed(key));
        assert_eq!(count_callbacks(&out1.shapes), 1);
        assert_eq!(with(|s| s.underlay.status(key)), [true, true, false]);

        // Case 2: anchor_look::paint_look claims backdrop, so underlay must not emit a second backdrop callback.
        test_clear_underlay();
        let look = anchor_look::anchor_look(key).expect("look");
        let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
            anchor_look::paint_look(ui, key, &look, r, egui::CornerRadius::ZERO);
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out2.textures_delta.clear();
        assert!(underlay::backdrop_claimed(key));
        assert_eq!(count_callbacks(&out2.shapes), 1);

        // Case 3: shadow_claimed also surfaces in Underlay::status[0].
        test_clear_underlay();
        underlay::claim_shadow_of("shadow-only-key");
        assert!(with(|s| s.underlay.status("shadow-only-key")[0]));

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn look_sides_without_layers_paints_and_claims_border() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let underlay_key = "clip-text-underlay";
        let native_key = "clip-text-native";
        let mut o = DomOverlay {
            version: 111,
            ..DomOverlay::default()
        };
        for key in [underlay_key, native_key] {
            o.hosts.insert(
                key.into(),
                HostOverride {
                    style: Style {
                        background_clip: Some("text".into()),
                        background_color: Some("rgb(200, 100, 50)".into()),
                        border: Some("2px solid rgb(30, 210, 90)".into()),
                        border_width: Some("0px 0px 2px 0px".into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
        }
        test_overlay(Some(o));
        test_clear_underlay();

        let look = anchor_look::anchor_look(underlay_key).expect("look");
        assert!(!look.layers);
        assert!(look.sides.is_some());

        let r = Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(120.0, 40.0));
        let tree = Arc::new(HostTree {
            viewport: [400.0, 300.0],
            nodes: vec![HostNode {
                key: underlay_key.into(),
                tag: "span".into(),
                rect: Some([r.min.x, r.min.y, r.width(), r.height()]),
                ..HostNode::default()
            }],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter()
                .rect_filled(r, 0.0, Color32::from_rgb(10, 10, 10));
            test_part_painted(ui, underlay_key);
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(60.0, 59.0), Color32::BLACK),
            Color32::from_rgb(30, 210, 90)
        );

        test_clear_underlay();
        let look2 = anchor_look::anchor_look(native_key).expect("look2");
        let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
            anchor_look::paint_look(ui, native_key, &look2, r, egui::CornerRadius::ZERO);
        });
        out2.textures_delta.clear();
        assert!(underlay::border_claimed(native_key));
        assert!(!underlay::fill_claimed(native_key));
        assert!(!underlay::layers_claimed(native_key));
        assert_eq!(
            test_colour_at(&out2.shapes, egui::pos2(60.0, 59.0), Color32::BLACK),
            Color32::from_rgb(30, 210, 90)
        );

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn nav_style_now_claims_fill_only_not_borders() {
        use crate::luna::dom::{HostOverride, Style};
        let key = "test-nav-item";
        let mut o = DomOverlay {
            version: 112,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(20, 30, 40)".into()),
                    border: Some("1px solid rgb(240, 60, 60)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        let nav = nav_style(key);
        assert!(nav.is_some());
        assert!(underlay::fill_claimed(key));
        assert!(!underlay::border_claimed(key));
        assert!(!underlay::layers_claimed(key));

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn themed_palette_clears_var_dependent_caches_when_vars_change() {
        use crate::luna::dom::{HostOverride, Style};
        let key = "var-dependent-box";
        let mut o = DomOverlay {
            version: 113,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    background_image: Some(
                        "linear-gradient(var(--wave-color-solid-accent-fill), rgb(0, 0, 0))".into(),
                    ),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let _ = themed_palette(Palette::dark());
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_host_layers(
                ui,
                key,
                Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(80.0, 40.0)),
            );
            let _ = anchor_look::anchor_look(key);
        });
        out.textures_delta.clear();
        with(|s| {
            assert!(s.box_layers.is_some());
            assert!(s.theme_boxes.is_some());
        });

        let mut alt = Palette::light();
        alt.accent = Color32::from_rgb(10, 200, 120);
        let _ = themed_palette(alt);
        with(|s| {
            assert!(s.page_layers.is_none());
            assert!(s.box_layers.is_none());
            assert!(s.nav_blur.is_none());
            assert!(s.moving_layers.is_empty());
            assert!(s.theme_boxes.is_none());
        });

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn over_img_marks_sibling_overlay_holding_play_button() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let mut o = DomOverlay {
            version: 114,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "card:0:overlay".into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(40, 180, 220)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        let img_r = Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 100.0));
        let tree = Arc::new(HostTree {
            viewport: [400.0, 300.0],
            nodes: vec![
                HostNode {
                    key: "card:0".into(),
                    tag: "div".into(),
                    rect: Some([20.0, 20.0, 100.0, 100.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "card:0:img".into(),
                    parent: Some("card:0".into()),
                    tag: "img".into(),
                    rect: Some([20.0, 20.0, 100.0, 100.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "card:0:overlay".into(),
                    parent: Some("card:0".into()),
                    tag: "div".into(),
                    rect: Some([20.0, 20.0, 100.0, 100.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "card:0:play".into(),
                    parent: Some("card:0:overlay".into()),
                    tag: "button".into(),
                    rect: Some([50.0, 50.0, 40.0, 40.0]),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter().image(
                egui::TextureId::Managed(1),
                img_r,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::from_rgb(10, 10, 10),
            );
            test_part_painted(ui, "card:0");
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();

        // card:0:overlay holds a play button child, yet shares the preceding img rect
        // without containing an img descendant, so its fill paints OVER the image mesh.
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(30.0, 30.0), Color32::BLACK),
            Color32::from_rgb(40, 180, 220)
        );

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn movers_transforms_placed_boxes_outside_initial_y_band() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let mut o = DomOverlay {
            version: 115,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "mv-wrap".into(),
            HostOverride {
                style: Style {
                    transform: Some("translateY(140px)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "mv-child".into(),
            HostOverride {
                style: Style {
                    border: Some("2px solid rgb(230, 70, 70)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        // Parent mv-wrap's rect is at y=20..60, while mv-child's Placed border lies at y=180..220
        // (outside mv-wrap's initial Y band). Moving mv-wrap by +140px must move mv-child to y=320..360.
        let child_rect = Rect::from_min_size(egui::pos2(20.0, 180.0), egui::vec2(120.0, 40.0));
        let tree = Arc::new(HostTree {
            viewport: [400.0, 600.0],
            nodes: vec![
                HostNode {
                    key: "mv-wrap".into(),
                    tag: "div".into(),
                    rect: Some([20.0, 20.0, 120.0, 40.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "mv-child".into(),
                    parent: Some("mv-wrap".into()),
                    tag: "div".into(),
                    rect: Some([20.0, 180.0, 120.0, 40.0]),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter()
                .rect_filled(child_rect, 0.0, Color32::from_rgb(12, 12, 12));
            test_part_painted(ui, "mv-wrap");
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();

        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(21.0, 321.0), Color32::BLACK),
            Color32::from_rgb(230, 70, 70)
        );
        assert_ne!(
            test_colour_at(&out.shapes, egui::pos2(21.0, 181.0), Color32::BLACK),
            Color32::from_rgb(230, 70, 70)
        );

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn shell_fill_excludes_bar_and_theme_menu_box() {
        test_clear_underlay();
        assert!(!underlay::fill_claimed(dom_anchors::keys::BAR));
        assert!(!underlay::fill_claimed(dom_anchors::keys::THEME_MENU_BOX));
    }

    #[test]
    fn subpixel_circle_outer_shadow_emits_continuous_round_mesh() {
        let r = Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(1.5, 1.5));
        let shape = outer_shadow_shape_f32(
            r,
            [0.75; 4],
            egui::epaint::Shadow {
                offset: [0, 0],
                blur: 8,
                spread: 2,
                color: Color32::WHITE,
            },
        );
        let egui::Shape::Vec(parts) = shape else {
            panic!("expected shadow vec");
        };
        let egui::Shape::Mesh(mesh) = parts.first().expect("outer glow mesh") else {
            panic!("expected continuous mesh, not stepped rect strokes");
        };
        let c = r.center();
        // Every vertex on the outermost ring should lie at radius ~0.75 + 10.0 = 10.75 (round, not square!).
        let max_dist = mesh
            .vertices
            .iter()
            .map(|v| (v.pos - c).length())
            .fold(0.0f32, f32::max);
        assert!(
            (max_dist - 10.75).abs() < 0.2,
            "expected round outer glow radius ~10.75, got {max_dist}"
        );
        // No vertex should protrude to square corner distance 10.75 * sqrt(2) ~= 15.2!
        assert!(
            max_dist < 11.2,
            "shadow corners must be circular, not square: {max_dist}"
        );
    }

    #[test]
    fn sibling_movers_never_double_transform_shapes_shifted_into_sibling_rect() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        test_clear_underlay();
        let data_rect = Rect::from_min_size(egui::pos2(40.0, 200.0), egui::vec2(400.0, 140.0));
        let bio_rect = Rect::from_min_size(egui::pos2(40.0, 290.0), egui::vec2(300.0, 40.0));
        let ctrl_rect = Rect::from_min_size(egui::pos2(40.0, 360.0), egui::vec2(120.0, 48.0));

        let mut overlay = DomOverlay {
            version: 116,
            ..DomOverlay::default()
        };
        for (key, dy) in [("sib-data", "-80px"), ("sib-ctrl", "-80px")] {
            overlay.hosts.insert(
                key.into(),
                HostOverride {
                    style: Style {
                        transform: Some(format!("translateY({dy})")),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
        }
        test_overlay(Some(overlay));
        let to_arr = |r: Rect| [r.min.x, r.min.y, r.width(), r.height()];
        let tree = std::sync::Arc::new(HostTree {
            nodes: vec![
                HostNode {
                    key: "sib-hdr".into(),
                    tag: "div".into(),
                    rect: Some([0.0, 0.0, 600.0, 500.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "sib-data".into(),
                    parent: Some("sib-hdr".into()),
                    tag: "div".into(),
                    rect: Some(to_arr(data_rect)),
                    ..HostNode::default()
                },
                HostNode {
                    key: "sib-bio".into(),
                    parent: Some("sib-data".into()),
                    tag: "div".into(),
                    rect: Some(to_arr(bio_rect)),
                    ..HostNode::default()
                },
                HostNode {
                    key: "sib-ctrl".into(),
                    parent: Some("sib-hdr".into()),
                    tag: "div".into(),
                    rect: Some(to_arr(ctrl_rect)),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter()
                .rect_filled(bio_rect, 0.0, Color32::from_rgb(20, 200, 80));
            ui.painter()
                .rect_filled(ctrl_rect, 0.0, Color32::from_rgb(220, 40, 40));
            test_part_painted(ui, "sib-hdr");
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();

        // Both moved up by exactly 80px: bio at y=210..250, ctrl at y=280..328 (no overlap!).
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(60.0, 225.0), Color32::BLACK),
            Color32::from_rgb(20, 200, 80),
            "bio should move once by -80px"
        );
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(60.0, 300.0), Color32::BLACK),
            Color32::from_rgb(220, 40, 40),
            "ctrl should move once by -80px (not twice onto bio!)"
        );
        assert_ne!(
            test_colour_at(&out.shapes, egui::pos2(60.0, 225.0), Color32::BLACK),
            Color32::from_rgb(220, 40, 40),
            "ctrl must not double-shift onto bio"
        );
        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn left_50_percent_cancels_translate_minus_50_percent_x_in_box_transform() {
        use crate::luna::dom::{HostOverride, Style};
        let mut overlay = DomOverlay {
            version: 117,
            ..DomOverlay::default()
        };
        overlay.hosts.insert(
            "centered-bg".into(),
            HostOverride {
                style: Style {
                    left: Some("50%".into()),
                    transform: Some("translateY(14px) translate(-50%)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(overlay));
        let ctx = egui::Context::default();
        let r = Rect::from_min_size(egui::pos2(240.0, 0.0), egui::vec2(1200.0, 480.0));
        let t = box_transform(&ctx, "centered-bg", r).expect("vertical shift remains");
        assert!(
            t.translation.x.abs() < 0.5,
            "x centering cancelled: {:?}",
            t.translation
        );
        assert!(
            (t.translation.y - 14.0).abs() < 0.5,
            "y shift preserved: {:?}",
            t.translation
        );
        test_overlay(None);
    }

    #[test]
    fn offscreen_main_and_shelf_boxes_are_skipped_by_underlay() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        test_clear_underlay();
        let main_rect = [240.0, 56.0, 1000.0, 600.0];
        let shelf_rect = [288.0, 200.0, 900.0, 240.0];
        let off_bottom = [300.0, 720.0, 120.0, 120.0];
        let off_right = [1250.0, 210.0, 180.0, 200.0];

        let mut overlay = DomOverlay {
            version: 118,
            ..DomOverlay::default()
        };
        for key in ["off-bottom-card", "off-right-card"] {
            overlay.hosts.insert(
                key.into(),
                HostOverride {
                    style: Style {
                        background_color: Some("rgb(0, 120, 255)".into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
        }
        test_overlay(Some(overlay));
        let tree = std::sync::Arc::new(HostTree {
            nodes: vec![
                HostNode {
                    key: dom_anchors::keys::MAIN.into(),
                    tag: "main".into(),
                    rect: Some(main_rect),
                    ..HostNode::default()
                },
                HostNode {
                    key: "shelf:0".into(),
                    parent: Some(dom_anchors::keys::MAIN.into()),
                    tag: "div".into(),
                    rect: Some(shelf_rect),
                    ..HostNode::default()
                },
                HostNode {
                    key: "off-bottom-card".into(),
                    parent: Some(dom_anchors::keys::MAIN.into()),
                    tag: "div".into(),
                    rect: Some(off_bottom),
                    ..HostNode::default()
                },
                HostNode {
                    key: "off-right-card".into(),
                    parent: Some("shelf:0".into()),
                    tag: "div".into(),
                    rect: Some(off_right),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();
        assert_ne!(
            test_colour_at(&out.shapes, egui::pos2(350.0, 760.0), Color32::BLACK),
            Color32::from_rgb(0, 120, 255),
            "scrolled-out card below main must not paint over footer"
        );
        assert_ne!(
            test_colour_at(&out.shapes, egui::pos2(1300.0, 280.0), Color32::BLACK),
            Color32::from_rgb(0, 120, 255),
            "off-right shelf card must not paint past shelf viewport"
        );
        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn footer_box_and_has_top_border_leave_footer_border_unclaimed() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        let border_col = Color32::from_rgb(240, 30, 80);
        let mut o = DomOverlay {
            version: 168,
            theme_version: 1,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            dom_anchors::keys::FOOTER.into(),
            HostOverride {
                style: Style {
                    border: Some("2px solid rgb(240, 30, 80)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        assert!(footer_box(egui::vec2(1280.0, 900.0)).is_some());
        assert!(has_top_border(dom_anchors::keys::FOOTER));
        assert!(
            !underlay::border_claimed(dom_anchors::keys::FOOTER),
            "layout reads on #footerPlayer must not claim its border"
        );

        let bar = Rect::from_min_size(egui::pos2(0.0, 812.0), egui::vec2(1280.0, 88.0));
        let tree = Arc::new(HostTree {
            viewport: [1280.0, 900.0],
            nodes: vec![HostNode {
                key: dom_anchors::keys::FOOTER.into(),
                tag: "div".into(),
                rect: Some([0.0, 812.0, 1280.0, 88.0]),
                ..HostNode::default()
            }],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| {
                ui.painter().rect_filled(bar, 0.0, Color32::from_gray(24));
                paint_host_layers(ui, dom_anchors::keys::FOOTER, bar);
                test_underlay_flush(ui.ctx(), tree.clone());
            },
        );
        out.textures_delta.clear();
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(200.0, 813.0), Color32::BLACK),
            border_col,
            "#footerPlayer border must paint via underlay after layout reads"
        );

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn theme_version_change_clears_stale_underlay_claims() {
        test_clear_underlay();
        underlay::claim_border_of(dom_anchors::keys::SIDEBAR_NAV);
        assert!(underlay::border_claimed(dom_anchors::keys::SIDEBAR_NAV));
        underlay::clear_claims();
        assert!(!underlay::border_claimed(dom_anchors::keys::SIDEBAR_NAV));
    }

    #[test]
    fn paint_search_pill_preserves_outer_and_inner_borders() {
        use crate::luna::dom::{HostOverride, Style};
        let outer = Color32::from_rgb(240, 30, 30);
        let inner = Color32::from_rgb(30, 220, 60);
        let mut o = DomOverlay {
            version: 169,
            theme_version: 2,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            dom_anchors::keys::SEARCH.into(),
            HostOverride {
                style: Style {
                    border: Some("3px solid rgb(240, 30, 30)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            dom_anchors::keys::SEARCH_FIELD.into(),
            HostOverride {
                style: Style {
                    border: Some("2px solid rgb(30, 220, 60)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        let pill = Rect::from_min_size(egui::pos2(40.0, 20.0), egui::vec2(260.0, 36.0));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_search_pill(ui, pill, 0.0, Color32::from_gray(20));
        });
        out.textures_delta.clear();

        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(100.0, 21.0), Color32::BLACK),
            outer,
            "outer SEARCH border must not be covered by SEARCH_FIELD fill"
        );
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(100.0, 24.0), Color32::BLACK),
            inner,
            "inner SEARCH_FIELD border must show cleanly inside SEARCH border"
        );

        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn pseudo_after_filter_applies_to_gradient_layers() {
        use crate::luna::dom::{HostOverride, Style};
        let h = HostOverride {
            after: Some(Style {
                filter: Some("brightness(0.5)".into()),
                background_image: Some(
                    "linear-gradient(180deg, transparent 20%, rgb(200, 100, 160) 100%)".into(),
                ),
                ..Style::default()
            }),
            ..HostOverride::default()
        };
        let layers = box_layers(&h, &BTreeMap::new(), [1280.0, 900.0]);
        let angled = layers.iter().find_map(|l| match l {
            BoxLayer::Paint(PageLayer::Angled(g)) => Some(g),
            _ => None,
        });
        let g = angled.expect("linear-gradient layer on ::after");
        assert_eq!(g.stops[0].1.a(), 0, "transparent stop stays transparent");
        let end = g.stops.last().unwrap().1;
        assert!(
            (i16::from(end.r()) - 100).abs() <= 2
                && (i16::from(end.g()) - 50).abs() <= 2
                && (i16::from(end.b()) - 80).abs() <= 2,
            "brightness(0.5) must darken ::after gradient stop: got {end:?}"
        );
    }

    #[test]
    fn titlebar_over_page_composites_translucent_bar_over_central_panel() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                crate::ui::titlebar::keep_room(ui);
                let above = ui.available_rect_before_wrap();
                let row_room =
                    Rect::from_min_max(egui::pos2(above.left(), above.top() - 28.0), above.max);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(row_room));
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(Color32::from_rgb(0, 0, 200)))
                    .show(&mut child, |_| {});
                // Paint the bar over the page (same layering as titlebar::show_over_page).
                let strip = Rect::from_min_size(screen.min, egui::vec2(screen.width(), 28.0));
                let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(strip));
                egui::Panel::top("title-bar-test")
                    .exact_size(28.0)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(255, 144, 186, 230)),
                    )
                    .show(&mut bar, |_| {});
            },
        );
        out.textures_delta.clear();
        let at_top = test_colour_at(&out.shapes, egui::pos2(300.0, 14.0), Color32::BLACK);
        assert!(
            at_top.r() > 210 && at_top.g() > 115 && at_top.b() > 170,
            "translucent pink bar must composite over blue CentralPanel: got {at_top:?}"
        );
    }

    #[test]
    fn now_playing_suppresses_main_underlay_boxes() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        use crate::luna::dom_anchors::keys;
        let main_fill = Color32::from_rgb(200, 30, 40);
        let queue_fill = Color32::from_rgb(30, 200, 40);
        let mut o = DomOverlay {
            version: 201,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            keys::MAIN_CONTENT.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(200, 30, 40)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            keys::QUEUE_WRAPPER.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(30, 200, 40)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let node = |key: &str, parent: Option<&str>, rect: [f32; 4]| HostNode {
            key: key.into(),
            parent: parent.map(str::to_string),
            tag: "div".into(),
            rect: Some(rect),
            ..HostNode::default()
        };
        let tree = Arc::new(HostTree {
            nodes: vec![
                node(keys::SHELL, None, [0.0, 0.0, 800.0, 600.0]),
                node(
                    keys::MAIN_CONTAINER,
                    Some(keys::SHELL),
                    [0.0, 0.0, 800.0, 600.0],
                ),
                node(
                    keys::CONTAINER_ROW,
                    Some(keys::MAIN_CONTAINER),
                    [0.0, 0.0, 800.0, 600.0],
                ),
                node(
                    keys::MAIN,
                    Some(keys::CONTAINER_ROW),
                    [200.0, 0.0, 600.0, 600.0],
                ),
                node(
                    keys::MAIN_CONTENT,
                    Some(keys::MAIN),
                    [200.0, 0.0, 600.0, 600.0],
                ),
                node(
                    keys::QUEUE_WRAPPER,
                    Some(keys::CONTAINER_ROW),
                    [500.0, 0.0, 300.0, 600.0],
                ),
                node(
                    keys::NOW_PLAYING,
                    Some(keys::SHELL),
                    [0.0, 0.0, 800.0, 600.0],
                ),
            ],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        out.textures_delta.clear();
        let has_fill = |c: Color32| {
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == c))
        };
        assert!(
            !has_fill(main_fill),
            "main-content underlay must be skipped while #nowPlaying covers the window"
        );
        assert!(
            has_fill(queue_fill),
            "queue-wrapper above #nowPlaying must still paint its underlay"
        );
        test_overlay(None);
    }

    #[test]
    fn now_playing_cover_claims_container_and_background_from_underlay() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        use crate::luna::dom_anchors::keys;
        let pink = Color32::from_rgb(245, 194, 231);
        let bg_pink = Color32::from_rgb(242, 180, 224);
        let cover_fill = Color32::from_rgb(16, 20, 28);
        let mut o = DomOverlay {
            version: 205,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            keys::NOW_PLAYING.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(245, 194, 231)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            keys::NP_BACKGROUND.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(242, 180, 224)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let tree = Arc::new(HostTree {
            nodes: vec![
                HostNode {
                    key: keys::SHELL.into(),
                    tag: "div".into(),
                    rect: Some([0.0, 0.0, 800.0, 600.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: keys::NOW_PLAYING.into(),
                    parent: Some(keys::SHELL.into()),
                    tag: "div".into(),
                    rect: Some([0.0, 0.0, 800.0, 600.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: keys::NP_BACKGROUND.into(),
                    parent: Some(keys::NOW_PLAYING.into()),
                    tag: "div".into(),
                    rect: Some([0.0, 0.0, 800.0, 600.0]),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::ui::now_playing::backdrop_layers(ui, rect, rect, |ui| {
                ui.painter().rect_filled(rect, 0.0, cover_fill);
            });
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        out.textures_delta.clear();
        let has_fill = |c: Color32| {
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == c))
        };
        assert!(has_fill(cover_fill), "blurred cover backdrop must be drawn");
        assert!(
            !has_fill(pink),
            "underlay must not paint #nowPlaying fill over the blurred cover"
        );
        assert!(
            !has_fill(bg_pink),
            "underlay must not paint #nowPlaying background box over the blurred cover"
        );
        test_overlay(None);
    }

    #[test]
    fn market_icon_only_button_keeps_circular_default_radius_in_underlay() {
        use crate::luna::dom::{HostNode, HostOverride, HostTree, Style};
        use crate::luna::dom_anchors::keys;
        let blue = Color32::from_rgb(137, 180, 250);
        let mut o = DomOverlay {
            version: 202,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            keys::QUEUE_CLOSE.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(137, 180, 250)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let tree = Arc::new(HostTree {
            nodes: vec![
                HostNode {
                    key: keys::QUEUE_PANEL.into(),
                    tag: "aside".into(),
                    rect: Some([0.0, 0.0, 400.0, 400.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: keys::QUEUE_CLOSE.into(),
                    parent: Some(keys::QUEUE_PANEL.into()),
                    tag: "button".into(),
                    attrs: vec![(
                        "class".into(),
                        "_marketButton_1d16h_1 _tertiary_1d16h_8 _small_1d16h_3 _iconOnly_1d16h_1"
                            .into(),
                    )],
                    rect: Some([340.0, 20.0, 32.0, 32.0]),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            with(|s| s.underlay.now = Some(Arc::clone(&tree)));
            underlay::flush(ui.ctx());
        });
        out.textures_delta.clear();
        let corner = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == blue => Some(r.corner_radius),
            _ => None,
        });
        assert_eq!(
            corner,
            Some(egui::CornerRadius::same(16)),
            "32x32 _iconOnly_ Market button must keep circular 16px corner radius"
        );
        test_overlay(None);
    }

    #[test]
    fn cloud_pill_keeps_light_ink_when_theme_only_paints_light_backdrop() {
        let mut o = DomOverlay {
            version: 203,
            page: crate::luna::dom::Style {
                background_image: Some("linear-gradient(#ffb8e6, #ffe0f4)".into()),
                ..Default::default()
            },
            ..DomOverlay::default()
        };
        o.vars
            .insert("--market-core-text-10-color".into(), "black".into());
        o.vars
            .insert("--wave-color-text-main".into(), "black".into());
        test_overlay(Some(o));
        let mut palette = Palette::light();
        palette.themed = true;
        let style = cloud_pill(
            Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(80.0, 32.0)),
            &palette,
        )
        .expect("themed pill style");
        assert_eq!(
            style.color, None,
            "without --wave-color-solid-contrast-fill / body color / #main style / pill color, Explore pills keep TIDAL's light ink"
        );
        test_overlay(None);
    }

    #[test]
    fn differential_carry_preserves_unchanged_looks_on_host_scroll() {
        use crate::luna::dom::{HostOverride, Style};
        let make_host = |bg: &str| HostOverride {
            style: Style {
                background_color: Some(bg.into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let mut o1 = DomOverlay {
            version: 10,
            theme_version: 2,
            root_theme_version: 1,
            ..DomOverlay::default()
        };
        o1.hosts
            .insert("stable-box".into(), make_host("rgb(10, 20, 30)"));
        o1.hosts
            .insert("row:pl0:0".into(), make_host("rgb(40, 50, 60)"));
        test_overlay(Some(o1));
        let _ = themed_palette(Palette::dark());
        let stable_before = anchor_look("stable-box").expect("stable look");
        let row0_before = anchor_look("row:pl0:0").expect("row 0 look");
        assert!(row0_before.paints_box());

        let mut o2 = DomOverlay {
            version: 11,
            theme_version: 3,
            root_theme_version: 1,
            ..DomOverlay::default()
        };
        o2.hosts
            .insert("stable-box".into(), make_host("rgb(10, 20, 30)"));
        o2.hosts
            .insert("row:pl0:1".into(), make_host("rgb(70, 80, 90)"));
        with(|s| {
            carry_looks(s, &o2);
            s.overlay = Arc::new(o2);
            assert!(
                s.theme.as_ref().is_some_and(|(v, _, _)| *v == 11),
                "s.theme must carry when palette keys are unchanged"
            );
            let boxes = s.theme_boxes.as_ref().expect("theme_boxes carried");
            assert_eq!(boxes.0, 11);
            assert!(
                boxes.2.looks.contains_key("stable-box"),
                "unchanged host look must remain cached"
            );
            assert!(
                !boxes.2.looks.contains_key("row:pl0:0"),
                "evicted row host look must be removed"
            );
        });
        let stable_after = anchor_look("stable-box").expect("stable look after");
        assert!(
            Arc::ptr_eq(&stable_before, &stable_after),
            "unchanged host look Arc must be reused without re-parsing"
        );
        test_overlay(None);
    }

    #[test]
    fn carry_looks_preserves_caches_when_palette_key_changes_non_palette_style() {
        use crate::luna::dom::{HostOverride, Style};
        let mut o1 = DomOverlay {
            version: 20,
            theme_version: 2,
            root_theme_version: 1,
            ..DomOverlay::default()
        };
        o1.hosts.insert(
            "stable-box".into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(10, 20, 30)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o1.hosts.insert(
            dom_anchors::keys::MAIN.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(12, 14, 18)".into()),
                    opacity: Some("1".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o1));
        let _ = themed_palette(Palette::dark());
        let stable_before = anchor_look("stable-box").expect("stable look");
        with(|s| {
            s.outlines = Some((20, s.frame.viewport, Vec::new()));
            s.labels = Some((20, s.frame.viewport, Vec::new()));
        });

        let mut o2 = DomOverlay {
            version: 21,
            theme_version: 3,
            root_theme_version: 1,
            ..DomOverlay::default()
        };
        o2.hosts.insert(
            "stable-box".into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(10, 20, 30)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        // Only a non-palette property on `#main` changed (`opacity`); the
        // resolved `Palette` is identical, so caches must carry instead of wiping.
        o2.hosts.insert(
            dom_anchors::keys::MAIN.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(12, 14, 18)".into()),
                    opacity: Some("0.98".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        with(|s| {
            carry_looks(s, &o2);
            s.overlay = Arc::new(o2);
            assert!(
                s.theme.as_ref().is_some_and(|(v, _, _)| *v == 21),
                "s.theme must carry when resolved palette did not change"
            );
            assert!(
                s.outlines.as_ref().is_some_and(|(v, _, _)| *v == 21),
                "s.outlines must carry when no changed host has an outline"
            );
            assert!(
                s.labels.as_ref().is_some_and(|(v, _, _)| *v == 21),
                "s.labels must carry when no changed host has pseudo-element content"
            );
        });
        let stable_after = anchor_look("stable-box").expect("stable look after");
        assert!(
            Arc::ptr_eq(&stable_before, &stable_after),
            "unchanged host look Arc must survive non-palette changes on #main"
        );
        test_overlay(None);
    }

    #[test]
    fn scroll_only_frames_throttle_dom_sync_and_hover_events() {
        test_overlay(Some(DomOverlay {
            version: 1,
            hover: true,
            ..DomOverlay::default()
        }));
        TEST_EVENTS.with(|e| e.borrow_mut().clear());
        let ctx = egui::Context::default();
        let pointer = egui::pos2(200.0, 220.0);
        let mut time = 0.0;
        let mut step = |scroll_top: f32, first_row: usize| {
            time += 0.008;
            let builds_before = TREE_BUILDS.with(Cell::get);
            let sent_before = with(|s| s.sent_at);
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    time: Some(time),
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |ui| {
                    note(|f| {
                        f.viewport = [800.0, 600.0];
                        f.path = "/playlist/pl0".into();
                        f.main_scroll = Some([scroll_top, 4000.0]);
                        f.lists.push(dom_anchors::TrackList {
                            id: "playlist:pl0".into(),
                            rows: (first_row..first_row + 5)
                                .map(|i| dom_anchors::TrackRow {
                                    index: i,
                                    track_id: format!("t{i}"),
                                    title: format!("Track {i}"),
                                    rect: Some([
                                        100.0,
                                        100.0 + ((i - first_row) as f32) * 56.0,
                                        600.0,
                                        56.0,
                                    ]),
                                    ..Default::default()
                                })
                                .collect(),
                            ..Default::default()
                        });
                    });
                    end_frame(ui.ctx());
                },
            )
            .textures_delta
            .clear();
            let built = TREE_BUILDS.with(Cell::get) > builds_before;
            let synced = with(|s| s.sent_at) != sent_before;
            (built, synced)
        };
        // First scroll frame builds and syncs immediately; a second pass at the
        // same scroll position settles initial hover on the rendered tree.
        assert_eq!(step(0.0, 0), (true, true));
        let _ = step(0.0, 0);
        let hover_baseline =
            TEST_EVENTS.with(|e| e.borrow().iter().filter(|ev| ev.kind == "hover").count());
        // Rapid scroll frames within 33 ms with no theme/plugin overlays skip
        // both tree building and `sync_dom` while scheduling a follow-up pass.
        assert_eq!(step(24.0, 1), (false, false));
        assert_eq!(step(48.0, 2), (false, false));
        assert_eq!(step(72.0, 3), (false, false));
        // Passive hover updates under a stationary cursor during scroll stay throttled.
        let hover_after_scroll =
            TEST_EVENTS.with(|e| e.borrow().iter().filter(|ev| ev.kind == "hover").count());
        assert_eq!(
            hover_after_scroll, hover_baseline,
            "rapid scroll frames must not flood hover events"
        );
        // After the throttle window elapses, the settled scroll frame syncs.
        std::thread::sleep(SCROLL_SYNC_THROTTLE + Duration::from_millis(5));
        assert_eq!(step(96.0, 4), (true, true));
        test_overlay(None);
    }

    #[test]
    fn row_text_cache_invalidates_when_window_background_changes() {
        let mut o = DomOverlay {
            version: 77,
            ..DomOverlay::default()
        };
        o.vars.insert(
            "--wave-color-solid-contrast-fill".into(),
            "rgb(12, 10, 20)".into(),
        );
        o.hosts.insert(
            "row:main:0".into(),
            HostOverride {
                style: Style {
                    color: Some("var(--wave-color-solid-contrast-fill)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let dark_window = Color32::BLACK;
        let light_window = Color32::from_rgb(0xFF, 0xE8, 0xF0);
        // Frame 1 during a theme transition: new overlay arrives while the old
        // dark window palette is still active -> dark title is lifted to light
        // for contrast against `#000`.
        let first = row_text("main", 0, dark_window).expect("row text on dark");
        assert!(
            readable_text(first.title.unwrap(), Color32::TRANSPARENT, dark_window).is_some(),
            "expected readable title on dark window, got {:?}",
            first.title
        );
        // Frame 2: palette switches to light pink on the SAME overlay version.
        // Cache must NOT return the stale light title from Frame 1.
        let second = row_text("main", 0, light_window).expect("row text on light");
        assert_eq!(
            second.title,
            Some(Color32::from_rgb(12, 10, 20)),
            "stale row_text from dark window leaked into light window"
        );
        test_overlay(None);
    }

    #[test]
    fn queue_row_colors_reads_themed_title_and_artist_colors() {
        let mut o = DomOverlay {
            version: 78,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "queue-row:0:title-link".into(),
            HostOverride {
                style: Style {
                    color: Some("rgb(20, 30, 40)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "queue-row:0:artist:0".into(),
            HostOverride {
                style: Style {
                    color: Some("rgb(90, 40, 120)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let (title, artist) = queue_row_colors("queue-row:0", false);
        assert_eq!(title, Some(Color32::from_rgb(20, 30, 40)));
        assert_eq!(artist, Some(Color32::from_rgb(90, 40, 120)));
        test_overlay(None);
    }

    #[test]
    fn modal_and_search_popover_anchors_and_card_surface_theming() {
        let mut frame = dom_anchors::Frame::default();
        frame.shell.search = Some([100.0, 8.0, 300.0, 36.0]);
        frame.shell.search_popover = Some([100.0, 52.0, 300.0, 240.0]);
        frame.modal = Some(dom_anchors::ConfirmModal {
            rect: Some([200.0, 100.0, 620.0, 420.0]),
            is_dialog: true,
            ..dom_anchors::ConfirmModal::default()
        });
        let tree = dom_anchors::build(&frame);
        let popover = tree
            .nodes
            .iter()
            .find(|n| n.key == dom_anchors::keys::SEARCH_POPOVER)
            .expect("search popover anchor emitted");
        assert!(
            popover
                .attrs
                .iter()
                .any(|(k, v)| k == "data-test" && v == "query-suggestions"),
            "search popover must carry data-test=query-suggestions"
        );
        let modal = tree
            .nodes
            .iter()
            .find(|n| n.key == dom_anchors::keys::MODAL)
            .expect("modal anchor emitted");
        assert!(
            modal
                .attrs
                .iter()
                .any(|(k, v)| k == "class" && v.contains("ReactModal__Content")),
            "modal anchor must expose ReactModal__Content class"
        );
        assert!(
            !modal
                .attrs
                .iter()
                .any(|(k, v)| k == "data-test" && v == "confirm-modal"),
            "general dialog must not masquerade as duplicate confirm-modal"
        );

        let mut o = DomOverlay {
            version: 79,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            dom_anchors::keys::MODAL.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgba(255, 255, 255, 0.8)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let eff = card_surface_fill(
            dom_anchors::keys::MODAL,
            Color32::from_rgb(24, 24, 28),
            Color32::BLACK,
        );
        assert!(
            eff.r() > 180 && eff.g() > 180 && eff.b() > 180,
            "translucent light modal fill must composite bright for contrast check: {eff:?}"
        );
        test_overlay(None);
    }

    #[test]
    fn queue_column_fill_returns_none_without_theme_in_light_mode() {
        let mut o = DomOverlay {
            version: 80,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            dom_anchors::keys::MAIN_CONTAINER.into(),
            HostOverride::default(),
        );
        test_overlay(Some(o));
        with(|s| {
            s.frame.light = true;
        });
        let light_page = Color32::from_rgb(244, 244, 245);
        assert_eq!(
            queue_column_fill(light_page),
            None,
            "queue_column_fill must return None in unthemed Light mode instead of painting black"
        );
        test_overlay(None);
    }

    #[test]
    fn parse_row_host_key_handles_numeric_list_ids_and_indexed_subcells() {
        assert_eq!(
            parse_row_host_key("row:album:251380836:0"),
            Some(("album:251380836", 0))
        );
        assert_eq!(
            parse_row_host_key("row:album:251380836:0:title"),
            Some(("album:251380836", 0))
        );
        assert_eq!(
            parse_row_host_key("row:album:251380836:4:artist:2"),
            Some(("album:251380836", 4))
        );
        assert_eq!(
            parse_row_host_key("row:album:251380836:7:title-artist:1"),
            Some(("album:251380836", 7))
        );
        assert_eq!(
            parse_row_host_key("row:artist:999:3:artist:0"),
            Some(("artist:999", 3))
        );
        assert_eq!(parse_row_host_key("row:tracks:5"), Some(("tracks", 5)));
        assert_eq!(
            parse_row_host_key("row:collection:tracks:42:image-img"),
            Some(("collection:tracks", 42))
        );
        assert_eq!(parse_row_host_key("row:0"), None);
        assert_eq!(parse_row_host_key("row::0"), None);
    }

    #[test]
    fn diff_cache_evicts_album_rows_per_row_covers_and_cover_hover_keys() {
        let mut o1 = DomOverlay {
            version: 1,
            theme_version: 1,
            root_theme_version: 1,
            ..DomOverlay::default()
        };
        o1.hosts.insert(
            "row:album:251380836:0:image".into(),
            HostOverride {
                style: Style {
                    border_radius: Some("4px".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o1.hosts.insert(
            "row:album:251380836:1:image".into(),
            HostOverride {
                style: Style {
                    border_radius: Some("10px".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o1.clone()));
        let r = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(40.0, 40.0));
        // Distinct per-row thumbnail caching: row 0 and row 1 keep independent styles.
        let s0 = row_image("album:251380836", 0, r).expect("row 0 cover");
        let s1 = row_image("album:251380836", 1, r).expect("row 1 cover");
        assert_eq!(s0.radius, Some(4.0));
        assert_eq!(s1.radius, Some(10.0));

        // Mutate row 0 only (e.g. :hover), then run differential carry_looks.
        let mut o2 = o1.clone();
        o2.version = 2;
        o2.theme_version = 2;
        o2.hosts.insert(
            "row:album:251380836:0:image".into(),
            HostOverride {
                style: Style {
                    border_radius: Some("14px".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        with(|s| {
            carry_looks(s, &o2);
            s.overlay = Arc::new(o2.clone());
        });
        // Row 0 was evicted and re-reads 14px, while row 1 remained cached at 10px.
        let s0_after = row_image("album:251380836", 0, r).expect("row 0 updated");
        let s1_after = row_image("album:251380836", 1, r).expect("row 1 intact");
        assert_eq!(s0_after.radius, Some(14.0));
        assert_eq!(s1_after.radius, Some(10.0));

        // Verify covers_dirty evicts boxes.covers for every cover anchor prefix.
        for (i, cover_key) in [
            "card-cover:0",
            "hero-cover",
            "profile-pic",
            "cover",
            "cover-img",
            "now-playing-artwork",
            "page-small-header-cover",
        ]
        .into_iter()
        .enumerate()
        {
            theme_boxes(|b| {
                b.covers.insert(1234, Some(CoverStyle::plain()));
            });
            let mut next = with(|s| (*s.overlay).clone());
            next.version += 1;
            next.theme_version += 1;
            next.hosts.insert(
                cover_key.into(),
                HostOverride {
                    style: Style {
                        opacity: Some(format!("0.{}", (i % 8) + 1)),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
            with(|s| {
                carry_looks(s, &next);
                s.overlay = Arc::new(next);
            });
            let still_cached = theme_boxes(|b| b.covers.contains_key(&1234));
            assert!(
                !still_cached,
                "changing host key {cover_key} must evict boxes.covers"
            );
        }
        test_overlay(None);
    }

    #[test]
    fn menu_item_paints_append_slots_on_both_a_and_label() {
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        o.injected.push(crate::luna::dom::Injected {
            anchor: "contextmenu:0:a".into(),
            position: Position::Append,
            nodes: vec![crate::luna::dom::VNode {
                id: 1,
                tag: "span".into(),
                text: Some("A_MARK".into()),
                ..Default::default()
            }],
        });
        o.injected.push(crate::luna::dom::Injected {
            anchor: "contextmenu:0:label".into(),
            position: Position::Append,
            nodes: vec![crate::luna::dom::VNode {
                id: 2,
                tag: "span".into(),
                text: Some("L_MARK".into()),
                ..Default::default()
            }],
        });
        test_overlay(Some(o));
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        // Run two passes (resetting frame.context_menu each pass) so slot
        // measurement settles on pass 1 and paints on pass 2.
        for _ in 0..2 {
            with(|s| s.frame.context_menu = None);
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(240.0, 28.0), egui::Sense::click());
                menu_item(ui, "My Playlist", true, &resp);
                let _ = rect;
            });
            out.textures_delta.clear();
            texts.clear();
            fn collect_text(shape: &egui::Shape, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| collect_text(s, out)),
                    _ => {}
                }
            }
            for s in &out.shapes {
                collect_text(&s.shape, &mut texts);
            }
        }
        test_overlay(None);
        assert!(
            texts.iter().any(|t| t.contains("A_MARK")),
            "expected :a append slot to paint: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("L_MARK")),
            "expected :label append slot to paint: {texts:?}"
        );
    }

    #[test]
    fn dialog_modal_does_not_mark_confirm_modal_open_at_end_frame() {
        let o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        test_overlay(Some(o));
        let ctx = egui::Context::default();
        let mut out1 = ctx.run_ui(Default::default(), |ui| {
            dialog_modal(Rect::from_min_size(
                egui::pos2(10.0, 10.0),
                egui::vec2(300.0, 200.0),
            ));
            end_frame(ui.ctx());
        });
        out1.textures_delta.clear();
        assert!(
            !with(|s| s.modal_open),
            "general dialog must leave modal_open=false so a follow-up confirm_modal emits modal/SHOW_CONFIRM"
        );
        let mut out2 = ctx.run_ui(Default::default(), |ui| {
            confirm_modal(
                Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(300.0, 200.0)),
                "Duplicate",
                "Already in playlist",
                serde_json::json!({}),
                &[],
            );
            end_frame(ui.ctx());
        });
        out2.textures_delta.clear();
        assert!(
            with(|s| s.modal_open),
            "confirm modal must set modal_open=true"
        );
        test_overlay(None);
    }

    #[test]
    fn box_layers_corners_cover_radial_conic_and_backdrop_and_filter_window() {
        let _guard = crate::ui::backdrop::force(true);
        let vars = BTreeMap::new();
        let vp = [1400.0, 900.0];

        let radial_host = HostOverride {
            style: Style {
                border_radius: Some("12px".into()),
                background_image: Some("radial-gradient(circle, #ff0000, #0000ff)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let layers = box_layers(&radial_host, &vars, vp);
        assert!(
            layers.iter().any(|l| matches!(l, BoxLayer::Corners(_))),
            "radial-gradient box with border-radius must emit BoxLayer::Corners: {layers:?}"
        );

        let conic_host = HostOverride {
            style: Style {
                border_radius: Some("12px".into()),
                background_image: Some("conic-gradient(from 0deg, #ff0000, #0000ff)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let layers = box_layers(&conic_host, &vars, vp);
        assert!(
            layers
                .iter()
                .any(|l| matches!(l, BoxLayer::Paint(PageLayer::Conic(_)))),
            "conic-gradient must parse as PageLayer::Conic: {layers:?}"
        );
        assert!(
            layers.iter().any(|l| matches!(l, BoxLayer::Corners(_))),
            "conic-gradient box with border-radius must emit BoxLayer::Corners: {layers:?}"
        );

        let backdrop_host = HostOverride {
            style: Style {
                border_radius: Some("16px".into()),
                backdrop_filter: Some("blur(10px)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let layers = box_layers(&backdrop_host, &vars, vp);
        assert!(
            layers.iter().any(|l| matches!(l, BoxLayer::Backdrop(_)))
                && layers.iter().any(|l| matches!(l, BoxLayer::Corners(_))),
            "backdrop box with border-radius must emit BoxLayer::Corners: {layers:?}"
        );

        // `filter_box_layer` must modulate `BoxLayer::Window` gradient stops.
        let mut win = BoxLayer::Window {
            layer: PageLayer::Linear {
                stops: vec![Color32::from_rgb(200, 100, 50), Color32::WHITE],
                horizontal: true,
            },
            scale: 4.0,
            start: 0.0,
        };
        filter_box_layer(&mut win, None, 0.5);
        let BoxLayer::Window {
            layer: PageLayer::Linear { stops, .. },
            ..
        } = win
        else {
            panic!("expected BoxLayer::Window");
        };
        assert!(
            stops[0].a() <= 130 && stops[1].a() <= 130,
            "BoxLayer::Window must honor opacity filter: {stops:?}"
        );
    }

    #[test]
    fn page_layer_parses_conic_and_url_preserves_sizing_position_repeat_and_legacy_serde() {
        let conic = page_layer("conic-gradient(from 45deg, #ff0000, #0000ff)");
        assert!(
            matches!(conic, Some(PageLayer::Conic(ref c)) if (c.from_deg - 45.0).abs() < 1e-3),
            "conic-gradient must parse via parse_conic, not Linear: {conic:?}"
        );

        let o = DomOverlay {
            page: Style {
                background_image: Some("url(https://example.com/bg.jpg)".into()),
                background_size: Some("cover".into()),
                background_position: Some("center".into()),
                background_repeat: Some("no-repeat".into()),
                ..Style::default()
            },
            ..DomOverlay::default()
        };
        let (_, layers) = page_layers(&o, &BTreeMap::new());
        assert_eq!(
            layers,
            vec![PageLayer::Url(PageUrl {
                url: "https://example.com/bg.jpg".into(),
                size: Some("cover".into()),
                position: Some("center".into()),
                repeat: Some("no-repeat".into()),
            })]
        );

        // Legacy saved theme preview JSON `{"Url":"https://..."}` still deserializes cleanly.
        let legacy: PageLayer = serde_json::from_str(r#"{"Url":"https://example.com/legacy.png"}"#)
            .expect("legacy PageLayer::Url must deserialize");
        assert_eq!(
            legacy,
            PageLayer::Url(PageUrl {
                url: "https://example.com/legacy.png".into(),
                size: None,
                position: None,
                repeat: None,
            })
        );
    }

    #[test]
    fn clip_mesh_rounded_preserves_texture_id_and_interpolates_uvs() {
        let tex_id = egui::TextureId::Managed(42);
        let r = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let mut mesh = egui::Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(
            r,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let clipped = clip_mesh_rounded(&mesh, r, egui::CornerRadius::same(20));
        assert_eq!(clipped.texture_id, tex_id);
        assert!(
            clipped.vertices.len() > 4,
            "rounded clip should produce corner arcs"
        );
        let mut opaque_count = 0usize;
        let mut fringe_count = 0usize;
        for v in &clipped.vertices {
            if v.color.a() > 0 {
                opaque_count += 1;
                assert!(
                    (v.uv.x - v.pos.x / 100.0).abs() < 1e-3
                        && (v.uv.y - v.pos.y / 100.0).abs() < 1e-3,
                    "clipped interior vertex UV must match interpolated position: {v:?}"
                );
            } else {
                fringe_count += 1;
                assert!(
                    (0.0..=1.0).contains(&v.uv.x) && (0.0..=1.0).contains(&v.uv.y),
                    "AA fringe vertex must keep clamped inner UV: {v:?}"
                );
                assert!(
                    r.expand(0.6).contains(v.pos),
                    "AA fringe vertex must lie within 0.6 px of the box: {v:?}"
                );
            }
        }
        assert!(opaque_count > 0 && fringe_count > 0);
    }

    #[test]
    fn linear_mask_modulates_mesh_alpha_and_preserves_texture_id() {
        let tex_id = egui::TextureId::Managed(7);
        let r = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 40.0));
        let mask = parse_linear_mask(
            "linear-gradient(to right, black 0%, black 50%, transparent 100%)",
            r,
        )
        .expect("linear mask");
        assert!((mask.alpha_at(egui::pos2(10.0, 20.0)) - 1.0).abs() < 1e-3);
        assert!((mask.alpha_at(egui::pos2(75.0, 20.0)) - 0.5).abs() < 0.05);
        assert!(mask.alpha_at(egui::pos2(100.0, 20.0)) < 0.01);

        let mut mesh = egui::Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(
            r,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let masked = mask_mesh_linear(&mesh, &mask);
        assert_eq!(masked.texture_id, tex_id);
        assert!(
            masked.vertices.len() > 4,
            "stop plane at 50% should slice the quad"
        );
        let right_max_alpha = masked
            .vertices
            .iter()
            .filter(|v| v.pos.x > 99.0)
            .map(|v| v.color.a())
            .max()
            .unwrap_or(255);
        assert!(
            right_max_alpha <= 2,
            "right edge should fade to transparent: {right_max_alpha}"
        );
    }

    #[test]
    fn web_font_cache_evicts_lru_by_entry_count_and_byte_budget() {
        let mut cache = WebFontCache::new(100, 3);
        cache.insert("https://a".into(), Some(vec![1; 40]));
        cache.insert("https://b".into(), Some(vec![2; 40]));
        // Touch `a` so `b` becomes least-recently-used.
        assert_eq!(cache.get("https://a"), Some(Some(vec![1; 40])));
        // Inserting `c` (40 bytes) exceeds 100 bytes -> evicts `b`, keeps `a`.
        cache.insert("https://c".into(), Some(vec![3; 40]));
        assert_eq!(cache.get("https://b"), None);
        assert!(cache.get("https://a").is_some());
        assert!(cache.get("https://c").is_some());
        assert_eq!(cache.total_bytes, 80);

        // Exceeding entry cap (3) evicts LRU even when under byte budget.
        cache.insert("https://d".into(), Some(vec![4; 5]));
        cache.insert("https://e".into(), Some(vec![5; 5]));
        assert!(cache.entries.len() <= 3);
        assert!(cache.total_bytes <= 100);
    }

    #[test]
    fn rounded_outline_adapts_step_count_to_radius() {
        let r = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0));
        let small = rounded_outline(r, egui::CornerRadius::same(4));
        let large = rounded_outline(r, egui::CornerRadius::same(40));
        // 4 corners x >= 12 segments each for small; 4 corners x 30 segments each for large.
        assert!(
            small.len() >= 48,
            "small radius should have >= 12 segs/corner: {}",
            small.len()
        );
        assert!(
            large.len() > small.len() + 40,
            "large radius should adaptively increase steps: {} vs {}",
            large.len(),
            small.len()
        );
    }

    #[test]
    fn paint_page_image_paints_page_before_main_container() {
        let mut o = DomOverlay {
            version: 77,
            ..DomOverlay::default()
        };
        o.page.background_color = Some("rgb(10, 20, 30)".into());
        o.page.background_image = Some("linear-gradient(rgb(10, 20, 30), rgb(10, 20, 30))".into());
        let mut container = HostOverride::default();
        container.style.background_color = Some("rgb(200, 50, 60)".into());
        o.hosts
            .insert(dom_anchors::keys::MAIN_CONTAINER.to_string(), container);
        test_overlay(Some(o));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 300.0),
                )),
                ..Default::default()
            },
            |ui| paint_page(ui),
        );
        out.textures_delta.clear();
        test_overlay(None);
        let fills: Vec<Color32> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) => Some(r.fill),
                _ => None,
            })
            .collect();
        let page_idx = fills
            .iter()
            .position(|&c| c == Color32::from_rgb(10, 20, 30))
            .expect("page fill painted");
        let container_idx = fills
            .iter()
            .position(|&c| c == Color32::from_rgb(200, 50, 60))
            .expect("main container fill painted");
        assert!(
            page_idx < container_idx,
            "o.page must paint before MAIN_CONTAINER: {fills:?}"
        );
    }

    #[test]
    fn repeating_radial_gradient_length_and_double_position_stops_parse_and_mesh() {
        let css =
            "repeating-radial-gradient(circle at 50% 50%, #ff0000 0px 10px, #0000ff 10px 20px)";
        let Some(PageLayer::Radial {
            stops,
            repeating,
            lengths,
            center,
            at,
            ellipse,
            size,
            extent,
        }) = page_layer(css)
        else {
            panic!("expected repeating radial layer");
        };
        assert!(repeating);
        assert_eq!(stops.len(), 4, "double-position stops expand to 4 stops");
        assert!(lengths.is_some(), "px stops preserve length specs");
        let r = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0));
        let middle = egui::pos2(r.width() * center[0], r.height() * center[1]);
        let radii = radial_extent(r, middle, ellipse, size, extent);
        let mesh = radial_mesh_full(
            r,
            middle,
            radii,
            &stops,
            &at,
            repeating,
            lengths.as_deref(),
            Some(egui::CornerRadius::same(16)),
        )
        .expect("repeating radial mesh");
        assert!(
            mesh.vertices.len() > 256,
            "multiple repeated rings generated"
        );
        assert!(
            mesh.vertices
                .iter()
                .any(|v| v.color == Color32::from_rgb(255, 0, 0))
        );
        assert!(
            mesh.vertices
                .iter()
                .any(|v| v.color == Color32::from_rgb(0, 0, 255))
        );
    }

    #[test]
    fn image_layers_resolves_vars_and_splits_cyclic_size_position_repeat() {
        let mut vars = BTreeMap::new();
        vars.insert("--sz".into(), "40px 40px, 80px 80px".into());
        vars.insert("--pos".into(), "right 10px bottom 20px".into());
        vars.insert("--rep".into(), "repeat-x !important".into());
        let style = Style {
            background_image: Some(
                "linear-gradient(red, blue), radial-gradient(circle, white, black), linear-gradient(green, yellow)".into(),
            ),
            background_size: Some("var(--sz)".into()),
            background_position: Some("var(--pos)".into()),
            background_repeat: Some("var(--rep)".into()),
            ..Style::default()
        };
        let mut layers = Vec::new();
        image_layers(&style, &vars, [1280.0, 800.0], &mut layers);
        assert_eq!(layers.len(), 3);
        let mut tiled_sizes = Vec::new();
        for layer in &layers {
            if let BoxLayer::Tiled(t) = layer {
                tiled_sizes.push((t.size[0], t.repeat, t.pos_raw.clone()));
            }
        }
        // Bottom-first order: layer 2 (40px), layer 1 (80px), layer 0 (40px).
        assert_eq!(
            tiled_sizes.len(),
            3,
            "all three layers should tile with resolved vars"
        );
        assert_eq!(tiled_sizes[0].0, TileLen::Px(40.0));
        assert_eq!(tiled_sizes[1].0, TileLen::Px(80.0));
        assert_eq!(tiled_sizes[2].0, TileLen::Px(40.0));
        assert_eq!(tiled_sizes[0].1, [true, false]);
        assert_eq!(tiled_sizes[0].2.as_deref(), Some("right 10px bottom 20px"));
    }

    #[test]
    fn wave_tokens_preserves_contrast_fill_when_root_omits_it() {
        let mut themed_p = crate::theme::Palette::dark();
        themed_p.themed = true;
        themed_p.text = Color32::from_rgb(220, 120, 180);
        let vars = wave_tokens(&themed_p);
        assert_eq!(
            vars.get("--wave-color-solid-contrast-fill")
                .map(String::as_str),
            Some("#ffffff"),
            "themed palette without :root override must not replace contrast fill with themed p.text"
        );
    }

    #[test]
    fn carry_looks_with_diff_invalidates_page_nav_panel_and_cover_caches() {
        let mut old = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        old.hosts
            .insert(dom_anchors::keys::SIDEBAR.into(), HostOverride::default());
        old.hosts
            .insert(dom_anchors::keys::FOOTER.into(), HostOverride::default());
        old.hosts.insert(
            dom_anchors::keys::NOW_PLAYING_TOGGLE.into(),
            HostOverride::default(),
        );
        let mut new = old.clone();
        new.version = 2;
        new.hosts
            .get_mut(dom_anchors::keys::SIDEBAR)
            .unwrap()
            .style
            .backdrop_filter = Some("blur(12px)".into());
        new.hosts
            .get_mut(dom_anchors::keys::FOOTER)
            .unwrap()
            .style
            .color = Some("rgb(10, 20, 30)".into());
        new.hosts
            .get_mut(dom_anchors::keys::NOW_PLAYING_TOGGLE)
            .unwrap()
            .style
            .border_radius = Some("8px".into());

        let mut boxes = ThemeBoxes {
            panel_text: [
                Some((Color32::WHITE, Color32::GRAY, Color32::DARK_GRAY)),
                Some((Color32::WHITE, Color32::GRAY, Color32::DARK_GRAY)),
            ],
            ..ThemeBoxes::default()
        };
        boxes.covers.insert(0, Some(CoverStyle::plain()));
        let mut s = State {
            page_layers: Some((1, Arc::new((None, Vec::new())))),
            nav_blur: Some((1, true, None)),
            theme_boxes: Some((1, [1280.0, 800.0], boxes)),
            ..State::default()
        };

        carry_looks_with_diff(&mut s, &old, &new, None);
        assert_eq!(s.page_layers.as_ref().map(|(v, _)| *v), Some(2));
        assert_eq!(
            s.nav_blur.as_ref().map(|(v, _, _)| *v),
            Some(1),
            "SIDEBAR change must invalidate nav_blur"
        );
        let boxes = &s.theme_boxes.as_ref().unwrap().2;
        assert_eq!(
            boxes.panel_text,
            [None, None],
            "FOOTER change must invalidate panel_text"
        );
        assert!(
            boxes.covers.is_empty(),
            "NOW_PLAYING_TOGGLE change must invalidate covers cache"
        );

        // Changing MAIN_CONTAINER must invalidate page_layers.
        let mut new2 = new.clone();
        new2.version = 3;
        let mut mc = HostOverride::default();
        mc.style.background_image = Some("linear-gradient(red, blue)".into());
        new2.hosts
            .insert(dom_anchors::keys::MAIN_CONTAINER.into(), mc);
        s.theme = Some((
            2,
            crate::theme::Palette::dark(),
            themed(&crate::theme::Palette::dark(), &new2),
        ));
        carry_looks_with_diff(&mut s, &new, &new2, None);
        assert_eq!(
            s.page_layers.as_ref().map(|(v, _)| *v),
            Some(2),
            "MAIN_CONTAINER change must invalidate page_layers"
        );
    }

    #[test]
    fn web_font_respects_offline_guard_without_caching_refusal() {
        crate::http::set_offline_mode(true);
        let result = web_font("https://example.invalid/offline-test-font.woff2");
        crate::http::set_offline_mode(false);
        assert!(result.is_none());
    }

    #[test]
    fn paint_dots_rounded_batches_tiled_starfield_into_single_mesh() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                paint_dots_rounded(
                    ui.painter(),
                    rect,
                    [0.5, 0.5],
                    1.5,
                    Color32::WHITE,
                    Some([64.0, 64.0]),
                    None,
                );
            },
        );
        out.textures_delta.clear();
        let meshes = out
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, egui::Shape::Mesh(_)))
            .count();
        let circles = out
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, egui::Shape::Circle(_)))
            .count();
        assert_eq!(meshes, 1, "tiled dots must batch into a single Mesh");
        assert_eq!(circles, 0, "tiled dots must not emit individual circles");
        let got = test_colour_at(&out.shapes, egui::pos2(32.0, 32.0), Color32::BLACK);
        assert_eq!(got, Color32::WHITE, "dot center must be painted");
    }

    #[test]
    fn moving_template_matches_full_box_layers_with_mixed_static_and_animated_layers() {
        let vars = BTreeMap::from([
            ("--bg1".to_string(), "#112233".to_string()),
            ("--bg2".to_string(), "#445566".to_string()),
            ("--star".to_string(), "rgba(255, 255, 255, 0.2)".to_string()),
        ]);
        let host = HostOverride {
            style: Style {
                background_image: Some(
                    "radial-gradient(2px 2px at 20px 30px, var(--star), transparent), \
                     linear-gradient(135deg, var(--bg1), var(--bg2))"
                        .into(),
                ),
                background_size: Some("100px 100px, cover".into()),
                background_repeat: Some("repeat, no-repeat".into()),
                background_position: Some("0 0, center".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let animated_values = vec![("--star".to_string(), "rgba(255, 255, 255, 0.2)".to_string())];
        let vp = [1280.0, 800.0];
        let tmpl = MovingTemplate::build(&host, &vars, &animated_values, vp)
            .expect("mixed static/dynamic background-image must build MovingTemplate");
        let moved_vars = BTreeMap::from([
            ("--bg1".to_string(), "#112233".to_string()),
            ("--bg2".to_string(), "#445566".to_string()),
            ("--star".to_string(), "rgba(255, 255, 255, 0.9)".to_string()),
        ]);
        let fast = tmpl.materialize(&host, &moved_vars, vp);
        let full = box_layers(&host, &moved_vars, vp);
        assert_eq!(
            fast, full,
            "MovingTemplate fast path must match full box_layers exactly"
        );
    }

    #[test]
    fn themed_scroll_style_applies_hidden_thin_and_webkit_scrollbar_rules() {
        use crate::luna::dom::ScrollbarOverlay;
        let base = crate::theme::default_scroll_style();
        let vars = BTreeMap::new();
        let vp = [1280.0, 800.0];

        // scrollbar-width: none hides scrollbar completely.
        let hidden = apply_scrollbar_overlay(
            base,
            &ScrollbarOverlay {
                width: Some("none !important".into()),
                ..Default::default()
            },
            &vars,
            vp,
        );
        assert_eq!(hidden.bar_width, 0.0);
        assert_eq!(hidden.active_handle_opacity, 0.0);
        assert_eq!(hidden.interact_handle_opacity, 0.0);

        // ::-webkit-scrollbar { display: none } hides scrollbar completely.
        let webkit_hidden = apply_scrollbar_overlay(
            base,
            &ScrollbarOverlay {
                bar: Some(Style {
                    display: Some("none".into()),
                    ..Style::default()
                }),
                ..Default::default()
            },
            &vars,
            vp,
        );
        assert_eq!(webkit_hidden.bar_width, 0.0);
        assert_eq!(webkit_hidden.interact_handle_opacity, 0.0);

        // Minimal styled scrollbar (Meteor Night style: 6px, 0.1 thumb, 0.25 hover, transparent track).
        let styled = apply_scrollbar_overlay(
            base,
            &ScrollbarOverlay {
                bar: Some(Style {
                    width: Some("6px".into()),
                    background_color: Some("transparent".into()),
                    ..Style::default()
                }),
                track: Some(Style {
                    background_color: Some("transparent".into()),
                    ..Style::default()
                }),
                thumb: Some(Style {
                    background_color: Some("rgba(255, 255, 255, 0.1)".into()),
                    ..Style::default()
                }),
                thumb_hover: Some(Style {
                    background_color: Some("rgba(255, 255, 255, 0.25)".into()),
                    ..Style::default()
                }),
                ..Default::default()
            },
            &vars,
            vp,
        );
        assert_eq!(styled.bar_width, 6.0);
        assert_eq!(styled.floating_width, 6.0);
        assert!((styled.active_handle_opacity - 0.1).abs() < 0.01);
        assert!((styled.interact_handle_opacity - 0.25).abs() < 0.01);
        assert_eq!(styled.active_background_opacity, 0.0);
    }

    #[test]
    fn pointer_over_node_flags_forwards_element_press_drag_release_buttons_and_pointercancel() {
        let mut o = DomOverlay {
            version: 301,
            ..DomOverlay::default()
        };
        o.hover = true;
        test_overlay(Some(o));
        let _ = take_test_events();

        let ctx = egui::Context::default();
        let node_rect = Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(80.0, 40.0));
        let inside = egui::pos2(30.0, 25.0);
        let outside = egui::pos2(300.0, 300.0);

        // Frame 1: Primary press on plugin node 42 listening for pointer + mouse presses.
        let mut raw_down = egui::RawInput::default();
        raw_down.events.push(egui::Event::PointerMoved(inside));
        raw_down.events.push(egui::Event::PointerButton {
            pos: inside,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.run_ui(raw_down, |ui| {
            pointer_over_node_flags(42, node_rect, false, true, true);
            with(|s| pointer_events(ui.ctx(), s, &[], false));
        })
        .textures_delta
        .clear();
        let evs = take_test_events();
        assert!(evs.iter().any(|e| {
            e.kind == "pointerdown" && e.target == DomTarget::Node(42) && e.data["button"] == 0
        }));
        assert!(evs.iter().any(|e| {
            e.kind == "mousedown" && e.target == DomTarget::Node(42) && e.data["button"] == 0
        }));

        // Frame 2: Release outside node 42 -> active drag still delivers pointerup/mouseup to node 42.
        let mut raw_up = egui::RawInput::default();
        raw_up.events.push(egui::Event::PointerMoved(outside));
        raw_up.events.push(egui::Event::PointerButton {
            pos: outside,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.run_ui(raw_up, |ui| {
            with(|s| pointer_events(ui.ctx(), s, &[], false));
        })
        .textures_delta
        .clear();
        let evs = take_test_events();
        assert!(evs.iter().any(|e| {
            e.kind == "pointerup" && e.target == DomTarget::Node(42) && e.data["button"] == 0
        }));
        assert!(evs.iter().any(|e| {
            e.kind == "mouseup" && e.target == DomTarget::Node(42) && e.data["button"] == 0
        }));

        // Frame 3: Middle button press (button: 1) then window focus loss -> pointercancel.
        let mut raw_mid = egui::RawInput::default();
        raw_mid.events.push(egui::Event::PointerMoved(inside));
        raw_mid.events.push(egui::Event::PointerButton {
            pos: inside,
            button: egui::PointerButton::Middle,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.run_ui(raw_mid, |ui| {
            pointer_over_node_flags(42, node_rect, false, true, true);
            with(|s| pointer_events(ui.ctx(), s, &[], false));
        })
        .textures_delta
        .clear();
        let evs = take_test_events();
        assert!(evs.iter().any(|e| {
            e.kind == "pointerdown" && e.target == DomTarget::Node(42) && e.data["button"] == 1
        }));

        let raw_blur = egui::RawInput {
            focused: false,
            events: vec![egui::Event::WindowFocused(false)],
            ..Default::default()
        };
        ctx.run_ui(raw_blur, |ui| {
            with(|s| pointer_events(ui.ctx(), s, &[], false));
        })
        .textures_delta
        .clear();
        let evs = take_test_events();
        assert!(evs.iter().any(|e| {
            e.kind == "pointercancel" && e.target == DomTarget::Node(42) && e.data["button"] == 1
        }));

        test_overlay(None);
    }

    #[test]
    fn translucent_box_with_backdrop_filter_emits_gpu_backdrop_and_has_backdrop() {
        let _gpu = crate::ui::backdrop::force(true);
        let vars = BTreeMap::new();
        let vp = [1280.0, 800.0];

        let translucent = HostOverride {
            style: Style {
                background_color: Some("rgba(20, 20, 30, 0.5)".into()),
                backdrop_filter: Some("blur(12px) saturate(1.5)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let layers = box_layers(&translucent, &vars, vp);
        assert!(
            matches!(layers.first(), Some(BoxLayer::Backdrop(_))),
            "translucent fill with backdrop-filter must emit Backdrop first: {layers:?}"
        );

        let opaque = HostOverride {
            style: Style {
                background_color: Some("rgb(20, 20, 30)".into()),
                backdrop_filter: Some("blur(12px)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let opaque_layers = box_layers(&opaque, &vars, vp);
        assert!(
            !opaque_layers
                .iter()
                .any(|l| matches!(l, BoxLayer::Backdrop(_))),
            "fully opaque fill does not need GPU backdrop pass"
        );

        let mut o = DomOverlay {
            version: 302,
            ..DomOverlay::default()
        };
        o.hosts
            .insert(dom_anchors::keys::HEADER.into(), translucent);
        test_overlay(Some(o));
        assert!(has_backdrop(dom_anchors::keys::HEADER));
        assert!(!has_backdrop(dom_anchors::keys::SIDEBAR));
        test_overlay(None);
    }

    #[test]
    fn wave_tokens_and_themed_support_market_core_and_light_mode() {
        let dark_tokens = wave_tokens(&Palette::dark());
        assert_eq!(dark_tokens["--market-core-surface-10-color"], "#141414");
        assert_eq!(dark_tokens["--market-core-surface-30-color"], "#2d2d2d");
        assert_eq!(
            dark_tokens["--frosted-glass-floating-surface"],
            "rgba(40, 40, 40, 0.75)"
        );
        let light_tokens = wave_tokens(&Palette::light());
        assert_eq!(
            light_tokens["--frosted-glass-floating-surface"],
            "rgba(219, 219, 219, 0.35)"
        );
        assert_eq!(light_tokens["--market-core-teal-text-color"], "#0c785d");

        // Explicit `:root` `--market-core-*` tokens reach `themed()` even on dark base.
        let mut o = DomOverlay::default();
        o.vars
            .insert("--market-core-surface-10-color".into(), "#102030".into());
        o.vars
            .insert("--market-core-surface-20-color".into(), "#182838".into());
        o.vars
            .insert("--market-core-surface-30-color".into(), "#203040".into());
        o.vars
            .insert("--market-core-text-10-color".into(), "#f0f4ff".into());
        o.vars
            .insert("--market-core-text-20-color".into(), "#b0bcd0".into());
        o.vars
            .insert("--market-core-divider-20-color".into(), "#304050".into());
        let p = themed(&Palette::dark(), &o);
        assert_eq!(p.panel, Color32::from_rgb(0x10, 0x20, 0x30));
        assert_eq!(p.surface, Color32::from_rgb(0x18, 0x28, 0x38));
        assert_eq!(p.overlay, Color32::from_rgb(0x20, 0x30, 0x40));
        assert!(p.own_menu);
        assert_eq!(p.text, Color32::from_rgb(0xf0, 0xf4, 0xff));
        assert_eq!(p.secondary, Color32::from_rgb(0xb0, 0xbc, 0xd0));
        assert_eq!(p.outline, Color32::from_rgb(0x30, 0x40, 0x50));

        // Light base activates `--wave-color-solid-base-*` ramp without requiring `body`.
        let mut light_o = DomOverlay::default();
        light_o
            .vars
            .insert("--wave-color-solid-base-fill".into(), "#1e1e2e".into());
        light_o
            .vars
            .insert("--wave-color-solid-base-brighter".into(), "#313244".into());
        light_o
            .vars
            .insert("--wave-color-solid-accent-fill".into(), "#89b4fa".into());
        let lp = themed(&Palette::light(), &light_o);
        assert_eq!(lp.window, Color32::from_rgb(0x1e, 0x1e, 0x2e));
        assert_eq!(lp.surface, Color32::from_rgb(0x31, 0x32, 0x44));
        assert_eq!(lp.accent, Color32::from_rgb(0x89, 0xb4, 0xfa));
    }

    #[test]
    fn background_blend_mode_and_attachment_fixed_in_box_layers() {
        let vars = BTreeMap::new();
        let vp = [1280.0, 800.0];
        let host = HostOverride {
            style: Style {
                background_color: Some("rgb(200, 100, 50)".into()),
                background_image: Some(
                    "linear-gradient(to right, rgb(128, 255, 255), rgb(255, 128, 255))".into(),
                ),
                background_blend_mode: Some("multiply".into()),
                background_attachment: Some("fixed".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let layers = box_layers(&host, &vars, vp);
        assert_eq!(layers.len(), 1);
        let BoxLayer::Fixed(inner) = &layers[0] else {
            panic!("expected BoxLayer::Fixed, got {layers:?}");
        };
        // First stop rgb(128,255,255) multiplied over rgb(200,100,50) -> ~(100, 100, 50).
        let first_stop = match inner.as_ref() {
            BoxLayer::Paint(PageLayer::Angled(g)) => g.stops[0].1,
            BoxLayer::Paint(PageLayer::Linear { stops, .. }) => stops[0],
            other => panic!("unexpected inner layer {other:?}"),
        };
        assert!(first_stop.r().abs_diff(100) <= 2, "got {first_stop:?}");
        assert!(first_stop.g().abs_diff(100) <= 2, "got {first_stop:?}");
        assert!(first_stop.b().abs_diff(50) <= 2, "got {first_stop:?}");
    }

    #[test]
    fn scrollbar_theme_preserves_rgb_border_radius_and_dormant_visibility() {
        use crate::luna::dom::ScrollbarOverlay;
        let sb = ScrollbarOverlay {
            bar: Some(Style {
                width: Some("10px".into()),
                ..Style::default()
            }),
            track: Some(Style {
                background_color: Some("rgb(20, 24, 36)".into()),
                ..Style::default()
            }),
            thumb: Some(Style {
                background_color: Some("rgb(137, 180, 250)".into()),
                border: Some("1px solid rgb(203, 166, 247)".into()),
                border_radius: Some("6px".into()),
                ..Style::default()
            }),
            thumb_hover: Some(Style {
                background_color: Some("rgb(180, 190, 254)".into()),
                ..Style::default()
            }),
            ..Default::default()
        };
        let resolved = resolve_scrollbar_theme(&sb, &BTreeMap::new(), [1280.0, 800.0]);
        assert!(!resolved.hidden);
        assert_eq!(resolved.width, Some(10.0));
        assert_eq!(resolved.thumb, Some(Color32::from_rgb(137, 180, 250)));
        assert_eq!(resolved.thumb_hover, Some(Color32::from_rgb(180, 190, 254)));
        assert_eq!(resolved.track, Some(Color32::from_rgb(20, 24, 36)));
        assert_eq!(
            resolved.border_color,
            Some(Color32::from_rgb(203, 166, 247))
        );
        assert!((resolved.border_width - 1.0).abs() < 0.01);
        assert_eq!(resolved.corner_radius, Some(egui::CornerRadius::same(6)));
        assert!(resolved.always_visible);

        let egui_sb = apply_scrollbar_overlay(
            crate::theme::default_scroll_style(),
            &sb,
            &BTreeMap::new(),
            [1280.0, 800.0],
        );
        assert!(egui_sb.dormant_handle_opacity >= 0.5);
        assert!(egui_sb.dormant_background_opacity > 0.0);
        assert!(!egui_sb.floating);
    }

    #[test]
    fn paint_themed_icon_and_paint_card_layers_respect_theme_look() {
        let mut o = DomOverlay {
            version: 303,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "test:icon".into(),
            HostOverride {
                style: Style {
                    fill: Some("rgb(245, 194, 231)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "test:card".into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(30, 30, 46)".into()),
                    border: Some("2px solid rgb(137, 180, 250)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let r = Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 100.0));
        let mut resolved_icon = Color32::TRANSPARENT;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            resolved_icon = paint_themed_icon(
                ui,
                "test:icon",
                crate::theme::Icon::Play,
                r,
                16.0,
                Color32::WHITE,
            );
            paint_card_layers(ui, "test:card", r, egui::CornerRadius::same(8));
        });
        out.textures_delta.clear();
        assert_eq!(resolved_icon, Color32::from_rgb(245, 194, 231));
        assert!(underlay::border_claimed("test:card"));
        assert!(underlay::fill_claimed("test:card"));
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(21.0, 50.0), Color32::BLACK),
            Color32::from_rgb(137, 180, 250)
        );
        test_clear_underlay();
        test_overlay(None);
    }

    #[test]
    fn now_playing_paints_translucent_and_pseudo_layers_over_cover() {
        use crate::luna::dom_anchors::keys;
        let cover_fill = Color32::from_rgb(16, 20, 28);
        let wash = Color32::from_rgba_unmultiplied(80, 20, 120, 128);
        let pseudo_tint = Color32::from_rgba_unmultiplied(240, 120, 180, 96);
        let mut o = DomOverlay {
            version: 304,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            keys::NP_BACKGROUND.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgba(80, 20, 120, 0.502)".into()),
                    ..Style::default()
                },
                before: Some(Style {
                    content: Some("\"\"".into()),
                    background_color: Some("rgba(240, 120, 180, 0.376)".into()),
                    ..Style::default()
                }),
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::ui::now_playing::backdrop_layers(ui, rect, rect, |ui| {
                ui.painter().rect_filled(rect, 0.0, cover_fill);
            });
        });
        out.textures_delta.clear();
        let fills: Vec<Color32> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) => Some(r.fill),
                _ => None,
            })
            .collect();
        assert!(fills.contains(&cover_fill));
        assert!(
            fills
                .iter()
                .any(|c| c.r().abs_diff(wash.r()) <= 2 && c.a().abs_diff(wash.a()) <= 2),
            "translucent NP_BACKGROUND fill must paint over cover: {fills:?}"
        );
        assert!(
            fills.iter().any(|c| {
                c.r().abs_diff(pseudo_tint.r()) <= 2 && c.a().abs_diff(pseudo_tint.a()) <= 2
            }),
            "NP_BACKGROUND ::before layer must paint over cover: {fills:?}"
        );
        test_overlay(None);
    }

    #[test]
    fn underlay_applies_filter_blur_clip_path_circle_and_mask_composite() {
        use crate::luna::dom::{HostNode, HostTree};
        let _gpu = crate::ui::backdrop::force(true);
        let mut o = DomOverlay {
            version: 305,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            "fx:blur".into(),
            HostOverride {
                style: Style {
                    filter: Some("blur(10px)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "fx:clip".into(),
            HostOverride {
                style: Style {
                    clip_path: Some("circle(30px at 50% 50%)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            "fx:mask".into(),
            HostOverride {
                style: Style {
                    mask_image: Some(
                        "linear-gradient(to right, rgba(0,0,0,0), rgba(0,0,0,1))".into(),
                    ),
                    mask_size: Some("50px 100px".into()),
                    mask_position: Some("right top".into()),
                    mask_repeat: Some("no-repeat".into()),
                    mask_composite: Some("add".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        test_overlay(Some(o));
        test_clear_underlay();

        let tree = Arc::new(HostTree {
            viewport: [600.0, 200.0],
            nodes: vec![
                HostNode {
                    key: "fx:root".into(),
                    tag: "div".into(),
                    rect: Some([0.0, 0.0, 600.0, 200.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "fx:blur".into(),
                    parent: Some("fx:root".into()),
                    tag: "div".into(),
                    rect: Some([20.0, 20.0, 100.0, 100.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "fx:clip".into(),
                    parent: Some("fx:root".into()),
                    tag: "div".into(),
                    rect: Some([160.0, 20.0, 100.0, 100.0]),
                    ..HostNode::default()
                },
                HostNode {
                    key: "fx:mask".into(),
                    parent: Some("fx:root".into()),
                    tag: "div".into(),
                    rect: Some([300.0, 20.0, 100.0, 100.0]),
                    ..HostNode::default()
                },
            ],
            ..HostTree::default()
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 100.0)),
                0.0,
                Color32::from_rgb(200, 60, 60),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(160.0, 20.0), egui::vec2(100.0, 100.0)),
                0.0,
                Color32::from_rgb(60, 200, 60),
            );
            ui.painter().rect_filled(
                Rect::from_min_size(egui::pos2(300.0, 20.0), egui::vec2(100.0, 100.0)),
                0.0,
                Color32::from_rgb(60, 60, 200),
            );
            test_underlay_flush(ui.ctx(), tree.clone());
        });
        out.textures_delta.clear();

        // 1) filter: blur(10px) emitted a GPU PaintCallback shape when backdrop::available() is true.
        fn has_callback(s: &egui::Shape) -> bool {
            match s {
                egui::Shape::Callback(_) => true,
                egui::Shape::Vec(v) => v.iter().any(has_callback),
                _ => false,
            }
        }
        assert!(
            out.shapes.iter().any(|c| has_callback(&c.shape)),
            "filter: blur() must emit GPU blur callback"
        );

        // 2) clip-path: circle(30px at 50% 50%) keeps center (210, 70) and clips corner (165, 25).
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(210.0, 70.0), Color32::BLACK),
            Color32::from_rgb(60, 200, 60)
        );
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(165.0, 25.0), Color32::BLACK),
            Color32::BLACK
        );

        // 3) mask-size: 50px 100px; mask-position: right top; mask-repeat: no-repeat masks out left half.
        assert_eq!(
            test_colour_at(&out.shapes, egui::pos2(315.0, 70.0), Color32::BLACK),
            Color32::BLACK
        );
        assert_ne!(
            test_colour_at(&out.shapes, egui::pos2(395.0, 70.0), Color32::BLACK),
            Color32::BLACK
        );

        test_clear_underlay();
        test_overlay(None);
    }
}
