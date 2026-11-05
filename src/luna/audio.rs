//! TIDAL audio for a plugin the user allowed to save it
//! ([`super::Access::SaveAudio`]): `MediaItem.download` writes a track to a
//! file the user picked, and `fetchMediaItemStream` hands the plugin the
//! stream's bytes as a Node `Readable`.
//!
//! * Only what [`super::LunaHost::audio_source`] gives: unencrypted streams.
//!   Protected ones (Dolby Atmos, any DRM) are refused there and never
//!   decrypted; plugins never see a stream URL.
//! * Files go only where the user picked in a file dialog for that plugin
//!   (`fsops` grants); the runtime opens a folder dialog first otherwise. A
//!   file is written beside its place as `.part` and renamed when whole.
//! * Everything runs on the runtime's worker threads, never the UI or the
//!   plugin thread, and stops when the plugin stops or the permission is
//!   revoked ([`close_plugin`]), or its runtime stops ([`stop_runtime`]).
//! * Everything belongs to a plugin of one runtime ([`RuntimeId`]): a
//!   plugin's name is unique only within its runtime, and when Luna
//!   restarts the old runtime stops its plugins while the new one already
//!   runs them.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use super::RuntimeId;
use super::host::{AudioParts, AudioSource};

/// The most bytes one `read` hands the plugin.
pub const CHUNK: usize = 512 * 1024;
/// Streams one plugin may have open at once.
const MAX_PER_PLUGIN: usize = 8;

/// Whose a stream, a download or a chosen folder is: a plugin of one
/// runtime.
type Owner = (RuntimeId, String);

fn owner(runtime: RuntimeId, plugin: &str) -> Owner {
    (runtime, plugin.to_string())
}

enum Part {
    Url(String),
    Bytes(Vec<u8>),
}

struct Session {
    owner: Owner,
    parts: VecDeque<Part>,
    current: Option<Box<dyn Read + Send>>,
}

/// An open stream: the stream, and the flag that ends it (outside the
/// stream's lock, which a read holds while it waits for the network).
struct Open {
    owner: Owner,
    stop: Arc<AtomicBool>,
    session: Arc<Mutex<Session>>,
}

struct Hub {
    next: u32,
    next_job: u64,
    /// Open streams by handle (the hub is never held while a stream is
    /// read).
    sessions: HashMap<u32, Open>,
    /// Songs being saved or drained, each with the flag that stops it.
    jobs: HashMap<u64, (Owner, Arc<AtomicBool>)>,
    /// (owner, track) -> (bytes so far, total when known).
    progress: HashMap<(Owner, String), (u64, Option<u64>)>,
    /// Folders the user chose instead of the one a plugin named:
    /// (owner, named folder) -> chosen folder, so the next song for the
    /// same folder goes there without asking again.
    redirects: HashMap<(Owner, PathBuf), PathBuf>,
}

static HUB: LazyLock<Mutex<Hub>> = LazyLock::new(|| {
    Mutex::new(Hub {
        next: 0,
        next_job: 0,
        sessions: HashMap::new(),
        jobs: HashMap::new(),
        progress: HashMap::new(),
        redirects: HashMap::new(),
    })
});

fn hub() -> std::sync::MutexGuard<'static, Hub> {
    HUB.lock().unwrap_or_else(|e| e.into_inner())
}

/// A save or drain under way: its stop flag; dropping it takes it off the
/// list.
struct Job {
    id: u64,
    stop: Arc<AtomicBool>,
}

impl Job {
    fn start(owner: &Owner) -> Job {
        let mut h = hub();
        h.next_job += 1;
        let id = h.next_job;
        let stop = Arc::new(AtomicBool::new(false));
        h.jobs.insert(id, (owner.clone(), stop.clone()));
        Job { id, stop }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        hub().jobs.remove(&self.id);
    }
}

