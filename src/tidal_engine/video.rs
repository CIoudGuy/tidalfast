//! Music videos: TIDAL's HLS streams of MPEG-TS segments, H.264 picture
//! and AAC sound.
//!
//! The engine plays a video like a track. Its decode thread fetches the
//! segments a few ahead (`Fetcher`), splits each ([`super::ts`]), decodes
//! the sound with symphonia into the same output chain as any track (so
//! volume, the equalizer and the exclusive output carry on), and hands the
//! segment itself to the [`VideoHub`]. The interface's video player takes
//! segments from the hub and decodes the picture on the platform's H.264
//! decoder, showing each frame when the sound reaches its time: the sound
//! is the clock.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_AAC, CodecParameters, Decoder, DecoderOptions};
use symphonia::core::formats::Packet;

use super::buffer::Refresh;
use super::hls::{self, MediaPlaylist, VideoQuality};
use super::ts;

/// Maximum signed-URL renewals per fetcher run.
const MAX_REFRESHES: u32 = 3;

/// The message shown, and the queue skips on, for a video that cannot play.
pub const UNPLAYABLE: &str = "This video can't be played in Tidalfast";
/// Segments fetched ahead of the one being decoded.
const PREFETCH: usize = 2;
/// Segments the hub keeps for the picture: the one playing and those the
/// sound has decoded ahead.
const HUB_SEGMENTS: usize = 5;
/// AAC frames hold this many samples per channel.
const AAC_FRAME: u32 = 1024;
/// Recently returned PCM kept in memory so pause-rewinds and short backward
/// seeks reuse decoded audio without re-downloading segments.
const RETAIN_MS: u32 = 10_000;

/// The hub the app's engines and its interface share.
pub fn app_hub() -> Arc<VideoHub> {
    static HUB: std::sync::OnceLock<Arc<VideoHub>> = std::sync::OnceLock::new();
    Arc::clone(HUB.get_or_init(Arc::default))
}

/// Whether `uri` names a music video.
pub fn is_video_uri(uri: &str) -> bool {
    uri.starts_with("tidal:video:")
}

/// How videos play: the quality setting and the hub the picture goes to.
#[derive(Clone, Default)]
pub struct VideoOptions {
    pub quality: VideoQuality,
    pub hub: Arc<VideoHub>,
}

impl std::fmt::Debug for VideoOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoOptions")
            .field("quality", &self.quality)
            .finish_non_exhaustive()
    }
}

/// One segment, ready for the picture decoder.
#[derive(Debug)]
pub struct VideoSegment {
    pub index: usize,
    /// Where its first frame (in display order) shows, in the video's time.
    pub first_frame_ms: u32,
    /// Where the next segment takes over.
    pub end_ms: u32,
    pub fps: f64,
    /// The whole MPEG-TS segment.
    pub bytes: Arc<Vec<u8>>,
}

#[derive(Default)]
struct HubStream {
    id: u64,
    uri: String,
    generation: u64,
    size: (u32, u32),
    /// Target timestamp of the last cached seek so the picture decoder
    /// starts there even before the UI clock catches up.
    seek_ms: Option<u32>,
    segments: VecDeque<Arc<VideoSegment>>,
}

#[derive(Default)]
struct HubState {
    next_id: u64,
    streams: Vec<HubStream>,
}

/// Where the engine's video streams leave their segments for the picture.
/// Shared by the engine and the interface.
pub struct VideoHub {
    state: Mutex<HubState>,
    /// The window's height in pixels, for Auto quality; 0 when unknown.
    fit_height: AtomicU32,
    /// Whether playback is currently active (true by default for standalone tests).
    playing: AtomicBool,
}

impl Default for VideoHub {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            fit_height: AtomicU32::new(0),
            playing: AtomicBool::new(true),
        }
    }
}

/// What the picture needs to know of the video playing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubInfo {
    /// Changes with each seek or new stream: drop what was decoded.
    pub key: (u64, u64),
    pub size: (u32, u32),
    /// Target timestamp of a cached seek (`HubHandle::seek_cached`), if any.
    pub seek_ms: Option<u32>,
}

