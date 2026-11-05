//! Plugin round 46: what the redux and DOM inventories of the store
//! plugins found the generic layer doing differently from TIDAL 2.47.0,
//! each proved with a made-up plugin.

use super::dom::Position;
use super::dom_anchors::{self, keys};
use super::dom_tests::{finish, overlay_until, start};

/// The open credits tab is TIDAL's box
/// (`div._panelWrapper_._panelWrapperActive_ > div._panelContent_ >
/// div._container_[data-test=now-playing-credits]`),
/// which a plugin can find, hide and put its own panel after, as TidalEQ's
/// tabs do: it clicks Credits, waits for the box, hides it and adds its
/// panel beside it.
#[test]
fn the_credits_tab_is_tidals_box_a_plugin_can_put_its_panel_in() {
    let (luna, _host, dir) = start(
        r##"
const go = () => {
	const credits = document.querySelector("[data-test=now-playing-credits]");
	if (!credits || document.querySelector(".t-eq")) return;
	R.parents = [credits.parentElement.className, credits.parentElement.parentElement.className];
	R.active = !!document.querySelector("[class*=_panelWrapperActive_]");
	credits.style.display = "none";
	const panel = document.createElement("div");
	panel.className = "t-eq";
	panel.style.cssText = "height:100%;overflow-y:auto;";
	panel.textContent = "EQ";
	credits.after(panel);
};
new MutationObserver(go).observe(document.body, { childList: true, subtree: true });
go();
"##,
    );
    let mut frame = dom_anchors::sample_frame();
    if let Some(np) = frame.now_playing.as_mut() {
        np.lyrics_rect = None;
        np.lines.clear();
        np.credits_rect = Some([700.0, 100.0, 500.0, 580.0]);
    }
    luna.sync_dom(dom_anchors::build(&frame));
    let o = overlay_until(&luna, 20, |o| {
        o.hidden(keys::NP_CREDITS)
            && (o.at(keys::NP_CREDITS, Position::After).count()
                + o.at(keys::NP_PANEL_CONTENT, Position::Append).count())
                > 0
    });
    let panel = o
        .at(keys::NP_CREDITS, Position::After)
        .chain(o.at(keys::NP_PANEL_CONTENT, Position::Append))
        .next()
        .expect("the plugin's panel");
    assert!(panel.attrs.iter().any(|(_, v)| v == "t-eq"), "{panel:?}");
    let r = super::dom_tests::results_until(&luna, &dir, 10, |r| !r["parents"].is_null());
    assert_eq!(
        r["parents"],
        serde_json::json!([
            "_panelContent_912639b",
            "_panelWrapper_5734a06 _panelWrapperActive_404b577"
        ]),
        "{r}"
    );
    assert_eq!(r["active"], serde_json::json!(true), "{r}");
    finish(luna, dir);
}
