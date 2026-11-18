//! Plugin round 65: what made-up plugins show the generic layer did
//! slower or differently from Chromium with many plugins at once.

use serde_json::json;

use super::dom_anchors::keys;
use super::dom_tests::{finish, node, results_until, start, tree};

/// A query asked again while nothing in the page changed walks the page
/// once (uwu-ifier asks for `img` and `*` over the whole page for every
/// element added, StarryNight adds about a thousand), and every change a
/// script or the app makes is seen by the next query: an attribute set and
/// removed, a class, inserted and cleared children, an id, the app's own
/// attributes. Each of those queries walked the page again, about 28 s for
/// StarryNight's stars, so the watchdog stopped the plugin.
#[test]
fn a_repeated_query_walks_the_page_once_until_it_changes() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const box = document.createElement("div");
for (let i = 0; i < 200; i++) {
	const d = document.createElement("div");
	d.className = "q65";
	d.append(document.createElement("img"));
	box.append(d);
}
document.body.append(box);
const go = () => {
	if (!document.querySelector('[data-test="footer-player"]')) return setTimeout(go, 20);
	const imgs = () => document.querySelectorAll("img").length;
	const n0 = D.qsaRuns ?? 0;
	let total = 0;
	for (let i = 0; i < 100; i++) total += document.body.querySelectorAll("*").length + imgs();
	R.runs = (D.qsaRuns ?? 0) - n0;
	R.imgs = imgs();
	const a = document.querySelectorAll("img");
	a.length = 0;
	R.copy = imgs() === R.imgs;
	R.steady = total === 100 * (document.body.querySelectorAll("*").length + R.imgs);
	box.firstChild.setAttribute("data-q", "1");
	R.attr = document.querySelectorAll("[data-q]").length;
	box.firstChild.removeAttribute("data-q");
	R.attrGone = document.querySelectorAll("[data-q]").length;
	box.lastChild.classList.add("z65");
	R.cls = document.querySelectorAll(".z65").length;
	box.append(document.createElement("img"));
	R.added = imgs() - R.imgs;
	box.innerHTML = "";
	R.cleared = box.querySelectorAll("*").length;
	const s = document.createElement("span");
	box.append(s);
	s.id = "i65";
	R.id = document.querySelectorAll("#i65").length;
	R.first = document.querySelector("#i65") === s;
	R.host = document.querySelectorAll('[data-x65="on"]').length;
	R.ready = true;
	const poll = () => {
		const n = document.querySelectorAll('[data-x65="on"]').length;
		if (n === 1) R.hostLater = n;
		else setTimeout(poll, 20);
	};
	poll();
};
go();
"##,
    );
    let mut t = tree();
    luna.sync_dom(t.clone());
    let r = results_until(&luna, &dir, 30, |r| r["ready"] == json!(true));
    assert_eq!(r["runs"], json!(2), "one walk per query: {r}");
    assert_eq!(r["steady"], json!(true), "{r}");
    assert_eq!(r["copy"], json!(true), "each answer is a copy: {r}");
    assert_eq!(r["attr"], json!(1), "{r}");
    assert_eq!(r["attrGone"], json!(0), "{r}");
    assert_eq!(r["cls"], json!(1), "{r}");
    assert_eq!(r["added"], json!(1), "{r}");
    assert_eq!(r["cleared"], json!(0), "{r}");
    assert_eq!(r["id"], json!(1), "{r}");
    assert_eq!(r["first"], json!(true), "{r}");
    assert_eq!(r["host"], json!(0), "{r}");
    node(&mut t, keys::FOOTER)
        .attrs
        .push(("data-x65".into(), "on".into()));
    luna.sync_dom(t);
    let r = results_until(&luna, &dir, 30, |r| !r["hostLater"].is_null());
    assert_eq!(r["hostLater"], json!(1), "the app's attribute: {r}");
    finish(luna, dir);
}

