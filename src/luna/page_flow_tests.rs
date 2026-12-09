//! A plugin's own window through the real plugin manager: a made-up plugin
//! whose `.native` code opens a small frameless, see-through, always-on-top
//! `BrowserWindow` with a preload bridge and a page with a button; the
//! button's click (from the window's UI side) sends an IPC message back to
//! the plugin, `invoke` gets the plugin's answer, `webContents.send`
//! changes the page, and the window closes as Electron's does (see
//! `src/luna/page.rs`). Nothing here knows any published plugin.

use super::*;
use crate::luna::dom::{DomEvent, DomTarget, VNode};

const NATIVE: &str = r#""use strict";
const { BrowserWindow, ipcMain } = require("electron");
const fs = require("fs"), path = require("path"), os = require("os");
let win = null;
const seen = [];
ipcMain.on("probe.ping", (event, n) => { seen.push("ping:" + n + ":" + (event.sender === win.webContents)); });
ipcMain.handle("probe.ask", (_event, q) => q * 2);
exports.open = () => new Promise((resolve) => {
	const preload = path.join(os.tmpdir(), "probe.preload.js");
	fs.writeFileSync(preload, `const { contextBridge, ipcRenderer } = require("electron");
contextBridge.exposeInMainWorld("probe", {
	ping: (n) => ipcRenderer.send("probe.ping", n),
	onShow: (cb) => ipcRenderer.on("probe.show", (_e, text) => cb(text)),
	ask: (q) => ipcRenderer.invoke("probe.ask", q),
});`);
	win = new BrowserWindow({ width: 240, height: 120, frame: false, transparent: true, alwaysOnTop: true, resizable: false, webPreferences: { preload } });
	win.on("close", () => seen.push("close"));
	win.on("closed", () => seen.push("closed"));
	win.once("ready-to-show", () => seen.push("ready-to-show"));
	const html = `<!doctype html><html><head><title>Probe</title><style>body{margin:0;-webkit-app-region:drag}button{-webkit-app-region:no-drag}</style></head>
<body><p id="t">waiting</p><button id="b" data-n="7" onclick="probe.ping(Number(this.dataset.n))">Ping</button>
<script>probe.onShow((t) => { document.getElementById("t").textContent = t; }); probe.ask(21).then((v) => probe.ping(v));</script></body></html>`;
	win.loadURL("data:text/html;base64," + Buffer.from(html).toString("base64")).then(() => {
		fs.unlinkSync(preload);
		resolve({ title: win.webContents.getTitle(), loading: win.webContents.isLoading(), visible: win.isVisible(), top: win.isAlwaysOnTop() });
	});
});
exports.show = (text) => win.webContents.send("probe.show", text);
exports.seen = () => seen;
exports.closed = () => win.isDestroyed();
"#;

fn find<'a>(n: &'a VNode, f: &dyn Fn(&VNode) -> bool) -> Option<&'a VNode> {
    if f(n) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, f))
}

fn text(n: &VNode) -> String {
    let mut s = n.text.clone().unwrap_or_default();
    for c in &n.children {
        s.push_str(&text(c));
    }
    s
}

fn id_is(id: &str) -> impl Fn(&VNode) -> bool + '_ {
    move |n: &VNode| n.attrs.iter().any(|(k, v)| k == "id" && v == id)
}

