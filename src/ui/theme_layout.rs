//! Shell geometry a Luna theme sets: a floating, rounded player bar
//! (Snusehunden's Tidaluna-Theme, Lunallena, the cotton candy family and
//! the Solo themes built on it) and a floating sidebar card.
//!
//! Only a theme the user applied changes the shell: with no theme (or
//! Luna off) nothing here is resolved and the bar and sidebar keep their
//! native geometry exactly. What a theme sets is read once per overlay
//! change and window size ([`super::plugin_dom::theme_layout`]), never per
//! frame.

use std::collections::BTreeMap;

use egui::{Color32, CornerRadius, Margin, Shadow};

use crate::luna::dom::{HostOverride, Style};

use super::plugin_slots::css;

/// The most a theme may move the bar or sidebar in from the window's edge.
const MAX_GAP: f32 = 64.0;

/// What `em` is on TIDAL's boxes, in points: their font size, which they
/// take from `html` (TIDAL 2.46.0's 14-point root; its sidebar, bar, queue,
/// menus and pages all compute 14 px). Media queries are another matter:
/// there `em` is the browser's 16, and they are resolved elsewhere.
pub const EM: f32 = 14.0;

/// A shell box a theme lifts off the window's edges.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Floating {
    /// Room left between the box and the window's edges, in points.
    pub gaps: Margin,
    pub radius: CornerRadius,
    /// The theme's outer `box-shadow` (its first non-inset one).
    pub shadow: Shadow,
    /// The box's own `height`, in points, where the theme sets one (the
    /// cotton candy family's sidebar `calc(100% - (var(--miniPlayerHeight)
    /// * 1.234))` of TIDAL's content row, the window less its title bar).
    pub height: Option<f32>,
}

impl Floating {
    /// The gaps along the panel's own axis (top and bottom).
    pub fn vertical(&self) -> f32 {
        f32::from(self.gaps.top) + f32::from(self.gaps.bottom)
    }

    /// The box's height, its own where the theme sets one, else `own`.
    pub fn height_or(&self, own: f32) -> f32 {
        self.height.unwrap_or(own)
    }

    /// The card in a column `column` points tall: a height of its own ends
    /// it that far under its top; without one it ends as far off the
    /// column's foot as its top is off the column's top. The room under a
    /// card of its own height is whatever its height leaves, not a gap the
    /// theme sets, so it is held to the margin's range only (Lunallena's
    /// visible sidebar card, `76vh` of TIDAL's 1183-point window, leaves
    /// about 100 above a floating bar).
    pub fn fitted(mut self, column: f32) -> Self {
        if let Some(height) = self.height {
            let room = column - f32::from(self.gaps.top) - height;
            self.gaps.bottom = room.clamp(0.0, f32::from(i8::MAX)).round() as i8;
        }
        self
    }

    /// This card, a native theme's player bar, under a plugin's own rules for
    /// the bar: `own` is the card those rules make alone, `style` what they
    /// set. What they set takes the place of the theme's, the rest stays, and
    /// a bar they lay back on the window's edges floats no more
    /// (radiant-lyrics' square bar: `bottom: 0; width: 100%; margin: 0;
    /// border-radius: 0`).
    pub fn under_rules(
        mut self,
        own: Option<Self>,
        style: &Style,
        vars: &BTreeMap<String, String>,
        viewport: [f32; 2],
    ) -> Option<Self> {
        let own = own.unwrap_or_default();
        let sides = [
            &style.width,
            &style.max_width,
            &style.margin,
            &style.margin_left,
            &style.margin_right,
        ];
        if sides.into_iter().any(Option::is_some) {
            self.gaps.left = own.gaps.left;
            self.gaps.right = own.gaps.right;
        }
        if style.bottom.is_some() {
            self.gaps.bottom = own.gaps.bottom;
        }
        if style.border_radius.is_some() {
            self.radius = own.radius;
        }
        if style.box_shadow.is_some() {
            self.shadow = shadow(style.box_shadow.as_deref(), vars, viewport).unwrap_or_default();
        }
        self.height = own.height.or(self.height);
        let docked = self.gaps.left == 0
            && self.gaps.right == 0
            && self.gaps.bottom == 0
            && self.radius == CornerRadius::ZERO;
        (!docked).then_some(self)
    }
}

/// What a theme sets on the shell's geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeLayout {
    /// `#footerPlayer`: inset from the sides (`width`/`max-width` under the
    /// window's), lifted (`bottom`), rounded, shadowed.
    pub player_bar: Option<Floating>,
    /// `[class*=_sidebarWrapper_]`: moved down (`top`) to a card the same
    /// distance off the bottom, rounded, shadowed.
    pub sidebar: Option<Floating>,
    /// `[class*=_sidebarWrapper_]`'s negative `left`: how far the sidebar
    /// slides out of its place to the left, in points (Lunallena's, which
    /// slides back in under the pointer through its `:hover` rule).
    pub sidebar_shift: f32,
    /// `#main`'s negative `left` under a `min-width`/`width` as wide as the
    /// window: how far the page reaches left under the sidebar, in points
    /// (Lunallena's `left: calc(var(--sidebarWidth) * -1)`, which lays the
    /// page under the whole sidebar and leaves the sidebar floating over it).
    pub main_reach: f32,
    /// `#main`'s left padding under that reach: how far in from the page's
    /// left its content starts, in points (Lunallena's visible sidebar
    /// build pads the page 50 so that it starts beside the card).
    pub main_inset: f32,
    /// `#main`'s `min-width` (or `width`, the larger) in window lengths,
    /// points; 0 where the theme gives none in points or `vw` (a
    /// percentage is of `main`'s slot, which is its width already).
    pub main_min_width: f32,
    /// The play queue wrapper's left and right margins together, in points
    /// (Lunallena's `margin-left: calc(var(--playQueueWidth) * -1 -
    /// 480px)`), see [`ThemeLayout::main_width`].
    pub queue_wrapper_margin: f32,
    /// `#main`'s top margin in points: TIDAL's page box, and the header
    /// art box laid in it, starts that far below the content row's top
    /// (Lunallena macOS's `margin-top: 100px`).
    pub main_top: f32,
    /// `#main`'s own `height`, `min-height` and `max-height` in points, of
    /// TIDAL's window ([`ThemeLayout::main_height`]).
    pub main_heights: [Option<f32>; 3],
    /// `#mainHeader` lifted above the page as a tab (Snusehunden,
    /// Lunallena), which their `:hover` rules slide down.
    pub header: Option<HeaderTab>,
    /// Where TIDAL's flow puts the content row, the header's controls and
    /// the page's content under the theme's margins and paddings
    /// ([`flow`]).
    pub flow: Flow,
    /// The play queue's box across and down, where a theme sets its
    /// panel's margins, width or height ([`queue_box`]).
    pub queue: Option<QueueBox>,
}

impl ThemeLayout {
    pub fn is_empty(&self) -> bool {
        self.player_bar.is_none()
            && self.sidebar.is_none()
            && self.sidebar_shift == 0.0
            && self.main_reach == 0.0
            && self.main_inset == 0.0
            && self.main_min_width == 0.0
            && self.queue_wrapper_margin == 0.0
            && self.main_top == 0.0
            && self.main_heights == [None; 3]
            && self.header.is_none()
            && self.flow == Flow::default()
            && self.queue.is_none()
    }

    /// TIDAL's `#main` width where the theme's rules make it other than
    /// the room beside the sidebar and the open queue: `main` fills the
    /// content row's flex slot, the window's `window` points less the
    /// sidebar's `sidebar` and the queue wrapper's margin box (its width
    /// `--playQueueWidth`, 350 with the queue open and 0 closed, and its
    /// margins), at least its `min-width`. Lunallena's wrapper margin of
    /// -830 (-480 closed) widens it to 2377 in a 2137 window, the box its
    /// header art covers (captured under the theme: `#main` and its
    /// `._dataContainer_::before` 2377 wide, the queue open or closed).
    /// `None` where the theme sets neither.
    pub fn main_width(&self, sidebar: f32, window: f32, queue_open: bool) -> Option<f32> {
        if self.main_min_width == 0.0 && self.queue_wrapper_margin == 0.0 {
            return None;
        }
        let wrapper = if queue_open { QUEUE_WRAPPER_WIDTH } else { 0.0 };
        let slot = window - sidebar - (wrapper + self.queue_wrapper_margin);
        Some(
            slot.max(self.main_min_width)
                .clamp(0.0, 2.0 * window.max(0.0)),
        )
    }
}

