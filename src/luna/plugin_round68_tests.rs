//! Plugin round 68: generic DOM/layout/Redux/media parity regression tests.
//!
//! Covers dynamic tracklist extra-column resolution before `:time-col`,
//! startup DOM readiness waiting past pre-login trees, `ContextMenuButton`
//! hide/show cycles, DOM-backed tracklist selection (`MediaItems.fromSelection`
//! and `Playlist.selection`), `PlayState.playTime` interpolation, capture-phase
//! document `scroll` dispatch and `scrollWidth` overflow calculation,
//! `overflow: hidden` flow clipping with `width: max-content` measurement,
//! Redux preload/playlist-removal/source-properties/track-mix handling,
//! `<input type="file">.click()` file picking, and JPEG/WebP canvas encoding.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::dom::{DomEvent, DomOverlay, DomTarget, HostTree, Injected, Position, Style, VNode};
use super::dom_anchors::{self, keys};
use super::dom_tests::{dom_results, finish, overlay_until, results_until, start, tree};
use super::host::{
    FileDialogRequest, HostCommand, LunaEvent, LunaHost, PlaybackSnapshot, PlaybackState,
    QueueEntry,
};
use super::redux::{ActionOutcome, action_outcome, event_action};
use super::*;

fn playlist_tree_with_selection(selected_rows: &[usize]) -> HostTree {
    let mut frame = dom_anchors::sample_frame();
    if let Some(page) = frame.page.as_mut() {
        page.page_id = Some("playlist".into());
        page.test = None;
    }
    let r = |x: f32, y: f32, w: f32, h: f32| Some([x, y, w, h]);
    frame.lists = vec![dom_anchors::TrackList {
        id: "playlist:pl-test".into(),
        rect: r(240.0, 280.0, 1040.0, 400.0),
        album_header_rect: r(620.0, 280.0, 160.0, 24.0),
        added_header_rect: r(790.0, 280.0, 120.0, 24.0),
        time_header_rect: r(920.0, 280.0, 60.0, 24.0),
        rows: (0..3)
            .map(|i| dom_anchors::TrackRow {
                index: i,
                track_id: format!("{}", 1234 + i),
                title: format!("Song {}", i + 1),
                selected: selected_rows.contains(&i),
                rect: r(240.0, 310.0 + i as f32 * 56.0, 1040.0, 56.0),
                title_rect: r(300.0, 310.0 + i as f32 * 56.0, 240.0, 56.0),
                artist_rect: r(540.0, 310.0 + i as f32 * 56.0, 120.0, 56.0),
                duration_rect: r(920.0, 310.0 + i as f32 * 56.0, 60.0, 56.0),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }];
    dom_anchors::build(&frame)
}

#[test]
fn extra_columns_resolve_before_time_col_on_playlists_and_albums() {
    let (luna, _host, dir) = start(
        r##"
const insertHeaders = () => {
	const timeCol = document.querySelector('span[role="columnheader"][class*="_timeColumn_"]');
	if (!timeCol || !timeCol.parentElement) return setTimeout(insertHeaders, 20);
	const h1 = document.createElement("span");
	h1.setAttribute("role", "columnheader");
	h1.style.minWidth = "100px";
	h1.textContent = "COL A";
	const h2 = document.createElement("span");
	h2.setAttribute("role", "columnheader");
	h2.style.minWidth = "110px";
	h2.textContent = "COL B";
	timeCol.parentElement.insertBefore(h1, timeCol);
	timeCol.parentElement.insertBefore(h2, timeCol);
	R.inserted = true;
};
insertHeaders();
"##,
    );
    let pl_tree = playlist_tree_with_selection(&[]);
    assert!(
        pl_tree.nodes.iter().any(|n| n.key.ends_with(":added-col")),
        "playlist tree should include :added-col before :time-col"
    );
    luna.sync_dom(pl_tree.clone());
    let r = results_until(&luna, &dir, 15, |r| r["inserted"] == json!(true));
    assert_eq!(r["inserted"], json!(true));
    let overlay = overlay_until(&luna, 10, |o| {
        o.injected.iter().any(|i| {
            i.anchor.ends_with(":added-col") && i.position == Position::After && i.nodes.len() == 2
        })
    });

    crate::ui::plugin_dom::test_sent(pl_tree);
    crate::ui::plugin_dom::test_overlay(Some((*overlay).clone()));
    let widths = crate::ui::plugin_dom::extra_column_widths(48.0);
    let total = crate::ui::plugin_dom::extra_columns(48.0);
    crate::ui::plugin_dom::test_overlay(None);

    assert_eq!(widths, vec![100.0, 110.0]);
    assert!((total - 210.0).abs() < 0.01, "expected 210, got {total}");
    finish(luna, dir);
}

#[test]
fn startup_wait_for_dom_waits_for_footer_shell_past_prelogin_tree() {
    let (luna, _host, dir) = start(
        r##"
R.found = !!document.querySelector("#footerPlayer");
R.runs = (R.runs ?? 0) + 1;
"##,
    );
    luna.shutdown();
    assert_eq!(dom_results(&dir)["found"], json!(false));

    let mut cfg = config(&dir);
    cfg.wait_for_dom = Duration::from_secs(15);
    let luna = Luna::start(cfg, Arc::new(MockHost::default())).unwrap();
    // Pre-login tree without footer-player must not unblock startup early.
    let mut prelogin_frame = dom_anchors::Frame::default();
    prelogin_frame.shell.rect = Some([0.0, 0.0, 1280.0, 800.0]);
    let prelogin_tree = dom_anchors::build(&prelogin_frame);
    assert!(
        !prelogin_tree.nodes.iter().any(|n| n.key == keys::FOOTER),
        "pre-login tree must not contain footer-player"
    );
    luna.sync_dom(prelogin_tree);
    std::thread::sleep(Duration::from_millis(120));
    // Now send the signed-in shell containing #footerPlayer.
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 15, |r| r["runs"] == json!(2));
    assert_eq!(
        r["found"],
        json!(true),
        "plugin should see #footerPlayer on startup: {r}"
    );
    finish(luna, dir);
}

#[test]
fn context_menu_button_reappears_after_hide_and_show() {
    let (luna, _host, dir) = start(
        r##"
const btn = lib.ContextMenu.addButton(unloads);
btn.text = "Toggle Action";
let opens = 0;
lib.ContextMenu.onMediaItem(unloads, async ({ contextMenu }) => {
	opens++;
	if (opens === 1) {
		await btn.show(contextMenu);
	} else if (opens === 2) {
		btn.hide();
	} else if (opens === 3) {
		await btn.show(contextMenu);
	}
	R.opens = opens;
	R.display = btn.elem?.style?.display ?? null;
});
"##,
    );
    luna.open_context_menu(ContextTarget::Tracks(vec!["101".into()]));
    results_until(&luna, &dir, 10, |r| r["opens"] == json!(1));
    wait_until(&luna, 10, |s| {
        s.context_menu
            .iter()
            .any(|i| i.text == "Toggle Action" && !i.hidden)
    });

    luna.open_context_menu(ContextTarget::Tracks(vec!["102".into()]));
    results_until(&luna, &dir, 10, |r| r["opens"] == json!(2));
    wait_until(&luna, 10, |s| {
        !s.context_menu.iter().any(|i| i.text == "Toggle Action")
    });

    luna.open_context_menu(ContextTarget::Tracks(vec!["103".into()]));
    let r = results_until(&luna, &dir, 10, |r| r["opens"] == json!(3));
    assert_ne!(
        r["display"],
        json!("none"),
        "show() must clear display:none: {r}"
    );
    wait_until(&luna, 10, |s| {
        s.context_menu
            .iter()
            .any(|i| i.text == "Toggle Action" && !i.hidden)
    });
    finish(luna, dir);
}

#[test]
fn selection_api_falls_back_to_dom_selected_tracklist_rows() {
    let (luna, _host, dir) = start(
        r##"
const check = async () => {
	const rows = document.querySelectorAll('[data-test="tracklist-row"]');
	if (rows.length < 3) return setTimeout(check, 20);
	const mi = lib.MediaItems.fromSelection();
	const pl = lib.Playlist.selection();
	R.mediaIds = mi ? mi.tMediaItems.map((x) => x.item.id) : null;
	R.playlistIds = pl ? pl.items.map((x) => x.id) : null;
	R.playlistItemIds = pl ? pl.items.map((x) => x.meta?.itemId) : null;
	R.hasClear = typeof pl?.clear === "function";
	R.done = true;
};
check();
"##,
    );
    luna.sync_dom(playlist_tree_with_selection(&[0, 2]));
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["mediaIds"], json!([1234, 1236]), "{r}");
    assert_eq!(r["playlistIds"], json!(["1234", "1236"]), "{r}");
    assert_eq!(r["playlistItemIds"], json!(["1234", "1236"]), "{r}");
    assert_eq!(r["hasClear"], json!(true), "{r}");
    finish(luna, dir);
}

