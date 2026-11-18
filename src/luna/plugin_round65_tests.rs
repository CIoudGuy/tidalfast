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
