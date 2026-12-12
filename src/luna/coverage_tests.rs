//! Behaviour the plugin API shares with TidaLuna's own source, one test per
//! area of `docs/_reference/luna-api-coverage.md`: the lib's content classes
//! with a host that serves tracks, albums and MusicBrainz answers, and the
//! core helpers (tracing, intercepts, search, the settings transfer).

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::compat_tests::{HEADER, results};
use super::*;

/// A small TIDAL catalogue: songs 1 (LOSSLESS) and 2 (HI_RES_LOSSLESS) share
/// an ISRC, 3 is Atmos-only, and MusicBrainz answers from canned JSON.
#[derive(Default)]
pub(super) struct CatalogueHost {
    playback_asks: Mutex<Vec<Option<String>>>,
    pub(super) notes: Mutex<Vec<String>>,
    /// The host commands plugins issued, as `Debug` text.
    pub(super) commands: Mutex<Vec<String>>,
}

fn song(id: u64, isrc: &str, album: u64, tags: &[&str], quality: &str) -> Value {
    json!({
        "id": id, "title": "Song", "version": null, "duration": 200,
        "trackNumber": 3, "volumeNumber": 1, "isrc": isrc, "copyright": "(c) X",
        "replayGain": -6.5, "peak": 0.9, "url": format!("http://www.tidal.com/track/{id}"),
        "audioQuality": quality,
        "audioModes": if tags == ["DOLBY_ATMOS"] { json!(["DOLBY_ATMOS"]) } else { json!(["STEREO"]) },
        "mediaMetadata": { "tags": tags },
        "album": { "id": album, "title": "Album", "cover": "aaaa-bbbb" },
        "artists": [{ "id": 100, "name": "Artist A" }, { "id": 101, "name": "Artist B" }],
        "artist": { "id": 100, "name": "Artist A" },
    })
}

fn only_girl(id: u64, isrc: &str) -> Value {
    let mut t = song(id, isrc, 10, &["LOSSLESS"], "LOSSLESS");
    t["title"] = json!("Only Girl (In The World)");
    t["duration"] = json!(235);
    t
}

/// MusicBrainz's ISRC answer for USUM71023200 (live 2026-10-22, in one of
/// the orders it gives): Pride and Prejudice's chapter 57 and two Only Girl
/// recordings share it.
fn brainz_only_girl(url: &str) -> Option<Value> {
    let chapter = json!({ "id": "chapter57", "title": "Chapter 57", "length": 614000 });
    if url.contains("/isrc/USUM71023200") {
        return Some(json!({ "recordings": [
            chapter,
            { "id": "rnb2012", "title": "Only Girl (In the World)", "length": 230507 },
            { "id": "loud", "title": "Only Girl (In the World)", "length": 235493 },
        ] }));
    }
    if url.contains("/isrc/ISRC5") {
        return Some(json!({ "recordings": [chapter] }));
    }
    let release = |title: &str, track: &str, rec: &str, isrcs: Value| {
        json!({ "releases": [{ "title": title, "text-representation": { "language": "eng" }, "media": [{ "tracks": [{
            "title": track, "artist-credit": [{ "joinphrase": "" }],
            "recording": { "id": rec, "isrcs": isrcs },
        }] }] }] })
    };
    if url.contains("/recording/chapter57") {
        return Some(release(
            "Pride and Prejudice",
            "Chapter 57",
            "chapter57",
            json!(["USUM71023200", "ISRC57"]),
        ));
    }
    if url.contains("/recording/loud") {
        return Some(release(
            "Loud",
            "Only Girl (in the World)",
            "loud",
            json!(["USUM71023200", "USUM71112341"]),
        ));
    }
    if url.contains("/recording/rnb2012") {
        return Some(release(
            "R&B Collection 2012",
            "Only Girl (In the World)",
            "rnb2012",
            json!(["USUM71023200"]),
        ));
    }
    None
}

