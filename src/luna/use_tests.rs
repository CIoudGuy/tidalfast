//! A plugin that is used, not only loaded: what it hears while it runs, what
//! stops when it is disabled, and that enabling it again starts one copy
//! of everything. A synthetic plugin that is not any store plugin.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use super::compat_tests::results;
use super::coverage_tests::{CatalogueHost, tidal_action, wait_for};
use super::*;

/// Installs `body` as plugin `Compat` on the catalogue host and returns the
/// running Luna with its data folder.
fn start(body: &str) -> (Luna, std::path::PathBuf) {
    start_on(body, Arc::new(CatalogueHost::default()))
}

fn start_on(body: &str, host: Arc<dyn LunaHost>) -> (Luna, std::path::PathBuf) {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/Compat.json".into(),
        json!({ "name": "Compat", "version": "1.0.0", "hash": "c1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/Compat.mjs".into(),
        format!("{}{body}", super::compat_tests::HEADER).into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("use");
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.install(&format!("{base}/Compat.mjs"));
    (luna, dir)
}

fn count(dir: &Path, key: &str) -> i64 {
    results(dir)[key].as_i64().unwrap_or(0)
}

/// Sends `events`, then a marker action, and waits until the plugin heard
/// the marker: everything sent before it has been delivered.
fn deliver(luna: &Luna, dir: &Path, events: Vec<LunaEvent>) {
    let before = count(dir, "marker");
    for e in events {
        luna.event(e);
    }
    tidal_action(luna, "probe/MARKER", json!(null));
    let end = Instant::now() + Duration::from_secs(20);
    while count(dir, "marker") == before {
        luna.sync(Duration::from_secs(10));
        assert!(Instant::now() < end, "the marker never arrived");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until every count has reached `n` (the media items are fetched
/// before their listeners are told, so they trail the marker).
fn settle(luna: &Luna, dir: &Path, heard: &dyn Fn(&Path) -> [i64; 6], n: i64) {
    let end = Instant::now() + Duration::from_secs(10);
    while heard(dir).iter().any(|c| *c < n) && Instant::now() < end {
        luna.sync(Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
}

const LISTENERS: &str = r##"
R.ready = false;
const bump = (k) => (R[k] = (R[k] ?? 0) + 1);
lib.redux.intercept("probe/MARKER", unloads, () => bump("marker"));
lib.redux.intercept("playbackControls/SET_PLAYBACK_STATE", unloads, () => bump("state"));
lib.redux.intercept("playbackControls/SEEK", unloads, () => bump("seek"));
lib.redux.intercept("playbackControls/MEDIA_PRODUCT_TRANSITION", unloads, () => bump("transition"));
lib.MediaItem.onMediaTransition(unloads, () => bump("mediaTransition"));
lib.MediaItem.onPreload(unloads, () => bump("preload"));
lib.PlayState.onState(unloads, () => bump("onState"));
lib.safeInterval(unloads, () => bump("tick"), 30);
R.ready = true;
"##;

/// Every listener a plugin registers with `unloads` hears an event once,
/// stops hearing when the plugin is disabled, and is one listener again
/// (not two) once it is enabled.
#[test]
fn listeners_hear_once_stop_when_disabled_and_are_not_doubled_by_enabling() {
    let (luna, dir) = start(LISTENERS);
    wait_for(&luna, &dir, "ready");
    let events = || {
        vec![
            LunaEvent::TrackChanged { id: "1".into() },
            LunaEvent::Preload { id: "2".into() },
            LunaEvent::PlaybackState(PlaybackState::Paused),
            LunaEvent::Seek(5.0),
        ]
    };
    deliver(&luna, &dir, events());
    let heard = |dir: &Path| {
        [
            "state",
            "seek",
            "transition",
            "mediaTransition",
            "preload",
            "onState",
        ]
        .map(|k| count(dir, k))
    };
    settle(&luna, &dir, &heard, 1);
    assert_eq!(heard(&dir), [1; 6], "{}", results(&dir));

    // Wait for the 30 ms interval to tick at least once before disabling,
    // since fast event delivery can finish `deliver` + `settle` in under 30 ms.
    let tick_deadline = Instant::now() + Duration::from_secs(5);
    while count(&dir, "tick") == 0 && Instant::now() < tick_deadline {
        luna.sync(Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }

    luna.set_enabled("Compat", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Compat").unwrap().status == PluginStatus::Disabled
    });
    let ticks = count(&dir, "tick");
    assert!(ticks > 0);
    for e in events() {
        luna.event(e);
    }
    std::thread::sleep(Duration::from_millis(300));
    luna.sync(Duration::from_secs(10));
    assert_eq!(heard(&dir), [1; 6], "{}", results(&dir));
    assert_eq!(count(&dir, "tick"), ticks, "the interval ran on");

    luna.set_enabled("Compat", true);
    wait_for(&luna, &dir, "ready");
    deliver(&luna, &dir, events());
    settle(&luna, &dir, &heard, 2);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(heard(&dir), [2; 6], "{}", results(&dir));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin hears what the library's shared listeners report for its own
/// dispatches too: the listener is the library's, not the plugin's that
/// happened to ask first (its own actions are not offered back to its own
/// intercepts only).
#[test]
fn a_plugin_hears_its_own_dispatch_through_the_librarys_emitter() {
    let (luna, dir) = start(
        r##"
const bump = (k) => (R[k] = (R[k] ?? 0) + 1);
lib.PlayState.onState(unloads, () => bump("onState"));
lib.redux.intercept("playbackControls/SET_PLAYBACK_STATE", unloads, () => bump("own"));
lib.redux.actions["playbackControls/SET_PLAYBACK_STATE"]("PAUSED");
R.ready = true;
"##,
    );
    wait_for(&luna, &dir, "ready");
    let end = Instant::now() + Duration::from_secs(10);
    while count(&dir, "onState") == 0 && Instant::now() < end {
        luna.sync(Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(count(&dir, "onState"), 1, "{}", results(&dir));
    assert_eq!(count(&dir, "own"), 0, "{}", results(&dir));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The entries a plugin adds to a context menu are there while it runs,
/// gone while it is disabled, and one entry (not two) once it is enabled
/// again, whichever kind of item the menu opened for.
#[test]
fn context_menu_entries_follow_the_plugin_through_disable_and_enable() {
    let (luna, dir) = start(
        r##"
R.ready = false;
const b = lib.ContextMenu.addButton(unloads);
b.text = "Entry";
lib.ContextMenu.onMediaItem(unloads, async ({ mediaCollection, contextMenu }) => {
	R.opened = (R.opened ?? 0) + 1;
	await b.show(contextMenu);
});
b.onClick(() => (R.clicked = (R.clicked ?? 0) + 1));
R.ready = true;
"##,
    );
    wait_for(&luna, &dir, "ready");
    // The menu's entries once `want` of them are there (or after 5 s): a
    // slow machine takes longer than a fixed wait to answer.
    let entries_of = |luna: &Luna, target: ContextTarget, want: usize| {
        luna.open_context_menu(target);
        std::thread::sleep(Duration::from_millis(400));
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            luna.sync(Duration::from_secs(10));
            let got = luna
                .snapshot()
                .context_menu
                .iter()
                .map(|i| i.text.clone())
                .collect::<Vec<_>>();
            if got.len() >= want || Instant::now() >= end {
                return got;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let entries = |luna: &Luna, target: ContextTarget| entries_of(luna, target, 1);
    let targets = || {
        [
            ContextTarget::Tracks(vec!["1".into()]),
            ContextTarget::Tracks(vec!["1".into(), "2".into()]),
            ContextTarget::Album("10".into()),
        ]
    };
    for t in targets() {
        assert_eq!(entries(&luna, t.clone()), ["Entry"], "{t:?}");
    }
    luna.set_enabled("Compat", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Compat").unwrap().status == PluginStatus::Disabled
    });
    for t in targets() {
        assert!(entries_of(&luna, t.clone(), 0).is_empty(), "{t:?}");
    }
    luna.set_enabled("Compat", true);
    wait_for(&luna, &dir, "ready");
    for t in targets() {
        assert_eq!(entries(&luna, t.clone()), ["Entry"], "{t:?}");
    }
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A second plugin on the same server, named `name`, with no results store.
fn install_other(luna: &Luna, name: &str, body: &str) {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        format!("/{name}.json"),
        json!({ "name": name, "version": "1.0.0", "hash": "o1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        format!("/{name}.mjs"),
        format!(
            "export const unloads = new Set();\nvar lib = luna?.core?.modules?.[\"@luna/lib\"];\n{body}"
        )
        .into_bytes(),
    );
    let base = serve(files);
    luna.install(&format!("{base}/{name}.mjs"));
}

/// The player element reports `timeupdate` to whoever listens, as long as a
/// song plays: a plugin whose own action made the library start the timer
/// that drives it does not take the timer away when it is disabled.
#[test]
fn timeupdate_goes_on_when_the_plugin_that_started_its_timer_is_disabled() {
    let host = Arc::new(MockHost::default());
    {
        let mut snap = host.snap.lock().unwrap();
        snap.queue = vec![QueueEntry {
            id: "1".into(),
            uid: "u1".into(),
            kind: "track".into(),
        }]
        .into();
        snap.current_index = Some(0);
        snap.state = PlaybackState::Playing;
        snap.desired_state = PlaybackState::Playing;
    }
    let (luna, dir) = start_on(
        r##"
R.ready = false;
lib.redux.intercept("probe/MARKER", unloads, () => (R.marker = (R.marker ?? 0) + 1));
lib.redux.intercept("probe/ADD", unloads, () => setTimeout(() => {
	document.getElementById("video-one").addEventListener("timeupdate", () => (R.tu = (R.tu ?? 0) + 1));
	R.added = true;
}, 50));
R.ready = true;
"##,
        host,
    );
    wait_for(&luna, &dir, "ready");
    install_other(
        &luna,
        "Other",
        r##"lib.redux.intercept("probe/GO", unloads, () => { lib.redux.actions["playbackControls/SET_VOLUME"]({ volume: 33 }); });"##,
    );
    wait_until(&luna, 10, |s| {
        plugin(s, "Other").is_some_and(|p| p.status == PluginStatus::Running)
    });
    deliver(
        &luna,
        &dir,
        vec![
            LunaEvent::TrackChanged { id: "1".into() },
            LunaEvent::PlaybackState(PlaybackState::Playing),
        ],
    );
    tidal_action(&luna, "probe/ADD", json!(null));
    wait_for(&luna, &dir, "added");
    // No timer yet: nothing has asked the library for one since the
    // listener came.
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(count(&dir, "tu"), 0, "{}", results(&dir));
    tidal_action(&luna, "probe/GO", json!(null));
    deliver(&luna, &dir, vec![]);
    let ticking = |luna: &Luna| {
        let t0 = count(&dir, "tu");
        let end = Instant::now() + Duration::from_secs(3);
        while count(&dir, "tu") < t0 + 2 && Instant::now() < end {
            luna.sync(Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
        count(&dir, "tu") >= t0 + 2
    };
    assert!(
        ticking(&luna),
        "no timeupdate while playing: {}",
        results(&dir)
    );
    luna.set_enabled("Other", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Other").unwrap().status == PluginStatus::Disabled
    });
    assert!(ticking(&luna), "timeupdate stopped: {}", results(&dir));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin is told the format the engine plays at (`withFormat`) whichever
/// plugin first asked the library to watch for it, even after that plugin
/// is disabled.
#[test]
fn format_listeners_hear_the_engine_after_the_first_asker_is_disabled() {
    let host = Arc::new(MockHost::default());
    {
        let mut snap = host.snap.lock().unwrap();
        snap.queue = vec![QueueEntry {
            id: "1".into(),
            uid: "u1".into(),
            kind: "track".into(),
        }]
        .into();
        snap.current_index = Some(0);
        snap.state = PlaybackState::Playing;
        snap.desired_state = PlaybackState::Playing;
    }
    let (luna, dir) = start_on(
        r##"
R.ready = false;
lib.redux.intercept("probe/ADD", unloads, async () => {
	const m = await lib.MediaItem.fromId(1);
	m.withFormat(unloads, undefined, (f) => (R.rate = f.sampleRate));
	R.added = true;
});
R.ready = true;
"##,
        host.clone(),
    );
    wait_for(&luna, &dir, "ready");
    install_other(
        &luna,
        "Other",
        r##"const m = await lib.MediaItem.fromId(1);
m.withFormat(unloads, undefined, () => {});"##,
    );
    wait_until(&luna, 10, |s| {
        plugin(s, "Other").is_some_and(|p| p.status == PluginStatus::Running)
    });
    tidal_action(&luna, "probe/ADD", json!(null));
    wait_for(&luna, &dir, "added");
    luna.set_enabled("Other", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Other").unwrap().status == PluginStatus::Disabled
    });
    host.snap.lock().unwrap().sample_rate = Some(96000);
    luna.event(LunaEvent::Position(1.0));
    let end = Instant::now() + Duration::from_secs(10);
    while count(&dir, "rate") == 0 && Instant::now() < end {
        luna.sync(Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(count(&dir, "rate"), 96000, "{}", results(&dir));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin's stylesheet (`StyleTag`, a `<style>` it appends) is in the page
/// while it runs, goes when it is disabled, and is there once (not twice)
/// when it is enabled again.
#[test]
fn a_plugins_styles_follow_it_through_disable_and_enable() {
    let (luna, dir) = start(
        r##"
R.ready = false;
new lib.StyleTag("probe-style", unloads, "body { color: red; }");
R.ready = true;
"##,
    );
    wait_for(&luna, &dir, "ready");
    let bytes = |luna: &Luna| {
        luna.sync(Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(200));
        luna.dom_overlay().css_bytes
    };
    let on = bytes(&luna);
    assert!(on > 0, "the stylesheet is not in the page");
    luna.set_enabled("Compat", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Compat").unwrap().status == PluginStatus::Disabled
    });
    assert_eq!(bytes(&luna), 0, "the stylesheet stayed");
    luna.set_enabled("Compat", true);
    wait_for(&luna, &dir, "ready");
    assert_eq!(bytes(&luna), on, "not the same sheet once");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin's page (`Page.register`) leaves with the plugin and is back,
/// once, when it is enabled again.
#[test]
fn a_plugin_page_comes_back_once_after_disable_and_enable() {
    let (luna, dir) = start(
        r##"
R.ready = false;
const ui = luna.core.modules["@luna/ui"];
const React = luna.core.modules.react;
ui.Page.register("MyPage", unloads, React.createElement("p", null, "Hello page"));
R.ready = true;
"##,
    );
    wait_for(&luna, &dir, "ready");
    let wait_page_shown = |luna: &Luna, expected: usize| {
        luna.event(LunaEvent::Action {
            kind: "router/NAVIGATED".into(),
            payload: json!({ "pathname": "/not-found", "search": "?MyPage", "hash": "" }),
        });
        let count = |luna: &Luna| {
            luna.sync(Duration::from_secs(10));
            serde_json::to_string(&luna.dom_overlay().injected)
                .unwrap()
                .matches("Hello page")
                .count()
        };
        if expected == 0 {
            std::thread::sleep(Duration::from_millis(300));
            return count(luna);
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let n = count(luna);
            if n == expected || std::time::Instant::now() >= deadline {
                return n;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    luna.sync_dom(super::dom_anchors::sample_tree());
    assert_eq!(wait_page_shown(&luna, 1), 1);
    luna.set_enabled("Compat", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Compat").unwrap().status == PluginStatus::Disabled
    });
    assert_eq!(wait_page_shown(&luna, 0), 0, "the page stayed");
    luna.set_enabled("Compat", true);
    wait_for(&luna, &dir, "ready");
    assert_eq!(wait_page_shown(&luna, 1), 1, "the page is back once");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

fn key_press(luna: &Luna, key: &str, ctrl: bool, alt: bool) {
    luna.dom_event(super::dom::DomEvent {
        target: super::dom::DomTarget::Host(String::new()),
        kind: "keydown".into(),
        data: json!({ "key": key, "ctrlKey": ctrl, "altKey": alt }),
    });
    luna.sync(Duration::from_secs(10));
    std::thread::sleep(Duration::from_millis(150));
    luna.sync(Duration::from_secs(10));
}

/// Input a plugin takes for itself (an Electron shortcut, `window` and
/// `document` key listeners): each press reaches it once, nothing reaches
/// it while it is disabled, and enabling it leaves one copy of each.
#[test]
fn shortcuts_and_key_listeners_follow_the_plugin_through_disable_and_enable() {
    let (luna, dir) = start(
        r##"
const n = await native("Compat/keys.native.ts", `"use strict";
const { globalShortcut } = require("electron");
exports.reg = () => globalShortcut.register("Alt+F15", () => globalThis.__sc = (globalThis.__sc ?? 0) + 1);
exports.n = () => globalThis.__sc ?? 0;
exports.has = () => globalShortcut.isRegistered("Alt+F15");
`);
R.reg = (R.reg ?? []).concat(await n("reg"));
const bump = (k) => (R[k] = (R[k] ?? 0) + 1);
const onWindow = (e) => e.key === "q" && bump("window");
const onDoc = (e) => e.key === "q" && bump("doc");
window.addEventListener("keydown", onWindow);
document.addEventListener("keydown", onDoc);
unloads.add(() => { window.removeEventListener("keydown", onWindow); document.removeEventListener("keydown", onDoc); });
R.api = async () => 0;
lib.safeInterval(unloads, async () => { R.sc = await n("n"); R.has = await n("has"); }, 30);
R.ready = true;
"##,
    );
    wait_for(&luna, &dir, "ready");
    let heard = || (count(&dir, "window"), count(&dir, "doc"));
    let sc = |luna: &Luna| {
        luna.sync(Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(200));
        luna.sync(Duration::from_secs(10));
        count(&dir, "sc")
    };
    key_press(&luna, "q", false, false);
    key_press(&luna, "F15", false, true);
    key_press(&luna, "F15", false, false);
    assert_eq!(heard(), (1, 1), "{}", results(&dir));
    assert_eq!(sc(&luna), 1, "{}", results(&dir));
    assert_eq!(results(&dir)["has"], json!(true));

    luna.set_enabled("Compat", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Compat").unwrap().status == PluginStatus::Disabled
    });
    key_press(&luna, "q", false, false);
    key_press(&luna, "F15", false, true);
    assert_eq!(heard(), (1, 1), "heard while disabled {}", results(&dir));

    luna.set_enabled("Compat", true);
    wait_for(&luna, &dir, "ready");
    key_press(&luna, "q", false, false);
    key_press(&luna, "F15", false, true);
    assert_eq!(heard(), (2, 2), "{}", results(&dir));
    // The native part starts fresh with each run: one press, one call.
    assert_eq!(sc(&luna), 1, "{}", results(&dir));
    assert_eq!(results(&dir)["has"], json!(true));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server counting what it receives: `hits` counts requests, `bytes` what
/// connections write to it; "/slow" answers after `delay`. `open` counts the
/// connections it is still serving (a request not yet answered, a socket not
/// yet closed). While `hold` is set, "/tick" waits to answer; `held`
/// counts the requests waiting so.
struct Counting {
    port: u16,
    hits: Arc<std::sync::atomic::AtomicUsize>,
    bytes: Arc<std::sync::atomic::AtomicUsize>,
    open: Arc<std::sync::atomic::AtomicUsize>,
    hold: Arc<std::sync::atomic::AtomicBool>,
    held: Arc<std::sync::atomic::AtomicUsize>,
}

fn counting_server(delay: Duration) -> Counting {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let bytes = Arc::new(AtomicUsize::new(0));
    let open = Arc::new(AtomicUsize::new(0));
    let hold = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let held = Arc::new(AtomicUsize::new(0));
    let (h, b, o) = (hits.clone(), bytes.clone(), open.clone());
    let (hd, hn) = (hold.clone(), held.clone());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (h, b, o) = (h.clone(), b.clone(), o.clone());
            let (hd, hn) = (hd.clone(), hn.clone());
            o.fetch_add(1, SeqCst);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                match s.read(&mut buf) {
                    Ok(n) if buf[..n].starts_with(b"GET ") => {
                        h.fetch_add(1, SeqCst);
                        if buf[..n].windows(5).any(|w| w == b"/slow") {
                            std::thread::sleep(delay);
                        }
                        if buf[..n].windows(5).any(|w| w == b"/tick") && hd.load(SeqCst) {
                            hn.fetch_add(1, SeqCst);
                            while hd.load(SeqCst) {
                                std::thread::sleep(Duration::from_millis(5));
                            }
                        }
                        let _ = s.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        );
                    }
                    Ok(n) => {
                        b.fetch_add(n, SeqCst);
                        while let Ok(n) = s.read(&mut buf) {
                            if n == 0 {
                                break;
                            }
                            b.fetch_add(n, SeqCst);
                        }
                    }
                    Err(_) => {}
                }
                o.fetch_sub(1, SeqCst);
            });
        }
    });
    Counting {
        port,
        hits,
        bytes,
        open,
        hold,
        held,
    }
}

/// Nothing keeps calling a disabled plugin: its repeating fetches and its
/// open socket stop. (A fetch already on its way when it was disabled still
/// answers its caller, as in TidaLuna, where unloading cannot cancel a
/// browser fetch; nothing new starts from it.)
#[test]
fn fetches_and_sockets_stop_with_the_plugin() {
    use std::sync::atomic::Ordering::SeqCst;
    let srv = counting_server(Duration::from_millis(1200));
    let p = srv.port;
    let (luna, dir) = start_on(
        &format!(
            r##"
const run = (R.runs = (R.runs ?? 0) + 1);
const bump = (k) => (R[k] = (R[k] ?? 0) + 1);
const n = await native("Compat/sock.native.ts", `"use strict";
const net = require("net");
exports.open = () => {{
	const s = net.connect({p}, "127.0.0.1");
	s.on("error", () => {{}});
	const t = setInterval(() => s.write("xxxx"), 30);
	s.on("close", () => clearInterval(t));
}};`);
await n("open");
bump("started");
fetch("http://127.0.0.1:{p}/slow").then((r) => r.text()).then(() => bump("slow" + run), () => bump("slowErr" + run)).finally(() => bump("ended"));
lib.safeInterval(unloads, () => {{
	bump("started");
	fetch("http://127.0.0.1:{p}/tick").then(() => bump("tick"), () => {{}}).finally(() => bump("ended"));
}}, 40);
R.ready = true;
"##
        ),
        Arc::new(MockHost::default()),
    );
    wait_for(&luna, &dir, "ready");
    std::thread::sleep(Duration::from_millis(400));
    assert!(srv.bytes.load(SeqCst) > 0, "the socket wrote nothing");
    // A tick on its way when the plugin is disabled, answered only well
    // after: it still reaches its caller, and nothing else follows.
    srv.hold.store(true, SeqCst);
    let end = Instant::now() + Duration::from_secs(10);
    while srv.held.load(SeqCst) == 0 {
        assert!(Instant::now() < end, "no tick reached the server");
        std::thread::sleep(Duration::from_millis(5));
    }
    luna.set_enabled("Compat", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Compat").unwrap().status == PluginStatus::Disabled
    });
    let release = srv.hold.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        release.store(false, SeqCst);
    });
    let taken = || {
        (
            srv.hits.load(SeqCst),
            srv.bytes.load(SeqCst),
            count(&dir, "tick"),
            count(&dir, "started"),
        )
    };
    // A fetch already on its way still answers: wait until every fetch the
    // plugin started has ended and the server holds no connection, however
    // long a loaded machine takes, then check that nothing moves.
    let settle = Instant::now() + Duration::from_secs(30);
    while count(&dir, "started") != count(&dir, "ended") || srv.open.load(SeqCst) != 0 {
        assert!(
            Instant::now() < settle,
            "fetches or the socket never ended: {:?}, {} ended, {} open",
            taken(),
            count(&dir, "ended"),
            srv.open.load(SeqCst)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let before = taken();
    assert!(before.0 > 2 && before.1 > 0 && before.2 > 0, "{before:?}");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        taken(),
        before,
        "something ran on after the plugin was disabled"
    );
    // Enabled again: one socket and one interval of the new run (a second
    // copy would show as twice the writes and requests).
    luna.set_enabled("Compat", true);
    wait_until(&luna, 20, |_| count(&dir, "runs") == 2);
    wait_for(&luna, &dir, "ready");
    std::thread::sleep(Duration::from_millis(600));
    let (h0, b0, t0, _) = taken();
    std::thread::sleep(Duration::from_millis(1000));
    let (h1, b1, t1, _) = taken();
    assert!(t1 - t0 <= 32, "ticks doubled: {}", t1 - t0);
    assert!(
        h1 - h0 <= 34 && b1 - b0 <= 4 * 36,
        "{} requests, {} bytes",
        h1 - h0,
        b1 - b0
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// TIDAL's player has no "PAUSED": a paused song is `NOT_PLAYING` in the
/// store (`playbackState` and `desiredPlaybackState`, which TIDAL's own
/// footer shows as `data-test-playback-state`) and in the
/// `SET_PLAYBACK_STATE` it dispatches. Plugins compare against that word
/// (`state === "NOT_PLAYING"`).
#[test]
fn a_paused_song_is_not_playing_in_the_store_and_in_the_action() {
    let snap = PlaybackSnapshot {
        state: PlaybackState::Paused,
        desired_state: PlaybackState::Paused,
        ..Default::default()
    };
    assert_eq!(
        super::redux::event_action(&LunaEvent::PlaybackState(PlaybackState::Paused), &snap),
        Some((
            "playbackControls/SET_PLAYBACK_STATE".into(),
            json!("NOT_PLAYING")
        ))
    );
    let state = super::redux::redux_state(&snap);
    assert_eq!(state["playbackControls"]["playbackState"], "NOT_PLAYING");
    assert_eq!(
        state["playbackControls"]["desiredPlaybackState"],
        "NOT_PLAYING"
    );
}

/// By then a plugin that was turned off is over (`LAST_STEPS` in core.js).
const OVER: Duration = Duration::from_secs(11);

/// A server for plugins that ask: `/ok` is answered, `/late` and `/stay` once
/// the test says so (`go`), `/slow` at once but for its last letter, `/open`
/// with a body that does not end, and anything else is hung up on.
struct Answering {
    port: u16,
    go: AtomicBool,
    /// The first words of each request.
    asked: Mutex<Vec<String>>,
    /// How many of the endless bodies somebody still takes.
    open: AtomicUsize,
}

fn answering() -> Arc<Answering> {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let all = Arc::new(Answering {
        port: l.local_addr().unwrap().port(),
        go: AtomicBool::new(false),
        asked: Mutex::default(),
        open: AtomicUsize::new(0),
    });
    let server = all.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let server = server.clone();
            std::thread::spawn(move || {
                let mut got = [0; 4096];
                let n = s.read(&mut got).unwrap_or(0);
                let head = String::from_utf8_lossy(&got[..n]).into_owned();
                let asked = head.split(" HTTP/").next().unwrap_or_default();
                server.asked.lock().unwrap().push(asked.to_string());
                let head = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n";
                let ok = format!("{head}ok");
                let mut say = |words: &str| drop(s.write_all(words.as_bytes()));
                let wait = || {
                    while !server.go.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                };
                match asked {
                    "GET /ok" => {
                        std::thread::sleep(Duration::from_millis(10));
                        say(&ok);
                    }
                    "GET /late" => {
                        wait();
                        say(&ok);
                    }
                    "GET /stay" => {
                        wait();
                        say("still here");
                    }
                    "GET /slow" => {
                        say(&ok[..ok.len() - 1]);
                        wait();
                        say("k");
                    }
                    "GET /open" => {
                        server.open.fetch_add(1, Ordering::SeqCst);
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
                        while s.write_all(b"more").is_ok() {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        server.open.fetch_sub(1, Ordering::SeqCst);
                    }
                    _ => {}
                }
            });
        }
    });
    all
}

/// A plugin that asks again whenever it is answered, connects again whenever
/// its connection closes, and keeps a body it never reads. It counts its
/// steps in `R[WHO]`.
const CHAINS: &str = r##"
const web = "http://127.0.0.1:PORT";
const n = {};
let told = 0;
const chain = (name, start) => {
	const go = () => {
		n[name] = (n[name] ?? 0) + 1;
		if (Date.now() - told > 30) {
			told = Date.now();
			R[WHO] = { ...n };
		}
		start(go);
	};
	go();
};
chain("fetch", (go) => void fetch(web + "/ok").then(go, go));
chain("request", (go) => {
	const x = new XMLHttpRequest();
	x.open("GET", web + "/ok");
	x.onloadend = go;
	x.send();
});
chain("socket", (go) => (new WebSocket("ws://127.0.0.1:PORT/").onclose = go));
(window.kept ??= {})[WHO] = await fetch(web + "/open");
"##;

/// Code that asks again whenever it is answered, connects again whenever its
/// connection closes, or never reads a body it asked for: a while after the
/// plugin was turned off nothing of it goes on and its server is gone. The
/// same code of a plugin that runs is left alone.
#[test]
fn what_a_plugin_keeps_going_ends_when_it_is_turned_off() {
    let server = answering();
    let port = server.port.to_string();
    let body = format!(
        "const WHO = \"mine\";\n{CHAINS}{}",
        r##"
globalThis.shared = { chain, R };
await (await native("Compat/on.native.ts", `
const net = require("net"), http = require("http"), dns = require("dns");
const { chain, R } = globalThis.shared;
exports.go = () => {
	chain("connect", (go) => net.connect(PORT, "127.0.0.1", function () { this.write("bye"); }).on("error", () => {}).on("close", go).resume());
	chain("get", (go) => http.get({ port: PORT, path: "/ok" }, (r) => r.resume().on("end", go)).on("error", go));
	chain("name", (go) => dns.lookup("localhost", go));
	chain("serve", (go) => {
		const s = net.createServer().on("close", go);
		s.listen(0, "127.0.0.1", () => (R.port = s.address().port));
	});
};
`))("go");
"##
    )
    .replace("PORT", &port);
    let (luna, dir) = start_on(&body, Arc::new(MockHost::default()));
    let twin = format!(
        "const R = await luna.core.modules[\"@luna/core\"].ReactiveStore.getPluginStorage(\"Compat.results\", {{}});\nconst WHO = \"other\";\n{CHAINS}"
    );
    install_other(&luna, "Other", &twin.replace("PORT", &port));
    let steps = |who: &str| -> Vec<(String, i64)> {
        let all = results(&dir)[who].as_object().cloned().unwrap_or_default();
        let count = |(k, v): (String, serde_json::Value)| (k, v.as_i64().unwrap());
        all.into_iter().map(count).collect()
    };
    let web = ["fetch", "request", "socket"];
    let mine = [&web[..], &["connect", "get", "name"]].concat();
    wait_until(&luna, 30, |_| {
        let going = |who: &str, all: &[&str]| {
            let n = steps(who);
            all.iter().all(|c| n.iter().any(|(k, n)| k == c && *n > 2))
        };
        going("mine", &mine) && going("other", &web) && !results(&dir)["port"].is_null()
    });
    assert_eq!(server.open.load(Ordering::SeqCst), 2);

    luna.set_enabled("Compat", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Compat").unwrap().status == PluginStatus::Disabled
    });
    std::thread::sleep(OVER);
    luna.sync(Duration::from_secs(10));
    let before = [steps("mine"), steps("other")];
    std::thread::sleep(Duration::from_millis(700));
    luna.sync(Duration::from_secs(10));
    let went_on = |who: &str, before: &[(String, i64)]| -> Vec<String> {
        let now = steps(who).into_iter().filter(|n| !before.contains(n));
        now.map(|(k, _)| k).collect()
    };
    let port = results(&dir)["port"].as_u64().unwrap() as u16;
    let serves = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();
    assert_eq!(went_on("mine", &before[0]), [""; 0]);
    assert!(!serves, "its server is still there");
    assert_eq!(went_on("other", &before[1]), web);
    assert_eq!(server.open.load(Ordering::SeqCst), 1, "bodies kept open");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// What another plugin asked for goes on when the plugin that does it is
/// turned off, however late it is answered, and so does what it has the code
/// left behind do: soon after (a connection stays open) or later, called
/// straight or after an `await`, and by a `window.fetch` that was not put
/// back.
#[test]
fn what_another_plugin_awaits_goes_on() {
    let server = answering();
    let port = server.port.to_string();
    let (luna, dir) = start_on(
        &r##"
R.ready = false;
const web = "http://127.0.0.1:PORT";
const soon = Promise.resolve();
const text = async (path) => {
	// Whoever called is no longer on the stack after this.
	await soon;
	return (await fetch(web + path)).text();
};
const closed = () => new Promise((done) => (new WebSocket("ws://127.0.0.1:PORT/").onclose = () => done("closed")));
globalThis.left = {
	text,
	twice: async () => (await text("/ok")) + (await text("/ok")),
	request: () => new Promise((done) => {
		const x = new XMLHttpRequest();
		x.open("GET", web + "/ok");
		x.onload = () => done(x.responseText);
		x.send();
	}),
	socket: closed,
	socketLater: () => soon.then(closed),
};
await (await native("Compat/left.native.ts", `
const net = require("net"), http = require("http"), dns = require("dns"), fs = require("fs"), zlib = require("zlib");
exports.go = () => {
	Object.assign(globalThis.left, {
		connect: () => new Promise((done) => net.connect(PORT, "127.0.0.1", function () { this.write("bye"); }).on("close", () => done("closed")).resume()),
		get: () => new Promise((done) => http.get({ port: PORT, path: "/ok" }, (r) => r.on("data", (d) => done(String(d))))),
		name: () => new Promise((done) => dns.lookup("localhost", (e, a) => done(e ? e.code : "found"))),
		stay: (told) => net.connect(PORT, "127.0.0.1", function () { this.write("GET /stay HTTP/1.1"); }).on("close", () => told("closed")).on("data", (d) => told(String(d))),
		file: () => new Promise((done) => fs.readFile("none.txt", (e) => done(e.code))),
		pack: () => new Promise((done) => zlib.gzip("x", (e, b) => done(zlib.gunzipSync(b).toString()))),
	});
};
`))("go");
const own = window.fetch;
window.fetch = async (...asked) => {
	await soon;
	return own(...asked);
};
R.ready = true;
"##
        .replace("PORT", &port),
        Arc::new(MockHost::default()),
    );
    wait_for(&luna, &dir, "ready");
    install_other(
        &luna,
        "Other",
        &r##"
const R = await luna.core.modules["@luna/core"].ReactiveStore.getPluginStorage("Compat.results", {});
const { left } = globalThis;
const heard = {};
const hear = (name, work) => {
	const say = (v) => {
		heard[name] = v;
		R.heard = { ...heard };
	};
	work.then(say, (e) => say(String(e)));
};
hear("late", left.text("/late"));
hear("slow", left.text("/slow"));
lib.redux.intercept("probe/STAY", unloads, () => void left.stay((v) => (R.stays ??= v)));
lib.redux.intercept("probe/GO", unloads, () => {
	for (const name of ["twice", "request", "socket", "connect", "get", "name", "file", "pack"]) hear(name, left[name]());
	setTimeout(async () => {
		await null;
		hear("after a timer", left.twice());
		hear("socket after a timer", left.socketLater());
		hear("fetch", fetch("http://127.0.0.1:PORT/ok").then((r) => r.text()));
	});
});
R.waits = true;
"##
        .replace("PORT", &port),
    );
    wait_for(&luna, &dir, "waits");
    wait_until(&luna, 10, |_| server.asked.lock().unwrap().len() == 2);
    luna.set_enabled("Compat", false);
    wait_until(&luna, 10, |s| {
        plugin(s, "Compat").unwrap().status == PluginStatus::Disabled
    });
    tidal_action(&luna, "probe/STAY", json!(null));
    std::thread::sleep(OVER);
    luna.sync(Duration::from_secs(10));
    assert_eq!(results(&dir)["stays"], json!(null));
    assert_eq!(results(&dir)["heard"], json!(null));
    server.go.store(true, Ordering::SeqCst);
    tidal_action(&luna, "probe/GO", json!(null));
    let all = json!({
        "late": "ok", "slow": "ok", "twice": "okok", "request": "ok", "socket": "closed",
        "connect": "closed", "get": "ok", "name": "found", "file": "ENOENT", "pack": "x",
        "after a timer": "okok", "socket after a timer": "closed", "fetch": "ok",
    });
    let end = Instant::now() + Duration::from_secs(15);
    while results(&dir)["heard"] != all && Instant::now() < end {
        luna.sync(Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(results(&dir)["heard"], all);
    assert_eq!(results(&dir)["stays"], "still here");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin turned off and on again at once: the end that was due for the
/// run before does not reach the new one, its timers, requests, server and
/// the body it has not read yet.
#[test]
fn a_plugin_turned_on_again_at_once_is_left_alone() {
    let server = answering();
    let (luna, dir) = start_on(
        &r##"
const web = "http://127.0.0.1:PORT";
const run = (R.runs ?? 0) + 1;
let ticks = 0;
let asked = 0;
setInterval(() => (R.ticks = [run, ++ticks]), 50);
const ask = () => fetch(web + "/ok").then((r) => r.text()).then(() => {
	if (window.newest === run) R.asked = [run, ++asked];
	setTimeout(ask, 20);
});
window.newest = run;
ask();
window.kept = await fetch(web + "/open");
globalThis.shared = R;
await (await native("Compat/on.native.ts", `
exports.go = () => {
	const s = require("net").createServer((c) => c.end("hello"));
	s.listen(0, "127.0.0.1", () => (globalThis.shared.port = s.address().port));
};
`))("go");
R.runs = run;
"##
        .replace("PORT", &server.port.to_string()),
        Arc::new(MockHost::default()),
    );
    wait_until(&luna, 20, |_| results(&dir)["runs"] == 1);
    luna.set_enabled("Compat", false);
    std::thread::sleep(Duration::from_millis(1000));
    luna.set_enabled("Compat", true);
    wait_until(&luna, 20, |_| results(&dir)["runs"] == 2);
    std::thread::sleep(OVER);
    luna.sync(Duration::from_secs(10));
    let then = results(&dir);
    std::thread::sleep(Duration::from_millis(500));
    luna.sync(Duration::from_secs(10));
    let now = results(&dir);
    for what in ["ticks", "asked"] {
        assert_eq!(now[what][0], 2, "{what}: {now}");
        assert!(
            now[what][1].as_i64() > then[what][1].as_i64(),
            "{what}: {now}"
        );
    }
    let mut hello = String::new();
    let port = now["port"].as_u64().unwrap() as u16;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.read_to_string(&mut hello).unwrap();
    assert_eq!(hello, "hello");
    assert!(
        server.open.load(Ordering::SeqCst) > 0,
        "its body was dropped"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin turned off while it loads still gets the answer it loads with,
/// however long that takes, and so to the unload that cleans up after it.
#[test]
fn a_plugin_turned_off_while_it_loads_gets_to_its_unloads() {
    let server = answering();
    let body = r##"
R.begun = true;
const text = await (await fetch("http://127.0.0.1:PORT/late")).text();
unloads.add(() => fetch("http://127.0.0.1:PORT/bye?" + text));
"##
    .replace("PORT", &server.port.to_string());
    let (luna, dir) = start_on(&body, Arc::new(MockHost::default()));
    wait_until(&luna, 20, |_| !server.asked.lock().unwrap().is_empty());
    luna.set_enabled("Compat", false);
    std::thread::sleep(OVER);
    server.go.store(true, Ordering::SeqCst);
    wait_until(&luna, 20, |_| server.asked.lock().unwrap().len() > 1);
    let asked = server.asked.lock().unwrap().clone();
    assert_eq!(asked, ["GET /late", "GET /bye?ok"]);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin's own set of unloads may fail: the plugin stops all the same.
#[test]
fn unloads_that_fail_do_not_keep_a_plugin_running() {
    let (luna, dir) = start(
        r##"
R.ready = false;
unloads.clear = () => {
	throw new Error("no");
};
unloads.add(() => (R.unloaded = true));
setInterval(() => (R.tick = (R.tick ?? 0) + 1), 20);
R.ready = true;
"##,
    );
    wait_for(&luna, &dir, "ready");
    luna.set_enabled("Compat", false);
    wait_for(&luna, &dir, "unloaded");
    std::thread::sleep(Duration::from_millis(300));
    luna.sync(Duration::from_secs(10));
    let ticks = count(&dir, "tick");
    std::thread::sleep(Duration::from_millis(500));
    luna.sync(Duration::from_secs(10));
    assert_eq!(count(&dir, "tick"), ticks, "the interval ran on");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
