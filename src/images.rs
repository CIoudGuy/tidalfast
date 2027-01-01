//! Album art: fetched once, kept on disk, and drawn from a copy scaled to
//! the pixels each cover covers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use egui::load::{
    Bytes, BytesLoadResult, BytesLoader, BytesPoll, ImageLoadResult, ImageLoader, ImagePoll,
    LoadError, SizeHint,
};
use sha1::{Digest, Sha1};

use crate::http::Http;
use crate::runtime_gate::RuntimeGate;

/// Maximum artwork bytes held in memory.
///
/// Time-based eviction does not work here: after creating a texture, egui no
/// longer requests its source bytes. Visible images were therefore evicted and
/// reloaded every two and a half minutes (#129).
///
/// Size-based eviction keeps visible images stable.
///
/// It counts the textures of painted covers, which are on the GPU, and the
/// encoded bytes of covers still waiting to be painted. A card's cover is
/// scaled to the 192 or so pixels it covers and holds about 200 KB, and a
/// song row's about 20 KB, so a few pages of cards, or two 550-song
/// playlists scrolled end to end, stay inside it.
///
/// It is also what the process holds for them: the OpenGL driver keeps its
/// own copy of every texture in system memory, mipmaps and all, and keeps
/// the memory of a deleted texture for the next one rather than give it
/// back. So the most ever held at once is what stays. Covers painted in the
/// last [`ON_SCREEN`] are kept over it, so a page showing more than fits
/// never loses its own covers.
const HELD_BYTES: usize = 32 * 1024 * 1024;
/// Artwork painted this recently is on screen, or was a moment ago, and is
/// never let go of.
const ON_SCREEN: Duration = Duration::from_secs(2);
const MAX_ART_BYTES: usize = 8 * 1024 * 1024;
/// Maximum artwork bytes retained in the on-disk cache before oldest files are
/// evicted (LRU by file modification time).
const DISK_CACHE_MAX_BYTES: u64 = 512 * 1024 * 1024;
/// Minimum interval between periodic background disk-cache sweeps.
const DISK_SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// Age threshold before a periodic sweep removes leftover `.part` temp files.
const STALE_PART_AGE: Duration = Duration::from_secs(60);
/// Maximum failed or retry-tracked entries kept by [`SoftenedCovers`].
const MAX_SOFTENED_TRACKED: usize = 256;

static ART_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_part_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(format!(
        ".{}-{}.part",
        std::process::id(),
        ART_TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    path.with_file_name(name)
}

fn parse_part_pid_seq(path: &Path) -> Option<(u32, u64)> {
    let stem = path.file_stem()?.to_str()?;
    let suffix = stem.rsplit('.').next()?;
    let (pid, seq) = suffix.split_once('-')?;
    Some((pid.parse().ok()?, seq.parse().ok()?))
}

#[derive(Clone, Copy)]
enum PartSweepPolicy {
    /// Startup sweep: remove legacy `.part` files, files from another PID, or
    /// files from this PID created before `min_seq`.
    Startup { min_seq: u64 },
    /// Periodic sweep: remove `.part` files older than `min_age`.
    OlderThan(Duration),
}

fn sweep_disk_cache(dir: &Path, max_bytes: u64, policy: PartSweepPolicy) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    let current_pid = std::process::id();
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total: u64 = 0;
    for entry in read.filter_map(Result::ok) {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if path.extension().is_some_and(|ext| ext == "part") {
            let stale = match policy {
                PartSweepPolicy::Startup { min_seq } => match parse_part_pid_seq(&path) {
                    Some((pid, seq)) => pid != current_pid || seq < min_seq,
                    None => true,
                },
                PartSweepPolicy::OlderThan(min_age) => {
                    now.duration_since(modified).is_ok_and(|age| age >= min_age)
                }
            };
            if stale {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        let size = meta.len();
        total = total.saturating_add(size);
        files.push((path, size, modified));
    }
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, size, _) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

struct SweepGuard(Arc<AtomicBool>);

impl Drop for SweepGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// How long another copy of the same artwork goes on being painted without
/// a copy of a cover before that copy is let go: a panel being resized leaves
/// a copy behind at each step. It is measured from the artwork's latest
/// paint, not the clock, so copies painted together stay together however
/// long the window then sits idle.
const SUPERSEDED: Duration = Duration::from_secs(5);

/// How scaled covers are sampled: plain linear, no mipmaps. A copy is made
/// on the CPU with a Lanczos filter at the pixels it is drawn at (within
/// [`COVER_STEP`]), so the GPU samples it close to one texel per pixel and
/// has no use for a prefiltered chain, which would add a third to the
/// texture and, in the OpenGL driver's own system-memory copy, to the
/// process. A copy standing in for a moment at another size is the only
/// case that is not 1:1.
/// Every painter of a scaled cover must use these same options: egui keys
/// its textures by URI and options, so a second set would upload the cover
/// twice.
pub const COVER_TEXTURE: egui::TextureOptions = egui::TextureOptions::LINEAR;

/// How artwork drawn as it is, not scaled to its pixels (a picked cover
/// file, a picture that is not fetched over the network), is sampled: it
/// may be far larger than its place, so it needs mipmaps.
pub const COVER_UNSCALED: egui::TextureOptions =
    egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));

/// A cover's GPU texture, RGBA, without mipmaps. Once the texture exists the
/// decoded image is let go (see [`forget_decoded`]), so this is all a
/// painted cover holds.
fn texture_bytes(width: usize, height: usize) -> usize {
    width.saturating_mul(height).saturating_mul(4)
}

/// The step, in pixels, between the sizes of the copies of a cover.
pub const COVER_STEP: u32 = 16;

/// The side, in pixels, of the copy of a cover drawn `pixels` wide: the next
/// step of [`COVER_STEP`] up, so a panel being resized makes a few copies
/// rather than one per pixel, and a copy is never more than 15 pixels, a
/// few percent for a card, off the size it is drawn at.
pub fn cover_pixels(pixels: f32) -> u32 {
    let pixels = pixels.ceil().max(1.0) as u32;
    pixels.div_ceil(COVER_STEP) * COVER_STEP
}

/// The URI of `url`'s artwork scaled to `pixels` on its longer side. The
/// suffix is a URL fragment, so it never reaches the server; [`CoverScaler`]
/// answers for it.
pub fn scaled_uri(url: &str, pixels: u32) -> String {
    format!("{url}{SCALED}{pixels}")
}

const SCALED: &str = "#tidalfast-px=";
/// Follows the pixel size in a [`filtered_uri`]: the CSS colour functions
/// the copy is recoloured with.
const FILTERED: &str = ";filter=";

/// [`scaled_uri`] with a theme's colour `filter` (`sepia(.95)
/// hue-rotate(256deg)`) applied to the copy while it is made, so the picture
/// is drawn recoloured the way a browser draws it.
pub fn filtered_uri(url: &str, pixels: u32, filter: &crate::css_filter::ColorFilter) -> String {
    format!("{url}{SCALED}{pixels}{FILTERED}{}", filter.css())
}

/// The artwork URL and pixel size in a [`scaled_uri`].
fn parse_scaled(uri: &str) -> Option<(&str, u32)> {
    let (url, pixels) = uri.rsplit_once(SCALED)?;
    let pixels = pixels.split_once(FILTERED).map_or(pixels, |(p, _)| p);
    let pixels = pixels.parse().ok().filter(|pixels| *pixels > 0)?;
    is_http(url).then_some((url, pixels))
}

/// The colour filter in a [`filtered_uri`].
fn parse_filter(uri: &str) -> Option<crate::css_filter::ColorFilter> {
    let (_, tail) = uri.rsplit_once(SCALED)?;
    crate::css_filter::ColorFilter::parse(tail.split_once(FILTERED)?.1)
}

/// Lets go of the decoded copy of `url` that egui's image loaders keep in
/// system memory after its texture is on the GPU. egui keeps the texture,
/// and asks for the image again only if it needs another texture of it;
/// the bytes then come back from the disk cache, off the UI thread.
///
/// Only the image loaders forget: egui's own `reduce_texture_memory` would
/// also forget the bytes loader's entry, and with it the size the artwork
/// budget evicts by, leaving the texture held for good.
pub fn forget_decoded(ctx: &egui::Context, url: &str) {
    for loader in ctx.loaders().image.lock().iter() {
        loader.forget(url);
    }
}

/// What this loader answers for. egui offers it every URI, and artwork that
/// is not fetched over the network belongs to another loader.
fn is_http(uri: &str) -> bool {
    uri.starts_with("https://") || uri.starts_with("http://")
}

/// Whether `url` is a plain-HTTP loopback address without embedded credentials
/// (used by local mock HTTP servers in tests or local dev servers).
fn is_loopback_http(url: &str) -> bool {
    url::Url::parse(url).ok().is_some_and(|u| {
        u.scheme() == "http"
            && u.username().is_empty()
            && u.password().is_none()
            && matches!(
                u.host_str(),
                Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
            )
    })
}

/// Whether redirecting from `initial` to `target` is safe.
///
/// Remote requests may only redirect to safe remote HTTPS URLs (rejecting
/// plain HTTP, credentials, loopback, private, link-local, CGNAT, ULA, and
/// IPv4-mapped IPv6 targets). Local loopback HTTP requests (such as mock HTTP
/// servers in tests) may redirect within loopback or to safe remote HTTPS URLs.
fn redirect_target_allowed(initial: &str, target: &str) -> bool {
    if crate::luna::themes::is_safe_remote_https_url(target) {
        return true;
    }
    is_loopback_http(initial) && is_loopback_http(target)
}

fn art_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("too many redirects");
        }
        let initial = attempt.previous().first().map_or("", reqwest::Url::as_str);
        if redirect_target_allowed(initial, attempt.url().as_str()) {
            attempt.follow()
        } else {
            attempt.error("unsafe artwork redirect")
        }
    })
}

/// Builds the HTTP client used by [`ArtLoader`], enforcing `art_redirect_policy`
/// while matching the app's proxy and timeout settings.
pub fn build_art_client(proxy: &crate::settings::ProxyConfig) -> Result<reqwest::Client, String> {
    let builder =
        reqwest::Client::builder().user_agent(concat!("Tidalfast/", env!("CARGO_PKG_VERSION")));
    let builder = match proxy {
        crate::settings::ProxyConfig::Invalid(error) => return Err(error.clone()),
        crate::settings::ProxyConfig::Off => builder.no_proxy(),
        crate::settings::ProxyConfig::System => builder,
        crate::settings::ProxyConfig::Http(manual)
        | crate::settings::ProxyConfig::Socks(manual) => builder.proxy(
            manual
                .reqwest_proxy()
                .map_err(|error| error.without_url().to_string())?,
        ),
    };
    builder
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(20))
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .http2_keep_alive_interval(Some(Duration::from_secs(30)))
        .http2_keep_alive_timeout(Duration::from_secs(10))
        .pool_idle_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(30))
        .redirect(art_redirect_policy())
        .build()
        .map_err(|error| error.without_url().to_string())
}

enum Entry {
    Pending(u64),
    Ready {
        bytes: Option<Arc<[u8]>>,
        last_used: Instant,
        /// The source bytes still held.
        retained: usize,
    },
    /// The artwork could not be had, and when that was known.
    Failed(String, Instant),
}

/// How long artwork the server refused (404, 429, 403) is left alone before
/// a later frame may ask again. A picture on a page that stays open (a
/// deleted GitHub account's avatar, or every avatar while GitHub's hourly
/// limit is spent) would otherwise be requested again every two seconds.
/// A failure that is not an answer (offline, a timeout) is retried at once.
const REFUSED_RETRY: Duration = Duration::from_secs(300);

/// Starts an `Err` from [`Inner::fetch`] when the server answered no.
const REFUSED: &str = "artwork request failed";

/// The `Err` from [`Inner::fetch`] for a download over [`MAX_ART_BYTES`].
const TOO_LARGE: &str = "artwork is too large";

/// How long a failed fetch is left alone when asking again would get the
/// same answer: a refusal, or artwork too large to keep, which would be
/// downloaded in full again.
fn lasting(error: &str) -> bool {
    error.starts_with(REFUSED) || error == TOO_LARGE
}

/// A copy of an artwork on the GPU: the video memory it holds, and when it
/// was last painted.
struct PaintedCopy {
    bytes: usize,
    painted: Instant,
}

type InFlightResult = Option<Result<Arc<[u8]>, String>>;

struct Inner {
    entries: Mutex<HashMap<String, Entry>>,
    /// The scaled copies of each artwork on the GPU, by artwork URL and
    /// copy URI. Kept apart from `entries`, which drops an artwork's entry
    /// to reload its bytes, so a texture is never forgotten while it is
    /// still held.
    textures: Mutex<HashMap<String, HashMap<String, PaintedCopy>>>,
    /// Singleflight deduplication for concurrent [`Inner::fetch`] callers on
    /// the same URL.
    in_flight: Mutex<HashMap<String, tokio::sync::watch::Receiver<InFlightResult>>>,
    pending_seq: AtomicU64,
    http: Http,
    /// The backend's runtime: fetches run on it, and threads outside it
    /// block on it through the gate, which ends them when the app closes.
    runtime: RuntimeGate,
    cache_dir: PathBuf,
    last_disk_sweep: Mutex<Option<Instant>>,
    disk_sweeping: Arc<AtomicBool>,
    /// Every artwork URL painting asked for, for tests (the network is
    /// closed to them, so nothing else tells what a frame went to fetch).
    #[cfg(test)]
    asked: Mutex<std::collections::HashSet<String>>,
}

