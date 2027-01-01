//! What plugins lay behind the page: elements of their own with a negative
//! `z-index`, drawn under the app's panels (radiant-lyrics' blurred cover,
//! StarryNight's stars, spinny-cover's cover).

use super::dom::{DomOverlay, Position, Style, VNode};

/// `fixed` or `absolute` for a box out of the flow.
pub fn positioned_kind(style: &Style) -> Option<&str> {
    let p = style.position.as_deref()?.trim();
    matches!(p, "absolute" | "fixed").then_some(p)
}

pub fn z_index(style: &Style) -> i64 {
    style
        .z_index
        .as_deref()
        .and_then(|z| z.trim().parse::<i64>().ok())
        .unwrap_or(0)
}

/// Whether plugin elements at `anchor`/`position` sit in `body`, or
/// directly in TIDAL's root beside its own children
/// ([`super::dom_anchors::in_root`]): their box is the window's.
pub fn window_level(anchor: &str, position: Position) -> bool {
    anchor.is_empty() || super::dom_anchors::in_root(anchor, position)
}

/// A `position: fixed` element behind the page, drawn there and not in its
/// slot.
pub fn fixed_behind(node: &VNode) -> bool {
    positioned_kind(&node.style) == Some("fixed") && z_index(&node.style) < 0
}

impl DomOverlay {
    /// Positioned body elements behind the page (negative `z-index`), and
    /// `position: fixed` ones behind it wherever they were inserted, as fixed
    /// boxes leave their parent for the viewport (radiant-lyrics' WebGL
    /// background inside `main`).
    pub fn behind(&self) -> impl Iterator<Item = &VNode> {
        self.injected
            .iter()
            .flat_map(|i| {
                let body = window_level(&i.anchor, i.position);
                i.nodes.iter().map(move |n| (body, n))
            })
            .filter(|(body, n)| {
                let placed = if *body {
                    positioned_kind(&n.style).is_some()
                } else {
                    fixed_behind(n)
                };
                placed && !n.top_layer && z_index(&n.style) < 0 && !n.style.hidden()
            })
            .map(|(_, n)| n)
    }

    /// The styles of those with a colour of their own: one that covers the
    /// window is what the page is seen on where it is cleared.
    pub fn sheets(&self) -> impl Iterator<Item = &Style> {
        self.behind()
            .map(|n| &n.style)
            .filter(|s| s.background_color.is_some())
    }

    /// Whether `new` has the same sheets in the same places. Nothing else of
    /// them matters to the app's colours.
    pub(super) fn same_sheets(&self, new: &DomOverlay) -> bool {
        fn look(s: &Style) -> [&Option<String>; 8] {
            [
                &s.background_color,
                &s.opacity,
                &s.left,
                &s.top,
                &s.right,
                &s.bottom,
                &s.width,
                &s.height,
            ]
        }
        self.sheets().map(look).eq(new.sheets().map(look))
    }
}
