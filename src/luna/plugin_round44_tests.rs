//! Plugin round 44: what the API audit against TidaLuna 1.20.2-beta found
//! the generic layer doing differently, each proved with a made-up plugin.

use serde_json::json;

use super::dom_tests::{finish, results_until, start};
use super::*;

/// Luna's emitters (`MediaItem.onMediaTransition`, `onPreload`,
/// `PlayState.onState`, ...) call every listener at once and then wait
/// for all of them (@inrixia/helpers' `registerEmitter`). Here each
/// listener waited for the one before it, so a plugin whose listener
/// awaits a slow request (a scrobbler, a lyrics fetch) held back every
/// plugin after it, and one that never settled stopped them for good.
#[test]
fn a_slow_listener_does_not_hold_back_the_next_one() {
    let (luna, host, dir) = start(
        r##"
R.order = [];
lib.MediaItem.onMediaTransition(unloads, (item) => {
	R.order = [...R.order, "slow:" + item.id];
	return new Promise(() => {});
});
lib.MediaItem.onMediaTransition(unloads, (item) => {
	R.order = [...R.order, "next:" + item.id];
});
R.ready = true;
"##,
    );
    results_until(&luna, &dir, 10, |r| r["ready"] == true);
    for id in ["202", "303"] {
        {
            let mut snap = host.snap.lock().unwrap();
            Arc::make_mut(&mut snap.known_items).insert(
                id.into(),
                json!({ "id": id.parse::<u64>().unwrap(), "title": "Song", "duration": 200 }),
            );
            snap.current_item =
                Some(json!({ "id": id.parse::<u64>().unwrap(), "title": "Song", "duration": 200 }));
        }
        luna.event(LunaEvent::TrackChanged { id: id.into() });
        let want = format!("next:{id}");
        results_until(&luna, &dir, 10, |r| {
            r["order"]
                .as_array()
                .is_some_and(|o| o.iter().any(|v| *v == *want))
        });
    }
    let r = results_until(&luna, &dir, 5, |_| true);
    assert_eq!(
        r["order"],
        json!(["slow:202", "next:202", "slow:303", "next:303"]),
        "{r}"
    );
    finish(luna, dir);
}
