//! Menus drawn with what plugins put in them, as the app opens them: a
//! right-click, the popup, its submenus and its rows' clicks.

use egui::{Color32, Event, PointerButton, Pos2};

use super::*;
use crate::luna::dom::{Injected, Style, VNode};
use crate::theme::Palette;
use crate::ui::widgets;

/// A page with something to right-click, at the window's top left.
struct Page {
    ctx: egui::Context,
    time: f64,
    shapes: Vec<egui::epaint::ClippedShape>,
}

impl Page {
    fn new(overlay: DomOverlay) -> Self {
        test_overlay(None);
        test_overlay(Some(overlay));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        Self {
            ctx,
            time: 0.0,
            shapes: Vec::new(),
        }
    }

    /// One frame with `events`, the menu's contents drawn by `rows`.
    fn frame(&mut self, events: Vec<Event>, mut rows: impl FnMut(&mut Ui)) {
        self.time += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(input, |ui| {
            let over = ui.allocate_response(vec2(60.0, 60.0), egui::Sense::click());
            widgets::show_context_menu(&over, None, Palette::dark(), |ui| {
                crate::ui::menus::fixed_width(ui, crate::ui::menus::MENU_WIDTH);
                rows(ui);
            });
            end_frame(ui.ctx());
        });
        out.textures_delta.clear();
        self.shapes = out.shapes;
    }

    fn click(&mut self, at: Pos2, button: PointerButton, mut rows: impl FnMut(&mut Ui)) {
        let press = |pressed| Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(at)], &mut rows);
        self.frame(vec![press(true)], &mut rows);
        self.frame(vec![press(false)], &mut rows);
        self.frame(Vec::new(), &mut rows);
    }

    /// Right-clicks the page, and lets the menu settle.
    fn open(&mut self, mut rows: impl FnMut(&mut Ui)) {
        self.click(pos2(20.0, 20.0), PointerButton::Secondary, &mut rows);
        self.frame(Vec::new(), &mut rows);
        assert!(self.is_open(), "the menu opened");
    }

    fn is_open(&self) -> bool {
        egui::Popup::is_any_open(&self.ctx)
    }

    fn words(&self) -> Vec<String> {
        let text = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        };
        self.shapes.iter().filter_map(text).collect()
    }

    fn fill_at(&self, at: Pos2) -> Color32 {
        test_colour_at(&self.shapes, at, Color32::BLACK)
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        test_overlay(None);
    }
}

fn overlay() -> DomOverlay {
    DomOverlay {
        version: 1,
        ..DomOverlay::default()
    }
}

fn row(ui: &mut Ui, label: &str) -> bool {
    widgets::menu_item(ui, &Palette::dark(), None, label)
}

fn node(id: u64, tag: &str, class: &str, children: Vec<VNode>) -> VNode {
    VNode {
        id,
        tag: tag.into(),
        attrs: vec![("class".into(), class.into())],
        children,
        ..VNode::default()
    }
}

/// A copy of one of the menu's rows as `words`, in an `li` of its own.
fn copied(id: u64, words: &str) -> VNode {
    let mut row = node(
        id + 1,
        "div",
        "_actionItem_e0c1e65",
        vec![VNode {
            id: id + 2,
            tag: "button".into(),
            text: Some(words.into()),
            ..VNode::default()
        }],
    );
    row.style = Style {
        height: Some("42px".into()),
        ..Style::default()
    };
    node(id, "li", "", vec![row])
}

fn box_of(key: &str) -> Rect {
    host_rect(key).unwrap_or_else(|| panic!("{key} is not drawn"))
}

/// A plugin's copy of a row lies where it was put, between two of the
/// menu's rows, and is lit under the pointer as they are; a click on it is
/// the plugin's, and leaves the menu open for what it does next.
#[test]
fn a_copied_row_lies_between_the_rows_and_lights_up() {
    let mut o = overlay();
    let mut own = copied(10, "Play much later");
    own.listens = vec!["click".into()];
    own.children[0].listens = vec!["click".into()];
    o.injected.push(Injected {
        anchor: "contextmenu:0:li".into(),
        position: Position::After,
        nodes: vec![own],
    });
    let mut page = Page::new(o);
    let rows = |ui: &mut Ui| {
        row(ui, "Play next");
        row(ui, "Add to queue");
    };
    page.open(rows);
    let (first, second) = (box_of("contextmenu:0"), box_of("contextmenu:1"));
    assert!(
        (second.top() - first.bottom() - 42.0).abs() < 1.0,
        "{first:?} {second:?}"
    );
    let words = page.words();
    let at = |w: &str| words.iter().position(|x| x == w);
    assert!(at("Play next") < at("Play much later"), "{words:?}");
    assert!(at("Play much later") < at("Add to queue"), "{words:?}");

    let own = pos2(first.right() - 12.0, first.bottom() + 21.0);
    let dark = page.fill_at(own);
    let lit = |page: &mut Page, at: Pos2| {
        page.frame(vec![Event::PointerMoved(at)], rows);
        page.frame(Vec::new(), rows);
        page.fill_at(at)
    };
    let native = lit(&mut page, pos2(own.x, first.center().y));
    assert_ne!(native, dark);
    assert_eq!(page.fill_at(own), dark, "only the one under the pointer");
    assert_eq!(lit(&mut page, own), native);
}