impl ThemeLayout {
    /// TIDAL's `#main` height where the theme sets one: the content row's
    /// `slot` points (the height the page has) unless its own `height`,
    /// then held to its `max-height` and at least its `min-height`, as CSS
    /// sizes a box. Lunallena macOS's `height: 100svh; max-height: 100svh`
    /// is TIDAL's whole window, 1183 in a 1183-point window, where its
    /// regular build's `max-height: calc(100svh - var(--os-title-bar-
    /// height))` keeps it 1153 (captured). `None` where the theme sets none.
    pub fn main_height(&self, slot: f32) -> Option<f32> {
        let [height, min, max] = self.main_heights;
        if self.main_heights == [None; 3] {
            return None;
        }
        let h = height.unwrap_or(slot);
        let h = max.map_or(h, |m| h.min(m));
        Some(min.map_or(h, |m| h.max(m)).max(0.0))
    }
}

/// TIDAL 2.46.0's title bar on Windows (`div._bar_5b9ac59`): 30 points
/// tall, the first box of the main container's column, above the content
/// row (`div._containerRow_`). Its words are 12 points
/// (`._smallText_a636ed6`), what `em` is in its margins.
pub const TITLE_BAR: f32 = 30.0;
const TITLE_BAR_EM: f32 = 12.0;
/// TIDAL's `--headerHeight`: `#main`'s top padding, the room the page
/// keeps for the header, which lies over it (`position: fixed`).
const HEADER_HEIGHT: f32 = 56.0;
/// `#mainHeader`'s own top padding in TIDAL 2.46.0.
const HEADER_PADDING_TOP: f32 = 14.0;
/// The header's first box (`div._container_cb5cbe4`) in TIDAL 2.47.0: 32
/// high, its controls centred on it.
pub(crate) const HEADER_BAR_HEIGHT: f32 = 32.0;
/// The most a theme's margins move the shell's boxes, either way.
const MAX_FLOW: f32 = 200.0;

/// How a theme's margins, paddings and positions move TIDAL's flow of the
/// shell's boxes, in points down (negative: up), against TIDAL's own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flow {
    /// The content row (sidebar, header, page and play queue) from the
    /// title bar's foot: the bar's margins and height beyond its own 30, or
    /// the bar's whole height when the bar lies over the row (`position:
    /// absolute` or `fixed`). The cotton candy family's `margin-bottom:
    /// -2.5em` pulls the row 30 points up under the title bar, as Blur's
    /// `position: absolute` does; the theme then moves the parts back down
    /// by their own rules (the sidebar's `top`, the header's and the page's
    /// margins). Tidalfast's window shows TIDAL's page from the title bar's
    /// foot down, so a row pulled up starts above the window's top.
    pub row: f32,
    /// The header's controls from where TIDAL puts them: the content
    /// area's top margin and padding (Blur's `padding-top: 30px` holds the
    /// header under a title bar taken out of the flow), `#mainHeader`'s
    /// margin and its top padding beyond TIDAL's 14, and its first box's
    /// margin (the cotton candy family's `#mainHeader > * { margin-top:
    /// 2em }`), and half of what the first box's own height takes from or
    /// adds to TIDAL's 32 (the controls are centred on it). The header
    /// lies over the page in TIDAL: the page keeps its place.
    pub header: f32,
    /// The page's content from where TIDAL's `#main` padding puts it:
    /// `#main`'s top margin and its top padding beyond TIDAL's
    /// `--headerHeight`, then `.mainContent`'s top margin and padding.
    pub page: f32,
    /// The play queue from its place 60 under the row's top: its wrapper's
    /// top margin beyond TIDAL's and `translateY()` (the cotton candy
    /// family's `2.6em`), and the panel's own.
    pub queue: f32,
    /// The sidebar's contents from the top of its box: the wrapper's and
    /// `aside#sidebar`'s top margins and paddings (Blur's
    /// `[class^="_sidebar_"] { padding-top: 30px }` holds the navigation
    /// under a title bar it takes out of the flow; Tidalify's wrapper
    /// `margin-top: -30px; padding-top: 30px` leaves it where it was).
    pub sidebar: f32,
}

impl Flow {
    /// How far the page's body reaches up into the header's `room` above
    /// it: TIDAL's header lies over `#main` (`position: fixed`), whose top
    /// padding keeps the header's room, so a theme that takes that room
    /// back lays the page under the header (Tidalify's `#main {
    /// margin-top: -30px; padding-top: 30px }`: 56 up, the page's top at
    /// the header's). The first 4 points up are the page's own top margin.
    pub fn page_under_header(&self, room: f32) -> f32 {
        (-self.page - 4.0).clamp(0.0, room.max(0.0))
    }
}

/// The shell's boxes [`flow`] reads, as the theme's rules style them.
#[derive(Clone, Copy, Default)]
pub struct FlowHosts<'a> {
    /// TIDAL's title bar (`div._bar_5b9ac59`).
    pub bar: Option<&'a HostOverride>,
    /// `div._contentArea_cf918f9`, the header's box in the content row.
    pub content_area: Option<&'a HostOverride>,
    /// `#mainHeader` and its first box (`div._container_cb5cbe4`).
    pub header: Option<&'a HostOverride>,
    pub header_bar: Option<&'a HostOverride>,
    /// `#main` and `.mainContent`.
    pub main: Option<&'a HostOverride>,
    pub main_content: Option<&'a HostOverride>,
    /// `div._playQueueWrapper_cbf5aaa` and `aside#playQueueSidebar` in it.
    pub queue_wrapper: Option<&'a HostOverride>,
    pub queue_panel: Option<&'a HostOverride>,
    /// The sidebar's wrapper (`div._sidebarWrapper_`) and `aside#sidebar`.
    pub sidebar: Option<&'a HostOverride>,
    pub sidebar_nav: Option<&'a HostOverride>,
}

/// [`Flow`] from the theme's rules on the shell's boxes.
pub fn flow(hosts: FlowHosts<'_>, vars: &BTreeMap<String, String>, viewport: [f32; 2]) -> Flow {
    // Down, window lengths (`5vh`) are of TIDAL's window, which holds its
    // 30-point title bar above the page Tidalfast's window shows (Lunallena
    // macOS's sidebar `margin-top: 5vh`).
    let tidal = [viewport[0], viewport[1] + TITLE_BAR];
    let bound = |n: f32| {
        if n.is_finite() {
            n.clamp(-MAX_FLOW, MAX_FLOW)
        } else {
            0.0
        }
    };
    let top_margin =
        |h: Option<&HostOverride>| h.map_or(0.0, |h| margins(&h.style, vars, EM, tidal)[0]);
    let row = hosts.bar.map_or(0.0, |h| {
        let s = &h.style;
        // A bar that is not there at all leaves no title bar to lie under:
        // the row starts at the window's top in TIDAL, where Tidalfast's
        // starts already.
        if s.display.as_deref().is_some_and(|d| d.trim() == "none") {
            return 0.0;
        }
        if positioned_out(s) {
            return -TITLE_BAR;
        }
        let em = len(s.font_size.as_deref(), vars, EM, tidal).unwrap_or(TITLE_BAR_EM);
        let [top, _, bottom, _] = margins(s, vars, em, tidal);
        // A height in `%` of the main container is not one TIDAL's column
        // gives the bar: left as it is.
        let height = len_em(s.height.as_deref(), vars, em, f32::NAN, tidal)
            .map_or(0.0, |h| h.max(0.0) - TITLE_BAR);
        top + bottom + height
    });
    // The header is the content area's first box in the flow (`position:
    // fixed` at the place the flow gives it).
    let header = top_margin(hosts.content_area)
        + hosts
            .content_area
            .and_then(|h| padding_top(&h.style, vars, tidal))
            .unwrap_or(0.0)
        + top_margin(hosts.header)
        + hosts
            .header
            .and_then(|h| padding_top(&h.style, vars, tidal))
            .map_or(0.0, |p| p - HEADER_PADDING_TOP)
        + top_margin(hosts.header_bar)
        // The box centres the controls on itself: a height of the theme's
        // moves them by half the difference (Tidalify's `height: 0px`, 16
        // up, the controls' middle on the box's top).
        + hosts
            .header_bar
            .and_then(|h| len(h.style.height.as_deref(), vars, f32::NAN, tidal))
            .map_or(0.0, |h| (h.max(0.0) - HEADER_BAR_HEIGHT) / 2.0);
    let page = top_margin(hosts.main)
        + hosts
            .main
            .and_then(|h| padding_top(&h.style, vars, tidal))
            .map_or(0.0, |p| p - HEADER_HEIGHT)
        + top_margin(hosts.main_content)
        + hosts
            .main_content
            .and_then(|h| padding_top(&h.style, vars, tidal))
            .unwrap_or(0.0);
    // TIDAL's wrapper keeps 60 above the panel (`--headerHeight` and 4).
    let queue = hosts.queue_wrapper.map_or(0.0, |h| {
        let s = &h.style;
        let set = s.margin_top.is_some() || s.margin.is_some();
        let margin = if set {
            margins(s, vars, EM, tidal)[0] - QUEUE_TOP
        } else {
            0.0
        };
        margin + translate_y(s, vars, tidal)
    }) + hosts.queue_panel.map_or(0.0, |h| {
        margins(&h.style, vars, EM, tidal)[0] + translate_y(&h.style, vars, tidal)
    });
    let sidebar = top_margin(hosts.sidebar)
        + hosts
            .sidebar
            .and_then(|h| padding_top(&h.style, vars, tidal))
            .unwrap_or(0.0)
        + top_margin(hosts.sidebar_nav)
        + hosts
            .sidebar_nav
            .and_then(|h| padding_top(&h.style, vars, tidal))
            .unwrap_or(0.0);
    Flow {
        row: bound(row),
        header: bound(header),
        page: bound(page),
        queue: bound(queue),
        sidebar: bound(sidebar),
    }
}

