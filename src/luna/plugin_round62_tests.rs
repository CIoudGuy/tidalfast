//! Plugin round 62: shadow trees as Chromium draws, styles and dispatches
//! them, each proved with a made-up plugin (measured in Chromium on a page
//! of the test's own).

use super::dom::{Position, VNode};
use super::dom_tests::{finish, overlay_until, results_until, start};

fn find<'a>(n: &'a VNode, id: &str) -> Option<&'a VNode> {
    if n.attrs.iter().any(|(k, v)| k == "id" && v == id) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, id))
}

fn texts(n: &VNode, out: &mut Vec<String>) {
    if let Some(t) = &n.text {
        out.push(t.clone());
    }
    for c in &n.children {
        texts(c, out);
    }
}

/// A shadow root's tree is drawn as its host's content, in tree order,
/// styled by the sheets inside it (`<style>` and adopted sheets) and not by
/// the document's: `:host` and `:host(...)` style the host, losing to the
/// document's own rules for it; `:host(.on) .x` reaches inside; a slot
/// shows the host's children it is assigned, which `::slotted(...)` styles;
/// an unassigned child is not drawn; the document's `::part(...)` styles an
/// element the tree names as a part, winning over the tree's own rule;
/// `all: initial` on the host starts its inherited properties again.
/// Before, the shadow tree was never drawn: album-editions' "Versions"
/// button never showed.
#[test]
fn a_shadow_tree_is_drawn_and_styled_as_chromium_does() {
    let (luna, _host, dir) = start(
        r#"
const doc = document.createElement("style");
doc.textContent = `.btn { color: rgb(255, 0, 0); background-color: rgb(255, 0, 0); } #h62.outer { color: rgb(1, 2, 3); } #h62::part(label) { color: rgb(9, 9, 9); } span { font-weight: 100; }`;
document.head.append(doc);
const h = document.createElement("div");
h.id = "h62";
h.className = "outer on";
const root = h.attachShadow({ mode: "open" });
const st = document.createElement("style");
st.textContent = `:host { all: initial; color-scheme: dark; color: rgb(50, 50, 50); font-family: Arial; } .btn { color: rgb(11, 12, 13); } :host(.on) .btn { background-color: rgb(4, 5, 6); } :host > .top { font-weight: 700; } div { background-color: rgb(7, 7, 7); } ::slotted(span) { color: rgb(8, 8, 8); } .lab { color: rgb(2, 2, 2); }`;
const sheet = new CSSStyleSheet();
sheet.replaceSync(".ad { font-style: italic; }");
root.adoptedStyleSheets = [sheet];
root.innerHTML = `<div class="top" id="top"><button class="btn" id="btn">Versions</button><slot></slot><b class="lab ad" id="lab" part="label">L</b></div>`;
root.prepend(st);
const kid = document.createElement("span");
kid.id = "kid";
kid.textContent = "slotted";
const lost = document.createElement("i");
lost.id = "lost";
lost.slot = "nowhere";
lost.textContent = "unassigned";
h.append(kid, lost);
document.body.append(h);
R.done = true;
"#,
    );
    results_until(&luna, &dir, 10, |r| r["done"] == true);
    let o = overlay_until(&luna, 10, |o| {
        o.at("", Position::Append).any(|n| find(n, "btn").is_some())
    });
    let host = o
        .at("", Position::Append)
        .find_map(|n| find(n, "h62"))
        .cloned()
        .unwrap();
    finish(luna, dir);
    let top = find(&host, "top").unwrap();
    let btn = find(&host, "btn").unwrap();
    let kid = find(&host, "kid").unwrap();
    let lab = find(&host, "lab").unwrap();
    let mut words = Vec::new();
    texts(&host, &mut words);
    // Drawn in tree order, the slot replaced by what it shows.
    assert_eq!(words, ["Versions", "slotted", "L"], "{host:?}");
    assert!(find(&host, "lost").is_none());
    // The document's rule for the host wins over `:host`; the shadow
    // tree's `div` rule does not reach the host.
    assert_eq!(host.style.color.as_deref(), Some("rgb(1, 2, 3)"));
    assert_eq!(host.style.display.as_deref(), Some("inline"));
    assert_eq!(host.style.font_family.as_deref(), Some("Arial"));
    assert_eq!(host.style.background_color, None);
    assert_eq!(top.style.font_weight.as_deref(), Some("700"));
    assert_eq!(top.style.background_color.as_deref(), Some("rgb(7, 7, 7)"));
    // The document's `.btn` does not reach in.
    assert_eq!(btn.style.color.as_deref(), Some("rgb(11, 12, 13)"));
    assert_eq!(btn.style.background_color.as_deref(), Some("rgb(4, 5, 6)"));
    // A slotted child keeps the document's rules and takes `::slotted`.
    assert_eq!(kid.style.color.as_deref(), Some("rgb(8, 8, 8)"));
    assert_eq!(kid.style.font_weight.as_deref(), Some("100"));
    assert_eq!(lab.style.color.as_deref(), Some("rgb(9, 9, 9)"));
    assert_eq!(lab.style.font_style.as_deref(), Some("italic"));
}

