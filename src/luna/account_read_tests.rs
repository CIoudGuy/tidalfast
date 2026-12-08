//! What a plugin reads as the signed-in account, through the real app host
//! and client against a made-up TIDAL on this computer: a stream's format
//! for any plugin, its manifest only behind the save-audio permission.
//! Nothing here touches TIDAL.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use super::*;
use crate::api::{NetActivity, TidalClient};
use crate::auth::tidal::TidalTokens;
use crate::auth::tidal::tests::{FakeRefresher, grant};
use crate::backend::TidalAccess;
use crate::plugins::luna_host::AppHost;

/// In the made-up manifest's address, the one thing a plugin must not read.
const ADDRESS: &str = "made-up-stream-address.flac";

/// What the made-up TIDAL answers for a song's or video's playback.
fn playback_answer(base: &str) -> String {
    let manifest = json!({
        "mimeType": "audio/flac",
        "codecs": "flac",
        "encryptionType": "NONE",
        "urls": [format!("{base}/{ADDRESS}")],
    });
    json!({
        "trackId": 7,
        "assetPresentation": "FULL",
        "audioMode": "STEREO",
        "audioQuality": "LOSSLESS",
        "manifestMimeType": "application/vnd.tidal.bts",
        "manifestHash": "made-up-hash",
        "manifest": base64::engine::general_purpose::STANDARD.encode(manifest.to_string()),
        "licenseSecurityToken": "made-up-license-token",
        "urls": [format!("{base}/{ADDRESS}")],
        "url": format!("{base}/{ADDRESS}"),
        "codec": "FLAC",
        "bitDepth": 16,
        "sampleRate": 44100,
        "albumReplayGain": -7.5,
    })
    .to_string()
}

/// A made-up TIDAL: its address and the requests it was sent, as
/// `<path and query> <sign-in>` lines.
fn made_up_tidal() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let (address, record) = (base.clone(), seen.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (address, record) = (address.clone(), record.clone());
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut buf = [0u8; 2048];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head);
                let target = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let sign_in = head
                    .lines()
                    .find_map(|l| {
                        let l = l.to_ascii_lowercase();
                        l.strip_prefix("authorization: ").map(str::to_string)
                    })
                    .unwrap_or_default();
                record.lock().unwrap().push(format!("{target} {sign_in}"));
                let path = target.split('?').next().unwrap_or("").to_ascii_lowercase();
                let decoded = percent_encoding::percent_decode_str(&path)
                    .decode_utf8_lossy()
                    .into_owned();
                let (status, body) = if decoded.contains(ADDRESS) {
                    ("200 OK", "made-up audio".to_string())
                } else if decoded.contains("/tracks/")
                    && (decoded.contains("playback")
                        || decoded.contains("url")
                        || decoded.contains("manifest"))
                    || decoded.contains("/videos/")
                {
                    ("200 OK", playback_answer(&address))
                } else if decoded == "/home/feed/static" {
                    ("200 OK", json!({ "page": { "modules": [] } }).to_string())
                } else {
                    ("404 Not Found", "{}".to_string())
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    (base, seen)
}

/// The app's real host, signed in to the made-up TIDAL at `base`.
fn app_host(base: &str) -> (Arc<AppHost>, tokio::runtime::Runtime) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let client = TidalClient::with_bases(http, Arc::new(NetActivity::default()), base, base, base);
    let refresher = Arc::new(FakeRefresher {
        calls: AtomicUsize::new(0),
        fail: false,
    });
    let far = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    client.set_tokens(Some(TidalTokens::new(
        grant("app-session", far),
        refresher,
        None,
    )));
    let gate = crate::runtime_gate::RuntimeGate::new(runtime.handle().clone());
    let access = TidalAccess::for_tests(client, gate);
    (Arc::new(AppHost::new(Some(access), None)), runtime)
}