/// `display: none` on a row takes its room too.
#[test]
fn a_hidden_row_takes_no_room() {
    let mut o = overlay();
    let gone = crate::luna::dom::HostOverride {
        style: Style {
            display: Some("none".into()),
            ..Style::default()
        },
        ..Default::default()
    };
    o.hosts.insert("contextmenu:1:li".into(), gone.clone());
    o.hosts.insert("contextmenu:1:a".into(), gone);
    let mut page = Page::new(o);
    page.open(|ui| {
        row(ui, "Play next");
        row(ui, "Add to queue");
        row(ui, "Go to album");
    });
    let words = page.words();
    assert!(!words.contains(&"Add to queue".to_string()), "{words:?}");
    let (first, third) = (box_of("contextmenu:0"), box_of("contextmenu:2"));
    assert_eq!(third.top(), first.bottom(), "{first:?} {third:?}");
    let tree = test_sent_tree().unwrap();
    let hidden = tree.nodes.iter().find(|n| n.key == "contextmenu:1:label");
    let said = hidden.and_then(|n| n.text.as_deref());
    assert_eq!(said, Some("Add to queue"), "it stays in the document");
}

/// Every kind of row shows the words a plugin put in it (a translation,
/// uwu-ifier): the ones with an icon and the ones that open a submenu kept
/// the app's.
#[test]
fn rows_with_icons_and_submenus_show_a_plugins_words() {
    let mut o = overlay();
    for (key, words) in [
        ("contextmenu:0:label", "Teilen"),
        ("contextmenu:1:label", "Einladen"),
        ("contextmenu:2:label", "Neue Playlist"),
    ] {
        let said = crate::luna::dom::HostOverride {
            text: Some(words.into()),
            ..Default::default()
        };
        o.hosts.insert(key.into(), said);
    }
    let mut page = Page::new(o);
    page.open(|ui| {
        let palette = Palette::dark();
        widgets::menu_submenu(ui, &palette, None, "Share", |_| {});
        widgets::menu_icon_row(ui, &palette, Icon::Link, "Invite");
        crate::ui::menus::icon_row(ui, &palette, Icon::Plus, "Create new playlist", true);
    });
    let words = page.words();
    for said in ["Teilen", "Einladen", "Neue Playlist"] {
        assert!(words.contains(&said.to_string()), "{said}: {words:?}");
    }
}

/// The rows of a closed submenu are in the document, without a box; a
/// script's `click()` on one of them does what the user's would.
#[test]
fn a_script_clicks_a_row_of_a_closed_submenu() {
    let mut page = Page::new(overlay());
    let picked = std::cell::Cell::new(None);
    let clicked = std::cell::Cell::new(0);
    let rows = |ui: &mut Ui| {
        if row(ui, "Play next") {
            clicked.set(clicked.get() + 1);
        }
        widgets::menu_submenu(ui, &Palette::dark(), None, "Share", |_| {});
        let links = || {
            vec![
                (Some(Icon::Link), "Copy link"),
                (Some(Icon::Code), "Copy embed code"),
            ]
        };
        if let Some(i) = closed_submenu(ui, links) {
            picked.set(Some(i));
        }
    };
    page.open(rows);
    let tree = test_sent_tree().unwrap();
    let of = |key: &str| tree.nodes.iter().find(|n| n.key == key).cloned();
    let link = of("contextmenu:1.0:label").expect("the link's words");
    assert_eq!(link.text.as_deref(), Some("Copy link"));
    assert_eq!(link.rect, None, "closed, it has no box");
    let button = of("contextmenu:1.1:a").expect("the embed code's button");
    let test = ("data-test".into(), "share-embed".into());
    assert!(button.attrs.contains(&test), "{:?}", button.attrs);

    test_click("contextmenu:1.1:a");
    page.frame(Vec::new(), rows);
    assert_eq!(picked.get(), Some(1));
    test_click("contextmenu:0:a");
    page.frame(Vec::new(), rows);
    assert_eq!(clicked.get(), 1);
}