/// The shadow tree's API as Chromium answers it: `attachShadow`'s errors,
/// a closed root hidden from `shadowRoot` and from listeners outside it in
/// `composedPath()`, `getRootNode`, `isConnected`, `contains`, slots'
/// assigned nodes and `slotchange`, an event that is not `composed` staying
/// in its tree, the target as each listener's tree sees it (and as the
/// document sees it after the dispatch), `:host` in the tree's own
/// queries, and the focus seen from the document as the host.
#[test]
fn a_shadow_trees_api_answers_as_chromium_does() {
    let (luna, _host, dir) = start(
        r#"
const o = {};
const h = document.createElement("div");
h.className = "h";
document.body.append(h);
const sr = h.attachShadow({ mode: "open" });
sr.innerHTML = `<div class="in" id="a"><span class="q">x</span><slot></slot></div>`;
const light = document.createElement("span");
h.append(light);
const q = sr.querySelector(".q");
o.qsHost = String(sr.querySelector(":host"));
o.qsHostDiv = sr.querySelector(":host div")?.id;
o.qsHostChild = sr.querySelector(":host > div")?.id;
o.hostMatchesHost = h.matches(":host");
let seen = [];
h.addEventListener("x", () => seen.push("host"));
sr.addEventListener("x", (e) => seen.push("root:" + e.target.className));
const ev = new Event("x", { bubbles: true });
q.dispatchEvent(ev);
o.nonComposed = seen.join(",");
o.targetAfter = String(ev.target);
seen = [];
h.addEventListener("y", (e) => seen.push("host:" + e.target.className));
document.addEventListener("y", (e) => seen.push("doc:" + e.target.className + ":" + e.composedPath().length));
const ev2 = new Event("y", { bubbles: true, composed: true });
q.dispatchEvent(ev2);
o.composed = seen.join(",");
o.targetAfter2 = ev2.target?.className;
o.pathAfter = ev2.composedPath().length;
const h2 = document.createElement("div");
document.body.append(h2);
const c = h2.attachShadow({ mode: "closed" });
c.innerHTML = "<b>z</b>";
o.closedShadowRoot = String(h2.shadowRoot);
let p2;
h2.addEventListener("z", (e) => (p2 = e.composedPath().map((n) => n.nodeName ?? "win").join(">")));
c.querySelector("b").dispatchEvent(new Event("z", { bubbles: true, composed: true }));
o.closedPath = p2;
const err = (f) => { try { f(); return "ok"; } catch (e) { return e.name + ": " + e.message; } };
o.btn = err(() => document.createElement("button").attachShadow({ mode: "open" }));
o.twice = err(() => h.attachShadow({ mode: "open" }));
o.noMode = err(() => document.createElement("div").attachShadow({}));
o.custom = err(() => document.createElement("x-thing").attachShadow({ mode: "open" }));
o.rootNode = q.getRootNode() === sr;
o.rootComposed = q.getRootNode({ composed: true }) === document;
o.connected = q.isConnected;
o.docContains = document.contains(q);
o.assigned = sr.querySelector("slot").assignedNodes().length + "/" + light.assignedSlot?.nodeName;
let sc = 0;
sr.querySelector("slot").addEventListener("slotchange", () => sc++);
h.append(document.createElement("em"));
const inp = document.createElement("input");
sr.append(inp);
inp.focus();
o.active = (document.activeElement === h ? "host" : String(document.activeElement)) + "/" + (sr.activeElement === inp);
setTimeout(() => {
	o.slotchange = sc;
	R.o = o;
}, 50);
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["o"].is_null());
    finish(luna, dir);
    let want = serde_json::json!({
        "qsHost": "null",
        "qsHostDiv": "a",
        "qsHostChild": "a",
        "hostMatchesHost": false,
        "nonComposed": "root:q",
        "targetAfter": "null",
        "composed": "host:h,doc:h:8",
        "targetAfter2": "h",
        "pathAfter": 0,
        "closedShadowRoot": "null",
        "closedPath": "DIV>BODY>HTML>#document>win",
        "btn": "NotSupportedError: Failed to execute 'attachShadow' on 'Element': This element does not support attachShadow",
        "twice": "NotSupportedError: Failed to execute 'attachShadow' on 'Element': Shadow root cannot be created on a host which already hosts a shadow tree.",
        "noMode": "TypeError: Failed to execute 'attachShadow' on 'Element': Failed to read the 'mode' property from 'ShadowRootInit': Required member is undefined.",
        "custom": "ok",
        "rootNode": true,
        "rootComposed": true,
        "connected": true,
        "docContains": false,
        "assigned": "1/SLOT",
        "active": "host/true",
        "slotchange": 1,
    });
    assert_eq!(r["o"], want, "{r}");
}