impl VideoHub {
    fn lock(&self) -> std::sync::MutexGuard<'_, HubState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_fit_height(&self, pixels: u32) {
        self.fit_height.store(pixels, Ordering::Relaxed);
    }

    pub fn fit_height(&self) -> u32 {
        self.fit_height.load(Ordering::Relaxed)
    }

    pub fn set_playing(&self, playing: bool) {
        self.playing.store(playing, Ordering::Relaxed);
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    /// A stream for `uri`, removed when the handle drops.
    pub fn open(self: &Arc<Self>, uri: &str) -> HubHandle {
        let mut state = self.lock();
        state.next_id += 1;
        let id = state.next_id;
        state.streams.push(HubStream {
            id,
            uri: uri.to_string(),
            ..Default::default()
        });
        HubHandle {
            hub: Arc::clone(self),
            id,
        }
    }

    /// The stream of `uri` that started first: while a repeat of the same
    /// video loads ahead, the one playing is the older.
    fn stream<'a>(state: &'a HubState, uri: &str) -> Option<&'a HubStream> {
        state.streams.iter().find(|stream| stream.uri == uri)
    }

    pub fn info(&self, uri: &str) -> Option<HubInfo> {
        let state = self.lock();
        let stream = Self::stream(&state, uri)?;
        Some(HubInfo {
            key: (stream.id, stream.generation),
            size: stream.size,
            seek_ms: stream.seek_ms,
        })
    }

    /// The segment showing at `position_ms`, if the sound has got to it.
    pub fn segment_at(&self, uri: &str, position_ms: u32) -> Option<Arc<VideoSegment>> {
        let state = self.lock();
        let stream = Self::stream(&state, uri)?;
        stream
            .segments
            .iter()
            .rev()
            .find(|segment| segment.first_frame_ms <= position_ms)
            // Just before the first frame (the sound starts a little
            // earlier): the first segment.
            .or_else(|| {
                stream
                    .segments
                    .front()
                    .filter(|front| position_ms + 1_000 >= front.first_frame_ms)
            })
            .filter(|segment| position_ms < segment.end_ms.max(segment.first_frame_ms + 1))
            .cloned()
    }

    /// The segment after `index`, if it is here yet.
    pub fn segment_after(&self, uri: &str, index: usize) -> Option<Arc<VideoSegment>> {
        let state = self.lock();
        let stream = Self::stream(&state, uri)?;
        stream
            .segments
            .iter()
            .find(|segment| segment.index == index + 1)
            .cloned()
    }

    #[cfg(test)]
    fn stream_count(&self) -> usize {
        self.lock().streams.len()
    }
}

/// The engine's end of one stream in the hub.
pub struct HubHandle {
    hub: Arc<VideoHub>,
    id: u64,
}

impl HubHandle {
    fn with(&self, change: impl FnOnce(&mut HubStream)) {
        let mut state = self.hub.lock();
        if let Some(stream) = state.streams.iter_mut().find(|stream| stream.id == self.id) {
            change(stream);
        }
    }

    pub fn set_size(&self, size: (u32, u32)) {
        self.with(|stream| stream.size = size);
    }

    /// A seek: what was handed over no longer follows on.
    pub fn restart(&self) {
        self.with(|stream| {
            stream.generation += 1;
            stream.seek_ms = None;
            stream.segments.clear();
        });
    }

    /// A seek within segments the hub already holds: resets the picture
    /// decoder to `target_ms` without discarding cached segments.
    pub fn seek_cached(&self, target_ms: u32) {
        self.with(|stream| {
            stream.generation += 1;
            stream.seek_ms = Some(target_ms);
        });
    }

    /// Whether the hub still holds the picture segment at `index`.
    pub fn has_segment(&self, index: usize) -> bool {
        let state = self.hub.lock();
        state
            .streams
            .iter()
            .find(|stream| stream.id == self.id)
            .is_some_and(|stream| stream.segments.iter().any(|segment| segment.index == index))
    }

    pub fn push(&self, segment: VideoSegment) {
        self.with(|stream| {
            stream.segments.push_back(Arc::new(segment));
            while stream.segments.len() > HUB_SEGMENTS {
                stream.segments.pop_front();
            }
        });
    }
}

impl Drop for HubHandle {
    fn drop(&mut self) {
        self.hub
            .lock()
            .streams
            .retain(|stream| stream.id != self.id);
    }
}

/// Downloads segments in order from one index on, a few ahead of the
/// decoder. Dropping it stops the thread.
struct Fetcher {
    receiver: Receiver<(usize, Result<Vec<u8>, String>)>,
    stop: Arc<AtomicBool>,
}

impl Drop for Fetcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Fetcher {
    fn start(
        client: reqwest::blocking::Client,
        urls: Arc<Mutex<Vec<String>>>,
        first: usize,
        refresh: Option<Refresh>,
    ) -> Self {
        let (sender, receiver) = sync_channel(PREFETCH);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let _ = thread::Builder::new()
            .name("tidal-video-fetch".into())
            .spawn(move || {
                let mut index = first;
                let mut refreshes = 0u32;
                loop {
                    if stopped.load(Ordering::SeqCst) {
                        return;
                    }
                    let url = {
                        let current = urls.lock().unwrap_or_else(PoisonError::into_inner);
                        match current.get(index) {
                            Some(url) => url.clone(),
                            None => return,
                        }
                    };
                    let result = match fetch_url(&client, &url, &stopped) {
                        Ok(bytes) => Ok(bytes),
                        Err(FetchError::Expired(message)) if refreshes < MAX_REFRESHES => {
                            if let Some(refresh_fn) = &refresh {
                                refreshes += 1;
                                match refresh_fn() {
                                    Ok(fresh) if index < fresh.len() => {
                                        log::info!(
                                            "video segment URL expired; retrying segment {index} with refreshed HLS URLs"
                                        );
                                        let retry_url = fresh[index].clone();
                                        *urls.lock().unwrap_or_else(PoisonError::into_inner) =
                                            fresh;
                                        fetch_url(&client, &retry_url, &stopped)
                                            .map_err(FetchError::into_message)
                                    }
                                    Ok(_) => Err(message),
                                    Err(refresh_error) => {
                                        log::warn!(
                                            "unable to renew video HLS URLs: {refresh_error}"
                                        );
                                        if super::catalog::is_unreachable(&refresh_error) {
                                            Err(refresh_error)
                                        } else {
                                            Err(message)
                                        }
                                    }
                                }
                            } else {
                                Err(message)
                            }
                        }
                        Err(error) => Err(error.into_message()),
                    };
                    let failed = result.is_err();
                    if sender.send((index, result)).is_err() || failed {
                        return;
                    }
                    index += 1;
                }
            });
        Self { receiver, stop }
    }

