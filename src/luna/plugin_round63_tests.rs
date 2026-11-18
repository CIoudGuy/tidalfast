//! Plugin round 63: what made-up plugins show the generic layer still did
//! differently from Chromium (each measured in Chromium on a page of the
//! test's own).

use super::dom::{Position, VNode};
use super::dom_tests::{finish, overlay_until, results_until, start};

fn find<'a>(n: &'a VNode, id: &str) -> Option<&'a VNode> {
    if n.attrs.iter().any(|(k, v)| k == "id" && v == id) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, id))
}

/// The node whose child is the text `text`.
fn text_parent<'a>(n: &'a VNode, text: &str) -> Option<&'a VNode> {
    if n.children.iter().any(|c| c.text.as_deref() == Some(text)) {
        return Some(n);
    }
    n.children.iter().find_map(|c| text_parent(c, text))
}

/// A part a nested shadow tree names is a part of each tree round it that
/// `exportparts` passes it to, under its exported name ("b2: other"); the
/// rule of the outermost tree wins; a part not exported is not reached,
/// and changing `exportparts` changes what is reached. Before, `::part`
/// reached only the parts of a host's own shadow tree.
#[test]
fn exported_parts_are_styled_from_trees_further_out() {
    let (luna, _host, dir) = start(
        r#"
const st = document.createElement("style");
st.textContent = `#outer63::part(lbl) { color: rgb(9, 9, 9); } #outer63::part(other) { font-weight: 700; } #outer63::part(nope) { font-style: italic; }`;
document.head.append(st);
const outer = document.createElement("div");
outer.id = "outer63";
document.body.append(outer);
const osr = outer.attachShadow({ mode: "open" });
osr.innerHTML = `<style>#inner::part(lbl) { color: rgb(5, 5, 5); }</style><div id="inner" exportparts="lbl, b2: other"></div>`;
const inner = osr.getElementById("inner");
const isr = inner.attachShadow({ mode: "open" });
isr.innerHTML = `<style>.x { color: rgb(1, 1, 1); font-weight: 100; font-style: normal; }</style><b class="x" id="l" part="lbl">a</b><b class="x" id="m" part="b2">b</b><b class="x" id="n" part="nope">c</b>`;
const cs = (id, p) => getComputedStyle(isr.getElementById(id))[p];
R.o = { lbl: cs("l", "color"), b2w: cs("m", "fontWeight"), nope: cs("n", "fontStyle") };
inner.setAttribute("exportparts", "lbl");
R.after = cs("m", "fontWeight");
R.done = true;
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| r["done"] == true);
    let o = overlay_until(&luna, 10, |o| {
        o.at("", Position::Append).any(|n| find(n, "l").is_some())
    });
    let host = o
        .at("", Position::Append)
        .find_map(|n| find(n, "outer63"))
        .cloned()
        .unwrap();
    finish(luna, dir);
    assert_eq!(
        r["o"],
        serde_json::json!({ "lbl": "rgb(9, 9, 9)", "b2w": "700", "nope": "normal" }),
        "{r}"
    );
    assert_eq!(r["after"], "100", "{r}");
    let l = find(&host, "l").unwrap();
    assert_eq!(l.style.color.as_deref(), Some("rgb(9, 9, 9)"), "{l:?}");
    let m = find(&host, "m").unwrap();
    assert_eq!(m.style.font_weight.as_deref(), Some("100"), "{m:?}");
}

/// A related target in a shadow tree is seen by each listener as its own
/// tree sees it (the host outside), and an event between two nodes of one
/// shadow tree ends at that tree's root: the host and the document do not
/// hear it, and nothing of the tree is left on the event after it. One
/// dispatched on a host from inside its own tree is not dispatched. Before,
/// listeners outside saw the inner node and heard moves inside the tree.
#[test]
fn a_related_target_is_seen_as_each_listeners_tree_sees_it() {
    let (luna, _host, dir) = start(
        r#"
const o = {};
const h = document.createElement("div");
h.id = "h";
document.body.append(h);
const sr = h.attachShadow({ mode: "open" });
sr.innerHTML = `<i id="a">a</i><i id="b">b</i>`;
const a = sr.getElementById("a");
const b = sr.getElementById("b");
const x = document.createElement("p");
x.id = "x";
document.body.append(x);
let seen = [];
const nm = (n) => (n ? n.id || n.nodeName : "null");
for (const [n, name] of [[b, "b"], [sr, "root"], [h, "host"], [document, "doc"], [x, "x"]]) n.addEventListener("mouseover", (e) => seen.push(name + ":" + nm(e.target) + "<" + nm(e.relatedTarget)));
const send = (to, rel) => {
	const e = new MouseEvent("mouseover", { bubbles: true, composed: true, relatedTarget: rel });
	to.dispatchEvent(e);
	const out = [seen.join(","), nm(e.target) + "<" + nm(e.relatedTarget)];
	seen = [];
	return out;
};
[o.within, o.withinAfter] = send(b, a);
[o.fromOutside, o.fromOutsideAfter] = send(b, x);
[o.toOutside, o.toOutsideAfter] = send(x, b);
[o.onHost] = send(h, a);
R.o = o;
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["o"].is_null());
    finish(luna, dir);
    let want = serde_json::json!({
        "within": "b:b<a,root:b<a",
        "withinAfter": "null<null",
        "fromOutside": "b:b<x,root:b<x,host:h<x,doc:h<x",
        "fromOutsideAfter": "h<x",
        "toOutside": "x:x<h,doc:x<h",
        "toOutsideAfter": "x<h",
        "onHost": "",
    });
    assert_eq!(r["o"], want, "{r}");
}