impl LunaHost for CatalogueHost {
    fn playback(&self) -> PlaybackSnapshot {
        PlaybackSnapshot::default()
    }
    fn command(&self, c: HostCommand) {
        self.commands.lock().unwrap().push(format!("{c:?}"));
    }
    fn track(&self, id: &str) -> Option<Value> {
        match id {
            "1" => Some(song(1, "ISRC1", 10, &["LOSSLESS"], "LOSSLESS")),
            "2" => Some(song(
                2,
                "ISRC1",
                11,
                &["LOSSLESS", "HIRES_LOSSLESS"],
                "HI_RES_LOSSLESS",
            )),
            "3" => Some(song(3, "ISRC3", 10, &["DOLBY_ATMOS"], "HI_RES_LOSSLESS")),
            // Rihanna's "Only Girl (In The World)" from Loud, whose ISRC
            // MusicBrainz also gives an audiobook chapter, and a song whose
            // ISRC MusicBrainz knows only for that chapter.
            "4" => Some(only_girl(4, "USUM71023200")),
            "5" => Some(only_girl(5, "ISRC5")),
            // A song MusicBrainz knows no recording of, on an album TIDAL
            // gives no date: its release date is MusicBrainz's for the
            // album's barcode.
            "6" => Some(song(6, "ISRC6", 12, &["LOSSLESS"], "LOSSLESS")),
            _ => None,
        }
    }
    fn album(&self, id: &str) -> Option<Value> {
        match id {
            "10" => Some(json!({
                "id": 10, "title": "Album Ten", "cover": "aaaa-bbbb", "numberOfTracks": 10,
                "upc": "111", "releaseDate": "2020-05-01", "genre": "Rock",
                "recordLabel": "Label X", "copyright": "(p) Y",
                "artists": [{ "id": 100, "name": "Artist A" }],
                "artist": { "id": 100, "name": "Artist A" },
            })),
            "12" => Some(json!({
                "id": 12, "title": "Album Twelve", "numberOfTracks": 7, "upc": "333",
                "artists": [{ "id": 100, "name": "Artist A" }],
            })),
            // Another UPC, and a track count MusicBrainz's release disagrees with.
            "11" => Some(json!({
                "id": 11, "title": "Album Eleven", "cover": "cccc-dddd",
                "numberOfTracks": 9, "upc": "222", "copyright": "(p) Y",
                "artists": [{ "id": 100, "name": "Artist A" }],
            })),
            _ => None,
        }
    }
    fn artist(&self, id: &str) -> Option<Value> {
        (id == "100" || id == "101")
            .then(|| json!({ "id": id, "name": format!("Artist {id}"), "picture": "p-q" }))
    }
    fn playlist_items(&self, _uuid: &str) -> Vec<Value> {
        (1..=3)
            .map(|i| json!({ "item": { "id": i }, "type": "track" }))
            .collect()
    }
    fn lyrics(&self, _id: &str) -> Option<Value> {
        Some(json!({ "lyrics": "la la", "subtitles": null }))
    }
    fn tracks_by_isrc(&self, isrc: &str) -> Vec<Value> {
        if isrc == "ISRC1" {
            vec![self.track("1").unwrap(), self.track("2").unwrap()]
        } else {
            Vec::new()
        }
    }
    fn playback_info(&self, _id: &str, quality: Option<&str>) -> Option<Value> {
        self.playback_asks
            .lock()
            .unwrap()
            .push(quality.map(str::to_string));
        // A tier TIDAL answers with figures that differ from what the tier
        // fixes, and the codec and bit rate its manifest named.
        if quality == Some("HIGH") {
            return Some(json!({
                "audioQuality": "HIGH", "bitDepth": 16, "sampleRate": 48000,
                "stream": { "mimeType": "audio/mp4", "codec": "aac", "bitrate": 222222, "encrypted": false },
            }));
        }
        // A single FLAC file (BTS): the host asked its size, 951 kb/s over
        // the song's 200 seconds.
        Some(json!({
            "audioQuality": "LOSSLESS", "bitDepth": 16, "sampleRate": 44100,
            "stream": { "mimeType": "audio/flac", "codec": "flac", "encrypted": false, "bytes": 23_775_000 },
        }))
    }
    fn notify(&self, _plugin: Option<&str>, _level: NotifyLevel, message: &str) {
        self.notes.lock().unwrap().push(message.to_string());
    }
    fn outbound(&self, _plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
        let NetRequest::Fetch { url, .. } = request else {
            return NetVerdict::Allow;
        };
        let body = if let Some(b) = brainz_only_girl(url) {
            b
        } else if url.contains("musicbrainz.org/ws/2/isrc/ISRC1") {
            json!({ "recordings": [{ "id": "rec1", "title": "Song", "length": 201000 }] })
        } else if url.contains("musicbrainz.org/ws/2/recording/rec1") {
            json!({ "releases": [{ "text-representation": { "language": "eng" }, "media": [{ "tracks": [{
                "title": "MB Title", "artist-credit": [{ "joinphrase": "" }],
                "recording": { "id": "rec1", "isrcs": ["ISRC1", "ISRC9"], "first-release-date": "2019-01-02" },
            }] }] }] })
        } else if url.contains("barcode:333") {
            json!({ "releases": [{ "id": "rel3", "title": "Album Twelve", "track-count": 7, "date": "2001-02-03" }] })
        } else if url.contains("barcode:111") || url.contains("barcode:222") {
            json!({ "releases": [{ "id": "rel1", "title": "MB Album", "track-count": 10, "barcode": "B1" }] })
        } else {
            return NetVerdict::Respond {
                status: 404,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: b"{}".to_vec(),
            };
        };
        NetVerdict::Respond {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.to_string().into_bytes(),
        }
    }
}

/// Installs `body` as plugin `Compat` on the catalogue host, lets `during`
/// act on the running Luna, and returns the plugin's results once it sets
/// `R.done`.
pub(super) fn run_catalogue(
    body: &str,
    during: impl FnOnce(&Luna, &Path),
) -> (Value, Arc<CatalogueHost>) {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/Compat.json".into(),
        json!({ "name": "Compat", "version": "1.0.0", "hash": "c1" })
            .to_string()
            .into_bytes(),
    );
    files
        .lock()
        .unwrap()
        .insert("/Compat.mjs".into(), format!("{HEADER}{body}").into_bytes());
    let base = serve(files);
    let dir = temp_dir("coverage");
    let host = Arc::new(CatalogueHost::default());
    let luna = Luna::start(config(&dir), host.clone()).unwrap();
    luna.install(&format!("{base}/Compat.mjs"));
    during(&luna, &dir);
    wait_until(&luna, 40, |_| results(&dir)["done"] == json!(true));
    let r = results(&dir);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    (r, host)
}

/// Waits until the plugin has set `R.<key>`.
pub(super) fn wait_for(luna: &Luna, dir: &Path, key: &str) {
    wait_until(luna, 40, |_| results(dir)[key] == json!(true));
}

pub(super) fn tidal_action(luna: &Luna, kind: &str, payload: Value) {
    luna.event(LunaEvent::Action {
        kind: kind.into(),
        payload,
    });
}

