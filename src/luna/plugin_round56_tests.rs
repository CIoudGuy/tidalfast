//! Plugin round 56: the Luna surface as real TIDAL 2.47 + TidaLuna has it
//! (the conformance probe's differences), each proved with a made-up plugin.

use super::run;

/// `@luna/dev` is there as in TidaLuna: its storage switches the IPC and
/// redux logs, its Settings is a component, native debugging (Electron's
/// inspector) fails as a missing handler does.
#[test]
fn luna_dev_is_a_module() {
    let (r, ..) = run(
        "Compat",
        r#"
const dev = luna.core.modules["@luna/dev"];
R.same = luna.dev === dev;
R.keys = Object.keys(dev).sort().join(",");
dev.storage.logIPCFromRender = true;
R.render = dev.storage.logIPCFromRender;
await dev.stopRenderIpcLog();
R.stopped = dev.storage.logIPCFromRender;
R.debug = await dev.startNativeDebugging().then(() => "resolved", () => "rejects");
R.events = typeof (await dev.getRenderIPCEvents());
R.done = true;
"#,
    );
    assert_eq!(r["same"], true, "{r}");
    assert_eq!(
        r["keys"],
        "Settings,errSignal,getNativeIPCEvents,getRenderIPCEvents,startNativeDebugging,startNativeIPCLog,startRenderIpcLog,stopNativeIPCLog,stopRenderIpcLog,storage,trace,unloads",
        "{r}"
    );
    assert_eq!(r["render"], true, "{r}");
    assert_eq!(r["stopped"], false, "{r}");
    assert_eq!(r["debug"], "rejects", "{r}");
    assert_eq!(r["events"], "object", "{r}");
}

/// The rest of TIDAL 2.47's state is there with TIDAL's fields: slices
/// the app has no part in (blocks, dialog, the API caches, ...), the
/// settings TIDAL keeps (sidebar sort, crossfade, urls), the session's
/// fields and the entity tables.
#[test]
fn the_state_has_tidals_other_slices_and_fields() {
    let (r, ..) = run(
        "Compat",
        r#"
const s = lib.redux.store.getState();
R.slices = ["blocks", "contextMenu", "dialog", "homepage", "lastFm", "marketplace", "musicAssistant", "navigationTrace", "onboarding", "profileAppearance", "selection", "sessionApi", "stripe", "tidalApi", "tidalOpenPlatformApi", "upload", "chromeCast", "cloudQueueV2", "artists"].filter((k) => typeof s[k] !== "object" || s[k] === null).join(",");
R.settings = [s.settings.sidebarPlaylistsView, s.settings.crossfadeEnabled, s.settings.urls.help, s.settings.compactPlayerSize].join(",");
R.session = ["oAuthAccessToken", "restoreUnavailable", "username", "experimentationVisitorId"].map((k) => k in s.session).join(",");
R.entities = [typeof s.entities.albums.entities, Array.isArray(s.entities.playlists.ids), typeof s.entities.lyrics].join(",");
R.misc = [s.cloudQueue.repeatMode, s.tidalApi.config.reducerPath, Array.isArray(s.dialog.currentDialogs), s.modal.currentModal, typeof s.search.genres].join(",");
R.done = true;
"#,
    );
    assert_eq!(r["slices"], "", "{r}");
    assert_eq!(
        r["settings"], "ALL_WITH_FOLDERS,false,https://tidal.com/help,184",
        "{r}"
    );
    assert_eq!(r["session"], "true,true,true,true", "{r}");
    assert_eq!(r["entities"], "object,true,object", "{r}");
    assert_eq!(r["misc"], "off,tidalApi,true,,object", "{r}");
}

