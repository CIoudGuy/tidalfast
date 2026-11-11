//! Plugin round 58: Chromium's behaviour as real TIDAL 2.47 runs it, found
//! by using store plugins, each gap proved with a made-up plugin.

use std::time::{Duration, Instant};

use super::super::dom::Position;
use super::super::dom_anchors::keys;
use super::dom_tests::{dom_results as results_now, finish, node, results_until, start, tree};

/// A `<style>`'s `disabled` is its sheet's own flag, as in Chromium: turning
/// it off and on again restyles the page, and new text is a new sheet that
/// is on; a `disabled` attribute does nothing to a `<style>`. It was an
/// attribute that, once set, kept the sheet off for good, so a plugin that
/// turns its style off and back on with new text lost its rule.
#[test]
fn a_style_turned_off_and_on_again_applies() {
    let (luna, _host, dir) = start(
        r#"
const s = document.createElement("style");
s.textContent = ".t58 { color: rgb(255, 0, 0); }";
document.head.appendChild(s);
const el = document.createElement("div");
el.className = "t58";
document.body.appendChild(el);
const c = () => ({ "rgb(255, 0, 0)": "R", "rgb(0, 0, 255)": "B" })[getComputedStyle(el).color] ?? "-";
const out = [c()];
s.disabled = true;
out.push(c(), s.disabled, s.hasAttribute("disabled"));
s.disabled = false;
out.push(c(), s.disabled);
s.disabled = true;
s.textContent = ".t58 { color: rgb(0, 0, 255); }";
out.push(c(), s.disabled, s.sheet.disabled);
s.setAttribute("disabled", "");
out.push(c(), s.disabled);
R.log = out.join(",");
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["log"].is_null());
    finish(luna, dir);
    assert_eq!(
        r["log"], "R,-,true,false,R,false,B,false,false,B,false",
        "{r}"
    );
}

/// A plugin element a plugin puts straight into an app element (a button
/// in the player bar's row) has its own box: a read of it asks the UI
/// where it drew the element and waits for the answer, and
/// `elementFromPoint` finds it there. Both answered with the app element's
/// box and the app element, so a plugin that measures its button to place
/// a menu put the menu at the row's corner.
#[test]
fn a_plugin_element_in_an_app_row_reads_its_own_box() {
    let (luna, _host, dir) = start(
        r#"
const go = () => {
	const row = document.querySelector('[data-test="footer-player"]');
	if (!row) return setTimeout(go, 20);
	const a = document.createElement("button");
	const b = document.createElement("button");
	a.textContent = "A";
	b.textContent = "B";
	row.append(a, b);
	setTimeout(() => {
		const r = b.getBoundingClientRect();
		R.box = [r.left, r.top, r.width, r.height];
		R.hit = document.elementFromPoint(115, 735) === a ? "a" : String(document.elementFromPoint(115, 735)?.localName);
	}, 100);
};
setTimeout(go, 300);
"#,
    );
    let t0 = Instant::now();
    luna.set_layout_clock(t0);
    let mut t = tree();
    node(&mut t, keys::FOOTER).rect = Some([0.0, 700.0, 800.0, 90.0]);
    luna.sync_dom(t.clone());
    let end = Instant::now() + Duration::from_secs(10);
    let mut drawn = 0;
    loop {
        let o = luna.dom_overlay();
        if o.version > drawn {
            drawn = o.version;
            luna.drawing_boxes(drawn);
            let ids: Vec<u64> = o.at(keys::FOOTER, Position::Append).map(|n| n.id).collect();
            t.node_rects = o
                .measure
                .iter()
                .filter_map(|id| {
                    let at = ids.iter().position(|n| n == id)?;
                    Some((*id, [100.0 + 40.0 * at as f32, 720.0, 30.0, 30.0]))
                })
                .collect();
            t.laid_out = drawn;
            luna.sync_dom(t.clone());
        }
        if !results_now(&dir)["hit"].is_null() {
            break;
        }
        assert!(Instant::now() < end, "no answer: {}", results_now(&dir));
        std::thread::sleep(Duration::from_millis(1));
    }
    let r = results_until(&luna, &dir, 10, |r| !r["hit"].is_null());
    finish(luna, dir);
    let numbers: Vec<f64> = r["box"]
        .as_array()
        .map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect())
        .unwrap_or_default();
    assert_eq!(numbers, [140.0, 720.0, 30.0, 30.0], "{r}");
    assert_eq!(r["hit"], "a", "{r}");
}

/// A worker's message reaches the worker's `onmessage` once, and its reply
/// the page's `onmessage` once, as in Chromium. Each ran twice (called
/// directly and again as the target's event handler), so a worker that
/// closes what it was sent met it closed on the second run.
#[test]
fn a_worker_message_is_handled_once() {
    let (luna, _host, dir) = start(
        r#"
const src = "let n = 0; self.onmessage = (e) => { n++; postMessage([e.data, n]); };";
const w = new Worker(URL.createObjectURL(new Blob([src], { type: "text/javascript" })), { type: "module" });
const got = [];
w.onmessage = (e) => {
	got.push(JSON.stringify(e.data));
	R.log = got.join("|");
};
w.postMessage("a");
setTimeout(() => {
	R.done = got.join("|");
	w.terminate();
}, 1500);
"#,
    );
    let r = results_until(&luna, &dir, 20, |r| !r["done"].is_null());
    finish(luna, dir);
    assert_eq!(r["done"], "[\"a\",1]", "{r}");
}
