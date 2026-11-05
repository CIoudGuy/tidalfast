//! Plugin round 48: a left click a plugin's listener stops before TIDAL's
//! root, proved with a made-up plugin.

use std::time::Duration;

use serde_json::json;

use super::dom::{DomEvent, DomTarget};
use super::dom_anchors::{self, keys};
use super::dom_tests::{finish, overlay_until, results_until, start};

/// An app element says whether a `click` listener runs before TIDAL's root
/// (`#wimp`, where React runs TIDAL's handlers) hears a click on it bubble:
/// one on the element itself, or a capture listener up the tree (TidalEQ's
/// on the document), but not a document's bubbling one, which runs after
/// TIDAL's handler and so can stop nothing. A click says whether a listener
/// stopped it before the root: TidalEQ's capture listener stops a click on
/// Credits, so TIDAL never closes the tab.
#[test]
fn a_click_says_whether_a_listener_stopped_it_before_tidals_root() {
    let (luna, _host, dir) = start(
        r##"
const wait = setInterval(() => {
	const play = document.querySelector('[data-test="play"], [data-test="pause"]');
	const next = document.querySelector('[data-test="next"]');
	if (!play || !next) return;
	clearInterval(wait);
	document.addEventListener("click", () => (R.after = (R.after ?? 0) + 1));
	play.addEventListener("click", () => {
		if (R.capturing) return;
		R.capturing = true;
		document.addEventListener(
			"click",
			(e) => {
				if (!e.target.closest?.('[data-test="next"]')) return;
				e.stopPropagation();
				e.preventDefault();
			},
			true,
		);
	});
	R.ready = true;
}, 20);
"##,
    );
    luna.sync_dom(dom_anchors::sample_tree());
    results_until(&luna, &dir, 10, |r| r["ready"] == json!(true));
    let early = |o: &super::dom::DomOverlay, key: &str| {
        o.hosts
            .get(key)
            .map(|h| (h.cancels_click, h.listens.iter().any(|l| l == "click")))
    };
    let o = overlay_until(&luna, 10, |o| {
        early(o, keys::PLAY) == Some((true, true)) && early(o, keys::NEXT).is_some()
    });
    assert_eq!(
        early(&o, keys::NEXT),
        Some((false, true)),
        "only after the root"
    );
    let click = |key: &str| {
        luna.dom_event_verdict(
            DomEvent {
                target: DomTarget::Host(key.into()),
                kind: "click".into(),
                data: json!({ "clientX": 10, "clientY": 10, "button": 0 }),
            },
            Duration::from_secs(5),
        )
    };
    assert_eq!(click(keys::NEXT), Some(false), "nothing stops it");
    assert_eq!(click(keys::PLAY), Some(false), "heard, not stopped");
    let o = overlay_until(&luna, 10, |o| early(o, keys::NEXT) == Some((true, true)));
    assert_eq!(early(&o, keys::PLAY), Some((true, true)));
    assert_eq!(
        click(keys::NEXT),
        Some(true),
        "stopped in the capture phase"
    );
    assert_eq!(click(keys::PLAY), Some(false), "let through");
    // The stopped click never reached the document's bubbling listener.
    let r = results_until(&luna, &dir, 10, |r| r["after"] == json!(3));
    assert_eq!(r["after"], json!(3), "{r}");
    finish(luna, dir);
}
