//! Plugin round 54: gaps the API-surface conformance probe found between
//! Luna in TIDAL 2.47.0 and this runtime, each checked with a synthetic plugin
//! or the state it reads.

use serde_json::json;

use super::coverage_tests::run_catalogue;
use super::redux::redux_state;
use super::*;

/// TIDAL's queue rows name their track by number (`mediaItemId: 123`), as
/// its favourites and the account id do; a plugin comparing a row with a
/// track's `id` (a number) finds it. An id that is not a number stays text.
#[test]
fn queue_rows_name_their_track_by_number() {
    let entry = |id: &str| QueueEntry {
        id: id.into(),
        uid: format!("{id}:0"),
        kind: "track".into(),
    };
    let snap = PlaybackSnapshot {
        queue: vec![entry("33823233"), entry("local-1")].into(),
        current_index: Some(0),
        ..Default::default()
    };
    let state = redux_state(&snap);
    let rows = &state["playQueue"]["elements"];
    assert_eq!(rows[0]["mediaItemId"], json!(33823233), "{rows}");
    assert_eq!(rows[1]["mediaItemId"], json!("local-1"), "{rows}");
}

/// `oby` as TIDAL's Luna carries it: `store.on` calls its listener when a
/// store it watches changes (a selector's reads, or a whole store), once a
/// turn; `effect` runs on a later turn and again when what it read changes; both
/// stop when disposed; the default export is the observable `$`.
/// DownloadManager's settings page keeps its fields in step this way.
#[test]
fn oby_store_listeners_hear_store_changes() {
    let (r, _) = run_catalogue(
        r#"
const oby = luna.core.modules.oby;
const s = await core.ReactiveStore.getPluginStorage("Compat.oby", { a: 1, nested: { b: 2 } });
const seen = [];
const off = oby.store.on(() => { s.a; }, () => seen.push("sel:" + s.a));
const off2 = oby.store.on(s, () => seen.push("whole"));
let runs = 0;
const offE = oby.effect(() => { runs++; s.nested.b; });
R.runsAtOnce = runs;
s.a = 2;
s.a = 3;
await new Promise((r) => setTimeout(r, 30));
s.nested.b = 5;
await new Promise((r) => setTimeout(r, 30));
s.a = 3;
await new Promise((r) => setTimeout(r, 30));
off(); off2(); offE();
s.a = 9;
s.nested.b = 6;
await new Promise((r) => setTimeout(r, 30));
R.seen = seen;
R.runs = runs;
R.def = typeof oby.default;
R.obs = oby.default(4)();
R.defStore = typeof oby.default.store.on + " " + typeof oby.default.effect;
R.done = true;
"#,
        |_, _| {},
    );
    assert_eq!(r["runsAtOnce"], json!(0), "{r}");
    assert_eq!(r["seen"], json!(["sel:3", "whole", "whole"]), "{r}");
    assert_eq!(r["runs"], json!(2), "{r}");
    assert_eq!(r["def"], json!("function"), "{r}");
    assert_eq!(r["obs"], json!(4), "{r}");
    assert_eq!(r["defStore"], json!("function function"), "{r}");
}
