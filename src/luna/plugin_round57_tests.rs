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

/// Fetch's objects as Chromium's: a script's Response is "default" with
/// its status checked and a null body null, `Response.redirect`/`error`,
/// a Request carries and reads its body with the standard's defaults (a
/// GET with a body throws), Headers iterate sorted with each Set-Cookie
/// apart and refuse bad names, a Blob's type is lower-cased and it
/// streams, FormData has every method, TextDecoder can be fatal, atob and
/// btoa throw InvalidCharacterError. Expected values are real TIDAL's.
#[test]
fn fetch_objects_are_chromiums() {
    let (r, ..) = run(
        "Compat",
        r#"
const E = (f) => {
	try {
		f();
		return "ok";
	} catch (e) {
		return e.name;
	}
};
const res = new Response("hello", { status: 201, headers: { "X-A": "1" } });
R.response = [res.status, res.ok, res.type, res.bodyUsed, await res.clone().text(), await res.text(), res.bodyUsed].join(",");
const j = Response.json({ a: 1 }, { status: 202 });
const er = Response.error();
const rd = Response.redirect("https://a.b/", 302);
R.statics = [j.status, j.headers.get("content-type"), await j.text(), er.type, er.status, rd.status, rd.headers.get("location")].join(",");
R.nullBody = [new Response(null).body, await new Response(null).text(), E(() => new Response("", { status: 99 }))].join(",");
const req = new Request("https://a.b/c?d=1", { method: "post", body: "xy", headers: { "Content-Type": "text/plain" } });
const rc = req.clone();
R.request = [req.method, req.url, req.mode, req.credentials, req.cache, req.redirect, req.referrer, req.destination, req.bodyUsed, await req.text(), req.bodyUsed, await rc.text(), req.headers.get("content-type"), typeof req.signal].join(",");
R.getBody = E(() => new Request("https://a.b/", { method: "GET", body: "x" }));
const h = new Headers([["B", "2"], ["a", "1"]]);
h.append("a", "3");
h.append("Set-Cookie", "x=1");
h.append("set-cookie", "y=2");
R.headers = [[...h.keys()].join("/"), [...h].map(([k, v]) => k + "=" + v).join("/"), h.getSetCookie().join("/"), E(() => h.append("bad name", "x"))].join("|");
const b = new Blob(["ab", new Uint8Array([99])], { type: "Text/Plain" });
const chunks = [];
for await (const c of b.stream()) chunks.push(c.length);
R.blob = [b.type, typeof b.stream, chunks.join("/")].join(",");
const f = new FormData();
f.append("a", "1");
f.append("a", "2");
f.set("b", "3");
const fd = [f.get("a"), f.has("b"), f.getAll("a").join("/")];
f.delete("a");
fd.push([...f.entries()].map((x) => x.join("=")).join("/"));
R.formData = fd.join(",");
const d = new TextDecoder();
R.decoder = [d.fatal, d.ignoreBOM, new TextDecoder().decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x61])), E(() => new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array([0xff])))].join(",");
R.base64 = [atob(" YW I= "), E(() => atob("*")), E(() => btoa("é€")), clearTimeout(undefined)].join(",");
R.done = true;
"#,
    );
    assert_eq!(
        r["response"], "201,true,default,false,hello,hello,true",
        "{r}"
    );
    assert_eq!(
        r["statics"], r#"202,application/json,{"a":1},error,0,302,https://a.b/"#,
        "{r}"
    );
    assert_eq!(r["nullBody"], ",,RangeError", "{r}");
    assert_eq!(
        r["request"],
        "POST,https://a.b/c?d=1,cors,same-origin,default,follow,about:client,,false,xy,true,xy,text/plain,object",
        "{r}"
    );
    assert_eq!(r["getBody"], "TypeError", "{r}");
    assert_eq!(
        r["headers"],
        "a/b/set-cookie/set-cookie|a=1, 3/b=2/set-cookie=x=1/set-cookie=y=2|x=1/y=2|TypeError",
        "{r}"
    );
    assert_eq!(r["blob"], "text/plain,function,3", "{r}");
    assert_eq!(r["formData"], "1,true,1/2,b=3", "{r}");
    assert_eq!(r["decoder"], "false,false,a,TypeError", "{r}");
    assert_eq!(
        r["base64"], "ab,InvalidCharacterError,InvalidCharacterError,",
        "{r}"
    );
}

/// A plugin that hides TIDAL's volume range (HorizontalVolumeSlider:
/// `._nativeRange_ { display: none !important }`, its own slider in its
/// place) keeps the speaker. TIDAL's range is the popup above the speaker,
/// so its box is the open popup's and never the speaker's: what is drawn in
/// a hidden element's box is taken out of the pass, and the speaker was
/// drawn in the range's box.
#[test]
fn the_volume_range_box_is_the_popup_not_the_speaker() {
    use crate::luna::dom_anchors::{self, Frame, PlayerBar, PlayerPart, keys};
    let speaker = [1200.0, 850.0, 32.0, 32.0];
    let popup = [1200.0, 730.0, 32.0, 98.0];
    let tree = |open: bool| {
        let mut bar = PlayerBar::default();
        bar.rects[PlayerPart::Slider as usize] = Some(if open {
            [1200.0, 730.0, 32.0, 152.0]
        } else {
            speaker
        });
        bar.rects[PlayerPart::Mute as usize] = Some(speaker);
        if open {
            bar.rects[PlayerPart::VolumeRange as usize] = Some(popup);
        }
        let frame = Frame {
            player: Some(bar),
            ..Frame::default()
        };
        let tree = dom_anchors::build(&frame);
        let rect = |key: &str| {
            tree.nodes
                .iter()
                .find(|n| n.key == key)
                .and_then(|n| n.rect)
        };
        (rect(keys::VOLUME_RANGE), rect(keys::MUTE))
    };
    assert_eq!(
        tree(false),
        (None, Some(speaker)),
        "closed: no range box over the speaker"
    );
    assert_eq!(
        tree(true),
        (Some(popup), Some(speaker)),
        "open: the popup's box"
    );
}