struct InFlightGuard {
    inner: Arc<Inner>,
    url: String,
    tx: Option<tokio::sync::watch::Sender<InFlightResult>>,
}

impl InFlightGuard {
    fn finish(mut self, result: Result<Arc<[u8]>, String>) -> Result<Arc<[u8]>, String> {
        self.inner
            .in_flight
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.url);
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(result.clone()));
        }
        result
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            self.inner
                .in_flight
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&self.url);
            drop(tx);
        }
    }
}

#[derive(Clone)]
pub struct ArtLoader {
    inner: Arc<Inner>,
}

impl ArtLoader {
    pub fn new(http: impl Into<Http>, runtime: impl Into<RuntimeGate>, cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        let min_seq = ART_TEMP_SEQ.load(Ordering::Relaxed);
        let inner = Arc::new(Inner {
            entries: Mutex::new(HashMap::new()),
            textures: Mutex::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
            pending_seq: AtomicU64::new(0),
            http: http.into(),
            runtime: runtime.into(),
            cache_dir,
            last_disk_sweep: Mutex::new(Some(Instant::now())),
            disk_sweeping: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            asked: Mutex::default(),
        });
        inner.spawn_disk_sweep(PartSweepPolicy::Startup { min_seq });
        Self { inner }
    }

    /// Whether painting asked for `url`'s artwork.
    #[cfg(test)]
    pub fn was_asked(&self, url: &str) -> bool {
        self.inner
            .asked
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(url)
    }

    /// The image loader that scales this loader's artwork for painting.
    pub fn scaler(&self) -> CoverScaler {
        CoverScaler::new(self.inner.runtime.handle().clone())
    }

    pub fn replace_http(&self, client: reqwest::Client) {
        self.inner.http.replace(client);
    }

    pub fn block_http(&self, error: String) {
        self.inner.http.block(error);
    }

    /// Bytes for `url`, from memory, disk, or the network.
    pub async fn fetch(&self, url: &str) -> Result<Arc<[u8]>, String> {
        self.inner.fetch(url).await
    }

    /// [`Self::fetch`] from a thread outside the loader's runtime. Fails
    /// once the app is closing.
    pub fn fetch_blocking(&self, url: &str) -> Result<Arc<[u8]>, String> {
        self.inner
            .runtime
            .block_on(self.inner.fetch(url))
            .unwrap_or_else(|closing| Err(closing.to_string()))
    }

    /// Waits until every artwork fetch asked for so far has an answer. Tests
    /// call this before each frame, so what a frame draws never depends on
    /// how quickly a fetch finished.
    #[cfg(test)]
    pub fn wait_idle(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline
            && self
                .inner
                .entries
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .values()
                .any(|entry| matches!(entry, Entry::Pending(_)))
        {
            std::thread::yield_now();
        }
    }

    /// Whether artwork has finished loading from disk or the network.
    pub fn is_ready(&self, url: &str) -> bool {
        matches!(
            self.inner
                .entries
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(url),
            Some(Entry::Ready { .. })
        )
    }

    /// Marks artwork as visible so size-based eviction keeps it stable.
    pub fn touch(&self, url: &str) {
        if let Some(Entry::Ready { last_used, .. }) = self
            .inner
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(url)
        {
            *last_used = Instant::now();
        }
    }

    /// Evicts failed entries, copies of a cover no longer painted at their
    /// size, and the oldest artwork above the memory limit, with every
    /// scaled copy of it on the GPU.
    pub fn evict(&self, ctx: &egui::Context) {
        let superseded = superseded(
            &mut self
                .inner
                .textures
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
        );
        for uri in superseded {
            ctx.forget_image(&uri);
        }
        let letting_go: Vec<String> = {
            let entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
            let textures = self
                .inner
                .textures
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let mut failed: Vec<String> = Vec::new();
            let mut held: Vec<(String, Instant, usize)> = Vec::new();
            for (url, entry) in entries.iter() {
                let scaled: usize = textures
                    .get(url)
                    .map_or(0, |copies| copies.values().map(|copy| copy.bytes).sum());
                match entry {
                    // Forget failures so a later request can retry, but not
                    // at once when the server said no.
                    Entry::Failed(error, since) => {
                        if !lasting(error) || since.elapsed() >= REFUSED_RETRY {
                            failed.push(url.clone());
                        }
                    }
                    Entry::Ready {
                        last_used,
                        retained,
                        ..
                    } => {
                        held.push((url.clone(), *last_used, *retained + scaled));
                    }
                    Entry::Pending(_) => {}
                }
            }
            let on_screen = Instant::now().checked_sub(ON_SCREEN);
            failed.extend(over_budget(held, HELD_BYTES, on_screen));
            failed
        };
        for url in letting_go {
            let copies = self
                .inner
                .textures
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&url);
            for uri in copies.into_iter().flat_map(HashMap::into_keys) {
                ctx.forget_image(&uri);
            }
            ctx.forget_image(&url);
            self.forget(&url);
        }
    }

    /// The disk-cache file holding `url`'s artwork, once it has been fetched.
    ///
    /// The cache is written atomically (a `.part` file, then a rename), so a
    /// file that is here at all holds a complete, successful response. The
    /// desktop media controls hand this path to the platform instead of the
    /// remote URL: macOS loads cover art itself, synchronously, inside a
    /// callback that cannot report a failure.
    pub fn cached_file(&self, url: &str) -> Option<PathBuf> {
        let path = self.inner.cache_path(url);
        std::fs::metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
            .then_some(path)
    }

    /// Starts the download for `url` while nothing is drawing it, so the
    /// media controls have a file to hand the platform, and answers whether
    /// this call is what started it.
    ///
    /// Artwork already held, already on its way, or addressed by a scheme
    /// this loader does not answer for is left alone.
    pub fn prefetch(&self, ctx: &egui::Context, url: &str) -> bool {
        if !is_http(url) {
            return false;
        }
        let mut entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
        if entries.contains_key(url) {
            return false;
        }
        let token = self.inner.next_pending();
        entries.insert(url.to_string(), Entry::Pending(token));
        drop(entries);
        self.inner.start(ctx, url.to_string(), token);
        true
    }

    /// Drops the held source bytes once egui has made a texture. The disk
    /// cache remains for later reloads. Answers whether any bytes were still
    /// held, which is true once per load: the frame the texture first
    /// appeared.
    pub fn release_bytes(&self, url: &str) -> bool {
        self.inner.drop_bytes(url)
    }

    /// Records that the copy at `uri` of `url`'s artwork was painted, and
    /// answers whether this is the first time: the frame egui made its
    /// texture, and its decoded copy can be let go of. Covers are painted
    /// every frame, so a copy already known costs no allocation.
    pub fn note_texture(&self, url: &str, uri: &str, width: usize, height: usize) -> bool {
        let now = Instant::now();
        let mut textures = self
            .inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(copy) = textures.get_mut(url).and_then(|copies| copies.get_mut(uri)) {
            copy.painted = now;
            return false;
        }
        textures.entry(url.to_string()).or_default().insert(
            uri.to_string(),
            PaintedCopy {
                bytes: texture_bytes(width, height),
                painted: now,
            },
        );
        true
    }

    /// Forgets which copies are on the GPU, for a new window whose egui
    /// holds none of them yet: each is then let go of as it is made again.
    pub fn forget_textures(&self) {
        self.inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    /// The copy of `url`'s artwork already on the GPU that best stands in
    /// for one `pixels` wide, while that one is made: a cover changing size,
    /// or one whose bytes are coming back from the disk for another size,
    /// shows its last picture instead of the placeholder.
    ///
    /// Only copies recoloured by `filter` count (those not recoloured when
    /// it is none): a picture never shows in the wrong colours meanwhile.
    pub fn nearest_copy(
        &self,
        url: &str,
        pixels: u32,
        filter: Option<&crate::css_filter::ColorFilter>,
    ) -> Option<String> {
        let textures = self
            .inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let want = filter.map(crate::css_filter::ColorFilter::css);
        let same = |uri: &&str| uri.rsplit_once(FILTERED).map(|(_, f)| f) == want.as_deref();
        nearest(
            textures.get(url)?.keys().map(String::as_str).filter(same),
            pixels,
        )
        .map(str::to_string)
    }

    /// Whether a copy of `url`'s artwork is on the GPU.
    pub fn has_copy(&self, url: &str) -> bool {
        self.inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(url)
            .is_some_and(|copies| !copies.is_empty())
    }

    pub fn clear_disk_cache(&self) -> std::io::Result<u64> {
        let mut removed = 0;
        for entry in std::fs::read_dir(&self.inner.cache_dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                removed += entry.metadata().map(|m| m.len()).unwrap_or(0);
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(removed)
    }
}

/// Takes out of `textures` the copies of a cover last painted more than
/// [`SUPERSEDED`] before another copy of it, and answers their URIs. A cover
/// with a single copy is left to the memory budget.
fn superseded(textures: &mut HashMap<String, HashMap<String, PaintedCopy>>) -> Vec<String> {
    let mut letting_go = Vec::new();
    for copies in textures.values_mut() {
        let Some(latest) = copies.values().map(|copy| copy.painted).max() else {
            continue;
        };
        copies.retain(|uri, copy| {
            let keep = latest.duration_since(copy.painted) < SUPERSEDED;
            if !keep {
                letting_go.push(uri.clone());
            }
            keep
        });
    }
    letting_go
}

/// Of the scaled copies at `uris`, the smallest at least `pixels` wide, so
/// no detail is missing, or else the largest there is.
fn nearest<'a>(uris: impl Iterator<Item = &'a str>, pixels: u32) -> Option<&'a str> {
    uris.filter_map(|uri| Some((parse_scaled(uri)?.1, uri)))
        .min_by_key(|&(size, _)| {
            if size >= pixels {
                (false, size)
            } else {
                (true, u32::MAX - size)
            }
        })
        .map(|(_, uri)| uri)
}

/// Which artwork to let go of so that what is kept fits `budget`,
/// oldest first. Artwork used at or after `on_screen` stays, over the
/// budget if it must.
///
/// "Oldest" is when egui last needed the bytes, which for a picture it
/// has already made a texture of is when it first loaded. That makes
/// this a rough order rather than a true reading of what is on screen,
/// which is why the budget is generous: being roughly right about which
/// to drop only matters once there is far more artwork than any window
/// is showing.
fn over_budget(
    mut held: Vec<(String, Instant, usize)>,
    budget: usize,
    on_screen: Option<Instant>,
) -> Vec<String> {
    let mut total: usize = held.iter().map(|(_, _, bytes)| bytes).sum();
    if total <= budget {
        return Vec::new();
    }
    held.sort_by_key(|(_, last_used, _)| *last_used);
    let mut letting_go = Vec::new();
    for (url, last_used, bytes) in held {
        if total <= budget || on_screen.is_some_and(|on_screen| last_used >= on_screen) {
            break;
        }
        total = total.saturating_sub(bytes);
        letting_go.push(url);
    }
    letting_go
}

impl Inner {
    fn cache_path(&self, url: &str) -> PathBuf {
        let digest = Sha1::digest(url.as_bytes());
        let mut name = String::with_capacity(40);
        for byte in digest {
            use std::fmt::Write;
            let _ = write!(name, "{byte:02x}");
        }
        self.cache_dir.join(name)
    }

    fn spawn_disk_sweep(&self, policy: PartSweepPolicy) {
        if self
            .disk_sweeping
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let dir = self.cache_dir.clone();
        let flag = Arc::clone(&self.disk_sweeping);
        self.runtime.handle().spawn_blocking(move || {
            let _guard = SweepGuard(flag);
            sweep_disk_cache(&dir, DISK_CACHE_MAX_BYTES, policy);
        });
    }

    fn maybe_sweep_disk_cache(&self) {
        let should_sweep = {
            let mut last = self
                .last_disk_sweep
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let due = last.is_none_or(|at| at.elapsed() >= DISK_SWEEP_INTERVAL);
            if due {
                *last = Some(Instant::now());
            }
            due
        };
        if should_sweep {
            self.spawn_disk_sweep(PartSweepPolicy::OlderThan(STALE_PART_AGE));
        }
    }

    async fn fetch(self: &Arc<Self>, url: &str) -> Result<Arc<[u8]>, String> {
        enum Role {
            Leader(InFlightGuard),
            Follower(tokio::sync::watch::Receiver<InFlightResult>),
        }
        loop {
            if let Some(Entry::Ready {
                bytes: Some(bytes), ..
            }) = self
                .entries
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(url)
            {
                return Ok(Arc::clone(bytes));
            }
            let role = {
                let mut in_flight = self.in_flight.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(rx) = in_flight.get(url) {
                    Role::Follower(rx.clone())
                } else {
                    let (tx, rx) = tokio::sync::watch::channel(None);
                    in_flight.insert(url.to_string(), rx);
                    Role::Leader(InFlightGuard {
                        inner: Arc::clone(self),
                        url: url.to_string(),
                        tx: Some(tx),
                    })
                }
            };
            match role {
                Role::Leader(guard) => {
                    let result = self.fetch_uncached(url).await;
                    return guard.finish(result);
                }
                Role::Follower(mut rx) => {
                    if let Some(result) = rx.borrow().clone() {
                        return result;
                    }
                    while rx.changed().await.is_ok() {
                        if let Some(result) = rx.borrow().clone() {
                            return result;
                        }
                    }
                    if let Some(result) = rx.borrow().clone() {
                        return result;
                    }
                }
            }
        }
    }

