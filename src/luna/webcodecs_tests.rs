//! Regression tests for WebCodecs `AudioDecoder`, Worker global isolation
//! (`typeof window === "undefined"`), passive `window.fetch` wrapper
//! attribution, `TidalApi.fetch` stream-manifest `SaveAudio` prompts,
//! HTML Popover API (`:popover-open` / `:modal`), and the full DASH ->
//! Worker -> WebCodecs -> Canvas radial-glow pipeline.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use super::*;

const HEADER: &str = r#"export const unloads = new Set();
var core = luna?.core?.modules?.["@luna/core"];
var lib = luna?.core?.modules?.["@luna/lib"];
const R = await core.ReactiveStore.getPluginStorage("WebCodecs.results", {});
const fail = (k, e) => { R[k] = "error: " + (e?.stack ?? e); };
"#;

fn read(dir: &Path) -> Value {
    super::storage::read_json(&dir.join("settings").join(format!(
        "{}.json",
        super::storage::safe_name("WebCodecs.results")
    )))
    .and_then(|v| v.get("WebCodecs.results").cloned())
    .unwrap_or(Value::Null)
}

fn until(luna: &Luna, dir: &Path, secs: u64, mut cond: impl FnMut(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        luna.sync(Duration::from_secs(10));
        let out = read(dir);
        if cond(&out) {
            return out;
        }
        if Instant::now() > end {
            let s = luna.snapshot();
            panic!(
                "timed out; results: {out}\nlogs: {:#?}",
                s.plugins
                    .iter()
                    .map(|p| (
                        &p.name,
                        p.logs.iter().map(|l| &l.message).collect::<Vec<_>>()
                    ))
                    .collect::<Vec<_>>()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_question(luna: &Luna) -> PermissionRequest {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(q) = luna.pending_permission() {
            return q;
        }
        assert!(Instant::now() < end, "no permission question was asked");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Extracts `(asc, sample_rate, channels, packets)` from the committed
/// `he-aac.mp4` fixture so JS tests can feed real AAC frames into WebCodecs.
fn he_aac_packets() -> (Vec<u8>, u32, usize, Vec<Vec<u8>>) {
    let fixture = include_bytes!("../tidal_engine/fixtures/he-aac.mp4");
    let mss = MediaSourceStream::new(
        Box::new(Cursor::new(fixture.as_slice())),
        Default::default(),
    );
    let probed = symphonia::default::get_probe()
        .format(
            &Default::default(),
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .expect("probe he-aac fixture");
    let mut reader = probed.format;
    let track = reader.default_track().expect("audio track").clone();
    let asc = track
        .codec_params
        .extra_data
        .clone()
        .expect("AudioSpecificConfig")
        .into_vec();
    let sr = track.codec_params.sample_rate.unwrap_or(22_050);
    let ch = track.codec_params.channels.map_or(2, |c| c.count());
    let mut packets = Vec::new();
    while let Ok(pkt) = reader.next_packet() {
        packets.push(pkt.data.into_vec());
        if packets.len() >= 12 {
            break;
        }
    }
    (asc, sr, ch, packets)
}

fn start_with(name: &str, body: &str, files: Files, host: Arc<dyn LunaHost>) -> (Luna, PathBuf) {
    files.lock().unwrap().insert(
        format!("/{name}.json"),
        json!({ "name": name, "version": "1.0.0", "hash": name })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        format!("/{name}.mjs"),
        format!("{HEADER}{body}").into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("webcodecs");
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.install(&format!("{base}/{name}.mjs"));
    (luna, dir)
}

#[derive(Default)]
struct RecordingHost {
    seen: Mutex<Vec<(Option<String>, String, String)>>,
    manifest_b64: Mutex<Option<String>>,
    snap: Mutex<PlaybackSnapshot>,
}

impl LunaHost for RecordingHost {
    fn playback(&self) -> PlaybackSnapshot {
        self.snap.lock().unwrap().clone()
    }
    fn command(&self, _cmd: HostCommand) {}
    fn changed(&self) {}
    fn outbound(&self, plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
        if let NetRequest::Fetch { method, url, .. } = request {
            if url.starts_with("http://127.0.0.1:") {
                return NetVerdict::Allow;
            }
            self.seen.lock().unwrap().push((
                plugin.map(str::to_string),
                method.clone(),
                url.clone(),
            ));
            if url.contains("/playbackinfo") {
                return NetVerdict::ReadStream;
            }
            return NetVerdict::Respond {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: json!({
                    "by": plugin.unwrap_or(""),
                    "url": url,
                })
                .to_string()
                .into_bytes(),
            };
        }
        NetVerdict::Allow
    }
    fn stream_read(&self, _plugin: Option<&str>, _request: &NetRequest, whole: bool) -> NetVerdict {
        let mut payload = json!({
            "trackId": 7,
            "audioQuality": "HIGH",
            "manifestMimeType": "application/dash+xml",
        });
        if whole {
            let b64 = self
                .manifest_b64
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| {
                    base64::engine::general_purpose::STANDARD.encode(
                        r#"<MPD mediaPresentationDuration="PT3S"><Period><AdaptationSet mimeType="audio/mp4"><Representation id="0" codecs="mp4a.40.5" bandwidth="96000"><SegmentTemplate initialization="init.mp4" media="seg-$Number$.m4s" startNumber="1" duration="1" timescale="1"/></Representation></AdaptationSet></Period></MPD>"#,
                    )
                });
            payload["manifest"] = json!(b64);
        }
        NetVerdict::Respond {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: payload.to_string().into_bytes(),
        }
    }
}

#[test]
fn webcodecs_audio_decoder_decodes_pcm_and_he_aac_in_js() {
    let (asc, sr, ch, packets) = he_aac_packets();
    let files: Files = Arc::default();
    let payload = json!({
        "asc": asc,
        "sr": sr,
        "ch": ch,
        "packets": packets,
    });
    files
        .lock()
        .unwrap()
        .insert("/aac.json".into(), payload.to_string().into_bytes());
    let base = serve(files.clone());
    let body = format!(
        r#"
try {{
	const okAac = await AudioDecoder.isConfigSupported({{ codec: "mp4a.40.5", sampleRate: 44100, numberOfChannels: 2 }});
	const bad = await AudioDecoder.isConfigSupported({{ codec: "not-a-codec", sampleRate: 44100, numberOfChannels: 2 }});
	R.supported = [okAac.supported, bad.supported];

	// PCM round-trip + copyTo format conversions + clone/close semantics.
	const pcmSamples = new Float32Array([0.5, -0.25, 0.75, -0.75, 1.0, -1.0]);
	let pcmOut = null;
	let dequeues = 0;
	let onDequeueCalls = 0;
	const pdec = new AudioDecoder({{
		output: (ad) => {{
			const l = new Float32Array(ad.numberOfFrames);
			const r = new Float32Array(ad.numberOfFrames);
			const inter = new Float32Array(ad.numberOfFrames * 2);
			const s16 = new Int16Array(ad.numberOfFrames * 2);
			ad.copyTo(l, {{ planeIndex: 0, format: "f32-planar" }});
			ad.copyTo(r, {{ planeIndex: 1, format: "f32-planar" }});
			ad.copyTo(inter, {{ planeIndex: 0, format: "f32" }});
			ad.copyTo(s16, {{ planeIndex: 0, format: "s16" }});
			const alloc = ad.allocationSize({{ planeIndex: 0, format: "f32-planar" }});
			const cloned = ad.clone();
			const cl = new Float32Array(cloned.numberOfFrames);
			cloned.copyTo(cl, {{ planeIndex: 0, format: "f32-planar" }});
			cloned.close();
			pcmOut = {{
				sr: ad.sampleRate,
				ch: ad.numberOfChannels,
				frames: ad.numberOfFrames,
				alloc,
				l: Array.from(l),
				r: Array.from(r),
				inter: Array.from(inter),
				s16_0: s16[0],
				cl: Array.from(cl),
			}};
			ad.close();
			R.closedProps = [ad.format, ad.numberOfFrames, ad.sampleRate];
		}},
		error: (e) => fail("pcmErr", e),
	}});
	pdec.addEventListener("dequeue", () => dequeues++);
	pdec.ondequeue = () => onDequeueCalls++;
	pdec.configure({{ codec: "pcm-f32", sampleRate: 48000, numberOfChannels: 2 }});
	pdec.decode(new EncodedAudioChunk({{ type: "key", timestamp: 0, duration: 63, data: new Uint8Array(pcmSamples.buffer) }}));
	await pdec.flush();
	pdec.reset();
	const stateAfterReset = pdec.state;
	pdec.close();
	R.pcm = {{ ...pcmOut, dequeues, onDequeueCalls, stateAfterReset, stateAfterClose: pdec.state }};

	// Real HE-AAC decoding at full 44.1 kHz SBR output rate.
	const aac = await (await fetch("{base}/aac.json")).json();
	let aacFrames = 0;
	let aacRate = 0;
	let aacPeak = 0;
	let aacErr = null;
	const adec = new AudioDecoder({{
		output: (ad) => {{
			aacRate = ad.sampleRate;
			aacFrames += ad.numberOfFrames;
			const ch0 = new Float32Array(ad.numberOfFrames);
			ad.copyTo(ch0, {{ planeIndex: 0, format: "f32-planar" }});
			for (let i = 0; i < ch0.length; i++) aacPeak = Math.max(aacPeak, Math.abs(ch0[i]));
			ad.close();
		}},
		error: (e) => {{ aacErr = String(e?.message ?? e); }},
	}});
	adec.configure({{
		codec: "mp4a.40.5",
		sampleRate: aac.sr,
		numberOfChannels: aac.ch,
		description: new Uint8Array(aac.asc),
	}});
	for (let i = 0; i < aac.packets.length; i++) {{
		adec.decode(new EncodedAudioChunk({{
			type: "key",
			timestamp: i * 46440,
			data: new Uint8Array(aac.packets[i]),
		}}));
	}}
	await adec.flush();
	adec.close();
	R.aac = {{ frames: aacFrames, rate: aacRate, peak: aacPeak, err: aacErr }};
	R.done = true;
}} catch (e) {{
	fail("fatal", e);
	R.done = true;
}}
"#
    );
    let host = Arc::new(RecordingHost::default());
    let (luna, dir) = start_with("WebCodecsMain", &body, files, host);
    let out = until(&luna, &dir, 30, |v| v["done"] == json!(true));
    assert!(out.get("fatal").is_none(), "{out}");
    assert_eq!(out["supported"], json!([true, false]), "{out}");
    assert_eq!(out["closedProps"], json!([null, 0, 0]), "{out}");
    assert_eq!(out["pcm"]["sr"], json!(48000));
    assert_eq!(out["pcm"]["ch"], json!(2));
    assert_eq!(out["pcm"]["frames"], json!(3));
    assert_eq!(out["pcm"]["alloc"], json!(12));
    let floats = |v: &Value| -> Vec<f64> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect()
    };
    assert_eq!(floats(&out["pcm"]["l"]), vec![0.5, 0.75, 1.0]);
    assert_eq!(floats(&out["pcm"]["r"]), vec![-0.25, -0.75, -1.0]);
    assert_eq!(
        floats(&out["pcm"]["inter"]),
        vec![0.5, -0.25, 0.75, -0.75, 1.0, -1.0]
    );
    assert_eq!(floats(&out["pcm"]["cl"]), vec![0.5, 0.75, 1.0]);
    assert!(out["pcm"]["dequeues"].as_u64().unwrap_or(0) >= 1);
    assert!(out["pcm"]["onDequeueCalls"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(out["pcm"]["stateAfterReset"], json!("unconfigured"));
    assert_eq!(out["pcm"]["stateAfterClose"], json!("closed"));
    assert_eq!(out["aac"]["err"], Value::Null, "{out}");
    assert_eq!(out["aac"]["rate"], json!(44100), "{out}");
    assert!(out["aac"]["frames"].as_u64().unwrap_or(0) >= 4096, "{out}");
    assert!(out["aac"]["peak"].as_f64().unwrap_or(0.0) > 0.05, "{out}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn worker_scope_hides_window_and_document_and_runs_webcodecs_decode() {
    let (asc, sr, ch, packets) = he_aac_packets();
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/aac.json".into(),
        json!({ "asc": asc, "sr": sr, "ch": ch, "packets": packets })
            .to_string()
            .into_bytes(),
    );
    let base = serve(files.clone());
    let body = format!(
        r#"
try {{
	const workerSrc = `
		if (typeof self !== "undefined" && typeof self.postMessage === "function" && typeof window === "undefined") {{
			self.onmessage = async ({{ data }}) => {{
				const scopeChecks = {{
					winType: typeof window,
					docType: typeof document,
					selfWin: typeof self.window,
					selfDoc: typeof self.document,
					hasWin: "window" in self,
					hasDoc: "document" in self,
				}};
				const aac = await (await fetch(data.url)).json();
				let frames = 0;
				let rate = 0;
				let peak = 0;
				const dec = new AudioDecoder({{
					output: (ad) => {{
						rate = ad.sampleRate;
						frames += ad.numberOfFrames;
						const buf = new Float32Array(ad.numberOfFrames);
						ad.copyTo(buf, {{ planeIndex: 0, format: "f32-planar" }});
						for (let i = 0; i < buf.length; i++) peak = Math.max(peak, Math.abs(buf[i]));
						ad.close();
					}},
					error: (e) => self.postMessage({{ err: String(e?.message ?? e) }}),
				}});
				dec.configure({{ codec: "mp4a.40.5", sampleRate: aac.sr, numberOfChannels: aac.ch, description: new Uint8Array(aac.asc) }});
				for (let i = 0; i < aac.packets.length; i++) {{
					dec.decode(new EncodedAudioChunk({{ type: "key", timestamp: i * 46440, data: new Uint8Array(aac.packets[i]) }}));
				}}
				await dec.flush();
				dec.close();
				const transferred = new Float32Array([peak, frames, rate]);
				self.postMessage({{ scopeChecks, transferred }}, [transferred.buffer]);
			}};
		}}
	`;
	const blobUrl = URL.createObjectURL(new Blob([workerSrc], {{ type: "text/javascript" }}));
	unloads.add(() => URL.revokeObjectURL(blobUrl));
	const w = new Worker(blobUrl);
	unloads.add(() => w.terminate());
	const msg = await new Promise((resolve, reject) => {{
		w.onmessage = (ev) => resolve(ev.data);
		w.onerror = (ev) => reject(new Error(ev.message || "worker error"));
		w.postMessage({{ url: "{base}/aac.json" }});
	}});
	R.worker = {{
		scopeChecks: msg.scopeChecks,
		err: msg.err ?? null,
		peak: msg.transferred?.[0] ?? 0,
		frames: msg.transferred?.[1] ?? 0,
		rate: msg.transferred?.[2] ?? 0,
	}};
	R.done = true;
}} catch (e) {{
	fail("fatal", e);
	R.done = true;
}}
"#
    );
    let host = Arc::new(RecordingHost::default());
    let (luna, dir) = start_with("WorkerWebCodecs", &body, files, host);
    let out = until(&luna, &dir, 30, |v| v["done"] == json!(true));
    assert!(out.get("fatal").is_none(), "{out}");
    assert_eq!(out["worker"]["err"], Value::Null, "{out}");
    assert_eq!(
        out["worker"]["scopeChecks"],
        json!({
            "winType": "undefined",
            "docType": "undefined",
            "selfWin": "undefined",
            "selfDoc": "undefined",
            "hasWin": false,
            "hasDoc": false,
        }),
        "{out}"
    );
    assert_eq!(out["worker"]["rate"].as_f64(), Some(44100.0), "{out}");
    assert!(
        out["worker"]["frames"].as_f64().unwrap_or(0.0) >= 4096.0,
        "{out}"
    );
    assert!(
        out["worker"]["peak"].as_f64().unwrap_or(0.0) > 0.05,
        "{out}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn passive_window_fetch_wrapper_preserves_original_plugin_attribution() {
    let files: Files = Arc::default();
    let wrapper_body = r#"
const origFetch = window.fetch;
window.fetch = async (input, init) => {
	const url = typeof input === "string" ? input : input?.url ?? "";
	if (url.includes("/tracks/42/info")) {
		// Side-effect request to a different URL must still belong to Wrapper.
		origFetch("https://desktop.tidal.com/v1/tracks/42/side-effect").catch(() => {});
	}
	return origFetch(input, init);
};
unloads.add(() => { window.fetch = origFetch; });
R.wrapperLoaded = true;
"#;
    let caller_body = r#"
const ans = await lib.TidalApi.fetch("https://desktop.tidal.com/v1/tracks/42/info");
R.callerAns = ans;
R.done = true;
"#;
    for (name, body) in [("Wrapper", wrapper_body), ("Caller", caller_body)] {
        files.lock().unwrap().insert(
            format!("/{name}.json"),
            json!({ "name": name, "version": "1.0.0", "hash": name })
                .to_string()
                .into_bytes(),
        );
        files.lock().unwrap().insert(
            format!("/{name}.mjs"),
            format!("{HEADER}{body}").into_bytes(),
        );
    }
    let base = serve(files);
    let dir = temp_dir("fetch-wrapper");
    let host = Arc::new(RecordingHost::default());
    let luna = Luna::start(config(&dir), host.clone()).unwrap();
    luna.install(&format!("{base}/Wrapper.mjs"));
    until(&luna, &dir, 20, |v| v["wrapperLoaded"] == json!(true));
    luna.install(&format!("{base}/Caller.mjs"));
    let out = until(&luna, &dir, 20, |v| v["done"] == json!(true));
    assert_eq!(out["callerAns"]["by"], json!("Caller"), "{out}");
    let seen = host.seen.lock().unwrap().clone();
    assert!(
        seen.iter()
            .any(|(p, _, u)| p.as_deref() == Some("Caller") && u.ends_with("/tracks/42/info")),
        "Caller's passive-wrapped TidalApi.fetch must stay attributed to Caller: {seen:?}"
    );
    assert!(
        seen.iter()
            .any(|(p, _, u)| p.as_deref() == Some("Wrapper")
                && u.ends_with("/tracks/42/side-effect")),
        "Wrapper's own extra fetch must stay attributed to Wrapper: {seen:?}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn tidal_api_fetch_stream_manifest_prompts_for_save_audio_and_honors_choice() {
    let files: Files = Arc::default();
    let deny_body = r#"
const u1 = "https://desktop.tidal.com/v1/tracks/7/playbackinfo?audioquality=HIGH&playbackmode=STREAM&assetpresentation=FULL";
const u2 = "https://desktop.tidal.com/v1/tracks/7/playbackinfo?audioquality=LOW&playbackmode=STREAM&assetpresentation=FULL";
R.denied1 = await lib.TidalApi.fetch(u1);
R.denied2 = await lib.TidalApi.fetch(u2);
R.denyDone = true;
"#;
    let allow_body = r#"
const u = "https://desktop.tidal.com/v1/tracks/7/playbackinfo?audioquality=HIGH&playbackmode=STREAM&assetpresentation=FULL";
R.allowed = await lib.TidalApi.fetch(u);
R.allowDone = true;
globalThis.__recheckStream = async () => {
	R.afterRevoke = await lib.TidalApi.fetch(u);
	R.revokeDone = true;
};
"#;
    for (name, body) in [("DenyStream", deny_body), ("AllowStream", allow_body)] {
        files.lock().unwrap().insert(
            format!("/{name}.json"),
            json!({ "name": name, "version": "1.0.0", "hash": name })
                .to_string()
                .into_bytes(),
        );
        files.lock().unwrap().insert(
            format!("/{name}.mjs"),
            format!("{HEADER}{body}").into_bytes(),
        );
    }
    let base = serve(files);
    let dir = temp_dir("stream-permit");
    let host = Arc::new(RecordingHost::default());
    let luna = Luna::start(config(&dir), host).unwrap();

    // 1. Denying SaveAudio returns stripped format-only metadata and does not re-prompt.
    luna.install(&format!("{base}/DenyStream.mjs"));
    let q = wait_question(&luna);
    assert_eq!(q.plugin, "DenyStream");
    assert_eq!(q.access, Access::SaveAudio);
    luna.answer_permission(q.id, ProgramChoice::Deny);
    let out = until(&luna, &dir, 20, |v| v["denyDone"] == json!(true));
    assert!(
        luna.pending_permission().is_none(),
        "must not re-prompt after deny"
    );
    assert_eq!(out["denied1"]["audioQuality"], json!("HIGH"));
    assert!(out["denied1"].get("manifest").is_none(), "{out}");
    assert!(out["denied2"].get("manifest").is_none(), "{out}");

    // 2. Allowing SaveAudio returns the full manifest; revoking clears memoized answers.
    luna.install(&format!("{base}/AllowStream.mjs"));
    let q = wait_question(&luna);
    assert_eq!(q.plugin, "AllowStream");
    assert_eq!(q.access, Access::SaveAudio);
    luna.answer_permission(q.id, ProgramChoice::Always);
    let out = until(&luna, &dir, 20, |v| v["allowDone"] == json!(true));
    assert!(
        out["allowed"]["manifest"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "allowed plugin must receive DASH manifest: {out}"
    );
    luna.revoke_permission("AllowStream", &Access::SaveAudio);
    luna.sync(Duration::from_secs(5));

    // Trigger a fresh read of the exact same URL after revocation.
    let recheck_files: Files = Arc::default();
    recheck_files.lock().unwrap().insert(
        "/Trigger.json".into(),
        json!({ "name": "Trigger", "version": "1.0.0", "hash": "Trigger" })
            .to_string()
            .into_bytes(),
    );
    recheck_files.lock().unwrap().insert(
        "/Trigger.mjs".into(),
        format!("{HEADER}await globalThis.__recheckStream();").into_bytes(),
    );
    let rbase = serve(recheck_files);
    luna.install(&format!("{rbase}/Trigger.mjs"));
    // Revocation resets standing to Ask, so the recheck prompts again; deny it.
    let q2 = wait_question(&luna);
    assert_eq!(q2.plugin, "AllowStream");
    assert_eq!(q2.access, Access::SaveAudio);
    luna.answer_permission(q2.id, ProgramChoice::Deny);
    let out = until(&luna, &dir, 20, |v| v["revokeDone"] == json!(true));
    assert!(
        out["afterRevoke"].get("manifest").is_none(),
        "revoking SaveAudio must clear TidalApi.fetch cache and strip manifest: {out}"
    );

    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn html_popover_api_matches_popover_open_and_modal_pseudos() {
    let body = r#"
try {
	const c = document.createElement("canvas");
	c.setAttribute("popover", "manual");
	document.body.appendChild(c);
	const events = [];
	c.addEventListener("beforetoggle", (e) => events.push(`before:${e.oldState}->${e.newState}`));
	c.addEventListener("toggle", (e) => events.push(`toggle:${e.oldState}->${e.newState}`));
	const beforeOpen = c.matches(":popover-open");
	c.showPopover();
	const whileOpen = c.matches(":popover-open");
	const qsaOpen = document.querySelectorAll(":modal, :popover-open").length;
	c.hidePopover();
	const afterHide = c.matches(":popover-open");
	const toggledOn = c.togglePopover();
	const toggledOff = c.togglePopover(false);

	const dlg = document.createElement("dialog");
	document.body.appendChild(dlg);
	const dlgBefore = dlg.matches(":modal");
	dlg.showModal();
	const dlgOpen = dlg.matches(":modal");
	const qsaModal = document.querySelectorAll(":modal, :popover-open").length;
	dlg.close();
	const dlgAfter = dlg.matches(":modal");

	await new Promise((r) => setTimeout(r, 20));
	R.popover = {
		prop: c.popover,
		beforeOpen,
		whileOpen,
		qsaOpen,
		afterHide,
		toggledOn,
		toggledOff,
		dlgBefore,
		dlgOpen,
		qsaModal,
		dlgAfter,
		events,
	};
	R.done = true;
} catch (e) {
	fail("fatal", e);
	R.done = true;
}
"#;
    let host = Arc::new(RecordingHost::default());
    let (luna, dir) = start_with("PopoverApi", body, Arc::default(), host);
    let out = until(&luna, &dir, 20, |v| v["done"] == json!(true));
    assert!(out.get("fatal").is_none(), "{out}");
    assert_eq!(out["popover"]["prop"], json!("manual"));
    assert_eq!(out["popover"]["beforeOpen"], json!(false));
    assert_eq!(out["popover"]["whileOpen"], json!(true));
    assert_eq!(out["popover"]["qsaOpen"], json!(1));
    assert_eq!(out["popover"]["afterHide"], json!(false));
    assert_eq!(out["popover"]["toggledOn"], json!(true));
    assert_eq!(out["popover"]["toggledOff"], json!(false));
    assert_eq!(out["popover"]["dlgBefore"], json!(false));
    assert_eq!(out["popover"]["dlgOpen"], json!(true));
    assert_eq!(out["popover"]["qsaModal"], json!(1));
    assert_eq!(out["popover"]["dlgAfter"], json!(false));
    assert!(
        out["popover"]["events"]
            .as_array()
            .unwrap()
            .contains(&json!("before:closed->open")),
        "{out}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn end_to_end_dash_worker_webcodecs_paints_radial_glow_canvas() {
    let (asc, sr, ch, packets) = he_aac_packets();
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/seg-1.json".into(),
        json!({ "asc": asc, "sr": sr, "ch": ch, "packets": packets })
            .to_string()
            .into_bytes(),
    );
    let base = serve(files.clone());
    let mpd = format!(
        r#"<MPD mediaPresentationDuration="PT2S"><Period><AdaptationSet mimeType="audio/mp4"><Representation id="0" codecs="mp4a.40.5" bandwidth="96000"><SegmentTemplate initialization="{base}/seg-1.json" media="{base}/seg-$Number$.json" startNumber="1" duration="1" timescale="1"/></Representation></AdaptationSet></Period></MPD>"#
    );
    let host = Arc::new(RecordingHost::default());
    *host.manifest_b64.lock().unwrap() =
        Some(base64::engine::general_purpose::STANDARD.encode(mpd));

    let body = r#"
try {
	const info = await lib.TidalApi.fetch(
		"https://desktop.tidal.com/v1/tracks/7/playbackinfo?audioquality=HIGH&playbackmode=STREAM&assetpresentation=FULL"
	);
	const parsed = await lib.parseDasha(atob(info.manifest), "https://sp-ad-cf.audio.tidal.com");
	const segUrls = parsed.tracks.audios[0].segments.map((s) => s.url);

	const workerSrc = `
		if (typeof self !== "undefined" && typeof self.postMessage === "function" && typeof window === "undefined") {
			self.onmessage = async ({ data }) => {
				const seg = await (await fetch(data.url)).json();
				let peak = 0;
				let frames = 0;
				const dec = new AudioDecoder({
					output: (ad) => {
						frames += ad.numberOfFrames;
						const buf = new Float32Array(ad.numberOfFrames);
						ad.copyTo(buf, { planeIndex: 0, format: "f32-planar" });
						for (let i = 0; i < buf.length; i++) peak = Math.max(peak, Math.abs(buf[i]));
						ad.close();
					},
					error: (e) => self.postMessage({ err: String(e?.message ?? e) }),
				});
				dec.configure({ codec: "mp4a.40.5", sampleRate: seg.sr, numberOfChannels: seg.ch, description: new Uint8Array(seg.asc) });
				for (let i = 0; i < seg.packets.length; i++) {
					dec.decode(new EncodedAudioChunk({ type: "key", timestamp: i * 46440, data: new Uint8Array(seg.packets[i]) }));
				}
				await dec.flush();
				dec.close();
				const out = new Float32Array([peak, frames]);
				self.postMessage({ out }, [out.buffer]);
			};
		}
	`;
	const blobUrl = URL.createObjectURL(new Blob([workerSrc], { type: "text/javascript" }));
	unloads.add(() => URL.revokeObjectURL(blobUrl));
	const w = new Worker(blobUrl);
	unloads.add(() => w.terminate());
	const analyzed = await new Promise((resolve, reject) => {
		w.onmessage = (ev) => (ev.data.err ? reject(new Error(ev.data.err)) : resolve(ev.data.out));
		w.onerror = (ev) => reject(new Error(ev.message || "worker error"));
		w.postMessage({ url: segUrls[1] });
	});

	const c = document.createElement("canvas");
	c.className = "glow-overlay";
	c.width = 160;
	c.height = 100;
	Object.assign(c.style, {
		position: "fixed",
		inset: "0",
		width: "100vw",
		height: "100vh",
		pointerEvents: "none",
		zIndex: "2147483647",
		display: "block",
	});
	c.setAttribute("popover", "manual");
	document.body.appendChild(c);
	c.showPopover();
	const ctx = c.getContext("2d");
	ctx.setTransform(1, 0, 0, 1, 0, 0);
	ctx.clearRect(0, 0, 160, 100);
	ctx.globalCompositeOperation = "lighter";
	const alpha = Math.min(1, Math.max(0.5, analyzed[0]));
	ctx.setTransform(50, 0, 0, 40, 160, 50);
	const grad = ctx.createRadialGradient(0, 0, 0, 0, 0, 1);
	grad.addColorStop(0, `rgba(255,255,255,${alpha})`);
	grad.addColorStop(0.5, `rgba(255,255,255,${alpha * 0.5})`);
	grad.addColorStop(1, "rgba(255,255,255,0)");
	ctx.fillStyle = grad;
	ctx.fillRect(-1, -1, 2, 2);

	await new Promise((r) => setTimeout(r, 80));
	R.e2e = {
		segCount: segUrls.length,
		peak: analyzed[0],
		frames: analyzed[1],
		popoverOpen: c.matches(":popover-open"),
	};
	R.done = true;
} catch (e) {
	fail("fatal", e);
	R.done = true;
}
"#;
    let (luna, dir) = start_with("GlowPipeline", body, files, host);
    let q = wait_question(&luna);
    assert_eq!(q.plugin, "GlowPipeline");
    assert_eq!(q.access, Access::SaveAudio);
    luna.answer_permission(q.id, ProgramChoice::Always);
    let out = until(&luna, &dir, 30, |v| v["done"] == json!(true));
    assert!(out.get("fatal").is_none(), "{out}");
    assert!(out["e2e"]["peak"].as_f64().unwrap_or(0.0) > 0.05, "{out}");
    assert!(
        out["e2e"]["frames"].as_f64().unwrap_or(0.0) >= 4096.0,
        "{out}"
    );
    assert_eq!(out["e2e"]["popoverOpen"], json!(true), "{out}");

    // Wait for DOM overlay flush and verify exported canvas VNode + published pixels.
    let end = Instant::now() + Duration::from_secs(10);
    let mut canvas_id = None;
    while Instant::now() < end {
        luna.sync(Duration::from_secs(5));
        let overlay = luna.dom_overlay();
        for inj in &overlay.injected {
            for node in &inj.nodes {
                if node.tag == "canvas"
                    && let Some(id) = node
                        .markup
                        .as_deref()
                        .and_then(|m| m.strip_prefix("canvas:"))
                        .and_then(|s| s.parse::<u64>().ok())
                {
                    assert_eq!(node.style.position.as_deref(), Some("fixed"));
                    assert_eq!(node.style.pointer_events.as_deref(), Some("none"));
                    assert_eq!(node.style.z_index.as_deref(), Some("2147483647"));
                    canvas_id = Some(id);
                    break;
                }
            }
        }
        if canvas_id.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let id = canvas_id.expect("fullscreen glow canvas must be exported in DOM overlay");
    let frame = super::canvas::frame(id).expect("canvas must publish a pixel frame");
    match frame {
        super::canvas::Frame::Pixels(px) => {
            assert_eq!((px.w, px.h), (160, 100));
            let pixels = px.rgba.as_chunks::<4>().0;
            let max_r = pixels.iter().map(|p| p[0]).max().unwrap_or(0);
            let max_a = pixels.iter().map(|p| p[3]).max().unwrap_or(0);
            let lit = pixels.iter().filter(|p| p[3] > 20).count();
            assert!(
                max_r >= 80 && max_a >= 80,
                "glow must be bright: max_r={max_r} max_a={max_a}"
            );
            assert!(
                lit >= 200,
                "radial glow must cover a soft area, got {lit} lit pixels"
            );
        }
        _ => panic!("expected 2D pixel frame"),
    }
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn tidal_api_fetch_stream_url_is_not_permanently_memoized_across_calls() {
    let files: Files = Arc::default();
    let body = r#"
const u = "https://desktop.tidal.com/v1/tracks/77/playbackinfo?audioquality=HIGH&playbackmode=STREAM&assetpresentation=FULL";
R.first = await lib.TidalApi.fetch(u);
R.second = await lib.TidalApi.fetch(u);
R.done = true;
"#;
    files.lock().unwrap().insert(
        "/StreamFresh.json".into(),
        json!({ "name": "StreamFresh", "version": "1.0.0", "hash": "sf1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/StreamFresh.mjs".into(),
        format!("{HEADER}{body}").into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("stream-fresh");
    let host = Arc::new(RecordingHost::default());
    let luna = Luna::start(config(&dir), host.clone()).unwrap();
    luna.install(&format!("{base}/StreamFresh.mjs"));
    let q = wait_question(&luna);
    assert_eq!(q.access, Access::SaveAudio);
    luna.answer_permission(q.id, ProgramChoice::Always);
    let out = until(&luna, &dir, 20, |v| v["done"] == json!(true));
    assert!(
        out["first"]["manifest"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "{out}"
    );
    assert!(
        out["second"]["manifest"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "{out}"
    );
    let fetches = host
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, _, u)| u.contains("/tracks/77/playbackinfo"))
        .count();
    assert_eq!(
        fetches, 2,
        "sequential TidalApi.fetch calls for ephemeral stream playbackinfo must refetch rather than returning a stale memoized DashCache token"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn worker_audiodecoder_long_stream_and_buffer_growth_do_not_oom() {
    let (asc, sr, ch, packets) = he_aac_packets();
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/aac_oom.json".into(),
        json!({ "asc": asc, "sr": sr, "ch": ch, "packets": packets })
            .to_string()
            .into_bytes(),
    );
    let base = serve(files.clone());
    let body = format!(
        r#"
try {{
	globalThis.__baseline = new Float32Array(3_750_000);
	const workerSrc = `
		self.onmessage = async ({{ data }}) => {{
			try {{
				const aac = await (await fetch(data.url)).json();
				let analysis = new Float32Array(2_500_000);
				let frames = 0;
				const dec = new AudioDecoder({{
					output: (ad) => {{
						frames += ad.numberOfFrames;
						const tmp = new Float32Array(ad.numberOfFrames * ad.numberOfChannels);
						ad.copyTo(tmp, {{ planeIndex: 0, format: "f32-planar" }});
						const cycle = {{ tmp }};
						cycle.self = cycle;
						ad.close();
					}},
					error: (e) => self.postMessage({{ err: String(e?.message ?? e) }}),
				}});
				dec.configure({{ codec: "mp4a.40.5", sampleRate: aac.sr, numberOfChannels: aac.ch, description: new Uint8Array(aac.asc) }});
				// Decode a burst of segments that leaves ~10 MB of cyclic decoded
				// closures below QuickJS's 87.5% GC cap before growing analysis.
				for (let round = 0; round < 80; round++) {{
					for (let i = 0; i < aac.packets.length; i++) {{
						const raw = new Uint8Array(aac.packets[i]);
						dec.decode(new EncodedAudioChunk({{ type: "key", timestamp: (round * 12 + i) * 46440, data: raw }}));
					}}
				}}
				await dec.flush();
				dec.close();
				const grown = new Float32Array(3_500_000);
				grown.set(analysis);
				analysis = grown;
				self.postMessage({{ ok: true, frames, len: analysis.length }});
			}} catch (e) {{
				self.postMessage({{ err: String(e?.message ?? e) }});
			}}
		}};
	`;
	const blobUrl = URL.createObjectURL(new Blob([workerSrc], {{ type: "text/javascript" }}));
	unloads.add(() => URL.revokeObjectURL(blobUrl));
	const w = new Worker(blobUrl);
	unloads.add(() => w.terminate());
	const msg = await new Promise((resolve, reject) => {{
		w.onmessage = (ev) => resolve(ev.data);
		w.onerror = (ev) => reject(new Error(ev.message || "worker error"));
		w.postMessage({{ url: "{base}/aac_oom.json" }});
	}});
	R.ok = msg.ok ?? false;
	R.err = msg.err ?? null;
	R.frames = msg.frames ?? 0;
	R.len = msg.len ?? 0;
	R.done = true;
}} catch (e) {{
	fail("fatal", e);
	R.done = true;
}}
"#
    );
    files.lock().unwrap().insert(
        "/WorkerOom.json".into(),
        json!({ "name": "WorkerOom", "version": "1.0.0", "hash": "wo1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/WorkerOom.mjs".into(),
        format!("{HEADER}{body}").into_bytes(),
    );
    let base2 = serve(files);
    let dir = temp_dir("worker-oom");
    let mut cfg = config(&dir);
    cfg.memory_limit = 48 * 1024 * 1024;
    cfg.watchdog = Duration::from_secs(30);
    let luna = Luna::start(cfg, Arc::new(RecordingHost::default())).unwrap();
    luna.install(&format!("{base2}/WorkerOom.mjs"));
    let out = until(&luna, &dir, 45, |v| v["done"] == json!(true));
    assert!(out.get("fatal").is_none(), "{out}");
    assert_eq!(out["err"], Value::Null, "{out}");
    assert_eq!(out["ok"], json!(true), "{out}");
    assert_eq!(out["len"], json!(3_500_000), "{out}");
    assert!(out["frames"].as_u64().unwrap_or(0) > 50_000, "{out}");
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn worker_heavy_compute_does_not_block_sibling_plugin_or_main_thread() {
    let files: Files = Arc::default();
    let heavy_body = r#"
try {
	const workerSrc = `
		self.onmessage = ({ data }) => {
			if (data === "burn") {
				self.postMessage({ started: true });
				const until = performance.now() + 900;
				let acc = 0;
				while (performance.now() < until) {
					for (let i = 0; i < 2000; i++) acc += i * 0.5;
				}
				self.postMessage({ done: true, acc });
			}
		};
	`;
	const blobUrl = URL.createObjectURL(new Blob([workerSrc], { type: "text/javascript" }));
	unloads.add(() => URL.revokeObjectURL(blobUrl));
	const w = new Worker(blobUrl);
	unloads.add(() => w.terminate());
	w.onmessage = ({ data }) => {
		if (data?.started) R.workerStarted = true;
		if (data?.done) {
			R.workerDone = true;
			w.terminate();
		}
	};
	w.onerror = (ev) => fail("workerErr", ev.message);
	w.postMessage("burn");
} catch (e) {
	fail("heavyFatal", e);
}
"#;
    let sibling_body = r#"
let ticks = 0;
let last = performance.now();
let maxGap = 0;
const id = setInterval(() => {
	const now = performance.now();
	const gap = now - last;
	last = now;
	ticks++;
	if (ticks > 2 && gap > maxGap) {
		maxGap = gap;
		R.maxGapMs = Math.round(maxGap);
	}
	R.siblingTicks = ticks;
}, 30);
unloads.add(() => clearInterval(id));
"#;
    files.lock().unwrap().insert(
        "/HeavyWorker.json".into(),
        json!({ "name": "HeavyWorker", "version": "1.0.0", "hash": "hw1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/HeavyWorker.mjs".into(),
        format!("{HEADER}{heavy_body}").into_bytes(),
    );
    files.lock().unwrap().insert(
        "/SiblingProbe.json".into(),
        json!({ "name": "SiblingProbe", "version": "1.0.0", "hash": "sp1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/SiblingProbe.mjs".into(),
        format!("{HEADER}{sibling_body}").into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("worker-nonblock");
    let host = Arc::new(RecordingHost::default());
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.install(&format!("{base}/SiblingProbe.mjs"));
    until(&luna, &dir, 15, |v| {
        v["siblingTicks"].as_u64().unwrap_or(0) >= 2
    });
    luna.install(&format!("{base}/HeavyWorker.mjs"));
    // Wait until the worker signals it has entered the 900ms compute loop.
    let at_start = until(&luna, &dir, 15, |v| v["workerStarted"] == json!(true));
    assert!(at_start.get("heavyFatal").is_none(), "{at_start}");
    let ticks_before = at_start["siblingTicks"].as_u64().unwrap_or(0);
    // While the worker is busy for 900ms, the main Luna thread must stay responsive
    // (sync returns promptly) and the sibling plugin's 30ms timer must keep ticking.
    std::thread::sleep(Duration::from_millis(350));
    let t_sync = Instant::now();
    luna.sync(Duration::from_secs(5));
    let sync_ms = t_sync.elapsed().as_millis();
    assert!(
        sync_ms < 250,
        "main Luna thread was blocked during worker compute (sync took {sync_ms}ms)"
    );
    // Counted until the worker is done, not over a set time: a busy machine
    // runs a 30ms timer late.
    let mid = until(&luna, &dir, 15, |v| {
        v["siblingTicks"].as_u64().unwrap_or(0) >= ticks_before + 4
            || v["workerDone"] == json!(true)
    });
    assert!(
        mid["siblingTicks"].as_u64().unwrap_or(0) >= ticks_before + 4,
        "sibling plugin starved during worker compute: before={ticks_before} mid={mid}"
    );
    let out = until(&luna, &dir, 15, |v| v["workerDone"] == json!(true));
    assert!(out.get("workerErr").is_none(), "{out}");
    assert!(out.get("heavyFatal").is_none(), "{out}");
    // A thread the worker held would miss the whole 900ms; a busy machine
    // alone can miss a few hundred.
    let max_gap = out["maxGapMs"].as_u64().unwrap_or(9999);
    assert!(
        max_gap < 800,
        "sibling plugin froze during worker compute: maxGapMs={max_gap}ms ({out})"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn worker_terminate_interrupts_busy_loop_immediately() {
    let files: Files = Arc::default();
    let body = r#"
try {
	const workerSrc = `
		self.onmessage = () => {
			self.postMessage({ started: true });
			while (true) {}
		};
	`;
	const blobUrl = URL.createObjectURL(new Blob([workerSrc], { type: "text/javascript" }));
	unloads.add(() => URL.revokeObjectURL(blobUrl));
	const w = new Worker(blobUrl);
	unloads.add(() => w.terminate());
	w.onmessage = ({ data }) => {
		if (data?.started) {
			const t0 = performance.now();
			w.terminate();
			setTimeout(() => {
				R.terminateMs = Math.round(performance.now() - t0);
				R.terminatedCleanly = true;
			}, 40);
		}
	};
	w.postMessage("spin");
} catch (e) {
	fail("fatal", e);
}
"#;
    files.lock().unwrap().insert(
        "/SpinWorker.json".into(),
        json!({ "name": "SpinWorker", "version": "1.0.0", "hash": "sw1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/SpinWorker.mjs".into(),
        format!("{HEADER}{body}").into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("worker-term");
    let mut cfg = config(&dir);
    cfg.watchdog = Duration::from_secs(3);
    let luna = Luna::start(cfg, Arc::new(RecordingHost::default())).unwrap();
    luna.install(&format!("{base}/SpinWorker.mjs"));
    let out = until(&luna, &dir, 10, |v| v["terminatedCleanly"] == json!(true));
    assert!(out.get("fatal").is_none(), "{out}");
    assert!(
        out["terminateMs"].as_u64().unwrap_or(9999) < 1000,
        "terminate did not return promptly: {out}"
    );
    let status = luna
        .snapshot()
        .plugins
        .into_iter()
        .find(|p| p.name == "SpinWorker")
        .map(|p| p.status);
    assert_eq!(status, Some(PluginStatus::Running));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn worker_postmessage_is_not_throttled_when_window_is_hidden() {
    let files: Files = Arc::default();
    let body = r#"
try {
	const workerSrc = `
		self.onmessage = ({ data }) => {
			self.postMessage(data + 1);
		};
	`;
	const blobUrl = URL.createObjectURL(new Blob([workerSrc], { type: "text/javascript" }));
	unloads.add(() => URL.revokeObjectURL(blobUrl));
	const w = new Worker(blobUrl);
	unloads.add(() => w.terminate());
	const t0 = performance.now();
	let count = 0;
	w.onmessage = ({ data }) => {
		count = data;
		if (count >= 5) {
			R.elapsedMs = Math.round(performance.now() - t0);
			R.count = count;
			R.done = true;
			w.terminate();
		} else {
			w.postMessage(count);
		}
	};
	w.onerror = (ev) => fail("workerErr", ev.message);
	w.postMessage(0);
} catch (e) {
	fail("fatal", e);
}
"#;
    files.lock().unwrap().insert(
        "/HiddenWorker.json".into(),
        json!({ "name": "HiddenWorker", "version": "1.0.0", "hash": "hd1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/HiddenWorker.mjs".into(),
        format!("{HEADER}{body}").into_bytes(),
    );
    let base = serve(files);
    let dir = temp_dir("worker-hidden");
    let luna = Luna::start(config(&dir), Arc::new(RecordingHost::default())).unwrap();
    luna.set_hidden(true);
    luna.sync(Duration::from_secs(5));
    luna.install(&format!("{base}/HiddenWorker.mjs"));
    let out = until(&luna, &dir, 15, |v| v["done"] == json!(true));
    assert!(out.get("fatal").is_none(), "{out}");
    assert!(out.get("workerErr").is_none(), "{out}");
    assert_eq!(out["count"], json!(5), "{out}");
    assert!(
        out["elapsedMs"].as_u64().unwrap_or(99999) < 2000,
        "hidden window throttled Worker postMessage round-trips: {out}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn active_player_current_time_interpolates_smoothly_while_playing() {
    let files: Files = Arc::default();
    let body = r#"
try {
	const p = lib.PlayState.activePlayer;
	const s1 = lib.redux.store.getState();
	const t1 = p.currentTime;
	const sync1 = s1.playbackControls.latestCurrentTimeSyncTimestamp;
	await new Promise((r) => setTimeout(r, 90));
	const s2 = lib.redux.store.getState();
	const t2 = p.currentTime;
	const sync2 = s2.playbackControls.latestCurrentTimeSyncTimestamp;
	R.sameControls = s1.playbackControls === s2.playbackControls;
	R.sameSync = sync1 === sync2;
	R.t1 = t1;
	R.t2 = t2;
	R.delta = t2 - t1;
	R.done = true;
} catch (e) {
	fail("fatal", e);
	R.done = true;
}
"#;
    let host = Arc::new(RecordingHost::default());
    *host.snap.lock().unwrap() = PlaybackSnapshot {
        state: crate::luna::PlaybackState::Playing,
        desired_state: crate::luna::PlaybackState::Playing,
        position: 10.0,
        duration: Some(180.0),
        queue: Arc::new(vec![crate::luna::QueueEntry {
            id: "123".into(),
            uid: "123:0".into(),
            kind: "track".into(),
        }]),
        current_index: Some(0),
        ..Default::default()
    };
    let (luna, dir) = start_with("SmoothTime", body, files, host);
    let out = until(&luna, &dir, 15, |v| v["done"] == json!(true));
    assert!(out.get("fatal").is_none(), "{out}");
    assert_eq!(out["sameSync"], json!(true), "{out}");
    assert_eq!(
        out["sameControls"],
        json!(true),
        "playbackControls identity must stay stable between position ticks: {out}"
    );
    let delta = out["delta"].as_f64().unwrap_or(0.0);
    assert!(
        (0.05..0.5).contains(&delta),
        "activePlayer.currentTime should interpolate forward while PLAYING: {out}"
    );
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}
