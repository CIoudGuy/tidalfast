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
