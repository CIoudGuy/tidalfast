//! Plugin round 55: the Luna surface as real TIDAL 2.47 + TidaLuna has it
//! (the conformance probe's differences), each proved with a made-up plugin.

use serde_json::json;

use super::run;

/// Luna's Signal (errSignal, a plugin's `loading`, `loadError`,
/// `_liveReload`, `_enabled`): `value` and `_observers` are its own, an
/// observer is called at once with the value and then with (next,
/// previous), and setting the same value again calls nobody. A plugin's
/// record is TIDAL's: built from (name, store), with `_enabled`,
/// `onSetEnabled`, `_unloads`, `loadSemaphore`, `unloads` a getter and
/// the reload-loop and loading methods.
#[test]
fn signals_and_plugin_records_are_lunas() {
    let (r, ..) = run(
        "Compat",
        r#"
const { LunaPlugin } = core;
const Signal = lib.errSignal.constructor;
const s = new Signal(1);
const heard = [];
const off = s.onValue((next, prev) => heard.push(`${next}<${prev}`));
s._ = 2;
s._ = 2;
s._ = 3;
off();
s._ = 4;
R.signal = [Object.getOwnPropertyNames(s).sort().join(","), s.value, heard.join(" ")].join("|");
const errs = lib.errSignal;
R.errSignal = [Object.prototype.hasOwnProperty.call(errs, "value"), errs._observers instanceof Set].join(",");
const me = LunaPlugin.getByName("Compat");
R.ctor = LunaPlugin.length;
R.own = ["_enabled", "onSetEnabled", "onSetLiveReload", "_unloads", "loadSemaphore", "_liveReload", "fetching"].map((k) => Object.prototype.hasOwnProperty.call(me, k)).join(",");
const d = (k) => Object.getOwnPropertyDescriptor(LunaPlugin.prototype, k);
R.proto = [typeof d("unloads")?.get, typeof d("unload")?.value, typeof d("fetchPackage")?.value, typeof d("loadExports")?.value, typeof d("startReloadLoop")?.value, typeof d("stopReloadLoop")?.value].join(",");
// While its module runs, a plugin has no exports yet: its own set.
R.unloads = me.unloads === me._unloads && me._unloads instanceof Set;
R.enabled = [me.enabled, me._enabled._, me.liveReload, me._liveReload.value].join(",");
let seen;
const unsub = me.onSetEnabled((v) => (seen = v));
unsub();
R.onSetEnabled = seen;
const release = await me.loadSemaphore.obtain();
let second = false;
const waiting = me.loadSemaphore.obtain().then((r2) => ((second = true), r2()));
await new Promise((res) => setTimeout(res, 20));
R.semaphore = String(second);
release();
await waiting;
R.semaphore += "," + second;
R.done = true;
"#,
    );
    assert_eq!(r["signal"], "_observers,value|4|1<1 2<1 3<2", "{r}");
    assert_eq!(r["errSignal"], "true,true", "{r}");
    assert_eq!(r["ctor"], 2, "{r}");
    assert_eq!(r["own"], "true,true,true,true,true,true,true", "{r}");
    assert_eq!(
        r["proto"], "function,function,function,function,function,function",
        "{r}"
    );
    assert_eq!(r["unloads"], true, "{r}");
    assert_eq!(r["enabled"], "true,true,false,false", "{r}");
    assert_eq!(r["onSetEnabled"], json!(true), "{r}");
    assert_eq!(r["semaphore"], "false,true", "{r}");
}

