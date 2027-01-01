//! Plugin round 61: TidaLuna 1.20.7-beta's loader, and Chromium's behaviour
//! as store plugins use it, each gap proved with a made-up plugin.

use super::*;

/// A library plugin as TidaLuna builds one: `v` is its version.
fn library(v: u32, delay_ms: u32) -> String {
    format!(
        "export const unloads = new Set();\nawait new Promise((r) => setTimeout(r, {delay_ms}));\nexport const v = {v};\n"
    )
}

/// What TidaLuna's build puts in a plugin for a module another plugin
/// exports (`build/index.ts`, `dynamicExternalsPlugin`).
fn external(module: &str, me: &str) -> String {
    format!(
        "(() => {{ const m = luna?.core?.modules?.[\"{module}\"]; if (m === undefined) throw new Error(\"Cannot find module {module} in luna.core.modules\"); luna.core.LunaPlugin.getByName(\"{module}\")?.addDependant(luna.core.LunaPlugin.getByName(\"{me}\")); return m; }})()"
    )
}

fn dep_results(dir: &Path) -> Value {
    super::storage::read_json(
        &dir.join("settings")
            .join(format!("{}.json", safe_name("Dep.results"))),
    )
    .and_then(|v| v.get("Dep.results").cloned())
    .unwrap_or(Value::Null)
}

fn put(files: &Files, name: &str, hash: &str, body: String) {
    let file = name.trim_start_matches("@t61/").to_string();
    let mut files = files.lock().unwrap();
    files.insert(
        format!("/{file}.json"),
        json!({ "name": name, "hash": hash })
            .to_string()
            .into_bytes(),
    );
    files.insert(format!("/{file}.mjs"), body.into_bytes());
}

/// The plugins `a` and `b`, and `c`, which uses both and says so.
fn two_libraries_and_their_user(files: &Files, folder: &str) -> (Luna, PathBuf) {
    put(files, "@t61/a", "a1", library(1, 0));
    put(files, "@t61/b", "b1", library(1, 0));
    let a = external("@t61/a", "@t61/c");
    let b = external("@t61/b", "@t61/c");
    put(
        files,
        "@t61/c",
        "c1",
        format!(
            "const a = {a};\nconst b = {b};\nexport const unloads = new Set();\nconst core = luna.core.modules[\"@luna/core\"];\nconst R = await core.ReactiveStore.getPluginStorage(\"Dep.results\", {{}});\nR.loads = (R.loads ?? 0) + 1;\nR.seen = a.v + \"/\" + b.v;\n"
        ),
    );
    let base = serve(files.clone());
    let dir = temp_dir(folder);
    let luna = Luna::start(config(&dir), Arc::new(MockHost::default())).unwrap();
    for name in ["a", "b", "c"] {
        luna.install(&format!("{base}/{name}.json"));
        let full = format!("@t61/{name}");
        wait_until(&luna, 20, |s| {
            plugin(s, &full).is_some_and(|p| p.status == PluginStatus::Running)
        });
    }
    wait_until(&luna, 10, |_| dep_results(&dir)["seen"] == "1/1");
    (luna, dir)
}

/// A library whose update cannot be installed (its package has no name, or
/// another plugin's) is not waited for: the plugin that uses it and another
/// that did update loads again. It stayed off until the next start.
#[test]
fn a_library_that_cannot_update_is_not_waited_for() {
    for (folder, package) in [
        ("deps-nameless", json!({ "hash": "a2" })),
        ("deps-taken", json!({ "name": "@t61/b", "hash": "a2" })),
    ] {
        let files: Files = Arc::default();
        let (luna, dir) = two_libraries_and_their_user(&files, folder);
        files
            .lock()
            .unwrap()
            .insert("/a.json".into(), package.to_string().into_bytes());
        put(&files, "@t61/b", "b2", library(2, 1500));
        luna.check_updates();
        wait_until(&luna, 20, |s| {
            dep_results(&dir)["seen"] == "1/2"
                && plugin(s, "@t61/c").is_some_and(|p| p.status == PluginStatus::Running)
        });
        luna.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A plugin that uses two other plugins' exports is unloaded with them
/// when they reload (an update), and loaded again once both have loaded,
/// as TidaLuna 1.20.7-beta's `loadExports` does: the first to finish
/// leaves it to the other while that one is still loading (else it fails
/// with "Cannot find module ... in luna.core.modules"). It stayed unloaded.
#[test]
fn a_plugin_using_two_plugins_loads_again_once_both_reloaded() {
    let files: Files = Arc::default();
    let put = |name: &str, hash: &str, body: String| put(&files, name, hash, body);
    let (luna, dir) = two_libraries_and_their_user(&files, "deps");
    // Both libraries are updated; `b` takes a while to load.
    put("@t61/a", "a2", library(2, 0));
    put("@t61/b", "b2", library(2, 1500));
    luna.check_updates();
    let s = wait_until(&luna, 30, |s| {
        dep_results(&dir)["seen"] == "2/2"
            && plugin(s, "@t61/c").is_some_and(|p| p.status == PluginStatus::Running)
    });
    let r = dep_results(&dir);
    let raced: Vec<String> = plugin(&s, "@t61/c")
        .map(|p| p.logs.iter().map(|l| l.message.clone()).collect())
        .unwrap_or_default();
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r["loads"], 2, "loaded once more, after both: {r}");
    assert!(
        !raced.iter().any(|m| m.contains("Cannot find module")),
        "not loaded while the other was still loading: {raced:?}"
    );
    assert_eq!(
        plugin(&s, "@t61/c").map(|p| p.status.clone()),
        Some(PluginStatus::Running)
    );
}