/// Luna's `MediaItem.releaseDate()`: TIDAL's date for the song, else its
/// MusicBrainz recording's first release, else the album's date, else the
/// date MusicBrainz gives the album's barcode release, else the song's
/// stream start. The last MusicBrainz step was missing: a song on an album
/// TIDAL gives no date had none (SongReleaseDate showed nothing).
#[test]
fn a_release_date_falls_back_to_the_albums_musicbrainz_release() {
    let (r, _host) = run_catalogue(
        r##"
const { MediaItem } = lib;
const m = await MediaItem.fromId(6);
R.date = await m.releaseDateStr();
R.done = true;
"##,
        |_, _| {},
    );
    assert_eq!(r["date"], json!("2001-02-03"), "{r}");
}

/// TidaLuna's `MediaItem.bestQuality` on anything but a track answers High
/// and says so in the plugin's log (`MediaItem quality called on non-track!`,
/// as the one a plugin that asks a video logs in TIDAL).
#[test]
fn the_best_quality_of_a_video_is_high_and_logged_as_in_luna() {
    let (r, _host) = run_catalogue(
        r##"
const { MediaItem } = lib;
const video = new MediaItem(23794830, { title: "A video" }, "video");
R.video = video.bestQuality.name;
const track = new MediaItem(23794831, { title: "A song", audioQuality: "LOSSLESS" }, "track");
R.track = typeof track.bestQuality.name;
R.ready = true;
await new Promise((r) => setTimeout(r, 600));
R.done = true;
"##,
        |luna, dir| {
            wait_for(luna, dir, "ready");
            std::thread::sleep(Duration::from_millis(300));
            let s = luna.snapshot();
            let p = s.plugins.iter().find(|p| p.name == "Compat").unwrap();
            let logs: Vec<&str> = p.logs.iter().map(|l| l.message.as_str()).collect();
            let warned = logs
                .iter()
                .filter(|l| l.contains("MediaItem quality called on non-track!"))
                .count();
            assert_eq!(warned, 1, "once, for the video only: {logs:?}");
        },
    );
    assert_eq!(r["video"], "High", "{r}");
    assert_eq!(r["track"], "string", "{r}");
}

#[test]
fn content_classes_follow_lunas_source() {
    let (r, host) = run_catalogue(
        r##"
const { MediaItem, Album, TidalApi } = lib;
const m1 = await MediaItem.fromId(1);
// TidaLuna's list of FLAC tags.
R.tags = MediaItem.availableTags.join(",");
// MusicBrainz: the recording for the ISRC, its title, id and other ISRCs.
R.mbTitle = await m1.title();
R.mbId = await m1.brainzId();
const isrcs = []; for await (const i of m1.isrcs()) isrcs.push(i);
R.isrcs = isrcs.join(",");
const t = await m1.flacTags();
R.flac = JSON.stringify({ ...t.tags, lyrics: undefined });
R.flacLyrics = t.tags.lyrics;
R.flacCover = t.coverUrl;
// The best version of a recording: the highest quality with the ISRC.
R.fromIsrc = String((await MediaItem.fromIsrc("ISRC1"))?.id);
R.max = String((await m1.max())?.id);
R.maxOfMax = (await (await MediaItem.fromId(2)).max()) === undefined;
const viaApi = []; for await (const tr of TidalApi.isrc("ISRC1")) viaApi.push([tr.id, tr.attributes.mediaTags.join("+")].join(":"));
R.api = viaApi.join(",");
// Spatial-only: HiRes by TIDAL's own claim, what its playback info says after.
R.spatial = (await MediaItem.fromId(3)).bestQuality.name;
// Albums: the MusicBrainz release counts only with the right track count.
const a10 = await Album.fromId(10), a11 = await Album.fromId(11);
R.albumTitles = [await a10.title(), await a11.title()].join("|");
R.label = [a10.recordLabel ?? "none", a11.recordLabel ?? "none"].join("|");
// A playlist's items are Luna's page object.
const page = await TidalApi.playlistItems("pl");
R.page = [page.items.length, page.totalNumberOfItems, page.offset, page.limit].join(",");
R.done = true;
"##,
        |_, _| {},
    );
    assert_eq!(
        r["tags"],
        "title,trackNumber,discNumber,bpm,year,date,copyright,REPLAYGAIN_TRACK_GAIN,REPLAYGAIN_TRACK_PEAK,comment,isrc,upc,musicbrainz_trackid,musicbrainz_albumid,artist,album,albumArtist,genres,organization,totalTracks,lyrics",
        "{r}"
    );
    assert_eq!(r["mbTitle"], "MB Title", "{r}");
    assert_eq!(r["mbId"], "rec1", "{r}");
    assert_eq!(r["isrcs"], "ISRC1,ISRC9", "{r}");
    let flac: Value = serde_json::from_str(r["flac"].as_str().unwrap_or("{}")).unwrap();
    assert_eq!(flac["title"], "MB Title", "{r}");
    assert_eq!(flac["artist"], json!(["Artist 100", "Artist 101"]), "{r}");
    assert_eq!(flac["albumArtist"], json!(["Artist 100"]), "{r}");
    assert_eq!(flac["trackNumber"], "3", "{r}");
    assert_eq!(flac["discNumber"], "1", "{r}");
    assert_eq!(flac["REPLAYGAIN_TRACK_GAIN"], "-6.5", "{r}");
    assert_eq!(flac["REPLAYGAIN_TRACK_PEAK"], "0.9", "{r}");
    assert_eq!(flac["comment"], "http://www.tidal.com/track/1", "{r}");
    assert_eq!(flac["copyright"], "(c) X", "{r}");
    assert_eq!(flac["isrc"], "ISRC1", "{r}");
    assert_eq!(flac["musicbrainz_trackid"], "rec1", "{r}");
    assert_eq!(flac["musicbrainz_albumid"], "rel1", "{r}");
    assert_eq!(flac["album"], "MB Album", "{r}");
    assert_eq!(flac["upc"], "111", "{r}");
    assert_eq!(flac["genres"], "Rock", "{r}");
    assert_eq!(flac["organization"], "Label X", "{r}");
    assert_eq!(flac["totalTracks"], "10", "{r}");
    assert_eq!(flac["date"], "2020-05-01", "{r}");
    assert_eq!(flac["year"], "2020", "{r}");
    assert_eq!(r["flacLyrics"], "la la", "{r}");
    assert_eq!(
        r["flacCover"], "https://resources.tidal.com/images/aaaa/bbbb/1280x1280.jpg",
        "{r}"
    );
    assert_eq!(r["fromIsrc"], "2", "{r}");
    assert_eq!(r["max"], "2", "{r}");
    assert_eq!(r["maxOfMax"], true, "{r}");
    assert_eq!(r["api"], "1:LOSSLESS,2:LOSSLESS+HIRES_LOSSLESS", "{r}");
    // Atmos-only track 3 asked TIDAL, at the best quality, what it plays as.
    assert_eq!(r["spatial"], "High", "{r}");
    assert!(
        host.playback_asks
            .lock()
            .unwrap()
            .contains(&Some("HI_RES_LOSSLESS".into())),
        "{r}"
    );
    assert_eq!(r["albumTitles"], "MB Album|Album Eleven", "{r}");
    assert_eq!(r["label"], "Label X|none", "{r}");
    assert_eq!(r["page"], "3,3,0,-1", "{r}");
}

