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