#[test]
fn playstate_playtime_interpolates_while_playing() {
    let (luna, host, dir) = start(
        r##"
const start = async () => {
	const p1 = lib.PlayState.playTime;
	const c1 = lib.PlayState.currentTime;
	await new Promise((res) => setTimeout(res, 180));
	const p2 = lib.PlayState.playTime;
	const c2 = lib.PlayState.currentTime;
	R.p1 = p1;
	R.p2 = p2;
	R.c1 = c1;
	R.c2 = c2;
	R.done = true;
};
start();
"##,
    );
    {
        let mut s = host.snap.lock().unwrap();
        s.state = PlaybackState::Playing;
        s.desired_state = PlaybackState::Playing;
        s.position = 10.0;
        s.duration = Some(200.0);
        s.queue = Arc::new(vec![QueueEntry {
            id: "42".into(),
            uid: "u42".into(),
            kind: "track".into(),
        }]);
        s.current_index = Some(0);
    }
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    let p1 = r["p1"].as_f64().unwrap();
    let p2 = r["p2"].as_f64().unwrap();
    let c2 = r["c2"].as_f64().unwrap();
    assert!(p2 > p1 + 0.08, "playTime must advance while playing: {r}");
    assert!(
        (p2 - c2).abs() < 0.05,
        "playTime should match currentTime: {r}"
    );
    finish(luna, dir);
}