/// A user's DiscordRPC status read "Chapter 57 by Rihanna" for Rihanna's
/// "Only Girl (In The World)": MusicBrainz gives its ISRC to an audiobook
/// chapter too, and the title came from whichever recording it listed
/// first. The title, MusicBrainz id and ISRCs are the playing song's.
#[test]
fn a_shared_isrc_keeps_the_songs_own_recording() {
    let (r, _host) = run_catalogue(
        r##"
const { MediaItem } = lib;
const m = await MediaItem.fromId(4);
R.title = await m.title();
R.mbId = await m.brainzId();
const isrcs = []; for await (const i of m.isrcs()) isrcs.push(i);
R.isrcs = isrcs.join(",");
R.flacTitle = (await m.flacTags()).tags.title;
// Only the chapter has the ISRC: TIDAL's own title stays.
const lone = await MediaItem.fromId(5);
R.loneTitle = await lone.title();
R.loneMbId = String(await lone.brainzId());
const loneIsrcs = []; for await (const i of lone.isrcs()) loneIsrcs.push(i);
R.loneIsrcs = loneIsrcs.join(",");
R.done = true;
"##,
        |_, _| {},
    );
    assert_eq!(r["title"], "Only Girl (in the World)", "{r}");
    assert_eq!(r["mbId"], "loud", "{r}");
    assert_eq!(r["isrcs"], "USUM71023200,USUM71112341", "{r}");
    assert_eq!(r["flacTitle"], "Only Girl (in the World)", "{r}");
    assert_eq!(r["loneTitle"], "Only Girl (In The World)", "{r}");
    assert_eq!(r["loneMbId"], "undefined", "{r}");
    assert_eq!(r["loneIsrcs"], "ISRC5", "{r}");
}

