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