/// oby as TidaLuna's: an effect runs on a later turn and again (once) after
/// what it read changed, an observable or a store's key; setting the same
/// value tells nobody; a memo is lazy and read fresh; roots, cleanups,
/// contexts, readonly observables, selectors and the control-flow helpers
/// behave as TIDAL's oby does (the probe's read-only checks there).
#[test]
fn oby_is_a_reactive_core_as_tidals() {
    let (r, ..) = run(
        "Compat",
        r#"
const o = luna.core.modules.oby;
const $ = o.default;
const tick = () => new Promise((res) => setTimeout(res, 5));
await o.root(async (dispose) => {
	const a = $(1);
	const log = [];
	o.effect(() => void log.push(a()));
	R.effSync = log.join(",");
	a(2);
	await tick();
	R.effTick = log.join(",");
	a(2);
	await tick();
	a((v) => v + 1);
	await tick();
	R.effUpdater = log.join(",");
	let runs = 0;
	const m = o.memo(() => (runs++, a() * 10));
	R.memo = [runs, m(), runs, (a(5), runs), m(), runs].join(",");
	const s = o.store({ nested: { y: 2 } });
	const slog = [];
	o.effect(() => void slog.push(s.nested.y));
	await tick();
	s.nested.y = 3;
	R.storeSync = slog.join(",");
	await tick();
	R.storeTick = slog.join(",");
	R.kinds = [o.isStore(s), o.isStore({}), o.isObservable(a), o.isObservable(() => 1), o.isObservable(m)].join(",");
	const clog = [];
	const b = $(0);
	o.effect(() => {
		const v = b();
		o.cleanup(() => clog.push("c" + v));
		return () => clog.push("r" + v);
	});
	await tick();
	b(1);
	await tick();
	R.cleanups = clog.join(",");
	R.root = o.root(() => 42);
	const key = Symbol("k");
	R.ctx = o.context({ [key]: 7 }, () => o.context(key));
	R.flow = [o.if(a, "y", "n")(), o.ternary(() => false, "y", "n")(), o.switch(() => 2, [[1, "one"], [2, "two"], ["def"]])(), JSON.stringify(o.for([1, 2], (x) => x * 2)())].join("|");
	R.get = [o.get(a), o.get(5), o.get(() => 6)].join(",");
	const ro = o.readonly(a);
	try {
		ro(3);
		R.readonly = "written";
	} catch (e) {
		R.readonly = e.message;
	}
	const sel = o.selector(a);
	R.selector = [sel(5)(), sel(6)()].join(",");
	R.bool = o.boolean(() => 0)();
	R.owner = [o.owner().isRoot, o.owner().isComputation, o.disposed()(), o.isBatching()].join(",");
	R.unwrap = [o.store.unwrap(s) === s, JSON.stringify(o.store.unwrap(s))].join("|");
	dispose();
});
const after = $(1);
const seen = [];
const stop = o.root((dispose) => (o.effect(() => void seen.push(after())), dispose));
await tick();
stop();
after(2);
await tick();
R.disposed = seen.join(",");
R.done = true;
"#,
    );
    assert_eq!(r["effSync"], "", "{r}");
    assert_eq!(r["effTick"], "2", "{r}");
    assert_eq!(r["effUpdater"], "2,3", "{r}");
    assert_eq!(r["memo"], "0,30,1,1,50,2", "{r}");
    assert_eq!(r["storeSync"], "2", "{r}");
    assert_eq!(r["storeTick"], "2,3", "{r}");
    assert_eq!(r["kinds"], "true,false,true,false,true", "{r}");
    assert_eq!(r["cleanups"], "r0,c0", "{r}");
    assert_eq!(r["root"], 42, "{r}");
    assert_eq!(r["ctx"], 7, "{r}");
    assert_eq!(r["flow"], "y|n|two|[2,4]", "{r}");
    assert_eq!(r["get"], "5,5,6", "{r}");
    assert_eq!(
        r["readonly"], "A readonly Observable can not be updated",
        "{r}"
    );
    assert_eq!(r["selector"], "true,false", "{r}");
    assert_eq!(r["bool"], false, "{r}");
    assert_eq!(r["owner"], "false,false,false,false", "{r}");
    assert_eq!(r["unwrap"], "false|{\"nested\":{\"y\":3}}", "{r}");
    assert_eq!(r["disposed"], "1", "{r}");
}

/// React as TIDAL's (19): createElement, cloneElement, the class
/// components and the hooks take React's arguments; useImperativeHandle
/// hands the ref its handle, useActionState runs the action with the last
/// state, the compiler runtime's cache keeps its slots, `<Activity
/// mode="hidden">` keeps its elements out of sight, memo's compare is null by
/// default and PureComponent is marked pure.
#[test]
fn react_is_reacts_19_surface() {
    let (r, ..) = run(
        "Compat",
        r#"
const React = luna.core.modules.react;
const { createRoot } = luna.core.modules["react-dom/client"];
const h = React.createElement;
const tick = () => new Promise((res) => setTimeout(res, 20));
R.arity = [h.length, React.cloneElement.length, React.Component.length, React.PureComponent.length, React.useImperativeHandle.length, React.useSyncExternalStore.length, React.useActionState.length, React.useDeferredValue.length, React.useOptimistic.length, createRoot.length, React.Component.prototype.forceUpdate.length].join(",");
R.members = [typeof React.cache, React.cacheSignal(), typeof React.Activity, typeof React.__COMPILER_RUNTIME.c, typeof React.__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE.H.useState, React.PureComponent.prototype.isPureReactComponent, React.memo(() => null).compare].join(",");
R.children = h("i", null, "a", "b").props.children.join("");
const ref = React.createRef();
let act;
let compiled;
const Child = React.forwardRef((props, r) => {
	React.useImperativeHandle(r, () => ({ hello: () => "hi" }), []);
	return h("b", null, "child");
});
const App = () => {
	const [state, dispatch] = React.useActionState(async (prev, n) => prev + n, 1);
	act = dispatch;
	const c = React.__COMPILER_RUNTIME.c(1);
	if (c[0] === Symbol.for("react.memo_cache_sentinel")) c[0] = {};
	compiled ??= c[0];
	R.sameCache = compiled === c[0];
	return h("div", null, h(Child, { ref }), h("span", null, String(state)), h(React.Activity, { mode: "hidden" }, h("u", null, "hidden")));
};
const host = document.createElement("div");
document.body.appendChild(host);
createRoot(host).render(h(App));
await tick();
R.handle = ref.current?.hello?.();
act(2);
await tick();
await tick();
R.html = host.innerHTML;
R.done = true;
"#,
    );
    assert_eq!(r["arity"], "3,3,3,3,3,3,3,2,2,2,1", "{r}");
    assert_eq!(
        r["members"], "function,,symbol,function,function,true,",
        "{r}"
    );
    assert_eq!(r["children"], "ab", "{r}");
    assert_eq!(r["handle"], "hi", "{r}");
    assert_eq!(r["sameCache"], true, "{r}");
    assert_eq!(
        r["html"],
        "<div><b>child</b><span>3</span><u style=\"display: none !important;\">hidden</u></div>",
        "{r}"
    );
}

