//! Plugin round 65: a plugin window's page keeps QuickJS's collection point
//! inside its memory limit, as the plugins' own runtime does.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use super::*;
use crate::luna::dom::VNode;

fn text(n: &VNode) -> String {
    let mut s = n.text.clone().unwrap_or_default();
    for c in &n.children {
        s.push_str(&text(c));
    }
    s
}

/// A page whose garbage comes in cycles while most of its 128 MB is live
/// (about 96 MB kept) runs to its end: its heap is collected before it
/// reaches the limit. QuickJS put its next collection past the limit, and
/// the page's script failed with "out of memory".
#[test]
fn a_pages_cyclic_garbage_is_collected_before_its_heap_runs_out() {
    let html = r#"<!doctype html><html><body><div id="r">waiting</div><script>
let n = 0;
let out;
try {
	const keep = [];
	for (let i = 0; i < 5900; i++) keep.push(new Array(1000).fill(i));
	globalThis.__keep = keep;
	for (let i = 0; i < 1200000; i++) {
		const a = { i, pad: [i, i, i, i] };
		const b = { a, pad: [i, i, i, i] };
		a.b = b;
		n++;
	}
	out = "made " + n;
} catch (e) {
	out = "failed " + n + " " + String(e && e.message);
}
document.getElementById("r").textContent = out;
</script></body></html>"#;
    let windows = Arc::new(PageWindows::default());
    let mut hub = PageHub::new(windows.clone());
    let (tx, _rx) = channel();
    hub.create("Probe", 2, WindowSpec::default(), tx).unwrap();
    hub.load(
        "Probe",
        2,
        Load {
            url: "https://page.test/gc.html".into(),
            html: html.into(),
            preload: None,
        },
    )
    .unwrap();
    let end = Instant::now() + Duration::from_secs(120);
    let got = loop {
        let o = windows.all().into_iter().next().map(|w| w.overlay());
        let t = o
            .as_ref()
            .and_then(|o| o.injected.iter().find(|i| i.anchor.is_empty()))
            .and_then(|i| i.nodes.first())
            .map(text)
            .unwrap_or_default();
        if t.contains("made") || t.contains("failed") {
            break t;
        }
        assert!(Instant::now() < end, "the page never finished: {t}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(got.contains("made 1200000"), "{got}");
    drop(hub);
}
