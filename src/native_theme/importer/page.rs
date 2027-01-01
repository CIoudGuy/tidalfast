//! TIDAL's pages as the app mirrors them, for matching a stylesheet's
//! selectors against real elements instead of guessing from their names.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

use crate::luna::dom_anchors::{
    self, CardItem, CardWords, ConfirmModal, Frame, GridCard, QueueRow, SidebarItem, Tile,
};
use crate::luna::tidal_tokens;

use super::selector::{Element, Page, Part, Specificity, State};

/// Which of TIDAL's two pages an element is on.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) enum View {
    Browse,
    NowPlaying,
}

/// One of TIDAL's own declarations.
#[derive(Clone, Debug)]
pub(super) struct StockRule {
    pub part: Part,
    pub state: State,
    pub specificity: Specificity,
    pub prop: &'static str,
    pub value: &'static str,
}

/// A page of TIDAL's with the elements a theme's look is read from.
#[derive(Debug)]
pub(super) struct RefPage {
    pub page: Page,
    /// The read elements and everything they sit in, by their anchor key.
    pub kept: HashMap<String, usize>,
    /// The kept elements in the page's order, and the others.
    pub read: Vec<usize>,
    pub unread: Vec<usize>,
    pub stock: HashMap<usize, Vec<StockRule>>,
}

/// The elements a theme's look is read from.
pub(super) const READ: &[&str] = &[
    "page",
    "main-content",
    "sidebar-content",
    "sidebar:sidebar-music",
    "sidebar:sidebar-music:label",
    "sidebar:sidebar-explore",
    "sidebar:sidebar-explore:label",
    "footer-player",
    "main-header",
    "search-input",
    "bar",
    "track-content",
    "utility-buttons",
    "list-panel",
    "queue-panel",
    "card:0",
    "card-cover-img:0",
    "card-title-text:0",
    "card-subtitle:0",
    "tile:0",
    "tile-item:0",
    "tile-text:0:title",
    "tile-text:0:subtitle",
    "contextmenu",
    "confirm-modal",
    "page-play-button",
    "page-play-button:label",
    "page-title",
    "page-data",
    "progress-indicator",
    "theme-roles:text",
    "theme-roles:secondary",
    "theme-roles:headline",
    "theme-roles:artist-name",
    "theme-roles:subheadline",
    "row:album:55:1:title-text",
    "row:album:55:1:artist:0",
    "row:album:55:1:duration-time",
    "row:album:55:2",
    "lib-row:0:title",
    "lib-row:0:subtitle",
    "lib-row:1:title",
    "footer-track-link:span",
    "footer-artist-name",
    "queue-item:next:0:title",
    "queue-item:next:0:artists",
    "queue-roles:playing",
    "contextmenu:0:label",
    "confirm-modal:title",
    "now-playing-background:scrim",
    "now-playing-background:img",
];

const TABLE: &str = include_str!("tidal_page.txt");

/// What TIDAL's page gives the token `name` where that is another token's
/// value, or one the page alone has.
pub(super) fn stock_token(name: &str) -> Option<&'static str> {
    static TOKENS: OnceLock<BTreeMap<&'static str, &'static str>> = OnceLock::new();
    TOKENS
        .get_or_init(|| {
            TABLE
                .lines()
                .filter_map(|l| l.trim_end().strip_prefix('@')?.split_once('|'))
                .collect()
        })
        .get(name)
        .copied()
        .or_else(|| tidal_tokens::link(name))
}

pub(super) fn reference(view: View, light: bool) -> &'static RefPage {
    static PAGES: [OnceLock<RefPage>; 4] = [const { OnceLock::new() }; 4];
    let at = usize::from(view == View::NowPlaying) * 2 + usize::from(light);
    PAGES[at].get_or_init(|| build(view, light))
}