/// A plugin element's own `::after` box that animates (`animation: 5s
/// infinite`, its name from a second rule) has its `@keyframes` in the
/// overlay, as an element's animation has: the box twinkles. Before, the
/// keyframes went out only for elements, so a box's animation named
/// keyframes the painter never had and stood still (StarryNight's stars).
#[test]
fn an_animated_pseudo_box_has_its_keyframes() {
    let (luna, _host, dir) = start(
        r#"
const st = document.createElement("style");
st.textContent = `.tw62 { position: absolute; width: 4px; height: 4px; } .tw62::after { content: ""; position: absolute; inset: 0; animation: 5s infinite; } .tw62.one::after { animation-name: tw62-blink; } @keyframes tw62-blink { 0% { opacity: 1; } 50% { opacity: 0; } 100% { opacity: 1; } }`;
document.head.append(st);
const star = document.createElement("div");
star.className = "tw62 one";
star.id = "star62";
document.body.append(star);
R.done = true;
"#,
    );
    results_until(&luna, &dir, 10, |r| r["done"] == true);
    let o = overlay_until(&luna, 10, |o| {
        o.at("", Position::Append)
            .any(|n| find(n, "star62").is_some())
    });
    let star = o
        .at("", Position::Append)
        .find_map(|n| find(n, "star62"))
        .cloned()
        .unwrap();
    let keyframes = o.keyframes.clone();
    finish(luna, dir);
    let after = star.children.iter().find(|c| c.tag == "::after").unwrap();
    let anim = after.style.animation.clone().unwrap_or_default();
    assert!(anim.contains("tw62-blink"), "{after:?}");
    assert!(keyframes.contains_key("tw62-blink"), "{keyframes:?}");
}

/// A `position: fixed` box inside a plain element appended to `body` is
/// drawn where Chromium draws it, over the window: the overlay hands it to
/// the window's level after its element, with what it inherits on the way
/// (the wrapper's colour). An `absolute` box inside a positioned element
/// stays where it is. Before, it stayed inside its element, which the UI
/// does not draw (unpositioned at the window's level): album-editions'
/// "Versions" button and every fixed box in a plain wrapper never showed.
#[test]
fn a_fixed_box_in_a_plain_wrapper_floats_over_the_window() {
    let (luna, _host, dir) = start(
        r#"
const wrap = document.createElement("div");
wrap.id = "wrap62";
wrap.style.color = "rgb(1, 2, 3)";
const inner = document.createElement("div");
const fixed = document.createElement("div");
fixed.id = "fixed62";
fixed.textContent = "Versions";
fixed.style.cssText = "position: fixed; right: 24px; bottom: 112px;";
const rel = document.createElement("div");
rel.style.position = "relative";
const abs = document.createElement("div");
abs.id = "abs62";
abs.style.position = "absolute";
rel.append(abs);
inner.append(fixed, rel);
wrap.append(inner);
document.body.append(wrap);
R.done = true;
"#,
    );
    results_until(&luna, &dir, 10, |r| r["done"] == true);
    let o = overlay_until(&luna, 10, |o| {
        o.at("", Position::Append)
            .any(|n| find(n, "wrap62").is_some())
    });
    let tops: Vec<VNode> = o.at("", Position::Append).cloned().collect();
    finish(luna, dir);
    let wrap = tops.iter().find(|n| find(n, "wrap62").is_some()).unwrap();
    assert!(find(wrap, "fixed62").is_none(), "{wrap:?}");
    assert!(find(wrap, "abs62").is_some(), "{wrap:?}");
    let fixed = tops
        .iter()
        .find(|n| n.attrs.iter().any(|(k, v)| k == "id" && v == "fixed62"))
        .unwrap();
    assert_eq!(fixed.style.position.as_deref(), Some("fixed"));
    assert_eq!(fixed.style.color.as_deref(), Some("rgb(1, 2, 3)"));
}

/// A template's `innerHTML` is its content's, as in Chromium: markup set on
/// it parses into `template.content` (an SVG stays SVG), the template keeps
/// no children, and reading it back gives the content's markup. Before,
/// the nodes went into the template itself and `content` stayed empty:
/// imp.local-files' `template.content.firstElementChild.setAttribute(...)`
/// threw and the plugin was disabled.
#[test]
fn a_templates_markup_is_its_content() {
    let (luna, _host, dir) = start(
        r#"
const t = document.createElement("template");
t.innerHTML = `<svg viewBox="0 0 24 24"><path d="M3 7"/></svg><b>x</b>`;
const first = t.content.firstElementChild;
R.log = [t.childNodes.length, t.content.childNodes.length, first?.namespaceURI, first?.localName, t.innerHTML].join("|");
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["log"].is_null());
    finish(luna, dir);
    assert_eq!(
        r["log"],
        r#"0|2|http://www.w3.org/2000/svg|svg|<svg viewBox="0 0 24 24"><path d="M3 7"></path></svg><b>x</b>"#,
        "{r}"
    );
}
