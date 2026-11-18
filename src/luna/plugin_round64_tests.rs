//! Plugin round 64: what made-up plugins show the generic layer still did
//! differently from Chromium.

use std::time::{Duration, Instant};

use super::dom_anchors::keys;
use super::dom_tests::{dom_results, finish, node, results_until, start, tree};

/// A script that reads the box of every element in the page in one task
/// (DownloadManager walks `body *` for bars to lift) waits for the UI's
/// layout once, as Chromium lays the page out once for such a walk. Each
/// element whose box only the UI knows used to be asked for and waited for
/// alone, a frame per element, so a page of a few thousand elements took
/// longer than the watchdog's 5 s and the plugin was stopped.
#[test]
fn reading_thousands_of_boxes_in_one_task_waits_for_one_layout() {
    let (luna, _host, dir) = start(
        r#"
const go = () => {
	const bar = document.querySelector('[data-test="footer-player"]');
	if (!bar) return setTimeout(go, 20);
	const list = document.createElement("div");
	for (let i = 0; i < 3000; i++) {
		const row = document.createElement("div");
		row.textContent = "row " + i;
		list.appendChild(row);
	}
	bar.appendChild(list);
	setTimeout(() => {
		const t0 = Date.now();
		let right = 0;
		for (const el of document.querySelectorAll("body *")) {
			const r = el.getBoundingClientRect();
			if (el.parentNode === list && r.top === 745) right++;
		}
		R.ms = Date.now() - t0;
		R.right = right;
	}, 200);
};
setTimeout(go, 300);
"#,
    );
    luna.set_layout_clock(Instant::now());
    let mut t = tree();
    node(&mut t, keys::FOOTER).rect = Some([0.0, 700.0, 800.0, 90.0]);
    luna.sync_dom(t.clone());
    // The UI draws an overlay a frame after it came, and the elements it
    // asks for where the overlay asks.
    let end = Instant::now() + Duration::from_secs(30);
    let mut drawn = 0;
    let r = loop {
        let o = luna.dom_overlay();
        if o.version > drawn {
            drawn = o.version;
            std::thread::sleep(Duration::from_millis(16));
            luna.drawing_boxes(drawn);
            t.node_rects = o
                .measure
                .iter()
                .map(|id| (*id, [10.0, 745.0, 300.0, 20.0]))
                .collect();
            t.laid_out = drawn;
            luna.sync_dom(t.clone());
        }
        let r = dom_results(&dir);
        if !r["right"].is_null() {
            break r;
        }
        assert!(Instant::now() < end, "the walk did not finish: {r}");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(
        r["right"].as_u64(),
        Some(3000),
        "each row reads its box: {r}"
    );
    assert!(
        r["ms"].as_u64().unwrap() < 2000,
        "one layout for the walk: {r}"
    );
    finish(luna, dir);
}

/// `getComputedStyle` reports the insets as Chromium does (each measured
/// in Chromium on a page of the test's own): a box positioned `fixed` its
/// distance from the window's sides (`inset: 0` is `0px` on each side,
/// the shorthand too), a `relative` one its offsets with an `auto` side
/// the opposite one negated, any other its computed values in pixels
/// (`top: 0` is `0px`, `2em` at 10 px is `20px`) with `auto` kept, and one
/// not shown its computed values. It reported `inset` and the sides an
/// `inset` set as nothing, and `top: 0` as `0`.
#[test]
fn computed_insets_are_chromiums() {
    let (luna, _host, dir) = start(
        r#"
const st = document.createElement("style");
st.textContent = ".q64 { position: fixed; inset: 0; }";
document.head.append(st);
const m = (css, cls) => {
	const d = document.createElement("div");
	if (css) d.style.cssText = css;
	if (cls) d.className = cls;
	document.body.append(d);
	const c = getComputedStyle(d);
	const r = [c.top, c.left, c.right, c.bottom, c.inset].join("|");
	d.remove();
	return r;
};
R.sheet = m("", "q64");
R.two = m("position:fixed;inset:1px 2px");
R.sized = m("position:fixed;top:0;left:0;width:100px;height:50px");
R.stat = m("top:3px");
R.statTop0 = m("top:0");
R.em = m("font-size:10px;top:2em");
R.rel = m("position:relative;left:4px");
R.none = m("display:none;position:fixed;inset:0");
R.later = m("top:5px;inset:1px");
R.size = [innerWidth, innerHeight];
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["size"].is_null());
    let (w, h) = (
        r["size"][0].as_f64().unwrap(),
        r["size"][1].as_f64().unwrap(),
    );
    let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
    assert_eq!(s("sheet"), "0px|0px|0px|0px|0px");
    assert_eq!(s("two"), "1px|2px|2px|1px|1px 2px");
    assert_eq!(
        s("sized"),
        format!(
            "0px|0px|{}px|{}px|0px {}px {}px 0px",
            w - 100.0,
            h - 50.0,
            w - 100.0,
            h - 50.0
        )
    );
    assert_eq!(s("stat"), "3px|auto|auto|auto|3px auto auto");
    assert_eq!(s("statTop0"), "0px|auto|auto|auto|0px auto auto");
    assert_eq!(s("em"), "20px|auto|auto|auto|20px auto auto");
    assert_eq!(s("rel"), "0px|4px|-4px|0px|0px -4px 0px 4px");
    assert_eq!(s("none"), "0px|0px|0px|0px|0px");
    assert_eq!(s("later"), "1px|1px|1px|1px|1px");
    finish(luna, dir);
}
