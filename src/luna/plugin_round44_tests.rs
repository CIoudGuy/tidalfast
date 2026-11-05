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

/// A host whose song saves as a made-up FLAC, whose folder dialog picks
/// `folder`, and which refuses every request to the web.
struct FlacHost {
    folder: std::path::PathBuf,
}

impl LunaHost for FlacHost {
    fn playback(&self) -> PlaybackSnapshot {
        PlaybackSnapshot::default()
    }
    fn command(&self, _: HostCommand) {}
    fn notify(&self, _plugin: Option<&str>, _level: NotifyLevel, _message: &str) {}
    fn outbound(&self, _plugin: Option<&str>, _request: &NetRequest) -> NetVerdict {
        NetVerdict::Deny("not sent in the test".into())
    }
    fn file_dialog(
        &self,
        _plugin: Option<&str>,
        _: &FileDialogRequest,
    ) -> Option<Vec<std::path::PathBuf>> {
        Some(vec![self.folder.clone()])
    }
    fn track(&self, id: &str) -> Option<serde_json::Value> {
        Some(json!({
            "id": id.parse::<u64>().ok()?,
            "title": "Made-up song",
            "trackNumber": 4,
            "duration": 1,
            "artists": [{ "id": 1, "name": "Nobody", "type": "MAIN" }, { "id": 2, "name": "Someone", "type": "FEATURED" }],
            "audioQuality": "LOSSLESS",
            "mediaMetadata": { "tags": ["LOSSLESS"] },
        }))
    }
    fn artist(&self, id: &str) -> Option<serde_json::Value> {
        let name = if id == "1" { "Nobody" } else { "Someone" };
        Some(json!({ "id": id.parse::<u64>().ok()?, "name": name }))
    }
    fn audio_source(
        &self,
        _plugin: Option<&str>,
        _track: &str,
        _quality: Option<&str>,
    ) -> Result<AudioSource, String> {
        // fLaC, a STREAMINFO, the stream's own Vorbis comment (last), frames.
        let mut f = b"fLaC\0\0\0\x22".to_vec();
        f.extend_from_slice(&[7; 34]);
        let old = b"\0\0\0\0\x01\0\0\0\x09\0\0\0TITLE=Old";
        f.extend_from_slice(&[0x84, 0, 0, old.len() as u8]);
        f.extend_from_slice(old);
        f.extend_from_slice(b"frames");
        Ok(AudioSource {
            mime: "audio/flac".into(),
            codec: "flac".into(),
            extension: "flac".into(),
            parts: AudioParts::Bytes(f),
        })
    }
}

/// `MediaItem.download` writes Luna's tags into the FLAC it saves, as
/// TidaLuna does (`flacTags()` through `flac-stream-tagger`): the file a
/// downloader saved had the stream's own comment, so players showed no
/// title, artists or album for it.
#[test]
fn a_downloaded_flac_carries_the_songs_tags() {
    let base = temp_dir("round44-tags");
    let folder = base.join("Music");
    std::fs::create_dir_all(&folder).unwrap();
    let dir = base.join("luna");
    let host = Arc::new(FlacHost {
        folder: folder.clone(),
    });
    let luna = Luna::start(config(&dir), host).unwrap();
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/Tagged.json".into(),
        json!({ "name": "Tagged", "version": "1.0.0", "hash": "t1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/Tagged.mjs".into(),
        br#"var lib = luna?.core?.modules?.["@luna/lib"];
export const unloads = new Set();
const item = await lib.MediaItem.fromId(5);
await item.download(["/not/picked", "Song.flac"], "LOSSLESS");
"#
        .to_vec(),
    );
    let served = serve(files);
    luna.install(&format!("{served}/Tagged.mjs"));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let question = loop {
        if let Some(q) = luna.pending_permission() {
            break q;
        }
        assert!(
            std::time::Instant::now() < end,
            "never asked to save the song"
        );
        luna.sync(std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(15));
    };
    luna.answer_permission(question.id, ProgramChoice::Once);
    let file = folder.join("Song.flac");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !file.exists() {
        assert!(std::time::Instant::now() < end, "the song was never saved");
        luna.sync(std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let f = std::fs::read(&file).unwrap();
    let text = String::from_utf8_lossy(&f).into_owned();
    for want in [
        "TITLE=Made-up song",
        "TRACKNUMBER=4",
        "ARTIST=Nobody",
        "ARTIST=Someone",
        "ALBUM=Unknown Album",
    ] {
        assert!(text.contains(want), "{want} in {text:?}");
    }
    assert!(!text.contains("TITLE=Old"), "{text:?}");
    assert!(f.ends_with(b"frames"), "the audio is kept");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(base);
}
