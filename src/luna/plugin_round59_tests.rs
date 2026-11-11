//! Plugin round 59: Chromium's behaviour as real TIDAL 2.47 runs it, found
//! by using store plugins, each gap proved with a made-up plugin.

use super::dom_tests::{finish, results_until, start};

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