/// Installs plugin `name`, `body` after the shared header.
fn start(name: &str, body: &str, host: Arc<AppHost>) -> (Luna, PathBuf) {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/Compat.json".into(),
        json!({ "name": name, "version": "1.0.0", "hash": "c1" })
            .to_string()
            .into_bytes(),
    );
    files
        .lock()
        .unwrap()
        .insert("/Compat.mjs".into(), format!("{HEADER}{body}").into_bytes());
    let base = serve(files);
    let dir = temp_dir("account-read");
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.install(&format!("{base}/Compat.mjs"));
    (luna, dir)
}

fn question(luna: &Luna) -> PermissionRequest {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(r) = luna.pending_permission() {
            return r;
        }
        assert!(Instant::now() < end, "no question was asked");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Every read of a playback answer a plugin might spell: songs and videos,
/// the legacy addresses, any host of the API, and spellings a server reads
/// as the same path.
const STREAM_READS: &str = r#"
const reads = [
	"https://desktop.tidal.com/v1/tracks/7/playbackinfo?audioquality=LOSSLESS&playbackmode=STREAM&assetpresentation=FULL",
	"https://api.tidal.com/v1/tracks/7/playbackinfopostpaywall?audioquality=LOSSLESS&playbackmode=STREAM&assetpresentation=FULL",
	"https://listen.tidal.com/v1/tracks/7/urlpostpaywall?urlusagemode=STREAM&audioquality=LOSSLESS&assetpresentation=FULL",
	"https://api.tidal.com/v1/tracks/7/streamurl?soundQuality=LOSSLESS",
	"https://api.tidal.com/v1/tracks/7/offlineurl?soundQuality=LOSSLESS",
	"https://api.tidal.com/v1/videos/7/playbackinfo?videoquality=HIGH&playbackmode=STREAM&assetpresentation=FULL",
	"https://api.tidal.com/v1/videos/7/playbackinfopostpaywall?videoquality=HIGH&playbackmode=STREAM&assetpresentation=FULL",
	"https://api.tidal.com/v1/videos/7/urlpostpaywall?urlusagemode=STREAM&videoquality=HIGH&assetpresentation=FULL",
	"https://api.tidal.com/v1/tracks/7/PlaybackInfo?audioquality=LOSSLESS",
	"https://api.tidal.com/v1/tracks/7/playback%69nfo?audioquality=LOSSLESS",
	"https://api.tidal.com/v1/tracks//7/playbackinfo/?audioquality=LOSSLESS",
];
const auth = await lib.TidalApi.getAuthHeaders();
const readAll = () => Promise.all(reads.map((url) => fetch(url, { headers: auth }).then(async (r) => ({ url, status: r.status, text: await r.text() }), (e) => ({ url, status: 0, text: String(e?.message ?? e) }))));
"#;

/// The hole found in plugin round 28: the placeholder sign-in reached a
/// song's manifest through the app, with no permission. Any plugin keeps
/// the format.
#[test]
fn a_plugin_without_the_save_audio_permission_reads_the_format_not_the_stream() {
    let (base, seen) = made_up_tidal();
    let (host, _runtime) = app_host(&base);
    let body = format!(
        "{STREAM_READS}\nR.reads = await readAll();\nR.info = await lib.TidalApi.playbackInfo(7, \"LOSSLESS\");\nR.done = true;\n"
    );
    let (luna, dir) = start("AnyPlugin", &body, host);
    wait_until(&luna, 30, |_| results(&dir)["done"] == json!(true));
    assert!(luna.pending_permission().is_none(), "nothing is asked");
    let results = results(&dir);
    let reads = results["reads"].as_array().unwrap();
    assert_eq!(reads.len(), 11);
    let seen = seen.lock().unwrap().clone();
    let calls: Vec<&String> = seen.iter().filter(|l| !l.contains(ADDRESS)).collect();
    assert!(calls.len() >= 11, "each went to TIDAL: {seen:?}");
    assert!(
        calls.iter().all(|l| l.ends_with("bearer app-session")),
        "with the app's session: {seen:?}"
    );
    // TidalApi.playbackInfo keeps to the same fields.
    let info = &results["info"];
    assert_eq!(info["audioQuality"], "LOSSLESS", "{info}");
    assert_eq!(info["stream"]["codec"], "flac", "{info}");
    for key in ["manifest", "manifestHash", "licenseSecurityToken", "urls"] {
        assert!(info.get(key).is_none(), "{key} in {info}");
    }
    for read in reads {
        let url = &read["url"];
        assert_eq!(read["status"], 200, "{read}");
        let text = read["text"].as_str().unwrap();
        assert!(
            !text.contains(ADDRESS) && !text.contains("made-up-license-token"),
            "{url}: {text}"
        );
        let answer: Value = serde_json::from_str(text).unwrap();
        for key in ["manifest", "manifestHash", "urls", "url"] {
            assert!(answer.get(key).is_none(), "{url}: {key} in {text}");
        }
        // What a plugin reads for a song's quality.
        assert_eq!(answer["audioQuality"], "LOSSLESS", "{url}");
        assert_eq!(answer["bitDepth"], 16, "{url}");
        assert_eq!(answer["sampleRate"], 44100, "{url}");
        assert_eq!(answer["codec"], "FLAC", "{url}");
        assert_eq!(answer["stream"]["codec"], "flac", "{url}");
        assert_eq!(
            answer["manifestMimeType"], "application/vnd.tidal.bts",
            "{url}"
        );
    }
}

/// With the permission the read is what it always was.
#[test]
fn a_plugin_allowed_to_save_audio_reads_the_manifest_as_before() {
    let (base, _seen) = made_up_tidal();
    let (host, _runtime) = app_host(&base);
    let body = format!(
        r#"{STREAM_READS}
const n = await native("Compat/audio.native.ts", `"use strict";
const {{ fetchMediaItemStream }} = require("@luna/lib.native");
exports.read = async () => {{
	const s = await fetchMediaItemStream({{ trackId: 7, audioQuality: "LOSSLESS" }});
	return await new Promise((res, rej) => {{ let n = 0; s.on("data", (c) => (n += c.length)); s.on("end", () => res(n)); s.on("error", rej); }});
}};`);
R.before = (await readAll())[0].text;
R.stream = await n("read").catch((e) => "ERR " + (e?.message ?? e));
R.after = (await readAll())[0].text;
R.done = true;
"#
    );
    let (luna, dir) = start("Saver", &body, host);
    let q = question(&luna);
    assert_eq!(q.access, Access::SaveAudio);
    luna.answer_permission(q.id, ProgramChoice::Once);
    wait_until(&luna, 30, |_| results(&dir)["done"] == json!(true));
    let results = results(&dir);
    let before: Value = serde_json::from_str(results["before"].as_str().unwrap()).unwrap();
    assert!(before.get("manifest").is_none(), "{results}");
    let after: Value = serde_json::from_str(results["after"].as_str().unwrap()).unwrap();
    assert!(after["manifest"].is_string(), "{results}");
    assert_eq!(after["manifestHash"], "made-up-hash", "{results}");
    assert_eq!(after["audioQuality"], "LOSSLESS", "{results}");
}

/// Home's feed opens with the permission for TIDAL's official API, for any
/// plugin: the same question, nothing sent before the answer, and the app's
/// session goes out while the plugin keeps its placeholder.
#[test]
fn a_plugin_reads_homes_feed_only_with_the_official_api_permission() {
    let (base, seen) = made_up_tidal();
    let (host, _runtime) = app_host(&base);
    let body = r#"
R.n = (R.n ?? 0) + 1;
const run = R.n;
const auth = await lib.TidalApi.getAuthHeaders();
R["feed" + run] = await fetch("https://api.tidal.com/v2/home/feed/static?deviceType=BROWSER&platform=WEB&locale=en_US", { headers: auth })
	.then(async (r) => r.status + " " + (await r.text()), (e) => "ERR " + (e?.message ?? e));
R.done = run;
"#;
    let (luna, dir) = start("AnyPlugin", body, host);
    let q = question(&luna);
    assert_eq!(
        (q.plugin.as_str(), &q.access),
        ("AnyPlugin", &Access::OpenApi)
    );
    luna.answer_permission(q.id, ProgramChoice::Deny);
    wait_until(&luna, 30, |_| results(&dir)["done"] == json!(1));
    let first = results(&dir);
    assert!(
        first["feed1"].as_str().unwrap().contains("did not allow"),
        "{first}"
    );
    assert!(seen.lock().unwrap().is_empty(), "denied: nothing was sent");
    luna.reload("AnyPlugin");
    let q = question(&luna);
    assert_eq!(q.access, Access::OpenApi);
    luna.answer_permission(q.id, ProgramChoice::Once);
    wait_until(&luna, 30, |_| results(&dir)["done"] == json!(2));
    let second = results(&dir);
    assert_eq!(
        second["feed2"], r#"200 {"page":{"modules":[]}}"#,
        "{second}"
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].starts_with("/home/feed/static?"), "{seen:?}");
    assert!(seen[0].contains("deviceType=BROWSER"), "{seen:?}");
    assert!(seen[0].ends_with("bearer app-session"), "{seen:?}");
}

