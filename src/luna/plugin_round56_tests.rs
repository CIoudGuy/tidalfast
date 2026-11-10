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