/// The stream client: no limit on the whole download (a hi-res album
/// track is large), but a connection must come up in time.
fn client() -> Result<reqwest::blocking::Client, String> {
    static CLIENT: LazyLock<Result<reqwest::blocking::Client, String>> = LazyLock::new(|| {
        reqwest::blocking::Client::builder()
            .user_agent(concat!("Tidalfast/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(None)
            .build()
            .map_err(|e| e.to_string())
    });
    CLIENT.clone()
}

fn parts_of(source: AudioSource) -> VecDeque<Part> {
    match source.parts {
        AudioParts::Urls(urls) => urls.into_iter().map(Part::Url).collect(),
        AudioParts::Bytes(bytes) => VecDeque::from([Part::Bytes(bytes)]),
    }
}

/// Opens the next part; its length when the server says.
fn open(part: Part) -> Result<(Box<dyn Read + Send>, Option<u64>), String> {
    match part {
        Part::Bytes(b) => {
            let n = b.len() as u64;
            Ok((Box::new(std::io::Cursor::new(b)), Some(n)))
        }
        Part::Url(url) => {
            let response = client()?
                .get(&url)
                .send()
                .and_then(|r| r.error_for_status())
                // The URL is signed: it never goes into a message.
                .map_err(|e| {
                    format!(
                        "EIO: TIDAL's stream could not be read ({})",
                        e.without_url()
                    )
                })?;
            let n = response.content_length();
            Ok((Box::new(response), n))
        }
    }
}

/// A stream for `fetchMediaItemStream` of `runtime`'s `plugin`; read it
/// with [`read`].
pub fn open_stream(runtime: RuntimeId, plugin: &str, source: AudioSource) -> Result<u32, String> {
    let owner = owner(runtime, plugin);
    let mut h = hub();
    if h.sessions.values().filter(|o| o.owner == owner).count() >= MAX_PER_PLUGIN {
        return Err("EMFILE: too many open TIDAL streams for this plugin".into());
    }
    h.next += 1;
    let handle = h.next;
    let session = Arc::new(Mutex::new(Session {
        owner: owner.clone(),
        parts: parts_of(source),
        current: None,
    }));
    h.sessions.insert(
        handle,
        Open {
            owner,
            stop: Arc::new(AtomicBool::new(false)),
            session,
        },
    );
    Ok(handle)
}

/// The next bytes of stream `handle` (at most [`CHUNK`]); `None` at the end.
/// Blocks on the network: worker threads only.
pub fn read(runtime: RuntimeId, plugin: &str, handle: u32) -> Result<Option<Vec<u8>>, String> {
    let owner = owner(runtime, plugin);
    let (session, stop) = hub()
        .sessions
        .get(&handle)
        .filter(|o| o.owner == owner)
        .map(|o| (o.session.clone(), o.stop.clone()))
        .ok_or("EBADF: no such TIDAL stream")?;
    let mut s = session.lock().unwrap_or_else(|e| e.into_inner());
    if s.owner != owner {
        return Err("EBADF: no such TIDAL stream".into());
    }
    let mut buf = vec![0u8; CHUNK];
    loop {
        if stop.load(Ordering::Acquire) {
            return Err("ECANCELED: the plugin stopped or its permission was taken back".into());
        }
        if s.current.is_none() {
            let Some(part) = s.parts.pop_front() else {
                drop(s);
                close(runtime, plugin, handle);
                return Ok(None);
            };
            s.current = Some(open(part)?.0);
        }
        let n = s
            .current
            .as_mut()
            .map(|r| r.read(&mut buf))
            .transpose()
            .map_err(|e| format!("EIO: {e}"))?
            .unwrap_or(0);
        if n == 0 {
            s.current = None;
            continue;
        }
        buf.truncate(n);
        return Ok(Some(buf));
    }
}

pub fn close(runtime: RuntimeId, plugin: &str, handle: u32) {
    let owner = owner(runtime, plugin);
    let mut h = hub();
    if h.sessions.get(&handle).is_some_and(|o| o.owner == owner) {
        h.sessions.remove(&handle);
    }
}

/// Stops what `stops` picks: its streams end, its saves and drains stop,
/// and what was kept for it goes.
fn stop_where(stops: impl Fn(&Owner) -> bool) {
    let mut h = hub();
    h.sessions.retain(|_, o| {
        let keep = !stops(&o.owner);
        if !keep {
            o.stop.store(true, Ordering::Release);
        }
        keep
    });
    for (o, stop) in h.jobs.values() {
        if stops(o) {
            stop.store(true, Ordering::Release);
        }
    }
    h.progress.retain(|(o, _), _| !stops(o));
    h.redirects.retain(|(o, _), _| !stops(o));
}

/// `runtime`'s `plugin` stopped, or its permission was taken back: its
/// streams and downloads end.
pub fn close_plugin(runtime: RuntimeId, plugin: &str) {
    let owner = owner(runtime, plugin);
    stop_where(|o| *o == owner);
}

/// `runtime` stopped: what is left of its plugins' streams and downloads
/// ends.
pub fn stop_runtime(runtime: RuntimeId) {
    stop_where(|(r, _)| *r == runtime);
}

/// How far the download of `track` by `runtime`'s `plugin` is: (bytes,
/// total).
pub fn progress(runtime: RuntimeId, plugin: &str, track: &str) -> Option<(u64, Option<u64>)> {
    hub()
        .progress
        .get(&(owner(runtime, plugin), track.to_string()))
        .copied()
}

/// The folder the user chose for `runtime`'s `plugin` when it named
/// `asked`.
pub fn redirect(runtime: RuntimeId, plugin: &str, asked: &Path) -> Option<PathBuf> {
    hub()
        .redirects
        .get(&(owner(runtime, plugin), asked.to_path_buf()))
        .cloned()
}

pub fn remember_redirect(runtime: RuntimeId, plugin: &str, asked: &Path, chosen: &Path) {
    let mut h = hub();
    if h.redirects.len() > 64 {
        h.redirects.clear();
    }
    h.redirects.insert(
        (owner(runtime, plugin), asked.to_path_buf()),
        chosen.to_path_buf(),
    );
}

/// A file name a plugin gave, made safe to put in a chosen folder: no
/// folders, nothing Windows refuses in a name.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').to_string();
    if cleaned.is_empty() || cleaned == ".." {
        "song".into()
    } else {
        cleaned
    }
}

/// The file name with the extension the bytes really have (a DASH stream
/// is an MP4, whatever name the plugin chose).
pub fn with_extension(path: &Path, source: &AudioSource) -> PathBuf {
    let known = ["flac", "m4a", "mp4", "mp3", "wav", "aac"];
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case(&source.extension) => path.to_path_buf(),
        Some(e) if known.iter().any(|k| e.eq_ignore_ascii_case(k)) => {
            path.with_extension(&source.extension)
        }
        _ => {
            let mut name = path.as_os_str().to_os_string();
            name.push(".");
            name.push(&source.extension);
            PathBuf::from(name)
        }
    }
}