    async fn fetch_uncached(self: &Arc<Self>, url: &str) -> Result<Arc<[u8]>, String> {
        let path = self.cache_path(url);
        let cached = tokio::task::spawn_blocking({
            let path = path.clone();
            move || {
                let bytes = std::fs::read(&path).ok()?;
                if !bytes.is_empty()
                    && let Ok(file) = std::fs::File::options().append(true).open(&path)
                {
                    let _ = file.set_modified(SystemTime::now());
                }
                Some(bytes)
            }
        })
        .await
        .ok()
        .flatten();
        let bytes: Arc<[u8]> = match cached {
            Some(bytes) if !bytes.is_empty() => Arc::from(bytes),
            _ => {
                let mut response = self.http.client()?.get(url).send().await.map_err(|error| {
                    if error.is_redirect() {
                        format!("{REFUSED}: {error}")
                    } else {
                        error.to_string()
                    }
                })?;
                if !response.status().is_success() {
                    return Err(format!("{REFUSED}: {}", response.status()));
                }
                if response.url().as_str() != url
                    && !redirect_target_allowed(url, response.url().as_str())
                {
                    return Err(format!("{REFUSED}: unsafe artwork redirect"));
                }
                if response
                    .content_length()
                    .is_some_and(|len| len > MAX_ART_BYTES as u64)
                {
                    return Err(TOO_LARGE.to_string());
                }
                let initial_cap = response
                    .content_length()
                    .and_then(|len| usize::try_from(len).ok())
                    .map_or(0, |len| len.min(256 * 1024));
                let mut body = Vec::with_capacity(initial_cap);
                while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
                    if body.len().saturating_add(chunk.len()) > MAX_ART_BYTES {
                        return Err(TOO_LARGE.to_string());
                    }
                    body.extend_from_slice(&chunk);
                }
                // The loader and file worker share one immutable payload.
                let bytes: Arc<[u8]> = Arc::from(body);
                let write_path = path.clone();
                let payload = Arc::clone(&bytes);
                let inner_for_sweep = Arc::clone(self);
                self.runtime.handle().spawn_blocking(move || {
                    let temporary = unique_part_path(&write_path);
                    let wrote = std::fs::write(&temporary, &payload)
                        .and_then(|()| std::fs::rename(&temporary, &write_path));
                    if wrote.is_err() {
                        let _ = std::fs::remove_file(&temporary);
                    } else {
                        inner_for_sweep.maybe_sweep_disk_cache();
                    }
                });
                bytes
            }
        };
        Ok(bytes)
    }

    fn next_pending(&self) -> u64 {
        self.pending_seq.fetch_add(1, Ordering::Relaxed)
    }

    fn start(self: &Arc<Self>, ctx: &egui::Context, url: String, token: u64) {
        let loader = Arc::clone(self);
        let ctx = ctx.clone();
        self.runtime.handle().spawn(async move {
            let result = loader.fetch(&url).await;
            let entry = match result {
                Ok(bytes) => Entry::Ready {
                    retained: bytes.len(),
                    bytes: Some(bytes),
                    last_used: Instant::now(),
                },
                Err(error) => Entry::Failed(error, Instant::now()),
            };
            let mut entries = loader.entries.lock().unwrap_or_else(|p| p.into_inner());
            if matches!(entries.get(&url), Some(Entry::Pending(current)) if *current == token) {
                entries.insert(url, entry);
                drop(entries);
                ctx.request_repaint();
            }
        });
    }

    fn drop_bytes(&self, url: &str) -> bool {
        if let Some(Entry::Ready {
            bytes, retained, ..
        }) = self
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(url)
            && let Some(held) = bytes.take()
        {
            *retained = retained.saturating_sub(held.len());
            return true;
        }
        false
    }
}

impl BytesLoader for ArtLoader {
    fn id(&self) -> &'static str {
        "tidalfast::ArtLoader"
    }

    fn load(&self, ctx: &egui::Context, uri: &str) -> BytesLoadResult {
        if !is_http(uri) {
            return Err(LoadError::NotSupported);
        }
        #[cfg(test)]
        self.inner
            .asked
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(uri.to_string());
        let mut entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
        match entries.get_mut(uri) {
            Some(Entry::Ready {
                bytes: Some(bytes),
                last_used,
                ..
            }) => {
                *last_used = Instant::now();
                Ok(BytesPoll::Ready {
                    size: None,
                    bytes: Bytes::Shared(Arc::clone(bytes)),
                    mime: None,
                })
            }
            Some(Entry::Ready {
                bytes: None,
                last_used,
                ..
            }) => {
                *last_used = Instant::now();
                let token = self.inner.next_pending();
                entries.insert(uri.to_string(), Entry::Pending(token));
                drop(entries);
                self.inner.start(ctx, uri.to_string(), token);
                Ok(BytesPoll::Pending { size: None })
            }
            Some(Entry::Pending(_)) => Ok(BytesPoll::Pending { size: None }),
            Some(Entry::Failed(error, _)) => Err(LoadError::Loading(error.clone())),
            None => {
                let token = self.inner.next_pending();
                entries.insert(uri.to_string(), Entry::Pending(token));
                drop(entries);
                self.inner.start(ctx, uri.to_string(), token);
                Ok(BytesPoll::Pending { size: None })
            }
        }
    }

    fn forget(&self, uri: &str) {
        self.inner
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(uri);
    }

    fn forget_all(&self) {
        self.inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        self.inner
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    fn byte_size(&self) -> usize {
        self.inner
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|entry| match entry {
                Entry::Ready {
                    bytes: Some(bytes), ..
                } => bytes.len(),
                _ => 0,
            })
            .sum()
    }
}

/// A colour that represents an album cover, suitable for tinting a dark or
/// light surface: the most common saturated hue, with its lightness pulled
/// into a range that still reads as a background.
pub fn accent_color(bytes: &[u8]) -> Option<[u8; 3]> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let small = decoded.thumbnail(48, 48).to_rgb8();
    let mut buckets: HashMap<(u8, u8, u8), (u64, [u64; 3])> = HashMap::new();
    for pixel in small.pixels() {
        let [r, g, b] = pixel.0;
        let (max, min) = (r.max(g).max(b) as f32, r.min(g).min(b) as f32);
        let saturation = if max == 0.0 { 0.0 } else { (max - min) / max };
        let lightness = (max + min) / 510.0;
        // Weight toward vivid mid-tones so black borders and white text lose.
        let weight = (1.0 + saturation * 6.0) * (1.0 - (lightness - 0.5).abs() * 1.4).max(0.05);
        let weight = (weight * 100.0) as u64;
        let key = (r >> 4, g >> 4, b >> 4);
        let bucket = buckets.entry(key).or_insert((0, [0, 0, 0]));
        bucket.0 += weight;
        bucket.1[0] += r as u64 * weight;
        bucket.1[1] += g as u64 * weight;
        bucket.1[2] += b as u64 * weight;
    }
    let (_, (weight, sum)) = buckets.into_iter().max_by_key(|(_, (weight, _))| *weight)?;
    if weight == 0 {
        return None;
    }
    Some([
        (sum[0] / weight) as u8,
        (sum[1] / weight) as u8,
        (sum[2] / weight) as u8,
    ])
}

/// Blur applied to the full-window lyrics backdrop.
const LYRICS_BLUR: f32 = 9.0;

/// Blur applied to a library thumbnail standing in for a cover.
///
/// Softening happens at the same bounded size as the backdrop, so this is
/// weaker than the backdrop's radius: the thumbnail already carries little
/// detail, and a heavier blur smears it into flat colour.
const COVER_BLUR: f32 = 1.5;
/// Blur of the page-header wash on its 256-point copy (CSS `blur(50px)` of a
/// cover about five times larger).
const WASH_BLUR: f32 = 10.0;
const WASH_PREFIX: &str = "wash:";
/// A cover blurred to a theme's own `filter: blur()` on the header art box,
/// keyed `blur:<sigma>:<uri>` (the sigma on the 256-point copy).
const BLUR_PREFIX: &str = "blur:";
/// The side of the copy `blurred_image` blurs.
pub const SOFT_SIDE: f32 = 256.0;

/// Softened covers held at once, for library artwork seen recently.
const HELD_COVERS: usize = 64;

#[derive(Default)]
pub struct LyricsBackdrop {
    uri: Option<String>,
    requested: bool,
    retry_at: Option<Instant>,
    pending: Option<std::sync::mpsc::Receiver<Result<Option<egui::ColorImage>, String>>>,
    texture: Option<egui::TextureHandle>,
}

/// How long a backdrop whose artwork failed to download waits to ask again.
const BACKDROP_RETRY: Duration = Duration::from_secs(3);

impl LyricsBackdrop {
    /// Whether a blurred backdrop texture is held.
    pub fn has_texture(&self) -> bool {
        self.texture.is_some()
    }

