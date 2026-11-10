//! Plugin round 54: gaps the API-surface conformance probe found between
//! Luna in TIDAL 2.47.0 and this runtime, each checked with a synthetic plugin
//! or the state it reads.

use serde_json::json;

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