/// Reads a track's stream to its end and drops every byte (a plugin's
/// stream that only sinks dropping every chunk consume, such as a kick of
/// TIDAL's CDN after a stall); how many bytes came. Nothing is kept.
/// Blocks: worker threads only.
pub fn drain(runtime: RuntimeId, plugin: &str, source: AudioSource) -> Result<u64, String> {
    let job = Job::start(&owner(runtime, plugin));
    let mut done = 0u64;
    let mut buf = vec![0u8; 256 * 1024];
    for part in parts_of(source) {
        let (mut reader, _) = open(part)?;
        loop {
            if job.stopped() {
                return Err("ECANCELED: the plugin stopped".into());
            }
            let n = reader.read(&mut buf).map_err(|e| format!("EIO: {e}"))?;
            if n == 0 {
                break;
            }
            done += n as u64;
        }
    }
    Ok(done)
}

/// Write track `track` for `runtime`'s `plugin` to `target` (already
/// checked to be where the user let this plugin write). Blocks: worker
/// threads only.
/// The tags `MediaItem.download` writes into a song, as Luna's downloads
/// do (its `flacTags()`: through `flac-stream-tagger` into a FLAC, as MP4
/// tags into a DASH download, see [`super::mp4`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlacTags {
    /// `KEY=value` Vorbis comments, in order.
    pub comments: Vec<String>,
    /// The cover's image file (front cover), when it could be fetched.
    pub cover: Option<Vec<u8>>,
}

