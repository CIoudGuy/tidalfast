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

/// Two separate Luna runtimes opening file dialogs at the exact same time
/// must not cancel each other's dialog.
#[test]
fn separate_runtimes_do_not_cancel_each_others_file_dialogs() {
    struct SyncDialogHost {
        inner: DashHost,
        gate: Arc<(std::sync::Mutex<usize>, std::sync::Condvar)>,
    }

    impl LunaHost for SyncDialogHost {
        fn playback(&self) -> PlaybackSnapshot {
            self.inner.playback()
        }
        fn command(&self, cmd: HostCommand) {
            self.inner.command(cmd);
        }
        fn notify(&self, plugin: Option<&str>, level: NotifyLevel, message: &str) {
            self.inner.notify(plugin, level, message);
        }
        fn outbound(&self, plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
            self.inner.outbound(plugin, request)
        }
        fn file_dialog(
            &self,
            plugin: Option<&str>,
            req: &FileDialogRequest,
        ) -> Option<Vec<std::path::PathBuf>> {
            let (lock, cv) = &*self.gate;
            let mut n = lock.lock().unwrap();
            *n += 1;
            if *n >= 2 {
                cv.notify_all();
            } else {
                let _ = cv.wait_timeout_while(n, Duration::from_secs(5), |c| *c < 2);
            }
            self.inner.file_dialog(plugin, req)
        }
        fn track(&self, id: &str) -> Option<serde_json::Value> {
            self.inner.track(id)
        }
        fn artist(&self, id: &str) -> Option<serde_json::Value> {
            self.inner.artist(id)
        }
        fn playback_info(&self, id: &str, quality: Option<&str>) -> Option<serde_json::Value> {
            self.inner.playback_info(id, quality)
        }
        fn audio_source(
            &self,
            plugin: Option<&str>,
            track: &str,
            quality: Option<&str>,
        ) -> Result<AudioSource, String> {
            self.inner.audio_source(plugin, track, quality)
        }
    }

    let gate = Arc::new((std::sync::Mutex::new(0usize), std::sync::Condvar::new()));
    let base_a = temp_dir("round45-sync-a");
    let base_b = temp_dir("round45-sync-b");
    let folder_a = base_a.join("Music");
    let folder_b = base_b.join("Music");
    std::fs::create_dir_all(&folder_a).unwrap();
    std::fs::create_dir_all(&folder_b).unwrap();

    let host_a = Arc::new(SyncDialogHost {
        inner: DashHost {
            folder: folder_a.clone(),
        },
        gate: gate.clone(),
    });
    let host_b = Arc::new(SyncDialogHost {
        inner: DashHost {
            folder: folder_b.clone(),
        },
        gate: gate.clone(),
    });
    let luna_a = Luna::start(config(&base_a.join("luna")), host_a).unwrap();
    let luna_b = Luna::start(config(&base_b.join("luna")), host_b).unwrap();

    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/SaveOne.json".into(),
        json!({ "name": "SaveOne", "version": "1.0.0", "hash": "s1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/SaveOne.mjs".into(),
        br#"var lib = luna?.core?.modules?.["@luna/lib"];
export const unloads = new Set();
const item = await lib.MediaItem.fromId(5);
await item.download(["/not/picked", "Song.m4a"], "HI_RES_LOSSLESS");
"#
        .to_vec(),
    );
    let served = serve(files);
    luna_a.install(&format!("{served}/SaveOne.mjs"));
    luna_b.install(&format!("{served}/SaveOne.mjs"));

    let end = Instant::now() + Duration::from_secs(30);
    while !(folder_a.join("Song.m4a").exists() && folder_b.join("Song.m4a").exists()) {
        for luna in [&luna_a, &luna_b] {
            if let Some(q) = luna.pending_permission() {
                luna.answer_permission(q.id, ProgramChoice::Once);
            }
            luna.sync(Duration::from_secs(5));
        }
        assert!(
            Instant::now() < end,
            "both runtimes should save their song concurrently (entered={})",
            *gate.0.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(*gate.0.lock().unwrap(), 2);
    luna_a.shutdown();
    luna_b.shutdown();
    let _ = std::fs::remove_dir_all(base_a);
    let _ = std::fs::remove_dir_all(base_b);
}
