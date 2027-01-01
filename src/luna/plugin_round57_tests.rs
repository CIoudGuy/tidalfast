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

/// An `on*` handler is told what it is on (`e.target.result` is how a
/// FileReader is read), stands among the listeners where it was set, and one
/// that throws stops no other. Expected values are Edge's.
#[test]
fn handlers_are_told_their_target() {
    let (r, ..) = run(
        "Compat",
        r#"
R.reader = await new Promise((done) => {
	const f = new FileReader();
	const log = [];
	f.addEventListener("load", () => log.push("a"));
	f.onload = (e) => log.push(e.target === f && e.target.result);
	f.addEventListener("load", () => log.push("b"));
	f.onloadend = () => done(log.join());
	f.readAsText(new Blob(["x"]));
});
const c = new AbortController();
const log = [];
c.signal.addEventListener("abort", () => log.push("a"));
c.signal.onabort = (e) => {
	log.push(e.target === c.signal);
	throw new Error("in onabort");
};
c.signal.addEventListener("abort", () => log.push("b"));
c.abort();
R.signal = log.join();
R.port = await new Promise((done) => {
	const { port1, port2 } = new MessageChannel();
	const log = [];
	port2.addEventListener("message", () => log.push("a"));
	port2.onmessage = (e) => {
		log.push(e.target === port2, e.data);
		done(log.join());
	};
	port1.postMessage(1);
});
R.done = true;
"#,
    );
    assert_eq!(r["reader"], "a,x,b", "{r}");
    assert_eq!(r["signal"], "a,true,b", "{r}");
    assert_eq!(r["port"], "a,true,1", "{r}");
}

/// `url.searchParams` is one object for the URL's whole life: what is added
/// to it after another part of the URL changed is in the URL.
#[test]
fn search_params_stay_the_urls_own() {
    let (r, ..) = run(
        "Compat",
        r#"
const url = new URL("https://a.b/?x=1");
const query = url.searchParams;
url.pathname = "/api";
query.set("y", "2");
const after = url.href;
url.search = "?z=3";
const read = query.toString();
url.href = "https://c.d/?w=4";
query.append("v", "5");
R.url = [after, read, url.href, url.searchParams === query].join(" ");
R.done = true;
"#,
    );
    assert_eq!(
        r["url"], "https://a.b/api?x=1&y=2 z=3 https://c.d/?w=4&v=5 true",
        "{r}"
    );
}

/// A stream of text in another encoding than UTF-8 is decoded piece by piece,
/// not from its start at every piece: 4 MB in pieces of 4 kB took many
/// seconds. A character cut between two pieces still comes out whole.
#[test]
fn legacy_text_streams_without_starting_over() {
    let (r, ..) = run(
        "Compat",
        r#"
const piece = new Uint8Array(4096).fill(0xe9);
const latin = new TextDecoder("latin1");
const began = performance.now();
let length = 0;
for (let i = 0; i < 1024; i++) length += latin.decode(piece, { stream: true }).length;
R.latin = [length + latin.decode().length, performance.now() - began < 4000].join();
const bytewise = (label, bytes) => {
	const d = new TextDecoder(label);
	let out = "";
	for (const b of bytes) out += d.decode(new Uint8Array([b]), { stream: true });
	return out + d.decode();
};
R.cut = [
	bytewise("shift_jis", [0x93, 0xfa, 0x0a, 0x96, 0x7b, 0x20, 0x93, 0xfa]),
	bytewise("gb18030", [0x81, 0x30, 0x81, 0x30, 0x0a, 0xd6, 0xd0]),
	bytewise("iso-2022-jp", [0x1b, 0x24, 0x42, 0x46, 0x7c, 0x4b, 0x5c, 0x1b, 0x28, 0x42, 0x0a, 0x61]),
	bytewise("euc-kr", [0xc7, 0xd1, 0x0a, 0xc7]),
].join("|");
R.done = true;
"#,
    );
    assert_eq!(r["latin"], "4194304,true", "{r}");
    assert_eq!(r["cut"], "日\n本 日|\u{80}\n中|日本\na|한\n\u{fffd}", "{r}");
}