#[test]
fn document_capture_scroll_and_scroll_width_overflow() {
    let (luna, _host, dir) = start(
        r##"
let cap = 0;
let bub = 0;
document.addEventListener("scroll", (e) => {
	cap++;
	R.capTarget = e.target?.tagName ?? null;
	R.cap = cap;
}, true);
document.addEventListener("scroll", () => {
	bub++;
	R.bub = bub;
}, false);
const wrap = document.createElement("div");
wrap.style.overflow = "hidden";
wrap.style.width = "100px";
wrap._rect = [10, 10, 100, 20];
const inner = document.createElement("div");
inner.style.width = "max-content";
inner._rect = [10, 10, 240, 20];
wrap.appendChild(inner);
document.body.appendChild(wrap);
R.clientW = wrap.clientWidth;
R.scrollW = wrap.scrollWidth;
R.innerScrollW = inner.scrollWidth;
R.ready = true;
"##,
    );
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 15, |r| r["ready"] == json!(true));
    assert_eq!(r["clientW"], json!(100), "{r}");
    assert_eq!(r["scrollW"], json!(240), "{r}");
    assert_eq!(r["innerScrollW"], json!(240), "{r}");

    let overlay = overlay_until(&luna, 10, |o| {
        o.host("")
            .is_some_and(|h| h.listens.iter().any(|s| s == "scroll"))
    });
    assert!(
        overlay
            .host("")
            .is_some_and(|h| h.listens.iter().any(|s| s == "scroll"))
    );

    luna.dom_event(DomEvent {
        target: DomTarget::Host(keys::MAIN.into()),
        kind: "scroll".into(),
        data: json!({ "scrollTop": 120.0, "scrollHeight": 1600.0 }),
    });
    let r = results_until(&luna, &dir, 10, |r| r["cap"] == json!(1));
    assert_eq!(r["capTarget"], json!("MAIN"), "{r}");
    assert!(
        r["bub"].is_null(),
        "scroll must not bubble to document bubble listener: {r}"
    );
    finish(luna, dir);
}

#[derive(Default)]
struct Round68Host {
    snap: Mutex<PlaybackSnapshot>,
    commands: Mutex<Vec<HostCommand>>,
    mix_id: Mutex<Option<String>>,
    picked_files: Mutex<Option<Vec<PathBuf>>>,
}

