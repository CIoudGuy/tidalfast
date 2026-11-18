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