#[test]
fn core_helpers_follow_lunas_source() {
    let (r, host) = run_catalogue(
        r##"
const { LunaPlugin, SettingsTransfer, ReactiveStore, Tracer } = core;
// A title with "feat." keeps TIDAL's spelling only when MusicBrainz credits a featured artist.
R.feat = [
	lib.ContentBase.formatTitle("Song (feat. X)", undefined, "Song", [{ joinphrase: " feat. " }]),
	lib.ContentBase.formatTitle("Song (feat. X)", undefined, "Song", [{ joinphrase: " & " }]),
	lib.ContentBase.formatTitle("Song", "Live", "Song", undefined),
].join("|");
// Tracing: a thrown Error carries its context as the cause; data is JSON in messages.
const { trace } = Tracer("[T]");
try { trace.err.withContext("ctx").throw(new Error("boom")); } catch (e) { R.cause = e.cause; }
try { trace.err.throw("bad", { a: 1 }); } catch (e) { R.thrown = e.message; }
trace.msg.warn("note", { b: [2] });
// interceptActionResp: calls for one response type take turns; a failure
// type rejects with ReduxActionError carrying actionType and payload (TidaLuna 1.25).
const { interceptActionResp, ReduxActionError } = lib.redux;
const SUCCESS = "content/LOAD_SINGLE_MEDIA_ITEM_SUCCESS", FAIL = "content/LOAD_SINGLE_MEDIA_ITEM_FAIL";
const both = Promise.all([interceptActionResp(() => {}, null, [SUCCESS], []), interceptActionResp(() => {}, null, [SUCCESS], [])]);
R.ready = true;
R.concurrent = JSON.stringify((await both).map((p) => p.n));
const failing = interceptActionResp(() => {}, null, [SUCCESS], [FAIL]);
R.ready2 = true;
try {
	await failing;
	R.failure = "resolved";
} catch (err) {
	R.failure = JSON.stringify({ isErr: err instanceof ReduxActionError, name: err?.name, actionType: err?.actionType, payload: err?.payload });
}
// ftch rejects as Luna's helper does; the global require has Luna's cache.
await check("ftch", () => core.ftch.json("https://x.test/nothing"));
R.requireCache = globalThis.require.cache === core.modules;
// Node: stream/consumers reads whole streams; inspector (debugging) is refused with a reason.
const n = await native("Compat/consumers.native.ts", `"use strict";
const c = require("stream/consumers");
const chunks = async function* () { yield "ab"; yield "cd"; };
exports.go = async () => [await c.text(chunks()), JSON.stringify(await c.json((async function* () { yield '{"a":1}'; })())), (await c.buffer((async function* () { yield Buffer.from("xyz"); })())).length].join("|");
exports.insp = () => { try { require("inspector").open(); return "opened"; } catch (e) { return e.message; } };`);
R.consumers = await n("go");
R.inspector = await n("insp");
// recursiveSearch reaches a class instance's methods through its prototype.
class Thing { foo() {} }
R.proto = core.recursiveSearch({ inst: new Thing() }, (k) => k === "foo").next().value?.path.join(".");
// getByName prefers the installed copy of a name; dependants must be plugins.
const dupA = await LunaPlugin.fromStorage({ url: "https://fake.test/DupA", package: { name: "Dup" } });
const dupB = await LunaPlugin.fromStorage({ url: "https://fake.test/DupB", package: { name: "Dup" } });
dupB.store.installed = true;
R.byName = LunaPlugin.getByName("Dup") === dupB && LunaPlugin.getByName("Dup") !== dupA;
try { dupB.addDependant({}); R.dep = "accepted"; } catch (e) { R.dep = e.message; }
// migrateBaseUrl (TidaLuna 1.20.2-beta) is there and moves nothing: a
// plugin does not re-point installed plugins at another address.
const keys = Object.keys(LunaPlugin.plugins).sort().join(",");
try { R.migrate = String(await LunaPlugin.migrateBaseUrl("https://fake.test", "https://elsewhere.test")); } catch (e) { R.migrate = e.message; }
R.unmoved = Object.keys(LunaPlugin.plugins).sort().join(",") === keys && dupA.url === "https://fake.test/DupA";
// The settings export: Luna's ExportData.
const data = await SettingsTransfer.dump();
R.dump = [data.version, SettingsTransfer.validate(data), SettingsTransfer.validate({ version: 2, stores: {} }), Object.keys(data.stores).sort().join(","), "Compat.results" in data.stores["@luna/pluginStorage"]].join("|");
await SettingsTransfer.restore({ version: 1, stores: { "@luna/storage": { restored: 1 } } });
R.restored = await ReactiveStore.getStore("@luna/storage").get("restored");
R.done = true;
"##,
        |luna, dir| {
            wait_for(luna, dir, "ready");
            let success = "content/LOAD_SINGLE_MEDIA_ITEM_SUCCESS";
            tidal_action(luna, success, json!({ "n": 1 }));
            std::thread::sleep(Duration::from_millis(600));
            tidal_action(luna, success, json!({ "n": 2 }));
            wait_for(luna, dir, "ready2");
            tidal_action(
                luna,
                "content/LOAD_SINGLE_MEDIA_ITEM_FAIL",
                json!({ "n": 3 }),
            );
        },
    );
    assert_eq!(r["feat"], "Song (feat. X)|Song|Song (Live)", "{r}");
    assert_eq!(r["cause"], "[T] ctx", "{r}");
    assert_eq!(r["thrown"], "[T] bad {\"a\":1}", "{r}");
    assert!(
        host.notes
            .lock()
            .unwrap()
            .contains(&"[T] note {\"b\":[2]}".to_string()),
        "{:?}",
        host.notes.lock().unwrap()
    );
    assert_eq!(r["ftch"], "ERR Status code is 404", "{r}");
    assert_eq!(r["requireCache"], true, "{r}");
    assert_eq!(r["consumers"], "abcd|{\"a\":1}|3", "{r}");
    assert!(
        r["inspector"]
            .as_str()
            .unwrap_or("")
            .contains("not available"),
        "{r}"
    );
    assert_eq!(r["concurrent"], "[1,2]", "{r}");
    assert_eq!(
        r["failure"],
        "{\"isErr\":true,\"name\":\"ReduxActionError\",\"actionType\":\"content/LOAD_SINGLE_MEDIA_ITEM_FAIL\",\"payload\":{\"n\":3}}",
        "{r}"
    );
    assert_eq!(r["proto"], "inst.foo", "{r}");
    assert_eq!(r["byName"], true, "{r}");
    assert_eq!(r["dep"], "Cannot add dependancy to non plugin!", "{r}");
    assert_eq!(r["migrate"], "undefined", "{r}");
    assert_eq!(r["unmoved"], true, "{r}");
    assert_eq!(
        r["dump"], "1|true|false|@luna/pluginStorage,@luna/plugins,@luna/storage|true",
        "{r}"
    );
    assert_eq!(r["restored"], 1, "{r}");
}

