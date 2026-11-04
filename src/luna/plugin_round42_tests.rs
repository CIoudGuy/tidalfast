//! Plugin round 42: what store plugins newly published since round 41 ask
//! of the generic layer, each proved with a made-up plugin.

use super::dom_tests::{finish, results_until, start};

/// `:dir(rtl)` and `:dir(ltr)` match by an element's directionality, as
/// in Chromium: the nearest `dir` attribute, and for `dir="auto"` (and a
/// `<bdi>`) the first strong letter of its own text, leaving out a
/// descendant with a `dir` of its own. A lyrics plugin that marks each
/// line `dir="auto"` and wipes its right-to-left words from the right
/// (`.word:dir(rtl)`) had every word wiped from the left: `:dir()` never
/// matched here.
#[test]
fn dir_pseudo_class_follows_the_elements_directionality() {
    let (luna, _host, dir) = start(
        r##"
const style = document.createElement("style");
style.textContent = `.w:dir(rtl) { color: rgb(1, 2, 3); } .w:dir(ltr) { color: rgb(4, 5, 6); }`;
document.head.appendChild(style);
const box = document.createElement("div");
box.innerHTML = `
<div id="he" dir="auto">1. <span class="w">שלום</span></div>
<div id="en" dir="auto">Hello <span class="w">עולם</span></div>
<div id="outer" dir="rtl"><span class="w" id="inherit">a</span><div dir="ltr"><span class="w" id="inner">ב</span></div></div>
<div id="skip" dir="auto"><span dir="ltr">abc</span> <span class="w">שלום</span></div>
<p id="plain"><bdi id="bdi">مرحبا</bdi> <span class="w" id="none">x</span></p>
<div id="digits" dir="auto">123</div>`;
document.body.appendChild(box);
const q = (id) => document.getElementById(id);
const rtl = (el) => el.matches(":dir(rtl)");
R.first = {
	he: rtl(q("he")), heWord: rtl(q("he").querySelector(".w")), en: rtl(q("en")), enWord: rtl(q("en").querySelector(".w")),
	inherit: rtl(q("inherit")), inner: rtl(q("inner")), skip: rtl(q("skip")), bdi: rtl(q("bdi")), none: rtl(q("none")),
	digitsLtr: q("digits").matches(":dir(ltr)"), plainLtr: q("plain").matches(":dir(ltr)"),
	heColor: getComputedStyle(q("he").querySelector(".w")).color, enColor: getComputedStyle(q("en").querySelector(".w")).color,
	query: document.querySelectorAll(".w:dir(rtl)").length,
};
q("en").firstChild.data = "שלום ";
R.after = { en: rtl(q("en")), enWord: rtl(q("en").querySelector(".w")) };
"##,
    );
    let r = results_until(&luna, &dir, 10, |r| r["after"].is_object());
    let first = &r["first"];
    for (key, want) in [
        ("he", true),
        ("heWord", true),
        ("en", false),
        ("enWord", false),
        ("inherit", true),
        ("inner", false),
        ("skip", true),
        ("bdi", true),
        ("none", false),
        ("digitsLtr", true),
        ("plainLtr", true),
    ] {
        assert_eq!(first[key], want, "{key}: {first}");
    }
    assert_eq!(first["heColor"], "rgb(1, 2, 3)", "{first}");
    assert_eq!(first["enColor"], "rgb(4, 5, 6)", "{first}");
    // he's and skip's words, and #inherit (bdi has no .w).
    assert_eq!(first["query"], 3, "{first}");
    assert_eq!(r["after"]["en"], true, "{r}");
    assert_eq!(r["after"]["enWord"], true, "{r}");
    finish(luna, dir);
}
