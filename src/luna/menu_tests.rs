//! The context menu as plugins meet it: TIDAL's markup with its lists and
//! submenus, what plugins put in, take out and click, and one opening told
//! from the next.

use std::time::Duration;

use serde_json::{Value, json};

use super::dom::{DomEvent, DomTarget, Position, VNode};
use super::dom_anchors::{self, ContextMenu, Frame, MenuItem, SubMenu, keys};
use super::dom_tests::{finish, overlay_until, results_until, start};
use super::*;

/// A row of a song's menu, `at` points down the window, or one of a closed
/// submenu.
fn row(action: &str, label: &str, at: Option<f32>) -> MenuItem {
    MenuItem {
        action: action.into(),
        label: label.into(),
        rect: at.map(|y| [404.0, y, 232.0, 42.0]),
        ..MenuItem::default()
    }
}

/// The sample page with a song's menu open, the `id`th one: two rows, and
/// Share with its submenu closed.
fn page(id: u64) -> Frame {
    let mut share = row("share", "Share", Some(388.0));
    share.sub = Some(SubMenu {
        items: vec![
            row("copy-share-link", "Copy link", None),
            row("share-embed", "Copy embed code", None),
        ],
        ..SubMenu::default()
    });
    let mut frame = dom_anchors::sample_frame();
    frame.context_menu = Some(ContextMenu {
        id,
        rect: Some([400.0, 300.0, 240.0, 134.0]),
        items: vec![
            row("play-next", "Play next", Some(304.0)),
            row("track-radio", "Go to track radio", Some(346.0)),
            share,
        ],
        ..ContextMenu::default()
    });
    frame
}

/// The page without a menu.
fn plain() -> Frame {
    let mut frame = dom_anchors::sample_frame();
    frame.context_menu = None;
    frame
}

/// A plugin whose `body` runs beside its start, with `found(selector)`: the
/// element, once the page has it.
fn plugin_of(body: &str) -> String {
    format!(
        r##"
const found = async (sel) => {{
	for (;;) {{
		const el = document.querySelector(sel);
		if (el) return el;
		await new Promise((r) => setTimeout(r, 10));
	}}
}};
(async () => {{
{body}
}})().catch((e) => (R.threw = String(e?.stack ?? e)));
"##
    )
}

/// The first element of `nodes`, at any depth, `is` holds for.
fn within<'a>(nodes: &'a [VNode], is: &dyn Fn(&VNode) -> bool) -> Option<&'a VNode> {
    nodes
        .iter()
        .find_map(|n| is(n).then_some(n).or_else(|| within(&n.children, is)))
}

fn click(luna: &Luna, node: u64) {
    luna.dom_event(DomEvent {
        target: DomTarget::Node(node),
        kind: "click".into(),
        data: json!({ "button": 0 }),
    });
}

/// The app keeps samples of what TIDAL shows only now and then (an open
/// menu, the queue, the search field), for themes to colour. A script that
/// looks for a menu while none is open finds none, as in TIDAL: it found
/// the sample, before the real one once a menu opened, and what a plugin
/// put in it was never seen.
#[test]
fn a_script_finds_no_samples_of_the_app() {
    let (luna, _host, dir) = start(&plugin_of(
        r##"
const asked = [
	'[data-test="contextmenu"]',
	'[data-test="contextmenu-title"]',
	'[data-test="add-to-playlist"]',
	'[data-type="contextmenu-item"]',
	'[data-type="list-container__context-menu"]',
	'[role="menu"]',
	'[role="menuitem"]',
	'[class^="_contextMenu_"]',
	'[class^="_actionItem_"]',
];
const heard = [];
new MutationObserver((list) => {
	for (const r of list) for (const n of [...r.addedNodes, ...r.removedNodes]) if (n.matches?.(asked.join())) heard.push(n.outerHTML.slice(0, 80));
}).observe(document, { childList: true, subtree: true });
await found("#main");
await new Promise((r) => setTimeout(r, 50));
R.out = {
	found: asked.filter((sel) => document.querySelector(sel) !== null),
	current: await lib.ContextMenu.getCurrent(),
	walked: [...document.querySelectorAll("*")].filter((e) => e.matches(asked.join())).length,
	inside: asked.filter((sel) => document.querySelector("#main").querySelector(sel) !== null),
	heard,
};
"##,
    ));
    luna.sync_dom(dom_anchors::build(&plain()));
    let r = results_until(&luna, &dir, 15, |r| r["out"].is_object());
    assert_eq!(
        r["out"],
        json!({ "found": [], "current": null, "walked": 0, "inside": [], "heard": [] })
    );
    finish(luna, dir);
}

