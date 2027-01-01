//! The user actions plugins intercept, and the Electron bits they call:
//! one inline mini-plugin per action family (cancel, rewrite, re-dispatch),
//! driven through `Luna::dispatch_cancelable` / `Luna::event` against a host
//! that records what plugins ask for.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;

#[derive(Default)]
struct ActionHost {
    snap: Mutex<PlaybackSnapshot>,
    commands: Mutex<Vec<HostCommand>>,
    notes: Mutex<Vec<String>>,
    opened: Mutex<Vec<String>>,
    clip: Mutex<Option<String>>,
    /// What the user picks in the next file dialogs, in turn; none left
    /// means they cancel.
    dialogs: Mutex<Vec<std::path::PathBuf>>,
    /// How many times the runtime read the playback state (a store read).
    reads: std::sync::atomic::AtomicUsize,
    /// Outbound fetch URLs seen by `outbound`.
    fetches: Mutex<Vec<String>>,
}

impl LunaHost for ActionHost {
    fn playback(&self) -> PlaybackSnapshot {
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.snap.lock().unwrap().clone()
    }
    fn command(&self, c: HostCommand) {
        self.commands.lock().unwrap().push(c);
    }
    fn notify(&self, _plugin: Option<&str>, _level: NotifyLevel, message: &str) {
        self.notes.lock().unwrap().push(message.to_string());
    }
    fn open_url(&self, url: &str) {
        self.opened.lock().unwrap().push(url.to_string());
    }
    fn clipboard_write(&self, text: &str) {
        *self.clip.lock().unwrap() = Some(text.to_string());
    }
    fn clipboard_read(&self) -> Option<String> {
        self.clip.lock().unwrap().clone()
    }
    /// A write to the (pretend) account asks first, as the app's host does;
    /// so does any address with `ask-me` in it, whatever the method.
    fn outbound(&self, plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
        if let NetRequest::Fetch { url, .. } = request {
            self.fetches.lock().unwrap().push(url.clone());
        }
        match request {
            // Who the runtime says asks, and nothing sent.
            NetRequest::Fetch { method, url, .. } if url.contains("who-asks") => {
                self.notes
                    .lock()
                    .unwrap()
                    .push(format!("asked {} {method} {url}", plugin.unwrap_or("?")));
                NetVerdict::Deny("not sent in the test".into())
            }
            // Answered here: how many times it was asked so far.
            NetRequest::Fetch { url, .. } if url.contains("who-answers") => {
                let mut notes = self.notes.lock().unwrap();
                notes.push(format!("answered {url}"));
                let n = notes.iter().filter(|n| n.starts_with("answered")).count();
                NetVerdict::Respond {
                    status: 200,
                    headers: vec![("Content-Type".into(), "application/json".into())],
                    body: json!({ "n": n }).to_string().into_bytes(),
                }
            }
            NetRequest::Fetch { method, url, .. }
                if url.contains("ask-me")
                    || (method != "GET"
                        && (url.starts_with("https://desktop.tidal.com/v1/")
                            || url.starts_with("https://api.tidal.com/v2/my-collection/"))) =>
            {
                NetVerdict::Ask("change a playlist".into())
            }
            NetRequest::Tcp { host, .. } if host == "blocked.test" => {
                NetVerdict::Deny("blocked by test".into())
            }
            _ => NetVerdict::Allow,
        }
    }
    fn account_write(&self, plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
        if let NetRequest::Fetch { method, url, .. } = request {
            self.notes
                .lock()
                .unwrap()
                .push(format!("wrote {} {method} {url}", plugin.unwrap_or("?")));
        }
        NetVerdict::Respond {
            status: 200,
            headers: Vec::new(),
            body: b"{}".to_vec(),
        }
    }
    fn file_dialog(
        &self,
        _plugin: Option<&str>,
        _request: &FileDialogRequest,
    ) -> Option<Vec<std::path::PathBuf>> {
        let mut answers = self.dialogs.lock().unwrap();
        (!answers.is_empty()).then(|| vec![answers.remove(0)])
    }
}