/// @luna/ui's components are React.memo objects as TIDAL's are
/// (LunaSelectItem a forwardRef), and a plugin's Settings built from them
/// still renders: a memo'd switch and a select with forwardRef items.
#[test]
fn luna_ui_components_are_memo_objects() {
    let (r, ..) = run(
        "Compat",
        r##"
const ui = luna.core.modules["@luna/ui"];
const memo = Symbol.for("react.memo");
R.kinds = ["LunaSettings", "LunaSwitchSetting", "LunaTextSetting", "LunaSelectSetting", "LunaButtonSetting", "LunaTrashButton", "LunaTitle", "LunaLink", "LunaStack"].map((k) => typeof ui[k] === "object" && ui[k].$$typeof === memo && typeof ui[k].type === "function" && ui[k].type.length === 1 && ui[k].compare === null).join(",");
R.item = [typeof ui.LunaSelectItem, ui.LunaSelectItem.$$typeof === Symbol.for("react.forward_ref"), typeof ui.LunaSelectItem.render].join(",");
R.functions = [typeof ui.Page, typeof ui.SpinningButton, typeof ui.confirm, ui.confirm.length].join(",");
const t = ui.lunaMuiTheme;
R.theme = [t.alpha("#ff0000", 0.5), t.alpha("rgb(1, 2, 3)", 0.2), t.darken("#808080", 0.5), t.lighten("rgb(0, 0, 0)", 0.5), t.darken("hsl(10, 20%, 40%)", 0.5), t.containerQueries.up("sm"), t.containerQueries("side").down("md"), t.containerQueries.between("sm", "md"), JSON.stringify(t.unstable_sx({ color: "red" })), t.motion.reducedMotion, t.breakpoints.internal_mediaKeys[1]];
R.source = t.toRuntimeSource().startsWith("import { unstable_createBreakpoints as createBreakpoints, createTransitions } from '@mui/material/styles';");
R.done = true;
"##,
    );
    assert_eq!(
        r["kinds"], "true,true,true,true,true,true,true,true,true",
        "{r}"
    );
    assert_eq!(r["item"], "object,true,function", "{r}");
    assert_eq!(r["functions"], "function,function,function,1", "{r}");
    // TIDAL's own answers to the same calls.
    assert_eq!(
        r["theme"],
        json!([
            "rgba(255, 0, 0, 0.5)",
            "rgba(1, 2, 3, 0.2)",
            "rgb(64, 64, 64)",
            "rgb(127, 127, 127)",
            "hsl(10, 20%, 20%)",
            "@container (min-width:600px)",
            "@container side (max-width:899.95px)",
            "@container (min-width:600px) and (max-width:899.95px)",
            "{\"color\":\"red\"}",
            "never",
            "@media (min-width:600px)"
        ]),
        "{r}"
    );
    assert_eq!(r["source"], true, "{r}");
}