    /// The next segment, waiting for it; `None` once all are fetched.
    fn next(&self, cancel: &AtomicBool) -> Result<Option<(usize, Vec<u8>)>> {
        loop {
            if cancel.load(Ordering::SeqCst) {
                bail!("cancelled");
            }
            match self.receiver.recv_timeout(Duration::from_millis(100)) {
                Ok((index, Ok(bytes))) => return Ok(Some((index, bytes))),
                Ok((_, Err(error))) => bail!("{error}"),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
            }
        }
    }
}

enum FetchError {
    /// HTTP 403 or 410: signed CDN URL expired and should be refreshed once.
    Expired(String),
    Failed(String),
}

impl FetchError {
    fn into_message(self) -> String {
        match self {
            Self::Expired(message) | Self::Failed(message) => message,
        }
    }
}

/// One URL's body, retried a few times. A failure that is no answer from
/// TIDAL (the network went, a name that does not resolve, a connection
/// refused, reset or cut off, or a server that fails or asks to wait: 5xx
/// and 429) begins [`super::catalog::UNREACHABLE`], so the video waits for
/// the network instead of being skipped. HTTP 403/410 returns
/// [`FetchError::Expired`] so the fetcher can renew signed HLS URLs once;
/// other 4xx refusals fail permanently.
fn fetch_url(
    client: &reqwest::blocking::Client,
    url: &str,
    stop: &AtomicBool,
) -> Result<Vec<u8>, FetchError> {
    let mut last = String::new();
    let mut outage = false;
    let mut expired = false;
    for attempt in 0..4u32 {
        if stop.load(Ordering::SeqCst) {
            return Err(FetchError::Failed("stopped".into()));
        }
        crate::http::guard().map_err(FetchError::Failed)?;
        if attempt > 0 {
            thread::sleep(Duration::from_millis(250 << attempt));
        }
        match client
            .get(url)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .and_then(|response| response.bytes())
        {
            Ok(bytes) => return Ok(bytes.to_vec()),
            Err(error) => {
                let status = error.status().map(|status| status.as_u16());
                outage = status.is_none_or(|status| status >= 500 || status == 429);
                expired = matches!(status, Some(403 | 410));
                last = error.without_url().to_string();
                // A refused segment will not be given on asking again.
                if !outage && status.is_some_and(|status| (400..500).contains(&status)) {
                    break;
                }
            }
        }
    }
    if expired {
        Err(FetchError::Expired(format!("video segment: {last}")))
    } else if outage {
        Err(FetchError::Failed(format!(
            "{}: video segment: {last}",
            super::catalog::UNREACHABLE
        )))
    } else {
        Err(FetchError::Failed(format!("video segment: {last}")))
    }
}

fn fetch_text(client: &reqwest::blocking::Client, url: &str) -> Result<String> {
    let bytes = fetch_url(client, url, &AtomicBool::new(false))
        .map_err(|error| anyhow!(error.into_message()))?;
    String::from_utf8(bytes).context("playlist is not text")
}

/// A resolved video stream: the variant chosen and its segments.
pub struct Resolved {
    pub playlist: MediaPlaylist,
    pub size: (u32, u32),
}

/// The variant to play from a master playlist (or a media playlist given
/// directly), and its segments. An encrypted or fragmented-MP4 stream is
/// refused.
pub fn resolve(
    client: &reqwest::blocking::Client,
    url: &str,
    quality: VideoQuality,
    fit_height: u32,
) -> Result<Resolved> {
    let text = fetch_text(client, url)?;
    resolve_text(&text, url, quality, fit_height, |url| {
        fetch_text(client, url)
    })
}

fn resolve_text(
    text: &str,
    url: &str,
    quality: VideoQuality,
    fit_height: u32,
    fetch: impl Fn(&str) -> Result<String>,
) -> Result<Resolved> {
    let (media, size) = if hls::is_master(text) {
        let variants = hls::parse_master(text, url);
        let variant = hls::choose(&variants, quality, fit_height)
            .ok_or_else(|| anyhow!("the video has no stream"))?;
        log::debug!(
            "video variant {}x{} at {} bit/s",
            variant.width,
            variant.height,
            variant.bandwidth
        );
        (
            hls::parse_media(&fetch(&variant.url)?, &variant.url),
            (variant.width, variant.height),
        )
    } else {
        (hls::parse_media(text, url), (0, 0))
    };
    if media.encrypted {
        bail!("{UNPLAYABLE} (it is protected)");
    }
    if media.init.is_some() {
        bail!("{UNPLAYABLE} (fragmented MP4 video is not supported)");
    }
    if media.segments.is_empty() {
        bail!("the video has no segments");
    }
    Ok(Resolved {
        playlist: media,
        size,
    })
}

/// A decoded packet: where it starts, the rate, stereo samples.
pub type Pcm = (u32, u32, Vec<f64>);