/// A `data:` address of some megabytes, as a canvas gives its picture, is
/// fetched. Each byte of it was first put into a list, which ran the runtime
/// out of memory.
#[test]
fn a_large_data_address_is_fetched() {
    let (r, ..) = run(
        "Compat",
        r#"
const data = btoa("x".repeat(12 << 20));
const bytes = await (await fetch("data:image/png;base64," + data)).arrayBuffer();
R.large = [bytes.byteLength, new Uint8Array(bytes)[bytes.byteLength - 1]].join();
R.escapes = [
	await (await fetch("data:,a%20b%zz%4%41%")).text(),
	await (await fetch("data:;base64,aGk%3D")).text(),
	await (await fetch("data:;base64, aG k=")).text(),
].join("|");
R.done = true;
"#,
    );
    assert_eq!(r["large"], "12582912,120", "{r}");
    assert_eq!(r["escapes"], "a b%zz%4A%|hi|hi", "{r}");
}

/// Each IndexedDB request's event is a task of its own: what one's promise
/// goes on to do, listening to the next request among it, comes first.
#[test]
fn a_database_request_may_be_listened_to_after_the_one_before() {
    let (r, ..) = run(
        "Compat",
        r#"
const got = (req) => new Promise((done) => (req.onsuccess = () => done(req.result)));
const open = indexedDB.open("later");
open.onupgradeneeded = () => open.result.createObjectStore("s");
const db = await got(open);
const store = db.transaction("s", "readwrite").objectStore("s");
store.put("A", "a");
store.put("B", "b");
const a = store.get("a");
const b = store.get("b");
R.both = await Promise.race([
	(async () => (await got(a)) + (await got(b)))(),
	new Promise((done) => setTimeout(() => done("never told"), 3000)),
]);
R.done = true;
"#,
    );
    assert_eq!(r["both"], "AB", "{r}");
}

/// Each timer is a task of its own: what its promises go on to do comes
/// before the next timer, though both came due meanwhile.
#[test]
fn a_timers_promises_come_before_the_next_timer() {
    let (r, ..) = run(
        "Compat",
        r#"
const log = [];
setTimeout(() => Promise.resolve().then(() => log.push("one's promise")), 1);
setTimeout(() => log.push("two"), 1);
const until = performance.now() + 20;
while (performance.now() < until);
await new Promise((done) => setTimeout(done, 5));
R.order = log.join();
R.done = true;
"#,
    );
    assert_eq!(r["order"], "one's promise,two", "{r}");
}

/// Aborting a fetch cuts its answer's body off for as long as it is not read,
/// though all of it came along with the answer. Expected values are Edge's.
#[test]
fn an_abort_after_the_answer_cuts_its_body_off() {
    let (r, ..) = run(
        "Compat",
        r#"
const cases = {
	before: (res, c) => (c.abort(), res.text()),
	during: (res, c) => {
		const text = res.text();
		c.abort();
		return text;
	},
	stream: (res, c) => (c.abort(), res.body.getReader().read().then((r) => r.done)),
	reason: (res, c) => (c.abort(new RangeError("mine")), res.json()),
	after: async (res, c) => {
		const text = await res.text();
		c.abort();
		return text;
	},
};
const out = [];
for (const url of ["data:text/plain,hello", "https://fake.test/hello"])
	for (const [name, go] of Object.entries(cases)) {
		const c = new AbortController();
		const res = await fetch(url, { signal: c.signal });
		out.push(await go(res, c).then((v) => `${name}: ${typeof v}`, (e) => `${name}: ${e.name}`));
	}
R.out = out.join();
R.done = true;
"#,
    );
    let each =
        "before: AbortError,during: AbortError,stream: AbortError,reason: RangeError,after: string";
    assert_eq!(r["out"], format!("{each},{each}"), "{r}");
}

/// A copy has the holes, the names and the own `__proto__` of what it was
/// made from, whatever the object calls itself. Expected values are Edge's.
#[test]
fn a_structured_clone_is_a_faithful_copy() {
    let (r, ..) = run(
        "Compat",
        r#"
const holes = [1, , 3];
holes.name = "n";
const h = structuredClone(holes);
const own = structuredClone(JSON.parse('{"__proto__": {"x": 1}, "y": 2}'));
const loop = { list: [] };
loop.list.push(loop, new Date(5), new Map([[loop, new Set([1])]]));
const l = structuredClone(loop);
class Kind {
	z = 1;
}
const k = structuredClone(new Kind());
R.out = [
	[h.length, 1 in h, h.name],
	[Object.keys(own).join("+"), Object.getPrototypeOf(own) === Object.prototype, own.y],
	[l !== loop, l.list[0] === l, l.list[1].getTime(), l.list[2].get(l).has(1)],
	[k instanceof Kind, k.z, structuredClone({ [Symbol.toStringTag]: "Date", v: 1 }).v],
].join(" ");
R.done = true;
"#,
    );
    assert_eq!(
        r["out"], "3,false,n __proto__+y,true,2 true,true,5,true false,1,1",
        "{r}"
    );
}