/// `getComputedStyle` hands out what Chromium's does (each measured in
/// Chromium on a page of the test's own): a new object each call, live (a
/// style changed later reads the new value), read only (a write throws
/// NoModificationAllowedError, a property of a name no style has is the
/// script's own), the dashed and webkit-cased names, the names by index,
/// `undefined` for a name that is no style's. It was a copy made on every
/// call that a script could write to, and the copy cost a page walk most
/// of its time.
#[test]
fn computed_styles_are_live_and_read_only() {
    let (luna, _host, dir) = start(
        r##"
const a = document.createElement("div");
a.style.color = "red";
document.body.append(a);
const c = getComputedStyle(a);
R.same = getComputedStyle(a) === c;
const t = (k, f) => {
	try {
		f();
		R[k] = "ok";
	} catch (e) {
		R[k] = e.name;
	}
};
t("setProperty", () => c.setProperty("color", "blue"));
t("assign", () => {
	c.color = "blue";
});
t("cssText", () => {
	c.cssText = "color: blue";
});
t("remove", () => c.removeProperty("color"));
t("expando", () => {
	c.foo = 1;
});
R.foo = c.foo;
R.fooFresh = getComputedStyle(a).foo === undefined;
R.colorAfter = c.color;
a.style.color = "rgb(0, 128, 0)";
R.live = c.color;
R.dash = c["font-size"] === c.fontSize && c.fontSize !== "";
R.webkit = c.WebkitTransform === c.transform;
R.inDash = "font-size" in c;
R.idx0 = typeof c[0];
R.isDecl = c instanceof CSSStyleDeclaration;
R.done = true;
"##,
    );
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 30, |r| r["done"] == json!(true));
    let want = json!({
        "same": false,
        "setProperty": "NoModificationAllowedError",
        "assign": "NoModificationAllowedError",
        "cssText": "NoModificationAllowedError",
        "remove": "NoModificationAllowedError",
        "expando": "ok",
        "foo": 1,
        "fooFresh": true,
        "colorAfter": "rgb(255, 0, 0)",
        "live": "rgb(0, 128, 0)",
        "dash": true,
        "webkit": true,
        "inDash": true,
        "idx0": "string",
        "isDecl": true,
        "done": true,
    });
    assert_eq!(r, want);
    finish(luna, dir);
}

/// An option matches `:checked` by its selectedness, as in Chromium: a
/// single select's first option before any pick, and the one a script
/// picks (`select.value`, `selectedIndex`) after. Only an option with a
/// `selected` attribute matched, so a picked option kept the look of an
/// unpicked one.
#[test]
fn a_picked_option_is_checked() {
    let (luna, _host, dir) = start(
        r##"
const st = document.createElement("style");
st.textContent = "option:checked { color: rgb(1, 2, 3); }";
document.head.append(st);
const sel = document.createElement("select");
for (const v of ["a", "b", "c"]) {
	const o = document.createElement("option");
	o.value = v;
	sel.append(o);
}
document.body.append(sel);
const c = () => [...sel.options].map((o) => (getComputedStyle(o).color === "rgb(1, 2, 3)" ? 1 : 0)).join("");
R.first = c();
sel.value = "b";
R.value = c();
sel.selectedIndex = 2;
R.index = c();
R.done = true;
"##,
    );
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 30, |r| r["done"] == json!(true));
    assert_eq!(r["first"], json!("100"), "{r}");
    assert_eq!(r["value"], json!("010"), "{r}");
    assert_eq!(r["index"], json!("001"), "{r}");
    finish(luna, dir);
}

/// A script setting a field's value or checkedness (visiuun.dj sets its
/// panel's select once a second) matches again only what can read it: the
/// field, what is inside it, its siblings, and what holds it; the rest of
/// the page keeps its cascade. Each such set made every element of the page
/// be matched again.
#[test]
fn a_field_set_by_a_script_rematches_only_round_it() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = "option:checked { color: rgb(1, 2, 3); } input:checked + b { color: rgb(4, 5, 6); } .f65:has(input:checked) { font-weight: 700; } .p65 i { color: rgb(7, 8, 9); }";
document.head.append(st);
const page = document.createElement("div");
page.className = "p65";
for (let i = 0; i < 300; i++) page.append(document.createElement("i"));
const form = document.createElement("div");
form.className = "f65";
const sel = document.createElement("select");
for (const v of ["a", "b"]) {
	const o = document.createElement("option");
	o.value = v;
	o.textContent = v;
	sel.append(o);
}
const box = document.createElement("input");
box.type = "checkbox";
const label = document.createElement("b");
form.append(sel, box, label);
document.body.append(page, form);
const scan = () => [...document.querySelectorAll("*")].map((e) => getComputedStyle(e).color).length;
scan();
let n = D.styleResolves;
sel.value = "b";
scan();
R.afterValue = D.styleResolves - n;
R.optB = getComputedStyle(sel.lastChild).color;
R.optA = getComputedStyle(sel.firstChild).color;
n = D.styleResolves;
box.checked = true;
scan();
R.afterChecked = D.styleResolves - n;
R.label = getComputedStyle(label).color;
R.form = getComputedStyle(form).fontWeight;
R.elements = document.querySelectorAll("*").length;
R.done = true;
"##,
    );
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 30, |r| r["done"] == json!(true));
    assert_eq!(r["optB"], json!("rgb(1, 2, 3)"), "{r}");
    assert_ne!(r["optA"], json!("rgb(1, 2, 3)"), "{r}");
    assert_eq!(r["label"], json!("rgb(4, 5, 6)"), "{r}");
    assert_eq!(r["form"], json!("700"), "{r}");
    assert!(r["elements"].as_u64().unwrap() > 300, "{r}");
    for k in ["afterValue", "afterChecked"] {
        assert!(r[k].as_u64().unwrap() < 30, "{k}: {r}");
    }
    finish(luna, dir);
}