impl LunaHost for Round68Host {
    fn playback(&self) -> PlaybackSnapshot {
        self.snap.lock().unwrap().clone()
    }
    fn command(&self, command: HostCommand) {
        self.commands.lock().unwrap().push(command);
    }
    fn track_mix(&self, id: &str) -> Option<String> {
        let guard = self.mix_id.lock().unwrap();
        guard.as_ref().map(|prefix| format!("{prefix}-{id}"))
    }
    fn file_dialog(
        &self,
        _plugin: Option<&str>,
        _request: &FileDialogRequest,
    ) -> Option<Vec<PathBuf>> {
        self.picked_files.lock().unwrap().clone()
    }
}

fn start_with_host(body: &str, host: Arc<Round68Host>) -> (Luna, PathBuf) {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/DomTest.json".into(),
        json!({ "name": "DomTest", "version": "1.0.0", "hash": "r68" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/DomTest.mjs".into(),
        format!(
            r#"var core = luna?.core?.modules?.["@luna/core"];
var lib = luna?.core?.modules?.["@luna/lib"];
export const unloads = new Set();
const R = await core.ReactiveStore.getPluginStorage("Dom.results", {{}});
{body}"#
        )
        .into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("r68");
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.install(&format!("{base}/DomTest.mjs"));
    wait_until(&luna, 30, |s| {
        plugin(s, "DomTest").is_some_and(|p| p.status == PluginStatus::Running)
    });
    (luna, dir)
}

#[test]
fn redux_preload_source_props_and_track_mix_handlers() {
    // 1. Preload event carries referenceId matching the upcoming queue row uid.
    let snap = PlaybackSnapshot {
        queue: Arc::new(vec![
            QueueEntry {
                id: "10".into(),
                uid: "uid-10".into(),
                kind: "track".into(),
            },
            QueueEntry {
                id: "20".into(),
                uid: "uid-20".into(),
                kind: "video".into(),
            },
        ]),
        current_index: Some(0),
        ..PlaybackSnapshot::default()
    };
    let (kind, payload) = event_action(&LunaEvent::Preload { id: "20".into() }, &snap).unwrap();
    assert_eq!(kind, "player/PRELOAD_ITEM");
    assert_eq!(payload["productId"], "20");
    assert_eq!(payload["productType"], "video");
    assert_eq!(payload["referenceId"], "uid-20");

    // 2. Action outcome translation for preload actions.
    assert_eq!(
        action_outcome("player/PRELOAD_NEXT_ITEM", &Value::Null, &snap),
        ActionOutcome::Commands(vec![HostCommand::PreloadNext])
    );
    assert_eq!(
        action_outcome(
            "player/PRELOAD_ITEM",
            &json!({ "productId": "99", "productType": "video" }),
            &snap
        ),
        ActionOutcome::Commands(vec![HostCommand::PreloadItem {
            id: "99".into(),
            kind: "video".into(),
        }])
    );

    // 3. Runtime integration: SET_SOURCE_PROPERTIES + LOAD_TRACK_MIX_ID success & fail.
    let host = Arc::new(Round68Host::default());
    *host.mix_id.lock().unwrap() = Some("mix".into());
    let (luna, dir) = start_with_host(
        r##"
lib.redux.actions["playQueue/SET_SOURCE_PROPERTIES"]({
	name: "Custom Mix",
	trackListName: "custom-mix-list",
	entityId: "e-1",
	entityType: "mix",
});
const q = lib.redux.store.getState().playQueue;
R.sourceName = q.sourceName;
R.sourceTrackListName = q.sourceTrackListName;
R.sourceEntityId = q.sourceEntityId;

lib.redux.actions["player/PRELOAD_NEXT_ITEM"]();
lib.redux.actions["player/PRELOAD_ITEM"]({ productId: "77", productType: "track" });

const ok = await lib.redux.interceptActionResp(
	() => lib.redux.actions["mix/LOAD_TRACK_MIX_ID"]({ id: "42" }),
	unloads,
	["mix/LOAD_TRACK_MIX_ID_SUCCESS"],
	["mix/LOAD_TRACK_MIX_ID_FAIL"],
);
lib.redux.intercept("playQueue/RESET", unloads, () => {
	setTimeout(() => {
		R.sourceAfterReset = lib.redux.store.getState().playQueue.sourceName ?? null;
		R.resetChecked = true;
	}, 10);
});
R.mixOk = ok;
R.done = true;
"##,
        host.clone(),
    );
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["sourceName"], json!("Custom Mix"), "{r}");
    assert_eq!(r["sourceTrackListName"], json!("custom-mix-list"), "{r}");
    assert_eq!(r["sourceEntityId"], json!("e-1"), "{r}");
    assert_eq!(r["mixOk"]["mixId"], json!("mix-42"), "{r}");
    let cmds = host.commands.lock().unwrap().clone();
    assert!(cmds.contains(&HostCommand::PreloadNext), "{cmds:?}");
    assert!(
        cmds.contains(&HostCommand::PreloadItem {
            id: "77".into(),
            kind: "track".into(),
        }),
        "{cmds:?}"
    );
    // Resetting the queue clears stale sourcePropsOverlay metadata.
    luna.event(LunaEvent::QueueChanged);
    let r2 = results_until(&luna, &dir, 10, |r| r["resetChecked"] == json!(true));
    assert_ne!(
        r2["sourceAfterReset"],
        json!("Custom Mix"),
        "playQueue/RESET must clear stale sourcePropsOverlay: {r2}"
    );
    finish(luna, dir);
}

#[test]
fn with_format_seeds_currently_playing_track_on_first_subscribe() {
    let host = Arc::new(Round68Host::default());
    {
        let mut s = host.snap.lock().unwrap();
        s.state = PlaybackState::Playing;
        s.desired_state = PlaybackState::Playing;
        s.audio_quality = Some("HI_RES_LOSSLESS".into());
        s.sample_rate = Some(96_000);
        s.bit_depth = Some(24);
        s.bitrate = Some(3_135_000);
        s.codec = Some("flac".into());
        s.duration = Some(210.0);
        s.queue = Arc::new(vec![QueueEntry {
            id: "888".into(),
            uid: "u888".into(),
            kind: "track".into(),
        }]);
        s.current_index = Some(0);
        s.current_item = Some(json!({
            "id": 888,
            "title": "HiRes Song",
            "duration": 210,
            "audioQuality": "LOSSLESS",
            "mediaMetadata": { "tags": ["HIRES_LOSSLESS"] },
            "artists": [{ "id": 1, "name": "Artist" }],
            "album": { "id": 2, "title": "Album" }
        }));
    }
    let (luna, dir) = start_with_host(
        r##"
const item = await lib.MediaItem.fromId("888");
item.withFormat(unloads, "HI_RES_LOSSLESS", (fmt) => {
	R.sampleRate = fmt.sampleRate;
	R.bitDepth = fmt.bitDepth;
	R.bitrate = fmt.bitrate;
	R.done = true;
});
"##,
        host.clone(),
    );
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["sampleRate"], json!(96000), "{r}");
    assert_eq!(r["bitDepth"], json!(24), "{r}");
    assert_eq!(r["bitrate"], json!(3135000), "{r}");
    finish(luna, dir);
}

