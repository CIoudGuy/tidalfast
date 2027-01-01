//! Plugin round 58: Chromium's behaviour as real TIDAL 2.47 runs it, found
//! by using store plugins, each gap proved with a made-up plugin.

use std::time::{Duration, Instant};

use serde_json::json;

use super::super::dom::{DomEvent, DomTarget, Position};
use super::super::dom_anchors::keys;
use super::dom_tests::{
    dom_results as results_now, finish, node, overlay_until, results_until, start, tree,
};

/// A plugin's text field hears the user as a field in Chromium does
/// (measured in real TIDAL on a field of its own): `focus` and `focusin`
/// as it takes the focus; per key `keydown`, `keypress` for a character
/// (its code the character's), `beforeinput` and `textInput` before the
/// text lands and `input` after it, then `keyup`; a key whose `keydown`,
/// `keypress` or `beforeinput` a listener cancels types nothing; Enter
/// sends `beforeinput` and, once the user changed the value, `change`;
/// leaving the field sends `change` (if edited), `blur` and `focusout`,
/// then the next field's `focus` and `focusin`, each naming the other;
/// `document.activeElement` is the field while it has the focus. Before,
/// a field sent only `input` and `change` (twice, the second on blur), and
/// the active element stayed `body`.
#[test]
fn a_text_field_hears_the_user_as_in_chromium() {
    let (luna, _host, dir) = start(
        r##"
const box = document.createElement("div");
const a = document.createElement("input");
const b = document.createElement("input");
box.append(a, b);
const log = [];
const name = (t) => (t === a ? "a" : t === b ? "b" : !t ? "-" : t.localName ?? "?");
for (const t of ["keydown", "keypress", "keyup", "beforeinput", "textInput", "input", "change", "focus", "blur", "focusin", "focusout"])
	document.addEventListener(t, (e) => {
		if (e.target !== a && e.target !== b) return;
		let s = e.type + ":" + name(e.target);
		if (e.key !== undefined) s += ":" + e.key + "/" + e.keyCode + "/" + e.charCode;
		if (e.inputType !== undefined) s += ":" + e.inputType + "/" + e.data;
		if (e.type === "textInput") s += ":" + e.data;
		if (e.relatedTarget !== undefined) s += ":" + name(e.relatedTarget);
		s += ":" + name(document.activeElement) + ":" + (e.bubbles ? "b" : "") + (e.cancelable ? "c" : "") + (e.isTrusted ? "t" : "");
		log.push(s);
		R.log = log.join("|");
	}, true);
a.addEventListener("keydown", (e) => e.key === "k" && e.preventDefault());
a.addEventListener("beforeinput", (e) => e.data === "i" && e.preventDefault());
document.body.appendChild(box);
R.ready = true;
"##,
    );
    results_until(&luna, &dir, 10, |r| r["ready"] == true);
    let o = overlay_until(&luna, 10, |o| o.at("", Position::Append).next().is_some());
    let field = o.at("", Position::Append).next().unwrap();
    let (a, b) = (field.children[0].id, field.children[1].id);
    let send = |id: u64, kind: &str, data: serde_json::Value| {
        luna.dom_event(DomEvent {
            target: DomTarget::Node(id),
            kind: kind.into(),
            data,
        });
    };
    let key = |key: &str, code: &str, extra: serde_json::Value| {
        let mut data = json!({ "key": key, "code": code });
        for (k, v) in extra.as_object().unwrap() {
            data[k] = v.clone();
        }
        luna.dom_event_verdict(
            DomEvent {
                target: DomTarget::Node(a),
                kind: "keystroke".into(),
                data,
            },
            Duration::from_secs(5),
        )
    };
    send(a, "focus", json!({}));
    let typed = key(
        "a",
        "KeyA",
        json!({ "text": "a", "inputType": "insertText" }),
    );
    send(
        a,
        "input",
        json!({ "value": "a", "inputType": "insertText", "data": "a" }),
    );
    send(a, "keyup", json!({ "key": "a", "code": "KeyA" }));
    let k = key(
        "k",
        "KeyK",
        json!({ "text": "k", "inputType": "insertText" }),
    );
    let i = key(
        "i",
        "KeyI",
        json!({ "text": "i", "inputType": "insertText" }),
    );
    let enter = key("Enter", "Enter", json!({ "inputType": "insertLineBreak" }));
    let again = key("Enter", "Enter", json!({ "inputType": "insertLineBreak" }));
    send(
        a,
        "input",
        json!({ "value": "ab", "inputType": "insertText", "data": "b" }),
    );
    send(b, "focus", json!({}));
    send(a, "blur", json!({}));
    send(
        b,
        "input",
        json!({ "value": "q", "inputType": "insertText", "data": "q" }),
    );
    send(
        b,
        "input",
        json!({ "value": "", "inputType": "deleteContentBackward", "data": null }),
    );
    send(b, "blur", json!({}));
    let r = results_until(&luna, &dir, 10, |r| {
        r["log"]
            .as_str()
            .is_some_and(|l| l.ends_with("focusout:b:-:body:bt"))
    });
    finish(luna, dir);
    assert_eq!(
        [typed, k, i, enter, again],
        [
            Some(false),
            Some(true),
            Some(true),
            Some(false),
            Some(false)
        ],
        "{r}"
    );
    let want = [
        "focus:a:-:a:t",
        "focusin:a:-:a:bt",
        "keydown:a:a/65/0:a:bct",
        "keypress:a:a/97/97:a:bct",
        "beforeinput:a:insertText/a:a:bct",
        "textInput:a:a:a:bct",
        "input:a:insertText/a:a:bt",
        "keyup:a:a/65/0:a:bct",
        "keydown:a:k/75/0:a:bct",
        "keydown:a:i/73/0:a:bct",
        "keypress:a:i/105/105:a:bct",
        "beforeinput:a:insertText/i:a:bct",
        "keydown:a:Enter/13/0:a:bct",
        "keypress:a:Enter/13/13:a:bct",
        "beforeinput:a:insertLineBreak/null:a:bct",
        "change:a:a:bt",
        "keydown:a:Enter/13/0:a:bct",
        "keypress:a:Enter/13/13:a:bct",
        "beforeinput:a:insertLineBreak/null:a:bct",
        "input:a:insertText/b:a:bt",
        "change:a:body:bt",
        "blur:a:b:body:t",
        "focusout:a:b:body:bt",
        "focus:b:a:b:t",
        "focusin:b:a:b:bt",
        "input:b:insertText/q:b:bt",
        "input:b:deleteContentBackward/null:b:bt",
        "blur:b:-:body:t",
        "focusout:b:-:body:bt",
    ];
    let got: Vec<&str> = r["log"].as_str().unwrap().split('|').collect();
    assert_eq!(got, want, "{r}");
}

