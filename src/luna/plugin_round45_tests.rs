//! Plugin round 45: what the API audit against TidaLuna 1.20.2-beta found
//! the generic layer doing differently, each proved with a made-up plugin.

use serde_json::json;

use super::*;

/// A host whose song comes as a DASH stream (a fragmented MP4) and whose
/// folder dialog picks `folder`.
struct DashHost {
    folder: std::path::PathBuf,
}

impl LunaHost for DashHost {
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
            "artists": [{ "id": 1, "name": "Nobody", "type": "MAIN" }],
            "audioQuality": "HI_RES_LOSSLESS",
            "mediaMetadata": { "tags": ["HIRES_LOSSLESS"] },
        }))
    }
    fn artist(&self, id: &str) -> Option<serde_json::Value> {
        Some(json!({ "id": id.parse::<u64>().ok()?, "name": "Nobody" }))
    }
    fn playback_info(&self, id: &str, quality: Option<&str>) -> Option<serde_json::Value> {
        Some(json!({
            "trackId": id.parse::<u64>().ok()?,
            "audioQuality": quality.unwrap_or("HI_RES_LOSSLESS"),
            "manifestMimeType": "application/dash+xml",
            "bitDepth": 24,
            "sampleRate": 96000,
        }))
    }
    fn audio_source(
        &self,
        _plugin: Option<&str>,
        _track: &str,
        _quality: Option<&str>,
    ) -> Result<AudioSource, String> {
        Ok(AudioSource {
            mime: "audio/mp4".into(),
            codec: "flac".into(),
            extension: "m4a".into(),
            parts: AudioParts::Bytes(super::super::mp4::made_up_dash().0),
        })
    }
}

/// A hi-res song (a DASH stream) downloads as Luna downloads it: its
/// `fileExtension` is "m4a" (here always "flac"), and the saved file is a
/// standard MP4 with the song's tags (here the stream's fragments were
/// saved as they came, untagged).
#[test]
fn a_hi_res_download_is_a_tagged_m4a() {
    let base = temp_dir("round45-dash");
    let folder = base.join("Music");
    std::fs::create_dir_all(&folder).unwrap();
    let dir = base.join("luna");
    let host = Arc::new(DashHost {
        folder: folder.clone(),
    });
    let luna = Luna::start(config(&dir), host).unwrap();
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/HiRes.json".into(),
        json!({ "name": "HiRes", "version": "1.0.0", "hash": "h1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/HiRes.mjs".into(),
        br#"var lib = luna?.core?.modules?.["@luna/lib"];
export const unloads = new Set();
const item = await lib.MediaItem.fromId(5);
const ext = await item.fileExtension("HI_RES_LOSSLESS");
await item.download(["/not/picked", `Song-${ext}.m4a`], "HI_RES_LOSSLESS");
"#
        .to_vec(),
    );
    let served = serve(files);
    luna.install(&format!("{served}/HiRes.mjs"));
    let end = Instant::now() + Duration::from_secs(60);
    let question = loop {
        if let Some(q) = luna.pending_permission() {
            break q;
        }
        assert!(Instant::now() < end, "never asked to save the song");
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(15));
    };
    luna.answer_permission(question.id, ProgramChoice::Once);
    let end = Instant::now() + Duration::from_secs(60);
    let file = loop {
        let saved: Vec<PathBuf> = std::fs::read_dir(&folder)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "m4a"))
            .collect();
        if let Some(f) = saved.into_iter().next() {
            break f;
        }
        assert!(Instant::now() < end, "the song was never saved");
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(15));
    };
    assert_eq!(file, folder.join("Song-m4a.m4a"), "fileExtension's answer");
    let f = std::fs::read(&file).unwrap();
    let has = |needle: &[u8]| f.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"moof"), "no fragments left");
    assert!(has(b"\xA9nam"), "a title item");
    assert!(has(b"Made-up song"), "the song's title");
    assert!(has(b"Nobody"), "its artist");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(base);
}

/// A song whose file is already there is not downloaded again, as in
/// TidaLuna (`download` returns when the path exists): the file stays as
/// it was. Here it was downloaded again and written over.
#[test]
fn a_song_already_saved_is_left_as_it_is() {
    let base = temp_dir("round45-kept");
    let folder = base.join("Music");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Kept.m4a"), b"edited by the user").unwrap();
    let dir = base.join("luna");
    let host = Arc::new(DashHost {
        folder: folder.clone(),
    });
    let luna = Luna::start(config(&dir), host).unwrap();
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/Twice.json".into(),
        json!({ "name": "Twice", "version": "1.0.0", "hash": "k1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/Twice.mjs".into(),
        br#"var lib = luna?.core?.modules?.["@luna/lib"];
export const unloads = new Set();
const item = await lib.MediaItem.fromId(5);
await item.download(["/not/picked", "Kept.m4a"], "HI_RES_LOSSLESS");
await item.download(["/not/picked", "New.m4a"], "HI_RES_LOSSLESS");
"#
        .to_vec(),
    );
    let served = serve(files);
    luna.install(&format!("{served}/Twice.mjs"));
    let end = Instant::now() + Duration::from_secs(60);
    while !folder.join("New.m4a").exists() {
        if let Some(q) = luna.pending_permission() {
            luna.answer_permission(q.id, ProgramChoice::Once);
        }
        assert!(Instant::now() < end, "the second song was never saved");
        luna.sync(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(
        std::fs::read(folder.join("Kept.m4a")).unwrap(),
        b"edited by the user"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(base);
}