/// The room TIDAL's play queue wrapper keeps above the panel
/// (`margin-top: calc(var(--headerHeight) + 4px)`).
const QUEUE_TOP: f32 = 60.0;
/// TIDAL 2.46.0's play queue wrapper (`div._playQueueWrapper_cbf5aaa`):
/// 350 wide at the content row's right edge.
pub const QUEUE_WRAPPER_WIDTH: f32 = 350.0;
/// Its height: the content row's less 160 (993 in a 1153-point row).
const QUEUE_WRAPPER_SHORT: f32 = 160.0;
/// The panel's left margin in its wrapper (`aside#playQueueSidebar`'s
/// `margin: 0 8px 8px`), its width the wrapper's less 16.
const QUEUE_SIDE: f32 = 8.0;

/// The play queue panel's box where a theme moves it from TIDAL's: across,
/// its left edge in its wrapper and its width; down, its height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueueBox {
    /// The panel's left edge from the wrapper's (TIDAL's 8).
    pub left: f32,
    /// The panel's width (TIDAL's 334).
    pub width: f32,
    /// The panel's height, where a theme gives it or its wrapper one
    /// (Sunken Tidal's `height: 100%` of a wrapper `height: 100%` of the
    /// content row: the panel runs on under the player bar to the window's
    /// foot); `None` keeps TIDAL's foot.
    pub height: Option<f32>,
}

/// [`QueueBox`] from the theme's rules on TIDAL's play queue wrapper and
/// panel, in a window `viewport` points wide and high (the content row's
/// height, see [`Flow::row`]); `None` where they leave TIDAL's box (`margin:
/// 0 8px 8px`, 334 wide).
pub fn queue_box(
    wrapper: Option<&HostOverride>,
    panel: Option<&HostOverride>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<QueueBox> {
    let panel = panel.map(|h| &h.style);
    // The panel's left margin moves it in the wrapper; its width is TIDAL's
    // 334 (`width: 334px`, whatever its margins: Abyss Neptune's `margin:
    // 2px; margin-right: -14px` lays it 2 in from the wrapper's edge, 334
    // wide) unless a theme gives one.
    let left = match panel {
        Some(s) if s.margin.is_some() || s.margin_left.is_some() => {
            margins(s, vars, EM, viewport)[3].clamp(-QUEUE_WRAPPER_WIDTH, QUEUE_WRAPPER_WIDTH)
        }
        _ => QUEUE_SIDE,
    };
    let width = panel
        .and_then(|s| len(s.width.as_deref(), vars, QUEUE_WRAPPER_WIDTH, viewport))
        .filter(|w| *w > 0.0)
        .unwrap_or(QUEUE_WRAPPER_WIDTH - 2.0 * QUEUE_SIDE)
        .min(viewport[0]);
    let row = viewport[1].max(0.0);
    let wrapper_height = wrapper
        .and_then(|h| len(h.style.height.as_deref(), vars, row, viewport))
        .filter(|h| *h > 0.0);
    let height = panel
        .and_then(|s| {
            len(
                s.height.as_deref(),
                vars,
                wrapper_height.unwrap_or((row - QUEUE_WRAPPER_SHORT).max(0.0)),
                viewport,
            )
        })
        .filter(|h| *h > 0.0);
    let own = QueueBox {
        left,
        width,
        height,
    };
    let tidal = QueueBox {
        left: QUEUE_SIDE,
        width: QUEUE_WRAPPER_WIDTH - 2.0 * QUEUE_SIDE,
        height: None,
    };
    (own != tidal).then_some(own)
}

/// The box's `transform: translateY()` (and a `translate()`'s second
/// length), in points; a percentage of the box's own height is left out.
fn translate_y(style: &Style, vars: &BTreeMap<String, String>, viewport: [f32; 2]) -> f32 {
    let Some(t) = style.transform.as_deref() else {
        return 0.0;
    };
    let t = css::resolve_vars(t, vars).to_ascii_lowercase();
    let mut total = 0.0;
    let mut rest = t.as_str();
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim().rsplit(' ').next().unwrap_or("");
        let Some(close) = css::matching_paren(rest, open) else {
            break;
        };
        let args = &rest[open + 1..close];
        let y = match name {
            "translatey" => Some(args),
            "translate" | "translate3d" => css::split_top_iter(args, ',').nth(1),
            _ => None,
        };
        if let Some(y) = y.and_then(|y| css::length(y.trim(), EM, f32::NAN, viewport))
            && y.is_finite()
        {
            total += y;
        }
        rest = &rest[close + 1..];
    }
    total
}

/// `position: absolute` or `fixed`: the box leaves the flow.
fn positioned_out(style: &Style) -> bool {
    style.position.as_deref().is_some_and(|p| {
        let p = p.trim().trim_end_matches("!important").trim();
        p.eq_ignore_ascii_case("absolute") || p.eq_ignore_ascii_case("fixed")
    })
}

/// The box's margins a theme sets, top right bottom left: the longhands
/// over the `margin` shorthand, `auto` and unset sides 0. `em` is the box's
/// own font size.
pub fn margins(
    style: &Style,
    vars: &BTreeMap<String, String>,
    em: f32,
    viewport: [f32; 2],
) -> [f32; 4] {
    let base = style.margin.as_deref().map_or([0.0; 4], |v| {
        let v = css::resolve_vars(v, vars);
        css::sides(&v, em)
    });
    // A margin in `%` is of the containing block's width, which these
    // boxes' vertical margins never take in TIDAL's themes: left out.
    let side = |v: Option<&String>, fallback: f32| {
        v.and_then(|v| len_em(Some(v), vars, em, f32::NAN, viewport))
            .unwrap_or(fallback)
    };
    [
        side(style.margin_top.as_ref(), base[0]),
        side(style.margin_right.as_ref(), base[1]),
        side(style.margin_bottom.as_ref(), base[2]),
        side(style.margin_left.as_ref(), base[3]),
    ]
    .map(|n| if n.is_finite() { n } else { 0.0 })
}

/// The box's top padding a theme sets (`padding-top`, else the `padding`
/// shorthand's), or `None`.
fn padding_top(style: &Style, vars: &BTreeMap<String, String>, viewport: [f32; 2]) -> Option<f32> {
    // A padding in `%` (of the box's width) is left out, as for margins.
    len_em(style.padding_top.as_deref(), vars, EM, f32::NAN, viewport)
        .or_else(|| {
            let v = css::resolve_vars(style.padding.as_deref()?, vars);
            Some(css::sides(&v, EM)[0])
        })
        .filter(|n| n.is_finite())
}

/// `#mainHeader` as a tab over the page's top: a box `width` wide, placed
/// by `left` and `transform: translateX()`, pulled up by a negative
/// `margin-top` so that only its foot shows, with its `padding` above and
/// beside the controls. It takes no room from the page.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeaderTab {
    /// The tab's width, in points.
    pub width: f32,
    /// `left` as a fraction of the page's width, plus points.
    pub left_fraction: f32,
    pub left: f32,
    /// `translateX()` as a fraction of the tab's width, plus points.
    pub shift_fraction: f32,
    pub shift: f32,
    /// `margin-top`: negative, how far the tab is pulled up.
    pub margin_top: f32,
    /// [top, right, bottom, left] room round the controls: the theme's,
    /// else TIDAL's own `padding: 14px 12px 10px 16px`.
    pub padding: [f32; 4],
    pub radius: CornerRadius,
    /// `position: fixed`, TIDAL's own for `#mainHeader`: `left` and its
    /// percentage are of the window, not of the page beside the sidebar.
    pub fixed: bool,
}