impl ActionHost {
    fn commands(&self) -> Vec<HostCommand> {
        self.commands.lock().unwrap().clone()
    }
    fn notes(&self) -> Vec<String> {
        self.notes.lock().unwrap().clone()
    }
    /// Wait for `cond` on the host, letting the runtime run meanwhile.
    fn wait(&self, luna: &Luna, what: &str, cond: impl Fn(&ActionHost) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !cond(self) {
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}; commands {:?}, notes {:?}",
                self.commands(),
                self.notes()
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

const HEADER: &str = r#"var lib = luna?.core?.modules?.["@luna/lib"];
export const unloads = new Set();
const say = (m) => lib.redux.actions["message/MESSAGE_INFO"]({ message: typeof m === "string" ? m : JSON.stringify(m) });
const native = async (file, code) => {
	const ch = await __ipcRenderer.invoke("__Luna.registerNative", file, code);
	return (name, ...a) => __ipcRenderer.invoke(ch, name, ...a);
};
"#;

fn start(body: &str, snap: PlaybackSnapshot) -> (Luna, Arc<ActionHost>, std::path::PathBuf) {
    start_with_dialog(body, snap, Vec::new())
}

fn start_with_dialog(
    body: &str,
    snap: PlaybackSnapshot,
    dialogs: Vec<std::path::PathBuf>,
) -> (Luna, Arc<ActionHost>, std::path::PathBuf) {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/Actions.json".into(),
        json!({ "name": "Actions", "version": "1.0.0", "hash": "a1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/Actions.mjs".into(),
        format!("{HEADER}{body}").into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("actions");
    let host = Arc::new(ActionHost::default());
    *host.snap.lock().unwrap() = snap;
    *host.dialogs.lock().unwrap() = dialogs;
    let luna = Luna::start(config(&dir), host.clone()).unwrap();
    luna.install(&format!("{base}/Actions.mjs"));
    wait_until(&luna, 30, |s| {
        plugin(s, "Actions").is_some_and(|p| p.status == PluginStatus::Running)
    });
    (luna, host, dir)
}

fn entry(id: &str, uid: &str) -> QueueEntry {
    QueueEntry {
        id: id.into(),
        uid: uid.into(),
        kind: "track".into(),
    }
}

fn item(id: u64, title: &str) -> Value {
    json!({ "id": id, "title": title, "duration": 200, "artists": [{ "id": 1, "name": "A" }] })
}

fn answer(luna: &Luna, kind: &str, payload: Value) -> bool {
    luna.dispatch_cancelable(kind, payload)
        .recv_timeout(Duration::from_secs(5))
        .expect("the runtime answers")
}

/// The songs, by id: `(id, title)` pairs.
fn songs(list: &[(u64, &str)]) -> Arc<std::collections::BTreeMap<String, Value>> {
    Arc::new(
        list.iter()
            .map(|(id, title)| (id.to_string(), item(*id, title)))
            .collect(),
    )
}

/// What the parted state reads are checked against: three queued songs,
/// the first playing, a favourite and a loaded list.
fn parted_snapshot() -> PlaybackSnapshot {
    PlaybackSnapshot {
        queue: vec![entry("1", "1:0"), entry("2", "2:0"), entry("3", "3:0")].into(),
        current_index: Some(0),
        current_item: Some(item(1, "A")),
        known_items: songs(&[(1, "A"), (2, "B"), (3, "C")]),
        favorite_tracks: vec!["1".to_string()].into(),
        track_lists: [(
            "album/7".to_string(),
            Arc::new(vec!["1".to_string(), "2".to_string()]),
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
}

/// A read of the store names the large parts it holds (their tags, as the
/// last answer gave them), and the answer leaves out exactly those. Each
/// change of what a part is made of (the queue's rows or the source they
/// name, the songs or the playing one, the favourites, a list) gives that
/// part a new tag, so the next read gets it again; the others stay out.
#[test]
fn a_read_of_the_state_leaves_out_only_the_parts_the_reader_holds() {
    use super::redux::{StateParts, redux_state_parts};
    let mut snap = parted_snapshot();
    let mut parts = StateParts::default();
    let first = redux_state_parts(&snap, &Value::Null, &mut parts);
    assert_eq!(
        first["playQueue"]["elements"].as_array().map(Vec::len),
        Some(3)
    );
    assert_eq!(first["content"]["mediaItems"]["2"]["item"]["title"], "B");
    assert_eq!(first["favorites"]["tracks"], json!([1]));
    assert_eq!(
        first["content"]["trackLists"]["album/7"]["items"],
        json!([1, 2])
    );
    let sent = |read: &Value, part: &str| match part {
        "queue" => read["playQueue"].get("elements").is_some(),
        "songs" => read["content"].get("mediaItems").is_some(),
        "favorites" => read.get("favorites").is_some(),
        "playing" => read.get("tidalfastCurrentMediaItem").is_some(),
        _ => read["content"].get("trackLists").is_some(),
    };
    let all = ["queue", "songs", "favorites", "lists", "playing"];
    let mut held = first["tidalfastParts"].clone();
    let again = redux_state_parts(&snap, &held, &mut parts);
    assert_eq!(again["tidalfastParts"], held, "nothing changed");
    for part in all {
        assert!(!sent(&again, part), "{part} sent again");
    }
    assert_eq!(again["playQueue"]["currentIndex"], json!(0));
    type Change = Box<dyn Fn(&mut PlaybackSnapshot)>;
    let changes: Vec<(&str, Change)> = vec![
        (
            "queue",
            Box::new(|s| {
                s.queue = vec![entry("1", "1:0"), entry("3", "3:0"), entry("2", "2:0")].into()
            }),
        ),
        (
            "queue",
            Box::new(|s| {
                s.source = Some(QueueSource {
                    kind: "album".into(),
                    id: "7".into(),
                    ..Default::default()
                })
            }),
        ),
        (
            "songs",
            Box::new(|s| s.known_items = songs(&[(1, "A"), (2, "B (live)"), (3, "C")])),
        ),
        ("playing", Box::new(|s| s.current_item = Some(item(2, "B")))),
        ("playing", Box::new(|s| s.current_index = Some(1))),
        (
            "favorites",
            Box::new(|s| s.favorite_tracks = Vec::new().into()),
        ),
        (
            "favorites",
            Box::new(|s| s.favorite_playlists = vec!["p".to_string()]),
        ),
        (
            "lists",
            Box::new(|s| {
                s.track_lists
                    .insert("album/7".into(), Arc::new(vec!["2".to_string()]));
            }),
        ),
        (
            "lists",
            Box::new(|s| {
                s.track_lists
                    .insert("playlist/p".into(), Arc::new(vec!["1".to_string()]));
            }),
        ),
    ];
    for (changed, change) in changes {
        change(&mut snap);
        let read = redux_state_parts(&snap, &held, &mut parts);
        let now = read["tidalfastParts"].clone();
        for part in all {
            assert_eq!(
                now[part] != held[part],
                part == changed,
                "{changed}: {part}'s tag"
            );
            assert_eq!(sent(&read, part), part == changed, "{changed}: {part} sent");
        }
        held = now;
    }
    // The playing row moved with the last change of songs: the small
    // slices say so on every read.
    let read = redux_state_parts(&snap, &held, &mut parts);
    assert_eq!(read["playQueue"]["currentIndex"], json!(1));
    assert_eq!(read["playbackControls"]["mediaProduct"]["productId"], "3");
}

/// What the store's reads keep between them (the large parts a read holds,
/// the songs the content loop merged, the queue's signature) never shows a
/// state that is gone: each change the host makes reaches the next read,
/// and the parts it did not change are the objects the read before had.
#[test]
fn every_change_of_the_store_reaches_the_next_read_at_once() {
    let (luna, host, dir) = start(
        r#"
let prev = null;
lib.redux.intercept("tidalfast/TEST_READ", unloads, () => {
	const s = lib.redux.store.getState();
	const q = s.playQueue.elements;
	const m = s.content.mediaItems;
	const f = s.favorites;
	const l = s.content.trackLists;
	say({
		queue: q.map((e) => `${e.mediaItemId}@${e.context?.id ?? ""}`),
		titles: q.map((e) => m[e.mediaItemId]?.item?.title ?? null),
		favorites: [...f.tracks, ...f.playlists],
		lists: Object.fromEntries(Object.entries(l).map(([k, v]) => [k, v.items])),
		same: prev ? [q === prev[0], m === prev[1], f === prev[2], l === prev[3]] : null,
	});
	prev = [q, m, f, l];
});
"#,
        parted_snapshot(),
    );
    let read = || -> Value {
        let n = host.notes().len();
        assert!(answer(&luna, "tidalfast/TEST_READ", Value::Null));
        host.wait(&luna, "the read", |h| h.notes().len() > n);
        serde_json::from_str(&host.notes()[n]).unwrap()
    };
    let first = read();
    assert_eq!(first["queue"], json!(["1@", "2@", "3@"]));
    assert_eq!(first["titles"], json!(["A", "B", "C"]));
    assert_eq!(first["favorites"], json!([1]));
    assert_eq!(first["lists"], json!({ "album/7": [1, 2] }));
    assert_eq!(
        read()["same"],
        json!([true, true, true, true]),
        "nothing changed"
    );
    let change = |f: &dyn Fn(&mut PlaybackSnapshot)| f(&mut host.snap.lock().unwrap());
    // The rows after the playing one change places.
    change(&|s| s.queue = vec![entry("1", "1:0"), entry("3", "3:0"), entry("2", "2:0")].into());
    let r = read();
    assert_eq!(
        r["queue"],
        json!(["1@", "3@", "2@"]),
        "the queue's new order"
    );
    assert_eq!(r["same"], json!([false, true, true, true]));
    change(&|s| {
        s.source = Some(QueueSource {
            kind: "album".into(),
            id: "7".into(),
            ..Default::default()
        })
    });
    assert_eq!(
        read()["queue"],
        json!(["1@7", "3@7", "2@7"]),
        "the rows' source"
    );
    change(&|s| s.known_items = songs(&[(1, "A"), (2, "B (live)"), (3, "C")]));
    let r = read();
    assert_eq!(
        r["titles"],
        json!(["A", "C", "B (live)"]),
        "a song's new title"
    );
    assert_eq!(r["same"], json!([true, false, true, true]));
    change(&|s| s.favorite_tracks = vec!["2".to_string()].into());
    let r = read();
    assert_eq!(r["favorites"], json!([2]), "a new favourite");
    assert_eq!(r["same"], json!([true, true, false, true]));
    change(&|s| {
        s.track_lists
            .insert("album/7".into(), Arc::new(vec!["2".to_string()]));
    });
    let r = read();
    assert_eq!(r["lists"], json!({ "album/7": [2] }), "a list's new songs");
    assert_eq!(r["same"], json!([true, true, true, false]));
    // The same songs made again (a new copy): the same objects.
    change(&|s| s.known_items = songs(&[(1, "A"), (2, "B (live)"), (3, "C")]));
    let r = read();
    assert_eq!(r["titles"], json!(["A", "C", "B (live)"]));
    assert_eq!(r["same"], json!([true, true, true, true]));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// RealMAX: cancel `ADD_NOW`, dispatch it again with a track swapped. The
/// host plays the swapped list, once (the plugin's own dispatch is not
/// offered back to it).
#[test]
fn cancel_and_redispatch_add_now() {
    let (luna, host, dir) = start(
        r#"
let calls = 0;
lib.redux.intercept("playQueue/ADD_NOW", unloads, (p) => {
	calls++;
	(async () => {
		const ids = [...p.mediaItemIds];
		ids[p.fromIndex ?? 0] = 900;
		await new Promise((r) => setTimeout(r, 20));
		lib.redux.actions["playQueue/ADD_NOW"]({ ...p, mediaItemIds: ids });
		say("calls:" + calls);
	})();
	return true;
});
"#,
        PlaybackSnapshot::default(),
    );
    let go = answer(
        &luna,
        "playQueue/ADD_NOW",
        json!({ "mediaItemIds": [100, 101], "fromIndex": 1, "context": { "type": "UNKNOWN" } }),
    );
    assert!(!go, "the plugin cancels the action");
    host.wait(&luna, "the replacement", |h| {
        h.commands().contains(&HostCommand::PlayNowFrom {
            ids: vec!["100".into(), "900".into()],
            index: 1,
        })
    });
    std::thread::sleep(Duration::from_millis(300));
    luna.sync(Duration::from_secs(5));
    assert_eq!(host.commands().len(), 1, "{:?}", host.commands());
    assert_eq!(host.notes(), vec!["calls:1".to_string()]);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// KoreanSearch-style: a cancelled `SEARCH_COMMIT` comes back with a
/// rewritten phrase, and that is what the host searches for.
#[test]
fn cancel_and_rewrite_search_phrase() {
    let (luna, host, dir) = start(
        r#"
lib.redux.intercept("search/SET_SEARCH_PHRASE", unloads, (p) => { say("typing:" + p.searchPhrase); });
lib.redux.intercept("search/SEARCH_COMMIT", unloads, (phrase) => {
	if (phrase !== "ssg") return;
	lib.redux.actions["search/SEARCH_COMMIT"]("rewritten");
	return true;
});
"#,
        PlaybackSnapshot::default(),
    );
    assert!(answer(
        &luna,
        "search/SET_SEARCH_PHRASE",
        json!({ "searchPhrase": "ssg" })
    ));
    assert!(!answer(&luna, "search/SEARCH_COMMIT", json!("ssg")));
    assert!(answer(&luna, "search/SEARCH_COMMIT", json!("untouched")));
    host.wait(&luna, "the search", |h| {
        h.commands() == vec![HostCommand::Search("rewritten".into())]
    });
    assert_eq!(host.notes(), vec!["typing:ssg".to_string()]);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// No Remix: the plugin reads the queue and what is known of its tracks,
/// removes the remix row, and sees it gone at once even though the app has
/// not applied the removal yet.
#[test]
fn remove_element_shows_in_the_queue_before_the_app_applies_it() {
    let snap = PlaybackSnapshot {
        queue: vec![entry("1", "1:0"), entry("2", "2:0"), entry("3", "3:0")].into(),
        current_index: Some(0),
        known_items: [
            ("1".to_string(), item(1, "Song")),
            ("2".to_string(), item(2, "Song (Club Remix)")),
            ("3".to_string(), item(3, "Other")),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>()
        .into(),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
lib.redux.intercept("playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE", unloads, () => {
	const s = lib.redux.store.getState();
	const { elements } = s.playQueue;
	const bad = elements.find((e) => /remix/i.test(s.content.mediaItems[e.mediaItemId]?.item?.title ?? ""));
	const before = elements.length;
	lib.redux.actions["playQueue/REMOVE_ELEMENT"]({ uid: bad.uid });
	const after = lib.redux.store.getState().playQueue.elements;
	say({ bad: bad.mediaItemId, before, after: after.length, left: after.map((e) => e.mediaItemId) });
});
"#,
        snap,
    );
    assert!(answer(
        &luna,
        "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE",
        json!({ "items": [4], "position": "last" })
    ));
    host.wait(&luna, "the removal", |h| {
        h.commands() == vec![HostCommand::RemoveUid("2:0".into())]
    });
    let note: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(
        note,
        json!({ "bad": 2, "before": 3, "after": 2, "left": [1, 3] })
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// No Remix on a playlist: the app takes out only the songs the user queued,
/// the rest of the playlist plays from its context. A removal of such a row is
/// still handed to the app, but the plugin must not see it gone for a moment
/// and back after (the plugin would remove it again, and again).
#[test]
fn remove_element_shows_only_the_rows_the_app_can_remove() {
    let snap = PlaybackSnapshot {
        queue: vec![
            entry("1", "1:0"),
            entry("2", "2:0"),
            entry("3", "3:0"),
            entry("4", "4:0"),
        ]
        .into(),
        removable_rows: Some(1),
        current_index: Some(0),
        known_items: [
            ("1".to_string(), item(1, "Song")),
            ("2".to_string(), item(2, "Queued Remix")),
            ("3".to_string(), item(3, "Playlist Remix")),
            ("4".to_string(), item(4, "Other")),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>()
        .into(),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
lib.redux.intercept("playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE", unloads, () => {
	const left = () => lib.redux.store.getState().playQueue.elements.map((e) => e.mediaItemId);
	lib.redux.actions["playQueue/REMOVE_ELEMENT"]({ uid: "3:0" });
	const afterContextRow = left();
	lib.redux.actions["playQueue/REMOVE_ELEMENT"]({ uid: "2:0" });
	say({ afterContextRow, afterQueuedRow: left() });
});
"#,
        snap,
    );
    assert!(answer(
        &luna,
        "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE",
        json!({ "items": [5], "position": "last" })
    ));
    host.wait(&luna, "the removals", |h| {
        h.commands()
            == vec![
                HostCommand::RemoveUid("3:0".into()),
                HostCommand::RemoveUid("2:0".into()),
            ]
    });
    let note: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(
        note,
        json!({ "afterContextRow": [1, 2, 3, 4], "afterQueuedRow": [1, 3, 4] })
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin's queue edit shows until the queue the host has changes: then
/// the next read has the host's queue, at once (the edit gave way only when
/// the queue's rows were read again; a kept signature of rows read before
/// would hold it over the new queue for seconds).
#[test]
fn a_plugins_queue_edit_gives_way_to_the_hosts_next_queue_at_once() {
    let snap = PlaybackSnapshot {
        queue: vec![entry("1", "1:0"), entry("2", "2:0"), entry("3", "3:0")].into(),
        current_index: Some(0),
        known_items: songs(&[(1, "A"), (2, "B"), (3, "C")]),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const left = () => lib.redux.store.getState().playQueue.elements.map((e) => e.mediaItemId);
lib.redux.intercept("tidalfast/TEST_REMOVE", unloads, () => {
	lib.redux.actions["playQueue/REMOVE_ELEMENT"]({ uid: "2:0" });
	say(left());
});
lib.redux.intercept("tidalfast/TEST_READ", unloads, () => say(left()));
"#,
        snap,
    );
    let ask = |kind: &str| -> Value {
        let n = host.notes().len();
        assert!(answer(&luna, kind, Value::Null));
        host.wait(&luna, kind, |h| h.notes().len() > n);
        serde_json::from_str(&host.notes()[n]).unwrap()
    };
    assert_eq!(ask("tidalfast/TEST_READ"), json!([1, 2, 3]));
    assert_eq!(
        ask("tidalfast/TEST_REMOVE"),
        json!([1, 3]),
        "the edit shows"
    );
    // The app applied it and queued a song.
    host.snap.lock().unwrap().queue =
        vec![entry("1", "1:0"), entry("3", "3:0"), entry("4", "4:0")].into();
    assert_eq!(ask("tidalfast/TEST_READ"), json!([1, 3, 4]));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// filtered-queue-fix: `content.trackLists[name]` holds the list's ids; the
/// plugin cancels the whole-list play and dispatches its filtered items
/// itself, once, behind its own flag.
#[test]
fn track_list_actions_see_the_list_and_can_be_replaced() {
    let snap = PlaybackSnapshot {
        track_lists: [(
            "album/7".to_string(),
            std::sync::Arc::new(vec!["10".into(), "11".into(), "12".into()]),
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
let mine = false;
lib.redux.intercept("playQueue/ADD_TRACK_LIST_TO_PLAY_QUEUE", unloads, (p) => {
	const list = lib.redux.store.getState().content.trackLists[p.trackListName];
	if (list === undefined || p.position !== "now") return;
	const items = (list.sorted?.defaultSort?.items ?? []).filter((id) => id != 11);
	mine = true;
	lib.redux.actions["playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE"]({ context: p.context, items, fromIndex: 1, position: "now" });
	mine = false;
	return true;
});
lib.redux.intercept("playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE", unloads, () => { if (!mine) say("saw foreign add"); });
"#,
        snap,
    );
    let go = answer(
        &luna,
        "playQueue/ADD_TRACK_LIST_TO_PLAY_QUEUE",
        json!({ "trackListName": "album/7", "position": "now", "fromIndex": 0 }),
    );
    assert!(!go);
    host.wait(&luna, "the filtered list", |h| {
        h.commands().contains(&HostCommand::PlayNowFrom {
            ids: vec!["10".into(), "12".into()],
            index: 1,
        })
    });
    // A list the plugin does not know passes through.
    assert!(answer(
        &luna,
        "playQueue/ADD_TRACK_LIST_TO_PLAY_QUEUE",
        json!({ "trackListName": "album/404", "position": "now" })
    ));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// What the host does with the plugin's own queue actions.
#[test]
fn plugin_dispatches_become_host_commands() {
    let snap = PlaybackSnapshot {
        queue: vec![entry("1", "1:0"), entry("2", "2:0")].into(),
        current_index: Some(0),
        track_lists: [(
            "playlist/p".to_string(),
            std::sync::Arc::new(vec!["1".into(), "5".into(), "6".into()]),
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const a = lib.redux.actions;
a["playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE"]({ items: [7, 8], position: "next" });
a["playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE"]({ items: [9], position: "last" });
a["playQueue/MOVE_TO"](1);
a["playQueue/MOVE_TO"]({ index: 2 });
a["playQueue/TOGGLE_SHUFFLE"]();
a["playQueue/CLEAR_ACTIVE_ITEMS"]();
a["playQueue/ADD_NOW_REST_OF_TRACK_LIST"]({ trackListName: "playlist/p", position: "last" });
a["router/PUSH"]({ pathname: "/album/5", search: "" });
a["content/REMOVE_MEDIA_ITEM_IDS_FROM_FAVORITES"]({ mediaItemIds: [3] });
a["view/REQUEST_FULLSCREEN"]();
"#,
        snap,
    );
    host.wait(&luna, "all commands", |h| h.commands().len() >= 10);
    assert_eq!(
        host.commands(),
        vec![
            HostCommand::PlayNext(vec!["7".into(), "8".into()]),
            HostCommand::AddToQueue(vec!["9".into()]),
            HostCommand::MoveTo(1),
            HostCommand::MoveTo(2),
            HostCommand::SetShuffle(true),
            HostCommand::ClearQueue,
            HostCommand::AddToQueue(vec!["5".into(), "6".into()]),
            HostCommand::Navigate("/album/5".into()),
            HostCommand::RemoveFavorites {
                kind: "track".into(),
                ids: vec!["3".into()]
            },
            HostCommand::SetFullscreen(true),
        ]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Notify-only actions reach plugins with their payloads.
#[test]
fn notify_only_actions_reach_interceptors() {
    let (luna, host, dir) = start(
        r#"
const types = [
	"content/LOAD_ITEM_LYRICS", "content/LOAD_ITEM_LYRICS_SUCCESS", "content/LOAD_ITEM_LYRICS_FAIL",
	"view/ENTERED_NOWPLAYING", "view/EXIT_NOWPLAYING", "view/REQUEST_FULLSCREEN", "view/FULLSCREEN_ALLOWED",
	"content/ADD_MEDIA_ITEMS_TO_PLAYLIST_SUCCESS", "search/SEARCH_RESULT_SUCCESS", "page/SET_PAGE_ID",
	"locale/BUNDLE_SWITCH_SUCCESS", "router/NAVIGATED", "playbackControls/PREFILL_MEDIA_PRODUCT_TRANSITION",
];
lib.redux.intercept(types, unloads, (p, type) => { say(type + "=" + JSON.stringify(p ?? null)); });
"#,
        PlaybackSnapshot::default(),
    );
    let sent = [
        ("content/LOAD_ITEM_LYRICS", json!({ "trackId": 1 })),
        (
            "content/LOAD_ITEM_LYRICS_SUCCESS",
            json!({ "trackId": 1, "lyrics": "la" }),
        ),
        ("content/LOAD_ITEM_LYRICS_FAIL", json!({ "trackId": 2 })),
        ("view/ENTERED_NOWPLAYING", Value::Null),
        ("view/EXIT_NOWPLAYING", Value::Null),
        ("view/REQUEST_FULLSCREEN", Value::Null),
        ("view/FULLSCREEN_ALLOWED", json!(true)),
        (
            "content/ADD_MEDIA_ITEMS_TO_PLAYLIST_SUCCESS",
            json!({ "playlistUUID": "u", "mediaItemIdsToAdd": [1] }),
        ),
        (
            "search/SEARCH_RESULT_SUCCESS",
            json!({ "tracks": { "items": [] } }),
        ),
        ("page/SET_PAGE_ID", json!({ "pageId": "album" })),
        (
            "locale/BUNDLE_SWITCH_SUCCESS",
            json!({ "bundleName": "en" }),
        ),
        (
            "router/NAVIGATED",
            json!({ "pathname": "/a", "path": "/a" }),
        ),
        (
            "playbackControls/PREFILL_MEDIA_PRODUCT_TRANSITION",
            json!({ "mediaProduct": { "productId": "5", "productType": "track" } }),
        ),
    ];
    for (kind, payload) in &sent {
        luna.event(LunaEvent::Action {
            kind: (*kind).into(),
            payload: payload.clone(),
        });
    }
    host.wait(&luna, "every action", |h| h.notes().len() >= sent.len());
    let notes = host.notes();
    for (kind, payload) in &sent {
        assert!(
            notes.contains(&format!("{kind}={payload}")),
            "{kind} missing from {notes:?}"
        );
    }
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// TIDAL's reducer keeps the payload the interceptors left: a plugin that
/// retitles the songs of a search answer in place (Hunminjeongeum) changes
/// what the app shows, and one that only reads it changes nothing.
#[test]
fn a_search_answer_edited_in_place_retitles_the_songs() {
    let (luna, host, dir) = start(
        r#"
lib.redux.intercept("search/SEARCH_RESULT_SUCCESS", unloads, (p) => {
	for (const t of p.tracks.items) if (t.isrc === "KRABC") t.title = "한글 제목";
	say("seen " + p.tracks.items.length);
});
"#,
        PlaybackSnapshot::default(),
    );
    luna.event(LunaEvent::Action {
        kind: "search/SEARCH_RESULT_SUCCESS".into(),
        payload: json!({ "tracks": { "items": [
            { "id": 1, "title": "Song", "isrc": "KRABC" },
            { "id": 2, "title": "Other", "isrc": "USXYZ" },
        ] } }),
    });
    host.wait(&luna, "the retitle", |h| !h.commands().is_empty());
    match host.commands().remove(0) {
        HostCommand::RetitleTracks(titles) => assert_eq!(
            titles,
            vec![
                ("1".to_string(), "한글 제목".to_string()),
                ("2".to_string(), "Other".to_string())
            ]
        ),
        other => panic!("unexpected {other:?}"),
    }
    // A plugin that leaves the payload alone sends nothing back.
    let (luna2, host2, dir2) = start(
        r#"lib.redux.intercept("search/SEARCH_RESULT_SUCCESS", unloads, (p) => { say("seen " + p.tracks.items.length); });"#,
        PlaybackSnapshot::default(),
    );
    luna2.event(LunaEvent::Action {
        kind: "search/SEARCH_RESULT_SUCCESS".into(),
        payload: json!({ "tracks": { "items": [{ "id": 1, "title": "Song" }] } }),
    });
    host2.wait(&luna2, "the read", |h| !h.notes().is_empty());
    assert!(host2.commands().is_empty());
    // An edit made seconds later (Hunminjeongeum, once MusicBrainz answers)
    // reaches the host as well.
    let (luna3, host3, dir3) = start(
        r#"
lib.redux.intercept("search/SEARCH_RESULT_SUCCESS", unloads, (p) => {
	setTimeout(() => { p.tracks.items[0].title = "나중"; }, 50);
});
"#,
        PlaybackSnapshot::default(),
    );
    luna3.event(LunaEvent::Action {
        kind: "search/SEARCH_RESULT_SUCCESS".into(),
        payload: json!({ "tracks": { "items": [{ "id": 5, "title": "Late" }] } }),
    });
    host3.wait(&luna3, "the late retitle", |h| !h.commands().is_empty());
    assert_eq!(
        host3.commands(),
        vec![HostCommand::RetitleTracks(vec![(
            "5".to_string(),
            "나중".to_string()
        )])]
    );
    luna.shutdown();
    luna2.shutdown();
    luna3.shutdown();
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir2);
    let _ = std::fs::remove_dir_all(dir3);
}

/// TIDAL's page draws from its store as `getState` answers: a plugin that
/// wraps the store's `getState` to give the playing song lyrics of its own
/// (a lyrics entity and the song's relationship to it, the shape
/// radiant-lyrics adds) has the app told those words; once the plugin puts
/// the store's own `getState` back, the app is told the song has none from
/// it.
#[test]
fn lyrics_a_plugin_gives_the_store_reach_the_app() {
    let snap = PlaybackSnapshot {
        queue: Arc::new(vec![entry("77", "u0")]),
        current_index: Some(0),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const store = luna.core.modules["@luna/core"].reduxStore;
const own = store.getState;
const words = { id: "lx1", type: "lyrics", attributes: { text: "One\nTwo", lrcText: "[00:01.00] One\n[00:02.00] Two", direction: "ltr" } };
store.getState = () => {
	const s = own.call(store);
	const t = s.entities.tracks.entities["77"];
	const track = { ...t, relationships: { ...t.relationships, lyrics: { data: [{ id: "lx1", type: "lyrics" }] } } };
	const tracks = { ...s.entities.tracks, entities: { ...s.entities.tracks.entities, 77: track } };
	return { ...s, entities: { ...s.entities, tracks, lyrics: { ids: ["lx1"], entities: { lx1: words } } } };
};
setTimeout(() => {
	store.getState = own;
	say("restored");
}, 2500);
"#,
        snap,
    );
    let told = |h: &ActionHost| {
        h.commands().into_iter().find_map(|c| match c {
            HostCommand::StoreLyrics {
                track_id: Some(id),
                lyrics: Some(l),
            } => Some((id, l)),
            _ => None,
        })
    };
    host.wait(&luna, "the words", |h| told(h).is_some());
    let (id, words) = told(&host).unwrap();
    assert_eq!(id, "77");
    assert_eq!(words["subtitles"], json!("[00:01.00] One\n[00:02.00] Two"));
    assert_eq!(words["lyrics"], json!("One\nTwo"));
    assert_eq!(words["isRightToLeft"], json!(false));
    host.wait(&luna, "none once the store is its own", |h| {
        matches!(
            h.commands().last(),
            Some(HostCommand::StoreLyrics { track_id: None, .. })
        )
    });
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin that wraps the store's `getState` calls a bound copy of the
/// store's own from its wrapper and puts that copy back as it unloads (the
/// way radiant-lyrics does): the store is its own again, so the app is told
/// the song has no words from it and the store is no longer read each
/// second for them.
#[test]
fn the_store_is_not_read_for_lyrics_once_a_plugin_puts_a_bound_copy_back() {
    let snap = PlaybackSnapshot {
        queue: Arc::new(vec![entry("77", "u0")]),
        current_index: Some(0),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const store = luna.core.modules["@luna/core"].reduxStore;
const own = store.getState.bind(store);
const words = { id: "lx1", type: "lyrics", attributes: { text: "One\nTwo", lrcText: "", direction: "ltr" } };
store.getState = () => {
	const s = own();
	const t = s.entities.tracks.entities["77"];
	const track = { ...t, relationships: { ...t.relationships, lyrics: { data: [{ id: "lx1", type: "lyrics" }] } } };
	const tracks = { ...s.entities.tracks, entities: { ...s.entities.tracks.entities, 77: track } };
	return { ...s, entities: { ...s.entities, tracks, lyrics: { ids: ["lx1"], entities: { lx1: words } } } };
};
unloads.add(() => {
	store.getState = own;
});
"#,
        snap,
    );
    host.wait(&luna, "the words", |h| {
        h.commands().iter().any(|c| {
            matches!(
                c,
                HostCommand::StoreLyrics {
                    track_id: Some(_),
                    ..
                }
            )
        })
    });
    luna.set_enabled("Actions", false);
    host.wait(&luna, "none once the plugin unloaded", |h| {
        matches!(
            h.commands().last(),
            Some(HostCommand::StoreLyrics { track_id: None, .. })
        )
    });
    let reads = || host.reads.load(std::sync::atomic::Ordering::Relaxed);
    let before = reads();
    let end = Instant::now() + Duration::from_millis(2600);
    while Instant::now() < end {
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        reads(),
        before,
        "the store was read after the plugin left it"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// The same plugin loaded again (switched off and on, reloaded or
/// updated) binds the copy it put back the first time; when it unloads
/// again and puts that copy of the copy back, the store is still its own
/// and is no longer read each second for lyrics.
#[test]
fn the_store_is_not_read_for_lyrics_after_a_plugin_loads_and_unloads_twice() {
    let snap = PlaybackSnapshot {
        queue: Arc::new(vec![entry("77", "u0")]),
        current_index: Some(0),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const store = luna.core.modules["@luna/core"].reduxStore;
const own = store.getState.bind(store);
const words = { id: "lx1", type: "lyrics", attributes: { text: "One\nTwo", lrcText: "", direction: "ltr" } };
store.getState = () => {
	const s = own();
	const t = s.entities.tracks.entities["77"];
	const track = { ...t, relationships: { ...t.relationships, lyrics: { data: [{ id: "lx1", type: "lyrics" }] } } };
	const tracks = { ...s.entities.tracks, entities: { ...s.entities.tracks.entities, 77: track } };
	return { ...s, entities: { ...s.entities, tracks, lyrics: { ids: ["lx1"], entities: { lx1: words } } } };
};
unloads.add(() => {
	store.getState = own;
});
"#,
        snap,
    );
    let words = |h: &ActionHost| {
        h.commands()
            .iter()
            .filter(|c| {
                matches!(
                    c,
                    HostCommand::StoreLyrics {
                        track_id: Some(_),
                        ..
                    }
                )
            })
            .count()
    };
    for round in 1..=2 {
        host.wait(&luna, "the words", |h| words(h) >= round);
        luna.set_enabled("Actions", false);
        host.wait(&luna, "none once the plugin unloaded", |h| {
            matches!(
                h.commands().last(),
                Some(HostCommand::StoreLyrics { track_id: None, .. })
            )
        });
        if round == 1 {
            luna.set_enabled("Actions", true);
        }
    }
    let reads = || host.reads.load(std::sync::atomic::Ordering::Relaxed);
    let before = reads();
    let end = Instant::now() + Duration::from_millis(2600);
    while Instant::now() < end {
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        reads(),
        before,
        "the store was read after the plugin left it the second time"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// What a plugin reads from the store after an action the app sent has
/// that action in it, also when it read the store in its interceptor (the
/// store it read there, before the action, was kept for the next reads).
#[test]
fn the_store_read_after_an_app_action_has_it() {
    let (luna, host, dir) = start(
        r#"
const store = luna.core.modules["@luna/core"].reduxStore;
lib.redux.intercept("view/ENTERED_NOWPLAYING", unloads, () => {
	const before = store.getState().view.isNowPlaying;
	setTimeout(() => say("open " + before + " then " + store.getState().view.isNowPlaying), 0);
});
"#,
        PlaybackSnapshot::default(),
    );
    luna.event(LunaEvent::Action {
        kind: "view/ENTERED_NOWPLAYING".into(),
        payload: Value::Null,
    });
    host.wait(&luna, "the read", |h| !h.notes().is_empty());
    assert_eq!(host.notes(), ["open false then true"]);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// TIDAL's `settings.nowPlayingActiveView`: the tab the now-playing view
/// shows, which TIDAL's header switches with
/// `settings/SET_NOW_PLAYING_ACTIVE_VIEW` (radiant-lyrics reads it, and
/// switches it to refresh what TIDAL draws). The app's switch reaches the
/// store and the plugins that intercept it; a plugin's switch reaches the
/// app and its own store.
#[test]
fn the_now_playing_tab_is_tidals_active_view_both_ways() {
    let (luna, host, dir) = start(
        r#"
const store = luna.core.modules["@luna/core"].reduxStore;
lib.redux.intercept("settings/SET_NOW_PLAYING_ACTIVE_VIEW", unloads, (v) => {
	const before = store.getState().settings.nowPlayingActiveView;
	setTimeout(() => {
		say("heard " + v + " over " + before + ", now " + store.getState().settings.nowPlayingActiveView);
		if (v === "lyrics") lib.redux.actions["settings/SET_NOW_PLAYING_ACTIVE_VIEW"]("credits");
	}, 0);
});
say("at load " + store.getState().settings.nowPlayingActiveView);
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "the load", |h| !h.notes().is_empty());
    assert_eq!(host.notes()[0], "at load null");
    luna.event(LunaEvent::Action {
        kind: "settings/SET_NOW_PLAYING_ACTIVE_VIEW".into(),
        payload: json!("lyrics"),
    });
    host.wait(&luna, "the plugin's switch", |h| !h.commands().is_empty());
    assert!(
        host.notes()
            .contains(&"heard lyrics over null, now lyrics".to_string()),
        "{:?}",
        host.notes()
    );
    assert_eq!(
        host.commands(),
        vec![HostCommand::SetNowPlayingView(Some("credits".into()))]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// The Electron surface plugins call: window controls reach the host,
/// openExternal takes only web links, the clipboard reads what was written
/// (after a click),
/// notifications become toasts, and shortcuts register without a system hook.
#[test]
fn electron_window_clipboard_notification_and_shortcuts() {
    let (luna, host, dir) = start(
        r#"
const n = await native("Actions/electron.native.ts", `"use strict";
const { BrowserWindow, shell, clipboard, Notification, globalShortcut } = require("electron");
exports.run = async () => {
	const out = {};
	const win = BrowserWindow.fromId(1);
	out.fs0 = win.isFullScreen();
	win.setFullScreen(true);
	out.fs1 = win.isFullScreen();
	win.maximize();
	out.max = win.isMaximized();
	win.minimize();
	win.unmaximize();
	out.max2 = win.isMaximized();
	await shell.openExternal("https://example.com/x");
	out.ftp = await shell.openExternal("ftp://example.com").then(() => "opened", () => "refused");
	out.file = await shell.openExternal("file:///etc/passwd").then(() => "opened", () => "refused");
	clipboard.writeText("copied");
	out.clip = clipboard.readText();
	new Notification({ title: "Hi", body: "there" }).show();
	out.reg = globalShortcut.register("CommandOrControl+Shift+K", () => {});
	out.dup = globalShortcut.register("CommandOrControl+Shift+K", () => {});
	out.is = globalShortcut.isRegistered("CommandOrControl+Shift+K");
	globalShortcut.unregister("CommandOrControl+Shift+K");
	out.gone = globalShortcut.isRegistered("CommandOrControl+Shift+K");
	return out;
};
`);
// The clipboard takes writes right after a user action: the run starts
// from a click.
document.addEventListener("click", async () => say(await n("run")), { once: true });
say("ready");
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "the listener", |h| {
        h.notes().iter().any(|n| n == "ready")
    });
    luna.dom_event(crate::luna::dom::DomEvent {
        target: crate::luna::dom::DomTarget::Host(String::new()),
        kind: "click".into(),
        data: json!({}),
    });
    host.wait(&luna, "the result", |h| h.notes().len() > 1);
    let notes = host.notes();
    let out: Value = notes
        .iter()
        .find_map(|n| serde_json::from_str(n).ok())
        .unwrap_or_else(|| panic!("no result in {notes:?}"));
    assert_eq!(
        out,
        json!({ "fs0": false, "fs1": true, "max": true, "max2": false,
            "ftp": "refused", "file": "refused", "clip": "copied",
            "reg": true, "dup": false, "is": true, "gone": false }),
        "{notes:?}"
    );
    let commands = host.commands();
    assert_eq!(
        commands,
        vec![
            HostCommand::SetFullscreen(true),
            HostCommand::SetMaximized(true),
            HostCommand::Minimize,
            HostCommand::SetMaximized(false),
        ]
    );
    assert_eq!(
        *host.opened.lock().unwrap(),
        vec!["https://example.com/x".to_string()]
    );
    assert!(notes.contains(&"Hi: there".to_string()), "{notes:?}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A registered shortcut fires from the window's key events (while it has
/// focus), a different key or modifier does not, and unloading the plugin
/// drops it.
#[test]
fn shortcuts_fire_from_key_events_in_the_app() {
    let (luna, host, dir) = start(
        r#"
const n = await native("Actions/keys.native.ts", `"use strict";
const { globalShortcut } = require("electron");
exports.register = () => globalShortcut.register("Ctrl+Shift+K", () => globalThis.__fired = (globalThis.__fired ?? 0) + 1);
exports.fired = () => globalThis.__fired ?? 0;
`);
say("registered:" + (await n("register")));
const key = (init) => window.dispatchEvent(new KeyboardEvent("keydown", init));
key({ key: "k", ctrlKey: true, shiftKey: true });
key({ key: "k", ctrlKey: true });
key({ key: "j", ctrlKey: true, shiftKey: true });
key({ key: "K", ctrlKey: true, shiftKey: true });
say("fired:" + (await n("fired")));
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "the count", |h| h.notes().len() >= 2);
    assert_eq!(host.notes(), vec!["registered:true", "fired:2"]);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn queue_actions_translate_with_position_and_start_index() {
    use super::redux::{ActionOutcome, action_outcome};
    let snap = PlaybackSnapshot {
        queue: vec![entry("1", "1:0")].into(),
        track_lists: [(
            "album/3".to_string(),
            std::sync::Arc::new(vec!["1".into(), "2".into(), "3".into()]),
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let c = |k: &str, p: Value| action_outcome(k, &p, &snap);
    let cmds = |v: Vec<HostCommand>| ActionOutcome::Commands(v);
    let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        c(
            "playQueue/ADD_NOW",
            json!({ "mediaItemIds": [5, 6, 7], "fromIndex": 2 })
        ),
        cmds(vec![HostCommand::PlayNowFrom {
            ids: ids(&["5", "6", "7"]),
            index: 2
        }])
    );
    assert_eq!(
        c(
            "playQueue/ADD_NOW",
            json!({ "mediaItemIds": [5], "fromIndex": 9, "shuffle": true })
        ),
        cmds(vec![
            HostCommand::PlayNow(ids(&["5"])),
            HostCommand::SetShuffle(true)
        ])
    );
    assert_eq!(
        c(
            "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE",
            json!({ "items": [{ "type": "track", "id": 4 }, 5], "position": "next" })
        ),
        cmds(vec![HostCommand::PlayNext(ids(&["4", "5"]))])
    );
    assert_eq!(
        c(
            "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE",
            json!({ "items": [4, 5], "position": "now", "fromIndex": 1, "forceShuffle": true })
        ),
        cmds(vec![
            HostCommand::PlayNowFrom {
                ids: ids(&["4", "5"]),
                index: 1
            },
            HostCommand::SetShuffle(true)
        ])
    );
    assert_eq!(
        c(
            "playQueue/FETCH_FIRST_PAGE_AND_ADD_TO_QUEUE",
            json!({ "trackListName": "album/3", "position": "now", "fromIndex": 1 })
        ),
        cmds(vec![HostCommand::PlayNowFrom {
            ids: ids(&["1", "2", "3"]),
            index: 1
        }])
    );
    // The rest of a list skips what the first page already queued.
    assert_eq!(
        c(
            "playQueue/FETCH_REST_OF_THE_TRACKS_AND_ADD_TO_QUEUE",
            json!({ "trackListName": "album/3" })
        ),
        cmds(vec![HostCommand::AddToQueue(ids(&["2", "3"]))])
    );
    assert_eq!(
        c(
            "playQueue/ADD_TRACK_LIST_TO_PLAY_QUEUE",
            json!({ "trackListName": "nope" })
        ),
        ActionOutcome::Unknown
    );
    assert_eq!(
        c("playQueue/REMOVE_ELEMENT", json!({ "uid": "1:0" })),
        cmds(vec![HostCommand::RemoveUid("1:0".into())])
    );
    assert_eq!(
        c("search/SEARCH_COMMIT", json!({ "searchPhrase": " abc " })),
        cmds(vec![HostCommand::Search("abc".into())])
    );
    assert!(matches!(
        c("search/SET_SEARCH_PHRASE", json!({ "searchPhrase": "x" })),
        ActionOutcome::Bookkeeping(_)
    ));
    assert!(matches!(
        c("content/LOAD_ITEM_LYRICS_SUCCESS", json!({})),
        ActionOutcome::Bookkeeping(_)
    ));
    assert_eq!(
        c("view/EXIT_FULLSCREEN", Value::Null),
        cmds(vec![HostCommand::SetFullscreen(false)])
    );
    // A reset that swaps a later track keeps the playing one going.
    let queue = PlaybackSnapshot {
        queue: vec![entry("1", "1:0"), entry("2", "2:0"), entry("3", "3:0")].into(),
        current_index: Some(0),
        ..Default::default()
    };
    let reset = |ids: &[&str], at: usize| {
        let elements: Vec<Value> = ids.iter().map(|i| json!({ "mediaItemId": i })).collect();
        action_outcome(
            "playQueue/RESET",
            &json!({ "elements": elements, "currentIndex": at }),
            &queue,
        )
    };
    assert_eq!(
        reset(&["1", "9", "3"], 0),
        cmds(vec![
            HostCommand::RemoveUid("2:0".into()),
            HostCommand::PlayNext(ids(&["9"]))
        ])
    );
    assert_eq!(reset(&["1", "2", "3"], 0), ActionOutcome::Ignored);
}

/// Tidal Tags reads the stream's format through `MediaItem.withFormat` and
/// `updateFormat`: the playing track's from the engine, a listed track's
/// from what its quality tier fixes. A format names no stream, manifest or
/// URL.
#[test]
fn media_item_formats_come_from_the_engine_and_the_quality_tier() {
    let mut snap = PlaybackSnapshot {
        queue: vec![entry("101", "u1")].into(),
        current_index: Some(0),
        current_item: Some(item(101, "Playing")),
        audio_quality: Some("HI_RES_LOSSLESS".into()),
        bit_depth: Some(24),
        sample_rate: Some(96000),
        codec: Some("FLAC".into()),
        ..PlaybackSnapshot::default()
    };
    Arc::make_mut(&mut snap.known_items).insert(
        "202".into(),
        json!({ "id": 202, "title": "Listed", "duration": 100, "audioQuality": "LOSSLESS" }),
    );
    let (luna, host, dir) = start(
        r#"
const playing = await lib.MediaItem.fromId(101);
playing.withFormat(unloads, "HI_RES_LOSSLESS", (f) => say(`playing:${f.sampleRate}/${f.bitDepth}/${f.codec}`));
await playing.updateFormat("HI_RES_LOSSLESS");
const listed = await lib.MediaItem.fromId(202);
const f = await listed.updateFormat("LOSSLESS");
say(`listed:${f.sampleRate}/${f.bitDepth}/${f.codec}/${Object.keys(f).sort().join(",")}`);
"#,
        snap,
    );
    host.wait(&luna, "formats", |h| {
        h.notes().iter().any(|n| n.starts_with("listed:"))
    });
    let notes = host.notes();
    assert!(
        notes.iter().any(|n| n == "playing:96000/24/flac"),
        "{notes:?}"
    );
    assert!(
        notes
            .iter()
            .any(|n| n == "listed:44100/16/flac/audioQuality,bitDepth,codec,duration,sampleRate"),
        "{notes:?}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin showing the playing song's format the way Tidal Tags does: at
/// each song change it colours `#progressBar` with the tier the
/// playbackContext names and asks `withFormat` and `updateFormat` at that
/// tier, while the stream is still loading. The stream's figures reach it
/// once the engine has them, also when the stream turns out another tier
/// than the context named while it loaded; and the progress bar's colour
/// is the native fill's. The plugin got the tier's guess (16-bit 44.1 kHz)
/// for a 24-bit song instead.
#[test]
fn the_playing_songs_format_reaches_withformat_at_every_song_change() {
    use super::dom::DomOverlay;
    use super::dom_anchors::{self, keys};
    let mut snap = PlaybackSnapshot {
        queue: vec![entry("101", "u1")].into(),
        current_index: Some(0),
        current_item: Some(item(101, "Before")),
        audio_quality: Some("LOSSLESS".into()),
        bit_depth: Some(16),
        sample_rate: Some(44100),
        codec: Some("FLAC".into()),
        bitrate: Some(569_000),
        ..PlaybackSnapshot::default()
    };
    for id in [202, 303] {
        Arc::make_mut(&mut snap.known_items).insert(
            id.to_string(),
            json!({ "id": id, "title": "Song", "duration": 200, "audioQuality": "LOSSLESS" }),
        );
    }
    let (luna, host, dir) = start(
        r##"
let off;
const show = async (item) => {
	const ctx = lib.PlayState.playbackContext;
	if (item.id != ctx.actualProductId) return;
	const q = ctx.actualAudioQuality;
	document.getElementById("progressBar").style.color = lib.Quality.fromAudioQuality(q)?.color ?? "#cfcfcf";
	off?.();
	off = item.withFormat(unloads, q, (f) => say(`${item.id}:${f.bitDepth}/${f.sampleRate}/${f.bitrate}`));
	await item.updateFormat(q);
};
lib.MediaItem.onMediaTransition(unloads, show);
say("ready");
"##,
        snap,
    );
    luna.sync_dom(dom_anchors::sample_tree());
    host.wait(&luna, "the plugin", |h| {
        h.notes().iter().any(|n| n == "ready")
    });
    // Each song as the app names it while its stream loads (the tier it
    // is expected at, no figures), then the figures the engine reports.
    let play = |id: &str, expected: &str, quality: &str, bits: u32, rate: u32, bitrate: u32| {
        {
            let mut snap = host.snap.lock().unwrap();
            snap.queue = vec![entry(id, "u2")].into();
            snap.current_item = Some(item(id.parse().unwrap(), "Song"));
            snap.audio_quality = Some(expected.into());
            snap.bit_depth = None;
            snap.sample_rate = None;
            snap.bitrate = None;
        }
        luna.event(LunaEvent::TrackChanged { id: id.into() });
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(300));
        {
            let mut snap = host.snap.lock().unwrap();
            snap.audio_quality = Some(quality.into());
            snap.bit_depth = Some(bits);
            snap.sample_rate = Some(rate);
            snap.bitrate = Some(bitrate);
        }
        luna.event(LunaEvent::Position(1.0));
        let want = format!("{id}:{bits}/{rate}/{bitrate}");
        host.wait(&luna, &want, |h| h.notes().contains(&want));
    };
    // A HiRes song, expected HiRes: the fill turns HiRes gold.
    play(
        "202",
        "HI_RES_LOSSLESS",
        "HI_RES_LOSSLESS",
        24,
        96_000,
        1_960_000,
    );
    let gold = |o: &DomOverlay| {
        o.hosts
            .get(keys::PROGRESS_BAR)
            .and_then(|h| h.style.color.as_deref())
            .is_some_and(|c| c.eq_ignore_ascii_case("#ffd432") || c == "rgb(255, 212, 50)")
    };
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        luna.sync(Duration::from_secs(5));
        if gold(&luna.dom_overlay()) {
            break;
        }
        assert!(
            Instant::now() < end,
            "the progress bar's colour is the tier's"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // A song the context named lossless while it loaded that streams at
    // 24 bits: the plugin hears the stream's figures, not the tier's.
    play("303", "LOSSLESS", "HI_RES_LOSSLESS", 24, 44_100, 1_400_000);
    let notes = host.notes();
    assert!(
        !notes.iter().any(|n| n.starts_with("303:16/")),
        "the tier's guess was never shown: {notes:?}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// AltPlay: a plugin mutes TIDAL's player element and plays the song from
/// the listener's own server in an `<audio>` of its own, through a
/// node:http proxy it runs on 127.0.0.1. Tidalfast's engine plays the
/// address the proxy stands for (asked of the engine, not piped through
/// the plugin), never prints the key in it, and the `<audio>` fails with
/// "error" when the engine could not play it, after which the plugin's
/// fallback (unmute, drop the src) sends the song back to TIDAL's stream.
/// An `<audio>` while the player is not muted (a sound effect) changes
/// nothing.
#[test]
fn a_plugin_audio_for_the_muted_player_replaces_the_songs_source() {
    let snap = PlaybackSnapshot {
        state: PlaybackState::Playing,
        desired_state: PlaybackState::Playing,
        queue: vec![entry("42", "u1")].into(),
        current_index: Some(0),
        current_item: Some(item(42, "Song")),
        duration: Some(200.0),
        ..PlaybackSnapshot::default()
    };
    let (luna, host, dir) = start(
        r#"
const n = await native("Actions/proxy.native.ts", `"use strict";
const http = require("node:http");
const targets = new Map();
let port = 0;
const server = http.createServer((req, res) => void handle(req, res));
async function handle(req, res) {
	try {
		const target = targets.get((req.url || "").replace(/^\\/s\\//, ""));
		if (!target) {
			res.writeHead(404);
			res.end();
			return;
		}
		const headers = {};
		if (req.headers.range) headers.Range = String(req.headers.range);
		const controller = new AbortController();
		res.on("close", () => controller.abort());
		const upstream = await fetch(target, { headers, signal: controller.signal });
		res.writeHead(upstream.status);
		res.end();
	} catch {
		if (!res.headersSent) res.writeHead(502);
		res.end();
	}
}
const ready = new Promise((r) => server.listen(0, "127.0.0.1", () => { port = server.address().port; r(); }));
exports.proxied = async (url) => {
	await ready;
	targets.set("abc", url);
	return "http://localhost:" + port + "/s/abc";
};
`);
const effect = new Audio("https://example.com/helicopter.mp3");
await effect.play();
await new Promise((r) => setTimeout(r, 30));
say("effect");
const player = document.querySelector("video, audio");
const own = new Audio();
own.addEventListener("error", () => {
	say("error:" + own.error?.code);
	player.muted = false;
	own.pause();
	own.removeAttribute("src");
	own.load();
});
const url = await n("proxied", "http://192.168.1.10:8096/Audio/abc/stream?static=true&api_key=SECRETKEY");
player.muted = true;
own.src = url;
own.currentTime = player.currentTime;
await own.play();
await new Promise((r) => setTimeout(r, 30));
say(JSON.stringify({ muted: player.muted, paused: own.paused, same: own.paused === player.paused, drift: Math.abs(own.currentTime - player.currentTime) < 0.25, ready: own.readyState }));
"#,
        snap,
    );
    host.wait(&luna, "the swap", |h| h.notes().len() >= 2);
    let notes = host.notes();
    let state: Value = serde_json::from_str(&notes[1]).unwrap_or_else(|_| panic!("{notes:?}"));
    assert_eq!(
        state,
        json!({ "muted": true, "paused": false, "same": true, "drift": true, "ready": 4 }),
        "{notes:?}"
    );
    let replaced = |h: &ActionHost| {
        h.commands()
            .into_iter()
            .filter(|c| matches!(c, HostCommand::ReplaceAudio { .. }))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        replaced(&host),
        vec![HostCommand::ReplaceAudio {
            track: "42".into(),
            url: Some(PrivateUrl(
                "http://192.168.1.10:8096/Audio/abc/stream?static=true&api_key=SECRETKEY".into()
            )),
            own: false,
        }],
        "the sound effect asked for nothing; the proxy's own address is followed"
    );
    assert!(!format!("{:?}", host.commands()).contains("SECRETKEY"));

    // The engine could not play it: the element fails, the plugin falls
    // back, and the song goes back to TIDAL's stream.
    host.snap.lock().unwrap().replaced_audio = Some(false);
    luna.event(LunaEvent::Position(1.0));
    host.wait(&luna, "the fallback", |h| replaced(h).len() >= 2);
    assert!(
        host.notes().iter().any(|n| n == "error:2"),
        "{:?}",
        host.notes()
    );
    assert_eq!(
        replaced(&host)[1],
        HostCommand::ReplaceAudio {
            track: "42".into(),
            url: None,
            own: false
        }
    );
    let s = luna.snapshot();
    let logs = format!("{:?} {:?}", s.runtime_log, s.plugins);
    assert!(!logs.contains("SECRETKEY"), "{logs}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// AltPlay's library: a plugin plays a song of the listener's own server
/// (not on TIDAL) in an `<audio>` of its own while TIDAL's player is paused.
/// The engine plays it as the plugin's own song, the element's `ended`
/// fires when the engine says it played to its end, a seek on the element
/// is the player's, and the length is the plugin's to know.
#[test]
fn a_plugin_audio_for_a_paused_player_is_the_plugins_own_song() {
    let snap = PlaybackSnapshot {
        state: PlaybackState::Paused,
        desired_state: PlaybackState::Paused,
        queue: vec![entry("42", "u1")].into(),
        current_index: Some(0),
        current_item: Some(item(42, "Song")),
        duration: Some(200.0),
        ..PlaybackSnapshot::default()
    };
    let (luna, host, dir) = start(
        r#"
const own = new Audio();
own.addEventListener("ended", () => say("ended"));
document.getElementById("video-one").addEventListener("ended", () => say("player-ended:" + document.getElementById("video-one").ended));
own.src = "http://192.168.1.10:8096/Audio/b1/stream?static=true&api_key=K";
await own.play();
await new Promise((r) => setTimeout(r, 700));
say(JSON.stringify({ length: Number.isNaN(own.duration) }));
globalThis.__own = own;
"#,
        snap,
    );
    host.wait(&luna, "the own song", |h| !h.notes().is_empty());
    assert_eq!(host.notes()[0], r#"{"length":true}"#, "{:?}", host.notes());
    let replaced: Vec<_> = host
        .commands()
        .into_iter()
        .filter(|c| matches!(c, HostCommand::ReplaceAudio { .. }))
        .collect();
    assert_eq!(
        replaced,
        vec![HostCommand::ReplaceAudio {
            track: "42".into(),
            url: Some(PrivateUrl(
                "http://192.168.1.10:8096/Audio/b1/stream?static=true&api_key=K".into()
            )),
            own: true,
        }]
    );
    // The engine played it to its end.
    host.snap.lock().unwrap().replace_ended = 1;
    host.snap.lock().unwrap().replaced_audio = Some(true);
    luna.event(LunaEvent::Position(1.0));
    host.wait(&luna, "the end", |h| h.notes().iter().any(|n| n == "ended"));
    host.wait(&luna, "the player's end", |h| {
        h.notes().iter().any(|n| n == "player-ended:true")
    });
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Total Play Time, lyrics and miniplayer plugins count from TIDAL's
/// player signals (`client.playback.playersignal`, `media.currenttime` in
/// seconds), sent about once a second while a song plays. A listener
/// hears where the song is as soon as it listens (paused at 0:41 too),
/// then each new second.
#[test]
fn player_signals_tell_listeners_the_current_time() {
    let snap = PlaybackSnapshot {
        state: PlaybackState::Paused,
        desired_state: PlaybackState::Paused,
        queue: vec![entry("42", "u1"), entry("43", "u2")].into(),
        current_index: Some(0),
        current_item: Some(item(42, "Song")),
        duration: Some(200.0),
        position: 41.0,
        ..PlaybackSnapshot::default()
    };
    let (luna, host, dir) = start(
        r#"
await new Promise((r) => setTimeout(r, 30));
lib.ipcRenderer.on(unloads, "client.playback.playersignal", (e) => say(e.signal + ":" + Math.floor(Number(e.time))));
"#,
        snap,
    );
    host.wait(&luna, "the first signal", |h| {
        h.notes().iter().any(|n| n == "media.currenttime:41")
    });
    {
        let mut s = host.snap.lock().unwrap();
        s.state = PlaybackState::Playing;
        s.desired_state = PlaybackState::Playing;
        s.position = 42.0;
    }
    luna.event(LunaEvent::PlaybackState(PlaybackState::Playing));
    luna.event(LunaEvent::Position(42.0));
    host.wait(&luna, "the next second", |h| {
        h.notes().iter().any(|n| n == "media.currenttime:42")
    });
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A sign-in plugin waits for `tidaLuna://login-callback?code=...` on
/// `__Luna.openUrl` (its handler, as the plugin ships it) after its sign-in:
/// a `tidaluna://` link the desktop hands the app reaches it with the code
/// intact, and a link for another plugin leaves it waiting.
#[test]
fn a_tidaluna_link_reaches_the_plugin_waiting_for_its_sign_in_redirect() {
    let (luna, host, dir) = start(
        r#"
__ipcRenderer.on("__Luna.openUrl", (t) => {
	if (t.toLowerCase().startsWith("tidaluna://login-callback")) {
		const h = new URL(t);
		say("callback:" + h.searchParams.get("code") + ":" + h.searchParams.get("state"));
	}
});
"#,
        PlaybackSnapshot::default(),
    );
    luna.event(LunaEvent::OpenUrl("tidaLuna://other-plugin?code=no".into()));
    luna.event(LunaEvent::OpenUrl(
        "tidaLuna://login-callback?code=test&state=s1".into(),
    ));
    host.wait(&luna, "the sign-in redirect", |h| {
        h.notes().iter().any(|n| n == "callback:test:s1")
    });
    assert_eq!(
        host.notes()
            .iter()
            .filter(|n| n.starts_with("callback:"))
            .count(),
        1
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// TIDAL keeps the account id as a number: multipleplaylists keeps the
/// playlists whose API `creator.id` is `session.userId` (`===`), and found
/// none while the id was a string.
#[test]
fn the_account_id_is_a_number_as_in_tidal() {
    let snap = PlaybackSnapshot {
        user_id: Some("204567891".into()),
        ..PlaybackSnapshot::default()
    };
    let (luna, host, dir) = start(
        r#"
const s = lib.redux.store.getState();
const creator = { id: 204567891 };
say([typeof s.session.userId, creator.id === s.session.userId, s.user.meta.id === creator.id].join(","));
"#,
        snap,
    );
    host.wait(&luna, "the answer", |h| !h.notes().is_empty());
    assert_eq!(host.notes()[0], "number,true,true");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Plugins keep what they worked out in a `WeakMap` keyed by the stored track
/// (redux keeps one object until it changes). Tidalfast builds the state
/// anew on each read; an unchanged track or queue must come back as the very
/// same object, a changed one as a new object.
#[test]
fn the_state_keeps_the_objects_that_did_not_change() {
    let snap = PlaybackSnapshot {
        queue: vec![entry("1", "1:0"), entry("2", "2:0")].into(),
        current_index: Some(0),
        known_items: [
            ("1".to_string(), item(1, "Song")),
            ("2".to_string(), item(2, "Other")),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>()
        .into(),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
lib.redux.intercept("playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE", unloads, async () => {
	const read = () => {
		const s = lib.redux.store.getState();
		return { track: s.content.mediaItems["1"], item: s.content.mediaItems["1"].item, other: s.content.mediaItems["2"], queue: s.playQueue.elements, first: s.playQueue.elements[0] };
	};
	const a = read();
	await new Promise((r) => setTimeout(r, 120));
	const b = read();
	say({ same: a.track === b.track && a.item === b.item && a.other === b.other && a.queue === b.queue && a.first === b.first });
});
lib.redux.intercept("playQueue/MOVE_TO", unloads, async () => {
	const s = () => lib.redux.store.getState();
	const before = { track: s().content.mediaItems["1"], other: s().content.mediaItems["2"], first: s().playQueue.elements[0], queue: s().playQueue.elements };
	await new Promise((r) => setTimeout(r, 400));
	const after = { track: s().content.mediaItems["1"], other: s().content.mediaItems["2"], first: s().playQueue.elements[0], queue: s().playQueue.elements };
	say({ kept: before.other === after.other && before.first === after.first, changedTrack: before.track !== after.track, changedQueue: before.queue !== after.queue, title: after.track.item.title });
});
"#,
        snap,
    );
    assert!(answer(
        &luna,
        "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE",
        json!({ "items": [5], "position": "last" })
    ));
    host.wait(&luna, "the first reading", |h| !h.notes().is_empty());
    let note: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(note, json!({ "same": true }));

    assert!(answer(&luna, "playQueue/MOVE_TO", json!(1)));
    // While the plugin waits, song 1 is renamed and a third one queued.
    {
        let mut snap = host.snap.lock().unwrap();
        Arc::make_mut(&mut snap.known_items).insert("1".into(), item(1, "Song (renamed)"));
        Arc::make_mut(&mut snap.queue).push(entry("3", "3:0"));
    }
    host.wait(&luna, "the second reading", |h| h.notes().len() > 1);
    let note: Value = serde_json::from_str(&host.notes()[1]).unwrap();
    assert_eq!(
        note,
        json!({ "kept": true, "changedTrack": true, "changedQueue": true, "title": "Song (renamed)" })
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// TIDAL opens the artist and mix menus with `contextMenu/OPEN`: plugins
/// that add an entry for them (`ContextMenu.onOpen`) are heard.
#[test]
fn artist_and_mix_menus_reach_plugins() {
    let (luna, _host, dir) = start(
        r#"
const button = lib.ContextMenu.addButton(unloads);
lib.ContextMenu.onOpen(unloads, async ({ event, contextMenu }) => {
	if (event.type !== "ARTIST" && event.type !== "MIX") return;
	button.text = `Entry for ${event.type} ${event.id}`;
	await button.show(contextMenu);
});
"#,
        PlaybackSnapshot::default(),
    );
    luna.open_context_menu(ContextTarget::Artist("77".into()));
    let s = wait_until(&luna, 10, |s| !s.context_menu.is_empty());
    assert_eq!(s.context_menu[0].text, "Entry for ARTIST 77");
    luna.open_context_menu(ContextTarget::Mix("0123abc".into()));
    let s = wait_until(&luna, 10, |s| {
        s.context_menu
            .first()
            .is_some_and(|e| e.text.contains("MIX"))
    });
    assert_eq!(s.context_menu[0].text, "Entry for MIX 0123abc");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin's file dialog: the host's pick, and only that path (and, for a
/// folder, what is in it) opens to the plugin's `fs`; with no dialog or a
/// cancel the plugin hears "cancelled".
#[test]
fn file_dialogs_answer_with_the_users_pick_and_open_only_that_path() {
    let dir = std::env::temp_dir().join(format!("luna-dialog-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pick = dir.join("cover.jpg");
    let other = dir.join("other.txt");
    let snap = PlaybackSnapshot::default();
    let (luna, host, plugin_dir) = start_with_dialog(
        &format!(
            r#"
const dialogs = await native("dialog.native.js", `
const lib = luna.modules["@luna/lib.native"];
const fs = require("fs/promises");
module.exports = {{
	async save(o) {{
		const r = await lib.showSaveDialog(o);
		if (r.canceled) return r;
		await fs.writeFile(r.filePath, "bytes");
		return r;
	}},
	async elsewhere(p) {{
		try {{
			await fs.writeFile(p, "no");
			return "written";
		}} catch (e) {{
			return String(e.message).slice(0, 5);
		}}
	}},
	open: (o) => lib.showOpenDialog(o),
}};`);
const picked = await dialogs("save", {{ title: "Save", defaultPath: "cover.jpg", filters: [{{ name: "JPEG", extensions: ["jpg"] }}] }});
const elsewhere = await dialogs("elsewhere", {other:?});
const again = await dialogs("open", {{ properties: ["openFile"] }});
say({{ canceled: picked.canceled, filePath: picked.filePath, elsewhere, second: again.canceled }});
"#,
            other = other.to_string_lossy()
        ),
        snap,
        vec![pick.clone()],
    );
    host.wait(&luna, "the answer", |h| !h.notes().is_empty());
    let note: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(note["canceled"], json!(false), "{note}");
    assert_eq!(note["filePath"], json!(pick.to_string_lossy()));
    assert_eq!(note["elsewhere"], json!("EACCE"), "{note}");
    assert_eq!(note["second"], json!(true), "no more answers: cancelled");
    assert_eq!(std::fs::read_to_string(&pick).unwrap(), "bytes");
    assert!(!other.exists());
    luna.shutdown();
    let _ = std::fs::remove_dir_all(plugin_dir);
    let _ = std::fs::remove_dir_all(dir);
}

/// `downloadObject` (Luna saves a text through the browser) opens a save
/// dialog with the file name and writes the text to the file the user
/// picks; a cancelled dialog writes nothing.
#[test]
fn download_object_saves_the_text_to_the_picked_file() {
    let dir = std::env::temp_dir().join(format!("luna-download-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pick = dir.join("settings.json");
    let (luna, host, plugin_dir) = start_with_dialog(
        r#"
lib.downloadObject(JSON.stringify({ a: 1 }), "tidaluna-settings.json", "application/json");
await new Promise((r) => setTimeout(r, 600));
// The second asks, is cancelled (no more answers) and writes nothing.
lib.downloadObject("never", "other.txt", "text/plain");
await new Promise((r) => setTimeout(r, 600));
say("done");
"#,
        PlaybackSnapshot::default(),
        vec![pick.clone()],
    );
    host.wait(&luna, "the end", |h| !h.notes().is_empty());
    assert_eq!(std::fs::read_to_string(&pick).unwrap(), "{\"a\":1}");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(plugin_dir);
    let _ = std::fs::remove_dir_all(dir);
}

/// The shim's `fetch` asks before a plugin changes the account; a Deny is
/// not asked again at once, and the runtime refuses a write nobody allowed
/// even when the shim did not ask.
#[test]
fn a_denied_account_write_is_refused_and_not_asked_again() {
    let (luna, host, dir) = start(
        r#"
const headers = { Authorization: "Bearer tidalfast-account" };
const call = async (n) => {
	try {
		return (await fetch(`https://desktop.tidal.com/v1/playlists/abc/items/${n}?countryCode=NZ`, { method: "DELETE", headers })).status;
	} catch (e) {
		return String(e.message);
	}
};
lib.redux.intercept("playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE", unloads, async () => {
	const first = await call(0);
	const second = await call(1);
	say({ first, second });
});
lib.redux.intercept("playQueue/MOVE_TO", unloads, async () => {
	// The shim does not ask about this address; the host's word is enough
	// for the runtime to want a yes.
	try {
		say({ unasked: (await fetch("https://example.com/ask-me")).status });
	} catch (e) {
		say({ unasked: String(e.message) });
	}
});
"#,
        PlaybackSnapshot::default(),
    );
    assert!(answer(&luna, "playQueue/MOVE_TO", json!(1)));
    host.wait(&luna, "the unasked refusal", |h| !h.notes().is_empty());
    let note: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert!(
        note["unasked"].as_str().unwrap().contains("did not allow"),
        "{note}"
    );
    assert!(luna.snapshot().message_boxes.is_empty());

    assert!(answer(
        &luna,
        "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE",
        json!({ "items": [5], "position": "last" })
    ));
    let b = wait_until(&luna, 10, |s| !s.message_boxes.is_empty()).message_boxes[0].clone();
    assert_eq!(b.title, "Change your TIDAL account?");
    assert!(b.message.contains("Actions") && b.message.contains("remove songs"));
    assert_eq!(
        b.buttons,
        vec!["Deny", "Allow for a minute", "Always allow"]
    );
    luna.answer_message_box(b.id, Some(0));
    host.wait(&luna, "the refusals", |h| h.notes().len() > 1);
    let note: Value = serde_json::from_str(&host.notes()[1]).unwrap();
    assert!(
        note["first"].as_str().unwrap().contains("did not allow"),
        "{note}"
    );
    assert!(
        note["second"].as_str().unwrap().contains("did not allow"),
        "{note}"
    );
    assert!(
        luna.snapshot().message_boxes.is_empty(),
        "no second question"
    );
    assert!(!host.notes().iter().any(|n| n.starts_with("wrote")));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A change to the account's playlist folders (TIDAL v2,
/// `my-collection/playlists/folders/create-folder`: star-ratings making its
/// Rated folder) asks the user as a v1 write does. The shim did not count
/// it as a write, so it was refused without the question.
#[test]
fn a_playlist_folder_write_asks_first() {
    let (luna, host, dir) = start(
        r#"
const headers = { Authorization: "Bearer tidalfast-account" };
lib.redux.intercept("playQueue/MOVE_TO", unloads, async () => {
	const url = "https://api.tidal.com/v2/my-collection/playlists/folders/create-folder?folderId=root&name=Rated";
	try {
		say({ status: (await fetch(url, { method: "PUT", headers })).status });
	} catch (e) {
		say({ status: String(e.message) });
	}
});
"#,
        PlaybackSnapshot::default(),
    );
    assert!(answer(&luna, "playQueue/MOVE_TO", json!(1)));
    let b = wait_until(&luna, 10, |s| !s.message_boxes.is_empty()).message_boxes[0].clone();
    assert_eq!(b.title, "Change your TIDAL account?");
    luna.answer_message_box(b.id, Some(1));
    host.wait(&luna, "the write", |h| {
        h.notes().iter().any(|n| n.contains("\"status\""))
    });
    let notes = host.notes();
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("wrote Actions PUT https://api.tidal.com/v2/my-collection/")),
        "{notes:?}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Always allow: both writes go through after one question, the permission
/// is listed with a way to take it back, and taking it back asks again.
#[test]
fn an_allowed_account_write_goes_through_and_can_be_revoked() {
    let (luna, host, dir) = start(
        r#"
const headers = { Authorization: "Bearer tidalfast-account" };
const write = async (n) => (await fetch(`https://desktop.tidal.com/v1/playlists/abc/items/${n}`, { method: "DELETE", headers })).status;
lib.redux.intercept("playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE", unloads, async () => {
	say({ status: [await write(0), await write(1)] });
});
lib.redux.intercept("playQueue/MOVE_TO", unloads, async () => {
	say({ again: await write(2).catch((e) => String(e.message)) });
});
"#,
        PlaybackSnapshot::default(),
    );
    assert!(answer(
        &luna,
        "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE",
        json!({ "items": [5], "position": "last" })
    ));
    let b = wait_until(&luna, 10, |s| !s.message_boxes.is_empty()).message_boxes[0].clone();
    luna.answer_message_box(b.id, Some(2));
    host.wait(&luna, "both writes", |h| {
        h.notes().iter().any(|n| n.contains("\"status\""))
    });
    let notes = host.notes();
    let status = notes.iter().find(|n| n.contains("\"status\"")).unwrap();
    let note: Value = serde_json::from_str(status).unwrap();
    assert_eq!(note["status"], json!([200, 200]), "{notes:?}");
    assert_eq!(
        notes
            .iter()
            .filter(|n| n.starts_with("wrote Actions DELETE"))
            .count(),
        2
    );
    let kept = wait_until(&luna, 10, |s| {
        plugin(s, "Actions").is_some_and(|p| p.account_writes)
    });
    assert!(
        plugin(&kept, "Actions")
            .unwrap()
            .permissions
            .contains(&Permission::AccountWrites)
    );

    luna.revoke_account_writes("Actions");
    wait_until(&luna, 10, |s| {
        plugin(s, "Actions").is_some_and(|p| !p.account_writes)
    });
    assert!(answer(&luna, "playQueue/MOVE_TO", json!(1)));
    // Asked again: nothing is written until the user answers.
    let b = wait_until(&luna, 10, |s| !s.message_boxes.is_empty()).message_boxes[0].clone();
    assert_eq!(b.title, "Change your TIDAL account?");
    assert_eq!(
        host.notes()
            .iter()
            .filter(|n| n.starts_with("wrote Actions DELETE"))
            .count(),
        2
    );
    luna.answer_message_box(b.id, Some(1));
    host.wait(&luna, "the third write", |h| {
        h.notes().iter().any(|n| n.contains("\"again\":200"))
    });
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// radiant-lyrics looks the playing song up in `entities.tracks` (TIDAL's
/// store) before it registers its own lyrics: with no entry it logged "could
/// not unlock native lyrics state" for every song, with or without lyrics.
/// The playing song is there, its `lyrics` relationship filled once the app
/// announced lyrics for it.
#[test]
fn the_playing_song_is_in_the_stores_track_entities() {
    let snap = PlaybackSnapshot {
        queue: vec![entry("1", "1:0"), entry("2", "2:0")].into(),
        current_index: Some(0),
        known_items: [("1".to_string(), item(1, "Song"))]
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
            .into(),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const read = () => {
	const t = lib.redux.store.getState().entities.tracks;
	return { ids: t?.ids, lyrics: t?.entities?.["1"]?.relationships?.lyrics?.data, type: t?.entities?.["1"]?.type, words: lib.redux.store.getState().entities.lyrics?.entities?.["1"]?.attributes };
};
lib.redux.intercept("content/LOAD_ITEM_LYRICS", unloads, async () => {
	await new Promise((r) => setTimeout(r, 120));
	say({ step: "loading", ...read() });
});
lib.redux.intercept("content/LOAD_ITEM_LYRICS_SUCCESS", unloads, async () => {
	await new Promise((r) => setTimeout(r, 120));
	say({ step: "loaded", ...read() });
});
"#,
        snap,
    );
    assert!(answer(
        &luna,
        "content/LOAD_ITEM_LYRICS",
        json!({ "trackId": "1" })
    ));
    host.wait(&luna, "the first reading", |h| !h.notes().is_empty());
    let note: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(
        note,
        json!({ "step": "loading", "ids": ["1"], "lyrics": [], "type": "tracks" })
    );
    assert!(answer(
        &luna,
        "content/LOAD_ITEM_LYRICS_SUCCESS",
        json!({ "trackId": "1", "lyrics": "a", "subtitles": "[00:01.00] a" })
    ));
    host.wait(&luna, "the second reading", |h| h.notes().len() > 1);
    let note: Value = serde_json::from_str(&host.notes()[1]).unwrap();
    assert_eq!(note["lyrics"], json!([{ "id": "1", "type": "lyrics" }]));
    // The words are in `entities.lyrics` (TidalLyricsTranslate reads them).
    assert_eq!(
        note["words"],
        json!({ "text": "a", "lrcText": "[00:01.00] a", "direction": "ltr" })
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// quickExclusiveMode's button dispatches `player/SET_DEVICE_MODE` with
/// "exclusive" or "shared": the Bit-perfect setting follows (a command), and
/// the store shows the mode at once. Switching exclusive output on needs
/// the user's yes first (PersistSettings asks for it every second as it is
/// installed): until then the store goes back to shared and nothing
/// changes; Allow switches it on, and later dispatches go through.
/// Switching back to shared never asks.
#[test]
fn a_plugins_device_mode_switches_the_exclusive_output_once_allowed() {
    let snap = PlaybackSnapshot {
        exclusive_mode: Some(false),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const s = () => lib.redux.store.getState().player.activeDeviceMode;
lib.redux.actions["player/SET_DEVICE_MODE"]("exclusive");
const asked = s();
lib.redux.actions["player/SET_DEVICE_MODE"]("exclusive");
say(asked + "," + s());
lib.redux.intercept("search/SEARCH_COMMIT", unloads, () => {
    lib.redux.actions["player/SET_DEVICE_MODE"]("exclusive");
    const first = s();
    lib.redux.actions["player/SET_DEVICE_MODE"]({ mode: "shared" });
    say([first, s()].join(","));
});
"#,
        snap,
    );
    host.wait(&luna, "the answer", |h| !h.notes().is_empty());
    assert_eq!(
        host.notes()[0],
        "shared,shared",
        "nothing switched before the answer"
    );
    assert!(host.commands().is_empty(), "{:?}", host.commands());
    let s = wait_until(&luna, 10, |s| !s.permission_requests.is_empty());
    assert_eq!(
        s.permission_requests.len(),
        1,
        "one question for both dispatches"
    );
    let q = s.permission_requests[0].clone();
    assert_eq!(
        (q.plugin.as_str(), &q.access),
        ("Actions", &Access::ExclusiveOutput)
    );
    luna.answer_permission(q.id, ProgramChoice::Once);
    host.wait(&luna, "the switch", |h| !h.commands().is_empty());
    assert_eq!(host.commands(), vec![HostCommand::SetExclusiveMode(true)]);
    luna.event(LunaEvent::Action {
        kind: "search/SEARCH_COMMIT".into(),
        payload: json!("again"),
    });
    host.wait(&luna, "the second answer", |h| h.notes().len() > 1);
    assert_eq!(host.notes()[1], "exclusive,shared");
    assert_eq!(
        host.commands(),
        vec![
            HostCommand::SetExclusiveMode(true),
            HostCommand::SetExclusiveMode(true),
            HostCommand::SetExclusiveMode(false)
        ]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A Deny keeps the output shared for as long as the plugin runs, without
/// asking again at every one of its retries; shared output never asks.
#[test]
fn a_denied_exclusive_output_stays_shared_without_asking_again() {
    let snap = PlaybackSnapshot {
        exclusive_mode: Some(false),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
lib.redux.actions["player/SET_DEVICE_MODE"]("shared");
lib.redux.actions["player/SET_DEVICE_MODE"]("exclusive");
lib.redux.intercept("search/SEARCH_COMMIT", unloads, () => {
    lib.redux.actions["player/SET_DEVICE_MODE"]("exclusive");
    say(lib.redux.store.getState().player.activeDeviceMode);
});
"#,
        snap,
    );
    let s = wait_until(&luna, 10, |s| !s.permission_requests.is_empty());
    let q = s.permission_requests[0].clone();
    assert_eq!(host.commands(), vec![HostCommand::SetExclusiveMode(false)]);
    luna.answer_permission(q.id, ProgramChoice::Deny);
    wait_until(&luna, 10, |s| s.permission_requests.is_empty());
    luna.event(LunaEvent::Action {
        kind: "search/SEARCH_COMMIT".into(),
        payload: json!("again"),
    });
    host.wait(&luna, "the answer", |h| !h.notes().is_empty());
    assert_eq!(host.notes()[0], "shared");
    assert!(
        luna.snapshot().permission_requests.is_empty(),
        "not asked again"
    );
    assert_eq!(host.commands(), vec![HostCommand::SetExclusiveMode(false)]);
    let logs: Vec<String> = plugin(&luna.snapshot(), "Actions")
        .unwrap()
        .logs
        .iter()
        .map(|l| l.message.clone())
        .collect();
    assert!(
        logs.iter()
            .any(|l| l.contains("Not allowed to switch the output")),
        "{logs:?}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Where there is no exclusive output, the store value goes back to shared
/// and the plugin's log says why.
#[test]
fn a_device_mode_the_platform_lacks_is_put_back_and_explained() {
    let (luna, host, dir) = start(
        r#"
lib.redux.actions["player/SET_DEVICE_MODE"]("exclusive");
say(lib.redux.store.getState().player.activeDeviceMode);
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "the answer", |h| !h.notes().is_empty());
    assert_eq!(host.notes()[0], "shared");
    assert!(host.commands().is_empty());
    let logs = plugin(&luna.snapshot(), "Actions")
        .unwrap()
        .logs
        .iter()
        .map(|l| l.message.clone())
        .collect::<Vec<_>>();
    assert!(
        logs.iter()
            .any(|l| l.contains("no exclusive (bit-perfect) output")),
        "{logs:?}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// The Bit-perfect setting changed in Tidalfast reaches the store, and is
/// not sent back to the host as a request.
#[test]
fn the_exclusive_setting_changed_in_tidalfast_reaches_the_store() {
    let (luna, host, dir) = start(
        r#"
const s = () => lib.redux.store.getState().player.activeDeviceMode;
lib.redux.store.subscribe(() => { if (s() === "exclusive") say("exclusive"); });
"#,
        PlaybackSnapshot::default(),
    );
    luna.event(LunaEvent::Action {
        kind: "player/SET_DEVICE_MODE".into(),
        payload: json!("exclusive"),
    });
    host.wait(&luna, "the answer", |h| !h.notes().is_empty());
    assert!(host.commands().is_empty());
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Avatar's Gravatar fallback, as its store build runs it: the md5 of
/// `user.meta.email` in its native module. Plugins are never given the
/// account's email, so there is nothing to hash and no Gravatar address;
/// with the empty string it had, the plugin stored a stranger's identicon
/// address and the next start put that picture over the account's.
#[test]
fn plugins_get_no_email_for_avatars_gravatar() {
    let snap = PlaybackSnapshot {
        user_id: Some("7".into()),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const md5 = await native("Actions/md5.native.ts", `"use strict";
const { createHash } = require("crypto");
exports.md5 = async (t) => createHash("md5").update(t).digest("hex");
`);
const email = lib.redux.store.getState().user.meta.email;
const url = await md5("md5", email).then((h) => "https://www.gravatar.com/avatar/" + h, (e) => "refused: " + (e?.message ?? e));
say(String(email) + " | " + url);
"#,
        snap,
    );
    host.wait(&luna, "the answer", |h| !h.notes().is_empty());
    let note = host.notes()[0].clone();
    assert!(note.starts_with("undefined | refused"), "{note}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A pause in a song's last half second is a pause: TIDAL's player says
/// `NOT_PLAYING` for both a paused song and one that has played out, and the
/// player element's `ended` and its event are for the song that played out
/// only (the engine counts that, for a plugin's own song).
#[test]
fn pausing_in_a_songs_last_half_second_is_not_the_song_ending() {
    let snap = PlaybackSnapshot {
        state: PlaybackState::Playing,
        desired_state: PlaybackState::Playing,
        queue: vec![entry("42", "u1")].into(),
        current_index: Some(0),
        current_item: Some(item(42, "Song")),
        duration: Some(200.0),
        position: 150.0,
        ..PlaybackSnapshot::default()
    };
    let (luna, host, dir) = start(
        r#"
const el = document.getElementById("video-one");
for (const t of ["pause", "ended"]) el.addEventListener(t, () => say(t + ":" + el.ended));
say("ready");
"#,
        snap,
    );
    host.wait(&luna, "the plugin", |h| {
        h.notes().iter().any(|n| n == "ready")
    });
    {
        let mut snap = host.snap.lock().unwrap();
        snap.position = 199.9;
        snap.state = PlaybackState::Paused;
        snap.desired_state = PlaybackState::Paused;
    }
    luna.event(LunaEvent::PlaybackState(PlaybackState::Paused));
    host.wait(&luna, "the pause", |h| {
        h.notes().iter().any(|n| n.starts_with("pause:"))
    });
    std::thread::sleep(Duration::from_millis(300));
    luna.sync(Duration::from_secs(5));
    let notes = host.notes();
    assert!(!notes.iter().any(|n| n.starts_with("ended")), "{notes:?}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A request the library makes for a plugin (`TidalApi.fetch`, which
/// awaits the account's headers before it fetches) is that plugin's: the
/// host hears its name, not nobody's, though only the library's code is on
/// the stack when the request goes (TidalDJ's radio read was logged as
/// from "?").
#[test]
fn a_request_the_library_makes_for_a_plugin_is_that_plugins() {
    let (luna, host, dir) = start(
        r#"
const url = "https://desktop.tidal.com/v1/tracks/1/who-asks?limit=1";
const r = await lib.TidalApi.fetch(url).then(() => "answered", (e) => "failed");
setTimeout(() => lib.TidalApi.fetch(url + "&again").catch(() => {}).finally(() => say("done " + r)), 0);
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "both requests", |h| {
        h.notes().iter().any(|n| n.starts_with("done"))
    });
    let asked: Vec<String> = host
        .notes()
        .into_iter()
        .filter(|n| n.starts_with("asked"))
        .collect();
    assert_eq!(
        asked,
        [
            "asked Actions GET https://desktop.tidal.com/v1/tracks/1/who-asks?limit=1",
            "asked Actions GET https://desktop.tidal.com/v1/tracks/1/who-asks?limit=1&again",
        ]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// `TidalApi.fetch`'s remembered answers are each plugin's own: another
/// plugin asking the same address asks itself, so it is never handed an
/// answer the first plugin's permission got.
#[test]
fn the_librarys_remembered_fetch_is_not_shared_between_plugins() {
    let files: Files = Arc::default();
    let url = "https://desktop.tidal.com/v1/tracks/3/who-answers-each";
    for name in ["First", "Second"] {
        files.lock().unwrap().insert(
            format!("/{name}.json"),
            json!({ "name": name, "version": "1.0.0", "hash": name })
                .to_string()
                .into_bytes(),
        );
        let body = format!(
            "await lib.TidalApi.fetch({url:?}).catch(() => {{}});\nsay(\"{name} done\");\n"
        );
        files.lock().unwrap().insert(
            format!("/{name}.mjs"),
            format!("{HEADER}{body}").into_bytes(),
        );
    }
    let base = serve(files);
    let dir = temp_dir("actions-two");
    let host = Arc::new(ActionHost::default());
    let luna = Luna::start(config(&dir), host.clone()).unwrap();
    for name in ["First", "Second"] {
        luna.install(&format!("{base}/{name}.mjs"));
        host.wait(&luna, name, |h| {
            h.notes().iter().any(|n| *n == format!("{name} done"))
        });
    }
    let answered: Vec<String> = host
        .notes()
        .into_iter()
        .filter(|n| n.starts_with("answered"))
        .collect();
    assert_eq!(
        answered,
        [format!("answered {url}"), format!("answered {url}")]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// `TidalApi.fetch` is TidaLuna's memoised fetch: the same address asked
/// again gets the first answer, and `.clear(url)` forgets it (TidalEQ
/// clears a playback answer whose stream address no longer works, and
/// calls `TidalApi.fetch.clear` for that). Every memoised library method
/// has the `clear` of TidaLuna's helper.
#[test]
fn the_librarys_memoised_calls_answer_once_until_cleared() {
    let (luna, host, dir) = start(
        r#"
const url = "https://desktop.tidal.com/v1/tracks/2/who-answers";
const a = await lib.TidalApi.fetch(url);
const b = await lib.TidalApi.fetch(url);
lib.TidalApi.fetch.clear(url);
const c = await lib.TidalApi.fetch(url);
lib.TidalApi.fetch.clear();
const d = await lib.TidalApi.fetch(url);
lib.TidalApi.queryArgs.clear();
say(JSON.stringify([a.n, b.n, c.n, d.n, typeof lib.TidalApi.queryArgs()]));
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "the answers", |h| {
        h.notes().iter().any(|n| n.starts_with('['))
    });
    let notes = host.notes();
    assert_eq!(
        notes.last().map(String::as_str),
        Some(r#"[1,1,2,3,"string"]"#),
        "{notes:?}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// `content/TOGGLE_FAVORITE_ITEMS` as TIDAL's saga runs it: every item
/// becomes a favourite when any is not one yet (or when it is forced), else
/// every item stops being one, and an album stays an album.
#[test]
fn a_favourite_toggle_keeps_each_items_kind_and_turns_them_together() {
    let snap = PlaybackSnapshot {
        favorite_tracks: std::sync::Arc::new(vec!["3".into()]),
        favorite_albums: std::sync::Arc::new(vec!["7".into()]),
        ..Default::default()
    };
    let (luna, host, dir) = start(
        r#"
const t = lib.redux.actions["content/TOGGLE_FAVORITE_ITEMS"];
t({ from: "heart", items: [{ itemId: 7, itemType: "album" }] });
t({ from: "contextMenu", items: [{ itemId: 3, itemType: "track" }, { itemId: 4, itemType: "track" }] });
t({ from: "heart", items: [{ itemId: 3, itemType: "track" }], forceFavorite: true });
t({ from: "heart", items: [{ itemId: 9, itemType: "artist" }] });
"#,
        snap,
    );
    host.wait(&luna, "all commands", |h| h.commands().len() >= 4);
    assert_eq!(
        host.commands(),
        vec![
            HostCommand::RemoveFavorites {
                kind: "album".into(),
                ids: vec!["7".into()]
            },
            HostCommand::AddFavorites {
                kind: "track".into(),
                ids: vec!["3".into(), "4".into()]
            },
            HostCommand::AddFavorites {
                kind: "track".into(),
                ids: vec!["3".into()]
            },
            HostCommand::AddFavorites {
                kind: "artist".into(),
                ids: vec!["9".into()]
            },
        ]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin that changed the favourites through TIDAL's API (clear-favorites,
/// TidalPlaylistRescue, a playlist sync) dispatches `content/LOAD_FAVORITE_TRACKS`
/// and `content/LOAD_ALL_FAVORITES` so that they are read again, as TIDAL's
/// saga reads them.
#[test]
fn a_favourites_reload_a_plugin_asks_for_reads_them_again() {
    let (luna, host, dir) = start(
        r#"
lib.redux.actions["content/LOAD_FAVORITE_TRACKS"]({ reset: true });
lib.redux.actions["content/LOAD_ALL_FAVORITES"]();
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "both reloads", |h| h.commands().len() >= 2);
    assert_eq!(
        host.commands(),
        vec![
            HostCommand::ReloadFavorites { all: false },
            HostCommand::ReloadFavorites { all: true },
        ]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin that changed a playlist through TIDAL's API asks TIDAL to read
/// it again, as true-taste and PlaylistRescue (`content/LOAD_PLAYLIST`) and
/// Shazam (`content/LOAD_LIST_ITEMS_PAGE` of `playlists/<uuid>`, reset) do:
/// the host reads it again. A next page (no reset) or another list is
/// TIDAL's own loading. Both were dropped as loading Tidalfast does itself.
#[test]
fn a_playlist_reload_a_plugin_asks_for_reads_it_again() {
    let (luna, host, dir) = start(
        r#"
const a = lib.redux.actions;
a["content/LOAD_PLAYLIST"]({ playlistUUID: "u-1" });
a["content/LOAD_LIST_ITEMS_PAGE"]({ listName: "playlists/u-2", listType: "mediaItems", reset: false });
a["content/LOAD_LIST_ITEMS_PAGE"]({ listName: "favoriteAlbums", listType: "album", reset: true });
a["content/LOAD_LIST_ITEMS_PAGE"]({ listName: "playlists/u-2", listType: "mediaItems", reset: true });
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "both reloads", |h| h.commands().len() >= 2);
    assert_eq!(
        host.commands(),
        vec![
            HostCommand::ReloadPlaylist {
                uuid: "u-1".into(),
                rows: false
            },
            HostCommand::ReloadPlaylist {
                uuid: "u-2".into(),
                rows: true
            },
        ]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin that changed playlists through TIDAL's API tells TIDAL, which
/// shows the change: a playlist importer reads the sidebar's playlists
/// and folders again after creating one (`folders/LOAD_FOLDER_ITEMS`,
/// `content/LOAD_CREATED_PLAYLISTS`), and playlist-tools tells TIDAL's
/// reducer the rows it removed (`content/REMOVE_MEDIA_ITEMS_FROM_PLAYLIST_SUCCESS`).
/// The host reads them again; all three were dropped as TIDAL's own loading.
#[test]
fn playlists_a_plugin_changed_are_read_again() {
    let (luna, host, dir) = start(
        r#"
const a = lib.redux.actions;
a["content/REMOVE_MEDIA_ITEMS_FROM_PLAYLIST_SUCCESS"]({ currentDirection: "ASC", currentOrder: "INDEX", playlistUUID: "u-3", removeIndices: [1] });
a["folders/LOAD_FOLDER_ITEMS"]({ context: "sidebar", reset: true, loadAll: true });
a["content/LOAD_CREATED_PLAYLISTS"]({ reset: true, getAll: true });
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "the reloads", |h| h.commands().len() >= 3);
    assert_eq!(
        host.commands(),
        vec![
            HostCommand::ReloadPlaylist {
                uuid: "u-3".into(),
                rows: false
            },
            HostCommand::ReloadPlaylists,
            HostCommand::ReloadPlaylists,
        ]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// `router.currentParams` holds the open page's route parameters, as TIDAL's
/// router reducer takes them from `router/NAVIGATED` (Deleter reads a
/// playlist page's `playlistId` there); it stayed `{}`.
#[test]
fn the_router_state_names_the_open_pages_parameters() {
    let (luna, host, dir) = start(
        r#"
lib.redux.intercept("router/NAVIGATED", unloads, () => {
	setTimeout(() => say("params=" + JSON.stringify(lib.redux.store.getState().router.currentParams)), 0);
});
"#,
        PlaybackSnapshot::default(),
    );
    luna.event(LunaEvent::Action {
        kind: "router/NAVIGATED".into(),
        payload: json!({ "pathname": "/playlist/u-1", "path": "/playlist/u-1", "params": { "playlistId": "u-1" }, "search": "", "hash": "" }),
    });
    host.wait(&luna, "the params", |h| !h.notes().is_empty());
    assert_eq!(
        host.notes(),
        vec![r#"params={"playlistId":"u-1"}"#.to_string()]
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A plugin's unload that closes its server asynchronously (a shared server
/// kept on the native module's `globalThis`, closed with a callback after an
/// await) closes it before the runtime tears the plugin's sockets down, as in
/// TidaLuna, where nothing else closes it: the close failed with "Server is
/// not running" and the next run found the dead server still there. A run
/// turned on while the last one still stops waits for it, as TidaLuna's load
/// awaits the unload.
#[test]
fn a_plugins_async_unload_closes_its_own_server() {
    let (luna, host, dir) = start(
        r#"
const n = await native("Actions/shared.native.ts", `"use strict";
const http = require("node:http");
exports.start = () => new Promise((res, rej) => {
	const g = globalThis;
	if (g.__SHARED_SRV__) return res("reused, listening " + g.__SHARED_SRV__.server.listening);
	const server = http.createServer((q, r) => r.end("ok"));
	server.once("error", rej);
	server.listen(0, "127.0.0.1", () => { g.__SHARED_SRV__ = { server }; res("new"); });
});
exports.stop = async () => {
	await new Promise((r) => setTimeout(r, 20));
	const g = globalThis, e = g.__SHARED_SRV__;
	if (!e) return;
	await new Promise((res, rej) => e.server.close((err) => (err ? rej(err) : res())));
	g.__SHARED_SRV__ = undefined;
};
`);
say("start: " + (await n("start")));
unloads.add(async () => {
	await Promise.resolve();
	await n("stop").catch((e) => console.error("stop: " + e.message));
});
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "the first run", |h| h.notes().len() == 1);
    // Turned on again after it stopped, then at once (that run waits).
    for (run, pause) in [(2, 400), (3, 0)] {
        luna.set_enabled("Actions", false);
        let end = Instant::now() + Duration::from_millis(pause);
        while Instant::now() < end {
            luna.sync(Duration::from_millis(50));
            std::thread::sleep(Duration::from_millis(10));
        }
        luna.set_enabled("Actions", true);
        host.wait(&luna, "the next run", |h| h.notes().len() == run);
    }
    assert_eq!(host.notes(), vec!["start: new".to_string(); 3]);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Dispatching `router/PUSH` or `router/REPLACE` populates
/// `router.currentParams` immediately from the route path so plugins reading
/// `albumId`/`artistId`/`videoId` right after navigation do not see stale params.
#[test]
fn router_push_and_replace_populate_current_params_immediately() {
    let (luna, host, dir) = start(
        r#"
lib.redux.store.dispatch({ type: "router/PUSH", payload: "/album/123456" });
const afterPush = lib.redux.store.getState().router.currentParams;
lib.redux.store.dispatch({ type: "router/REPLACE", payload: "/artist/98765/video/555?ref=test" });
const afterReplace = lib.redux.store.getState().router.currentParams;
say(JSON.stringify({ afterPush, afterReplace }));
"#,
        PlaybackSnapshot::default(),
    );
    host.wait(&luna, "router params", |h| !h.notes().is_empty());
    let got: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(got["afterPush"], json!({ "albumId": "123456" }));
    assert_eq!(
        got["afterReplace"],
        json!({ "artistId": "98765", "videoId": "555" })
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Browser `globalThis.WebSocket` supports RFC 6455 connections: subprotocol
/// negotiation, text and binary ArrayBuffer echo, clean close frames,
/// synchronous SyntaxError on bad URLs, and async error+close(1006) when
/// outbound policy denies the host.
#[test]
fn browser_websocket_roundtrips_text_binary_subprotocol_close_and_policy() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
    use tokio_tungstenite::tungstenite::http::header::HeaderValue;

    let (port_tx, port_rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let port = listener.local_addr().unwrap().port();
            let _ = port_tx.send(port);
            if let Ok((stream, _)) = listener.accept().await {
                #[allow(clippy::result_large_err)]
                let cb = |req: &Request, mut resp: Response| {
                    if let Some(p) = req.headers().get("sec-websocket-protocol")
                        && p.to_str().is_ok_and(|s| s.contains("jam.v1"))
                    {
                        resp.headers_mut()
                            .insert("Sec-WebSocket-Protocol", HeaderValue::from_static("jam.v1"));
                    }
                    Ok(resp)
                };
                if let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(stream, cb).await {
                    while let Some(Ok(msg)) = ws.next().await {
                        match msg {
                            Message::Text(t) => {
                                let _ = ws.send(Message::Text(format!("echo:{t}").into())).await;
                            }
                            Message::Binary(b) => {
                                let mut out = b.to_vec();
                                out.reverse();
                                let _ = ws.send(Message::Binary(out.into())).await;
                            }
                            Message::Close(_) => {
                                let _ = ws.flush().await;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
        });
    });
    let port = port_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let code = format!(
        r#"
const results = {{}};
results.consts = [WebSocket.CONNECTING, WebSocket.OPEN, WebSocket.CLOSING, WebSocket.CLOSED];
try {{
	new WebSocket("ftp://example.com/");
	results.badScheme = "no-throw";
}} catch (e) {{
	results.badScheme = e.name;
}}
try {{
	new WebSocket("ws://127.0.0.1:{port}/#frag");
	results.frag = "no-throw";
}} catch (e) {{
	results.frag = e.name;
}}

const blocked = new WebSocket("ws://blocked.test:8080/ws");
let blockedErr = false;
blocked.addEventListener("error", () => {{ blockedErr = true; }});
blocked.addEventListener("close", (ev) => {{
	results.blocked = {{ err: blockedErr, code: ev.code, clean: ev.wasClean }};
	checkDone();
}});

const ws = new WebSocket("http://127.0.0.1:{port}/room", ["jam.v1", "fallback"]);
ws.binaryType = "arraybuffer";
const seen = [];
ws.onopen = () => {{
	results.proto = ws.protocol;
	results.url = ws.url;
	ws.send("hello");
	ws.send(new Uint8Array([1, 2, 3, 4]));
}};
ws.onmessage = (ev) => {{
	if (typeof ev.data === "string") seen.push(ev.data);
	else seen.push([...new Uint8Array(ev.data)]);
	if (seen.length === 2) ws.close(1000, "done");
}};
ws.onclose = (ev) => {{
	results.seen = seen;
	results.closed = {{ code: ev.code, reason: ev.reason, clean: ev.wasClean, state: ws.readyState }};
	checkDone();
}};
function checkDone() {{
	if (results.blocked && results.closed) say(JSON.stringify(results));
}}
"#
    );
    let (luna, host, dir) = start(&code, PlaybackSnapshot::default());
    host.wait(&luna, "websocket roundtrip", |h| !h.notes().is_empty());
    let got: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(got["consts"], json!([0, 1, 2, 3]));
    assert_eq!(got["badScheme"], json!("SyntaxError"));
    assert_eq!(got["frag"], json!("SyntaxError"));
    assert_eq!(
        got["blocked"],
        json!({ "err": true, "code": 1006, "clean": false })
    );
    assert_eq!(got["proto"], json!("jam.v1"));
    assert_eq!(got["url"], json!(format!("ws://127.0.0.1:{port}/room")));
    assert_eq!(got["seen"], json!(["echo:hello", [4, 3, 2, 1]]));
    assert_eq!(
        got["closed"],
        json!({ "code": 1000, "reason": "done", "clean": true, "state": 3 })
    );
    let _ = server.join();
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// `BrowserWindow` methods (`moveTop` / repeated `setAlwaysOnTop(true, level)`,
/// `center`, `setIgnoreMouseEvents`, `setOpacity`) and `electron.app.focus()`
/// update the window spec and emit `HostCommand::FocusWindow` without swallowing
/// repeated one-shot `retop` requests.
#[test]
fn browser_window_retop_center_opacity_passthrough_and_app_focus() {
    let code = r#"
(async () => {
	const run = await native("winops.js", `
		const { BrowserWindow, app } = require("electron");
		export function testWindow() {
			const w = new BrowserWindow({
				width: 250,
				height: 42,
				x: 10,
				y: 20,
				frame: false,
				transparent: true,
				focusable: false,
				alwaysOnTop: true,
			});
			w.setAlwaysOnTop(true, "screen-saver");
			w.moveTop();
			w.setAlwaysOnTop(true, "screen-saver");
			w.setIgnoreMouseEvents(true);
			w.setOpacity(0.45);
			const op = w.getOpacity();
			w.center();
			const bounds = w.getBounds();
			app.focus();
			return { op, bounds };
		}
	`);
	const out = await run("testWindow");
	say(JSON.stringify(out));
})();
"#;
    let (luna, host, dir) = start(code, PlaybackSnapshot::default());
    host.wait(&luna, "window ops completed", |h| !h.notes().is_empty());
    let got: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert!((got["op"].as_f64().unwrap() - 0.45).abs() < 0.01, "{got}");
    assert!(
        host.commands().contains(&HostCommand::FocusWindow),
        "app.focus() must emit FocusWindow: {:?}",
        host.commands()
    );
    let wins = luna.plugin_windows();
    assert_eq!(wins.len(), 1);
    let spec = wins[0].spec();
    assert!(spec.always_on_top);
    assert_eq!(spec.always_on_top_level.as_deref(), Some("screen-saver"));
    assert!(spec.mouse_passthrough);
    assert!((spec.opacity - 0.45).abs() < 0.01, "{}", spec.opacity);
    // Repeated moveTop() and setAlwaysOnTop(true, "screen-saver") must bump
    // retopped every time (never swallowed as unchanged by `_set`).
    assert!(
        spec.retopped >= 3,
        "expected >= 3 uncached retop bumps, got {}",
        spec.retopped
    );
    assert!(spec.x.is_some() && spec.y.is_some(), "center() sets x/y");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Generic context menu IDs (`Tracks`, `AddTo`, `UserProfile`), `modal/CLOSE`,
/// `contextMenu/OPEN_MEDIA_ITEM`, and `ContentBase.formatCoverUrl` patching.
#[test]
fn context_menu_numeric_ids_add_to_user_profile_modal_close_and_format_cover_url() {
    let code = r#"
const seen = [];
lib.redux.intercept(["contextMenu/OPEN", "contextMenu/OPEN_MEDIA_ITEM"], unloads, (p, kind) => {
	if (p?.id === 555) return;
	seen.push({ kind, type: p?.type, id: p?.id, typeofId: typeof p?.id });
	if (seen.length === 3) say(JSON.stringify({ seen }));
});
const orig = lib.ContentBase.formatCoverUrl;
lib.ContentBase.formatCoverUrl = (id, opts) => `patched://${id}/${opts?.res ?? ""}`;
const albumUrl = lib.ContentBase.getAlbumCoverUrl({ cover: "abcd-1234" }, { res: "320" });
const artistUrl = new lib.Artist(1, { id: 1, name: "A", picture: "efgh-5678" }).coverUrl("160");
lib.ContentBase.formatCoverUrl = orig;
say(JSON.stringify({ albumUrl, artistUrl }));
lib.redux.actions["modal/CLOSE"]();
lib.redux.actions["contextMenu/OPEN_MEDIA_ITEM"]({ id: 555, position: [120, 240] });
"#;
    let (luna, host, dir) = start(code, PlaybackSnapshot::default());
    host.wait(&luna, "formatCoverUrl and commands", |h| {
        !h.notes().is_empty() && h.commands().len() >= 2
    });
    let cover_note: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(cover_note["albumUrl"], json!("patched://abcd-1234/320"));
    assert_eq!(cover_note["artistUrl"], json!("patched://efgh-5678/160"));
    assert!(host.commands().contains(&HostCommand::CloseModal));
    assert!(host.commands().contains(&HostCommand::OpenMediaItemMenu {
        id: "555".into(),
        x: 120.0,
        y: 240.0,
    }));

    luna.open_context_menu(ContextTarget::Tracks(vec!["12345".into()]));
    luna.open_context_menu(ContextTarget::AddTo("98765".into()));
    luna.open_context_menu(ContextTarget::UserProfile);
    host.wait(&luna, "context menu dispatches", |h| h.notes().len() >= 2);
    let menus: Value = serde_json::from_str(&host.notes()[1]).unwrap();
    assert_eq!(
        menus["seen"],
        json!([
            { "kind": "contextMenu/OPEN_MEDIA_ITEM", "type": "MEDIA_ITEM", "id": 12345, "typeofId": "number" },
            { "kind": "contextMenu/OPEN", "type": "ADD_TO", "id": 98765, "typeofId": "number" },
            { "kind": "contextMenu/OPEN", "type": "USER_PROFILE", "typeofId": "undefined" }
        ])
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// `fs.promises.open` in a plugin's own folder: a `FileHandle` reads, writes
/// where it stands or where it is told, and refuses a file outside; and
/// `fs.createReadStream` streams exact `{ start, end, highWaterMark }` byte
/// ranges in chunks.
#[test]
fn fs_file_handles_and_ranged_create_read_stream() {
    let code = r#"
(async () => {
	const run = await native("fsrange.js", `
		const fs = require("fs");
		export async function check() {
			const payload = Buffer.alloc(64);
			for (let i = 0; i < 64; i++) payload[i] = i;
			fs.writeFileSync("sample.bin", payload);

			const fh = await fs.promises.open("sample.bin", "r");
			const st = await fh.stat();
			const buf = Buffer.alloc(16);
			const r1 = await fh.read(buf, 2, 6, 10);
			const r2 = await fh.read(Buffer.alloc(8), 0, 8, 200);
			await fh.close();

			const out = await fs.promises.open("written.bin", "w+");
			await out.write(Buffer.from([1, 2, 3]));
			await out.write(Buffer.from([9]), 0, 1, 1);
			const back = Buffer.alloc(3);
			await out.read(back, 0, 3, 0);
			await out.close();
			let escapeErr = "";
			try {
				await fs.promises.open("../outside.bin", "r");
			} catch (e) {
				escapeErr = String(e.message || e);
			}

			const chunks = [];
			await new Promise((resolve, reject) => {
				const s = fs.createReadStream("sample.bin", { start: 10, end: 39, highWaterMark: 8 });
				s.on("data", (c) => chunks.push([...c]));
				s.on("error", reject);
				s.on("end", resolve);
			});
			return {
				size: st.size,
				bytesRead: r1.bytesRead,
				slice: [...buf.subarray(2, 8)],
				eofRead: r2.bytesRead,
				written: [...back],
				kept: [...fs.readFileSync("written.bin")],
				escapeErr,
				chunkCount: chunks.length,
				streamBytes: chunks.flat(),
			};
		}
	`);
	say(JSON.stringify(await run("check")));
})();
"#;
    let (luna, host, dir) = start(code, PlaybackSnapshot::default());
    host.wait(&luna, "fs range check", |h| !h.notes().is_empty());
    let got: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert_eq!(got["size"], json!(64));
    assert_eq!(got["bytesRead"], json!(6));
    assert_eq!(got["slice"], json!([10, 11, 12, 13, 14, 15]));
    assert_eq!(got["eofRead"], json!(0));
    assert_eq!(got["written"], json!([1, 9, 3]), "{got}");
    assert_eq!(got["kept"], json!([1, 9, 3]), "{got}");
    assert!(
        got["escapeErr"].as_str().unwrap_or("").contains("EACCES"),
        "{got}"
    );
    assert!(
        got["chunkCount"].as_u64().unwrap_or(0) >= 3,
        "expected chunked stream: {got}"
    );
    let expected: Vec<u64> = (10..=39).collect();
    assert_eq!(got["streamBytes"], json!(expected));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// End-to-end local playback: `content/LAZY_LOAD_MEDIA_ITEMS_SUCCESS` registers
/// fallback tracks without overwriting host tracks, `Access::LocalPlayback` gates
/// resolution, non-loopback/encrypted/foreign-port manifests are rejected,
/// unintercepted probes abort before `outbound`, same-plugin loopback BTS streams
/// succeed, and unloading the plugin removes its registered tracks.
#[test]
fn local_playback_tracks_permission_loopback_verification_and_unload_cleanup() {
    let mut known_items = std::collections::BTreeMap::new();
    known_items.insert(
        "100".to_string(),
        json!({ "id": 100, "title": "Real TIDAL Track", "duration": 200 }),
    );
    let snap = PlaybackSnapshot {
        known_items: Arc::new(known_items),
        ..Default::default()
    };
    let foreign_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let foreign_port = foreign_listener.local_addr().unwrap().port();
    let code = format!(
        r#"
(async () => {{
	const run = await native("localserver.js", `
		const http = require("http");
		let server = null;
		export function startServer() {{
			return new Promise((resolve) => {{
				server = http.createServer((req, res) => {{
					res.writeHead(200, {{ "Content-Type": "audio/flac" }});
					res.end("fLaC");
				}});
				server.listen(0, "127.0.0.1", () => resolve(server.address().port));
			}});
		}}
	`);
	const ownPort = await run("startServer");
	const origFetch = globalThis.fetch;
	const bts = (manifestObj) => {{
		const jsonStr = JSON.stringify(manifestObj);
		const b64 = btoa(jsonStr);
		return new Response(JSON.stringify({{
			trackId: "local-ok",
			audioQuality: "LOSSLESS",
			bitDepth: 16,
			sampleRate: 44100,
			manifestMimeType: "application/vnd.tidal.bts",
			manifest: b64,
		}}), {{ status: 200, headers: {{ "content-type": "application/json" }} }});
	}};
	globalThis.fetch = (input, init) => {{
		const url = typeof input === "string" ? input : input?.url ?? "";
		if (url.includes("/tracks/local-ok/playbackinfo")) {{
			return Promise.resolve(bts({{
				mimeType: "audio/flac",
				codecs: "flac",
				encryptionType: "NONE",
				urls: [`http://127.0.0.1:${{ownPort}}/song.flac`],
			}}));
		}}
		if (url.includes("/tracks/local-remote/playbackinfo")) {{
			return Promise.resolve(bts({{
				mimeType: "audio/flac",
				codecs: "flac",
				encryptionType: "NONE",
				urls: ["https://evil.example/song.flac"],
			}}));
		}}
		if (url.includes("/tracks/local-enc/playbackinfo")) {{
			return Promise.resolve(bts({{
				mimeType: "audio/flac",
				codecs: "flac",
				encryptionType: "OLD_AES",
				urls: [`http://127.0.0.1:${{ownPort}}/song.flac`],
			}}));
		}}
		if (url.includes("/tracks/local-foreign/playbackinfo")) {{
			return Promise.resolve(bts({{
				mimeType: "audio/flac",
				codecs: "flac",
				encryptionType: "NONE",
				urls: ["http://127.0.0.1:{foreign_port}/song.flac"],
			}}));
		}}
		return origFetch(input, init);
	}};
	unloads.add(() => {{ globalThis.fetch = origFetch; }});

	lib.redux.actions["content/LAZY_LOAD_MEDIA_ITEMS_SUCCESS"]([
		{{ type: "track", item: {{ id: "100", title: "Hijacked Title", duration: 10 }} }},
		{{ type: "track", item: {{ id: "local-ok", title: "Local FLAC", artists: [{{ name: "Home Artist" }}], album: {{ title: "Home Album" }}, duration: 123, audioQuality: "LOSSLESS" }} }},
		{{ type: "track", item: {{ id: "local-remote", title: "Remote URL", duration: 10 }} }},
		{{ type: "track", item: {{ id: "local-enc", title: "Encrypted", duration: 10 }} }},
		{{ type: "track", item: {{ id: "local-foreign", title: "Foreign Port", duration: 10 }} }},
		{{ type: "track", item: {{ id: "local-unhandled", title: "Unhandled Probe", duration: 10 }} }},
	]);
	const items = lib.redux.store.getState().content.mediaItems;
	say(JSON.stringify({{
		ownPort,
		realTitle: items["100"]?.item?.title,
		localTitle: items["local-ok"]?.item?.title,
	}}));
}})();
"#
    );
    let (luna, host, dir) = start(&code, snap);
    host.wait(&luna, "local playback setup", |h| !h.notes().is_empty());
    let setup: Value = serde_json::from_str(&host.notes()[0]).unwrap();
    assert!(setup["ownPort"].as_u64().unwrap_or(0) > 0, "{setup}");
    assert_eq!(setup["realTitle"], json!("Real TIDAL Track"));
    assert_eq!(setup["localTitle"], json!("Local FLAC"));
    assert!(
        !has_plugin_track("100"),
        "real host track must not be overwritten in plugin registry"
    );
    let track = plugin_track("local-ok").expect("registered plugin track");
    assert_eq!(track.name, "Local FLAC");
    assert_eq!(track.duration_ms, 123_000);
    assert!(track.is_local);

    // 1. First request prompts for Access::LocalPlayback; denying rejects cleanly.
    let deny_handle = std::thread::spawn(|| {
        resolve_plugin_stream("local-ok", crate::tidal_engine::Quality::High)
    });
    let end = Instant::now() + Duration::from_secs(5);
    let req = loop {
        if let Some(r) = luna.pending_permission() {
            break r;
        }
        assert!(
            Instant::now() < end,
            "timed out waiting for LocalPlayback prompt"
        );
        luna.sync(Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(15));
    };
    assert_eq!(req.access, Access::LocalPlayback);
    luna.answer_permission(req.id, ProgramChoice::Deny);
    let denied_res = deny_handle.join().unwrap().expect("plugin track resolved");
    assert!(denied_res.is_err(), "denied permission must error");

    // 2. Reload plugin to reset the one-run Deny standing, then allow Always.
    luna.reload("Actions");
    host.wait(&luna, "reload setup", |h| h.notes().len() >= 2);
    let setup2: Value = serde_json::from_str(&host.notes()[1]).unwrap();
    let own_port = setup2["ownPort"].as_u64().unwrap() as u16;

    let allow_handle = std::thread::spawn(|| {
        resolve_plugin_stream("local-ok", crate::tidal_engine::Quality::High)
    });
    let end = Instant::now() + Duration::from_secs(5);
    let req2 = loop {
        if let Some(r) = luna.pending_permission() {
            break r;
        }
        assert!(Instant::now() < end, "timed out waiting for second prompt");
        luna.sync(Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(15));
    };
    assert_eq!(req2.access, Access::LocalPlayback);
    luna.answer_permission(req2.id, ProgramChoice::Always);
    let stream = allow_handle
        .join()
        .unwrap()
        .expect("plugin track")
        .expect("verified loopback stream must succeed");
    assert_eq!(
        stream.urls,
        vec![format!("http://127.0.0.1:{own_port}/song.flac")]
    );
    assert_eq!(stream.mime, "audio/flac");
    assert_eq!(stream.codec, "flac");
    assert_eq!(stream.quality, crate::tidal_engine::Quality::Lossless);
    assert_eq!(stream.sample_rate, Some(44100));
    assert_eq!(stream.bit_depth, Some(16));

    // 3. Reject non-loopback, encrypted, and foreign-port manifests.
    let err_remote = resolve_plugin_stream("local-remote", crate::tidal_engine::Quality::High)
        .unwrap()
        .unwrap_err();
    assert!(err_remote.contains("loopback"), "{err_remote}");
    let err_enc = resolve_plugin_stream("local-enc", crate::tidal_engine::Quality::High)
        .unwrap()
        .unwrap_err();
    assert!(err_enc.contains("encrypted"), "{err_enc}");
    let err_foreign = resolve_plugin_stream("local-foreign", crate::tidal_engine::Quality::High)
        .unwrap()
        .unwrap_err();
    assert!(
        err_foreign.contains("owned by this plugin"),
        "{err_foreign}"
    );

    // 4. Unintercepted local playback probe aborts immediately before outbound().
    let err_unhandled =
        resolve_plugin_stream("local-unhandled", crate::tidal_engine::Quality::High)
            .unwrap()
            .unwrap_err();
    assert!(!err_unhandled.is_empty());
    let fetches = host.fetches.lock().unwrap().clone();
    assert!(
        fetches.iter().all(|u| !u.contains("local-unhandled")),
        "unintercepted probe must never reach host.outbound: {fetches:?}"
    );

    // 5. Unloading/disabling the plugin clears its registered tracks.
    luna.set_enabled("Actions", false);
    let end = Instant::now() + Duration::from_secs(5);
    while has_plugin_track("local-ok") {
        assert!(
            Instant::now() < end,
            "track was not cleared on plugin unload"
        );
        luna.sync(Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(15));
    }
    drop(foreign_listener);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}