#[test]
fn message_boxes_ask_the_user_and_return_the_button() {
    let (r, _host) = run_catalogue(
        r##"
const ui = luna.core.modules["@luna/ui"];
const lnative = luna.core.modules["@luna/lib.native"];
// confirm: { confirmed, reason } from the second button; Esc is a cancel.
const first = ui.confirm({ title: "Delete it?", description: "Really", confirmationText: "Yes", cancellationText: "No" });
R.ready = true;
R.confirm = JSON.stringify(await first);
const second = ui.confirm({ title: "Again?" });
R.ready2 = true;
R.escaped = JSON.stringify(await second);
// Electron's showMessageBox: the response is the index of the button.
const third = lnative.showMessageBox({ title: "Pick", message: "One", detail: "of three", buttons: ["A", "B", "Cancel"], defaultId: 1 });
R.ready3 = true;
R.box = (await third).response;
// A dialog with Esc and no cancel button asks for the first one.
const fourth = lnative.showMessageBox({ message: "Plain", buttons: ["Go", "Stop"] });
R.ready4 = true;
R.plainEsc = (await fourth).response;
// File dialogs are not available: cancelled, and said once in the log.
R.open = JSON.stringify(await lnative.showOpenDialog({}));
R.save = JSON.stringify(await lnative.showSaveDialog({}));
R.done = true;
"##,
        |luna, dir| {
            let next = |luna: &Luna| {
                wait_until(luna, 30, |s| !s.message_boxes.is_empty());
                luna.pending_message_box().unwrap()
            };
            wait_for(luna, dir, "ready");
            let b = next(luna);
            assert_eq!(b.plugin, "Compat");
            assert_eq!(b.title, "Delete it?");
            assert_eq!(b.message, "Really");
            assert_eq!(b.buttons, vec!["No".to_string(), "Yes".to_string()]);
            assert_eq!(b.default_id, 1);
            luna.answer_message_box(b.id, Some(1));
            wait_for(luna, dir, "ready2");
            let b = next(luna);
            assert_eq!(b.buttons, vec!["Cancel".to_string(), "Ok".to_string()]);
            luna.answer_message_box(b.id, None);
            wait_for(luna, dir, "ready3");
            let b = next(luna);
            assert_eq!((b.title.as_str(), b.detail.as_str()), ("Pick", "of three"));
            assert_eq!(b.default_id, 1);
            luna.answer_message_box(b.id, Some(1));
            wait_for(luna, dir, "ready4");
            let b = next(luna);
            // An answer for a box that is gone changes nothing.
            luna.answer_message_box(b.id + 100, Some(0));
            luna.answer_message_box(b.id, None);
        },
    );
    assert_eq!(
        r["confirm"], "{\"confirmed\":true,\"reason\":\"confirm\"}",
        "{r}"
    );
    assert_eq!(
        r["escaped"], "{\"confirmed\":false,\"reason\":\"cancel\"}",
        "{r}"
    );
    assert_eq!(r["box"], 1, "{r}");
    assert_eq!(r["plainEsc"], 0, "{r}");
    assert_eq!(r["open"], "{\"canceled\":true,\"filePaths\":[]}", "{r}");
    assert_eq!(r["save"], "{\"canceled\":true,\"filePath\":\"\"}", "{r}");
}