    /// The blurred backdrop for `uri`.
    ///
    /// The artwork is fetched here, from the disk cache or the network,
    /// rather than read from the bytes the image loader holds: a cover
    /// painted on the same screen releases those bytes as soon as its
    /// texture exists, and a backdrop waiting on them could wait forever.
    /// Until the new song's backdrop is ready the previous one stays, so a
    /// change of song never flashes black.
    pub fn texture(
        &mut self,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: Option<&str>,
    ) -> Option<&egui::TextureHandle> {
        if self.uri.as_deref() != uri {
            *self = Self {
                uri: uri.map(str::to_owned),
                texture: self.texture.take().filter(|_| uri.is_some()),
                ..Default::default()
            };
        }
        let uri = uri?;
        let due = self.retry_at.is_none_or(|at| Instant::now() >= at);
        if !self.requested && due && is_http(uri) {
            self.requested = true;
            self.retry_at = None;
            let (tx, rx) = std::sync::mpsc::channel();
            self.pending = Some(rx);
            let ctx = ctx.clone();
            let inner = Arc::clone(&loader.inner);
            let url = uri.to_string();
            loader.inner.runtime.handle().spawn(async move {
                let result = match inner.fetch(&url).await {
                    Ok(bytes) => inner
                        .runtime
                        .handle()
                        .spawn_blocking(move || {
                            let mut image = blurred_background(&bytes, LYRICS_BLUR)?;
                            crate::ui::player_background::saturate(
                                &mut image,
                                crate::ui::player_background::SATURATION,
                            );
                            Some(image)
                        })
                        .await
                        .map_err(|error| error.to_string()),
                    Err(error) => Err(error),
                };
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(Ok(image)) => {
                    self.texture = image.map(|image| {
                        ctx.load_texture("lyrics-backdrop", image, egui::TextureOptions::LINEAR)
                    });
                    self.pending = None;
                }
                failed @ (Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    let wait = match &failed {
                        Ok(Err(error)) if lasting(error) => REFUSED_RETRY,
                        _ => BACKDROP_RETRY,
                    };
                    self.pending = None;
                    self.requested = false;
                    self.retry_at = Some(Instant::now() + wait);
                    ctx.request_repaint_after(wait);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        self.texture.as_ref()
    }
}

/// Softened artwork for covers that are still loading, one entry per URL.
///
/// A library row's small thumbnail is already on screen when its page opens,
/// so enlarging it blurred stands in for the cover until the full artwork
/// arrives. Blurring happens off the UI thread and the result is kept, so a
/// cover that is opened, left, and opened again shows softened art at once.
struct SoftenedCover {
    texture: egui::TextureHandle,
    last_used: Instant,
}

/// A softened cover, `None` when the artwork could not be decoded, or why it
/// could not be read for now.
type SoftenedResult = (String, Result<Option<egui::ColorImage>, String>);

pub struct SoftenedCovers {
    textures: HashMap<String, SoftenedCover>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    failed_order: VecDeque<String>,
    /// Artwork that could not be read, and when to ask for it again.
    retry_at: HashMap<String, Instant>,
    ready_tx: std::sync::mpsc::Sender<SoftenedResult>,
    ready_rx: std::sync::mpsc::Receiver<SoftenedResult>,
}

impl Default for SoftenedCovers {
    fn default() -> Self {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        Self {
            textures: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            failed_order: VecDeque::new(),
            retry_at: HashMap::new(),
            ready_tx,
            ready_rx,
        }
    }
}

impl SoftenedCovers {
    fn record_failed(&mut self, uri: String) {
        if !self.failed.insert(uri.clone()) {
            return;
        }
        self.failed_order.push_back(uri);
        while self.failed.len() > MAX_SOFTENED_TRACKED {
            let Some(oldest) = self.failed_order.pop_front() else {
                break;
            };
            self.failed.remove(&oldest);
        }
    }

    fn record_retry(&mut self, uri: String, now: Instant) {
        self.retry_at.retain(|_, at| now < *at);
        if !self.retry_at.contains_key(&uri) {
            while self.retry_at.len() >= MAX_SOFTENED_TRACKED {
                let Some(earliest) = self
                    .retry_at
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                self.retry_at.remove(&earliest);
            }
        }
        self.retry_at.insert(uri, now + BACKDROP_RETRY);
    }
    /// How many blurred covers are held as textures.
    pub fn held(&self) -> usize {
        self.textures.len()
    }

    /// Holds a one-pixel white page-header wash for `uri` (as [`Self::wash`]
    /// returns once the cover is blurred), made in `ctx`.
    #[cfg(test)]
    pub(crate) fn hold_wash_for_test(&mut self, ctx: &egui::Context, uri: &str) {
        let image = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
        let texture = ctx.load_texture("softened-cover", image, egui::TextureOptions::LINEAR);
        self.textures.insert(
            format!("{WASH_PREFIX}{uri}"),
            SoftenedCover {
                texture,
                last_used: Instant::now(),
            },
        );
    }

    /// Holds a one-pixel white copy for every blurred cover asked for with
    /// [`Self::blurred_to`] and not made yet; returns their keys.
    #[cfg(test)]
    pub(crate) fn hold_pending_blurs_for_test(&mut self, ctx: &egui::Context) -> Vec<String> {
        let keys: Vec<String> = self
            .pending
            .iter()
            .chain(self.failed.iter())
            .chain(self.retry_at.keys())
            .filter(|k| k.starts_with(BLUR_PREFIX))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        for key in &keys {
            self.pending.remove(key);
            if self.failed.remove(key) {
                self.failed_order.retain(|item| item != key);
            }
            self.retry_at.remove(key);
            let image = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
            let texture = ctx.load_texture("softened-cover", image, egui::TextureOptions::LINEAR);
            self.textures.insert(
                key.clone(),
                SoftenedCover {
                    texture,
                    last_used: Instant::now(),
                },
            );
        }
        keys
    }

    /// The texture held under `key`.
    #[cfg(test)]
    pub(crate) fn held_texture_for_test(&self, key: &str) -> Option<egui::TextureId> {
        self.textures.get(key).map(|c| c.texture.id())
    }

    /// Holds a one-pixel blurred cover made in `ctx`.
    #[cfg(test)]
    pub(crate) fn hold_for_test(&mut self, ctx: &egui::Context) {
        let image = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
        let texture = ctx.load_texture("softened-cover", image, egui::TextureOptions::LINEAR);
        self.textures.insert(
            "held".into(),
            SoftenedCover {
                texture,
                last_used: Instant::now(),
            },
        );
    }

    fn receive_ready(&mut self, ctx: &egui::Context) {
        while let Ok((ready_uri, result)) = self.ready_rx.try_recv() {
            self.pending.remove(&ready_uri);
            let image = match result {
                Ok(image) => image,
                Err(error) => {
                    let now = Instant::now();
                    let mut wait = BACKDROP_RETRY;
                    self.record_retry(ready_uri.clone(), now);
                    if lasting(&error) {
                        wait = REFUSED_RETRY;
                        self.retry_at.insert(ready_uri, now + wait);
                    }
                    ctx.request_repaint_after(wait);
                    continue;
                }
            };
            if let Some(image) = image {
                if self.textures.len() >= HELD_COVERS
                    && let Some(oldest) = self
                        .textures
                        .iter()
                        .min_by_key(|(_, cover)| cover.last_used)
                        .map(|(uri, _)| uri.clone())
                {
                    self.textures.remove(&oldest);
                }
                let texture =
                    ctx.load_texture("softened-cover", image, egui::TextureOptions::LINEAR);
                self.textures.insert(
                    ready_uri,
                    SoftenedCover {
                        texture,
                        last_used: Instant::now(),
                    },
                );
            } else {
                self.record_failed(ready_uri);
            }
        }
    }

    /// The softened cover for `uri`, blurring it in the background the first
    /// time it is asked for.
    pub fn texture(
        &mut self,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: &str,
    ) -> Option<egui::TextureHandle> {
        self.blurred(ctx, loader, uri, COVER_BLUR)
    }

    /// The cover under TIDAL's 50-point page-header blur: a 128-point copy
    /// blurred hard enough that stretching it across the page header looks
    /// like the blurred full-size cover.
    pub fn wash(
        &mut self,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: &str,
    ) -> Option<egui::TextureHandle> {
        self.blurred(ctx, loader, &format!("{WASH_PREFIX}{uri}"), WASH_BLUR)
    }

    /// The cover for `uri` blurred by `sigma` points on its 256-point copy
    /// (a theme's `blur(10px)` on a box ~1500 points wide is about 1.7
    /// there), blurring it in the background the first time it is asked
    /// for. The sigma is held in quarter steps, so a window resized a
    /// little keeps the copy it has.
    pub fn blurred_to(
        &mut self,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: &str,
        sigma: f32,
    ) -> Option<egui::TextureHandle> {
        let sigma = ((sigma * 4.0).round() / 4.0).clamp(0.25, 40.0);
        self.blurred(ctx, loader, &format!("{BLUR_PREFIX}{sigma}:{uri}"), sigma)
    }

    fn blurred(
        &mut self,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: &str,
        sigma: f32,
    ) -> Option<egui::TextureHandle> {
        self.receive_ready(ctx);
        if let Some(cover) = self.textures.get_mut(uri) {
            cover.last_used = Instant::now();
            return Some(cover.texture.clone());
        }
        if self.failed.contains(uri)
            || self.pending.contains(uri)
            || self.pending.len() >= HELD_COVERS
            || self
                .retry_at
                .get(uri)
                .is_some_and(|at| Instant::now() < *at)
        {
            return None;
        }
        let source = uri
            .strip_prefix(WASH_PREFIX)
            .or_else(|| {
                uri.strip_prefix(BLUR_PREFIX)?
                    .split_once(':')
                    .map(|(_, u)| u)
            })
            .unwrap_or(uri)
            .to_string();
        if !is_http(&source) {
            self.record_failed(uri.to_string());
            return None;
        }
        // Read from the disk cache, or the network, rather than from egui's
        // decoded image: painted covers let that go once their texture
        // exists, and their encoded bytes along with it.
        self.retry_at.remove(uri);
        self.pending.insert(uri.to_string());
        let ready_tx = self.ready_tx.clone();
        let ready_uri = uri.to_string();
        let ctx = ctx.clone();
        let inner = Arc::clone(&loader.inner);
        // A preview is blurred past any detail, so half the side shows it as
        // well in a quarter of the memory. A theme gives its blur for
        // [`SOFT_SIDE`], and it can be slight.
        let half = !uri.starts_with(BLUR_PREFIX);
        loader.inner.runtime.handle().spawn(async move {
            let result = match inner.fetch(&source).await {
                Ok(bytes) => inner
                    .runtime
                    .handle()
                    .spawn_blocking(move || {
                        let part = if half { 0.5 } else { 1.0 };
                        let image = decode(&bytes).ok()?;
                        Some(blurred_image(image, SOFT_SIDE * part, sigma * part))
                    })
                    .await
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error),
            };
            let _ = ready_tx.send((ready_uri, result));
            ctx.request_repaint();
        });
        None
    }
}

fn blurred_background(bytes: &[u8], sigma: f32) -> Option<egui::ColorImage> {
    Some(blurred_image(decode(bytes).ok()?, SOFT_SIDE, sigma))
}

fn blurred_image(image: image::DynamicImage, side: f32, sigma: f32) -> egui::ColorImage {
    let side = side as u32;
    let image = image.thumbnail(side, side).blur(sigma).to_rgba8();
    egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

/// Decodes artwork, within the same bounds as every other decode here.
fn decode(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    if bytes.len() > MAX_ART_BYTES {
        return Err("artwork is too large".to_string());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|error| error.to_string())
}

/// `image` scaled so its longer side is `pixels`, with a Lanczos filter:
/// every source pixel counts towards the result, so fine detail such as a
/// logo stays sharp instead of breaking up. Artwork already that small or
/// smaller is left as it is rather than enlarged.
///
/// A large reduction first averages the artwork down to twice the size
/// wanted, which is cheap: Lanczos then weighs a few source pixels for each
/// pixel rather than dozens, for the same picture.
#[cfg(test)]
fn scaled(image: image::DynamicImage, pixels: u32) -> egui::ColorImage {
    scaled_with(image, pixels, None)
}

/// [`scaled`], recoloured by a theme's `filter` when it has one.
fn scaled_with(
    image: image::DynamicImage,
    pixels: u32,
    filter: Option<&crate::css_filter::ColorFilter>,
) -> egui::ColorImage {
    let longer = image.width().max(image.height());
    let image = if longer > pixels {
        let scale = pixels as f32 / longer as f32;
        let width = ((image.width() as f32 * scale).round() as u32).max(1);
        let height = ((image.height() as f32 * scale).round() as u32).max(1);
        let image = if longer > pixels * 2 {
            image.thumbnail(width * 2, height * 2)
        } else {
            image
        };
        // Through DynamicImage, whose resize is compiled in the image crate
        // and so optimised even in a development build of this one.
        image
            .resize_exact(width, height, image::imageops::FilterType::Lanczos3)
            .to_rgba8()
    } else {
        image.to_rgba8()
    };
    let mut image = image;
    if let Some(filter) = filter {
        let (width, height) = (image.width() as usize, image.height() as usize);
        filter.apply(&mut image, width, height);
    }
    egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

/// How many covers are scaled at once. Each takes a core while it lasts. A
/// fast scroll asks for dozens in a moment, and scaling them all at once
/// left the interface and the rest of the machine short of cores.
const SCALING_AT_ONCE: usize = 2;

/// How long a copy waits its turn after it was last asked for. A cover
/// scrolled past before its turn came is not made at all, and one made after
/// it was scrolled past is let go of rather than held.
const SCALING_STALE: Duration = Duration::from_millis(500);

/// A copy of a cover in the scaler: waiting its turn, with the artwork's
/// bytes and when a frame last asked for it, being made, or made, with when
/// it was made or last asked for. egui asks for a made copy once, to make
/// its texture, and the painter then lets it go; one nobody asks for is a
/// cover that left the screen while it was made.
enum Slot {
    Waiting {
        asked: Instant,
        bytes: Bytes,
        pixels: u32,
    },
    Working,
    Ready {
        result: Result<Arc<egui::ColorImage>, String>,
        asked: Instant,
    },
}

#[derive(Default)]
struct Scaling {
    slots: HashMap<String, Slot>,
    /// Threads making copies now, at most [`SCALING_AT_ONCE`].
    workers: usize,
}

/// Makes the copy of a cover that egui uploads: the artwork from
/// [`ArtLoader`], decoded and scaled to the pixels it is drawn at, off the
/// UI thread. The GPU then holds a texture of that size, not of the source,
/// and a 300 pixel source drawn at 60 pixels keeps the detail a 64 pixel
/// rendition from TIDAL loses to its compression.
///
/// A few copies are made at a time, those asked for most recently first.
pub struct CoverScaler {
    runtime: tokio::runtime::Handle,
    state: Arc<Mutex<Scaling>>,
}

impl CoverScaler {
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        Self {
            runtime,
            state: Arc::default(),
        }
    }
}

/// Makes the waiting copies, the most recently asked for first, until none
/// is left, and drops those nobody has asked for lately.
fn scale_waiting(state: &Mutex<Scaling>, ctx: &egui::Context) {
    loop {
        let (uri, bytes, pixels) = {
            let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            let before = state.slots.len();
            state.slots.retain(|_, slot| match slot {
                Slot::Waiting { asked, .. } => now.duration_since(*asked) < SCALING_STALE,
                _ => true,
            });
            if state.slots.len() < before {
                // A cover still on screen is asked for again on the next
                // frame, and waits its turn once more.
                ctx.request_repaint();
            }
            let next = state
                .slots
                .iter()
                .filter_map(|(uri, slot)| match slot {
                    Slot::Waiting { asked, .. } => Some((*asked, uri)),
                    _ => None,
                })
                .max_by_key(|(asked, _)| *asked)
                .map(|(_, uri)| uri.clone());
            let Some(uri) = next else {
                state.workers -= 1;
                return;
            };
            match state.slots.insert(uri.clone(), Slot::Working) {
                Some(Slot::Waiting { bytes, pixels, .. }) => (uri, bytes, pixels),
                _ => unreachable!("the copy chosen was waiting"),
            }
        };
        // A copy that cannot be made is an error, never a copy that stays
        // pending for good.
        let result = std::panic::catch_unwind(|| {
            let filter = parse_filter(&uri);
            decode(&bytes).map(|image| Arc::new(scaled_with(image, pixels, filter.as_ref())))
        })
        .unwrap_or_else(|_| Err("the cover could not be scaled".to_string()));
        let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
        // A copy forgotten while it was being made stays forgotten.
        if let Some(slot @ Slot::Working) = state.slots.get_mut(&uri) {
            *slot = Slot::Ready {
                result,
                asked: Instant::now(),
            };
            drop(state);
            ctx.request_repaint();
        }
    }
}

impl ImageLoader for CoverScaler {
    fn id(&self) -> &str {
        "tidalfast::CoverScaler"
    }

    fn load(&self, ctx: &egui::Context, uri: &str, _: SizeHint) -> ImageLoadResult {
        let Some((url, pixels)) = parse_scaled(uri) else {
            return Err(LoadError::NotSupported);
        };
        match self
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .get_mut(uri)
        {
            Some(Slot::Ready { result, asked }) => {
                *asked = Instant::now();
                return match result {
                    Ok(image) => Ok(ImagePoll::Ready {
                        image: Arc::clone(image),
                    }),
                    Err(error) => Err(LoadError::Loading(error.clone())),
                };
            }
            Some(Slot::Waiting { asked, .. }) => {
                *asked = Instant::now();
                return Ok(ImagePoll::Pending { size: None });
            }
            Some(Slot::Working) => return Ok(ImagePoll::Pending { size: None }),
            None => {}
        }
        let bytes = match ctx.try_load_bytes(url)? {
            BytesPoll::Pending { .. } => return Ok(ImagePoll::Pending { size: None }),
            BytesPoll::Ready { bytes, .. } => bytes,
        };
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.slots.insert(
            uri.to_string(),
            Slot::Waiting {
                asked: Instant::now(),
                bytes,
                pixels,
            },
        );
        if state.workers < SCALING_AT_ONCE {
            state.workers += 1;
            drop(state);
            let state = Arc::clone(&self.state);
            let ctx = ctx.clone();
            self.runtime
                .spawn_blocking(move || scale_waiting(&state, &ctx));
        }
        Ok(ImagePoll::Pending { size: None })
    }

    fn forget(&self, uri: &str) {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .remove(uri);
    }

    fn forget_all(&self) {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .clear();
    }

    fn byte_size(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .values()
            .map(|slot| match slot {
                Slot::Ready {
                    result: Ok(image), ..
                } => image.pixels.len() * 4,
                _ => 0,
            })
            .sum()
    }

    fn has_pending(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .values()
            .any(|slot| !matches!(slot, Slot::Ready { .. }))
    }

    fn end_pass(&self, _: u64) {
        let now = Instant::now();
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .retain(|_, slot| match slot {
                Slot::Ready { asked, .. } => now.duration_since(*asked) < SCALING_STALE,
                _ => true,
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    async fn serve_artwork(status: &str, bytes: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/cover", listener.local_addr().unwrap());
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        );
        let server = tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(10), async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                    assert!(request.len() < 8192);
                }
                socket.write_all(header.as_bytes()).await.unwrap();
                let _ = socket.write_all(&bytes).await;
            })
            .await
            .expect("the owned artwork request completes");
        });
        (url, server)
    }

    fn artwork_test_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    fn artwork_test_loader(runtime: &tokio::runtime::Runtime, dir: PathBuf) -> ArtLoader {
        ArtLoader::new(
            reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(10))
                .redirect(art_redirect_policy())
                .build()
                .unwrap(),
            runtime.handle().clone(),
            dir,
        )
    }

