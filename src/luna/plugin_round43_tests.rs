//! Plugin round 43: what store plugins ask of the generic layer, each
//! proved with a made-up plugin.

use super::dom::Position;
use super::dom_anchors::keys;
use super::dom_tests::{finish, overlay_until, results_until, start};

/// `mask-image` reaches the renderer, from a stylesheet on one of TIDAL's
/// boxes and from an element's own style, under its name and under
/// Chromium's `-webkit-mask-image` alias (one property there: setting one
/// reads back from the other). A lyrics plugin that fades TIDAL's lyrics
/// box at its edges, and one that fades its own scrolling labels, had the
/// property dropped, so nothing faded.
#[test]
fn mask_image_reaches_the_renderer_under_both_names() {
    let (luna, _host, dir) = start(
        r##"
const style = document.createElement("style");
style.textContent = `[data-test="now-playing-lyrics"] { -webkit-mask-image: linear-gradient(to bottom, transparent 0%, #fff 10%, #fff 95%, transparent 100%); }`;
document.head.appendChild(style);
const tag = document.createElement("div");
tag.className = "probe-mask";
tag.style.setProperty("-webkit-mask-image", "linear-gradient(to right, transparent 0px, black 12px)");
document.body.appendChild(tag);
const plain = document.createElement("div");
plain.className = "probe-plain";
plain.style.maskImage = "linear-gradient(to left, black, transparent)";
document.body.appendChild(plain);
R.read = {
	mask: tag.style.maskImage,
	webkit: tag.style.webkitMaskImage,
	byName: tag.style.getPropertyValue("mask-image"),
	plainWebkit: plain.style.getPropertyValue("-webkit-mask-image"),
};
plain.style.removeProperty("-webkit-mask-image");
R.read.removed = plain.style.maskImage;
plain.style.maskImage = "linear-gradient(to left, black, transparent)";
R.done = true;
"##,
    );
    luna.sync_dom(dom_anchors_tree());
    let r = results_until(&luna, &dir, 10, |r| r["done"] == true);
    let ramp = "linear-gradient(to right, transparent 0px, black 12px)";
    assert_eq!(r["read"]["mask"], ramp, "{r}");
    assert_eq!(r["read"]["webkit"], ramp, "{r}");
    assert_eq!(r["read"]["byName"], ramp, "{r}");
    assert_eq!(
        r["read"]["plainWebkit"], "linear-gradient(to left, black, transparent)",
        "{r}"
    );
    assert_eq!(r["read"]["removed"], "", "{r}");
    let o = overlay_until(&luna, 10, |o| {
        o.hosts
            .get(keys::LYRICS)
            .is_some_and(|h| h.style.mask_image.is_some())
            && o.at("", Position::Append).count() >= 2
    });
    // Colours come as the cascade gives them (`#fff` as `rgb(255, 255, 255)`).
    let lyrics = o.hosts[keys::LYRICS].style.mask_image.clone().unwrap();
    assert!(
        lyrics.starts_with("linear-gradient(to bottom, transparent 0%,")
            && lyrics.ends_with("95%, transparent 100%)"),
        "{lyrics}"
    );
    let mask_of = |class: &str| {
        o.at("", Position::Append)
            .find(|v| v.attrs.iter().any(|(_, c)| c == class))
            .and_then(|v| v.style.mask_image.clone())
            .unwrap_or_default()
    };
    let tag = mask_of("probe-mask");
    assert!(
        tag.starts_with("linear-gradient(to right, transparent 0px,") && tag.ends_with("12px)"),
        "{tag}"
    );
    let plain = mask_of("probe-plain");
    assert!(plain.starts_with("linear-gradient(to left,"), "{plain}");
    finish(luna, dir);
}

fn dom_anchors_tree() -> super::dom::HostTree {
    super::dom_anchors::sample_tree()
}