/// Regression: when a queued track lacks `trackNumber` (e.g. from `LocalTrack`),
/// `MediaItem.brainzItem()` previously defaulted `(null ?? 1) - 1` to index `0`,
/// silently replacing the playing song's title with Track #1 of the album whenever
/// the ISRC lookup missed or MusicBrainz rate-limited it (503). Similarly, when an
/// album release slot at `trackNumber` disagrees with the track's length/title
/// (different edition or disc split), it must keep TIDAL's title rather than showing
/// another song.
#[test]
fn brainz_album_fallback_never_substitutes_wrong_track() {
    struct AlbumMismatchHost;
    impl LunaHost for AlbumMismatchHost {
        fn playback(&self) -> PlaybackSnapshot {
            PlaybackSnapshot::default()
        }
        fn command(&self, _: HostCommand) {}
        fn track(&self, id: &str) -> Option<Value> {
            match id {
                // Queue row without trackNumber/volumeNumber, ISRC misses on MB.
                "501" => Some(json!({
                    "id": 501,
                    "title": "Fifth Song",
                    "version": null,
                    "duration": 215,
                    "trackNumber": null,
                    "volumeNumber": null,
                    "isrc": "MISSING501",
                    "album": { "id": 50, "title": "Whole Album", "cover": "aaaa-bbbb" },
                    "artists": [{ "id": 100, "name": "Artist A" }],
                    "artist": { "id": 100, "name": "Artist A" },
                })),
                // Track with trackNumber=2, but MB release's slot 2 is a 45s skit.
                "502" => Some(json!({
                    "id": 502,
                    "title": "Real Track Two",
                    "version": null,
                    "duration": 240,
                    "trackNumber": 2,
                    "volumeNumber": 1,
                    "isrc": "MISSING502",
                    "album": { "id": 50, "title": "Whole Album", "cover": "aaaa-bbbb" },
                    "artists": [{ "id": 100, "name": "Artist A" }],
                    "artist": { "id": 100, "name": "Artist A" },
                })),
                // Track on disc 2 of a multi-disc recording release.
                "503" => Some(json!({
                    "id": 503,
                    "title": "Disc Two Song",
                    "version": null,
                    "duration": 195,
                    "trackNumber": 1,
                    "volumeNumber": 2,
                    "isrc": "DISC2ISRC",
                    "album": { "id": 50, "title": "Whole Album", "cover": "aaaa-bbbb" },
                    "artists": [{ "id": 100, "name": "Artist A" }],
                    "artist": { "id": 100, "name": "Artist A" },
                })),
                _ => None,
            }
        }
        fn album(&self, id: &str) -> Option<Value> {
            (id == "50").then(|| {
                json!({
                    "id": 50,
                    "title": "Whole Album",
                    "numberOfTracks": 5,
                    "upc": "555",
                    "artists": [{ "id": 100, "name": "Artist A" }],
                    "artist": { "id": 100, "name": "Artist A" },
                })
            })
        }
        fn outbound(&self, _plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
            let NetRequest::Fetch { url, .. } = request else {
                return NetVerdict::Allow;
            };
            let body = if url.contains("barcode:555") {
                json!({ "releases": [{ "id": "rel50", "title": "Whole Album", "track-count": 5, "barcode": "555" }] })
            } else if url.contains("release/rel50") {
                json!({
                    "id": "rel50",
                    "text-representation": { "language": "eng" },
                    "media": [{
                        "position": 1,
                        "tracks": [
                            { "title": "Track One Opener", "length": 180000, "recording": { "id": "r1", "title": "Track One Opener", "length": 180000 } },
                            { "title": "Bonus Skit", "length": 45000, "recording": { "id": "r2", "title": "Bonus Skit", "length": 45000 } },
                            { "title": "Third Song", "length": 200000, "recording": { "id": "r3", "title": "Third Song", "length": 200000 } },
                            { "title": "Fourth Song", "length": 210000, "recording": { "id": "r4", "title": "Fourth Song", "length": 210000 } },
                            { "title": "Fifth Song", "length": 215000, "recording": { "id": "r5", "title": "Fifth Song", "length": 215000 } },
                        ]
                    }]
                })
            } else if url.contains("isrc/DISC2ISRC") {
                json!({ "recordings": [{ "id": "rec503", "title": "Disc Two Song", "length": 195000 }] })
            } else if url.contains("recording/rec503") {
                json!({
                    "releases": [{
                        "text-representation": { "language": "eng" },
                        "media": [
                            { "position": 1 },
                            { "position": 2, "tracks": [{
                                "title": "Disc Two Song (MB)",
                                "length": 195000,
                                "artist-credit": [{ "joinphrase": "" }],
                                "recording": { "id": "rec503", "isrcs": ["DISC2ISRC"] },
                            }] }
                        ]
                    }]
                })
            } else {
                return NetVerdict::Respond {
                    status: 503,
                    headers: vec![("Content-Type".into(), "application/json".into())],
                    body: b"{}".to_vec(),
                };
            };
            NetVerdict::Respond {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: body.to_string().into_bytes(),
            }
        }
    }

    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/BrainzFallback.json".into(),
        json!({ "name": "BrainzFallback", "version": "1.0.0", "hash": "bf1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/BrainzFallback.mjs".into(),
        format!(
            "{HEADER}{}",
            r##"
const { MediaItem } = lib;
const m501 = await MediaItem.fromId(501);
const m502 = await MediaItem.fromId(502);
const m503 = await MediaItem.fromId(503);
R.t501 = await m501.title();
R.b501 = (await m501.brainzItem()) ?? null;
R.t502 = await m502.title();
R.b502 = (await m502.brainzItem()) ?? null;
R.t503 = await m503.title();
R.done = true;
"##
        )
        .into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("brainz-fallback");
    let luna = Luna::start(config(&dir), Arc::new(AlbumMismatchHost)).unwrap();
    luna.install(&format!("{base}/BrainzFallback.mjs"));
    wait_until(&luna, 40, |_| results(&dir)["done"] == json!(true));
    let r = results(&dir);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r["t501"], json!("Fifth Song"), "{r}");
    assert_eq!(r["b501"], Value::Null, "{r}");
    assert_eq!(r["t502"], json!("Real Track Two"), "{r}");
    assert_eq!(r["b502"], Value::Null, "{r}");
    assert_eq!(r["t503"], json!("Disc Two Song (MB)"), "{r}");
}

/// Regression: `MediaItem.onMediaTransition` awaits `MediaItem.fromPlaybackContext()`,
/// which can hit the network for an uncached track while a newer transition resolves
/// immediately from the store. Without a sequence guard, the older track emits AFTER
/// the newer track and overwrites plugins like DiscordRPC with the previous song.
#[test]
fn on_media_transition_drops_stale_resolution_after_newer_track() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct RaceHost {
        snap: Mutex<PlaybackSnapshot>,
        slow_started: AtomicBool,
        release_slow: AtomicBool,
    }
    impl LunaHost for RaceHost {
        fn playback(&self) -> PlaybackSnapshot {
            self.snap.lock().unwrap().clone()
        }
        fn command(&self, _: HostCommand) {}
        fn track(&self, id: &str) -> Option<Value> {
            if id == "701" {
                self.slow_started.store(true, Ordering::Release);
                while !self.release_slow.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                return Some(json!({
                    "id": 701,
                    "title": "Slow First Song",
                    "duration": 180,
                    "artists": [{ "id": 1, "name": "Artist 1" }],
                }));
            }
            if id == "702" {
                return Some(json!({
                    "id": 702,
                    "title": "Fast Second Song",
                    "duration": 190,
                    "artists": [{ "id": 2, "name": "Artist 2" }],
                }));
            }
            None
        }
    }

    let host = Arc::new(RaceHost {
        snap: Mutex::new(PlaybackSnapshot::default()),
        slow_started: AtomicBool::new(false),
        release_slow: AtomicBool::new(false),
    });
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/TransitionRace.json".into(),
        json!({ "name": "TransitionRace", "version": "1.0.0", "hash": "tr1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/TransitionRace.mjs".into(),
        format!(
            "{HEADER}{}",
            r##"
const { MediaItem } = lib;
const seen = [];
MediaItem.onMediaTransition(unloads, (m) => {
    seen.push(`${m.id}:${m.tidalItem.title}`);
    R.seen = [...seen];
});
R.ready = true;
"##
        )
        .into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("transition-race");
    let luna = Luna::start(config(&dir), host.clone()).unwrap();
    luna.install(&format!("{base}/TransitionRace.mjs"));
    wait_for(&luna, &dir, "ready");

    // Track 701 starts (not in known_items -> awaits slow host.track("701")).
    {
        let mut s = host.snap.lock().unwrap();
        s.queue = Arc::new(vec![QueueEntry {
            id: "701".into(),
            uid: "701:0".into(),
            kind: "track".into(),
        }]);
        s.current_index = Some(0);
    }
    luna.event(LunaEvent::TrackChanged { id: "701".into() });
    wait_until(&luna, 40, |_| host.slow_started.load(Ordering::Acquire));

    // Before 701's host.track finishes, playback moves to 702 (already in known_items -> resolves immediately).
    {
        let mut s = host.snap.lock().unwrap();
        s.queue = Arc::new(vec![QueueEntry {
            id: "702".into(),
            uid: "702:0".into(),
            kind: "track".into(),
        }]);
        s.current_index = Some(0);
        s.current_item = Some(json!({
            "id": 702,
            "title": "Fast Second Song",
            "duration": 190,
            "artists": [{ "id": 2, "name": "Artist 2" }],
        }));
    }
    luna.event(LunaEvent::TrackChanged { id: "702".into() });
    wait_until(&luna, 40, |_| {
        results(&dir)["seen"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    });

    // Now let slow 701 finish and pump the runtime.
    host.release_slow.store(true, Ordering::Release);
    std::thread::sleep(Duration::from_millis(200));
    luna.sync(Duration::from_secs(5));
    let r = results(&dir);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r["seen"], json!(["702:Fast Second Song"]), "{r}");
}

/// Regression: if a `MediaItem` is first created from a stripped queue row
/// (missing `trackNumber`, `volumeNumber`, `isrc`, `audioQuality`), later richer
/// metadata arriving in `content.mediaItems` must refresh those missing fields
/// instead of leaving the cached `MediaItem` permanently stripped.
#[test]
fn media_item_from_id_refreshes_missing_fields_from_store() {
    struct RefreshHost {
        snap: Mutex<PlaybackSnapshot>,
    }
    impl LunaHost for RefreshHost {
        fn playback(&self) -> PlaybackSnapshot {
            self.snap.lock().unwrap().clone()
        }
        fn command(&self, _: HostCommand) {}
    }

    let initial_item = json!({
        "id": 801,
        "title": "Queued Song",
        "duration": 200,
        "trackNumber": null,
        "volumeNumber": null,
        "isrc": null,
        "audioQuality": null,
        "mediaMetadata": { "tags": [] },
        "artists": [{ "id": 1, "name": "Artist 1" }],
    });
    let host = Arc::new(RefreshHost {
        snap: Mutex::new(PlaybackSnapshot {
            queue: Arc::new(vec![QueueEntry {
                id: "801".into(),
                uid: "801:0".into(),
                kind: "track".into(),
            }]),
            current_index: Some(0),
            current_item: Some(initial_item),
            ..Default::default()
        }),
    });
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/RefreshItem.json".into(),
        json!({ "name": "RefreshItem", "version": "1.0.0", "hash": "ri1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/RefreshItem.mjs".into(),
        format!(
            "{HEADER}{}",
            r##"
const { MediaItem, redux } = lib;
const first = await MediaItem.fromId(801);
R.beforeTrackNum = first.tidalItem.trackNumber ?? null;
R.beforeIsrc = first.tidalItem.isrc ?? null;
R.step1 = true;
redux.intercept("playbackControls/SET_PLAYBACK_STATE", unloads, async () => {
    const second = await MediaItem.fromId(801);
    R.sameInstance = second === first;
    R.afterTrackNum = second.tidalItem.trackNumber ?? null;
    R.afterVolNum = second.tidalItem.volumeNumber ?? null;
    R.afterIsrc = second.tidalItem.isrc ?? null;
    R.afterQuality = second.tidalItem.audioQuality ?? null;
    R.done = true;
});
"##
        )
        .into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("refresh-item");
    let luna = Luna::start(config(&dir), host.clone()).unwrap();
    luna.install(&format!("{base}/RefreshItem.mjs"));
    wait_for(&luna, &dir, "step1");

    {
        let mut s = host.snap.lock().unwrap();
        s.current_item = Some(json!({
            "id": 801,
            "title": "Queued Song",
            "duration": 200,
            "trackNumber": 4,
            "volumeNumber": 1,
            "isrc": "USXYZ2600004",
            "audioQuality": "HI_RES_LOSSLESS",
            "mediaMetadata": { "tags": ["LOSSLESS", "HIRES_LOSSLESS"] },
            "artists": [{ "id": 1, "name": "Artist 1" }],
        }));
    }
    luna.event(LunaEvent::PlaybackState(PlaybackState::Playing));
    wait_until(&luna, 40, |_| results(&dir)["done"] == json!(true));
    let r = results(&dir);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(r["beforeTrackNum"], Value::Null, "{r}");
    assert_eq!(r["beforeIsrc"], Value::Null, "{r}");
    assert_eq!(r["sameInstance"], json!(true), "{r}");
    assert_eq!(r["afterTrackNum"], json!(4), "{r}");
    assert_eq!(r["afterVolNum"], json!(1), "{r}");
    assert_eq!(r["afterIsrc"], json!("USXYZ2600004"), "{r}");
    assert_eq!(r["afterQuality"], json!("HI_RES_LOSSLESS"), "{r}");
}