fn build(view: View, light: bool) -> RefPage {
    let mut frame = match view {
        View::Browse => page_frame(),
        View::NowPlaying => now_playing_frame(),
    };
    frame.light = light;
    let mode = if light { "light" } else { "dark" };
    let mode_class = if light { "light-mode" } else { "dark-mode" };
    let mut els = vec![
        Element {
            key: "html".into(),
            tag: "html".into(),
            classes: vec![mode.into(), mode_class.into()],
            attrs: vec![
                ("class".into(), format!("{mode} {mode_class}")),
                ("data-theme".into(), mode.into()),
            ],
            ..Element::default()
        },
        Element {
            key: "body".into(),
            tag: "body".into(),
            parent: Some(0),
            ..Element::default()
        },
        Element {
            key: "wimp".into(),
            tag: "div".into(),
            id: "wimp".into(),
            attrs: vec![("id".into(), "wimp".into())],
            parent: Some(1),
            ..Element::default()
        },
    ];
    let tree = dom_anchors::build(&frame);
    let first = els.len();
    let index: HashMap<&str, usize> = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.key.as_str(), first + i))
        .collect();
    for n in &tree.nodes {
        let attrs: Vec<(String, String)> = n
            .attrs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let of = |name: &str| {
            attrs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        els.push(Element {
            key: n.key.to_string(),
            tag: n.tag.to_ascii_lowercase(),
            id: of("id"),
            classes: of("class").split_whitespace().map(String::from).collect(),
            parent: n
                .parent
                .as_deref()
                .map_or(Some(2), |p| index.get(p).copied()),
            attrs,
            ..Element::default()
        });
    }
    for i in 0..els.len() {
        if let Some(p) = els[i].parent {
            els[p].children.push(i);
        }
    }
    for i in 0..els.len() {
        els[i].siblings = match els[i].parent {
            Some(p) => els[p].children.clone(),
            None => vec![i],
        };
    }
    let mut kept = HashMap::new();
    for (i, el) in els.iter().enumerate() {
        if READ.contains(&el.key.as_str()) {
            let mut cur = Some(i);
            while let Some(c) = cur {
                kept.insert(els[c].key.clone(), c);
                cur = els[c].parent;
            }
        }
    }
    let mut stock: HashMap<usize, Vec<StockRule>> = HashMap::new();
    for line in TABLE.lines().map(str::trim_end) {
        if line.starts_with(['#', '@']) {
            continue;
        }
        let mut cols = line.splitn(5, '|');
        let (Some(key), Some(part), Some(spec), Some(prop), Some(value)) = (
            cols.next(),
            cols.next(),
            cols.next(),
            cols.next(),
            cols.next(),
        ) else {
            continue;
        };
        let key = match (key.strip_prefix("np/"), view) {
            (Some(k), View::NowPlaying) => k,
            (None, _) => key,
            _ => continue,
        };
        let Some(&el) = kept.get(key) else {
            continue;
        };
        let mut n = spec.split(',').map(|x| x.parse().unwrap_or(0));
        stock.entry(el).or_default().push(StockRule {
            part: match part {
                "before" => Part::Before,
                "after" => Part::After,
                _ => Part::Own,
            },
            state: match part {
                "own:hover" => State::Hover,
                _ => State::Rest,
            },
            specificity: std::array::from_fn(|_| n.next().unwrap_or(0)),
            prop,
            value,
        });
    }
    let is_read: HashSet<usize> = kept.values().copied().collect();
    let (read, unread) = (0..els.len()).partition(|i| is_read.contains(i));
    RefPage {
        page: Page::new(els),
        kept,
        read,
        unread,
        stock,
    }
}