/// The open menu's elements are TIDAL's: its list, which is the
/// `contextMenu` Luna hands out, each row in an `li`, and the rows of a
/// submenu in the row that opens it, closed or not. Plugins look for
/// Share's "Copy link" as the menu opens; there was no such row.
#[test]
fn an_open_menu_is_built_as_tidals() {
    let (luna, _host, dir) = start(&plugin_of(
        r##"
const menu = await found('[data-test="contextmenu"]');
const list = await lib.ContextMenu.getCurrent();
const name = (e) => e.localName + (e.dataset.type ? `[${e.dataset.type}]` : "") + (e.dataset.test ? `(${e.dataset.test})` : "");
const up = (e, end) => { const p = []; for (; e && e !== end; e = e.parentElement) p.unshift(name(e)); return p.join(" > "); };
const link = document.querySelector('[data-test="copy-share-link"]');
R.out = {
	list: list === menu.querySelector("ul") && name(list),
	rows: [...list.children].map((li) => `${name(li)} > ${name(li.firstElementChild)} > ${name(li.querySelector("a, button"))}: ${li.querySelector("span").textContent}`),
	opener: [list.children[2].getAttribute("aria-haspopup"), list.children[2].getAttribute("aria-expanded")],
	sub: up(link.closest("li"), menu),
	words: link.closest("li").textContent,
	plain: [...menu.querySelectorAll('div[data-type="contextmenu-item"]')].map((e) => e.textContent),
	last: name(menu.lastElementChild),
};
"##,
    ));
    luna.sync_dom(dom_anchors::build(&page(1)));
    let r = results_until(&luna, &dir, 15, |r| r["out"].is_object());
    let rows = [
        "li[contextmenu-item] > div[contextmenu-item] > button(play-next): Play next",
        "li[contextmenu-item] > div[contextmenu-item] > a(track-radio): Go to track radio",
        "li[contextmenu-item] > div[contextmenu-item__submenu] > button(share): Share",
    ];
    let sub = "ul[list-container__context-menu] > li[contextmenu-item] > \
               div[contextmenu-item__submenu] > div > div > ul[list-container__context-menu] > \
               li[contextmenu-item]";
    assert_eq!(
        r["out"],
        json!({
            "list": "ul[list-container__context-menu]",
            "rows": rows,
            "opener": ["true", "false"],
            "sub": sub,
            "words": "Copy link",
            "plain": ["Play next", "Go to track radio", "Copy link", "Copy embed code"],
            "last": "button(context-menu-close-button)",
        })
    );
    finish(luna, dir);
}

/// A row a plugin copies from the menu goes where it was put, with its
/// words and its click: one at the end of Share's rows (the `li` copied
/// whole), one before a row inside that row's `li`, one between two rows of
/// the menu.
#[test]
fn a_plugins_copy_of_a_row_is_where_it_was_put() {
    let (luna, _host, dir) = start(&plugin_of(
        r##"
const copy = (from, words) => {
	const made = from.cloneNode(true);
	for (const b of made.querySelectorAll("button")) b.removeAttribute("data-test");
	const span = [...made.querySelectorAll("span")].find((s) => s.textContent.trim() !== "" && !s.children.length);
	span.innerText = words;
	made.querySelector("button").onclick = (e) => { R.clicked = words; e.stopPropagation(); };
	return made;
};
const link = (await found('[data-test="copy-share-link"]')).closest("li");
link.parentElement.appendChild(copy(link, "Copy a short link"));
const embed = document.querySelector('[data-test="share-embed"]').closest('div[data-type="contextmenu-item"]');
embed.parentElement.insertBefore(copy(embed, "Copy a link at this time"), embed);
const first = document.querySelector('[data-test="play-next"]').closest("li");
first.after(copy(first, "Play much later"));
"##,
    ));
    luna.sync_dom(dom_anchors::build(&page(1)));
    let share = keys::menu_item(2);
    let places = [
        (
            keys::submenu_list(&share),
            Position::Append,
            "Copy a short link",
        ),
        (
            format!("{}:li", keys::submenu_item(&share, 1)),
            Position::Prepend,
            "Copy a link at this time",
        ),
        (
            format!("{}:li", keys::menu_item(0)),
            Position::After,
            "Play much later",
        ),
    ];
    let o = overlay_until(&luna, 15, |o| {
        places.iter().all(|(key, at, _)| o.at(key, *at).count() > 0)
    });
    for (key, at, words) in &places {
        let nodes: Vec<VNode> = o.at(key, *at).cloned().collect();
        let says = |n: &VNode| n.text.as_deref() == Some(*words);
        assert!(within(&nodes, &says).is_some(), "{key}: {nodes:#?}");
        let button = within(&nodes, &|n| n.tag == "button").expect("its button");
        click(&luna, button.id);
        results_until(&luna, &dir, 10, |r| r["clicked"] == json!(words));
    }
    finish(luna, dir);
}

