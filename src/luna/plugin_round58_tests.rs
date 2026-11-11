//! Plugin round 58: Chromium's behaviour as real TIDAL 2.47 runs it, found
//! by using store plugins, each gap proved with a made-up plugin.

use super::dom_tests::{finish, results_until, start};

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