/// The window's page root once `f` holds for it.
fn root_until(luna: &Luna, f: impl Fn(&VNode) -> bool) -> VNode {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        if let Some(w) = luna.plugin_windows().first()
            && let Some(root) = w
                .overlay()
                .injected
                .iter()
                .find(|i| i.anchor.is_empty())
                .and_then(|i| i.nodes.first())
            && f(root)
        {
            return root.clone();
        }
        assert!(
            std::time::Instant::now() < end,
            "the window's page never matched"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn a_plugin_window_shows_its_page_and_talks_to_the_plugin() {
    let body = format!(
        r#"const n = await native("Probe/window.native.ts", {native});
await check("open", () => n("open"));
R.ready = true;
const until = async (f) => {{ for (let i = 0; i < 500; i++) {{ const v = await f(); if (v) return v; await new Promise((r) => setTimeout(r, 20)); }} return "timed out"; }};
await check("pings", () => until(async () => {{ const s = await n("seen"); return s.includes("ping:7:true") && s.includes("ping:42:true") ? s : false; }}));
await n("show", "hello");
R.done = true;
await check("closedSeen", () => until(async () => ((await n("closed")) ? n("seen") : false)));
"#,
        native = serde_json::to_string(NATIVE).unwrap()
    );
    let during = |luna: &Luna| {
        let windows = luna.plugin_windows();
        assert_eq!(windows.len(), 1, "one window is open");
        let spec = windows[0].spec();
        assert_eq!((spec.width, spec.height), (240.0, 120.0));
        assert_eq!(spec.title, "Probe", "the window takes its page's title");
        assert!(spec.transparent && !spec.frame && spec.always_on_top && !spec.resizable);
        assert!(spec.visible);
        let root = root_until(luna, |r| {
            find(r, &id_is("b")).is_some_and(|b| b.listens.iter().any(|l| l == "click"))
        });
        let b = find(&root, &id_is("b")).unwrap();
        assert_eq!(b.style.app_region.as_deref(), Some("no-drag"));
        // The user clicks the button in the window.
        windows[0].dom_event(DomEvent {
            target: DomTarget::Node(b.id),
            kind: "click".into(),
            data: json!({ "clientX": 20, "clientY": 30 }),
        });
    };
    let (r, luna, _host, dir) = run_with("Probe", &body, Some(&during));
    assert_eq!(
        r["open"],
        json!({ "title": "Probe", "loading": false, "visible": true, "top": true }),
        "{r}"
    );
    let pings = r["pings"].as_array().cloned().unwrap_or_default();
    assert!(pings.contains(&json!("ready-to-show")), "{r}");
    // What the plugin sent changed the page.
    let root = root_until(&luna, |r| {
        find(r, &id_is("t")).is_some_and(|t| text(t) == "hello")
    });
    assert_eq!(text(find(&root, &id_is("t")).unwrap()), "hello");
    // The user closes the window: the plugin hears `close` and `closed`,
    // and the window and its page go.
    luna.plugin_windows()[0].user_close();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !luna.plugin_windows().is_empty() || !results(&dir)["closedSeen"].is_array() {
        assert!(
            std::time::Instant::now() < end,
            "the window stayed open: {}",
            results(&dir)
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let seen = results(&dir)["closedSeen"].clone();
    let at = |s: &str| seen.as_array().unwrap().iter().position(|v| v == s);
    assert!(
        at("close").is_some() && at("close") < at("closed"),
        "{seen}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin's native code sees the computer's displays through Electron's
/// `screen` (DIPs, the primary first, its work area without the taskbar)
/// and the app's page sees the display the app's window is on, at the
/// window's scale.
#[test]
fn plugins_see_the_real_displays() {
    let (primary, side) = crate::luna::screen::set_test_displays();
    let body = format!(
        r#"const n = await native("Probe/screen.native.ts", {native});
await check("primary", () => n("primary"));
await check("all", () => n("all"));
await check("near", () => n("near"));
await check("page", () => [screen.width, screen.availHeight, screen.availTop, devicePixelRatio]);
R.done = true;
"#,
        native = serde_json::to_string(
            r#""use strict";
const { screen } = require("electron");
exports.primary = () => { const d = screen.getPrimaryDisplay(); return [d.id, d.bounds, d.workArea, d.scaleFactor]; };
exports.all = () => screen.getAllDisplays().map((d) => [d.id, d.bounds.x, d.workArea.y]);
exports.near = () => [screen.getDisplayNearestPoint({ x: 3000, y: 10 }).id, screen.getDisplayMatching({ x: 1990, y: 0, width: 100, height: 100 }).id, screen.getDisplayNearestPoint({ x: -50, y: 5000 }).id];
"#
        )
        .unwrap()
    );
    let (r, luna, _host, dir) = run("Probe", &body);
    assert_eq!(
        r["primary"],
        json!([
            primary,
            { "x": 0, "y": 0, "width": 2048, "height": 1152 },
            { "x": 0, "y": 0, "width": 2048, "height": 1114 },
            1.25
        ]),
        "{r}"
    );
    assert_eq!(r["all"], json!([[primary, 0, 0], [side, 2048, 40]]), "{r}");
    assert_eq!(r["near"], json!([side, primary, primary]), "{r}");
    assert_eq!(r["page"], json!([1920, 1040, 40, 1.5]), "{r}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Plugins and their windows' pages see the browser TIDAL's Electron is on
/// the same system: its default user agent (the system as Chromium names
/// it, then the app, Chrome and Electron versions `process.versions`
/// gives) and the user-agent client hints.
#[test]
fn plugins_see_the_browser_identity_of_electron() {
    let body = r#"
await check("ua", () => [navigator.userAgent, navigator.platform, navigator.vendor, navigator.appVersion.startsWith("5.0 ("), process.versions.chrome, process.versions.electron]);
await check("hints", async () => [navigator.userAgentData.brands, navigator.userAgentData.mobile, navigator.userAgentData.platform, await navigator.userAgentData.getHighEntropyValues(["uaFullVersion", "bitness", "nope"])]);
R.done = true;
"#;
    let (r, luna, _host, dir) = run("Probe", body);
    let (system, platform, hint) = if cfg!(windows) {
        ("Windows NT 10.0; Win64; x64", "Win32", "Windows")
    } else if cfg!(target_os = "macos") {
        ("Macintosh; Intel Mac OS X 10_15_7", "MacIntel", "macOS")
    } else {
        ("X11; Linux x86_64", "Linux x86_64", "Linux")
    };
    let chrome = crate::luna::versions::CHROME;
    let electron = crate::luna::versions::ELECTRON;
    let ua = format!(
        "Mozilla/5.0 ({system}) AppleWebKit/537.36 (KHTML, like Gecko) Tidalfast/{} Chrome/{chrome} Electron/{electron} Safari/537.36",
        crate::luna::versions::TIDAL_APP
    );
    assert_eq!(
        r["ua"],
        json!([ua, platform, "Google Inc.", true, chrome, electron]),
        "{r}"
    );
    let major = chrome.split('.').next().unwrap();
    let brands = json!([{ "brand": "Not/A)Brand", "version": "8" }, { "brand": "Chromium", "version": major }]);
    assert_eq!(
        r["hints"],
        json!([brands, false, hint, { "brands": brands, "mobile": false, "platform": hint, "uaFullVersion": chrome, "bitness": "64" }]),
        "{r}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// `BrowserWindow.webContents.executeJavaScript` evaluates inside the live
/// window's page runtime and resolves with the result; `WebContentsView`
/// rejects with a clear error instead of returning `undefined`, and default
/// TIDAL feature flags expose `player-market-ui`.
#[test]
fn execute_javascript_runs_in_browser_window_and_rejects_on_web_contents_view() {
    let body = format!(
        r#"const n = await native("Probe/eval.native.ts", {native});
await check("bw", () => n("bw"));
await check("wcv", () => n("wcv"));
await check("flag", () => {{
	const flags = lib.redux.store.getState().featureFlags?.flags ?? {{}};
	return flags["player-market-ui"]?.value ?? null;
}});
R.done = true;
"#,
        native = serde_json::to_string(
            r#""use strict";
const { BrowserWindow, WebContentsView } = require("electron");
exports.bw = async () => {
	const w = new BrowserWindow({ width: 320, height: 200, show: false });
	await w.loadURL("data:text/html," + encodeURIComponent("<!doctype html><html><body><p id='n'>40</p><script>window.__add = (x) => Number(document.getElementById('n').textContent) + x;</script></body></html>"));
	const sync = await w.webContents.executeJavaScript("window.__add(2)");
	const asyncVal = await w.webContents.executeJavaScript("Promise.resolve(window.__add(5))");
	let errMsg = null;
	try {
		await w.webContents.executeJavaScript("throw new Error('boom')");
	} catch (err) {
		errMsg = String(err?.message ?? err);
	}
	w.destroy();
	return { sync, asyncVal, errMsg };
};
exports.wcv = async () => {
	const v = new WebContentsView();
	try {
		await v.webContents.executeJavaScript("1 + 1");
		return { ok: true };
	} catch (err) {
		const before = v.webContents.isDestroyed();
		v.webContents.close();
		const after = v.webContents.isDestroyed();
		return { ok: false, msg: String(err?.message ?? err), before, after };
	}
};
"#
        )
        .unwrap()
    );
    let (r, luna, _host, dir) = run("Probe", &body);
    assert_eq!(r["bw"]["sync"], json!(42), "{r}");
    assert_eq!(r["bw"]["asyncVal"], json!(45), "{r}");
    assert!(
        r["bw"]["errMsg"]
            .as_str()
            .is_some_and(|s| s.contains("boom")),
        "{r}"
    );
    assert_eq!(r["wcv"]["ok"], json!(false), "{r}");
    assert!(
        r["wcv"]["msg"]
            .as_str()
            .is_some_and(|s| s.contains("browser engine")),
        "{r}"
    );
    assert_eq!(r["wcv"]["before"], json!(false), "{r}");
    assert_eq!(r["wcv"]["after"], json!(true), "{r}");
    assert_eq!(r["flag"], json!(true), "{r}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn browser_window_temp_preload_and_show_inactive_opens_window() {
    use base64::Engine;
    let html = base64::engine::general_purpose::STANDARD
        .encode("<!doctype html><html><body><div id='mini'>ok</div></body></html>");
    let body = format!(
        r#"const n = await native("Probe/mini.native.ts", {native});
await check("open", () => n("open"));
R.done = true;
"#,
        native = serde_json::to_string(&format!(
            r#""use strict";
const {{ BrowserWindow, app, screen }} = require("electron");
const fs = require("fs/promises");
const path = require("path");
exports.open = async () => {{
	const preload = path.join(app.getPath("temp"), "mini.preload.js");
	await fs.writeFile(preload, "window.__ok = true;", "utf-8");
	const d = screen.getPrimaryDisplay();
	const w = new BrowserWindow({{
		x: d.workArea.x + 20,
		y: d.workArea.y + 20,
		width: 220,
		height: 42,
		frame: false,
		transparent: true,
		show: false,
		alwaysOnTop: true,
		webPreferences: {{ preload }},
	}});
	w.setAlwaysOnTop(true, "screen-saver");
	w.setVisibleOnAllWorkspaces(true, {{ visibleOnFullScreen: true }});
	w.showInactive();
	w.moveTop();
	await w.loadURL("data:text/html;base64,{html}");
	return {{ id: w.id, visible: w.isVisible(), tempDir: app.getPath("temp") }};
}};
"#
        ))
        .unwrap()
    );
    let (r, luna, _host, dir) = run("Probe", &body);
    assert!(
        r["open"]["id"].is_number(),
        "BrowserWindow with temp preload + showInactive + data URL must succeed: {r}"
    );
    assert_eq!(r["open"]["visible"], json!(true), "{r}");
    assert!(
        !luna.plugin_windows().is_empty(),
        "BrowserWindow must be registered and open in luna.plugin_windows()"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn browser_window_load_file_and_preload_stay_scoped_to_owning_plugin() {
    let files: Files = Arc::default();
    let body_a = format!(
        r#"const n = await native("PluginA/a.native.ts", {native});
await n("prepare");
R.aReady = true;
while (!globalThis.__bReady) await new Promise((r) => setTimeout(r, 10));
await check("loadA", () => n("run"));
R.done = true;
"#,
        native = serde_json::to_string(
            r#""use strict";
const { BrowserWindow, app, ipcMain } = require("electron");
const fs = require("fs");
const path = require("path");
let htmlPath = "";
let preloadPath = "";
let preloadSeen = null;
ipcMain.on("a.preload", (_ev, val) => { preloadSeen = val; });
exports.prepare = () => {
	const dir = app.getPath("userData");
	htmlPath = path.join(dir, "win_a.html");
	preloadPath = path.join(dir, "preload_a.js");
	fs.writeFileSync(htmlPath, "<!doctype html><html><title>WinA</title><body><p id='p'>helloA</p></body></html>", "utf8");
	fs.writeFileSync(
		preloadPath,
		`const { contextBridge, ipcRenderer } = require("electron");
		ipcRenderer.send("a.preload", "fromA");
		contextBridge.exposeInMainWorld("aBridge", { ok: true });`,
		"utf8"
	);
	return true;
};
exports.run = async () => {
	const w1 = new BrowserWindow({ show: false, width: 220, height: 120 });
	await w1.loadFile(htmlPath);
	const t1 = w1.webContents.getTitle();
	const body1 = await w1.webContents.executeJavaScript("document.getElementById('p').textContent");
	w1.destroy();

	const w2 = new BrowserWindow({ show: false, width: 220, height: 120 });
	const fileUrl = "file://" + (htmlPath.startsWith("/") ? "" : "/") + htmlPath.replace(/\\/g, "/");
	await w2.loadURL(fileUrl);
	const body2 = await w2.webContents.executeJavaScript("document.getElementById('p').textContent");
	w2.destroy();

	const wEd = new BrowserWindow({ show: false, width: 300, height: 200, webPreferences: { preload: preloadPath } });
	await wEd.loadURL("data:text/html," + encodeURIComponent("<title>EdA</title><script>monaco.editor.create();</script>"));
	await wEd.webContents.executeJavaScript("window.editor.setValue('body{}')");
	wEd.destroy();

	return { t1, body1, body2, preloadSeen };
};
"#
        )
        .unwrap()
    );
    let body_b = format!(
        r#"const n = await native("PluginB/b.native.ts", {native});
await n("touchFs");
globalThis.__bReady = true;
"#,
        native = serde_json::to_string(
            r#""use strict";
const fs = require("fs");
exports.touchFs = () => {
	fs.writeFileSync("b.txt", "b", "utf8");
	return true;
};
"#
        )
        .unwrap()
    );
    for (name, body) in [("PluginA", body_a), ("PluginB", body_b)] {
        files.lock().unwrap().insert(
            format!("/{name}.json"),
            json!({ "name": name, "version": "1.0.0", "hash": name })
                .to_string()
                .into_bytes(),
        );
        files.lock().unwrap().insert(
            format!("/{name}.mjs"),
            format!("{HEADER}{body}").into_bytes(),
        );
    }
    let base = serve(files);
    let dir = temp_dir("bw-scope");
    let luna = Luna::start(config(&dir), Arc::new(CompatHost::default())).unwrap();
    luna.install(&format!("{base}/PluginA.mjs"));
    wait_until(&luna, 20, |_| results(&dir)["aReady"] == json!(true));
    luna.install(&format!("{base}/PluginB.mjs"));
    wait_until(&luna, 20, |_| results(&dir)["done"] == json!(true));
    let r = results(&dir);
    assert_eq!(
        r["loadA"],
        json!({
            "t1": "WinA",
            "body1": "helloA",
            "body2": "helloA",
            "preloadSeen": "fromA",
        }),
        "{r}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