const FLAC_VORBIS_COMMENT: u8 = 4;
const FLAC_PICTURE: u8 = 6;
const FLAC_FRONT_COVER: u32 = 3;
/// A metadata block's length is 24 bits.
const FLAC_MAX_BLOCK: usize = 0xFF_FFFF;

/// A PICTURE block's data for an image, as `flac-stream-tagger` writes it
/// (mime type and size read from the image, no description, 24-bit colour,
/// no palette); `None` for what is not an image or is too big for a block.
fn flac_picture(image: &[u8]) -> Option<Vec<u8>> {
    let reader = image::ImageReader::new(std::io::Cursor::new(image))
        .with_guessed_format()
        .ok()?;
    let mime = reader.format()?.to_mime_type();
    let (width, height) = reader.into_dimensions().ok()?;
    let mut out = Vec::with_capacity(image.len() + 64);
    out.extend_from_slice(&FLAC_FRONT_COVER.to_be_bytes());
    out.extend_from_slice(&(mime.len() as u32).to_be_bytes());
    out.extend_from_slice(mime.as_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    for v in [width, height, 24, 0, image.len() as u32] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(image);
    (out.len() <= FLAC_MAX_BLOCK).then_some(out)
}

/// A FLAC file's metadata with Luna's tags: its Vorbis comment replaced by
/// one with `tags.comments` (empty vendor string), the cover put in as its
/// front-cover picture in place of the file's, the other blocks kept, all
/// in block-type order. `header` is the file from its start; the answer is
/// the new header and how many bytes of `header` it replaces, or `None`
/// when `header` is no FLAC or its metadata does not end within it.
fn flac_with_tags(header: &[u8], tags: &FlacTags) -> Option<(Vec<u8>, usize)> {
    if header.get(..4)? != b"fLaC" {
        return None;
    }
    let mut vorbis = Vec::new();
    vorbis.extend_from_slice(&0u32.to_le_bytes());
    vorbis.extend_from_slice(&(tags.comments.len() as u32).to_le_bytes());
    for c in &tags.comments {
        vorbis.extend_from_slice(&(c.len() as u32).to_le_bytes());
        vorbis.extend_from_slice(c.as_bytes());
    }
    let mut blocks: Vec<(u8, Vec<u8>)> = vec![(FLAC_VORBIS_COMMENT, vorbis)];
    let picture = tags.cover.as_deref().and_then(flac_picture);
    let mut picture_type = picture.as_ref().map(|_| FLAC_FRONT_COVER);
    if let Some(p) = picture {
        blocks.push((FLAC_PICTURE, p));
    }
    let mut at = 4;
    loop {
        let h = header.get(at..at + 4)?;
        let kind = h[0] & 0x7F;
        if kind == 0x7F {
            break;
        }
        let len = usize::from(h[1]) << 16 | usize::from(h[2]) << 8 | usize::from(h[3]);
        let data = header.get(at + 4..at + 4 + len)?;
        at += 4 + len;
        match kind {
            FLAC_VORBIS_COMMENT => {}
            // A picture of another type than the last one kept stays.
            FLAC_PICTURE => {
                let t = u32::from_be_bytes(data.get(..4)?.try_into().ok()?);
                if picture_type != Some(t) {
                    picture_type = Some(t);
                    blocks.push((kind, data.to_vec()));
                }
            }
            _ => blocks.push((kind, data.to_vec())),
        }
        if h[0] & 0x80 != 0 {
            break;
        }
    }
    blocks.sort_by_key(|(kind, _)| *kind);
    if blocks.iter().any(|(_, d)| d.len() > FLAC_MAX_BLOCK) {
        return None;
    }
    let mut out = b"fLaC".to_vec();
    let last = blocks.len() - 1;
    for (i, (kind, data)) in blocks.iter().enumerate() {
        let len = data.len();
        out.push(if i == last { kind | 0x80 } else { *kind });
        out.extend_from_slice(&[(len >> 16) as u8, (len >> 8) as u8, len as u8]);
        out.extend_from_slice(data);
    }
    Some((out, at))
}

/// Writes Luna's tags into the FLAC file at `path` (see [`flac_with_tags`]);
/// a file that is no FLAC is left as it is.
fn tag_flac_file(path: &Path, tags: &FlacTags) -> Result<(), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("EIO: {e}"))?;
    let mut header = Vec::new();
    // The metadata comes first and is small next to the audio; a cover
    // of a few megabytes fits in what is read here.
    (&mut file)
        .take(32 * 1024 * 1024)
        .read_to_end(&mut header)
        .map_err(|e| format!("EIO: {e}"))?;
    let Some((new_header, old_len)) = flac_with_tags(&header, tags) else {
        return Ok(());
    };
    let mut tagged_name = path.as_os_str().to_os_string();
    tagged_name.push(".tags");
    let tagged = PathBuf::from(tagged_name);
    let result = (|| {
        let mut out = std::fs::File::create(&tagged).map_err(|e| format!("EIO: {e}"))?;
        out.write_all(&new_header)
            .and_then(|()| out.write_all(&header[old_len..]))
            .and_then(|()| std::io::copy(&mut file, &mut out).map(drop))
            .and_then(|()| out.sync_all())
            .map_err(|e| format!("EIO: {e}"))?;
        drop(out);
        drop(file);
        std::fs::rename(&tagged, path).map_err(|e| format!("EIO: {e}"))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tagged);
    }
    result
}

