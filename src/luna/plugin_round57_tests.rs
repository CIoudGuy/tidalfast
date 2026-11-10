//! Plugin round 57: Chromium's Web behaviour as real TIDAL 2.47 runs it, and
//! store plugins used end to end, each gap proved with a made-up plugin.

use super::run;

/// Events are dispatched as Chromium dispatches them: capturing listeners
/// at the target run first and both see AT_TARGET (a capturing listener
/// ran twice there), an `on*` handler runs where it was first set among
/// the listeners, a stop set before dispatching holds, a passive listener
/// cannot cancel, and a script's events have Chromium's defaults (no
/// type throws, `isTrusted` false, no view, no key code, pointer 0).
/// Expected values are real TIDAL's answers.
#[test]
fn events_dispatch_as_chromiums() {
    let (r, ..) = run(
        "Compat",
        r#"
const outer = document.createElement("div"), inner = document.createElement("span");
outer.appendChild(inner);
const log = [];
outer.addEventListener("x", (e) => log.push("oc" + e.eventPhase), true);
outer.addEventListener("x", (e) => log.push("ob" + e.eventPhase));
inner.addEventListener("x", (e) => log.push("ib" + e.eventPhase));
inner.addEventListener("x", (e) => log.push("ic" + e.eventPhase), true);
const sent = inner.dispatchEvent(new Event("x", { bubbles: true, cancelable: true }));
R.order = log.join(",") + "|" + sent;
const on = [];
const el = document.createElement("div");
el.addEventListener("click", () => on.push("a"));
el.onclick = () => on.push("on");
el.addEventListener("click", () => on.push("b"));
el.onclick = () => on.push("on2");
el.dispatchEvent(new MouseEvent("click"));
el.onclick = () => false;
const ret = el.dispatchEvent(new MouseEvent("click", { cancelable: true }));
R.on = on.join(",") + "|" + ret;
el.onclick = null;
R.onCleared = [el.onclick, (() => { const l = []; el.addEventListener("k", () => l.push(1)); el.dispatchEvent(new Event("k")); return l.length; })()].join(",");
const st = [];
const p = document.createElement("div"), c = document.createElement("i");
p.appendChild(c);
const e = new Event("w", { bubbles: true });
e.cancelBubble = true;
p.addEventListener("w", () => st.push(6));
c.addEventListener("w", () => st.push(7));
c.dispatchEvent(e);
const f = () => st.push("f");
c.addEventListener("q", f);
c.addEventListener("q", f);
c.addEventListener("q", f, true);
c.dispatchEvent(new Event("q"));
R.stops = st.join(",");
let dp;
el.addEventListener("wheel", (ev) => (ev.preventDefault(), (dp = ev.defaultPrevented)), { passive: true });
R.passive = [dp, el.dispatchEvent(new WheelEvent("wheel", { cancelable: true })), dp].join(",");
const ev = new Event("k");
R.props = [ev.isTrusted, ev.eventPhase, ev.composed, ev.timeStamp < 1e11].join(",");
try {
	new Event();
	R.noType = "made";
} catch (x) {
	R.noType = x.name;
}
const k = new KeyboardEvent("keydown", { key: "a" });
const pe = new PointerEvent("pointerdown");
R.defaults = [new MouseEvent("click").view, k.keyCode, k.which, pe.pointerId, pe.isPrimary, pe.pointerType].join(",");
R.done = true;
"#,
    );
    assert_eq!(r["order"], "oc1,ic2,ib2,ob3|true", "{r}");
    assert_eq!(r["on"], "a,on2,b,a,b|false", "{r}");
    assert_eq!(r["onCleared"], ",1", "{r}");
    assert_eq!(r["stops"], "f,f", "{r}");
    assert_eq!(r["passive"], ",true,false", "{r}");
    assert_eq!(r["props"], "false,0,false,true", "{r}");
    assert_eq!(r["noType"], "TypeError", "{r}");
    assert_eq!(r["defaults"], ",0,0,0,false,", "{r}");
}