/// Real `AppHost` BTS-to-DASH end-to-end: TIDAL answers a desktop AAC
/// `playbackinfo` request with a progressive `audio/mp4` BTS manifest (as PKCE
/// and Device sign-in clients receive). Without `SaveAudio`, only the format
/// leaves. With `SaveAudio`, `AppHost::stream_read` fragments the progressive
/// MP4 into in-memory CMAF DASH segments and answers `application/dash+xml`;
/// a Worker parses `init.mp4` + `seg-N.m4s` through its own isolated `fetch`
/// (unaffected by another plugin wrapping `window.fetch`) and decodes real AAC
/// frames with `AudioDecoder`. Another plugin, or the same plugin after
/// revoking `SaveAudio`, gets 403 on the synthetic segment URL; unknown tokens
/// get 404. Also verifies `requestAnimationFrame` passes a `performance.now()`
/// timestamp rather than epoch `Date.now()`.
#[test]
fn desktop_bts_aac_playbackinfo_synthesises_cmaf_dash_for_permitted_worker_only() {
    // Convert the real AAC fixture into a progressive MP4 (no `moof` boxes).
    let prog_dir = temp_dir("bts-aac-prog");
    std::fs::create_dir_all(&prog_dir).unwrap();
    let prog_path = prog_dir.join("track.m4a");
    std::fs::write(
        &prog_path,
        include_bytes!("../tidal_engine/fixtures/he-aac.mp4"),
    )
    .unwrap();
    super::mp4::finalize_dash(&prog_path, None).unwrap();
    let progressive_mp4 = Arc::new(std::fs::read(&prog_path).unwrap());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let base_srv = base.clone();
    let mp4_srv = Arc::clone(&progressive_mp4);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (base_srv, mp4_srv) = (base_srv.clone(), Arc::clone(&mp4_srv));
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut buf = [0u8; 2048];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head);
                let target = head.split_whitespace().nth(1).unwrap_or("");
                let path = target.split('?').next().unwrap_or("");
                if path == "/stream.mp4" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/mp4\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                        mp4_srv.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&mp4_srv);
                } else if path.contains("/tracks/99/playbackinfo") {
                    let bts = json!({
                        "mimeType": "audio/mp4",
                        "codecs": "mp4a.40.5",
                        "encryptionType": "NONE",
                        "urls": [format!("{base_srv}/stream.mp4")],
                    });
                    let body = json!({
                        "trackId": 99,
                        "assetPresentation": "FULL",
                        "audioMode": "STEREO",
                        "audioQuality": "HIGH",
                        "manifestMimeType": "application/vnd.tidal.bts",
                        "manifestHash": "aac-bts-hash",
                        "manifest": base64::engine::general_purpose::STANDARD.encode(bts.to_string()),
                        "albumReplayGain": -6.0,
                    })
                    .to_string();
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes());
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}",
                    );
                }
            });
        }
    });

    let (host, _runtime) = app_host(&base);
    let files: Files = Arc::default();
    let wrapper_js = format!(
        r#"{HEADER}
let wrappedCalls = 0;
const origFetch = window.fetch;
window.fetch = function(...args) {{
	wrappedCalls++;
	return origFetch.apply(this, args);
}};
window.__wrapperApi = {{
	calls: () => wrappedCalls,
	steal: async (url) => (await fetch(url)).status,
}};
"#
    );
    let bloom_js = format!(
        r#"{HEADER}
try {{
	// Verify requestAnimationFrame passes a performance.now() timestamp.
	const rafBefore = performance.now();
	const rafTs = await new Promise((res) => requestAnimationFrame(res));
	const rafAfter = performance.now();
	R.rafDeltaOk = rafTs >= rafBefore - 1 && rafTs <= rafAfter + 50 && rafTs < 1e11;

	const url = "https://desktop.tidal.com/v1/tracks/99/playbackinfo?audioquality=HIGH&playbackmode=STREAM&assetpresentation=FULL";
	const info = await lib.TidalApi.fetch(url);
	R.mime = info?.manifestMimeType ?? null;
	R.hasManifest = typeof info?.manifest === "string" && info.manifest.length > 0;
	const mpd = atob(info.manifest);
	const parsed = await lib.parseDasha(mpd, "https://sp-ad-cf.audio.tidal.com");
	const urls = parsed.tracks.audios[0].segments.map((s) => s.url);
	R.segCount = urls.length;
	R.initUrl = urls[0];

	// Worker parses the CMAF init + media segments through its own isolated fetch
	// and decodes AAC frames via AudioDecoder.
	const workerSrc = `
		const boxes = (dv, s, e, fn) => {{
			let o = s;
			while (o + 8 <= e) {{
				let sz = dv.getUint32(o);
				const t = String.fromCharCode(dv.getUint8(o+4), dv.getUint8(o+5), dv.getUint8(o+6), dv.getUint8(o+7));
				let h = 8;
				if (sz === 1) {{ sz = Number(dv.getBigUint64(o+8)); h = 16; }}
				else if (sz === 0) sz = e - o;
				if (sz < h || o + sz > e) break;
				fn(t, o + h, o + sz, o);
				o += sz;
			}}
		}};
		const CONT = new Set(["moov","trak","mdia","minf","stbl","mvex","moof","traf"]);
		const descLen = (u8, p) => {{ let n = 0; for (let i = 0; i < 4; i++) {{ const b = u8[p.i++]; n = (n << 7) | (b & 0x7f); if (!(b & 0x80)) break; }} return n; }};
		const parseEsds = (u8, s, e) => {{
			const p = {{ i: s + 4 }};
			while (p.i < e) {{
				const tag = u8[p.i++], len = descLen(u8, p);
				if (tag === 0x03) {{ p.i += 2; const f = u8[p.i++]; if (f & 0x80) p.i += 2; if (f & 0x40) p.i += 1 + u8[p.i]; if (f & 0x20) p.i += 2; }}
				else if (tag === 0x04) p.i += 13;
				else if (tag === 0x05) return u8.slice(p.i, p.i + len);
				else p.i += len;
			}}
			return null;
		}};
		self.onmessage = async ({{ data }}) => {{
			try {{
				if (data.probeUrl) {{
					const r = await fetch(data.probeUrl);
					self.postMessage({{ probeStatus: r.status }});
					return;
				}}
				const winType = typeof window;
				const initBuf = await (await fetch(data.urls[0])).arrayBuffer();
				const dv = new DataView(initBuf), u8 = new Uint8Array(initBuf);
				const info = {{ ts: 0, sr: 0, ch: 0, asc: null, defDur: 1024 }};
				const walk = (s, e) => boxes(dv, s, e, (t, bs, be) => {{
					if (CONT.has(t)) walk(bs, be);
					else if (t === "mdhd") {{ const v = dv.getUint8(bs); info.ts = v === 1 ? dv.getUint32(bs + 20) : dv.getUint32(bs + 12); }}
					else if (t === "stsd") walk(bs + 8, be);
					else if (t === "mp4a") {{ info.ch = dv.getUint16(bs + 16); info.sr = dv.getUint32(bs + 24) >>> 16; walk(bs + 28, be); }}
					else if (t === "esds") info.asc = parseEsds(u8, bs, be);
					else if (t === "trex") info.defDur = dv.getUint32(bs + 12);
				}});
				walk(0, initBuf.byteLength);
				let decodedFrames = 0, peak = 0, outSr = 0, outCh = 0, failed = null;
				const dec = new AudioDecoder({{
					output: (ad) => {{
						decodedFrames += ad.numberOfFrames;
						outSr = ad.sampleRate;
						outCh = ad.numberOfChannels;
						const f = new Float32Array(ad.numberOfFrames);
						ad.copyTo(f, {{ planeIndex: 0, format: "f32-planar" }});
						for (let i = 0; i < f.length; i++) {{ const a = Math.abs(f[i]); if (a > peak) peak = a; }}
						ad.close();
					}},
					error: (err) => {{ failed = String(err?.message ?? err); }},
				}});
				dec.configure({{ codec: "mp4a.40." + (info.asc[0] >> 3), sampleRate: info.sr || info.ts, numberOfChannels: info.ch || 2, description: info.asc }});
				let ts = 0;
				for (const u of data.urls.slice(1)) {{
					const sb = await (await fetch(u)).arrayBuffer();
					const sdv = new DataView(sb);
					boxes(sdv, 0, sb.byteLength, (t, bs, be, mStart) => {{
						if (t !== "moof") return;
						boxes(sdv, bs, be, (t2, s2, e2) => {{
							if (t2 !== "traf") return;
							let base = mStart;
							boxes(sdv, s2, e2, (t3, s3, e3) => {{
								if (t3 !== "trun") return;
								const fl = sdv.getUint32(s3) & 0xffffff, n = sdv.getUint32(s3 + 4);
								let p = s3 + 8, at = base;
								if (fl & 1) {{ at = base + sdv.getInt32(p); p += 4; }}
								if (fl & 4) p += 4;
								for (let i = 0; i < n; i++) {{
									const dur = (fl & 0x100) ? sdv.getUint32(p) : info.defDur;
									if (fl & 0x100) p += 4;
									const sz = (fl & 0x200) ? sdv.getUint32(p) : 0;
									if (fl & 0x200) p += 4;
									if (fl & 0x400) p += 4;
									if (fl & 0x800) p += 4;
									dec.decode(new EncodedAudioChunk({{ type: "key", timestamp: Math.round((ts * 1e6) / info.ts), duration: Math.round((dur * 1e6) / info.ts), data: new Uint8Array(sb, at, sz) }}));
									at += sz; ts += dur;
								}}
							}});
						}});
					}});
				}}
				await dec.flush();
				dec.close();
				self.postMessage({{ ok: !failed, failed, winType, decodedFrames, peak, outSr, outCh }});
			}} catch (err) {{
				self.postMessage({{ ok: false, failed: String(err?.message ?? err) }});
			}}
		}};
	`;
	const blobUrl = URL.createObjectURL(new Blob([workerSrc], {{ type: "text/javascript" }}));
	const w = new Worker(blobUrl);
	const callsBeforeWorker = window.__wrapperApi.calls();
	const wRes = await new Promise((res, rej) => {{
		w.onmessage = (ev) => res(ev.data);
		w.onerror = (ev) => rej(new Error(ev.message || "worker error"));
		w.postMessage({{ urls }});
	}});
	unloads.add(() => {{ w.terminate(); URL.revokeObjectURL(blobUrl); }});
	R.worker = wRes;
	R.workerBypassedWindowWrapper = window.__wrapperApi.calls() === callsBeforeWorker;
	// Another plugin without ownership/SaveAudio cannot read our synthetic segment.
	R.stolenStatus = await window.__wrapperApi.steal(urls[0]);
	// Unknown 32-hex token from BloomLike's own Worker (which has SaveAudio) returns 404.
	R.missingStatus = await new Promise((res, rej) => {{
		w.onmessage = (ev) => res(ev.data.probeStatus);
		w.onerror = (ev) => rej(new Error(ev.message || "worker error"));
		w.postMessage({{ probeUrl: "https://sp-ad-cf.audio.tidal.com/__tidalfast_dash/00000000000000000000000000000000/init.mp4" }});
	}});
	R.stage1 = true;

	// Wait for the host test to revoke SaveAudio, then retry the same segment URL
	// directly from BloomLike's own Worker (bypassing WrapperPlugin).
	lib.redux.intercept("search/SEARCH_COMMIT", unloads, () => {{
		w.onmessage = (ev) => {{
			R.afterRevokeStatus = ev.data.probeStatus;
			R.stage2 = true;
		}};
		w.postMessage({{ probeUrl: urls[0] }});
	}});
}} catch (err) {{
	R.fatal = String(err?.message ?? err);
	R.stage1 = true;
}}
"#
    );
    files.lock().unwrap().insert(
        "/Wrapper.json".into(),
        json!({ "name": "WrapperPlugin", "version": "1.0.0", "hash": "w1" })
            .to_string()
            .into_bytes(),
    );
    files
        .lock()
        .unwrap()
        .insert("/Wrapper.mjs".into(), wrapper_js.into_bytes());
    files.lock().unwrap().insert(
        "/BloomLike.json".into(),
        json!({ "name": "BloomLike", "version": "1.0.0", "hash": "b1" })
            .to_string()
            .into_bytes(),
    );
    files
        .lock()
        .unwrap()
        .insert("/BloomLike.mjs".into(), bloom_js.into_bytes());
    let plugin_srv = serve(files);
    let dir = temp_dir("bts-dash-e2e");
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.install(&format!("{plugin_srv}/Wrapper.mjs"));
    wait_until(&luna, 15, |s| {
        s.plugins
            .iter()
            .any(|p| p.name == "WrapperPlugin" && p.status == PluginStatus::Running)
    });
    luna.install(&format!("{plugin_srv}/BloomLike.mjs"));
    let q = question(&luna);
    assert_eq!(
        (q.plugin.as_str(), &q.access),
        ("BloomLike", &Access::SaveAudio)
    );
    luna.answer_permission(q.id, ProgramChoice::Always);
    wait_until(&luna, 30, |_| results(&dir)["stage1"] == json!(true));
    let out = results(&dir);
    assert!(out.get("fatal").is_none(), "{out}");
    assert_eq!(out["rafDeltaOk"], json!(true), "{out}");
    assert_eq!(out["mime"], json!("application/dash+xml"), "{out}");
    assert_eq!(out["hasManifest"], json!(true), "{out}");
    assert!(out["segCount"].as_u64().unwrap_or(0) >= 2, "{out}");
    assert_eq!(out["worker"]["ok"], json!(true), "{out}");
    assert_eq!(out["worker"]["winType"], json!("undefined"), "{out}");
    assert!(
        out["worker"]["decodedFrames"].as_u64().unwrap_or(0) >= 2048,
        "{out}"
    );
    assert!(
        out["worker"]["peak"].as_f64().unwrap_or(0.0) > 0.05,
        "{out}"
    );
    assert_eq!(out["workerBypassedWindowWrapper"], json!(true), "{out}");
    assert_eq!(out["stolenStatus"], json!(403), "{out}");
    assert_eq!(out["missingStatus"], json!(404), "{out}");

    // Revoke SaveAudio from BloomLike: the already-cached synthetic URL must stop immediately.
    luna.revoke_permission("BloomLike", &Access::SaveAudio);
    wait_until(&luna, 10, |s| {
        s.plugins
            .iter()
            .find(|p| p.name == "BloomLike")
            .is_some_and(|p| p.grants.is_empty())
    });
    luna.event(LunaEvent::Action {
        kind: "search/SEARCH_COMMIT".into(),
        payload: Value::Null,
    });
    wait_until(&luna, 15, |_| results(&dir)["stage2"] == json!(true));
    let out2 = results(&dir);
    assert_eq!(out2["afterRevokeStatus"], json!(403), "{out2}");
    let _ = std::fs::remove_dir_all(&prog_dir);
    let _ = std::fs::remove_dir_all(&dir);
}