pub fn save(
    runtime: RuntimeId,
    plugin: &str,
    track: &str,
    source: AudioSource,
    target: &Path,
    tags: Option<&FlacTags>,
) -> Result<(), String> {
    let flac = source.extension == "flac";
    let mp4 = source.extension == "m4a";
    let owner = owner(runtime, plugin);
    let job = Job::start(&owner);
    let key = (owner, track.to_string());
    let part = {
        let mut name = target.as_os_str().to_os_string();
        name.push(".part");
        PathBuf::from(name)
    };
    let result = (|| {
        let mut file =
            std::fs::File::create(&part).map_err(|e| format!("EACCES: {}: {e}", part.display()))?;
        let mut parts = parts_of(source);
        let single = parts.len() == 1;
        let mut done = 0u64;
        let mut buf = vec![0u8; 256 * 1024];
        while let Some(next) = parts.pop_front() {
            let (mut reader, len) = open(next)?;
            let total = if single { len } else { None };
            loop {
                if job.stopped() {
                    return Err(
                        "ECANCELED: the plugin stopped or its permission was taken back".into(),
                    );
                }
                let n = reader.read(&mut buf).map_err(|e| format!("EIO: {e}"))?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])
                    .map_err(|e| format!("EIO: {}: {e}", part.display()))?;
                done += n as u64;
                hub().progress.insert(key.clone(), (done, total));
            }
        }
        file.sync_all().map_err(|e| format!("EIO: {e}"))?;
        drop(file);
        if let Some(tags) = tags.filter(|_| flac) {
            tag_flac_file(&part, tags)?;
        }
        // A DASH stream comes as a fragmented MP4: Luna remuxes it to a
        // standard one and writes its tags there (`finalizeDashDownload`).
        if mp4 {
            super::mp4::finalize_dash(&part, tags)?;
        }
        std::fs::rename(&part, target).map_err(|e| format!("EIO: {}: {e}", target.display()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    hub().progress.remove(&key);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(b: &[u8]) -> AudioSource {
        AudioSource {
            mime: "audio/wav".into(),
            codec: "pcm".into(),
            extension: "wav".into(),
            parts: AudioParts::Bytes(b.to_vec()),
        }
    }

    #[test]
    fn a_stream_is_read_to_its_end_by_its_plugin_only() {
        let rt = RuntimeId::unique();
        let h = open_stream(rt, "audio-a", bytes(b"made-up audio")).unwrap();
        assert!(
            read(rt, "audio-b", h).is_err(),
            "another plugin cannot read it"
        );
        assert!(
            read(RuntimeId::unique(), "audio-a", h).is_err(),
            "nor another runtime's plugin of the same name"
        );
        assert_eq!(read(rt, "audio-a", h).unwrap().unwrap(), b"made-up audio");
        assert_eq!(read(rt, "audio-a", h).unwrap(), None);
        assert!(read(rt, "audio-a", h).is_err(), "closed at its end");
    }

    #[test]
    fn stopping_the_plugin_ends_its_streams() {
        let rt = RuntimeId::unique();
        let h = open_stream(rt, "audio-c", bytes(b"x")).unwrap();
        close_plugin(rt, "audio-c");
        assert!(read(rt, "audio-c", h).is_err());
    }

    /// One runtime stopping its plugin, or stopping altogether, leaves
    /// another runtime's plugin of the same name alone.
    #[test]
    fn a_runtime_stops_only_its_own_plugins_streams() {
        let (old, new) = (RuntimeId::unique(), RuntimeId::unique());
        let h = open_stream(new, "audio-same", bytes(b"still here")).unwrap();
        remember_redirect(new, "audio-same", Path::new("/named"), Path::new("/chosen"));
        let gone = open_stream(old, "audio-same", bytes(b"x")).unwrap();
        close_plugin(old, "audio-same");
        stop_runtime(old);
        assert!(read(old, "audio-same", gone).is_err());
        assert_eq!(
            redirect(new, "audio-same", Path::new("/named")),
            Some(PathBuf::from("/chosen"))
        );
        assert_eq!(read(new, "audio-same", h).unwrap().unwrap(), b"still here");
        stop_runtime(new);
        assert_eq!(redirect(new, "audio-same", Path::new("/named")), None);
    }

    #[test]
    fn a_saved_file_appears_whole_with_the_real_extension() {
        let dir = std::env::temp_dir().join(format!("tf-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rt = RuntimeId::unique();
        let source = bytes(b"RIFF made-up");
        let target = with_extension(&dir.join("Song.flac"), &source);
        assert_eq!(target, dir.join("Song.wav"));
        save(rt, "audio-d", "1", source, &target, None).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"RIFF made-up");
        assert!(!dir.join("Song.wav.part").exists());
        assert!(progress(rt, "audio-d", "1").is_none());
        assert!(
            hub().jobs.values().all(|(o, _)| o.0 != rt),
            "the save is off the list"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A FLAC with a STREAMINFO, the stream's own Vorbis comment, a picture
    /// and padding (the last block), then `audio`.
    fn made_up_flac(audio: &[u8]) -> Vec<u8> {
        let mut f = b"fLaC".to_vec();
        f.extend_from_slice(&[0, 0, 0, 34]);
        f.extend_from_slice(&[7; 34]);
        let old = b"\x05\0\0\0TIDAL\x01\0\0\0\x09\0\0\0TITLE=Old";
        f.extend_from_slice(&[4, 0, 0, old.len() as u8]);
        f.extend_from_slice(old);
        let pic = [0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0];
        f.extend_from_slice(&[6, 0, 0, pic.len() as u8]);
        f.extend_from_slice(&pic);
        f.extend_from_slice(&[0x81, 0, 0, 2, 0, 0]);
        f.extend_from_slice(audio);
        f
    }

    /// A metadata block: its type, whether it is the last, its data.
    type Block = (u8, bool, Vec<u8>);

    /// The blocks of a FLAC's metadata, and the rest.
    fn flac_blocks(f: &[u8]) -> (Vec<Block>, Vec<u8>) {
        assert_eq!(&f[..4], b"fLaC");
        let mut at = 4;
        let mut out = Vec::new();
        loop {
            let h = &f[at..at + 4];
            let len = usize::from(h[1]) << 16 | usize::from(h[2]) << 8 | usize::from(h[3]);
            out.push((
                h[0] & 0x7F,
                h[0] & 0x80 != 0,
                f[at + 4..at + 4 + len].to_vec(),
            ));
            at += 4 + len;
            if h[0] & 0x80 != 0 {
                return (out, f[at..].to_vec());
            }
        }
    }

    /// Luna's downloads tag a FLAC as `flac-stream-tagger` does: a Vorbis
    /// comment with an empty vendor in place of the stream's, the cover as
    /// its front-cover picture in place of the stream's (mime type and size
    /// from the image, 24-bit colour), the other blocks kept, blocks in type
    /// order with the last one marked, and the audio as it was. A file that
    /// is no FLAC (the demo's WAV) is saved as it came.
    #[test]
    fn a_saved_flac_carries_lunas_tags_and_cover() {
        let dir = std::env::temp_dir().join(format!("tf-audio-tags-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut png = Vec::new();
        image::RgbImage::new(2, 3)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let tags = FlacTags {
            comments: vec![
                "TITLE=Made-up song".into(),
                "ARTIST=A".into(),
                "ARTIST=B".into(),
            ],
            cover: Some(png.clone()),
        };
        let rt = RuntimeId::unique();
        let source = AudioSource {
            mime: "audio/flac".into(),
            codec: "flac".into(),
            extension: "flac".into(),
            parts: AudioParts::Bytes(made_up_flac(b"frames")),
        };
        let target = dir.join("Song.flac");
        save(rt, "audio-t", "1", source, &target, Some(&tags)).unwrap();
        let (blocks, audio) = flac_blocks(&std::fs::read(&target).unwrap());
        assert_eq!(audio, b"frames");
        let kinds: Vec<_> = blocks.iter().map(|(k, last, _)| (*k, *last)).collect();
        assert_eq!(kinds, [(0, false), (1, false), (4, false), (6, true)]);
        assert_eq!(blocks[0].2, [7; 34]);
        let mut vorbis = vec![0, 0, 0, 0, 3, 0, 0, 0];
        for c in &tags.comments {
            vorbis.extend_from_slice(&(c.len() as u32).to_le_bytes());
            vorbis.extend_from_slice(c.as_bytes());
        }
        assert_eq!(blocks[2].2, vorbis);
        let mut picture = vec![0, 0, 0, 3, 0, 0, 0, 9];
        picture.extend_from_slice(b"image/png");
        for v in [0u32, 2, 3, 24, 0, png.len() as u32] {
            picture.extend_from_slice(&v.to_be_bytes());
        }
        picture.extend_from_slice(&png);
        assert_eq!(blocks[3].2, picture);
        assert!(!dir.join("Song.flac.part").exists() && !dir.join("Song.flac.part.tags").exists());
        // No cover: the stream's own picture stays.
        let source = AudioSource {
            mime: "audio/flac".into(),
            codec: "flac".into(),
            extension: "flac".into(),
            parts: AudioParts::Bytes(made_up_flac(b"frames")),
        };
        let plain = FlacTags {
            comments: vec!["TITLE=T".into()],
            cover: None,
        };
        save(rt, "audio-t", "2", source, &target, Some(&plain)).unwrap();
        let (blocks, _) = flac_blocks(&std::fs::read(&target).unwrap());
        let kinds: Vec<_> = blocks.iter().map(|(k, last, _)| (*k, *last)).collect();
        assert_eq!(kinds, [(0, false), (1, false), (4, false), (6, true)]);
        assert_eq!(blocks[3].2, [0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0]);
        // Not a FLAC: as it came.
        let wav = dir.join("Song.wav");
        save(
            rt,
            "audio-t",
            "3",
            bytes(b"RIFF made-up"),
            &wav,
            Some(&plain),
        )
        .unwrap();
        assert_eq!(std::fs::read(&wav).unwrap(), b"RIFF made-up");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