/// A plugin element a plugin puts straight into an app element (a button
/// in the player bar's row) has its own box: a read of it asks the UI
/// where it drew the element and waits for the answer, and
/// `elementFromPoint` finds it there. Both answered with the app element's
/// box and the app element, so a plugin that measures its button to place
/// a menu put the menu at the row's corner.
#[test]
fn a_plugin_element_in_an_app_row_reads_its_own_box() {
    let (luna, _host, dir) = start(
        r#"
const go = () => {
	const row = document.querySelector('[data-test="footer-player"]');
	if (!row) return setTimeout(go, 20);
	const a = document.createElement("button");
	const b = document.createElement("button");
	a.textContent = "A";
	b.textContent = "B";
	row.append(a, b);
	setTimeout(() => {
		const r = b.getBoundingClientRect();
		R.box = [r.left, r.top, r.width, r.height];
		R.hit = document.elementFromPoint(115, 735) === a ? "a" : String(document.elementFromPoint(115, 735)?.localName);
	}, 100);
};
setTimeout(go, 300);
"#,
    );
    let t0 = Instant::now();
    luna.set_layout_clock(t0);
    let mut t = tree();
    node(&mut t, keys::FOOTER).rect = Some([0.0, 700.0, 800.0, 90.0]);
    luna.sync_dom(t.clone());
    let end = Instant::now() + Duration::from_secs(10);
    let mut drawn = 0;
    loop {
        let o = luna.dom_overlay();
        if o.version > drawn {
            drawn = o.version;
            luna.drawing_boxes(drawn);
            let ids: Vec<u64> = o.at(keys::FOOTER, Position::Append).map(|n| n.id).collect();
            t.node_rects = o
                .measure
                .iter()
                .filter_map(|id| {
                    let at = ids.iter().position(|n| n == id)?;
                    Some((*id, [100.0 + 40.0 * at as f32, 720.0, 30.0, 30.0]))
                })
                .collect();
            t.laid_out = drawn;
            luna.sync_dom(t.clone());
        }
        if !results_now(&dir)["hit"].is_null() {
            break;
        }
        assert!(Instant::now() < end, "no answer: {}", results_now(&dir));
        std::thread::sleep(Duration::from_millis(1));
    }
    let r = results_until(&luna, &dir, 10, |r| !r["hit"].is_null());
    finish(luna, dir);
    let numbers: Vec<f64> = r["box"]
        .as_array()
        .map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect())
        .unwrap_or_default();
    assert_eq!(numbers, [140.0, 720.0, 30.0, 30.0], "{r}");
    assert_eq!(r["hit"], "a", "{r}");
}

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

