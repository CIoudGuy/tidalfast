//! TIDAL's own `::before` / `::after` boxes, by the names an anchor
//! carries (`tidal_pseudo.json`, generated from TIDAL 2.47.0's pages; see
//! docs/_reference/luna-compat.md, "TIDAL's own rules").
//!
//! The names are the cascade facts' (`js/tidal_cascade.js`): the tag alone,
//! `tag.class`, `tag_module_*` (a module class whatever its hash),
//! `tag@data-test` and `tag#id`. For a name and side the table says either
//! that no element of that name had the box in TIDAL, or the box every one
//! had: each computed property that was the same on all of them and not at
//! its initial value (`width`/`height` `100%` where the box was its host's
//! size on every element). A name only some elements had the box on is
//! left out: nothing is known.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::dom::HostNode;

/// One of TIDAL's boxes: computed property name to value.
pub type PseudoBox = BTreeMap<String, String>;

/// What TIDAL draws for an element's `::before` or `::after`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TidalPseudo {
    /// TIDAL makes no such box on elements of these names.
    None,
    /// The box TIDAL makes on every element of the most specific name that
    /// has one.
    Box(&'static PseudoBox),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Side {
    None(u8),
    Box(PseudoBox),
}

#[derive(Default, Deserialize)]
struct Row {
    before: Option<Side>,
    after: Option<Side>,
}

#[derive(Deserialize)]
struct Table {
    boxes: BTreeMap<String, Row>,
    /// Names with neither box.
    bare: Vec<String>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        serde_json::from_str(include_str!("tidal_pseudo.json"))
            .expect("tidal_pseudo.json is the generator's JSON")
    })
}

/// A module class's name for the facts, `_name_` of `_name_<hash>`
/// (`_title_f46b277`, `_button_wl3o7_17`).
fn module_of(class: &str) -> Option<&str> {
    let rest = class.strip_prefix('_')?;
    let mut parts = rest.splitn(3, '_');
    let name = parts.next()?;
    let hash = parts.next()?;
    let ok = !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric())
        && (5..=8).contains(&hash.len())
        && hash
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
        && parts
            .next()
            .is_none_or(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    ok.then(|| &class[..name.len() + 2])
}

/// The facts' names for `node`, most specific first: id, `data-test`, each
/// exact class, each module, the tag.
fn names(node: &HostNode) -> Vec<String> {
    let attr = |n: &str| {
        node.attrs
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.as_str())
    };
    let tag = node.tag.as_ref();
    let mut out = Vec::new();
    if let Some(id) = attr("id").filter(|v| !v.is_empty()) {
        out.push(format!("{tag}#{id}"));
    }
    if let Some(test) = attr("data-test").filter(|v| !v.is_empty()) {
        out.push(format!("{tag}@{test}"));
    }
    let classes: Vec<&str> = attr("class").unwrap_or("").split_whitespace().collect();
    out.extend(classes.iter().map(|c| format!("{tag}.{c}")));
    out.extend(
        classes
            .iter()
            .filter_map(|c| module_of(c))
            .map(|m| format!("{tag}{m}*")),
    );
    out.push(tag.to_string());
    out
}

/// TIDAL's own `::before` (`after` false) or `::after` box for the anchor
/// `node`: the box of its most specific name that has one, else `None`
/// where a name says TIDAL makes none; `Option::None` where nothing was
/// measured.
pub fn of(node: &HostNode, after: bool) -> Option<TidalPseudo> {
    let t = table();
    let mut none = false;
    for name in names(node) {
        if let Some(row) = t.boxes.get(&name) {
            match if after { &row.after } else { &row.before } {
                Some(Side::Box(b)) => return Some(TidalPseudo::Box(b)),
                // 0: no element of that name had the box.
                Some(Side::None(0)) => none = true,
                Some(Side::None(_)) | None => {}
            }
        } else if t.bare.binary_search(&name).is_ok() {
            none = true;
        }
    }
    none.then_some(TidalPseudo::None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luna::dom_anchors;

    fn node(tree: &crate::luna::dom::HostTree, key: &str) -> HostNode {
        tree.nodes
            .iter()
            .find(|n| n.key == key)
            .unwrap_or_else(|| panic!("no anchor {key}"))
            .clone()
    }

    /// TIDAL 2.47.0 (measured): the player bar's `#footerPlayer` is drawn
    /// by its `::after`, a frosted fill the size of the bar, over a shade
    /// that reaches above it (its `::before`, 80 px up, behind the bar);
    /// the sidebar's row labels have neither box; a name nothing was
    /// measured for says nothing.
    #[test]
    fn tidals_own_boxes_by_an_anchors_names() {
        let tree = dom_anchors::build(&dom_anchors::sample_frame());
        let bar = node(&tree, dom_anchors::keys::FOOTER);
        let Some(TidalPseudo::Box(b)) = of(&bar, true) else {
            panic!("no ::after for the player bar: {:?}", of(&bar, true));
        };
        assert_eq!(b.get("position").map(String::as_str), Some("absolute"));
        assert_eq!(b.get("width").map(String::as_str), Some("100%"));
        assert_eq!(b.get("height").map(String::as_str), Some("100%"));
        assert!(b.contains_key("background-color") && b.contains_key("backdrop-filter"));
        let Some(TidalPseudo::Box(shade)) = of(&bar, false) else {
            panic!("no ::before for the player bar");
        };
        assert_eq!(shade.get("top").map(String::as_str), Some("-80px"));
        assert_eq!(shade.get("z-index").map(String::as_str), Some("-1"));
        let label = node(
            &tree,
            &dom_anchors::keys::sidebar_item_label("sidebar-music"),
        );
        assert_eq!(of(&label, false), Some(TidalPseudo::None));
        assert_eq!(of(&label, true), Some(TidalPseudo::None));
        let made_up = HostNode {
            tag: "marquee".into(),
            attrs: vec![("class".into(), "_madeUp_1234567".into())],
            ..bar
        };
        assert_eq!(of(&made_up, true), None);
    }

    #[test]
    fn module_names_are_the_facts() {
        assert_eq!(module_of("_title_f46b277"), Some("_title_"));
        assert_eq!(module_of("_button_wl3o7_17"), Some("_button_"));
        assert_eq!(module_of("nowPlayingVisible"), None);
        assert_eq!(module_of("_a_b"), None);
    }
}