/// A slot drawn as its contents (`display: contents`) passes on what it
/// inherits: the text it shows takes the slot's colour and weight, and so
/// does an element it shows, while the slot's background and padding are
/// not drawn. Before, both were drawn with the host's colour.
#[test]
fn a_flattened_slot_passes_on_its_inherited_style() {
    let (luna, _host, dir) = start(
        r#"
const s = document.createElement("div");
s.id = "s63";
s.style.color = "rgb(3, 3, 3)";
document.body.append(s);
const sr = s.attachShadow({ mode: "open" });
sr.innerHTML = `<style>slot { color: rgb(200, 0, 0); font-weight: 700; background: rgb(0, 0, 200); padding: 9px; }</style><slot></slot>`;
s.append("slotted text");
const sp = document.createElement("span");
sp.id = "sp";
sp.textContent = "span";
s.append(sp);
R.o = { color: getComputedStyle(sp).color, weight: getComputedStyle(sp).fontWeight, slot: getComputedStyle(sr.querySelector("slot")).display };
R.done = true;
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| r["done"] == true);
    let o = overlay_until(&luna, 10, |o| {
        o.at("", Position::Append).any(|n| find(n, "sp").is_some())
    });
    let host = o
        .at("", Position::Append)
        .find_map(|n| find(n, "s63"))
        .cloned()
        .unwrap();
    finish(luna, dir);
    assert_eq!(
        r["o"],
        serde_json::json!({ "color": "rgb(200, 0, 0)", "weight": "700", "slot": "contents" }),
        "{r}"
    );
    let text = text_parent(&host, "slotted text").unwrap();
    assert_eq!(
        text.style.color.as_deref(),
        Some("rgb(200, 0, 0)"),
        "{host:?}"
    );
    assert_eq!(text.style.font_weight.as_deref(), Some("700"), "{host:?}");
    assert_eq!(text.style.background_color, None, "{host:?}");
    assert_eq!(text.style.padding, None, "{host:?}");
    let sp = find(&host, "sp").unwrap();
    assert_eq!(sp.style.color.as_deref(), Some("rgb(200, 0, 0)"), "{sp:?}");
    assert_eq!(sp.style.font_weight.as_deref(), Some("700"), "{sp:?}");
}

/// A `position: fixed` box in a shadow tree sized by `inset: 0` alone
/// covers the window, as Chromium measures it; so does one in the
/// document between two sides (`left` and `right`, no width). Before, the
/// box in the shadow tree measured 0 by 0 (the walk up stopped at the
/// shadow root) and `inset` gave no size (album-editions' backdrop).
#[test]
fn a_fixed_box_between_its_sides_measures_the_space_they_leave() {
    let (luna, _host, dir) = start(
        r#"
const h = document.createElement("div");
document.body.append(h);
const sr = h.attachShadow({ mode: "open" });
sr.innerHTML = `<style>.b { position: fixed; inset: 0; background: #0005; } .c { position: fixed; inset: 10px 20px; }</style><div class="b"></div><div class="c"></div>`;
const d = document.createElement("div");
d.style.cssText = "position: fixed; left: 10px; right: 20px; top: 0; height: 5px";
document.body.append(d);
const r = (e) => { const x = e.getBoundingClientRect(); return [x.left, x.top, x.width, x.height]; };
const W = innerWidth, H = innerHeight;
R.o = { b: r(sr.querySelector(".b")), c: r(sr.querySelector(".c")), d: r(d) };
R.want = { b: [0, 0, W, H], c: [20, 10, W - 40, H - 20], d: [10, 0, W - 30, 5] };
R.done = true;
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| r["done"] == true);
    finish(luna, dir);
    assert_eq!(r["o"], r["want"], "{r}");
}