/// A worker's message reaches the worker's `onmessage` once, and its reply
/// the page's `onmessage` once, as in Chromium. Each ran twice (called
/// directly and again as the target's event handler), so a worker that
/// closes what it was sent met it closed on the second run.
#[test]
fn a_worker_message_is_handled_once() {
    let (luna, _host, dir) = start(
        r#"
const src = "let n = 0; self.onmessage = (e) => { n++; postMessage([e.data, n]); };";
const w = new Worker(URL.createObjectURL(new Blob([src], { type: "text/javascript" })), { type: "module" });
const got = [];
w.onmessage = (e) => {
	got.push(JSON.stringify(e.data));
	R.log = got.join("|");
};
w.postMessage("a");
setTimeout(() => {
	R.done = got.join("|");
	w.terminate();
}, 1500);
"#,
    );
    let r = results_until(&luna, &dir, 20, |r| !r["done"].is_null());
    finish(luna, dir);
    assert_eq!(r["done"], "[\"a\",1]", "{r}");
}

/// A worker's script may be a blob of any type, and most plugins give theirs
/// none; only a module has to be one of JavaScript.
#[test]
fn a_worker_runs_a_script_blob_of_any_type() {
    let (luna, _host, dir) = start(
        r#"
const ask = (type, options) =>
	new Promise((done) => {
		const w = new Worker(URL.createObjectURL(new Blob(["postMessage('ran')"], { type })), options);
		w.onmessage = (e) => done(e.data);
		w.onerror = () => done("refused");
	});
R.log = [
	await ask(""),
	await ask("text/plain"),
	await ask("text/javascript"),
	await ask("", { type: "module" }),
	await ask("text/javascript", { type: "module" }),
].join();
"#,
    );
    let r = results_until(&luna, &dir, 20, |r| !r["log"].is_null());
    finish(luna, dir);
    assert_eq!(r["log"], "ran,ran,ran,refused,ran");
}

/// `localStorage` and `sessionStorage` are Chromium's Storage objects: the
/// methods live on `Storage.prototype`, each stored item is a property of
/// the object (`localStorage.k`, `"k" in localStorage`, `Object.keys`,
/// `delete`, `JSON.stringify`), an assignment stores an item, an item
/// never hides a method, and `Storage` cannot be constructed. They were
/// plain objects: `Object.keys(localStorage)` listed their methods and a
/// stored item could only be read with `getItem`.
#[test]
fn local_storage_is_a_storage_object() {
    let (luna, _host, dir) = start(
        r#"
const out = [];
for (const s of [localStorage, sessionStorage]) {
	s.setItem("t58a", "1");
	s.t58b = 2;
	const keys = Object.keys(s).filter((k) => k.startsWith("t58")).sort().join("+");
	const json = JSON.parse(JSON.stringify(s));
	s.setItem("getItem", "x");
	const shadow = typeof s.getItem + "/" + s.getItem("getItem") + "/" + Object.keys(s).includes("getItem");
	const before = s.length;
	delete s.t58b;
	const r = [keys, s.t58a, "t58b" in s, json.t58b, Object.getPrototypeOf(s) === Storage.prototype, Object.prototype.toString.call(s), shadow, before - s.length, s.t58b];
	s.removeItem("t58a");
	s.removeItem("getItem");
	out.push(r.join(","));
}
let made;
try {
	new Storage();
	made = "made";
} catch (e) {
	made = e.name;
}
let missing;
try {
	localStorage.getItem();
	missing = "ok";
} catch (e) {
	missing = e.name;
}
R.log = out.join("|") + "|" + made + "," + missing;
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["log"].is_null());
    finish(luna, dir);
    let one = "t58a+t58b,1,false,2,true,[object Storage],function/x/false,1,";
    assert_eq!(r["log"], format!("{one}|{one}|TypeError,TypeError"), "{r}");
}