    async fn wait_for_artwork_file(path: &std::path::Path, expected: &[u8]) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if tokio::fs::read(path)
                    .await
                    .is_ok_and(|bytes| bytes == expected)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the background writer completes while its runtime is alive");
    }

    #[test]
    fn downloaded_artwork_survives_caller_drop_and_reloads_without_network() {
        let dir =
            std::env::temp_dir().join(format!("tidalfast-art-roundtrip-{}", std::process::id()));
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let expected: Vec<u8> = (0..256 * 1024).map(|index| (index % 251) as u8).collect();
        let url = runtime.block_on(async {
            let (url, server) = serve_artwork("200 OK", expected.clone()).await;
            let bytes = loader.fetch(&url).await.expect("downloaded artwork");
            assert_eq!(&*bytes, expected.as_slice());
            drop(bytes);
            server.await.unwrap();
            wait_for_artwork_file(&loader.inner.cache_path(&url), &expected).await;
            url
        });
        let path = loader.inner.cache_path(&url);
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        assert!(!path.with_extension("part").exists());

        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        // The server is gone. A new loader must recover the original bytes
        // from the completed cache, without requesting the URL again.
        assert_eq!(&*runtime.block_on(loader.fetch(&url)).unwrap(), expected);
        assert_eq!(loader.cached_file(&url), Some(path));
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn artwork_cache_write_failure_keeps_download_usable() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-art-write-failure-{}",
            std::process::id()
        ));
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let (bytes, path) = runtime.block_on(async {
            let (url, server) = serve_artwork("200 OK", b"complete artwork".to_vec()).await;
            let path = loader.inner.cache_path(&url);
            // A directory cannot be replaced by a file, even by an admin.
            std::fs::create_dir(&path).unwrap();
            let bytes = loader
                .fetch(&url)
                .await
                .expect("display does not depend on caching");
            server.await.unwrap();
            (bytes, path)
        });
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        assert_eq!(&*bytes, b"complete artwork");
        assert!(
            path.is_dir(),
            "the failed replacement preserves the old path"
        );
        assert!(
            !std::fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| entry.path().extension().is_some_and(|ext| ext == "part")),
            "failed cache writes must clean up their temporary .part files"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejected_artwork_responses_do_not_create_cache_files() {
        let dir =
            std::env::temp_dir().join(format!("tidalfast-art-rejected-{}", std::process::id()));
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        runtime.block_on(async {
            for (status, body, message) in [
                ("404 Not Found", Vec::new(), "artwork request failed: 404"),
                ("200 OK", vec![1; MAX_ART_BYTES + 1], "artwork is too large"),
            ] {
                let (url, server) = serve_artwork(status, body).await;
                let error = loader.fetch(&url).await.unwrap_err();
                assert!(error.starts_with(message), "{error}");
                server.await.unwrap();
            }
        });
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A picture the server refuses (a deleted GitHub account's avatar, or
    /// every avatar once GitHub's hourly limit is spent) was asked for again
    /// at each two-second eviction while its card stayed on screen.
    #[test]
    fn artwork_the_server_refused_is_not_asked_for_again_every_eviction() {
        use std::io::{Read, Write};
        let dir =
            std::env::temp_dir().join(format!("tidalfast-art-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/avatar", listener.local_addr().unwrap());
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut head = [0u8; 2048];
                let _ = stream.read(&mut head);
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        for _ in 0..4 {
            // A frame asks, the answer comes, the two-second pass runs.
            let _ = BytesLoader::load(&loader, &ctx, &url);
            loader.wait_idle();
            assert!(BytesLoader::load(&loader, &ctx, &url).is_err());
            loader.evict(&ctx);
        }
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);
        runtime.shutdown_timeout(Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A server that answers every request with `reply`, and counts them.
    fn counting_server(reply: Vec<u8>) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/cover", listener.local_addr().unwrap());
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut head = [0u8; 2048];
                let _ = stream.read(&mut head);
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = stream.write_all(&reply);
            }
        });
        (url, requests)
    }

    /// A blurred cover (a page header's wash, the lyrics backdrop) the
    /// server says it does not have is left alone as long as the cover
    /// itself is, not asked for every few seconds while the page is open.
    #[test]
    fn a_blurred_cover_the_server_refused_waits_before_asking_again() {
        let dir = crate::paths::unique_test_dir("art-blur-refused");
        let (url, requests) = counting_server(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        );
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        let mut backdrop = LyricsBackdrop::default();
        let wash = format!("{WASH_PREFIX}{url}");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !covers.retry_at.contains_key(&wash) || backdrop.retry_at.is_none() {
            assert!(Instant::now() < deadline, "no answer");
            covers.wash(&ctx, &loader, &url);
            backdrop.texture(&ctx, &loader, Some(&url));
            std::thread::sleep(Duration::from_millis(5));
        }
        let soon = Instant::now() + Duration::from_secs(60);
        assert!(
            covers.retry_at[&wash] > soon,
            "the header asks again at once"
        );
        assert!(
            backdrop.retry_at.unwrap() > soon,
            "the backdrop asks again at once"
        );
        assert!(requests.load(std::sync::atomic::Ordering::SeqCst) <= 2);
        runtime.shutdown_timeout(Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Artwork over the size limit is not kept on disk, so asking again
    /// downloads all of it again: it is left alone like a refusal.
    #[test]
    fn artwork_too_large_to_keep_is_not_downloaded_again_every_eviction() {
        let dir = crate::paths::unique_test_dir("art-too-large");
        let mut reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            MAX_ART_BYTES + 1
        )
        .into_bytes();
        reply.resize(reply.len() + MAX_ART_BYTES + 1, 0);
        let (url, requests) = counting_server(reply);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let _ = BytesLoader::load(&loader, &ctx, &url);
            loader.wait_idle();
            assert!(BytesLoader::load(&loader, &ctx, &url).is_err());
            loader.evict(&ctx);
        }
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);
        runtime.shutdown_timeout(Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn cached_png(loader: &ArtLoader, uri: &str, rgb: [u8; 3]) {
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(64, 64, image::Rgb(rgb))
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(loader.inner.cache_path(uri), encoded.into_inner()).unwrap();
    }

    /// Calls `texture` until `ready` accepts its answer, as frames would.
    fn backdrop_frames(
        runtime: &tokio::runtime::Runtime,
        backdrop: &mut LyricsBackdrop,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: Option<&str>,
        mut each_frame: impl FnMut(),
        ready: impl Fn(Option<&egui::TextureHandle>) -> bool,
    ) {
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    each_frame();
                    if ready(backdrop.texture(ctx, loader, uri)) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the backdrop settles");
        });
    }

    /// #561: a cover painted beside the backdrop releases the loader's bytes
    /// every frame once its texture exists. The backdrop must still appear.
    #[test]
    fn lyrics_backdrop_appears_while_a_cover_releases_the_same_artwork() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("tidalfast-backdrop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let uri = "https://i.scdn.co/image/backdrop";
        cached_png(&loader, uri, [200, 40, 40]);
        loader.inner.entries.lock().unwrap().insert(
            uri.into(),
            Entry::Ready {
                retained: 0,
                bytes: None,
                last_used: Instant::now(),
            },
        );
        let mut backdrop = LyricsBackdrop::default();
        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(uri),
            || {
                loader.release_bytes(uri);
            },
            |texture| texture.is_some(),
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A new song keeps the old backdrop until its own is ready, a failed
    /// download is asked for again, and no song clears the backdrop.
    #[test]
    fn lyrics_backdrop_holds_the_previous_song_and_retries_failures() {
        let runtime = artwork_test_runtime();
        let dir =
            std::env::temp_dir().join(format!("tidalfast-backdrop-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let first = "https://i.scdn.co/image/first";
        // Nothing listens here, so the first attempt at this song fails.
        let second = "http://127.0.0.1:9/second";
        cached_png(&loader, first, [200, 40, 40]);
        let mut backdrop = LyricsBackdrop::default();
        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(first),
            || {},
            |t| t.is_some(),
        );
        let shown = backdrop.texture.as_ref().unwrap().id();

        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(second),
            || {},
            |t| {
                assert_eq!(t.map(|t| t.id()), Some(shown), "the old backdrop stays");
                true
            },
        );
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while backdrop.retry_at.is_none() {
                    backdrop.texture(&ctx, &loader, Some(second));
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the failed download is noticed");
        });
        assert_eq!(backdrop.texture.as_ref().map(|t| t.id()), Some(shown));

        cached_png(&loader, second, [40, 40, 200]);
        backdrop.retry_at = Some(Instant::now());
        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(second),
            || {},
            |t| t.is_some_and(|t| t.id() != shown),
        );

        assert!(backdrop.texture(&ctx, &loader, None).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn blurred_background_rejects_oversized_decode_before_thumbnailing() {
        let image = image::RgbImage::from_pixel(8193, 1, image::Rgb([20, 30, 40]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        assert!(blurred_background(bytes.get_ref(), LYRICS_BLUR).is_none());
    }

    fn softened_test_image() -> egui::ColorImage {
        egui::ColorImage::filled([1, 1], egui::Color32::WHITE)
    }

    /// A painted cover keeps only its texture: the encoded bytes and the
    /// decoded image both go, and a softened cover of the same artwork is
    /// still made, from the disk cache.
    #[test]
    fn painted_covers_keep_only_their_texture() {
        let runtime = artwork_test_runtime();
        let dir =
            std::env::temp_dir().join(format!("tidalfast-painted-texture-{}", std::process::id()));
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        let uri = "https://i.scdn.co/image/painted";
        cached_png(&loader, uri, [20, 30, 40]);
        let bytes: Arc<[u8]> = std::fs::read(loader.inner.cache_path(uri)).unwrap().into();
        loader.inner.entries.lock().unwrap().insert(
            uri.into(),
            Entry::Ready {
                retained: bytes.len(),
                bytes: Some(bytes),
                last_used: Instant::now(),
            },
        );
        let decoded_bytes = |ctx: &egui::Context| -> usize {
            ctx.loaders()
                .image
                .lock()
                .iter()
                .map(|loader| loader.byte_size())
                .sum()
        };
        let texture_ready = |ctx: &egui::Context| {
            matches!(
                ctx.try_load_texture(uri, COVER_UNSCALED, Default::default()),
                Ok(egui::load::TexturePoll::Ready { .. })
            )
        };
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !texture_ready(&ctx) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                assert!(decoded_bytes(&ctx) > 0, "egui decoded the cover");
                // What painting the cover does on the frame its texture appears.
                assert!(loader.release_bytes(uri));
                forget_decoded(&ctx, uri);
                assert!(!loader.release_bytes(uri), "only the first frame releases");
                assert_eq!(decoded_bytes(&ctx), 0, "the decoded copy is let go");
                assert!(texture_ready(&ctx), "the texture stays");

                let mut covers = SoftenedCovers::default();
                loop {
                    let texture = covers.texture(&ctx, &loader, uri);
                    assert!(
                        matches!(
                            loader.inner.entries.lock().unwrap().get(uri),
                            Some(Entry::Ready { bytes: None, .. })
                        ),
                        "softening must not restart the byte loader"
                    );
                    if let Some(texture) = texture {
                        assert_eq!(texture.size(), [128, 128], "a preview at half the side");
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                loop {
                    if let Some(texture) = covers.blurred_to(&ctx, &loader, uri, 2.0) {
                        assert_eq!(texture.size(), [256, 256], "a theme blur keeps full size");
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                assert!(covers.pending.is_empty());
            })
            .await
            .expect("a painted cover is softened from the disk cache");
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Artwork that cannot be read right now, offline say, is asked for
    /// again a little later rather than given up on.
    #[test]
    fn softened_cover_retries_artwork_it_could_not_read() {
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        covers.pending.insert("offline".to_string());
        covers
            .ready_tx
            .send(("offline".to_string(), Err("no network".to_string())))
            .unwrap();
        covers.receive_ready(&ctx);
        assert!(covers.pending.is_empty());
        assert!(!covers.failed.contains("offline"));
        assert!(covers.retry_at.contains_key("offline"));
    }

    #[test]
    fn softened_cover_pending_requests_are_deduplicated() {
        let runtime = artwork_test_runtime();
        let dir =
            std::env::temp_dir().join(format!("tidalfast-softened-pending-{}", std::process::id()));
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        covers.pending.insert("pending".to_string());

        assert!(covers.texture(&ctx, &loader, "pending").is_none());
        assert_eq!(covers.pending.len(), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn softened_cover_completion_and_failure_clear_pending_state() {
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        covers.pending.insert("ready".to_string());
        covers.pending.insert("broken".to_string());
        covers
            .ready_tx
            .send(("ready".to_string(), Ok(Some(softened_test_image()))))
            .unwrap();
        covers
            .ready_tx
            .send(("broken".to_string(), Ok(None)))
            .unwrap();

        covers.receive_ready(&ctx);

        assert!(covers.pending.is_empty());
        assert!(covers.textures.contains_key("ready"));
        assert!(covers.failed.contains("broken"));
    }

    #[test]
    fn softened_cover_completion_evicts_the_oldest_texture() {
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        let now = Instant::now();
        for index in 0..HELD_COVERS {
            covers.textures.insert(
                format!("cover-{index}"),
                SoftenedCover {
                    texture: ctx.load_texture(
                        format!("cover-{index}"),
                        softened_test_image(),
                        egui::TextureOptions::LINEAR,
                    ),
                    last_used: now + Duration::from_secs(index as u64),
                },
            );
        }
        covers.pending.insert("fresh".to_string());
        covers
            .ready_tx
            .send(("fresh".to_string(), Ok(Some(softened_test_image()))))
            .unwrap();

        covers.receive_ready(&ctx);

        assert_eq!(covers.textures.len(), HELD_COVERS);
        assert!(!covers.textures.contains_key("cover-0"));
        assert!(covers.textures.contains_key("fresh"));
    }

    #[test]
    fn blurred_background_blurs_edges_and_bounds_texture_size() {
        let image = image::RgbImage::from_fn(640, 320, |x, _| {
            if x < 320 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let background = blurred_background(bytes.get_ref(), LYRICS_BLUR).expect("valid artwork");
        assert_eq!(background.size, [256, 128]);
        let center = background.pixels[64 * 256 + 128];
        assert!(
            center.r() > 40 && center.b() > 40,
            "the edge must be blurred: {center:?}"
        );
        assert!(
            background.pixels[0].r() > 240,
            "the cover's colors remain recognizable"
        );
        assert!(blurred_background(b"broken artwork", LYRICS_BLUR).is_none());
    }

    /// The media controls ask for a file rather than a URL, and have to be
    /// told "not yet" rather than handed a path to nothing: macOS loads cover
    /// art itself and dereferences a failed load without checking it, which
    /// takes the whole process with it.
    #[test]
    fn a_cached_file_is_named_only_once_it_is_really_there() {
        let dir = std::env::temp_dir().join(format!("tidalfast-art-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime to hand the loader");
        let loader = ArtLoader::new(
            reqwest::Client::new(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let url = "https://i.scdn.co/image/abc";

        assert_eq!(loader.cached_file(url), None, "nothing downloaded yet");

        // A half-written download never appears under its real name -- the
        // cache renames one into place -- but an empty file is not artwork.
        let path = loader.inner.cache_path(url);
        std::fs::write(&path, b"").expect("an empty file");
        assert_eq!(loader.cached_file(url), None, "empty is not artwork");

        std::fs::write(&path, b"\xff\xd8\xff jpeg-ish").expect("a file with bytes");
        assert_eq!(loader.cached_file(url), Some(path));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefetching_starts_one_download_and_not_another() {
        let dir = std::env::temp_dir().join(format!("tidalfast-prefetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime to hand the loader");
        let loader = ArtLoader::new(
            reqwest::Client::new(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let ctx = egui::Context::default();
        let url = "https://i.scdn.co/image/never-drawn";

        assert!(loader.prefetch(&ctx, url), "nobody has asked for it yet");
        assert!(!loader.prefetch(&ctx, url), "it is already on its way");

        // A scheme the loader does not answer for is refused outright, the
        // same as in `load`, and nothing is remembered about it.
        let local = "file:///tmp/cover.jpg";
        assert!(
            !loader.prefetch(&ctx, local),
            "not a URL this loader fetches"
        );
        assert!(
            !loader
                .inner
                .entries
                .lock()
                .expect("the entries")
                .contains_key(local),
            "a URI it cannot fetch was remembered anyway"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn accent_color_finds_dominant_hue() {
        let mut image = image::RgbImage::new(16, 16);
        for (x, _, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 12 {
                image::Rgb([20, 120, 200])
            } else {
                image::Rgb([255, 255, 255])
            };
        }
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let color = accent_color(&bytes).unwrap();
        assert!(
            color[2] > color[0],
            "expected the blue field, got {color:?}"
        );
    }

    /// #813: TIDAL's CDN sometimes serves a cover's bytes as WebP: the
    /// same playlist can return a JPEG URL one time and a WebP URL the
    /// next. The decoder behind both the page tint and egui's image loaders
    /// must accept WebP, or every size of that cover shows the placeholder.
    #[test]
    fn webp_cover_bytes_tint_and_decode_through_the_image_loaders() {
        let image = image::RgbImage::from_pixel(16, 16, image::Rgb([20, 120, 200]));
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::WebP,
            )
            .expect("the image crate encodes WebP");
        let color = accent_color(&bytes).expect("a WebP cover tints the page");
        assert!(
            color[2] > color[0],
            "expected the blue field, got {color:?}"
        );

        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("tidalfast-art-webp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        let uri = "https://i.scdn.co/image/webp-cover";
        let payload: Arc<[u8]> = bytes.into();
        loader.inner.entries.lock().unwrap().insert(
            uri.into(),
            Entry::Ready {
                retained: payload.len(),
                bytes: Some(payload),
                last_used: Instant::now(),
            },
        );
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    match ctx.try_load_texture(uri, Default::default(), Default::default()) {
                        Ok(egui::load::TexturePoll::Ready { .. }) => break,
                        Ok(egui::load::TexturePoll::Pending { .. }) => {}
                        Err(error) => panic!("the WebP cover failed to decode: {error}"),
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the WebP cover produces a texture");
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn held(items: &[(&str, u64, usize)]) -> Vec<(String, Instant, usize)> {
        let base = Instant::now();
        items
            .iter()
            .map(|(url, age_secs, bytes)| {
                (
                    (*url).to_string(),
                    base - std::time::Duration::from_secs(*age_secs),
                    *bytes,
                )
            })
            .collect()
    }

    /// Rule: nothing is let go of while it all fits. This is the case
    /// that matters: an evening of listening never reaches the budget,
    /// so no cover ever blinks out and back (#129).
    #[test]
    fn artwork_that_fits_is_all_kept() {
        let art = held(&[("a", 600, 1000), ("b", 300, 1000), ("c", 1, 1000)]);
        assert!(over_budget(art, 10_000, None).is_empty());
    }

    /// Rule: over the budget, the oldest go first, and only as many as
    /// it takes to fit.
    #[test]
    fn the_oldest_go_until_the_rest_fit() {
        let art = held(&[
            ("oldest", 900, 1000),
            ("middle", 600, 1000),
            ("newest", 1, 1000),
        ]);
        assert_eq!(over_budget(art, 2000, None), vec!["oldest"]);
    }

    #[test]
    fn enough_go_to_get_under_the_budget() {
        let art = held(&[
            ("oldest", 900, 1000),
            ("middle", 600, 1000),
            ("newest", 1, 1000),
        ]);
        assert_eq!(
            over_budget(art, 900, None),
            vec!["oldest", "middle", "newest"]
        );
    }

    /// Rule: artwork on screen is kept even over the budget, so a page
    /// showing more covers than fit does not blink its own away.
    #[test]
    fn artwork_on_screen_stays_over_the_budget() {
        let art = held(&[
            ("oldest", 900, 1000),
            ("middle", 600, 1000),
            ("newest", 1, 1000),
        ]);
        let on_screen = Instant::now() - Duration::from_secs(700);
        assert_eq!(over_budget(art, 0, Some(on_screen)), vec!["oldest"]);
    }

    /// Rule: an empty gallery asks nothing of anyone.
    #[test]
    fn nothing_held_lets_nothing_go() {
        assert!(over_budget(Vec::new(), 0, None).is_empty());
    }

    fn retained_total(loader: &ArtLoader) -> usize {
        let encoded: usize = loader
            .inner
            .entries
            .lock()
            .expect("lock")
            .values()
            .map(|entry| match entry {
                Entry::Ready { retained, .. } => *retained,
                _ => 0,
            })
            .sum();
        let textures: usize = loader
            .inner
            .textures
            .lock()
            .expect("lock")
            .values()
            .flat_map(HashMap::values)
            .map(|copy| copy.bytes)
            .sum();
        encoded + textures
    }

    #[test]
    fn large_covers_evict_using_texture_sizes() {
        let one = texture_bytes(640, 640);
        assert_eq!(one, 640 * 640 * 4);
        let jpeg = 50_000usize;
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-art-budget-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for eviction");
        let loader = ArtLoader::new(
            reqwest::Client::new(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let now = Instant::now();
        for i in 0..40 {
            let url = format!("https://i.scdn.co/image/{i}");
            loader.inner.entries.lock().expect("lock").insert(
                url,
                Entry::Ready {
                    bytes: Some(Arc::from(vec![0u8; jpeg])),
                    last_used: now - Duration::from_secs(40 - i),
                    retained: jpeg,
                },
            );
        }
        let jpeg_total = retained_total(&loader);
        assert!(
            jpeg_total < HELD_BYTES,
            "JPEG-only covers must still fit the budget: {jpeg_total}"
        );
        for i in 0..40 {
            let url = format!("https://i.scdn.co/image/{i}");
            loader.release_bytes(&url);
            assert!(loader.note_texture(&url, &scaled_uri(&url, 640), 640, 640));
        }
        let before = retained_total(&loader);
        assert_eq!(before, 40 * one);
        assert!(
            before > HELD_BYTES,
            "640×640 cover textures must exceed the budget: {before}"
        );
        let ctx = egui::Context::default();
        loader.evict(&ctx);
        let after = retained_total(&loader);
        assert!(
            after <= HELD_BYTES,
            "eviction must bring retained texture bytes under budget: after={after}"
        );
        assert!(
            after < before,
            "a long scroll of large covers must free memory: before={before} after={after}"
        );
        let entries = loader.inner.entries.lock().expect("lock");
        assert!(
            !entries.contains_key("https://i.scdn.co/image/0"),
            "the oldest scrolled-away cover must go first"
        );
        assert!(
            entries.contains_key("https://i.scdn.co/image/39"),
            "the cover just scrolled into view must stay"
        );
        drop(entries);
        assert!(
            !loader
                .inner
                .textures
                .lock()
                .expect("lock")
                .contains_key("https://i.scdn.co/image/0"),
            "its scaled copies go with it"
        );
        loader.forget_all();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scaled_cover_uris_round_trip_and_step_by_16_pixels() {
        let url = "https://i.scdn.co/image/ab67";
        let uri = scaled_uri(url, 96);
        assert_eq!(parse_scaled(&uri), Some((url, 96)));
        assert_eq!(parse_scaled(url), None, "the source itself is not scaled");
        assert_eq!(parse_scaled("bytes://cover#tidalfast-px=96"), None);
        // A recoloured copy has its own URI, which still names the cover and
        // its size, and carries the filter to the scaler.
        let filter = crate::css_filter::ColorFilter::parse("sepia(.9) hue-rotate(90deg)").unwrap();
        let filtered = filtered_uri(url, 96, &filter);
        assert_ne!(filtered, uri);
        assert_eq!(parse_scaled(&filtered), Some((url, 96)));
        assert_eq!(parse_filter(&filtered), Some(filter));
        assert_eq!(parse_filter(&uri), None);
        assert_eq!(cover_pixels(44.0), 48);
        assert_eq!(cover_pixels(64.0), 64);
        assert_eq!(cover_pixels(65.5), 80);
        assert_eq!(cover_pixels(0.0), 16);
        assert_eq!(cover_pixels(148.0 * 1.5), 224);
    }

    /// A cover is scaled down with a filter that keeps fine detail, and
    /// never up.
    #[test]
    fn covers_are_scaled_down_to_their_pixels_and_never_up() {
        let stripes = image::RgbImage::from_fn(300, 150, |x, _| {
            if x % 2 == 0 {
                image::Rgb([0, 0, 0])
            } else {
                image::Rgb([255, 255, 255])
            }
        });
        let small = scaled(stripes.clone().into(), 60);
        assert_eq!(small.size, [60, 30]);
        // Five stripes to a pixel average out to grey rather than landing on
        // whichever stripe a plain sample would hit.
        let [r, _, _, _] = small.pixels[15 * 60 + 30].to_srgba_unmultiplied();
        assert!((100..=160).contains(&r), "{r}");
        let same = scaled(stripes.into(), 640);
        assert_eq!(same.size, [300, 150]);
    }

    /// Averaging a large cover down before the Lanczos filter changes the
    /// picture by less than a level or two, on artwork full of fine lines
    /// and edges, and the copy is the size asked for.
    #[test]
    fn a_large_reduction_averages_first_for_the_same_picture() {
        let artwork = image::RgbImage::from_fn(640, 480, |x, y| {
            let line = ((x + 2 * y) / 3) % 7 < 2;
            let edge = x > 320 && y < 200;
            let shade = (x * 255 / 640) as u8;
            match (line, edge) {
                (true, _) => image::Rgb([255, 255, 255]),
                (false, true) => image::Rgb([200, 20, shade]),
                (false, false) => image::Rgb([shade, 60, 90]),
            }
        });
        let averaged = scaled(artwork.clone().into(), 64);
        assert_eq!(averaged.size, [64, 48]);
        let direct = image::DynamicImage::from(artwork)
            .resize_exact(64, 48, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        let difference: f64 = averaged
            .pixels
            .iter()
            .zip(direct.pixels())
            .map(|(averaged, direct)| {
                let averaged = averaged.to_srgba_unmultiplied();
                (0..3)
                    .map(|channel| {
                        (f64::from(averaged[channel]) - f64::from(direct[channel])).abs()
                    })
                    .sum::<f64>()
            })
            .sum::<f64>()
            / (64.0 * 48.0 * 3.0);
        assert!(difference < 2.0, "mean difference {difference}");
    }

    /// The same artwork wanted at two sizes, a library row's and a page
    /// header's: the row's copy, painted every frame, must not keep taking
    /// the bytes the header's copy is reloading from the disk, or the
    /// header stays blurry for good.
    #[test]
    fn a_second_size_of_painted_artwork_is_still_made() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("tidalfast-two-sizes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        ctx.add_image_loader(Arc::new(loader.scaler()));
        let url = "https://i.scdn.co/image/two-sizes";
        cached_png(&loader, url, [20, 30, 40]);
        let palette = crate::theme::Palette::dark();
        let small = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(32.0, 32.0));
        let large = egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(64.0, 64.0));
        let made = |ctx: &egui::Context, pixels: u32| {
            let uri = scaled_uri(url, pixels);
            ctx.tex_manager()
                .read()
                .allocated()
                .any(|(_, meta)| meta.name == uri)
        };
        let frame = |ctx: &egui::Context, rects: &[egui::Rect]| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                for rect in rects {
                    crate::ui::widgets::paint_cover(
                        ui,
                        &palette,
                        Some(url),
                        *rect,
                        6.0,
                        crate::theme::Icon::Music,
                        Some(&loader),
                    );
                }
            });
            output.textures_delta.clear();
        };
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !made(&ctx, 32) {
                    frame(&ctx, &[small]);
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                while !made(&ctx, 64) {
                    frame(&ctx, &[small, large]);
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("both sizes are made");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A panel resized from one size to the next leaves the copy at the
    /// old size unpainted; it goes. Two sizes painted together, a row's and
    /// a page header's, both stay, even after the window has sat idle for
    /// minutes, as does a cover's only copy.
    #[test]
    fn copies_no_longer_painted_at_their_size_are_let_go() {
        let now = Instant::now();
        let copy = |ago: u64| PaintedCopy {
            bytes: 1,
            painted: now - Duration::from_secs(ago),
        };
        let resized = "https://i.scdn.co/image/resized";
        let shared = "https://i.scdn.co/image/shared";
        let alone = "https://i.scdn.co/image/alone";
        let idle = "https://i.scdn.co/image/idle";
        let mut textures: HashMap<String, HashMap<String, PaintedCopy>> = HashMap::new();
        textures.insert(
            resized.into(),
            HashMap::from([
                (scaled_uri(resized, 224), copy(30)),
                (scaled_uri(resized, 256), copy(0)),
            ]),
        );
        textures.insert(
            shared.into(),
            HashMap::from([
                (scaled_uri(shared, 64), copy(1)),
                (scaled_uri(shared, 224), copy(0)),
            ]),
        );
        textures.insert(
            alone.into(),
            HashMap::from([(scaled_uri(alone, 64), copy(600))]),
        );
        textures.insert(
            idle.into(),
            HashMap::from([
                (scaled_uri(idle, 64), copy(601)),
                (scaled_uri(idle, 288), copy(600)),
            ]),
        );
        assert_eq!(superseded(&mut textures), [scaled_uri(resized, 224)]);
        assert_eq!(textures[resized].len(), 1);
        assert_eq!(textures[shared].len(), 2);
        assert_eq!(textures[alone].len(), 1);
        assert_eq!(textures[idle].len(), 2, "painted together, then idle");
    }

    /// A new window's egui holds none of the old one's textures, so each
    /// copy counts as new again, and its decoded image is let go of again.
    #[test]
    fn a_new_window_starts_without_copies() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("tidalfast-new-window-{}", std::process::id()));
        let loader = artwork_test_loader(&runtime, dir.clone());
        let url = "https://i.scdn.co/image/window";
        let uri = scaled_uri(url, 64);
        assert!(loader.note_texture(url, &uri, 64, 64));
        assert!(!loader.note_texture(url, &uri, 64, 64));
        loader.forget_textures();
        assert!(!loader.has_copy(url));
        assert!(loader.note_texture(url, &uri, 64, 64));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_nearest_copy_has_the_pixels_asked_for_or_is_the_largest() {
        let url = "https://i.scdn.co/image/nearest";
        let copies = [64, 224, 320].map(|pixels| scaled_uri(url, pixels));
        let nearest_to = |pixels| nearest(copies.iter().map(String::as_str), pixels);
        assert_eq!(nearest_to(200), Some(copies[1].as_str()));
        assert_eq!(nearest_to(224), Some(copies[1].as_str()));
        assert_eq!(nearest_to(32), Some(copies[0].as_str()));
        assert_eq!(nearest_to(640), Some(copies[2].as_str()), "none is enough");
        assert_eq!(nearest(std::iter::empty(), 64), None);
    }

    /// The textures `shapes` are painted with, besides the font atlas.
    fn painted_textures(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::TextureId> {
        shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) => rect.brush.as_ref().map(|brush| brush.fill_texture_id),
                egui::Shape::Mesh(mesh) => Some(mesh.texture_id),
                _ => None,
            })
            .filter(|texture| *texture != egui::TextureId::default())
            .collect()
    }

    /// The texture egui made of the copy at `uri`, once it has.
    fn texture_named(ctx: &egui::Context, uri: &str) -> Option<egui::TextureId> {
        ctx.tex_manager()
            .read()
            .allocated()
            .find(|(_, meta)| meta.name == uri)
            .map(|(texture, _)| *texture)
    }

    /// Paints frames until egui has made each of `uris`, painting `paint`.
    fn paint_until_made(
        runtime: &tokio::runtime::Runtime,
        ctx: &egui::Context,
        uris: &[String],
        mut paint: impl FnMut(&mut egui::Ui),
    ) {
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while uris.iter().any(|uri| texture_named(ctx, uri).is_none()) {
                    let mut output = ctx.run_ui(egui::RawInput::default(), &mut paint);
                    output.textures_delta.clear();
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the copies are made");
        });
    }

    /// A cover drawn at a new size shows its copy at the old one while the
    /// new copy is made, though the artwork's bytes are coming back from
    /// the disk for it, rather than the placeholder.
    #[test]
    fn a_cover_changing_size_keeps_its_picture_while_the_new_copy_is_made() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("tidalfast-resized-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        ctx.add_image_loader(Arc::new(loader.scaler()));
        let url = "https://i.scdn.co/image/resized";
        cached_png(&loader, url, [20, 30, 40]);
        let palette = crate::theme::Palette::dark();
        let at =
            |size: f32| egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(size, size));
        let cover = |ui: &mut egui::Ui, size: f32| {
            crate::ui::widgets::paint_cover(
                ui,
                &palette,
                Some(url),
                at(size),
                6.0,
                crate::theme::Icon::Music,
                Some(&loader),
            );
        };
        let small = scaled_uri(url, 32);
        paint_until_made(&runtime, &ctx, std::slice::from_ref(&small), |ui| {
            cover(ui, 32.0)
        });
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| cover(ui, 64.0));
        output.textures_delta.clear();
        assert!(texture_named(&ctx, &scaled_uri(url, 64)).is_none());
        assert_eq!(
            painted_textures(&output.shapes),
            [texture_named(&ctx, &small).unwrap()],
            "the small copy stands in"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A new song's cover still being made leaves the last song's showing.
    #[test]
    fn a_new_songs_cover_keeps_the_last_ones_place_until_it_is_made() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("tidalfast-next-song-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        ctx.add_image_loader(Arc::new(loader.scaler()));
        let [first, next] = [
            "https://i.scdn.co/image/first",
            "https://i.scdn.co/image/next",
        ];
        cached_png(&loader, first, [20, 30, 40]);
        cached_png(&loader, next, [200, 30, 40]);
        let palette = crate::theme::Palette::dark();
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(56.0, 56.0));
        let cover = |ui: &mut egui::Ui, url: &str| {
            crate::ui::widgets::playing_cover(
                ui,
                &palette,
                &loader,
                "bar",
                Some(url),
                rect,
                6.0,
                None,
            );
        };
        let shown = scaled_uri(first, 64);
        paint_until_made(&runtime, &ctx, std::slice::from_ref(&shown), |ui| {
            cover(ui, first)
        });
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| cover(ui, next));
        output.textures_delta.clear();
        assert_eq!(
            painted_textures(&output.shapes),
            [texture_named(&ctx, &shown).unwrap()],
            "the last song's cover stays"
        );
        paint_until_made(&runtime, &ctx, &[scaled_uri(next, 64)], |ui| {
            cover(ui, next)
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    fn png(rgb: [u8; 3]) -> Bytes {
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(64, 64, image::Rgb(rgb))
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        Bytes::Shared(Arc::from(encoded.into_inner()))
    }

    /// A fast scroll asks for many copies at once; only a few are made at
    /// a time.
    #[test]
    fn only_a_few_covers_are_scaled_at_once() {
        use egui::load::ImageLoader;
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("tidalfast-at-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        let scaler = loader.scaler();
        let uris: Vec<String> = (0..8)
            .map(|index| {
                let url = format!("https://i.scdn.co/image/scroll-{index}");
                cached_png(&loader, &url, [index * 20, 30, 40]);
                scaled_uri(&url, 32)
            })
            .collect();
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let mut ready = 0;
                    for uri in &uris {
                        if let Ok(ImagePoll::Ready { .. }) =
                            scaler.load(&ctx, uri, SizeHint::default())
                        {
                            ready += 1;
                        }
                    }
                    let (workers, working) = {
                        let state = scaler.state.lock().unwrap();
                        let working = state
                            .slots
                            .values()
                            .filter(|slot| matches!(slot, Slot::Working))
                            .count();
                        (state.workers, working)
                    };
                    assert!(workers <= SCALING_AT_ONCE, "{workers}");
                    assert!(working <= SCALING_AT_ONCE, "{working}");
                    if ready == uris.len() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("every copy is made in the end");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A cover scrolled past before its turn is dropped rather than made,
    /// while one still asked for is made. Asked for again, the dropped one
    /// is made too.
    #[test]
    fn a_copy_nobody_asks_for_any_more_is_not_made() {
        use egui::load::ImageLoader;
        let runtime = artwork_test_runtime();
        let ctx = egui::Context::default();
        let scaler = CoverScaler::new(runtime.handle().clone());
        let [gone, shown] = [
            scaled_uri("https://i.scdn.co/image/gone", 32),
            scaled_uri("https://i.scdn.co/image/shown", 32),
        ];
        {
            let mut state = scaler.state.lock().unwrap();
            let waiting = |ago: Duration| Slot::Waiting {
                asked: Instant::now() - ago,
                bytes: png([20, 30, 40]),
                pixels: 32,
            };
            state.slots.insert(gone.clone(), waiting(SCALING_STALE * 2));
            state.slots.insert(shown.clone(), waiting(Duration::ZERO));
            state.workers = 1;
        }
        scale_waiting(&scaler.state, &ctx);
        let state = scaler.state.lock().unwrap();
        assert!(!state.slots.contains_key(&gone), "dropped, not made");
        assert!(matches!(
            state.slots.get(&shown),
            Some(Slot::Ready { result: Ok(_), .. })
        ));
        assert_eq!(state.workers, 0, "the worker is done");
        drop(state);

        let dir =
            std::env::temp_dir().join(format!("tidalfast-asked-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        cached_png(&loader, "https://i.scdn.co/image/gone", [20, 30, 40]);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !matches!(
                    scaler.load(&ctx, &gone, SizeHint::default()),
                    Ok(ImagePoll::Ready { .. })
                ) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("asked for again, it is made");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A copy made after its cover left the screen, which no frame asks
    /// for, is let go of at the end of a pass; one just made, or asked for,
    /// is kept for egui to make its texture.
    #[test]
    fn a_made_copy_nobody_asks_for_is_let_go() {
        use egui::load::ImageLoader;
        let runtime = artwork_test_runtime();
        let scaler = CoverScaler::new(runtime.handle().clone());
        let made = |ago: Duration| Slot::Ready {
            result: Err("made".to_string()),
            asked: Instant::now() - ago,
        };
        let [gone, fresh] = [
            scaled_uri("https://i.scdn.co/image/gone", 32),
            scaled_uri("https://i.scdn.co/image/fresh", 32),
        ];
        {
            let mut state = scaler.state.lock().unwrap();
            state.slots.insert(gone.clone(), made(SCALING_STALE * 2));
            state.slots.insert(fresh.clone(), made(Duration::ZERO));
        }
        scaler.end_pass(1);
        let state = scaler.state.lock().unwrap();
        assert!(!state.slots.contains_key(&gone));
        assert!(state.slots.contains_key(&fresh));
    }

    /// The scaler makes the copy off the UI thread from the artwork
    /// loader's bytes, and holds it only until it is forgotten.
    #[test]
    fn the_scaler_makes_a_copy_from_the_artwork_loader() {
        use egui::load::ImageLoader;
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("tidalfast-scaler-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        let scaler = loader.scaler();
        let url = "https://i.scdn.co/image/scaled";
        cached_png(&loader, url, [20, 30, 40]);
        let uri = scaled_uri(url, 32);
        assert!(matches!(
            scaler.load(&ctx, url, SizeHint::default()),
            Err(LoadError::NotSupported)
        ));
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    match scaler.load(&ctx, &uri, SizeHint::default()) {
                        Ok(ImagePoll::Ready { image }) => {
                            assert_eq!(image.size, [32, 32]);
                            break;
                        }
                        Ok(ImagePoll::Pending { .. }) => {}
                        Err(error) => panic!("{error}"),
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the scaled copy is made");
        });
        assert_eq!(scaler.byte_size(), 32 * 32 * 4);
        scaler.forget(&uri);
        assert_eq!(scaler.byte_size(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn releasing_bytes_reloads_from_disk_off_the_ui_thread() {
        use egui::load::BytesLoader;
        use std::time::Duration as StdDuration;

        let dir = std::env::temp_dir().join(format!(
            "tidalfast-art-reload-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for disk reload");
        let loader = ArtLoader::new(
            reqwest::Client::new(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let url = "https://i.scdn.co/image/reload";
        let path = loader.inner.cache_path(url);
        std::fs::create_dir_all(path.parent().expect("cache dir")).expect("cache dir");
        std::fs::write(&path, b"\xff\xd8\xff jpeg-ish").expect("cached jpeg");
        loader.inner.entries.lock().expect("lock").insert(
            url.to_string(),
            Entry::Ready {
                bytes: None,
                last_used: Instant::now(),
                retained: 0,
            },
        );
        let ctx = egui::Context::default();
        let first = loader.load(&ctx, url).expect("load");
        assert!(
            matches!(first, BytesPoll::Pending { .. }),
            "disk reload must not block the UI thread"
        );
        let deadline = Instant::now() + StdDuration::from_secs(2);
        loop {
            std::thread::sleep(StdDuration::from_millis(20));
            match loader.load(&ctx, url) {
                Ok(BytesPoll::Ready { .. }) => break,
                Ok(BytesPoll::Pending { .. }) if Instant::now() < deadline => continue,
                Ok(_) => panic!("reload did not finish in time"),
                Err(error) => panic!("reload failed: {error}"),
            }
        }
        loader.forget_all();
        assert!(loader.inner.entries.lock().expect("lock").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_cache_sweep_evicts_oldest_files_above_cap_and_cleans_stale_parts() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-art-disk-sweep-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let old_file = dir.join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let new_file = dir.join("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        let stale_part = dir.join("cccccccccccccccccccccccccccccccccccccccc.part");
        std::fs::write(&old_file, vec![1u8; 100]).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(&new_file, vec![2u8; 100]).unwrap();
        std::fs::write(&stale_part, b"partial").unwrap();

        let min_seq = ART_TEMP_SEQ.load(Ordering::Relaxed);
        sweep_disk_cache(&dir, 150, PartSweepPolicy::Startup { min_seq });

        assert!(
            !stale_part.exists(),
            "startup sweep removes legacy .part files"
        );
        assert!(
            !old_file.exists(),
            "oldest cached file is evicted above cap"
        );
        assert!(new_file.exists(), "newest cached file stays within cap");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_fetches_for_same_url_are_deduplicated_via_singleflight() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = std::env::temp_dir().join(format!(
            "tidalfast-art-singleflight-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/singleflight", listener.local_addr().unwrap());
            let hits_server = Arc::clone(&hits);
            let server = tokio::spawn(async move {
                loop {
                    let Ok((mut socket, _)) = listener.accept().await else {
                        break;
                    };
                    hits_server.fetch_add(1, Ordering::SeqCst);
                    let mut req = Vec::new();
                    while !req.ends_with(b"\r\n\r\n") {
                        let Ok(byte) = socket.read_u8().await else {
                            return;
                        };
                        req.push(byte);
                    }
                    // Brief pause so concurrent callers overlap in flight.
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    let body = b"singleflight-artwork";
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(body).await;
                }
            });

            let (r1, r2, r3, r4) = tokio::join!(
                loader.fetch(&url),
                loader.fetch(&url),
                loader.fetch(&url),
                loader.fetch(&url),
            );
            for res in [r1, r2, r3, r4] {
                assert_eq!(&*res.unwrap(), b"singleflight-artwork");
            }
            server.abort();
        });

        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "concurrent fetches for the same URL must issue only 1 HTTP request"
        );
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn softened_covers_caps_failed_and_prunes_expired_retries() {
        let mut covers = SoftenedCovers::default();
        let base = Instant::now();

        for i in 0..(MAX_SOFTENED_TRACKED + 20) {
            covers.record_failed(format!("broken-{i}"));
        }
        assert_eq!(covers.failed.len(), MAX_SOFTENED_TRACKED);
        assert!(!covers.failed.contains("broken-0"));
        assert!(
            covers
                .failed
                .contains(&format!("broken-{}", MAX_SOFTENED_TRACKED + 19))
        );

        for i in 0..(MAX_SOFTENED_TRACKED + 10) {
            covers.record_retry(format!("retry-{i}"), base + Duration::from_millis(i as u64));
        }
        assert_eq!(covers.retry_at.len(), MAX_SOFTENED_TRACKED);
        assert!(!covers.retry_at.contains_key("retry-0"));

        // Expired retry timestamps are pruned on the next insert.
        let later = base + BACKDROP_RETRY + Duration::from_secs(5);
        covers.record_retry("fresh-retry".into(), later);
        assert_eq!(covers.retry_at.len(), 1);
        assert!(covers.retry_at.contains_key("fresh-retry"));
    }

    #[test]
    fn forgotten_in_flight_prefetch_does_not_resurrect_entry() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-art-forget-race-{:016x}",
            rand::random::<u64>()
        ));
        let loader = ArtLoader::new(
            Http::new(reqwest::Client::new()),
            RuntimeGate::new(runtime.handle().clone()),
            dir.clone(),
        );
        let ctx = egui::Context::default();
        let (arrived_tx, arrived_rx) = std::sync::mpsc::channel();
        let (release_tx, mut release_rx) = tokio::sync::oneshot::channel::<()>();

        let url = runtime.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut req = Vec::new();
                while !req.ends_with(b"\r\n\r\n") {
                    let Ok(byte) = socket.read_u8().await else {
                        return;
                    };
                    req.push(byte);
                }
                let _ = arrived_tx.send(());
                let _ = (&mut release_rx).await;
                let resp = b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = socket.write_all(resp).await;
            });
            format!("http://{addr}/cover.jpg")
        });

        assert!(loader.prefetch(&ctx, &url));
        arrived_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("prefetch must reach the server");

        // Forget everything while the request is still in flight, then let it finish.
        loader.forget_all();
        let _ = release_tx.send(());
        // Wait for the in-flight request to finish and release singleflight.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !loader
                .inner
                .in_flight
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_empty()
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(25));

        assert!(
            loader.prefetch(&ctx, &url),
            "in-flight fetch from before forget_all must not resurrect an entry"
        );
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chunked_oversized_response_is_aborted_at_max_art_bytes_before_buffering_all() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = crate::paths::unique_test_dir("art-stream-cap");
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let sent_bytes = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/huge.bin", listener.local_addr().unwrap());
            let sent = Arc::clone(&sent_bytes);
            let server = tokio::spawn(async move {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut req = Vec::new();
                while !req.ends_with(b"\r\n\r\n") {
                    let Ok(byte) = socket.read_u8().await else {
                        return;
                    };
                    req.push(byte);
                }
                let header =
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                if socket.write_all(header).await.is_err() {
                    return;
                }
                // Stream up to 64 MiB in 256 KiB chunks; client must close once
                // MAX_ART_BYTES (8 MiB) is exceeded rather than reading it all.
                let chunk_data = vec![b'x'; 256 * 1024];
                let chunk_head = format!("{:x}\r\n", chunk_data.len()).into_bytes();
                for _ in 0..256 {
                    if socket.write_all(&chunk_head).await.is_err()
                        || socket.write_all(&chunk_data).await.is_err()
                        || socket.write_all(b"\r\n").await.is_err()
                    {
                        break;
                    }
                    sent.fetch_add(chunk_data.len(), Ordering::SeqCst);
                }
            });

            let err = loader.fetch(&url).await.unwrap_err();
            assert_eq!(err, TOO_LARGE);
            let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
        });

        assert!(
            sent_bytes.load(Ordering::SeqCst) < 32 * 1024 * 1024,
            "stream must terminate shortly after MAX_ART_BYTES, sent {} bytes",
            sent_bytes.load(Ordering::SeqCst)
        );
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redirect_policy_blocks_ssrf_and_plain_http_while_allowing_local_mock_servers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // Non-loopback initial URLs may only redirect to safe remote HTTPS URLs.
        let remote = "https://cdn.example.com/wallpaper.png";
        assert!(redirect_target_allowed(
            remote,
            "https://images.example.org/bg.webp"
        ));
        for unsafe_target in [
            "http://cdn.example.com/wallpaper.png",
            "http://127.0.0.1:8080/secret",
            "http://localhost:8080/secret",
            "https://127.0.0.1/secret",
            "https://169.254.169.254/latest/meta-data/",
            "https://192.168.1.1/admin",
            "https://10.0.0.1/internal",
            "https://[::1]/secret",
            "https://[::ffff:127.0.0.1]/secret",
            "https://user:pass@cdn.example.com/wallpaper.png",
        ] {
            assert!(
                !redirect_target_allowed(remote, unsafe_target),
                "remote redirect to {unsafe_target} must be rejected"
            );
        }

        // Loopback initial URLs (local tests) may redirect within loopback,
        // but still cannot redirect to non-loopback plain HTTP or link-local IPs.
        assert!(redirect_target_allowed(
            "http://127.0.0.1:1234/start",
            "http://127.0.0.1:1234/target"
        ));
        assert!(!redirect_target_allowed(
            "http://127.0.0.1:1234/start",
            "http://169.254.169.254/latest/meta-data/"
        ));
        assert!(!redirect_target_allowed(
            "http://127.0.0.1:1234/start",
            "http://example.com/plain.png"
        ));

        // End-to-end verification with build_art_client: a redirect to an unsafe
        // link-local URL is rejected before connecting, and a loopback->loopback
        // redirect succeeds.
        let dir = crate::paths::unique_test_dir("art-redirect-policy");
        let runtime = artwork_test_runtime();
        let client = build_art_client(&crate::settings::ProxyConfig::Off).unwrap();
        let loader = ArtLoader::new(client, runtime.handle().clone(), dir.clone());

        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                for _ in 0..3 {
                    let Ok((mut socket, _)) = listener.accept().await else {
                        break;
                    };
                    let mut req = Vec::new();
                    while !req.ends_with(b"\r\n\r\n") {
                        let Ok(byte) = socket.read_u8().await else {
                            return;
                        };
                        req.push(byte);
                    }
                    let req_line = String::from_utf8_lossy(&req);
                    let resp = if req_line.starts_with("GET /bad ") {
                        "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/meta\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    } else if req_line.starts_with("GET /ok ") {
                        format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://{addr}/final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nGOOD"
                            .to_string()
                    };
                    let _ = socket.write_all(resp.as_bytes()).await;
                }
            });

            let bad_err = loader
                .fetch(&format!("http://{addr}/bad"))
                .await
                .unwrap_err();
            assert!(
                bad_err.starts_with(REFUSED),
                "blocked redirect should be a lasting refusal: {bad_err}"
            );
            let ok_bytes = loader.fetch(&format!("http://{addr}/ok")).await.unwrap();
            assert_eq!(&*ok_bytes, b"GOOD");
            server.abort();
        });

        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
