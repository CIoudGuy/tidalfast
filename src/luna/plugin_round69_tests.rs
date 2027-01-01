//! Plugin round 69: Node and Electron behaviour that plugins of the live
//! stores rely on, each gap proved with a made-up plugin.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::Duration;

use serde_json::json;

use super::super::super::{LogLevel, Luna};
use super::super::{config, wait_until};
use super::{results, run};

/// `ipcMain.off`, `removeListener` and a `once` that fired take the listener
/// off (each called the other without end, so the plugin died with a stack
/// overflow).
#[test]
fn ipc_main_listeners_come_off() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/ipc.native.ts", `"use strict";
const { ipcMain } = require("electron");
exports.go = () => {
	const heard = [];
	const fn = () => heard.push("on");
	ipcMain.on("t:off", fn);
	ipcMain.emit("t:off", {});
	ipcMain.off("t:off", fn);
	ipcMain.emit("t:off", {});
	ipcMain.once("t:once", () => heard.push("once"));
	ipcMain.emit("t:once", {});
	ipcMain.emit("t:once", {});
	ipcMain.addListener("t:remove", fn);
	ipcMain.removeListener("t:remove", fn);
	ipcMain.once("t:early", fn);
	ipcMain.off("t:early", fn);
	ipcMain.emit("t:early", {});
	return heard.join(",") + "|" + ["t:off", "t:once", "t:remove", "t:early"].map((c) => ipcMain.listenerCount(c)).join(",");
};
`);
await check("heard", () => n("go"));
R.done = true;
"#,
    );
    assert_eq!(r["heard"], "on,once|0,0,0,0", "{r}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// `socket.end()` closes the plugin's half only: what the other side answers
/// still arrives, then `end` and `close` (the whole connection went, so a
/// request sent with `end(request)` never got its answer). A plugin's server
/// likewise answers a client that said it is done.
#[test]
fn a_socket_that_ended_still_gets_its_answer() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut asked = String::new();
        let _ = s.read_to_string(&mut asked);
        std::thread::sleep(Duration::from_millis(80));
        let _ = s.write_all(format!("answer to {asked}").as_bytes());
    });
    let body = r#"
const n = await native("Compat/half.native.ts", `"use strict";
const net = require("net");
exports.ask = (port) => new Promise((res) => {
	const seen = [];
	const c = net.connect(port, "127.0.0.1", () => c.end("ping"));
	c.on("data", (d) => seen.push(String(d)));
	c.on("end", () => seen.push("end"));
	c.on("error", (e) => seen.push("error " + e.message));
	c.on("close", () => res(seen.join("|")));
});
exports.serve = () => new Promise((res) => {
	const server = net.createServer((s) => s.on("data", (d) => setTimeout(() => s.write("heard " + d), 0)));
	server.listen(0, "127.0.0.1", () => res(server.address().port));
});
`);
await check("ask", () => n("ask", __PORT__));
await check("port", () => n("serve"));
R.done = true;
"#
    .replace("__PORT__", &port.to_string());
    let (r, luna, _, dir) = run("Compat", &body);
    assert_eq!(r["ask"], "answer to ping|end", "{r}");
    let server = r["port"].as_u64().expect("the server's port") as u16;
    let mut c = TcpStream::connect(("127.0.0.1", server)).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    c.write_all(b"me").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    c.shutdown(Shutdown::Write).unwrap();
    let mut heard = String::new();
    c.read_to_string(&mut heard).unwrap();
    assert_eq!(heard, "heard me");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin that keeps the channel of its native module calls it after it
/// was turned off and on again, as in TidaLuna, where a module stays
/// registered until the app closes ("Native module … is not registered").
#[test]
fn a_native_module_answers_after_its_plugin_restarts() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
globalThis.__compatChannel ??= await __ipcRenderer.invoke("__Luna.registerNative", "Compat/kept.native.ts", `exports.hi = () => "hi";`);
R.runs = (R.runs ?? 0) + 1;
await check("run" + R.runs, () => __ipcRenderer.invoke(globalThis.__compatChannel, "hi"));
R.done = true;
"#,
    );
    assert_eq!(r["run1"], "hi", "{r}");
    luna.set_enabled("Compat", false);
    wait_until(&luna, 20, |s| s.plugins.iter().all(|p| !p.enabled));
    luna.set_enabled("Compat", true);
    wait_until(&luna, 20, |_| !results(&dir)["run2"].is_null());
    let r = results(&dir);
    assert_eq!(r["run2"], "hi", "{r}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// `process.env` names a home folder, the same as `os.homedir()`: the
/// plugin's own (a plugin that builds paths from it threw without one).
#[test]
fn the_environment_names_the_plugins_home() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/env.native.ts", `"use strict";
const fs = require("fs"), os = require("os"), path = require("path");
exports.go = () => {
	const home = process.env.HOME || process.env.USERPROFILE || "";
	const data = path.join(process.platform === "win32" ? process.env.APPDATA : home, "made-by-a-test.txt");
	fs.writeFileSync(data, "kept");
	return [home === os.homedir(), fs.statSync(home).isDirectory(), fs.readFileSync(data, "utf8"), home in { ...process.env }, Object.values({ ...process.env }).includes(home)].join(",");
};
exports.set = () => {
	const name = process.platform === "win32" ? "USERPROFILE" : "HOME";
	process.env[name] = "/elsewhere";
	return process.env[name];
};
`);
await check("home", () => n("go"));
await check("set", () => n("set"));
R.done = true;
"#,
    );
    assert_eq!(r["home"], "true,true,kept,false,true", "{r}");
    assert_eq!(r["set"], "/elsewhere", "{r}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// An error's `stack` begins with its name and message, as V8's does: many
/// plugins show or log only the stack. The app's own log lines still say it
/// once.
#[test]
fn an_errors_stack_begins_with_what_it_says() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const lines = (e) => e.stack.split("\n");
R.made = lines(new RangeError("too far"))[0];
R.frame = /^ {4}at .*\(plugin:Compat@/.test(lines(new Error("x"))[1]);
R.bare = lines(new Error())[0];
class Odd extends Error { constructor(m) { super(m); this.name = "Odd"; } }
R.own = lines(new Odd("late name"))[0];
try { null.x; } catch (e) { R.engines = lines(e)[0].startsWith("TypeError: "); }
const plain = { name: "Plain", message: "object" };
Error.captureStackTrace(plain);
R.captured = lines(plain)[0];
R.hook = typeof Error.prepareStackTrace;
Error.prepareStackTrace = (e, sites) => e.message + ":" + Array.isArray(sites);
R.hooked = new Error("mine").stack;
Error.prepareStackTrace = undefined;
R.after = lines(new Error("theirs"))[0];
console.error(new Error("said once"));
console.error(new Error("outer", { cause: new TypeError("inner") }));
R.done = true;
"#,
    );
    assert_eq!(r["made"], "RangeError: too far", "{r}");
    assert_eq!(r["frame"], true, "{r}");
    assert_eq!(r["bare"], "Error", "{r}");
    assert_eq!(r["own"], "Error: late name", "{r}");
    assert_eq!(r["engines"], true, "{r}");
    assert_eq!(r["captured"], "Plain: object", "{r}");
    assert_eq!(r["hook"], "undefined", "{r}");
    assert_eq!(r["hooked"], "mine:true", "{r}");
    assert_eq!(r["after"], "Error: theirs", "{r}");
    let s = luna.snapshot();
    let logs = &s.plugins.iter().find(|p| p.name == "Compat").unwrap().logs;
    let line = |what: &str| {
        logs.iter()
            .find(|l| l.level == LogLevel::Error && l.message.contains(what))
            .unwrap_or_else(|| panic!("{what}: {logs:#?}"))
            .message
            .clone()
    };
    let once = line("said once");
    assert_eq!(once.matches("said once").count(), 1, "{once}");
    assert!(once.contains("Error: said once\n    at "), "{once}");
    let both = line("outer");
    assert!(
        both.contains("Caused by: TypeError: inner\n    at "),
        "{both}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Turning a plugin off while a request of its runs says nothing in its log
/// ("Unhandled promise rejection: ECANCELED: the plugin stopped"): the user
/// stopped it, it did not fail.
#[test]
fn a_stopped_plugins_requests_are_no_errors() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let held = std::thread::spawn(move || {
        // Never answered.
        let (s, _) = l.accept().unwrap();
        s
    });
    let (_, luna, _, dir) = run(
        "Compat",
        &r#"
void fetch("http://127.0.0.1:__PORT__/never");
R.done = true;
"#
        .replace("__PORT__", &port.to_string()),
    );
    let socket = held.join().unwrap();
    luna.set_enabled("Compat", false);
    wait_until(&luna, 20, |s| s.plugins.iter().all(|p| !p.enabled));
    for _ in 0..20 {
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = luna.snapshot();
    let said: Vec<_> = s
        .plugins
        .iter()
        .flat_map(|p| &p.logs)
        .filter(|l| l.message.contains("the plugin stopped"))
        .collect();
    assert!(said.is_empty(), "{said:#?}");
    drop(socket);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin's code goes on when an answer it was waiting for comes after it
/// was stopped: the stylesheet and the element it puts on the page then are
/// taken away, and a timer it starts does not run on. A colour stayed on the
/// progress bar until the app was restarted.
#[test]
fn what_a_stopped_plugin_does_later_is_taken_back() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let held = std::thread::spawn(move || l.accept().unwrap().0);
    let (_, luna, _, dir) = run(
        "Compat",
        &r##"
const look = new lib.StyleTag("late-look", unloads);
look.css = "#progressBar { color: rgb(1, 2, 3); }";
void (async () => {
	await fetch("http://127.0.0.1:__PORT__/late");
	look.css = "#progressBar { color: rgb(4, 5, 6); }";
	document.body.append(document.createElement("b"));
	setInterval(() => console.log("still here"), 1);
	console.log("went on");
})();
R.done = true;
"##
        .replace("__PORT__", &port.to_string()),
    );
    let mut socket = held.join().unwrap();
    luna.sync_dom(crate::luna::dom_anchors::sample_tree());
    luna.sync(Duration::from_secs(5));
    wait_until(&luna, 20, |_| luna.dom_overlay().active);
    luna.set_enabled("Compat", false);
    let said = |s: &crate::luna::LunaSnapshot, what: &str| {
        s.plugins
            .iter()
            .flat_map(|p| &p.logs)
            .filter(|l| l.message.contains(what))
            .count()
    };
    wait_until(&luna, 20, |s| s.plugins.iter().all(|p| !p.enabled));
    wait_until(&luna, 20, |_| !luna.dom_overlay().active);
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
        .unwrap();
    wait_until(&luna, 20, |s| said(s, "went on") == 1);
    let ticks_after_a_while = || {
        for _ in 0..10 {
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(20));
        }
        said(&luna.snapshot(), "still here")
    };
    let ticks = ticks_after_a_while();
    assert!(!luna.dom_overlay().active);
    assert_eq!(ticks_after_a_while(), ticks);

    // Started again, it works as before.
    luna.set_enabled("Compat", true);
    wait_until(&luna, 20, |_| luna.dom_overlay().active);
    drop(socket);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// An event written as JSON says whether it is trusted and nothing else, as
/// in a browser: its target led to the whole page, and the plugin that logs
/// what went wrong with `JSON.stringify(e)` got an error in place of it.
#[test]
fn an_event_as_json_is_short() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const said = {};
const el = document.createElement("div");
el.addEventListener("click", (e) => (said.click = JSON.stringify(e)));
el.click();
said.own = JSON.stringify({ e: new CustomEvent("x", { detail: { a: 1 } }) });
said.error = JSON.stringify(new ErrorEvent("error", { message: "m" }));
R.said = said;
R.done = true;
"#,
    );
    assert_eq!(
        r["said"],
        json!({
            "click": r#"{"isTrusted":false}"#,
            "own": r#"{"e":{"isTrusted":false}}"#,
            "error": r#"{"isTrusted":false}"#,
        }),
        "{r}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin's settings and stores keep what TidaLuna's (IndexedDB) keep, also
/// past a restart: dates, maps, sets, an object that holds itself. They came
/// back as JSON leaves them, and a date or a map in the settings could not be
/// used at all: its methods do not work on the proxy it was handed out as.
/// What JSON keeps stays plain JSON in the file.
#[test]
fn stores_keep_dates_maps_and_sets() {
    let (r, luna, host, dir) = run(
        "Compat",
        r#"
const s = await core.ReactiveStore.getPluginStorage("Compat", { n: 1, list: [] });
const db = core.ReactiveStore.getStore("Compat.db");
const run = (R.runs = (R.runs ?? 0) + 1);
await check("wrote" + run, async () => {
	if (run > 1) return;
	s.when = new Date(86400000);
	s.seen = new Set(["a"]);
	s.list.push({ at: new Date(5) });
	const own = { size: NaN, left: undefined };
	own.self = own;
	await db.set("own", own);
	await db.ensure("map", () => new Map([["k", { n: null }]]));
	await db.set("plain", { a: null, b: undefined, c: [1, "x"], f() {} });
});
await check("run" + run, async () => {
	const own = await db.get("own");
	const map = await db.get("map");
	return [s.n, s.when.getTime(), s.seen.has("a"), s.list[0].at.getTime(), own.self === own, Number.isNaN(own.size), "left" in own, map.get("k").n].join();
});
R.done = true;
"#,
    );
    let kept = "1,86400000,true,5,true,true,true,";
    assert_eq!(r["run1"], kept, "{r}");
    luna.shutdown();
    let name = crate::luna::storage::safe_name("Compat.db");
    let file = dir.join("storage").join(format!("{name}.json"));
    let file: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(file["plain"], json!({ "a": null, "c": [1, "x"] }), "{file}");

    let luna = Luna::start(config(&dir), host).unwrap();
    wait_until(&luna, 20, |_| !results(&dir)["run2"].is_null());
    let r = results(&dir);
    assert_eq!(r["run2"], kept, "{r}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// The themes' CSS is kept once for the whole process: a test that has it for
/// itself is not disturbed by the runtimes of the tests beside it (one that
/// waits for the first runtime's failed whenever another test's came first).
#[test]
fn a_held_theme_cache_is_left_alone() {
    let _held = crate::luna::themes::test_cache_lock();
    crate::luna::themes::clear_cached_themes();
    let (_, luna, _, dir) = run("Compat", "R.done = true;");
    assert!(!crate::luna::themes::cache_synced());
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}
