//! Plugin round 65: the runtimes a plugin starts (a forked script's) keep
//! QuickJS's collection point inside their memory limit, as the plugins'
//! own runtime does.

use super::*;

/// The forked side of the test: about 42 MB kept for good, over two thirds
/// of a 64 MB limit with the runtime's own, then far more than the rest in
/// pairs that only point at each other, all garbage, in one task.
const CHILD: &str = r#"
let n = 0;
try {
	const keep = [];
	for (let i = 0; i < 2600; i++) keep.push(new Array(1000).fill(i));
	globalThis.__keep = keep;
	for (let i = 0; i < 600000; i++) {
		const a = { i, pad: [i, i, i, i] };
		const b = { a, pad: [i, i, i, i] };
		a.b = b;
		n++;
	}
	process.send({ made: n });
} catch (e) {
	process.send({ err: String(e?.message ?? e), made: n });
}
setImmediate(() => process.exit(0));
"#;

/// A forked script whose garbage comes in cycles while most of its limit
/// is live runs to its end: its heap is collected before it reaches the
/// limit. QuickJS put its next collection past the limit, and the script
/// failed with "out of memory".
#[test]
fn a_forked_scripts_cyclic_garbage_is_collected_before_its_heap_runs_out() {
    let native = format!(
        r#""use strict";
const fs = require("fs"), path = require("path"), os = require("os"), cp = require("child_process");
exports.run = () => new Promise((resolve) => {{
	const file = path.join(os.tmpdir(), "gc-" + Date.now() + ".cjs");
	fs.writeFileSync(file, {child}, "utf8");
	let got = null;
	const child = cp.fork(file, [], {{ execArgv: [], stdio: ["ignore", "ignore", "ignore", "ipc"] }});
	child.on("message", (m) => (got = m));
	child.on("close", (code) => {{
		try {{ fs.unlinkSync(file); }} catch {{}}
		resolve({{ got, code }});
	}});
}});
"#,
        child = serde_json::to_string(CHILD).unwrap()
    );
    let body = format!(
        "const n = await native(\"Gc65/worker.native.ts\", {});\ncheck(\"run\", () => n(\"run\")).then(() => (R.done = true));\n",
        serde_json::to_string(&native).unwrap()
    );
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/Compat.json".into(),
        json!({ "name": "Gc65", "version": "1.0.0", "hash": "g65" })
            .to_string()
            .into_bytes(),
    );
    files
        .lock()
        .unwrap()
        .insert("/Compat.mjs".into(), format!("{HEADER}{body}").into_bytes());
    let base = serve(files);
    let dir = temp_dir("gc65fork");
    let mut cfg = config(&dir);
    cfg.memory_limit = 64 * 1024 * 1024;
    let luna = Luna::start(cfg, Arc::new(CompatHost::default())).unwrap();
    luna.install(&format!("{base}/Compat.mjs"));
    wait_until(&luna, 90, |_| results(&dir)["done"] == json!(true));
    let r = results(&dir);
    assert_eq!(r["run"]["got"]["made"], json!(600000), "{r}");
    assert_eq!(r["run"]["code"], json!(0), "{r}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
