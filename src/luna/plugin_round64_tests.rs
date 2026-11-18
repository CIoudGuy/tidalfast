//! Plugin round 64: what made-up plugins show the generic layer still did
//! differently from Chromium.

use std::time::{Duration, Instant};

use super::dom_anchors::keys;
use super::dom_tests::{dom_results, finish, node, start, tree};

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