/// One menu after another is another menu to plugins, and one that stays
/// open is the same one.
#[test]
fn each_menu_opened_has_its_number() {
    let mut page = Page::new(overlay());
    let rows = |ui: &mut Ui| {
        row(ui, "Play next");
    };
    let number = || test_sent_tree().unwrap().menu;
    page.frame(Vec::new(), rows);
    let before = number();
    page.open(rows);
    let first = number();
    assert_ne!(first, before);
    page.frame(Vec::new(), rows);
    assert_eq!(number(), first);
    // A click beside the menu closes it.
    page.click(pos2(900.0, 700.0), PointerButton::Primary, rows);
    assert!(!page.is_open());
    page.open(rows);
    assert_ne!(number(), first);
}

/// A plugin's own entry leaves the menu open under a click, as in TIDAL: it
/// tells there how a download goes, or closes the menu itself. The app's
/// rows close it.
#[test]
fn a_click_on_a_plugins_entry_leaves_the_menu_open() {
    let mut page = Page::new(overlay());
    let rows = |ui: &mut Ui| {
        row(ui, "Play next");
        let palette = Palette::dark();
        let said = "Downloading 40%\nA song";
        crate::ui::menus::luna_menu_row(ui, &palette, said, true, None, Some(0.4), None);
    };
    page.open(rows);
    let (native, own) = (box_of("contextmenu:0"), box_of("contextmenu:1"));
    // Two lines of words are drawn as two (TIDAL: 18 points each).
    assert_eq!((native.height(), own.height()), (42.0, 60.0));
    let words = page.words();
    for line in ["Downloading 40%", "A song"] {
        assert!(words.contains(&line.to_string()), "{words:?}");
    }
    let bar = |x: f32| page.fill_at(pos2(own.left() + own.width() * x, own.top() + 4.0));
    assert_eq!(bar(0.3), bar(0.38));
    assert_ne!(bar(0.38), bar(0.42), "the bar ends at 40 %");

    page.click(own.center(), PointerButton::Primary, rows);
    assert!(page.is_open(), "a plugin's entry");
    page.click(native.center(), PointerButton::Primary, rows);
    assert!(!page.is_open(), "the app's");
}

/// A click on a plugin's copy of a row, in the menu or in its submenu, is
/// the plugin's: it leaves the menu open, as in TIDAL, whose own rows close
/// it.
#[test]
fn a_click_on_a_copied_row_leaves_the_menu_open() {
    for (after, depth) in [("contextmenu:0:li", 0), ("contextmenu:1.0:li", 1)] {
        let mut o = overlay();
        let mut own = copied(10, "Copy another link");
        own.listens = vec!["click".into()];
        own.children[0].listens = vec!["click".into()];
        o.injected.push(Injected {
            anchor: after.into(),
            position: Position::After,
            nodes: vec![own],
        });
        let mut page = Page::new(o);
        let rows = |ui: &mut Ui| {
            row(ui, "Play next");
            widgets::menu_submenu(ui, &Palette::dark(), None, "Share", |ui| {
                row(ui, "Copy link");
            });
        };
        page.open(rows);
        if depth == 1 {
            page.click(
                box_of("contextmenu:1").center(),
                PointerButton::Primary,
                rows,
            );
            page.frame(Vec::new(), rows);
        }
        let over = box_of(after.trim_end_matches(":li"));
        page.click(
            pos2(over.center().x, over.bottom() + 21.0),
            PointerButton::Primary,
            rows,
        );
        assert!(page.is_open(), "{after}");
        let words = page.words();
        assert!(
            words.contains(&"Copy another link".to_string()),
            "{after}: {words:?}"
        );
        page.click(over.center(), PointerButton::Primary, rows);
        assert!(!page.is_open(), "{after}: the app's own");
    }
}

/// A script's click on a row of a menu that closed meanwhile does nothing, as
/// one on an element out of the document. It waited for the next menu, whose
/// row in that place was clicked.
#[test]
fn a_click_on_a_row_of_a_closed_menu_is_not_the_next_menus() {
    let mut page = Page::new(overlay());
    let clicked = std::cell::Cell::new(0);
    let rows = |ui: &mut Ui| {
        if row(ui, "Play next") {
            clicked.set(clicked.get() + 1);
        }
    };
    page.open(rows);
    page.click(pos2(900.0, 700.0), PointerButton::Primary, rows);
    assert!(!page.is_open());
    test_click("contextmenu:0:a");
    page.frame(Vec::new(), rows);
    page.open(rows);
    assert_eq!(clicked.get(), 0);
    test_click("contextmenu:0:a");
    page.frame(Vec::new(), rows);
    assert_eq!(clicked.get(), 1);
}