#[test]
fn remove_media_items_from_playlist_is_gated_by_account_write_permission() {
    let host = Arc::new(Round68Host::default());
    let (luna, dir) = start_with_host(
        r##"
lib.redux.store.dispatch({
	type: "content/REMOVE_MEDIA_ITEMS_FROM_PLAYLIST",
	payload: {
		playlistUUID: "pl-abc",
		removeIndices: [1, 3],
		mediaItemId: "555",
	},
});
R.dispatched = true;
"##,
        host.clone(),
    );
    results_until(&luna, &dir, 10, |r| r["dispatched"] == json!(true));

    // Must not execute before the user approves account writes.
    let deadline = Instant::now() + Duration::from_secs(10);
    let prompt = loop {
        luna.sync(Duration::from_secs(5));
        if let Some(b) = luna.pending_message_box() {
            break b;
        }
        assert!(Instant::now() < deadline, "expected account-write prompt");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        host.commands.lock().unwrap().is_empty(),
        "playlist removal must wait for account-write approval"
    );

    // Button 1 = Allow for a minute -> retries dispatch and sends HostCommand.
    luna.answer_message_box(prompt.id, Some(1));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        luna.sync(Duration::from_secs(5));
        let cmds = host.commands.lock().unwrap().clone();
        if cmds.iter().any(|c| {
            matches!(
                c,
                HostCommand::RemoveFromPlaylist { playlist, indices, ids }
                    if playlist == "pl-abc" && indices == &[1, 3] && ids == &["555"]
            )
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "expected RemoveFromPlaylist after approval, got: {cmds:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    finish(luna, dir);
}

#[test]
fn file_input_click_populates_files_and_canvas_encodes_jpeg_and_webp() {
    let host = Arc::new(Round68Host::default());
    let sample_dir = temp_dir("r68-files");
    std::fs::create_dir_all(&sample_dir).unwrap();
    let png_path = sample_dir.join("cover.png");
    let mut img = image::RgbaImage::new(4, 4);
    for px in img.pixels_mut() {
        *px = image::Rgba([220, 80, 40, 255]);
    }
    img.save_with_format(&png_path, image::ImageFormat::Png)
        .unwrap();
    *host.picked_files.lock().unwrap() = Some(vec![png_path.clone()]);

    let (luna, dir) = start_with_host(
        r##"
const input = document.createElement("input");
input.type = "file";
input.accept = "image/*";
input.addEventListener("change", async () => {
	const files = input.files;
	const f = files?.[0];
	R.isFileList = files instanceof FileList;
	R.len = files?.length ?? 0;
	R.isFile = f instanceof File;
	R.name = f?.name ?? null;
	R.type = f?.type ?? null;
	R.size = f?.size ?? 0;
	R.fakepath = input.value;

	const url = URL.createObjectURL(f);
	const im = new Image();
	await new Promise((res, rej) => {
		im.onload = res;
		im.onerror = rej;
		im.src = url;
	});
	const cv = document.createElement("canvas");
	cv.width = im.naturalWidth;
	cv.height = im.naturalHeight;
	const ctx = cv.getContext("2d");
	ctx.drawImage(im, 0, 0);
	R.w = im.naturalWidth;
	R.h = im.naturalHeight;
	R.jpegUrl = cv.toDataURL("image/jpeg", 0.8);
	R.webpUrl = cv.toDataURL("image/webp");
	R.pngUrl = cv.toDataURL("image/png");
	const jBlob = await new Promise((res) => cv.toBlob(res, "image/jpeg", 0.7));
	R.blobType = jBlob?.type ?? null;
	R.blobSize = jBlob?.size ?? 0;
	URL.revokeObjectURL(url);
	R.done = true;
});
input.click();
"##,
        host.clone(),
    );
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["isFileList"], json!(true), "{r}");
    assert_eq!(r["len"], json!(1), "{r}");
    assert_eq!(r["isFile"], json!(true), "{r}");
    assert_eq!(r["name"], json!("cover.png"), "{r}");
    assert_eq!(r["type"], json!("image/png"), "{r}");
    assert!(r["size"].as_u64().unwrap_or(0) > 20, "{r}");
    assert_eq!(r["fakepath"], json!("C:\\fakepath\\cover.png"), "{r}");
    assert_eq!(r["w"], json!(4), "{r}");
    assert_eq!(r["h"], json!(4), "{r}");
    assert_eq!(r["blobType"], json!("image/jpeg"), "{r}");
    assert!(r["blobSize"].as_u64().unwrap_or(0) > 20, "{r}");

    use base64::Engine as _;
    let jpeg_url = r["jpegUrl"].as_str().unwrap();
    assert!(
        jpeg_url.starts_with("data:image/jpeg;base64,"),
        "{jpeg_url}"
    );
    let jpeg_bytes = base64::engine::general_purpose::STANDARD
        .decode(jpeg_url.strip_prefix("data:image/jpeg;base64,").unwrap())
        .unwrap();
    assert!(
        jpeg_bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "JPEG data URL must begin with SOI marker"
    );

    let webp_url = r["webpUrl"].as_str().unwrap();
    assert!(
        webp_url.starts_with("data:image/webp;base64,"),
        "{webp_url}"
    );
    let webp_bytes = base64::engine::general_purpose::STANDARD
        .decode(webp_url.strip_prefix("data:image/webp;base64,").unwrap())
        .unwrap();
    assert!(
        webp_bytes.len() >= 12 && &webp_bytes[0..4] == b"RIFF" && &webp_bytes[8..12] == b"WEBP",
        "WebP data URL must begin with RIFF....WEBP"
    );

    let png_url = r["pngUrl"].as_str().unwrap();
    assert!(png_url.starts_with("data:image/png;base64,"), "{png_url}");

    let _ = std::fs::remove_dir_all(&sample_dir);
    finish(luna, dir);
}

#[test]
fn overflow_hidden_clips_flow_shapes_and_max_content_measures_unconstrained() {
    let badge = VNode {
        id: 801,
        tag: "div".into(),
        style: Style {
            display: Some("inline-flex".into()),
            max_width: Some("100px".into()),
            overflow: Some("hidden".into()),
            white_space: Some("nowrap".into()),
            ..Style::default()
        },
        children: vec![VNode {
            id: 802,
            tag: "div".into(),
            style: Style {
                display: Some("inline-flex".into()),
                width: Some("max-content".into()),
                white_space: Some("nowrap".into()),
                ..Style::default()
            },
            children: vec![VNode {
                id: 803,
                tag: "span".into(),
                text: Some("Electronic, House, Techno, Ambient, Synthwave, Breakbeat".into()),
                ..VNode::default()
            }],
            ..VNode::default()
        }],
        ..VNode::default()
    };
    let overlay = DomOverlay {
        version: 1,
        measure: vec![801, 802],
        injected: vec![Injected {
            anchor: keys::TRACK_CONTENT.into(),
            position: Position::Append,
            nodes: vec![badge],
        }],
        ..DomOverlay::default()
    };

    crate::ui::plugin_dom::test_overlay(Some(overlay));
    crate::ui::plugin_dom::test_viewport([1280.0, 800.0]);
    let ctx = egui::Context::default();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let _ = crate::ui::plugin_dom::test_frame_reset(None);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            },
            |ui| {
                crate::ui::plugin_slots::at(
                    ui,
                    keys::TRACK_CONTENT,
                    Position::Append,
                    egui::pos2(100.0, 100.0),
                    egui::Align2::LEFT_TOP,
                );
            },
        );
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let rects = crate::ui::plugin_dom::test_frame_reset(None).node_rects;
    crate::ui::plugin_dom::test_overlay(None);

    let badge_box = rects
        .iter()
        .find(|(id, _)| *id == 801)
        .map(|(_, r)| *r)
        .expect("badge node_drawn rect");
    let track_box = rects
        .iter()
        .find(|(id, _)| *id == 802)
        .map(|(_, r)| *r)
        .expect("max-content track node_drawn rect");

    assert!(
        badge_box[2] <= 102.0,
        "overflow:hidden max-width:100px badge must stay <= 100px, got {badge_box:?}"
    );
    assert!(
        track_box[2] > 140.0,
        "width:max-content track must measure unconstrained > 140px, got {track_box:?}"
    );
    let badge_right = badge_box[0] + badge_box[2];
    let text_clips: Vec<egui::Rect> = shapes
        .iter()
        .filter(|s| matches!(s.shape, egui::Shape::Text(_)))
        .map(|s| s.clip_rect)
        .collect();
    assert!(!text_clips.is_empty(), "expected painted text shapes");
    for clip in &text_clips {
        assert!(
            clip.right() <= badge_right + 0.5,
            "flow text shape clip_rect must stay inside badge right {badge_right}, got {clip:?}"
        );
    }
}