/// A page with every part a theme restyles in sight: the shell, the sidebar's
/// playlists with one that plays, tiles and cards, the search dropdown, the
/// play queue, a menu and a dialog.
pub(super) fn page_frame() -> Frame {
    let mut frame = dom_anchors::sample_frame();
    frame.now_playing = None;
    frame.shell.bar_title = Some([12.0, 8.0, 60.0, 16.0]);
    frame.shell.nav_arrows = Some([256.0, 44.0, 72.0, 36.0]);
    frame.shell.search_popover = Some([500.0, 84.0, 300.0, 200.0]);
    let sidebar = &mut frame.sidebar;
    sidebar.items.push(SidebarItem {
        test: "sidebar-explore".into(),
        label: "Explore".into(),
        href: Some("/explore".into()),
        rect: Some([8.0, 86.0, 224.0, 32.0]),
        ..SidebarItem::default()
    });
    sidebar.heading = Some([24.0, 140.0, 100.0, 18.0]);
    sidebar.heading_box = Some([8.0, 122.0, 224.0, 54.0]);
    sidebar.rows = vec![
        (Some([8.0, 180.0, 224.0, 52.0]), false),
        (Some([8.0, 232.0, 224.0, 52.0]), false),
    ];
    sidebar.row_words = vec![
        ("Morning".into(), "3 items".into()),
        ("Evening".into(), "4 items".into()),
    ];
    sidebar.playing = Some(1);
    frame.queue_panel = Some((Some([930.0, 60.0, 334.0, 620.0]), false));
    frame.queue_title = Some(("Play queue".into(), Some([950.0, 76.0, 90.0, 20.0])));
    frame.queue_rows = vec![QueueRow {
        id: "next:0".into(),
        priority: "priority_none",
        title: "Song Two".into(),
        rect: Some([946.0, 120.0, 300.0, 60.0]),
        ..QueueRow::default()
    }];
    frame.modal = Some(ConfirmModal {
        rect: Some([440.0, 300.0, 400.0, 180.0]),
        title: "Remove".into(),
        body: "Remove this playlist?".into(),
        buttons: vec![("Cancel".into(), None), ("Remove".into(), None)],
        is_dialog: true,
    });
    if let Some(page) = frame.page.as_mut() {
        page.data = Some([260.0, 100.0, 1000.0, 350.0]);
        page.list_panel = Some([260.0, 470.0, 1000.0, 220.0]);
        page.tiles = vec![Tile {
            rect: Some([260.0, 100.0, 300.0, 60.0]),
            title: "Shortcut".into(),
            subtitle: "Playlist".into(),
            ..Tile::default()
        }];
        page.shelves = vec![Some([260.0, 180.0, 640.0, 260.0])];
        page.shelf_modules = vec![String::new()];
        page.shelf_headers = vec![None];
        page.cards = vec![GridCard {
            rect: Some([260.0, 180.0, 180.0, 240.0]),
            cover: Some([260.0, 180.0, 180.0, 180.0]),
            shelf: Some(0),
            item: Some(CardItem {
                id: "55".into(),
                ..CardItem::default()
            }),
            words: Some(CardWords {
                title: "Album".into(),
                subtitle: "Artist".into(),
                ..CardWords::default()
            }),
            ..GridCard::default()
        }];
    }
    frame
}

/// The same shell with the now-playing view and its lyrics open.
pub(super) fn now_playing_frame() -> Frame {
    dom_anchors::sample_frame()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line with a typo would be passed over without a word.
    #[test]
    fn every_line_of_the_table_is_read() {
        for line in TABLE.lines().filter(|l| !l.starts_with('#')) {
            if let Some(token) = line.strip_prefix('@') {
                let (name, value) = token.split_once('|').expect(line);
                assert!(name.starts_with("--") && !value.is_empty(), "{line}");
                continue;
            }
            let cols: Vec<&str> = line.splitn(5, '|').collect();
            let [key, part, specificity, prop, value] = cols[..] else {
                panic!("{line}");
            };
            let (view, key) = match key.strip_prefix("np/") {
                Some(key) => (View::NowPlaying, key),
                None => (View::Browse, key),
            };
            assert!(
                ["own", "own:hover", "before", "after"].contains(&part),
                "{line}"
            );
            let numbers = specificity.split(',').map(str::parse::<u32>);
            assert_eq!(numbers.filter(Result::is_ok).count(), 3, "{line}");
            for light in [false, true] {
                let page = reference(view, light);
                let el = page.kept.get(key).expect(line);
                let rules = &page.stock[el];
                assert!(
                    rules.iter().any(|r| (r.prop, r.value) == (prop, value)),
                    "{line}"
                );
            }
        }
    }
}