/// The menu of another song opened while one is open: both are drawn in
/// that frame, the one that closes first. The one plugins are told of is the
/// one that opened, from its first frame on. They heard of it a frame late,
/// as one more menu, and what they had put in it by then was gone.
#[test]
fn a_menu_opened_over_another_is_the_one_told_of() {
    let page = Page::new(overlay());
    let ctx = page.ctx.clone();
    let time = std::cell::Cell::new(0.0);
    let drawn = std::cell::RefCell::new(Vec::new());
    // The labels drawn, the menu's number and the label plugins are told of.
    let frame = |events: Vec<Event>| {
        time.set(time.get() + 0.1);
        drawn.borrow_mut().clear();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))),
            time: Some(time.get()),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            for label in ["First", "Second", "Third"] {
                let over = ui.allocate_response(vec2(60.0, 60.0), egui::Sense::click());
                widgets::show_context_menu(&over, None, Palette::dark(), |ui| {
                    crate::ui::menus::fixed_width(ui, crate::ui::menus::MENU_WIDTH);
                    row(ui, label);
                    drawn.borrow_mut().push(label);
                });
            }
            end_frame(ui.ctx());
        });
        out.textures_delta.clear();
        let tree = test_sent_tree().unwrap();
        let said = tree.nodes.iter().find(|n| n.key == "contextmenu:0:label");
        let said = said.and_then(|n| n.text.clone()).unwrap_or_default();
        (drawn.borrow().last().copied(), tree.menu, said)
    };
    let mut seen = vec![(None, 0, String::new())];
    // Down the page, then up: the one that closes is drawn first, or not.
    for y in [90.0, 160.0, 30.0] {
        let at = pos2(10.0, y);
        let press = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
            Vec::new(),
            Vec::new(),
        ] {
            let now = frame(events);
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        }
    }
    let first = seen[1].1;
    let menu = |label: &'static str, n: u64| (Some(label), first + n, label.to_string());
    assert_eq!(
        seen[1..],
        [menu("Second", 0), menu("Third", 1), menu("First", 2)]
    );
}

/// Hiding row 0 (`display: none`) must still run `menu_start`, list `Prepend`,
/// row-0 `Prepend`, and initialize `s.menu.hover` so injected rows before or
/// after hidden row 0 render and light up on hover.
#[test]
fn hiding_row_zero_runs_menu_start_prepend_and_sets_hover() {
    let mut o = overlay();
    let gone = crate::luna::dom::HostOverride {
        style: Style {
            display: Some("none".into()),
            ..Style::default()
        },
        ..Default::default()
    };
    o.hosts.insert("contextmenu:0:li".into(), gone.clone());
    o.hosts.insert("contextmenu:0:a".into(), gone);
    o.injected.push(Injected {
        anchor: crate::luna::dom_anchors::keys::CONTEXT_MENU.into(),
        position: Position::Prepend,
        nodes: vec![copied(10, "Menu Start Item")],
    });
    o.injected.push(Injected {
        anchor: "contextmenu:0:li".into(),
        position: Position::Prepend,
        nodes: vec![copied(20, "Before Hidden Zero")],
    });
    let mut after_zero = copied(30, "After Hidden Zero");
    after_zero.listens = vec!["click".into()];
    after_zero.children[0].listens = vec!["click".into()];
    o.injected.push(Injected {
        anchor: "contextmenu:0:li".into(),
        position: Position::After,
        nodes: vec![after_zero],
    });
    let mut page = Page::new(o);
    let rows = |ui: &mut Ui| {
        row(ui, "Play next");
        row(ui, "Add to queue");
    };
    page.open(rows);
    let words = page.words();
    assert!(!words.contains(&"Play next".to_string()), "{words:?}");
    let at = |w: &str| {
        words
            .iter()
            .position(|x| x == w)
            .unwrap_or_else(|| panic!("missing {w:?} in {words:?}"))
    };
    assert!(
        at("Menu Start Item") < at("Before Hidden Zero"),
        "{words:?}"
    );
    assert!(
        at("Before Hidden Zero") < at("After Hidden Zero"),
        "{words:?}"
    );
    assert!(at("After Hidden Zero") < at("Add to queue"), "{words:?}");

    let second = box_of("contextmenu:1");
    let own = pos2(second.right() - 12.0, second.top() - 21.0);
    let dark = page.fill_at(own);
    let lit = |page: &mut Page, at: Pos2| {
        page.frame(vec![Event::PointerMoved(at)], rows);
        page.frame(Vec::new(), rows);
        page.fill_at(at)
    };
    let native = lit(&mut page, pos2(own.x, second.center().y));
    assert_ne!(native, dark);
    assert_eq!(lit(&mut page, own), native);
}