/// A copy of a row looks like one: TIDAL's own rules for the classes it
/// took with it (12-point semibold words 12 in, the hover fill's round
/// corners), in the colour of the app's scheme.
#[test]
fn a_copied_row_has_the_look_of_tidals() {
    let (luna, _host, dir) = start(&plugin_of(
        r##"
const row = (await found('[data-test="copy-share-link"]')).closest("li");
row.after(row.cloneNode(true));
"##,
    ));
    luna.sync_dom(dom_anchors::build(&page(1)));
    let key = format!("{}:li", keys::submenu_item(&keys::menu_item(2), 0));
    let o = overlay_until(&luna, 15, |o| o.at(&key, Position::After).count() > 0);
    let nodes: Vec<VNode> = o.at(&key, Position::After).cloned().collect();
    let of = |class: &str| {
        let has = |n: &VNode| {
            let mut attrs = n.attrs.iter();
            attrs.any(|(k, v)| k == "class" && v.contains(class))
        };
        within(&nodes, &has)
            .unwrap_or_else(|| panic!("no {class}: {nodes:#?}"))
            .style
            .clone()
    };
    let row = of("_actionItem_");
    assert_eq!(row.border_radius.as_deref(), Some("9px"));
    assert_eq!(row.margin.as_deref(), Some("0 4px"));
    let words = of("_actionTextInner_");
    assert_eq!(words.padding.as_deref(), Some("12px"));
    assert_eq!(words.font_size.as_deref(), Some("12px"));
    assert_eq!(words.font_weight.as_deref(), Some("600"));
    assert_eq!(
        words.color.as_deref(),
        Some("var(--wave-color-solid-contrast-fill)")
    );
    finish(luna, dir);
}

/// A plugin that takes the menu out of the document closes it
/// (waveform-seekbar's rows do so when they are clicked).
#[test]
fn a_menu_taken_out_by_a_plugin_closes() {
    let (luna, host, dir) = start(&plugin_of(
        r##"
const menu = await found('[data-test="contextmenu"]');
// Moved within the page it stays open.
const list = menu.querySelector("ul");
menu.appendChild(list);
await new Promise((r) => setTimeout(r, 50));
R.moved = true;
await found("#go");
menu.remove();
R.done = true;
"##,
    ));
    luna.sync_dom(dom_anchors::build(&page(1)));
    results_until(&luna, &dir, 15, |r| r["moved"] == json!(true));
    let closed = || {
        let commands = host.commands.lock().unwrap();
        commands
            .iter()
            .filter(|c| **c == HostCommand::CloseContextMenu)
            .count()
    };
    luna.sync(Duration::from_secs(10));
    assert_eq!(closed(), 0, "a moved list closes nothing");
    let mut tree = dom_anchors::build(&page(1));
    tree.nodes.push(super::dom::HostNode {
        key: "go".into(),
        tag: "div".into(),
        attrs: vec![("id".into(), "go".into())],
        ..super::dom::HostNode::default()
    });
    luna.sync_dom(tree);
    results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    luna.sync(Duration::from_secs(10));
    assert_eq!(closed(), 1);
    finish(luna, dir);
}

/// Another menu's elements are new ones, without what plugins put in the
/// last one, and every closing is told once (`contextMenu/CLOSE`): not again
/// when a plugin closed it with that action.
#[test]
fn each_opening_of_a_menu_is_another_menu() {
    let (luna, _host, dir) = start(&plugin_of(
        r##"
let closed = 0;
lib.redux.intercept("contextMenu/CLOSE", unloads, () => void closed++);
const seen = [];
const look = () => {
	const menu = document.querySelector('[data-test="contextmenu"]');
	if (menu && seen.at(-1) !== menu) {
		seen.push(menu);
		const own = document.createElement("li");
		own.className = "own";
		menu.querySelector("ul").appendChild(own);
	}
	R.out = { opened: seen.length, closed, own: document.querySelectorAll(".own").length, open: !!menu };
};
setInterval(look, 10);
document.addEventListener("keydown", () => {
	lib.redux.actions["contextMenu/CLOSE"]();
	R.said = true;
});
"##,
    ));
    let until = |out: Value| {
        results_until(&luna, &dir, 15, |r| r["out"] == out);
    };
    luna.sync_dom(dom_anchors::build(&page(1)));
    until(json!({ "opened": 1, "closed": 0, "own": 1, "open": true }));
    // Another song's menu in the next frame, with the same rows.
    luna.sync_dom(dom_anchors::build(&page(2)));
    until(json!({ "opened": 2, "closed": 1, "own": 1, "open": true }));
    luna.sync_dom(dom_anchors::build(&plain()));
    until(json!({ "opened": 2, "closed": 2, "own": 0, "open": false }));
    luna.sync_dom(dom_anchors::build(&page(3)));
    until(json!({ "opened": 3, "closed": 2, "own": 1, "open": true }));
    luna.dom_event(DomEvent {
        target: DomTarget::Host(String::new()),
        kind: "keydown".into(),
        data: json!({ "key": "x" }),
    });
    results_until(&luna, &dir, 10, |r| r["said"] == json!(true));
    luna.sync_dom(dom_anchors::build(&plain()));
    until(json!({ "opened": 3, "closed": 2, "own": 0, "open": false }));
    finish(luna, dir);
}