/// TIDAL's player object (`PlayState.activePlayer`): its getters read the
/// app's playback, what only TIDAL's web player can do fails with
/// NotSupportedError (rejects when TIDAL's is async), never silently.
/// TidaLuna's arities and members around it: `TidalApi.fetch` and
/// `oby.for`, `LunaSelectItem`'s render, `StyleTag.createElement`,
/// `oby.observable`, and `MediaItem`'s own `download`/`updateFormat`.
#[test]
fn the_player_object_and_lib_members_are_tidals() {
    let (r, ..) = run(
        "Compat",
        r#"
const p = lib.PlayState.activePlayer;
const proto = Object.getPrototypeOf(p);
R.levels = [proto.constructor.name, Object.getPrototypeOf(proto).constructor.name, Object.getOwnPropertyNames(p).sort().join("/")].join(",");
R.getters = [typeof p.currentTime, p.duration === null || typeof p.duration === "number", typeof p.volume, p.volume <= 1, p.isActivePlayer, p.expired, p.prefetched, p.nextItem, p.hasNextItem(), p.ready instanceof Promise, p.getPosition() === p.currentTime].join(",");
R.arity = [p.next.length, p.load.length, p.seek.length, p.setStateToXIfNotYInZMs.length, lib.TidalApi.fetch.length, luna.core.modules.oby.for.length, luna.ui.LunaSelectItem.render.length].join(",");
R.load = await p.load({}, 0).then(() => "loaded", (e) => e.name);
R.next = await p.next({}).then(() => "skipped", (e) => e.name);
try {
	p.abandon();
	R.abandon = "ran";
} catch (e) {
	R.abandon = e.name;
}
try {
	p.outputDeviceType = "x";
	R.device = "set";
} catch (e) {
	R.device = e.name;
}
const tag = new lib.StyleTag("r56tag", new Set());
const made = tag.createElement();
R.styleTag = [typeof lib.StyleTag.prototype.createElement, made.id, made.tagName].join(",");
R.observable = luna.core.modules.oby.observable === luna.core.modules.oby.$;
const mi = new lib.MediaItem("1", { id: 1, title: "x" }, "track");
const own = (k) => Object.prototype.hasOwnProperty.call(mi, k);
R.mediaItem = [own("download"), own("updateFormat"), "download" in lib.MediaItem.prototype, "updateFormat" in lib.MediaItem.prototype, mi.download.length].join(",");
R.done = true;
"#,
    );
    assert_eq!(
        r["levels"], "NativePlayer,BasePlayer,name/playbackEngineHandlerAttached",
        "{r}"
    );
    assert_eq!(
        r["getters"], "number,true,number,true,true,false,false,,,true,true",
        "{r}"
    );
    assert_eq!(r["arity"], "1,2,1,3,0,2,2", "{r}");
    assert_eq!(r["load"], "NotSupportedError", "{r}");
    assert_eq!(r["next"], "NotSupportedError", "{r}");
    assert_eq!(r["abandon"], "NotSupportedError", "{r}");
    assert_eq!(r["device"], "NotSupportedError", "{r}");
    assert_eq!(r["styleTag"], "function,r56tag,STYLE", "{r}");
    assert_eq!(r["observable"], true, "{r}");
    assert_eq!(r["mediaItem"], "true,true,false,false,0", "{r}");
}

