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