/// A plugin's entry says how it goes while the menu stays open: the words
/// the plugin puts in the element Luna gave it, a line for each block of
/// them, and the bar its sheet draws behind them (the downloaders'
/// `.download-button::before { width: var(--progress, 0%) }`).
#[test]
fn a_plugins_entry_shows_its_words_and_its_bar() {
    let (luna, _host, dir) = start(
        r##"
new lib.StyleTag("Bar", unloads, `
.loading { position: relative; display: inline-block; overflow: hidden; }
.loading::before { content: ""; position: absolute; top: 0; left: 0; bottom: 0; width: var(--progress, 0%); background-color: #9e46ff; z-index: -1; }
`);
const get = lib.ContextMenu.addButton(unloads);
get.text = "Download";
get.onClick(() => {
	get.elem.classList.add("loading");
	get.elem.style.setProperty("--progress", "40%");
	get.elem.innerHTML = `
		<div>Downloading 40%</div>
		<div style="font-size: 0.9em">A song &amp; more</div>`;
});
lib.ContextMenu.onMediaItem(unloads, ({ contextMenu }) => get.show(contextMenu));
document.addEventListener("keydown", () => {
	R.text = get.text;
	get.text = "Again";
	get.elem.classList.remove("loading");
});
R.ready = true;
"##,
    );
    luna.sync_dom(dom_anchors::build(&page(1)));
    results_until(&luna, &dir, 15, |r| r["ready"] == json!(true));
    luna.open_context_menu(ContextTarget::Tracks(vec!["1".into()]));
    let shows = |text: &str, progress: Option<f32>| {
        let is = |i: &ContextMenuItem| i.text == text && i.progress == progress;
        wait_until(&luna, 10, |s| s.context_menu.iter().any(is));
    };
    shows("Download", None);
    let id = luna.snapshot().context_menu[0].id;
    luna.click_context_menu(id);
    shows("Downloading 40%\nA song & more", Some(0.4));
    luna.dom_event(DomEvent {
        target: DomTarget::Host(String::new()),
        kind: "keydown".into(),
        data: json!({ "key": "x" }),
    });
    shows("Again", None);
    // The button keeps the text it was given, whatever is in its element.
    results_until(&luna, &dir, 10, |r| r["text"] == json!("Download"));
    finish(luna, dir);
}

/// A plugin that lets go of its own `unloads` set (a feature switched off
/// in its settings) takes the buttons of that set out of the menu, as
/// Luna's `addButton` does.
#[test]
fn a_menu_button_goes_with_the_unloads_it_was_added_to() {
    let (luna, _host, dir) = start(
        r##"
const own = new Set();
const kept = lib.ContextMenu.addButton(unloads);
kept.text = "Kept";
const gone = lib.ContextMenu.addButton(own);
gone.text = "Gone";
lib.ContextMenu.onMediaItem(unloads, async ({ contextMenu }) => {
	await kept.show(contextMenu);
	await gone.show(contextMenu);
	R.shown = true;
});
document.addEventListener("keydown", () => {
	for (const u of own) u();
	R.off = true;
});
R.ready = true;
"##,
    );
    luna.sync_dom(dom_anchors::build(&page(1)));
    results_until(&luna, &dir, 15, |r| r["ready"] == json!(true));
    luna.open_context_menu(ContextTarget::Tracks(vec!["1".into()]));
    let names = |s: &LunaSnapshot| -> Vec<String> {
        let shown = s.context_menu.iter().filter(|i| !i.hidden);
        shown.map(|i| i.text.clone()).collect()
    };
    wait_until(&luna, 10, |s| names(s) == ["Kept", "Gone"]);
    luna.dom_event(DomEvent {
        target: DomTarget::Host(String::new()),
        kind: "keydown".into(),
        data: json!({ "key": "x" }),
    });
    results_until(&luna, &dir, 10, |r| r["off"] == json!(true));
    wait_until(&luna, 10, |s| names(s) == ["Kept"]);
    finish(luna, dir);
}