/// Where the video's timestamps start, in its own time.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    pts: u64,
    ms: u32,
}

impl Anchor {
    fn ms(&self, pts: u64) -> u32 {
        let delta = pts as i64 - self.pts as i64;
        (i64::from(self.ms) + delta * 1000 / ts::CLOCK as i64).max(0) as u32
    }
}

/// A video's sound, decoded segment by segment, its picture handed on.
pub struct HlsMedia {
    client: reqwest::blocking::Client,
    playlist: MediaPlaylist,
    urls: Arc<Mutex<Vec<String>>>,
    refresh: Option<Refresh>,
    size: (u32, u32),
    fetcher: Fetcher,
    decoder: Option<(Box<dyn Decoder>, [u8; 2])>,
    /// Reused across AAC frames so decoding does not allocate a new
    /// [`SampleBuffer`] per frame.
    sample_buf: Option<SampleBuffer<f32>>,
    rate: u32,
    channels: u16,
    pending: VecDeque<Pcm>,
    /// Recently returned packets, kept up to [`RETAIN_MS`] behind the latest
    /// returned packet so pause-rewinds do not re-download segments.
    history: VecDeque<Pcm>,
    /// Earliest timestamp covered by `history` + `pending`.
    window_start_ms: u32,
    anchor: Option<Anchor>,
    /// Sound before this is dropped, after a seek.
    skip_until_ms: u32,
    reached_ms: u32,
    hub: Option<HubHandle>,
}

impl HlsMedia {
    pub fn open(
        client: reqwest::blocking::Client,
        resolved: Resolved,
        hub: Option<HubHandle>,
        start_ms: u32,
    ) -> Self {
        Self::open_with_refresh(client, resolved, hub, start_ms, None)
    }

    pub fn open_with_refresh(
        client: reqwest::blocking::Client,
        resolved: Resolved,
        hub: Option<HubHandle>,
        start_ms: u32,
        refresh: Option<Refresh>,
    ) -> Self {
        if let Some(hub) = &hub {
            hub.set_size(resolved.size);
        }
        let first = resolved.playlist.segment_at(start_ms);
        let urls = Arc::new(Mutex::new(urls(&resolved.playlist)));
        let fetcher = Fetcher::start(client.clone(), Arc::clone(&urls), first, refresh.clone());
        Self {
            client,
            playlist: resolved.playlist,
            urls,
            refresh,
            size: resolved.size,
            fetcher,
            decoder: None,
            sample_buf: None,
            rate: 44_100,
            channels: 2,
            pending: VecDeque::new(),
            history: VecDeque::new(),
            window_start_ms: start_ms,
            anchor: None,
            skip_until_ms: start_ms,
            reached_ms: start_ms,
            hub,
        }
    }

