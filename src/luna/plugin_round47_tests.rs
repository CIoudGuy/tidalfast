//! Plugin round 47: TIDAL 2.47.0's replies to the loads plugins dispatch,
//! each proved with a made-up plugin.

use serde_json::json;

use super::*;

/// A host whose mixes hold two songs, and which keeps the plugins' toasts.
#[derive(Default)]
struct MixHost {
    notes: Mutex<Vec<String>>,
}

impl LunaHost for MixHost {
    fn playback(&self) -> PlaybackSnapshot {
        PlaybackSnapshot::default()
    }
    fn command(&self, _: HostCommand) {}
    fn notify(&self, _plugin: Option<&str>, _level: NotifyLevel, message: &str) {
        self.notes.lock().unwrap().push(message.to_string());
    }
    fn outbound(&self, _plugin: Option<&str>, _request: &NetRequest) -> NetVerdict {
        NetVerdict::Deny("not sent in the test".into())
    }
    fn mix_items(&self, id: &str) -> Vec<serde_json::Value> {
        if id != "0a1b2c" {
            return Vec::new();
        }
        [11, 12]
            .into_iter()
            .map(|n| json!({ "item": { "id": n, "title": format!("Song {n}") }, "type": "track" }))
            .collect()
    }
}

/// `mix/LOAD_TRACK_LIST_FOR_MIX_ID` is answered as TIDAL answers it:
/// `mix/LOAD_ALL_MIX_MEDIA_ITEMS_SUCCESS` with the mix's items as
/// `mixes/{id}/items` lists them, the mix and the action's `reset`
/// (DownloadManager collects a mix's songs from it and waited 10 s for an
/// answer that never came). A mix that cannot be read gets none.
#[test]
fn a_mix_track_list_load_is_answered_with_the_mixs_items() {
    let dir = temp_dir("round47-mix");
    let host = Arc::new(MixHost::default());
    let luna = Luna::start(config(&dir), host.clone()).unwrap();
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/Mix.json".into(),
        json!({ "name": "Mix", "version": "1.0.0", "hash": "h1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/Mix.mjs".into(),
        br#"var lib = luna?.core?.modules?.["@luna/lib"];
export const unloads = new Set();
const say = (m) => lib.redux.actions["message/MESSAGE_INFO"]({ message: JSON.stringify(m) });
lib.redux.intercept("mix/LOAD_ALL_MIX_MEDIA_ITEMS_SUCCESS", unloads, (p) => say(p));
lib.redux.actions["mix/LOAD_TRACK_LIST_FOR_MIX_ID"]({ mixId: "nope" });
lib.redux.actions["mix/LOAD_TRACK_LIST_FOR_MIX_ID"]({ mixId: "0a1b2c", reset: true });
"#
        .to_vec(),
    );
    let served = serve(files);
    luna.install(&format!("{served}/Mix.mjs"));
    let notes = || host.notes.lock().unwrap().clone();
    let end = Instant::now() + Duration::from_secs(30);
    while notes().is_empty() {
        assert!(Instant::now() < end, "no answer");
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(15));
    }
    // Time for a wrong answer to the unreadable mix to arrive too.
    for _ in 0..20 {
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(15));
    }
    let got: Vec<serde_json::Value> = notes()
        .iter()
        .map(|n| serde_json::from_str(n).unwrap())
        .collect();
    assert_eq!(
        got,
        vec![json!({
            "mediaItems": [
                { "item": { "id": 11, "title": "Song 11" }, "type": "track" },
                { "item": { "id": 12, "title": "Song 12" }, "type": "track" },
            ],
            "mixId": "0a1b2c",
            "reset": true,
        })]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}