/// @luna/lib and @luna/core as TIDAL's: `Tidal`, `TidalApi` and
/// `Messager` are classes of statics; `SettingsTransfer.exportableStores`
/// is an array; the module finders are memoised with `clear`; the store
/// readers are async; `MediaItem` takes (id, item, contentType, cache)
/// and has `cache`, `fetchMediaItem` and the shared `_instances`;
/// `Quality.idxLookup` and `PlayState.activePlayer` exist; every
/// `luna.native` member answers with a promise; `replaceReducer` refuses.
#[test]
fn luna_lib_and_core_have_tidals_shapes() {
    let (r, ..) = run(
        "Compat",
        r#"
const isClass = (f) => typeof f === "function" && /^class[\s{]/.test(Function.prototype.toString.call(f));
const AsyncFunction = (async () => {}).constructor;
R.classes = [isClass(lib.Tidal), isClass(lib.TidalApi), isClass(core.Messager), typeof lib.Tidal.featureFlags, lib.Tidal.PlayState === lib.PlayState, typeof lib.TidalApi.track, lib.TidalApi.unavailableTracks instanceof Set, typeof lib.TidalApi.playbackInfoSemaphore.obtain, typeof core.Messager.dispatch].join(",");
R.exportable = Array.isArray(core.SettingsTransfer.exportableStores) && core.SettingsTransfer.exportableStores.map((s) => s.idbName).join(",");
R.finders = [core.findModuleProperty.length, typeof core.findModuleProperty.clear, core.findModuleByProperty.length, typeof core.findModuleByProperty.clear].join(",");
R.async = [lib.ContentBase.fromStore, lib.MediaItem.fromStore, lib.getPlaybackInfo, luna.core.modules.oby.batch].map((f) => f instanceof AsyncFunction).join(",");
R.mediaItem = [lib.MediaItem.length, typeof lib.MediaItem.cache.getReactive, typeof lib.MediaItem.fetchMediaItem, lib.MediaItem.fetchMediaItem.length, lib.MediaItem._instances === lib.ContentBase._instances, typeof lib.ContentBase._instances.mediaItems].join(",");
R.quality = Object.keys(lib.Quality.idxLookup).map((k) => lib.Quality.idxLookup[k].name).join(",");
R.player = [lib.PlayState.activePlayer.name, lib.PlayState.activePlayer.playbackEngineHandlerAttached, typeof lib.PlayState.activePlayer.getPosition()].join(",");
R.arity = [lib.redux.interceptActionResp.length, lib.parseDasha.length, lib.redux.store.replaceReducer.length].join(",");
const n = luna.native;
R.native = Object.keys(n).sort().map((k) => `${k}:${n[k].length}`).join(",");
R.pkg = (await n.pkg()).name;
R.fetchProgress = await n.FetchProgress().then(() => "resolved", (e) => e.constructor.name);
try {
	lib.redux.store.replaceReducer((s) => s);
	R.replace = "replaced";
} catch (e) {
	R.replace = "throws";
}
R.done = true;
"#,
    );
    assert_eq!(
        r["classes"], "true,true,true,object,true,function,true,function,function",
        "{r}"
    );
    assert_eq!(
        r["exportable"], "@luna/pluginStorage,@luna/plugins,@luna/storage",
        "{r}"
    );
    assert_eq!(r["finders"], "0,function,0,function", "{r}");
    assert_eq!(r["async"], "true,true,true,true", "{r}");
    assert_eq!(r["mediaItem"], "4,function,function,2,true,object", "{r}");
    assert_eq!(
        r["quality"], "Lowest,Low,High,Sony630,Atmos,MQA,HiRes",
        "{r}"
    );
    assert_eq!(r["player"], "nativePlayer,false,number", "{r}");
    assert_eq!(r["arity"], "4,0,1", "{r}");
    assert_eq!(
        r["native"],
        "FetchProgress:0,audioCacheHover:0,audioCacheOpenFolder:0,audioCachePersist:0,audioCacheSetLimit:0,audioCacheStats:0,audioCacheStatus:0,audioCacheUrl:0,audioCacheWaitFilled:0,audioCacheWindow:0,clipboardWriteText:0,fetchMediaItemStream:0,needsElevation:0,offlineCacheOpenFolder:0,offlineCacheSetLimit:0,offlineCacheStats:0,openExternal:0,pkg:0,relaunch:0,runElevatedInstall:0,sendToRender:0,showErrorBox:0,showMessageBox:0,showOpenDialog:0,showSaveDialog:0,update:0",
        "{r}"
    );
    assert_eq!(r["pkg"], "luna", "{r}");
    assert_eq!(r["fetchProgress"], "TypeError", "{r}");
    assert_eq!(r["replace"], "throws", "{r}");
}

/// A style answers `in` for every property Chromium has (scripts
/// feature-detect a property so), set or not, in either spelling; a name
/// that is no CSS property is not in it.
#[test]
fn a_style_has_every_chromium_property() {
    let (r, ..) = run(
        "Compat",
        r#"
const st = document.createElement("div").style;
R.style = ["backdropFilter" in st, "background-color" in st, "transform" in st, "webkitTransform" in st, "cssFloat" in st, "notAProperty" in st, st.backdropFilter].join(",");
R.done = true;
"#,
    );
    assert_eq!(r["style"], "true,true,true,true,true,false,", "{r}");
}