/// The DOM members Chromium has and dom.js did not: interface constants,
/// reflected attributes (ARIA null when absent, `inert`, `contentEditable`,
/// `maxLength`), the tab order, form controls as TIDAL's Chromium runs them
/// (select and option state, textarea, a form's elements and validity, a
/// dialog), an anchor's address parts, tables, character data editing,
/// attribute nodes, the document's collections and doctype, and the event
/// classes' init dictionaries. Expected values are real TIDAL's answers.
#[test]
fn the_dom_has_chromiums_members() {
    let (r, ..) = run(
        "Compat",
        r#"
const c = document.createElement("div");
R.consts = [Node.ATTRIBUTE_NODE, c.DOCUMENT_POSITION_CONTAINS, Event.AT_TARGET, new Event("x").BUBBLING_PHASE, KeyboardEvent.DOM_KEY_LOCATION_NUMPAD, Range.END_TO_START, CSSRule.KEYFRAMES_RULE, HTMLMediaElement.HAVE_ENOUGH_DATA].join(",");
const d = document.createElement("div");
d.ariaLabel = "L";
d.inert = true;
d.contentEditable = "true";
const inp = document.createElement("input");
inp.maxLength = 4;
inp.readOnly = true;
R.reflect = [d.outerHTML, d.isContentEditable, inp.outerHTML, document.createElement("div").ariaChecked, c.ariaLabel, document.createElement("div").tabIndex, document.createElement("button").tabIndex, document.createElement("input").maxLength].join("|");
try {
	inp.maxLength = -2;
	R.negative = "set";
} catch (e) {
	R.negative = e.name;
}
const s = document.createElement("select");
s.innerHTML = "<option value=a>A</option><option selected>B</option><option value=c>C</option>";
const sel = [s.value, s.selectedIndex, s.options.length, s.length, s.type];
s.value = "c";
sel.push(s.selectedIndex, s.options[2].selected);
s.value = "zz";
sel.push(s.selectedIndex, JSON.stringify(s.value));
s.selectedIndex = 0;
sel.push(s.value, s.options[1].text, s.options[1].index);
R.select = sel.join(",");
const i = document.createElement("input");
const iv = [i.type, i.value];
i.setAttribute("value", "a");
iv.push(i.value, i.defaultValue);
i.type = "number";
iv.push(i.value);
i.type = "bogus";
iv.push(i.type);
const cb = document.createElement("input");
cb.type = "checkbox";
iv.push(cb.value);
R.input = iv.join(",");
const t = document.createElement("textarea");
t.textContent = "x";
t.value = "yz";
R.textarea = [t.defaultValue, t.textLength, t.type, t.rows, t.cols].join(",");
const f = document.createElement("form");
f.innerHTML = "<input name=a value=1><input name=b type=checkbox checked><select name=c><option>z</option></select><button>go</button>";
const b = f.querySelector("button");
R.form = [f.elements.length, f.length, f.method, f.enctype, b.type, b.form === f].join(",");
const req = document.createElement("input");
req.required = true;
const val = [typeof req.validity, req.validity.valueMissing, req.checkValidity(), req.willValidate];
req.value = "x";
val.push(req.validity.valid);
req.setCustomValidity("no");
val.push(req.validity.customError, req.validationMessage);
R.validity = val.join(",");
const dlg = document.createElement("dialog");
const dv = [dlg.open];
dlg.show();
dv.push(dlg.open, dlg.hasAttribute("open"));
dlg.close("rv");
dv.push(dlg.open, dlg.returnValue);
R.dialog = dv.join(",");
const a = document.createElement("a");
a.href = "https://u@x.y:81/p/q?s=1#h";
R.anchor = [a.protocol, a.host, a.hostname, a.port, a.pathname, a.search, a.hash, a.origin, a.username].join(",");
const tb = document.createElement("table");
const row = tb.insertRow();
const cell = row.insertCell();
R.table = [tb.rows.length, tb.tBodies.length, row.parentNode.tagName, cell.tagName, row.rowIndex, cell.cellIndex].join(",");
const tx = document.createTextNode("hello");
document.createElement("p").appendChild(tx);
tx.insertData(1, "X");
tx.deleteData(0, 1);
tx.replaceData(0, 1, "YY");
R.text = tx.data;
const host = document.createElement("div");
host.setAttribute("data-k", "1");
const node = host.getAttributeNode("data-k");
node.value = "2";
const made = document.createAttribute("title");
made.value = "T";
host.setAttributeNode(made);
R.attrs = [node.nodeType, node.ownerElement === host, host.getAttribute("data-k"), host.title, host.attributes.getNamedItem("title") === made, host.attributes.length].join(",");
R.document = [document.doctype.name, document.doctype.nodeType, Array.isArray(document.forms), document.charset, document.xmlVersion, document.webkitHidden === document.hidden].join(",");
try {
	document.createCDATASection("x");
	R.cdata = "made";
} catch (e) {
	R.cdata = e.name;
}
const m = new MessageEvent("m");
const pr = new ProgressEvent("p");
R.events = [m.data, m.origin, Array.isArray(m.ports), pr.loaded, pr.lengthComputable, new ErrorEvent("e").lineno, typeof HashChangeEvent, new TransitionEvent("t").elapsedTime].join(",");
R.done = true;
"#,
    );
    assert_eq!(r["consts"], "2,8,2,3,3,3,7,4", "{r}");
    assert_eq!(
        r["reflect"],
        r#"<div aria-label="L" inert="" contenteditable="true"></div>|true|<input maxlength="4" readonly="">|||-1|0|-1"#,
        "{r}"
    );
    assert_eq!(r["negative"], "IndexSizeError", "{r}");
    assert_eq!(
        r["select"], r#"B,1,3,3,select-one,2,true,-1,"",a,B,1"#,
        "{r}"
    );
    assert_eq!(r["input"], "text,,a,a,,text,on", "{r}");
    assert_eq!(r["textarea"], "x,2,textarea,2,20", "{r}");
    assert_eq!(
        r["form"], "4,4,get,application/x-www-form-urlencoded,submit,true",
        "{r}"
    );
    assert_eq!(r["validity"], "object,true,false,true,true,true,no", "{r}");
    assert_eq!(r["dialog"], "false,true,true,false,rv", "{r}");
    assert_eq!(
        r["anchor"], "https:,x.y:81,x.y,81,/p/q,?s=1,#h,https://x.y:81,u",
        "{r}"
    );
    assert_eq!(r["table"], "1,1,TBODY,TD,0,0", "{r}");
    assert_eq!(r["text"], "YYello", "{r}");
    assert_eq!(r["attrs"], "2,true,2,T,true,2", "{r}");
    assert_eq!(r["document"], "html,10,true,UTF-8,,true", "{r}");
    assert_eq!(r["cdata"], "NotSupportedError", "{r}");
    assert_eq!(r["events"], ",,true,0,false,0,function,0", "{r}");
}
