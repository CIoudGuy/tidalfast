//! Plugin round 59: Chromium's behaviour as real TIDAL 2.47 runs it, found
//! by using store plugins, each gap proved with a made-up plugin.

use super::dom_tests::{finish, overlay_until, results_until, start};

/// `getComputedStyle(el).color` is a resolved colour, as in Chromium: a
/// named or hex colour reads `rgb(...)` / `rgba(...)`; a colour whose
/// variable nobody defines is invalid at computed-value time, so `color`
/// inherits the parent's and `background-color` is transparent; TIDAL's
/// colour tokens are their values on TIDAL's root (`#3fe`, `#fff`, `#000`,
/// measured in TIDAL 2.47.0), so TIDAL's playing-title rule reads TIDAL's
/// accent; the layer's own `color: initial` for TIDAL's colour on its
/// classes reads the colour the element inherits, never `initial`. They
/// came back as declared: `var(--wave-color-solid-accent-fill)`,
/// `initial`, `red`.
#[test]
fn a_computed_colour_is_resolved() {
    let (luna, _host, dir) = start(
        r#"
const st = document.createElement("style");
st.textContent = `.p { color: rgb(1, 2, 3); } .named { color: red; } .hex { color: #fff9; background-color: blue; } .nobody { color: var(--t59-nobody); } .bg { background-color: var(--t59-nobody); } .cur { color: currentcolor; background-color: currentColor; }`;
document.head.append(st);
const p = document.createElement("div");
p.className = "p";
const els = ["named", "hex", "nobody", "bg", "cur", "_textHigh_bbc1075", "_artistText_73966a1"].map((c) => {
	const e = document.createElement("span");
	e.className = c;
	p.append(e);
	return e;
});
const kid = document.createElement("i");
els[2].append(kid);
document.body.append(p);
const cs = (e) => getComputedStyle(e).color + "/" + getComputedStyle(e).backgroundColor;
const root = getComputedStyle(document.documentElement);
R.log = [...els.map(cs), cs(kid), root.getPropertyValue("--wave-color-solid-accent-fill")].join("|");
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["log"].is_null());
    finish(luna, dir);
    let clear = "rgba(0, 0, 0, 0)";
    let p = "rgb(1, 2, 3)";
    let want = [
        format!("rgb(255, 0, 0)/{clear}"),
        "rgba(255, 255, 255, 0.6)/rgb(0, 0, 255)".to_string(),
        format!("{p}/{clear}"),
        format!("{p}/{clear}"),
        format!("{p}/{p}"),
        format!("rgb(51, 255, 238)/{clear}"),
        format!("{p}/{clear}"),
        format!("{p}/{clear}"),
        "#3fe".to_string(),
    ]
    .join("|");
    assert_eq!(r["log"], want, "{r}");
}

/// A script's `focus()` focuses only what Chromium can focus (measured in
/// TIDAL 2.47.0 on elements of the test's own): a field, a button, an
/// element with a `tabindex`; not a plain `<div>`, a field that is not
/// shown or one that is disabled, which change nothing and send nothing.
/// The overlay marks the focused field, so the UI gives it the keyboard.
/// Before, any element took the focus and its events, and the UI never
/// learned of it.
#[test]
fn a_script_focuses_what_chromium_can_focus() {
    let (luna, _host, dir) = start(
        r#"
const box = document.createElement("div");
const field = document.createElement("input");
const plain = document.createElement("div");
const tab = document.createElement("div");
tab.tabIndex = -1;
const hidden = document.createElement("input");
hidden.style.display = "none";
const off = document.createElement("input");
off.disabled = true;
box.append(field, plain, tab, hidden, off);
document.body.append(box);
const log = [];
for (const t of ["focus", "blur"]) box.addEventListener(t, (e) => log.push(t + ":" + [field, plain, tab, hidden, off].indexOf(e.target)), true);
const act = () => [field, plain, tab, hidden, off].indexOf(document.activeElement);
const out = [];
for (const e of [plain, hidden, off, tab, field]) {
	e.focus();
	out.push(act());
}
R.log = out.join(",") + "|" + log.join(",");
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["log"].is_null());
    let o = overlay_until(&luna, 10, |o| {
        o.at("", super::super::dom::Position::Append)
            .next()
            .is_some_and(|b| b.children.first().is_some_and(|f| f.focused))
    });
    let b = o
        .at("", super::super::dom::Position::Append)
        .next()
        .unwrap();
    let marked: Vec<bool> = b.children.iter().map(|c| c.focused).collect();
    finish(luna, dir);
    assert_eq!(r["log"], "-1,-1,-1,2,0|focus:2,blur:2,focus:0", "{r}");
    assert_eq!(marked, [true, false, false, false, false]);
}

/// TIDAL's "..." in the player bar (`[data-test=footer-context-menu]`) has
/// its own box, so a plugin reading it gets the button, not the whole track
/// info round it (right-click-context-menu clicks it and places the menu).
#[test]
fn the_bars_more_button_has_its_own_box() {
    use crate::luna::dom_anchors::{self, Frame, PlayerBar, PlayerPart, keys};
    let info = [18.0, 812.0, 429.0, 88.0];
    let more = [270.0, 845.0, 24.0, 24.0];
    let mut bar = PlayerBar::default();
    bar.rects[PlayerPart::TrackInfo as usize] = Some(info);
    bar.rects[PlayerPart::TrackMore as usize] = Some(more);
    let frame = Frame {
        player: Some(bar),
        ..Frame::default()
    };
    let tree = dom_anchors::build(&frame);
    let rect = tree
        .nodes
        .iter()
        .find(|n| n.key == keys::TRACK_MORE)
        .and_then(|n| n.rect);
    assert_eq!(rect, Some(more));
}