    pub fn duration_ms(&self) -> Option<u32> {
        Some(self.playlist.duration_ms()).filter(|ms| *ms > 0)
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn position_ms(&self) -> u32 {
        self.reached_ms
    }

    /// Rewinds to `target_ms` for a pause without restarting the picture
    /// decoder or re-downloading segments when `target_ms` is still buffered.
    pub fn rewind(&mut self, target_ms: u32) {
        self.seek_inner(target_ms, true);
    }

    /// Fetches from the segment holding `target_ms` and drops the sound
    /// before it, or rewinds locally when `target_ms` is still buffered.
    pub fn seek(&mut self, target_ms: u32) {
        self.seek_inner(target_ms, false);
    }

    fn seek_inner(&mut self, target_ms: u32, preserve_picture: bool) {
        if self.seek_local(target_ms, preserve_picture) {
            return;
        }
        let first = self.playlist.segment_at(target_ms);
        self.fetcher = Fetcher::start(
            self.client.clone(),
            Arc::clone(&self.urls),
            first,
            self.refresh.clone(),
        );
        self.pending.clear();
        self.history.clear();
        self.window_start_ms = target_ms;
        self.anchor = None;
        if let Some((decoder, _)) = &mut self.decoder {
            decoder.reset();
        }
        self.skip_until_ms = target_ms;
        self.reached_ms = target_ms;
        if let Some(hub) = &self.hub {
            hub.restart();
        }
    }

    fn seek_local(&mut self, target_ms: u32, preserve_picture: bool) -> bool {
        let Some(first_pkt_ms) = self
            .history
            .front()
            .or(self.pending.front())
            .map(|(at, _, _)| *at)
        else {
            return false;
        };
        let Some(latest_end) = self.pending.back().or(self.history.back()).map(pcm_end_ms) else {
            return false;
        };
        if target_ms < self.window_start_ms || target_ms >= latest_end {
            return false;
        }
        if self.history.is_empty() && target_ms.saturating_add(1_000) < first_pkt_ms {
            return false;
        }
        let wanted_segment = self.playlist.segment_at(target_ms);
        if self
            .hub
            .as_ref()
            .is_some_and(|hub| !hub.has_segment(wanted_segment))
        {
            return false;
        }
        while self
            .history
            .back()
            .is_some_and(|packet| pcm_end_ms(packet) > target_ms)
        {
            if let Some(packet) = self.history.pop_back() {
                self.pending.push_front(packet);
            }
        }
        while self
            .pending
            .front()
            .is_some_and(|packet| pcm_end_ms(packet) <= target_ms)
        {
            if let Some(packet) = self.pending.pop_front() {
                self.history.push_back(packet);
            }
        }
        let drop_whole = if let Some((from, rate, samples)) = self.pending.front_mut()
            && *from < target_ms
        {
            let drop_frames = (u64::from(target_ms - *from) * u64::from(*rate) / 1_000) as usize;
            let split = (drop_frames * 2).min(samples.len());
            if split >= samples.len() {
                true
            } else {
                if split > 0 {
                    let suffix = samples.split_off(split);
                    let prefix = std::mem::replace(samples, suffix);
                    let prefix_start = *from;
                    let rate = *rate;
                    *from = target_ms;
                    self.history.push_back((prefix_start, rate, prefix));
                }
                false
            }
        } else {
            false
        };
        if drop_whole && let Some(packet) = self.pending.pop_front() {
            self.history.push_back(packet);
        }
        self.trim_history(target_ms);
        self.skip_until_ms = 0;
        if !preserve_picture && let Some(hub) = &self.hub {
            hub.seek_cached(target_ms);
        }
        true
    }

    fn trim_history(&mut self, head_ms: u32) {
        let cutoff = head_ms.saturating_sub(RETAIN_MS);
        let mut trimmed = false;
        while self
            .history
            .front()
            .is_some_and(|old| pcm_end_ms(old) < cutoff)
        {
            self.history.pop_front();
            trimmed = true;
        }
        if trimmed {
            self.window_start_ms = self
                .history
                .front()
                .or(self.pending.front())
                .map_or(head_ms, |(at, _, _)| *at);
        }
    }

    /// The next packet of sound; `None` at the end of the video.
    pub fn next(&mut self, cancel: &AtomicBool) -> Result<Option<Pcm>> {
        loop {
            if let Some(pcm) = self.pending.pop_front() {
                let head_ms = pcm_end_ms(&pcm);
                self.history.push_back(pcm.clone());
                self.trim_history(head_ms);
                return Ok(Some(pcm));
            }
            let Some((index, bytes)) = self.fetcher.next(cancel)? else {
                return Ok(None);
            };
            self.segment(index, bytes)?;
        }
    }

    fn segment(&mut self, index: usize, bytes: Vec<u8>) -> Result<()> {
        let demuxed = ts::demux(&bytes);
        let start_ms = self.playlist.segments.get(index).map_or(0, |s| s.start_ms);
        let end_ms = self
            .playlist
            .segments
            .get(index)
            .map_or(start_ms, |s| s.start_ms + s.duration_ms);
        let anchor = *self.anchor.get_or_insert_with(|| Anchor {
            pts: demuxed
                .first_audio_pts()
                .into_iter()
                .chain(demuxed.first_video_pts())
                .min()
                .unwrap_or(0),
            ms: start_ms,
        });
        let mut base_ms = self.reached_ms;
        let mut samples: u64 = 0;
        let mut timing_rate: u32 = 0;
        for pes in &demuxed.audio {
            if let Some(pts) = pes.pts {
                base_ms = anchor.ms(pts);
                samples = 0;
                timing_rate = 0;
            }
            for frame in ts::adts_frames(&pes.data) {
                let rate = frame.sample_rate().unwrap_or(44_100).max(1);
                if timing_rate != 0 && timing_rate != rate {
                    base_ms = adts_time_ms(base_ms, samples, timing_rate);
                    samples = 0;
                }
                timing_rate = rate;
                let packet_start = adts_time_ms(base_ms, samples, rate);
                samples += u64::from(AAC_FRAME);
                let at_ms = adts_time_ms(base_ms, samples, rate);
                self.reached_ms = self.reached_ms.max(at_ms);
                let config = frame.audio_specific_config();
                if self
                    .decoder
                    .as_ref()
                    .is_none_or(|(_, kept)| *kept != config)
                {
                    self.decoder = Some((decoder(&frame)?, config));
                    self.rate = rate;
                    self.channels = u16::from(frame.channels.max(1));
                }
                let Some((decoder, _)) = &mut self.decoder else {
                    continue;
                };
                let packet = Packet::new_from_slice(0, 0, u64::from(AAC_FRAME), frame.payload);
                let decoded = match decoder.decode(&packet) {
                    Ok(decoded) => decoded,
                    Err(error) => {
                        log::debug!("skipping an undecodable video sound frame: {error}");
                        continue;
                    }
                };
                if at_ms <= self.skip_until_ms {
                    continue;
                }
                let spec = *decoded.spec();
                let frames = decoded.frames();
                if frames == 0 {
                    continue;
                }
                let needed = frames.saturating_mul(spec.channels.count());
                let buffer = match &mut self.sample_buf {
                    Some(existing) if existing.capacity() >= needed => existing,
                    slot => slot.insert(SampleBuffer::<f32>::new(
                        decoded.capacity().max(frames) as u64,
                        spec,
                    )),
                };
                buffer.copy_interleaved_ref(decoded);
                let mut stereo = stereo(buffer.samples(), spec.channels.count().max(1));
                let mut from = packet_start;
                if self.skip_until_ms > packet_start {
                    let drop = (u64::from(self.skip_until_ms - packet_start) * u64::from(rate)
                        / 1000) as usize;
                    stereo.drain(..(drop * 2).min(stereo.len()));
                    from = self.skip_until_ms;
                }
                if !stereo.is_empty() {
                    self.pending.push_back((from, rate, stereo));
                }
            }
        }
        self.skip_until_ms = 0;
        if let Some(hub) = &self.hub {
            hub.push(VideoSegment {
                index,
                first_frame_ms: demuxed
                    .first_video_pts()
                    .map_or(start_ms, |pts| anchor.ms(pts)),
                end_ms,
                fps: demuxed.frame_rate().unwrap_or(25.0).clamp(1.0, 120.0),
                bytes: Arc::new(bytes),
            });
        }
        Ok(())
    }
}

/// Timestamp in milliseconds for `samples` elapsed after `base_ms` at `rate` Hz.
fn adts_time_ms(base_ms: u32, samples: u64, rate: u32) -> u32 {
    base_ms.saturating_add((samples * 1000 / u64::from(rate.max(1))) as u32)
}

/// End timestamp in milliseconds for one decoded stereo PCM packet.
fn pcm_end_ms((start_ms, rate, samples): &Pcm) -> u32 {
    adts_time_ms(*start_ms, (samples.len() / 2) as u64, *rate)
}

fn urls(playlist: &MediaPlaylist) -> Vec<String> {
    playlist
        .segments
        .iter()
        .map(|segment| segment.url.clone())
        .collect()
}

fn stereo(samples: &[f32], channels: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(samples.len() / channels * 2);
    for frame in samples.chunks_exact(channels) {
        let left = f64::from(frame[0]);
        out.push(left);
        out.push(if channels > 1 {
            f64::from(frame[1])
        } else {
            left
        });
    }
    out
}

fn decoder(frame: &ts::AdtsFrame<'_>) -> Result<Box<dyn Decoder>> {
    let mut params = CodecParameters::new();
    params
        .for_codec(CODEC_TYPE_AAC)
        .with_sample_rate(frame.sample_rate().ok_or_else(|| anyhow!("bad AAC rate"))?)
        .with_extra_data(frame.audio_specific_config().to_vec().into_boxed_slice());
    symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .context("unsupported video sound")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_master_playlist_resolves_to_the_chosen_variants_segments() {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\nhi.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=640x360\nlo.m3u8\n";
        let media = "#EXTM3U\n#EXTINF:4,\n0.ts\n#EXTINF:4,\n1.ts\n#EXT-X-ENDLIST\n";
        let asked = Mutex::new(Vec::new());
        let resolved = resolve_text(master, "https://v/m.m3u8", VideoQuality::P360, 0, |url| {
            asked.lock().unwrap().push(url.to_string());
            Ok(media.to_string())
        })
        .unwrap();
        assert_eq!(*asked.lock().unwrap(), ["https://v/lo.m3u8"]);
        assert_eq!(resolved.size, (640, 360));
        assert_eq!(resolved.playlist.segments[1].url, "https://v/1.ts");
        assert_eq!(resolved.playlist.duration_ms(), 8_000);
    }

    #[test]
    fn a_protected_video_is_refused() {
        let media = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\n0.ts\n";
        let error = resolve_text(
            media,
            "https://v/m.m3u8",
            VideoQuality::Auto,
            0,
            |_| unreachable!(),
        )
        .err()
        .unwrap();
        assert!(error.to_string().starts_with(UNPLAYABLE));
    }

    fn two_segments() -> Resolved {
        let segment = |index: u32| hls::Segment {
            url: format!("http://127.0.0.1:9/{index}.ts"),
            start_ms: index * 4_000,
            duration_ms: 4_000,
        };
        Resolved {
            playlist: MediaPlaylist {
                segments: vec![segment(0), segment(1)],
                ..Default::default()
            },
            size: (16, 16),
        }
    }

    fn pending_span(media: &HlsMedia) -> (u32, u32, usize) {
        let first = media.pending.front().map_or(0, |(at, _, _)| *at);
        let last = media.pending.back().map_or(0, |(at, _, _)| *at);
        let samples = media.pending.iter().map(|(_, _, pcm)| pcm.len()).sum();
        (first, last, samples)
    }

    #[test]
    fn sound_and_picture_share_the_videos_clock() {
        let hub = Arc::new(VideoHub::default());
        let client = reqwest::blocking::Client::new();
        let mut media = HlsMedia::open(client, two_segments(), Some(hub.open("tidal:video:7")), 0);
        // TS timestamps start at 10 s; the video's clock starts at 0.
        media
            .segment(0, ts::fixture::playable_segment(900_000, 100))
            .unwrap();
        let (first, last, samples) = pending_span(&media);
        assert_eq!(first, 0);
        assert!((3_950..4_000).contains(&last), "{last}");
        // Four seconds of stereo at 44.1 kHz, give or take a frame.
        assert!(
            samples.abs_diff(4 * 44_100 * 2) <= 2 * 1024 * 2,
            "{samples}"
        );
        assert!(media.pending.iter().all(|(_, rate, _)| *rate == 44_100));
        let picture = hub.segment_at("tidal:video:7", 100).unwrap();
        assert_eq!(
            (picture.index, picture.first_frame_ms, picture.end_ms),
            (0, 0, 4_000)
        );
        assert_eq!(picture.fps, 25.0);
        media.pending.clear();
        media
            .segment(1, ts::fixture::playable_segment(900_000 + 360_000, 100))
            .unwrap();
        assert_eq!(pending_span(&media).0, 4_000);
        assert_eq!(
            hub.segment_at("tidal:video:7", 4_000)
                .unwrap()
                .first_frame_ms,
            4_000
        );
        assert_eq!(hub.info("tidal:video:7").unwrap().size, (16, 16));
    }

    #[test]
    fn a_seek_drops_the_sound_before_the_target() {
        let hub = Arc::new(VideoHub::default());
        let client = reqwest::blocking::Client::new();
        let mut media = HlsMedia::open(client, two_segments(), Some(hub.open("tidal:video:8")), 0);
        media
            .segment(0, ts::fixture::playable_segment(0, 100))
            .unwrap();
        let before = hub.info("tidal:video:8").unwrap().key;
        media.seek(6_000);
        assert!(media.pending.is_empty());
        assert_ne!(hub.info("tidal:video:8").unwrap().key, before);
        // Fetching starts again from the segment holding 6 s.
        media
            .segment(1, ts::fixture::playable_segment(360_000, 100))
            .unwrap();
        let (first, _, samples) = pending_span(&media);
        assert_eq!(first, 6_000);
        assert!(
            samples.abs_diff(2 * 44_100 * 2) <= 2 * 1024 * 2,
            "{samples}"
        );
    }

    #[test]
    fn timestamps_count_from_the_anchor() {
        let anchor = Anchor {
            pts: 900_000,
            ms: 10_000,
        };
        assert_eq!(anchor.ms(900_000), 10_000);
        assert_eq!(anchor.ms(900_000 + 45_000), 10_500);
        assert_eq!(anchor.ms(0), 0);
    }

    #[test]
    fn the_hub_hands_the_picture_the_segment_playing() {
        let hub = Arc::new(VideoHub::default());
        let handle = hub.open("tidal:video:1");
        handle.set_size((1920, 1080));
        let segment = |index: usize, first: u32| VideoSegment {
            index,
            first_frame_ms: first,
            end_ms: first + 4_000,
            fps: 25.0,
            bytes: Arc::new(vec![index as u8]),
        };
        assert!(hub.segment_at("tidal:video:1", 0).is_none());
        handle.push(segment(0, 0));
        handle.push(segment(1, 4_000));
        assert_eq!(hub.segment_at("tidal:video:1", 3_999).unwrap().index, 0);
        assert_eq!(hub.segment_at("tidal:video:1", 4_000).unwrap().index, 1);
        assert!(hub.segment_at("tidal:video:1", 9_000).is_none());
        assert_eq!(hub.segment_after("tidal:video:1", 0).unwrap().index, 1);
        assert!(hub.segment_at("tidal:video:2", 0).is_none());
        let before = hub.info("tidal:video:1").unwrap();
        assert_eq!(before.size, (1920, 1080));
        handle.restart();
        assert_ne!(hub.info("tidal:video:1").unwrap().key, before.key);
        assert!(hub.segment_at("tidal:video:1", 0).is_none());
        // Only a few segments are kept.
        for index in 0..10 {
            handle.push(segment(index, index as u32 * 4_000));
        }
        assert!(hub.segment_at("tidal:video:1", 0).is_none());
        assert_eq!(hub.segment_at("tidal:video:1", 39_000).unwrap().index, 9);
        // A repeat loading ahead does not take over the one playing.
        let again = hub.open("tidal:video:1");
        assert_eq!(hub.info("tidal:video:1").unwrap().key.0, before.key.0);
        drop(handle);
        assert_ne!(hub.info("tidal:video:1").unwrap().key.0, before.key.0);
        drop(again);
        assert_eq!(hub.stream_count(), 0);
    }

    #[test]
    fn expired_403_and_410_video_segments_refresh_hls_urls_and_retry() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let segment_bytes = Arc::new(ts::fixture::playable_segment(0, 100));
        for (code, reason) in [(403, "Forbidden"), (410, "Gone")] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let bytes = Arc::clone(&segment_bytes);
            let server = thread::spawn(move || {
                for _ in 0..2 {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /expired.ts") {
                        let resp = format!(
                            "HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bytes.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&bytes);
                    }
                }
            });

            let resolved = Resolved {
                playlist: MediaPlaylist {
                    segments: vec![hls::Segment {
                        url: format!("http://{addr}/expired.ts"),
                        start_ms: 0,
                        duration_ms: 4_000,
                    }],
                    ..Default::default()
                },
                size: (16, 16),
            };
            let refreshed = Arc::new(AtomicU32::new(0));
            let refresh_count = Arc::clone(&refreshed);
            let fresh_url = format!("http://{addr}/fresh.ts");
            let refresh: Refresh = Arc::new(move || {
                refresh_count.fetch_add(1, Ordering::SeqCst);
                Ok(vec![fresh_url.clone()])
            });
            let client = reqwest::blocking::Client::builder()
                .no_proxy()
                .build()
                .unwrap();
            let mut media = HlsMedia::open_with_refresh(client, resolved, None, 0, Some(refresh));
            let cancel = AtomicBool::new(false);
            let pcm = media
                .next(&cancel)
                .expect("refreshed video segment should succeed");
            assert!(pcm.is_some());
            assert_eq!(refreshed.load(Ordering::SeqCst), 1);
            server.join().unwrap();
        }
    }

    #[test]
    fn adts_frame_timestamps_use_cumulative_samples_without_truncation_drift() {
        // 100 frames of 1024 samples at 44.1 kHz = 2321.995 ms (truncated per-frame
        // integer addition of 23 ms would drift down to 2300 ms).
        let samples_100 = 100 * u64::from(AAC_FRAME);
        assert_eq!(adts_time_ms(0, samples_100, 44_100), 2_321);
        // 100 frames at 48 kHz = 2133.333 ms (per-frame 21 ms would drift to 2100 ms).
        assert_eq!(adts_time_ms(1_000, samples_100, 48_000), 3_133);

        // VideoHub defaults to playing and tracks state updates cleanly.
        let hub = VideoHub::default();
        assert!(hub.is_playing());
        hub.set_playing(false);
        assert!(!hub.is_playing());
        hub.set_playing(true);
        assert!(hub.is_playing());
    }

    #[test]
    fn pause_rewind_reuses_buffered_audio_without_redownloading_or_restarting_hub() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let seg0 = Arc::new(ts::fixture::playable_segment(0, 100));
        let seg1 = Arc::new(ts::fixture::playable_segment(360_000, 100));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let hits_0 = Arc::new(AtomicU32::new(0));
        let hits_1 = Arc::new(AtomicU32::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let srv_0 = Arc::clone(&seg0);
        let srv_1 = Arc::clone(&seg1);
        let srv_hits_0 = Arc::clone(&hits_0);
        let srv_hits_1 = Arc::clone(&hits_1);
        let srv_done = Arc::clone(&done);
        let server = thread::spawn(move || {
            while !srv_done.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 1024];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let body = if req.starts_with("GET /0.ts") {
                            srv_hits_0.fetch_add(1, Ordering::SeqCst);
                            &srv_0[..]
                        } else {
                            srv_hits_1.fetch_add(1, Ordering::SeqCst);
                            &srv_1[..]
                        };
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(body);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });

        let resolved = Resolved {
            playlist: MediaPlaylist {
                segments: vec![
                    hls::Segment {
                        url: format!("http://{addr}/0.ts"),
                        start_ms: 0,
                        duration_ms: 4_000,
                    },
                    hls::Segment {
                        url: format!("http://{addr}/1.ts"),
                        start_ms: 4_000,
                        duration_ms: 4_000,
                    },
                ],
                ..Default::default()
            },
            size: (16, 16),
        };
        let hub = Arc::new(VideoHub::default());
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap();
        let mut media = HlsMedia::open(client, resolved, Some(hub.open("tidal:video:9")), 0);
        let cancel = AtomicBool::new(false);

        // Advance past 2.5 s inside segment 0.
        let mut pos = 0;
        while pos < 2_500 {
            let (at, rate, samples) = media.next(&cancel).unwrap().expect("segment 0 audio");
            assert_eq!(rate, 44_100);
            assert!(!samples.is_empty());
            pos = at;
        }
        assert!(media.sample_buf.is_some());
        let key_before = hub.info("tidal:video:9").unwrap().key;
        assert_eq!(hits_0.load(Ordering::SeqCst), 1);

        // Pause rewind back to 1.3 s stays local: no hub restart, no re-download.
        media.rewind(1_300);
        assert_eq!(
            hub.info("tidal:video:9").unwrap().key,
            key_before,
            "pause rewind must not restart the video hub"
        );
        assert!(hub.segment_at("tidal:video:9", 1_300).is_some());
        let (rewound_at, rate, samples) = media.next(&cancel).unwrap().expect("rewound audio");
        assert!(
            rewound_at.abs_diff(1_300) <= 1,
            "expected rewind near 1300 ms, got {rewound_at}"
        );
        assert_eq!(rate, 44_100);
        assert!(!samples.is_empty());

        // An in-window user seek notifies the hub with its target timestamp
        // without dropping segments or re-downloading.
        media.seek(1_500);
        let info_after_seek = hub.info("tidal:video:9").unwrap();
        assert_ne!(info_after_seek.key, key_before);
        assert_eq!(info_after_seek.seek_ms, Some(1_500));
        assert!(hub.segment_at("tidal:video:9", 1_500).is_some());
        let (seeked_at, _, _) = media.next(&cancel).unwrap().expect("local seek audio");
        assert!(
            seeked_at.abs_diff(1_500) <= 1,
            "expected local seek near 1500 ms, got {seeked_at}"
        );

        // Continue smoothly into segment 1; segment 0 is never fetched twice.
        let mut reached = seeked_at;
        while reached < 4_500 {
            let (at, _, _) = media.next(&cancel).unwrap().expect("segment 1 audio");
            reached = at;
        }
        assert_eq!(hits_0.load(Ordering::SeqCst), 1);
        assert_eq!(hits_1.load(Ordering::SeqCst), 1);

        drop(media);
        done.store(true, Ordering::SeqCst);
        server.join().unwrap();
    }
}