impl HeaderTab {
    /// The tab's box over a page `page` whose top is at `page.top()`, in a
    /// window `window` wide, for controls `content` points tall. Part of it
    /// is above the page. A fixed tab's `left` is of the window, another's
    /// of the page.
    pub fn rect(&self, page: egui::Rect, window: egui::Rect, content: f32) -> egui::Rect {
        let [top, right, bottom, left] = self.padding;
        let width = self.width.max(left + right + 1.0);
        let block = if self.fixed { window } else { page };
        let x = block.left()
            + self.left_fraction * block.width()
            + self.left
            + self.shift_fraction * width
            + self.shift;
        egui::Rect::from_min_size(
            egui::pos2(x, page.top() + self.margin_top),
            egui::vec2(width, top + content + bottom),
        )
    }

    /// Where the controls go inside the tab's box `rect`.
    pub fn content(&self, rect: egui::Rect) -> egui::Rect {
        let [top, right, bottom, left] = self.padding;
        egui::Rect::from_min_max(
            rect.min + egui::vec2(left, top),
            rect.max - egui::vec2(right, bottom),
        )
    }
}

/// The layout the theme's rules on the player bar and sidebar ask for, in a
/// window `viewport` points wide and high.
pub fn resolve(
    footer: Option<&HostOverride>,
    sidebar: Option<&HostOverride>,
    header: Option<&HostOverride>,
    main: Option<&HostOverride>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> ThemeLayout {
    let sidebar = sidebar.filter(|h| !h.hidden());
    let main = main.filter(|h| !h.hidden());
    let main_reach = main.map_or(0.0, |h| main_reach(&h.style, vars, viewport));
    ThemeLayout {
        player_bar: footer
            .filter(|h| !h.hidden())
            .and_then(|h| player_bar(&h.style, vars, viewport)),
        sidebar: sidebar.and_then(|h| side_card(&h.style, vars, viewport)),
        sidebar_shift: sidebar.map_or(0.0, |h| side_shift(&h.style, vars, viewport)),
        main_reach,
        main_inset: main
            .filter(|_| main_reach > 0.0)
            .map_or(0.0, |h| main_inset(&h.style, vars, viewport)),
        main_min_width: main.map_or(0.0, |h| main_min_width(&h.style, vars, viewport)),
        queue_wrapper_margin: 0.0,
        main_top: main.map_or(0.0, |h| {
            let top = margins(&h.style, vars, EM, viewport)[0];
            if top.is_finite() {
                top.clamp(-MAX_FLOW, MAX_FLOW)
            } else {
                0.0
            }
        }),
        main_heights: main.map_or([None; 3], |h| main_heights(&h.style, vars, viewport)),
        header: header
            .filter(|h| !h.hidden())
            .and_then(|h| header_tab(&h.style, vars, viewport)),
        flow: Flow::default(),
        queue: None,
    }
}

/// A negative `left` on a positioned sidebar: how far it slides out, at
/// most the window's width.
fn side_shift(style: &Style, vars: &BTreeMap<String, String>, viewport: [f32; 2]) -> f32 {
    if style.position.as_deref().is_some_and(|p| {
        p.trim()
            .trim_end_matches("!important")
            .trim()
            .eq_ignore_ascii_case("static")
    }) {
        return 0.0;
    }
    len(style.left.as_deref(), vars, viewport[0], viewport)
        .filter(|l| *l < 0.0)
        .map_or(0.0, |l| (-l).min(viewport[0]).round())
}

/// `#main` pulled left by a negative `left` and kept as wide as the window
/// (`min-width` or `width` of the window's width): the page then reaches
/// that far under the sidebar. A page that is not kept that wide would leave
/// a gap on its right, which is not a layout Tidalfast draws.
fn main_reach(style: &Style, vars: &BTreeMap<String, String>, viewport: [f32; 2]) -> f32 {
    let [vw, _] = viewport;
    let fixed = style.position.as_deref().is_some_and(|p| {
        p.trim()
            .trim_end_matches("!important")
            .trim()
            .eq_ignore_ascii_case("static")
    });
    if vw <= 0.0 || fixed {
        return 0.0;
    }
    let Some(left) = len(style.left.as_deref(), vars, vw, viewport).filter(|l| *l < -0.5) else {
        return 0.0;
    };
    let spans = [style.min_width.as_deref(), style.width.as_deref()]
        .into_iter()
        .any(|w| len(w, vars, vw, viewport).is_some_and(|w| w >= vw - 1.0));
    if spans { (-left).min(vw).round() } else { 0.0 }
}

/// `#main`'s `min-width` or `width` (the larger) in points, where it is a
/// length of the window's (`100vw`) or in points; a percentage is left
/// out.
fn main_min_width(style: &Style, vars: &BTreeMap<String, String>, viewport: [f32; 2]) -> f32 {
    [style.min_width.as_deref(), style.width.as_deref()]
        .into_iter()
        .flatten()
        .filter(|w| !css::resolve_vars(w, vars).contains('%'))
        .filter_map(|w| len(Some(w), vars, f32::NAN, viewport))
        .fold(0.0_f32, f32::max)
        .clamp(0.0, 2.0 * viewport[0].max(0.0))
}

/// `#main`'s `height`, `min-height` and `max-height` in points. TIDAL's
/// window holds its 30-point title bar above the page Tidalfast's window
/// shows, so the window lengths (`100svh`) are of a window that much
/// taller. A percentage (of the content row) is left out.
fn main_heights(
    style: &Style,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> [Option<f32>; 3] {
    let tidal = [viewport[0], viewport[1] + TITLE_BAR];
    let one = |v: Option<&String>| {
        let v = v.map(|v| css::resolve_vars(v, vars))?;
        if v.contains('%') {
            return None;
        }
        len(Some(&v), vars, f32::NAN, tidal)
            .filter(|n| *n >= 0.0)
            .map(|n| n.min(2.0 * tidal[1].max(0.0)))
    };
    [
        one(style.height.as_ref()),
        one(style.min_height.as_ref()),
        one(style.max_height.as_ref()),
    ]
}

/// The play queue wrapper's left and right margins together, in points.
pub fn queue_wrapper_margin(
    wrapper: Option<&HostOverride>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> f32 {
    let [vw, _] = viewport;
    wrapper.filter(|h| !h.hidden()).map_or(0.0, |h| {
        let m = margins(&h.style, vars, EM, viewport);
        (m[1] + m[3]).clamp(-vw.max(0.0), vw.max(0.0))
    })
}

/// `#main`'s left padding (`padding-left`, else the `padding` shorthand's
/// left side), at most the window's width.
fn main_inset(style: &Style, vars: &BTreeMap<String, String>, viewport: [f32; 2]) -> f32 {
    let [vw, _] = viewport;
    let left = len(style.padding_left.as_deref(), vars, vw, viewport).or_else(|| {
        let v = css::resolve_vars(style.padding.as_deref()?, vars);
        let words = css::words(v.trim().trim_end_matches("!important").trim());
        let side = match words.len() {
            0 => return None,
            1 => words[0],
            2 | 3 => words[1],
            _ => words[3],
        };
        len(Some(side), vars, vw, viewport)
    });
    left.map_or(0.0, |l| l.clamp(0.0, vw.max(0.0)).round())
}

/// A `length` or `percentage` as (fraction, points).
fn split_len(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<(f32, f32)> {
    let v = css::resolve_vars(value?, vars);
    let v = v.trim().trim_end_matches("!important").trim();
    if let Some(pct) = v.strip_suffix('%') {
        return pct
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|n| (n / 100.0, 0.0));
    }
    let at0 = css::length(v, EM, 0.0, viewport).filter(|n| n.is_finite())?;
    let at100 = css::length(v, EM, 100.0, viewport).filter(|n| n.is_finite())?;
    Some(((at100 - at0) / 100.0, at0))
}

fn translate_x_split(
    transform: &str,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<(f32, f32)> {
    let lower = transform.to_ascii_lowercase();
    let mut rest = lower.as_str();
    let mut frac = 0.0;
    let mut px = 0.0;
    let mut found = false;
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .trim()
            .rsplit([' ', ')'])
            .next()
            .unwrap_or("")
            .trim();
        let Some(close) = css::matching_paren(rest, open) else {
            break;
        };
        let inner = &rest[open + 1..close];
        let x_arg = match name {
            "translatex" => Some(inner.trim()),
            "translate" | "translate3d" => css::split_top_iter(inner, ',').next().map(str::trim),
            _ => None,
        };
        if let Some((f, p)) = x_arg.and_then(|arg| split_len(Some(arg), vars, viewport)) {
            frac += f;
            px += p;
            found = true;
        }
        rest = &rest[close + 1..];
    }
    found.then_some((frac, px))
}

/// The tab a negative `margin-top` and a `width` under the window's make of
/// `#mainHeader`. A header pulled up without a width of its own is not a
/// tab Tidalfast draws (it would hide the controls for good).
fn header_tab(
    style: &Style,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<HeaderTab> {
    let [vw, _] = viewport;
    let margin_top = len(style.margin_top.as_deref(), vars, vw, viewport)?;
    if margin_top > -0.5 {
        return None;
    }
    let width = len(style.width.as_deref(), vars, vw, viewport)?;
    if !(1.0..vw).contains(&width) {
        return None;
    }
    let (left_fraction, left) = if offsets_apply(style) || style.position.is_some() {
        split_len(style.left.as_deref(), vars, viewport).unwrap_or_default()
    } else {
        (0.0, 0.0)
    };
    let (shift_fraction, shift) = style
        .transform
        .as_deref()
        .map(|t| css::resolve_vars(t, vars))
        .and_then(|t| translate_x_split(&t, vars, viewport))
        .unwrap_or_default();
    let side = |v: Option<&String>| {
        v.and_then(|v| css::length(&css::resolve_vars(v, vars), EM, 0.0, viewport))
            .filter(|n| n.is_finite())
    };
    // TIDAL 2.47.0's `._header_3fe665f { padding: 14px
    // var(--market-core-metrics-spacing-150) 10px
    // var(--market-core-metrics-spacing-200) }`: 14 12 10 16.
    super::plugin_dom::layout_read();
    let base = style
        .padding
        .as_deref()
        .map_or([HEADER_PADDING_TOP, 12.0, 10.0, 16.0], |v| {
            css::sides(&css::resolve_vars(v, vars), EM)
        });
    let padding = [
        side(style.padding_top.as_ref()).unwrap_or(base[0]),
        side(style.padding_right.as_ref()).unwrap_or(base[1]),
        side(style.padding_bottom.as_ref()).unwrap_or(base[2]),
        side(style.padding_left.as_ref()).unwrap_or(base[3]),
    ]
    .map(|n| n.clamp(0.0, 200.0));
    Some(HeaderTab {
        width,
        left_fraction: left_fraction.clamp(-1.0, 2.0),
        left: left.clamp(-vw, vw),
        shift_fraction: shift_fraction.clamp(-1.0, 1.0),
        shift: shift.clamp(-vw, vw),
        margin_top: margin_top.max(-400.0),
        padding,
        radius: radii(style.border_radius.as_deref(), vars, viewport),
        fixed: style.position.as_deref().is_none_or(|p| {
            p.trim()
                .trim_end_matches("!important")
                .trim()
                .eq_ignore_ascii_case("fixed")
        }),
    })
}

fn len(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    reference: f32,
    viewport: [f32; 2],
) -> Option<f32> {
    len_em(value, vars, EM, reference, viewport)
}

/// [`len`] on a box whose words are `em` points.
fn len_em(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    em: f32,
    reference: f32,
    viewport: [f32; 2],
) -> Option<f32> {
    let v = css::resolve_vars(value?, vars);
    css::length(&v, em, reference, viewport).filter(|n| n.is_finite())
}

/// `position` lets `top`/`bottom` move the box (TIDAL's bar and sidebar
/// are positioned; `static` and `relative` keep them in place).
fn offsets_apply(style: &Style) -> bool {
    !style.position.as_deref().is_some_and(|p| {
        let p = p.trim().trim_end_matches("!important").trim();
        p.eq_ignore_ascii_case("static") || p.eq_ignore_ascii_case("relative")
    })
}

fn gap(n: f32) -> i8 {
    n.clamp(0.0, MAX_GAP).round() as i8
}

fn horizontal_margins(
    style: &Style,
    vars: &BTreeMap<String, String>,
    vw: f32,
    viewport: [f32; 2],
) -> (f32, f32) {
    let (mut left, mut right) = (0.0f32, 0.0f32);
    if let Some(raw) = style.margin.as_deref() {
        let resolved = css::resolve_vars(raw, vars);
        let cleaned = resolved.trim().trim_end_matches("!important").trim();
        let vals: Vec<f32> = css::words_iter(cleaned)
            .map(|w| {
                css::length(w, EM, vw, viewport)
                    .filter(|n| n.is_finite())
                    .unwrap_or(0.0)
                    .max(0.0)
            })
            .collect();
        match vals.as_slice() {
            [a] => {
                left = *a;
                right = *a;
            }
            [_, h] => {
                left = *h;
                right = *h;
            }
            [_, h, _] => {
                left = *h;
                right = *h;
            }
            [_, r, _, l, ..] => {
                right = *r;
                left = *l;
            }
            [] => {}
        }
    }
    if let Some(ml) = len(style.margin_left.as_deref(), vars, vw, viewport) {
        left = ml.max(0.0);
    }
    if let Some(mr) = len(style.margin_right.as_deref(), vars, vw, viewport) {
        right = mr.max(0.0);
    }
    (left, right)
}

fn player_bar(
    style: &Style,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<Floating> {
    let [vw, _] = viewport;
    if vw <= 0.0 {
        return None;
    }
    let mut width = len(style.width.as_deref(), vars, vw, viewport).unwrap_or(vw);
    if let Some(max) = len(style.max_width.as_deref(), vars, vw, viewport) {
        width = width.min(max);
    }
    if let Some(min) = len(style.min_width.as_deref(), vars, vw, viewport) {
        width = width.max(min);
    }
    let side = ((vw - width) / 2.0).max(0.0);
    let (left, right) = if side < 0.5 {
        horizontal_margins(style, vars, vw, viewport)
    } else {
        (side, side)
    };
    // Down, the bar's window lengths and `%` are of TIDAL's window, 30
    // taller than the page Tidalfast's shows (Lunallena's `bottom: 2vh`).
    let tidal = [vw, viewport[1] + TITLE_BAR];
    let bottom = if offsets_apply(style) {
        len(style.bottom.as_deref(), vars, tidal[1], tidal).unwrap_or(0.0)
    } else {
        0.0
    };
    let radius = radii(style.border_radius.as_deref(), vars, viewport);
    if left < 0.5 && right < 0.5 && bottom < 0.5 && radius == CornerRadius::ZERO {
        return None;
    }
    Some(Floating {
        gaps: Margin {
            left: gap(left),
            right: gap(right),
            top: 0,
            bottom: gap(bottom),
        },
        radius,
        shadow: shadow(style.box_shadow.as_deref(), vars, viewport).unwrap_or_default(),
        height: len(style.height.as_deref(), vars, tidal[1], tidal).filter(|h| *h > 0.0),
    })
}

fn side_card(
    style: &Style,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<Floating> {
    // Window lengths (`76vh`) are of TIDAL's window, which holds its
    // 30-point title bar above the page Tidalfast's window shows; a
    // percentage is of the content row, Tidalfast's window.
    let tidal = [viewport[0], viewport[1] + TITLE_BAR];
    let top = if offsets_apply(style) {
        len(style.top.as_deref(), vars, viewport[1], tidal).unwrap_or(0.0)
    } else {
        0.0
    };
    let radius = radii(style.border_radius.as_deref(), vars, viewport);
    if top < 0.5 && radius == CornerRadius::ZERO {
        return None;
    }
    // Themes shorten the box (`height: 76vh`, `calc(100% - ...)`) to end
    // above TIDAL's floating bar: `%` of TIDAL's content row, the window
    // less its title bar ([`Floating::fitted`]), which is Tidalfast's
    // whole window: it shows TIDAL's page from the title bar's foot down
    // (see [`Flow::row`]). Without a height, a card as far off the bottom
    // as the top.
    let height =
        len(style.height.as_deref(), vars, viewport[1].max(0.0), tidal).filter(|h| *h > 0.0);
    let top = gap(top);
    Some(Floating {
        gaps: Margin {
            left: 0,
            right: 0,
            top,
            bottom: top,
        },
        radius,
        shadow: shadow(style.box_shadow.as_deref(), vars, viewport).unwrap_or_default(),
        height,
    })
}

/// `border-radius` with one to four corners (`0 20px 20px 0`); the
/// elliptical part after `/` is left out.
pub fn radii(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> CornerRadius {
    let Some(value) = value else {
        return CornerRadius::ZERO;
    };
    let v = css::resolve_vars(value, vars);
    let v = v.trim().trim_end_matches("!important").trim();
    let v = v.split('/').next().unwrap_or_default();
    let corners: Vec<u8> = css::words(v)
        .into_iter()
        .map(|w| {
            css::length(w, EM, 0.0, viewport)
                .filter(|n| n.is_finite())
                .map_or(0, |n| n.clamp(0.0, 255.0).round() as u8)
        })
        .collect();
    let (nw, ne, se, sw) = match corners.as_slice() {
        [a] => (*a, *a, *a, *a),
        [a, b] => (*a, *b, *a, *b),
        [a, b, c] => (*a, *b, *c, *b),
        [a, b, c, d, ..] => (*a, *b, *c, *d),
        [] => return CornerRadius::ZERO,
    };
    CornerRadius { nw, ne, se, sw }
}

/// One parsed CSS `box-shadow` layer with full floating-point offsets, blur,
/// and spread (no 160 px inset blur cap or `i8`/`u8` truncation).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxShadowLayer {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color32,
    pub inset: bool,
}

impl BoxShadowLayer {
    /// As egui has shadows, in whole points and no wider than those reach.
    pub fn shadow(&self) -> Shadow {
        Shadow {
            offset: [
                self.offset_x.clamp(-64.0, 64.0).round() as i8,
                self.offset_y.clamp(-64.0, 64.0).round() as i8,
            ],
            blur: self.blur.clamp(0.0, 96.0).round() as u8,
            spread: self.spread.clamp(0.0, 64.0).round() as u8,
            color: self.color,
        }
    }
}

/// One parsed CSS `text-shadow` layer (offsets, blur radius, and optional
/// color; `None` falls back to the glyph's `currentColor`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextShadowLayer {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub color: Option<Color32>,
}

/// All valid layers of a CSS `box-shadow` in declaration order (CSS paints
/// the first layer on top, so callers draw in reverse order). Uses `em` as the
/// element's computed font size for `em` units.
pub fn box_shadows(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
    em: f32,
) -> Vec<BoxShadowLayer> {
    box_shadows_in(value, vars, viewport, em, Color32::from_black_alpha(128))
}

/// [`box_shadows`] of a box whose words are in `current`, the colour of a
/// layer that names none.
pub fn box_shadows_in(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
    em: f32,
    current: Color32,
) -> Vec<BoxShadowLayer> {
    let Some(raw) = value else {
        return Vec::new();
    };
    let v = css::resolve_vars(raw, vars);
    let v = v.trim().trim_end_matches("!important").trim();
    if v.is_empty() || v.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let em = if em.is_finite() && em > 0.0 { em } else { EM };
    let mut out = Vec::new();
    for layer in css::split_top(v, ',') {
        let words = css::words(layer.trim());
        if words.is_empty()
            || words
                .first()
                .is_some_and(|w| w.eq_ignore_ascii_case("none"))
        {
            continue;
        }
        let inset = words.iter().any(|w| w.eq_ignore_ascii_case("inset"));
        let mut lengths = Vec::new();
        let mut color = None;
        for w in &words {
            if w.eq_ignore_ascii_case("inset") {
                continue;
            }
            if let Some(n) = css::length(w, em, 0.0, viewport).filter(|n| n.is_finite()) {
                lengths.push(n);
            } else if let Some(c) = css::color(w) {
                color = Some(c);
            }
        }
        if lengths.len() < 2 || lengths.len() > 4 {
            continue;
        }
        // Negative blur radius is invalid per CSS Backgrounds Level 3.
        if lengths.get(2).is_some_and(|&b| b < 0.0) {
            continue;
        }
        let color = color.unwrap_or(current);
        if color.a() == 0 {
            continue;
        }
        out.push(BoxShadowLayer {
            offset_x: lengths[0],
            offset_y: lengths[1],
            blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
            spread: lengths.get(3).copied().unwrap_or(0.0),
            color,
            inset,
        });
    }
    out
}

/// All valid layers of a CSS `text-shadow` in declaration order (first on top).
pub fn text_shadows(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
    em: f32,
) -> Vec<TextShadowLayer> {
    let Some(raw) = value else {
        return Vec::new();
    };
    let v = css::resolve_vars(raw, vars);
    let v = v.trim().trim_end_matches("!important").trim();
    if v.is_empty() || v.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let em = if em.is_finite() && em > 0.0 { em } else { EM };
    let mut out = Vec::new();
    for layer in css::split_top(v, ',') {
        let words = css::words(layer.trim());
        if words.is_empty()
            || words
                .first()
                .is_some_and(|w| w.eq_ignore_ascii_case("none"))
        {
            continue;
        }
        let mut lengths = Vec::new();
        let mut color = None;
        for w in &words {
            if let Some(n) = css::length(w, em, 0.0, viewport).filter(|n| n.is_finite()) {
                lengths.push(n);
            } else if let Some(c) = css::color(w) {
                color = Some(c);
            }
        }
        if lengths.len() < 2 || lengths.len() > 3 {
            continue;
        }
        if lengths.get(2).is_some_and(|&b| b < 0.0) {
            continue;
        }
        if color.is_some_and(|c| c.a() == 0) {
            continue;
        }
        out.push(TextShadowLayer {
            offset_x: lengths[0],
            offset_y: lengths[1],
            blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
            color,
        });
    }
    out
}

/// The first outer layer of a `box-shadow`.
pub fn shadow(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<Shadow> {
    let layers = box_shadows(value, vars, viewport, EM);
    Some(layers.iter().find(|l| !l.inset)?.shadow())
}

/// The first `inset` layer of a `box-shadow`: the glow a box casts inward
/// from its edges (colour, blur, spread). `None` without one.
pub fn inset_shadow(
    value: Option<&str>,
    vars: &BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<(Color32, f32, f32)> {
    let layer = box_shadows(value, vars, viewport, EM)
        .into_iter()
        .find(|l| l.inset)?;
    Some((layer.color, layer.blur, layer.spread.max(0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(css: &[(&str, &str)]) -> Style {
        let mut s = Style::default();
        for (k, v) in css {
            let v = Some((*v).to_string());
            match *k {
                "position" => s.position = v,
                "bottom" => s.bottom = v,
                "top" => s.top = v,
                "width" => s.width = v,
                "max-width" => s.max_width = v,
                "min-width" => s.min_width = v,
                "border-radius" => s.border_radius = v,
                "box-shadow" => s.box_shadow = v,
                "height" => s.height = v,
                "display" => s.display = v,
                "left" => s.left = v,
                "transform" => s.transform = v,
                "margin-top" => s.margin_top = v,
                "padding-top" => s.padding_top = v,
                "padding-left" => s.padding_left = v,
                "padding" => s.padding = v,
                "padding-right" => s.padding_right = v,
                _ => panic!("{k}"),
            }
        }
        s
    }

    fn host(css: &[(&str, &str)]) -> HostOverride {
        HostOverride {
            style: style(css),
            ..HostOverride::default()
        }
    }

    const VIEW: [f32; 2] = [1400.0, 900.0];

    #[test]
    fn no_theme_and_colour_only_themes_leave_the_shell_alone() {
        let vars = BTreeMap::new();
        assert!(resolve(None, None, None, None, &vars, VIEW).is_empty());
        let colours = HostOverride {
            style: Style {
                background_color: Some("#101018".into()),
                border: Some("solid 1px red".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        assert!(resolve(Some(&colours), Some(&colours), None, None, &vars, VIEW).is_empty());
        // Synthwave's `* { border-radius: 0; box-shadow: none }`.
        let square = host(&[("border-radius", "0"), ("box-shadow", "none")]);
        assert!(resolve(Some(&square), Some(&square), None, None, &vars, VIEW).is_empty());
        // A full-width bar stays put.
        let full = host(&[("width", "100vw"), ("bottom", "0")]);
        assert!(resolve(Some(&full), None, None, None, &vars, VIEW).is_empty());
    }

    /// Lunallena (and Snusehunden's header): `#mainHeader` 30vw wide,
    /// centred by `left: 50%; translateX(-50%)`, pulled up by `margin-top`
    /// under its padding, a tab whose `:hover` rule pulls it less far; the
    /// sidebar slid out by `left: -47px`.
    #[test]
    fn lunallena_lifts_the_header_into_a_tab_and_slides_the_sidebar_out() {
        let vars = BTreeMap::new();
        let header = |margin: &str| {
            host(&[
                ("margin-top", margin),
                ("width", "30vw"),
                ("left", "50%"),
                ("transform", "translateX(-50%)"),
                ("border-radius", "0 0 20px 20px"),
                ("padding-top", "45px"),
                ("padding-left", "20px"),
                ("padding-right", "20px"),
            ])
        };
        let side = host(&[("left", "-47px"), ("top", "2vh")]);
        let l = resolve(None, Some(&side), Some(&header("-80px")), None, &vars, VIEW);
        assert_eq!(l.sidebar_shift, 47.0);
        let tab = l.header.expect("the header is a tab");
        assert!((tab.width - 0.3 * VIEW[0]).abs() < 0.01);
        assert_eq!((tab.left_fraction, tab.shift_fraction), (0.5, -0.5));
        assert_eq!(tab.margin_top, -80.0);
        // TIDAL's own bottom padding, 10, under the theme's sides.
        assert_eq!(tab.padding, [45.0, 20.0, 10.0, 20.0]);
        assert!(tab.fixed, "TIDAL's `position: fixed`");
        let page = egui::Rect::from_min_size(egui::pos2(240.0, 40.0), egui::vec2(1000.0, 700.0));
        let window = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1400.0, 740.0));
        let rect = tab.rect(page, window, HEADER_BAR_HEIGHT);
        assert_eq!(
            rect.center().x,
            window.center().x,
            "centred on the window (fixed)"
        );
        assert_eq!(rect.top(), page.top() - 80.0);
        // 45 + 32 + 10 - 80: only the tab's foot shows until the pointer
        // is on it.
        assert_eq!(rect.bottom() - page.top(), 7.0);
        assert_eq!(tab.content(rect).width(), rect.width() - 40.0);
        // Its `:hover` rule pulls it less far up: the controls show.
        let hovered = resolve(None, None, Some(&header("-30px")), None, &vars, VIEW);
        assert_eq!(
            hovered
                .header
                .unwrap()
                .rect(page, window, HEADER_BAR_HEIGHT)
                .bottom()
                - page.top(),
            57.0
        );
        // A theme's own `position` other than fixed: of the page.
        let mut placed = header("-80px");
        placed.style.position = Some("absolute".into());
        let own = resolve(None, None, Some(&placed), None, &vars, VIEW)
            .header
            .unwrap();
        assert_eq!(
            own.rect(page, window, HEADER_BAR_HEIGHT).center().x,
            page.center().x
        );
        // Pulled up without a width of its own, or not pulled up: no tab.
        let plain = host(&[("margin-top", "-60px")]);
        assert!(
            resolve(None, None, Some(&plain), None, &vars, VIEW)
                .header
                .is_none()
        );
        let down = host(&[("margin-top", "10px"), ("width", "30vw")]);
        assert!(resolve(None, None, Some(&down), None, &vars, VIEW).is_empty());
        let back = host(&[("left", "0px")]);
        assert!(resolve(None, Some(&back), None, None, &vars, VIEW).is_empty());
    }

    /// Snusehunden's Tidaluna-Theme: `position: fixed; bottom: 2vh;
    /// width: 98vw; border-radius: 15px`, and a sidebar card `top: 2vh`
    /// rounded on its right.
    #[test]
    fn a_floating_bars_height_is_its_box() {
        let vars = BTreeMap::new();
        let bar = host(&[
            ("position", "fixed"),
            ("bottom", "2vh"),
            ("width", "98vw"),
            ("height", "100px"),
        ]);
        let l = resolve(Some(&bar), None, None, None, &vars, VIEW);
        assert_eq!(l.player_bar.unwrap().height_or(88.0), 100.0);
    }

    #[test]
    fn snusehunden_floats_a_rounded_bar_and_a_sidebar_card() {
        let vars = BTreeMap::new();
        let bar = host(&[
            ("position", "fixed"),
            ("bottom", "2vh"),
            ("width", "98vw"),
            ("border-radius", "15px"),
        ]);
        let side = host(&[
            ("top", "2vh"),
            ("height", "76vh"),
            ("border-radius", "0 20px 20px 0"),
        ]);
        let l = resolve(Some(&bar), Some(&side), None, None, &vars, VIEW);
        let bar = l.player_bar.unwrap();
        // `2vh` of TIDAL's window, as the card's below.
        assert_eq!(
            bar.gaps,
            Margin {
                left: 14,
                right: 14,
                top: 0,
                bottom: 19
            }
        );
        assert_eq!(bar.radius, CornerRadius::same(15));
        assert_eq!(bar.shadow, Shadow::NONE);
        assert_eq!(bar.height_or(88.0), 88.0);
        let side = l.sidebar.unwrap();
        // `2vh` of TIDAL's window, 30 taller than Tidalfast's 900.
        assert_eq!(
            side.gaps,
            Margin {
                left: 0,
                right: 0,
                top: 19,
                bottom: 19
            }
        );
        assert_eq!(
            side.radius,
            CornerRadius {
                nw: 0,
                ne: 20,
                se: 20,
                sw: 0
            }
        );
    }

    /// A sidebar card of its own height (Lunallena's visible sidebar build,
    /// `top: 2vh; height: 76vh`) is TIDAL's window lengths high, 899 of its
    /// 1183-point window (captured: 53.7 to 952.7 under the 30-point title
    /// bar), and ends that far under its top: the room left under it is
    /// not held to the 64 points a theme may move a box in by. Tidalfast
    /// took `vh` of its own window, 30 shorter, and held the room to 64,
    /// so the card ran about 40 points too far down.
    #[test]
    fn a_sidebar_card_of_its_own_height_ends_there() {
        let vars = BTreeMap::new();
        let side = host(&[
            ("top", "2vh"),
            ("height", "76vh"),
            ("border-radius", "0 20px 20px 0"),
        ]);
        let l = resolve(None, Some(&side), None, None, &vars, [2137.0, 1153.0]);
        let card = l.sidebar.unwrap();
        assert!((card.height.unwrap() - 899.08).abs() < 0.01, "{card:?}");
        assert_eq!(card.gaps.top, 24);
        // In a 1030-point column (above the player bar).
        let fitted = card.fitted(1030.0);
        assert_eq!(fitted.gaps.bottom, 107);
    }

    /// Cotton candy's base: `width: 200%` held to `98.3vw` by `max-width`
    /// and `min-width`, `bottom: 7.25px`, `border-radius: 1em`, and a glow
    /// after an inset shadow.
    #[test]
    fn cotton_candy_bar_takes_max_width_bottom_radius_and_outer_glow() {
        let vars = BTreeMap::from([("--glow".to_string(), "rgba(255, 255, 255, 0.2)".to_string())]);
        let bar = host(&[
            ("width", "200%"),
            ("max-width", "98.3vw!important"),
            ("min-width", "98.3vw!important"),
            ("bottom", "7.25px!important"),
            ("border-radius", "1em!important"),
            (
                "box-shadow",
                "inset 0px 0px 6.3em #00000010, 0px 0px 22px 5px var(--glow)",
            ),
        ]);
        let b = resolve(Some(&bar), None, None, None, &vars, VIEW)
            .player_bar
            .unwrap();
        assert_eq!(
            b.gaps,
            Margin {
                left: 12,
                right: 12,
                top: 0,
                bottom: 7
            }
        );
        // `1em` on TIDAL's 14-point bar (TIDAL 2.46.0 rounds it 14 px).
        assert_eq!(b.radius, CornerRadius::same(14));
        assert_eq!(b.shadow.blur, 22);
        assert_eq!(b.shadow.spread, 5);
        assert_eq!(
            b.shadow.color,
            Color32::from_rgba_unmultiplied(255, 255, 255, 51)
        );
    }

    #[test]
    fn hidden_static_and_huge_values_are_bounded() {
        let vars = BTreeMap::new();
        let hidden = host(&[("display", "none"), ("bottom", "20px")]);
        assert!(resolve(Some(&hidden), None, None, None, &vars, VIEW).is_empty());
        let relative = host(&[("position", "relative"), ("bottom", "20px")]);
        assert!(resolve(Some(&relative), None, None, None, &vars, VIEW).is_empty());
        let far = host(&[("bottom", "50vh"), ("width", "10vw")]);
        let b = resolve(Some(&far), None, None, None, &vars, VIEW)
            .player_bar
            .unwrap();
        assert_eq!(b.gaps.bottom, MAX_GAP as i8);
        assert_eq!(b.gaps.left, MAX_GAP as i8);
    }

    /// Lunallena's `#main { left: calc(var(--sidebarWidth) * -1);
    /// min-width: 100vw }` (the variable already worked out): the page
    /// reaches under the sidebar by that much. Pulled left but not kept as
    /// wide as the window, pushed right, or `static`: it stays beside it.
    /// Down, a shell box's window lengths are of TIDAL's window, which
    /// holds its 30-point title bar above the page Tidalfast's window shows:
    /// Lunallena macOS's sidebar `margin-top: 5vh` is 59.2 in TIDAL's
    /// 1183-point window, where Tidalfast's 1153 made it 57.7. Here 10vh of
    /// a 900-point window: 93.
    #[test]
    fn the_shells_window_lengths_down_are_of_tidals_window() {
        let vars = BTreeMap::new();
        let sidebar = host(&[("margin-top", "10vh")]);
        let header = host(&[("padding-top", "calc(14px + 2vh)")]);
        let f = flow(
            FlowHosts {
                sidebar: Some(&sidebar),
                header: Some(&header),
                ..FlowHosts::default()
            },
            &vars,
            VIEW,
        );
        assert!((f.sidebar - 93.0).abs() < 0.01, "{}", f.sidebar);
        assert!((f.header - 18.6).abs() < 0.01, "{}", f.header);
    }

    #[test]
    fn a_page_pulled_left_and_kept_window_wide_reaches_under_the_sidebar() {
        let vars = BTreeMap::new();
        let main = |css: &[(&str, &str)]| {
            resolve(None, None, None, Some(&host(css)), &vars, VIEW).main_reach
        };
        assert_eq!(main(&[("left", "-240px"), ("min-width", "100vw")]), 240.0);
        assert_eq!(
            main(&[("left", "calc(240px * -1)"), ("width", "100vw")]),
            240.0
        );
        assert_eq!(main(&[("left", "-240px")]), 0.0);
        assert_eq!(main(&[("left", "-240px"), ("min-width", "50vw")]), 0.0);
        assert_eq!(main(&[("left", "40px"), ("min-width", "100vw")]), 0.0);
        let still = [
            ("left", "-240px"),
            ("min-width", "100vw"),
            ("position", "static"),
        ];
        assert_eq!(main(&still), 0.0);
        // At most the window's width.
        assert_eq!(
            main(&[("left", "-9000px"), ("min-width", "100vw")]),
            VIEW[0]
        );
    }

    /// Lunallena's visible sidebar build pads the page that reaches under
    /// the sidebar (`#main { left: calc(var(--sidebarWidth) * -1);
    /// padding-left: 50px; min-width: 100vw }`): TIDAL starts its album 28
    /// points right of the plain build's (361, beside the card, against
    /// 333). Tidalfast read the reach only and laid the page's content under
    /// the card. A page that does not reach keeps its padding to itself.
    #[test]
    fn a_reaching_pages_left_padding_insets_its_content() {
        let vars = BTreeMap::new();
        let inset = |css: &[(&str, &str)]| {
            resolve(None, None, None, Some(&host(css)), &vars, VIEW).main_inset
        };
        let reach = [("left", "-240px"), ("min-width", "100vw")];
        assert_eq!(inset(&[reach[0], reach[1], ("padding-left", "50px")]), 50.0);
        assert_eq!(inset(&[reach[0], reach[1], ("padding", "0 0 0 2vw")]), 28.0);
        assert_eq!(inset(&reach), 0.0, "the plain build");
        assert_eq!(inset(&[("padding", "16px")]), 0.0, "no reach");
    }

    #[test]
    fn translate_y_and_header_tab_handle_nested_calc_and_translate_2d() {
        let vars = BTreeMap::new();
        let s_calc_y = Style {
            transform: Some("translateY(calc(10px + 6px))".into()),
            ..Style::default()
        };
        assert!((translate_y(&s_calc_y, &vars, VIEW) - 16.0).abs() < 1e-3);

        let s_2d = Style {
            transform: Some("translate(calc(5px + 5px), calc(20px - 4px))".into()),
            ..Style::default()
        };
        assert!((translate_y(&s_2d, &vars, VIEW) - 16.0).abs() < 1e-3);

        let tab_2d = header_tab(
            &Style {
                margin_top: Some("-40px".into()),
                width: Some("500px".into()),
                left: Some("50%".into()),
                transform: Some("translate(-50%, 0)".into()),
                ..Style::default()
            },
            &vars,
            VIEW,
        )
        .expect("header tab with 2d translate");
        assert!((tab_2d.shift_fraction - (-0.5)).abs() < 1e-4);
        assert!(tab_2d.shift.abs() < 1e-4);

        let tab_calc = header_tab(
            &Style {
                margin_top: Some("-40px".into()),
                width: Some("500px".into()),
                left: Some("50%".into()),
                transform: Some("translateX(calc(-50% + 12px))".into()),
                ..Style::default()
            },
            &vars,
            VIEW,
        )
        .expect("header tab with calc translateX");
        assert!((tab_calc.shift_fraction - (-0.5)).abs() < 1e-4);
        assert!((tab_calc.shift - 12.0).abs() < 1e-3);
    }

    #[test]
    fn box_shadows_preserves_all_layers_large_blur_em_and_signed_spread() {
        let vars = BTreeMap::new();
        // Multiple layers: outer glow with large blur + Sugarcoat-style 22em inset glow + offset inset rim.
        let raw = "0 0 180px -4px rgba(10, 20, 30, 0.5), inset 0 0 22em rgba(255, 255, 255, 0.25), inset 2px -3px 1.5em 4px #112233";
        let layers = box_shadows(Some(raw), &vars, VIEW, 14.0);
        assert_eq!(layers.len(), 3);
        assert!(!layers[0].inset);
        assert!((layers[0].blur - 180.0).abs() < 1e-3);
        assert!((layers[0].spread - (-4.0)).abs() < 1e-3);
        assert!(layers[1].inset);
        assert!(
            (layers[1].blur - 308.0).abs() < 1e-2,
            "22em at 14px must not clamp to 160px: {}",
            layers[1].blur
        );
        assert!(layers[2].inset);
        assert!((layers[2].offset_x - 2.0).abs() < 1e-3);
        assert!((layers[2].offset_y - (-3.0)).abs() < 1e-3);
        assert!((layers[2].blur - 21.0).abs() < 1e-2);
        assert!((layers[2].spread - 4.0).abs() < 1e-3);

        // Element with custom computed font size (20px) resolves em against 20px.
        let big_em = box_shadows(Some("inset 0 0 2em #fff"), &vars, VIEW, 20.0);
        assert_eq!(big_em.len(), 1);
        assert!((big_em[0].blur - 40.0).abs() < 1e-3);

        // Negative blur radius is invalid per CSS Backgrounds L3.
        assert!(box_shadows(Some("0 2px -5px #000"), &vars, VIEW, 14.0).is_empty());
    }

    #[test]
    fn text_shadows_parses_multiple_layers_and_optional_color() {
        let vars = BTreeMap::new();
        let layers = text_shadows(
            Some("0 0 8px rgba(255, 0, 128, 0.8), 1px 2px 0.5em"),
            &vars,
            VIEW,
            16.0,
        );
        assert_eq!(layers.len(), 2);
        assert!((layers[0].blur - 8.0).abs() < 1e-3);
        assert!(layers[0].color.is_some());
        assert!((layers[1].offset_x - 1.0).abs() < 1e-3);
        assert!((layers[1].offset_y - 2.0).abs() < 1e-3);
        assert!((layers[1].blur - 8.0).abs() < 1e-3);
        assert_eq!(layers[1].color, None);
        assert!(text_shadows(Some("none"), &vars, VIEW, 14.0).is_empty());
    }

    #[test]
    fn player_bar_reads_horizontal_margin_for_sharp_floating_bars() {
        let vars = BTreeMap::new();
        let style = Style {
            margin: Some("0px 20px".into()),
            bottom: Some("14px".into()),
            border_radius: Some("0px".into()),
            ..Style::default()
        };
        let fl = player_bar(&style, &vars, VIEW).expect("margin-inset floating bar");
        assert_eq!(fl.gaps.left, 20);
        assert_eq!(fl.gaps.right, 20);
        assert_eq!(fl.gaps.bottom, 14);
        assert_eq!(fl.radius, CornerRadius::ZERO);
    }
}