#[test]
fn inline_slot_caches_width_for_row_title_badge_reservation() {
    let key = keys::row_cell("album:55", 0, "title");
    let badge = VNode {
        id: 850,
        tag: "span".into(),
        style: Style {
            display: Some("inline-flex".into()),
            padding: Some("0 8px".into()),
            ..Style::default()
        },
        text: Some("HiRes".into()),
        ..VNode::default()
    };
    let overlay = DomOverlay {
        version: 1,
        measure: vec![801, 802],
        injected: vec![Injected {
            anchor: key.clone(),
            position: Position::Append,
            nodes: vec![badge],
        }],
        ..DomOverlay::default()
    };

    crate::ui::plugin_dom::test_overlay(Some(overlay.clone()));
    crate::ui::plugin_dom::test_viewport([1280.0, 800.0]);
    let ctx = egui::Context::default();
    for _ in 0..2 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            },
            |ui| {
                let mut row = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_size(
                            egui::pos2(0.0, 0.0),
                            egui::vec2(240.0, 40.0),
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                crate::ui::plugin_slots::inline(&mut row, &key, Position::Append);
            },
        );
        out.textures_delta.clear();
    }
    let w = crate::ui::plugin_slots::inline_width_in(&ctx, &overlay, &key, Position::Append);
    crate::ui::plugin_dom::test_overlay(None);
    assert!(
        w > 30.0 && w < 120.0,
        "inline_width_in must cache rendered badge width for row reservation, got {w}"
    );
}
