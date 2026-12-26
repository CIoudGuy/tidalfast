//! The picture of the music video playing.
//!
//! The engine plays a video's sound and leaves each segment in the
//! [`VideoHub`]. One decoder thread here takes the segment the sound is in,
//! decodes it on the platform's H.264 decoder (the animated covers' one:
//! Media Foundation on the GPU on Windows, OpenH264 or FFmpeg/GStreamer
//! elsewhere) and keeps a few frames ahead with their times. Painting shows
//! the latest frame whose time the sound has reached, uploading it into one
//! reused texture only when it changes: late frames are dropped, and a frame
//! stays up until the next one is due. The thread waits while it is ahead,
//! and stops decoding while nothing paints the video (the view closed, the
//! window hidden).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use egui::{Color32, Rect, TextureHandle, TextureOptions};

use crate::tidal_engine::video::{VideoHub, VideoSegment};
use crate::video_cover::Frame;

/// Frames decoded ahead of the one showing.
const AHEAD: usize = 3;
/// Decoding stops once nothing has painted the video for this long.
const HIDDEN_AFTER: Duration = Duration::from_millis(400);
/// A decoder this far behind the sound starts again where the sound is.
const BEHIND_MS: u32 = 1_500;
/// Backward clock jump past already-decoded frames that triggers a decoder reopen.
const BACKWARD_REOPEN_MS: u32 = 250;

/// Sentinel `painted` timestamp before the video has ever been drawn.
const NEVER_PAINTED: u64 = u64::MAX;

struct Shared {
    /// The sound's position, which the picture follows.
    clock: AtomicU32,
    /// Milliseconds since `epoch` when the video was last painted, or
    /// `NEVER_PAINTED` before the first visible paint.
    painted: AtomicU64,
    /// The width painted in pixels, which frames are scaled to.
    target: AtomicU32,
    /// Whether playback is currently advancing.
    playing: AtomicBool,
    /// Whether the decoder thread is parked waiting for the video to become visible.
    hidden_wait: AtomicBool,
    stop: AtomicBool,
    frames: Mutex<VecDeque<(u32, Frame)>>,
    room: Condvar,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            clock: AtomicU32::new(0),
            painted: AtomicU64::new(NEVER_PAINTED),
            target: AtomicU32::new(0),
            playing: AtomicBool::new(true),
            hidden_wait: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            frames: Mutex::default(),
            room: Condvar::new(),
        }
    }
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64
}

impl Shared {
    fn frames(&self) -> std::sync::MutexGuard<'_, VecDeque<(u32, Frame)>> {
        self.frames.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hidden(&self) -> bool {
        let painted = self.painted.load(Ordering::SeqCst);
        painted == NEVER_PAINTED
            || now_ms().saturating_sub(painted) > HIDDEN_AFTER.as_millis() as u64
    }
}

struct Player {
    uri: String,
    ctx_id: u64,
    shared: Arc<Shared>,
    texture: Option<TextureHandle>,
    /// The time of the frame in the texture.
    shown_ms: Option<u32>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // Synchronize with `frames` so `wait_while_hidden` cannot observe
        // `stop == false` right before parking on `room`.
        let _frames = self.shared.frames();
        self.shared.room.notify_all();
    }
}

fn player() -> &'static Mutex<Option<Player>> {
    static PLAYER: OnceLock<Mutex<Option<Player>>> = OnceLock::new();
    PLAYER.get_or_init(Default::default)
}

/// The rectangle a `size` picture fills inside `rect`, keeping its shape.
pub fn fit(size: egui::Vec2, rect: Rect) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return rect;
    }
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    Rect::from_center_size(rect.center(), size * scale)
}

/// Of the frames waiting (oldest first, with their times), how many are
/// due at `clock_ms`: the last of those shows, the ones before it are late.
pub fn due(times: impl IntoIterator<Item = u32>, clock_ms: u32) -> usize {
    times
        .into_iter()
        .take_while(|time| *time <= clock_ms)
        .count()
}

/// Updates whether the active music video is currently playing so idle
/// repainting stops while paused without changing [`paint`]'s signature.
pub fn set_playing(playing: bool) {
    crate::tidal_engine::video::app_hub().set_playing(playing);
    if let Ok(slot) = player().lock()
        && let Some(active) = slot.as_ref()
    {
        active.shared.playing.store(playing, Ordering::Relaxed);
        active.shared.room.notify_all();
    }
}

/// Paints the picture of the video `uri` at the sound's `clock_ms` into
/// `rect`, fitted and centred. False while there is no frame yet (the
/// caller shows the thumbnail). `ppp` is the screen's pixels per point.
pub fn paint(
    ui: &egui::Ui,
    art: Option<&crate::images::ArtLoader>,
    uri: &str,
    rect: Rect,
    clock_ms: u32,
) -> bool {
    paint_from(
        ui,
        &crate::tidal_engine::video::app_hub(),
        art,
        uri,
        rect,
        clock_ms,
    )
}

fn paint_from(
    ui: &egui::Ui,
    hub: &Arc<VideoHub>,
    art: Option<&crate::images::ArtLoader>,
    uri: &str,
    rect: Rect,
    clock_ms: u32,
) -> bool {
    let Ok(mut slot) = player().lock() else {
        return false;
    };
    let ctx_id = crate::video_cover::context_id(ui.ctx());
    let unseen = crate::theme::unseen(ui.ctx());
    if slot
        .as_ref()
        .is_none_or(|player| player.uri != uri || player.ctx_id != ctx_id)
    {
        let shared = Arc::new(Shared::default());
        if !unseen {
            shared.painted.store(now_ms(), Ordering::SeqCst);
        }
        start(
            ui.ctx().clone(),
            Arc::clone(hub),
            art.cloned(),
            uri.to_string(),
            Arc::clone(&shared),
        );
        *slot = Some(Player {
            uri: uri.to_string(),
            ctx_id,
            shared,
            texture: None,
            shown_ms: None,
        });
    }
    let Some(player) = slot.as_mut() else {
        return false;
    };
    let shared = &player.shared;
    let playing = hub.is_playing();
    shared.playing.store(playing, Ordering::Relaxed);
    shared.clock.store(clock_ms, Ordering::Relaxed);
    if !unseen {
        shared.painted.store(now_ms(), Ordering::SeqCst);
    }
    let pixels = (rect.width() * ui.ctx().pixels_per_point()).round() as u32;
    shared.target.store(pixels.max(16), Ordering::Relaxed);
    // A seek away from what is showing (or backward past the displayed frame):
    // let the new frame stand in immediately, even while paused.
    if player.shown_ms.is_some_and(|shown| {
        shown.abs_diff(clock_ms) > BEHIND_MS || shown > clock_ms.saturating_add(BACKWARD_REOPEN_MS)
    }) {
        player.shown_ms = None;
    }
    let next_due = {
        let mut frames = shared.frames();
        let count = due(frames.iter().map(|(time, _)| *time), clock_ms);
        let take = if count == 0 && (player.texture.is_none() || player.shown_ms.is_none()) {
            // Nothing due yet: the first frame stands in until it is.
            usize::from(!frames.is_empty())
        } else {
            count
        };
        let mut latest = None;
        for _ in 0..take {
            latest = frames.pop_front();
        }
        if take > 0 || (!unseen && shared.hidden_wait.load(Ordering::SeqCst)) {
            shared.room.notify_all();
        }
        if let Some((time, frame)) = latest {
            match &mut player.texture {
                Some(texture) if texture.size() == frame.size => {
                    texture.set_partial([0, 0], frame, TextureOptions::LINEAR);
                }
                Some(texture) => texture.set(frame, TextureOptions::LINEAR),
                None => {
                    player.texture = Some(ui.ctx().load_texture(
                        "music-video",
                        frame,
                        TextureOptions::LINEAR,
                    ))
                }
            }
            player.shown_ms = Some(time);
        }
        frames.front().map(|(time, _)| *time)
    };
    if !unseen {
        if playing {
            if let Some(time) = next_due {
                // At the frame's own time: a pass before it shows nothing new.
                let wait = u64::from(time.saturating_sub(clock_ms)).clamp(1, 100);
                crate::theme::repaint_after(ui.ctx(), Duration::from_millis(wait));
            } else {
                crate::theme::repaint_after(ui.ctx(), Duration::from_millis(30));
            }
        } else if player.texture.is_none() || player.shown_ms.is_none() {
            // Waiting for the first frame or a post-seek frame while paused.
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }
    let Some(texture) = &player.texture else {
        return false;
    };
    let shown = fit(texture.size_vec2(), rect);
    egui::Image::from_texture(egui::load::SizedTexture::from_handle(texture))
        .tint(Color32::WHITE)
        .paint_at(ui, shown);
    true
}

/// Stops the decoder (playback moved on to a song).
pub fn stop() {
    if let Ok(mut slot) = player().lock() {
        *slot = None;
    }
}

/// Stops the decoder if its texture and repaint context belong to `ctx_id`.
pub(crate) fn stop_for_context(ctx_id: u64) {
    if let Ok(mut slot) = player().lock()
        && slot.as_ref().is_some_and(|active| active.ctx_id == ctx_id)
    {
        *slot = None;
    }
}

/// Stops the decoder if it is currently playing `uri`.
pub(crate) fn stop_uri(uri: &str) {
    if let Ok(mut slot) = player().lock()
        && slot.as_ref().is_some_and(|active| active.uri == uri)
    {
        *slot = None;
    }
}

/// The picture's size of the video playing, for the layout before a frame.
pub fn size(uri: &str) -> Option<(u32, u32)> {
    crate::tidal_engine::video::app_hub()
        .info(uri)
        .map(|info| info.size)
        .filter(|(w, h)| *w > 0 && *h > 0)
}

fn start(
    ctx: egui::Context,
    hub: Arc<VideoHub>,
    art: Option<crate::images::ArtLoader>,
    uri: String,
    shared: Arc<Shared>,
) {
    let _ = std::thread::Builder::new()
        .name("music-video".into())
        .spawn(move || {
            // One GPU device for the whole video (and any animated cover
            // playing meanwhile), not one per segment.
            let _gpu = crate::video_cover::keep_gpu();
            run(&ctx, &hub, art.as_ref(), &uri, &shared)
        });
}

/// A segment open on the decoder, its file removed when done.
struct Open {
    segment: Arc<VideoSegment>,
    decoder: Option<crate::video_cover::Decoder>,
    path: PathBuf,
    next: u64,
    /// Presentation timestamp of the most recently decoded frame.
    decoded_ms: Option<u32>,
    /// Latest skipped late frame while catching up to `clock`.
    late: Option<(u32, Frame)>,
}

impl Drop for Open {
    fn drop(&mut self) {
        // The decoder holds the file open on Windows; it goes first.
        self.decoder = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

fn open(
    segment: Arc<VideoSegment>,
    size: (u32, u32),
    target: u32,
    art: Option<&crate::images::ArtLoader>,
) -> Result<Open, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "tidalfast-video-{}-{}.ts",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, &segment.bytes[..]).map_err(|error| format!("write: {error}"))?;
    let target = if size.0 > 0 {
        target.min(size.0)
    } else {
        target
    };
    match crate::video_cover::Decoder::open_segment(&path, target, size, segment.fps, art) {
        Ok(decoder) => Ok(Open {
            segment,
            decoder: Some(decoder),
            path,
            next: 0,
            decoded_ms: None,
            late: None,
        }),
        Err(error) => {
            let _ = std::fs::remove_file(&path);
            Err(error)
        }
    }
}

fn is_stale(clock: u32, first_frame_ms: u32, end_ms: u32) -> bool {
    clock > end_ms.saturating_add(BEHIND_MS) || clock.saturating_add(BEHIND_MS) < first_frame_ms
}

/// Whether `clock` moved backward past already-decoded frames by more than
/// normal lookahead (at least [`BACKWARD_REOPEN_MS`]), requiring a segment reopen.
fn is_backward_jump(clock: u32, decoded_ms: Option<u32>, fps: f64) -> bool {
    let lookahead_ms = ((AHEAD as f64 + 1.0) * 1000.0 / fps.max(1.0)).ceil() as u32;
    let margin = BACKWARD_REOPEN_MS.max(lookahead_ms);
    decoded_ms.is_some_and(|decoded| decoded > clock.saturating_add(margin))
}

/// Clock to decode against after a cached seek: while the UI still holds the
/// pre-seek timestamp `stale`, follow `target`; once `shared_clock` changes,
/// drop the override and track `shared_clock` directly.
fn effective_clock(shared_clock: u32, seek_override: &mut Option<(u32, u32)>) -> u32 {
    if let Some((target, stale)) = *seek_override {
        if shared_clock != stale {
            *seek_override = None;
            shared_clock
        } else {
            target
        }
    } else {
        shared_clock
    }
}

fn resolve_clock(shared_clock: u32, seek_override: Option<(u32, u32)>) -> u32 {
    match seek_override {
        Some((target, stale)) if shared_clock == stale => target,
        _ => shared_clock,
    }
}

#[allow(clippy::too_many_arguments)]
fn push_frame(
    ctx: &egui::Context,
    hub: &VideoHub,
    uri: &str,
    key: Option<(u64, u64)>,
    seek_override: Option<(u32, u32)>,
    segment: &VideoSegment,
    shared: &Shared,
    at: u32,
    frame: Frame,
) -> bool {
    let valid = || {
        let clock = resolve_clock(shared.clock.load(Ordering::Relaxed), seek_override);
        !shared.stop.load(Ordering::SeqCst)
            && !shared.hidden()
            && hub.info(uri).map(|info| info.key) == key
            && !is_stale(clock, segment.first_frame_ms, segment.end_ms)
    };
    let mut frames = shared.frames();
    while frames.len() >= AHEAD && valid() {
        frames = shared
            .room
            .wait_timeout(frames, Duration::from_millis(50))
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    // Re-check after waiting so a seek, track switch, stop, or hide never
    // pushes a stale pre-seek frame into the fresh queue.
    if !valid() {
        return false;
    }
    let was_empty = frames.is_empty();
    let clock = resolve_clock(shared.clock.load(Ordering::Relaxed), seek_override);
    frames.push_back((at, frame));
    drop(frames);
    // Only request an immediate UI pass when the queue just became non-empty
    // or the pushed frame is already due; future buffered frames are picked up
    // by the timer `paint_from` already scheduled.
    if was_empty || at <= clock {
        ctx.request_repaint();
    }
    true
}

fn wait_while_hidden(shared: &Shared) {
    let mut frames = shared.frames();
    shared.hidden_wait.store(true, Ordering::SeqCst);
    while !shared.stop.load(Ordering::SeqCst) && shared.hidden() {
        frames = shared
            .room
            .wait(frames)
            .unwrap_or_else(PoisonError::into_inner);
    }
    shared.hidden_wait.store(false, Ordering::SeqCst);
}

fn run(
    ctx: &egui::Context,
    hub: &VideoHub,
    art: Option<&crate::images::ArtLoader>,
    uri: &str,
    shared: &Shared,
) {
    let idle = || std::thread::sleep(Duration::from_millis(20));
    let mut key = None;
    let mut seek_override: Option<(u32, u32)> = None;
    let mut current: Option<Open> = None;
    let mut logged = false;
    while !shared.stop.load(Ordering::SeqCst) {
        if shared.hidden() {
            // Nothing shows the video: park without polling until painted again
            // or stopped.
            current = None;
            wait_while_hidden(shared);
            continue;
        }
        let Some(info) = hub.info(uri) else {
            idle();
            continue;
        };
        if key != Some(info.key) {
            key = Some(info.key);
            let observed = shared.clock.load(Ordering::Relaxed);
            seek_override = info.seek_ms.map(|target| (target, observed));
            current = None;
            shared.frames().clear();
        }
        let clock = effective_clock(shared.clock.load(Ordering::Relaxed), &mut seek_override);
        let stale = current.as_ref().is_some_and(|open| {
            is_stale(clock, open.segment.first_frame_ms, open.segment.end_ms)
                || is_backward_jump(clock, open.decoded_ms, open.segment.fps)
        });
        if stale {
            current = None;
            shared.frames().clear();
        }
        let Some(open_now) = current.as_mut() else {
            let Some(segment) = hub.segment_at(uri, clock) else {
                idle();
                continue;
            };
            match open(
                segment,
                info.size,
                shared.target.load(Ordering::Relaxed),
                art,
            ) {
                Ok(opened) => {
                    if !logged {
                        logged = true;
                        if let Some(decoder) = &opened.decoder {
                            log::info!("music video {uri}: {}", decoder.describe());
                        }
                    }
                    current = Some(opened);
                }
                Err(error) => {
                    log::warn!("music video {uri}: {error}");
                    // The sound plays on; try the next segment's picture.
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
            continue;
        };
        let Some(decoder) = open_now.decoder.as_mut() else {
            current = None;
            continue;
        };
        match decoder.next() {
            Ok(Some(frame)) => {
                let segment = &open_now.segment;
                let at =
                    segment.first_frame_ms + (open_now.next as f64 * 1000.0 / segment.fps) as u32;
                open_now.next += 1;
                open_now.decoded_ms = Some(at);
                let frame_ms = (1000.0 / segment.fps) as u32;
                let clock =
                    effective_clock(shared.clock.load(Ordering::Relaxed), &mut seek_override);
                if at + frame_ms < clock {
                    // Late pre-seek or catch-up frame: skip even when the queue
                    // is empty, retaining only the latest frame in case this
                    // segment ends before catching up.
                    open_now.late = Some((at, frame));
                    continue;
                }
                open_now.late = None;
                push_frame(
                    ctx,
                    hub,
                    uri,
                    key,
                    seek_override,
                    segment,
                    shared,
                    at,
                    frame,
                );
            }
            Ok(None) => {
                let index = open_now.segment.index;
                match hub.segment_after(uri, index) {
                    Some(next) => {
                        current = None;
                        match open(next, info.size, shared.target.load(Ordering::Relaxed), art) {
                            Ok(opened) => current = Some(opened),
                            Err(error) => log::warn!("music video {uri}: {error}"),
                        }
                    }
                    None => {
                        if let Some((at, frame)) = open_now.late.take() {
                            let segment = &open_now.segment;
                            push_frame(
                                ctx,
                                hub,
                                uri,
                                key,
                                seek_override,
                                segment,
                                shared,
                                at,
                                frame,
                            );
                        }
                        idle();
                    }
                }
            }
            Err(error) => {
                log::warn!("music video {uri}: {error}");
                current = None;
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_frame_due_shows_and_late_ones_are_dropped() {
        // Frames 40 ms apart from 1000 ms.
        let times = [1000, 1040, 1080, 1120];
        assert_eq!(due(times, 990), 0);
        assert_eq!(due(times, 1000), 1);
        // The sound is at 1090: 1000 and 1040 are late, 1080 shows.
        assert_eq!(due(times, 1090), 3);
        assert_eq!(due(times, 5000), 4);
        assert_eq!(due([], 5000), 0);
    }

    #[test]
    fn the_picture_keeps_its_shape_inside_the_space() {
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 1000.0));
        let shown = fit(egui::vec2(1920.0, 1080.0), rect);
        assert_eq!(shown.width(), 1000.0);
        assert!((shown.height() - 562.5).abs() < 0.01);
        assert_eq!(shown.center(), rect.center());
        let tall = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 500.0));
        let shown = fit(egui::vec2(1920.0, 1080.0), tall);
        assert_eq!(shown.height(), 500.0);
    }
    /// A segment of real H.264 (made here: I_PCM pictures, no media from
    /// anywhere) decodes on this platform's decoder, picture by picture.
    /// Windows must decode it (Media Foundation reads MPEG-TS); elsewhere
    /// the test says so and stops when neither OpenH264 nor FFmpeg nor
    /// GStreamer is installed.
    #[test]
    fn a_generated_segment_decodes_on_the_platforms_decoder() {
        let bytes = crate::tidal_engine::ts::fixture::h264_segment(900_000, 25, 64, 64);
        let path =
            std::env::temp_dir().join(format!("tidalfast-video-test-{}.ts", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let opened = crate::video_cover::Decoder::open_segment(&path, 64, (64, 64), 25.0, None);
        let mut decoder = match opened {
            Ok(decoder) => decoder,
            Err(error) if !cfg!(windows) => {
                eprintln!("no H.264 decoder here: {error}");
                let _ = std::fs::remove_file(&path);
                return;
            }
            Err(error) => panic!("open: {error}"),
        };
        eprintln!("{}", decoder.describe());
        let mut frames = Vec::new();
        while let Some(frame) = decoder.next().expect("frame") {
            frames.push(frame);
        }
        drop(decoder);
        let _ = std::fs::remove_file(&path);
        assert!(frames.len() >= 20, "{} frames", frames.len());
        assert_eq!(frames[0].size, [64, 64]);
        // The grey rises picture by picture.
        let grey = |frame: &Frame| frame.pixels[64 * 32 + 32].r();
        assert!(
            grey(&frames[10]) > grey(&frames[0]),
            "{} {}",
            grey(&frames[0]),
            grey(&frames[10])
        );
    }
    static PLAYER_TEST_LOCK: Mutex<()> = Mutex::new(());

    /// The player takes the segment the sound is in from the hub, decodes
    /// it, and shows the frame due at the sound's position.
    #[test]
    fn the_picture_follows_the_sound_from_the_hub() {
        let _guard = PLAYER_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        use crate::tidal_engine::video::{VideoHub, VideoSegment};
        let hub = Arc::new(VideoHub::default());
        let handle = hub.open("tidal:video:42");
        handle.set_size((64, 64));
        handle.push(VideoSegment {
            index: 0,
            first_frame_ms: 0,
            end_ms: 1_000,
            fps: 25.0,
            bytes: Arc::new(crate::tidal_engine::ts::fixture::h264_segment(
                0, 25, 64, 64,
            )),
        });
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(64.0, 64.0));
        let deadline = Instant::now() + Duration::from_secs(10);
        let (mut shown, mut shown_ms) = (false, None);
        // The first frame stands in at once; the player then catches up to
        // the sound, dropping the late frames, and never runs ahead of it.
        while shown_ms != Some(480) && Instant::now() < deadline {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                shown |= paint_from(ui, &hub, None, "tidal:video:42", rect, 500);
            });
            output.textures_delta.clear();
            shown_ms = player()
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|player| player.shown_ms);
            assert!(shown_ms.is_none_or(|ms| ms <= 500), "{shown_ms:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        stop();
        if !shown && !cfg!(windows) {
            eprintln!("no H.264 decoder here");
            return;
        }
        assert!(shown, "no frame shown");
        // The frame due at 500 ms: 480 ms, the 13th at 25 fps.
        assert_eq!(shown_ms, Some(480));
    }

    #[test]
    fn push_frame_rejects_stale_or_invalidated_frames_after_wait() {
        let ctx = egui::Context::default();
        let hub = Arc::new(VideoHub::default());
        let handle = hub.open("tidal:video:99");
        let segment = VideoSegment {
            index: 0,
            first_frame_ms: 0,
            end_ms: 4_000,
            fps: 25.0,
            bytes: Arc::new(Vec::new()),
        };
        let key = hub.info("tidal:video:99").map(|info| info.key);
        let shared = Arc::new(Shared::default());
        shared.painted.store(now_ms(), Ordering::Relaxed);
        shared.clock.store(1_000, Ordering::Relaxed);

        let dummy = || Frame::filled([2, 2], Color32::WHITE);

        // Fill queue to AHEAD, then wait on a helper thread while a seek
        // restarts the hub key and wakes the waiter.
        {
            let mut frames = shared.frames();
            for i in 0..AHEAD {
                frames.push_back((1_000 + i as u32 * 40, dummy()));
            }
        }
        let ctx_w = ctx.clone();
        let hub_w = Arc::clone(&hub);
        let shared_w = Arc::clone(&shared);
        let seg_w = VideoSegment {
            index: 0,
            first_frame_ms: 0,
            end_ms: 4_000,
            fps: 25.0,
            bytes: Arc::new(Vec::new()),
        };
        let waiter = std::thread::spawn(move || {
            push_frame(
                &ctx_w,
                &hub_w,
                "tidal:video:99",
                key,
                None,
                &seg_w,
                &shared_w,
                1_120,
                Frame::filled([2, 2], Color32::RED),
            )
        });
        std::thread::sleep(Duration::from_millis(20));
        handle.restart();
        shared.frames().clear();
        shared.room.notify_all();
        assert!(
            !waiter.join().unwrap(),
            "stale pre-seek frame must not be pushed after key changed"
        );
        assert!(shared.frames().is_empty());

        // Stopped and stale-clock checks also reject pushing.
        let new_key = hub.info("tidal:video:99").map(|info| info.key);
        shared.clock.store(20_000, Ordering::Relaxed);
        assert!(!push_frame(
            &ctx,
            &hub,
            "tidal:video:99",
            new_key,
            None,
            &segment,
            &shared,
            100,
            dummy()
        ));
        shared.clock.store(1_000, Ordering::Relaxed);
        shared.stop.store(true, Ordering::SeqCst);
        assert!(!push_frame(
            &ctx,
            &hub,
            "tidal:video:99",
            new_key,
            None,
            &segment,
            &shared,
            1_000,
            dummy()
        ));
        assert!(shared.frames().is_empty());
    }

    #[test]
    fn paused_or_occluded_paint_does_not_schedule_idle_repaints() {
        let _guard = PLAYER_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let hub = Arc::new(VideoHub::default());
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(64.0, 64.0));
        let shared = Arc::new(Shared::default());
        shared.stop.store(true, Ordering::SeqCst);
        let texture = ctx.load_texture(
            "music-video",
            Frame::filled([2, 2], Color32::WHITE),
            TextureOptions::LINEAR,
        );
        *player().lock().unwrap() = Some(Player {
            uri: "tidal:video:idle".into(),
            ctx_id: crate::video_cover::context_id(&ctx),
            shared,
            texture: Some(texture),
            shown_ms: Some(1_000),
        });

        // Paused with a frame already shown: no short idle repaints after
        // egui settles its initial layout pass.
        hub.set_playing(false);
        let mut paused_delay = Duration::ZERO;
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(paint_from(ui, &hub, None, "tidal:video:idle", rect, 1_000));
            });
            output.textures_delta.clear();
            paused_delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        assert!(
            paused_delay > Duration::from_secs(1),
            "paused video with shown frame must not schedule idle repaints: {paused_delay:?}"
        );

        // Playing while window is occluded (Budget::Background): no short repaints.
        hub.set_playing(true);
        crate::theme::set_budget(&ctx, crate::power::Budget::Background);
        let mut occluded_delay = Duration::ZERO;
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(paint_from(ui, &hub, None, "tidal:video:idle", rect, 1_000));
            });
            output.textures_delta.clear();
            occluded_delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        assert!(
            occluded_delay > Duration::from_secs(1),
            "occluded video must not schedule repaints: {occluded_delay:?}"
        );

        // Playing and visible: schedules a short repaint.
        crate::theme::set_budget(&ctx, crate::power::Budget::Normal);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(paint_from(ui, &hub, None, "tidal:video:idle", rect, 1_000));
        });
        output.textures_delta.clear();
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                <= Duration::from_millis(100),
            "playing visible video must schedule repaint"
        );
        stop();
    }

    #[test]
    fn context_recreation_and_stop_helpers_drop_stale_player_and_signal_thread() {
        let _guard = PLAYER_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let hub = Arc::new(VideoHub::default());
        let ctx1 = egui::Context::default();
        let ctx2 = egui::Context::default();
        let id1 = crate::video_cover::context_id(&ctx1);
        let id2 = crate::video_cover::context_id(&ctx2);
        assert_ne!(id1, id2);

        let shared1 = Arc::new(Shared::default());
        let texture1 = ctx1.load_texture(
            "music-video",
            Frame::filled([2, 2], Color32::WHITE),
            TextureOptions::LINEAR,
        );
        *player().lock().unwrap() = Some(Player {
            uri: "tidal:video:recreate".into(),
            ctx_id: id1,
            shared: Arc::clone(&shared1),
            texture: Some(texture1),
            shown_ms: Some(1_000),
        });

        // Unrelated context or URI does not disturb the active player.
        stop_for_context(id2);
        stop_uri("tidal:video:other");
        assert!(!shared1.stop.load(Ordering::SeqCst));

        // Painting on a recreated egui::Context drops the stale player/texture.
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(64.0, 64.0));
        let mut output = ctx2.run_ui(egui::RawInput::default(), |ui| {
            assert!(!paint_from(
                ui,
                &hub,
                None,
                "tidal:video:recreate",
                rect,
                1_000
            ));
        });
        output.textures_delta.clear();
        assert!(
            shared1.stop.load(Ordering::SeqCst),
            "old context player thread must be stopped on context change"
        );
        let active_ctx_id = player().lock().unwrap().as_ref().map(|p| p.ctx_id);
        assert_eq!(active_ctx_id, Some(id2));

        // stop_for_context(id2) stops the new player cleanly.
        stop_for_context(id2);
        assert!(player().lock().unwrap().is_none());

        // stop_uri stops only a matching URI.
        let shared3 = Arc::new(Shared::default());
        *player().lock().unwrap() = Some(Player {
            uri: "tidal:video:leave".into(),
            ctx_id: id2,
            shared: Arc::clone(&shared3),
            texture: None,
            shown_ms: None,
        });
        stop_uri("tidal:video:leave");
        assert!(shared3.stop.load(Ordering::SeqCst));
        assert!(player().lock().unwrap().is_none());
    }

    #[test]
    fn push_frame_skips_immediate_repaint_for_buffered_future_frames() {
        let ctx = egui::Context::default();
        let hub = Arc::new(VideoHub::default());
        let _handle = hub.open("tidal:video:repaint");
        let segment = VideoSegment {
            index: 0,
            first_frame_ms: 0,
            end_ms: 4_000,
            fps: 25.0,
            bytes: Arc::new(Vec::new()),
        };
        let key = hub.info("tidal:video:repaint").map(|info| info.key);
        let shared = Arc::new(Shared::default());
        shared.painted.store(now_ms(), Ordering::SeqCst);
        shared.clock.store(1_000, Ordering::Relaxed);

        for _ in 0..3 {
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .textures_delta
                .clear();
        }

        // Empty queue: pushing a future frame wakes the UI to schedule its timer.
        let mut first_out = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(push_frame(
                ui.ctx(),
                &hub,
                "tidal:video:repaint",
                key,
                None,
                &segment,
                &shared,
                1_040,
                Frame::filled([2, 2], Color32::WHITE),
            ));
        });
        first_out.textures_delta.clear();
        assert_eq!(
            first_out.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            Duration::ZERO
        );

        // Drain any follow-up pass scheduled by the first repaint before
        // checking the non-empty future-frame push.
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .textures_delta
                .clear();
        }

        // Non-empty queue with a future frame: no immediate repaint needed.
        let mut future_out = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(push_frame(
                ui.ctx(),
                &hub,
                "tidal:video:repaint",
                key,
                None,
                &segment,
                &shared,
                1_080,
                Frame::filled([2, 2], Color32::WHITE),
            ));
        });
        future_out.textures_delta.clear();
        assert!(
            future_out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                > Duration::from_secs(1)
        );

        // Non-empty queue with a frame already due: wakes immediately.
        let mut due_out = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(push_frame(
                ui.ctx(),
                &hub,
                "tidal:video:repaint",
                key,
                None,
                &segment,
                &shared,
                1_000,
                Frame::filled([2, 2], Color32::WHITE),
            ));
        });
        due_out.textures_delta.clear();
        assert_eq!(
            due_out.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            Duration::ZERO
        );
    }

    #[test]
    fn hidden_wait_parks_and_wakes_on_paint_or_stop() {
        let shared = Arc::new(Shared::default());
        assert!(shared.hidden());
        let shared_w = Arc::clone(&shared);
        let handle = std::thread::spawn(move || wait_while_hidden(&shared_w));

        let deadline = Instant::now() + Duration::from_secs(2);
        while !shared.hidden_wait.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "waiter did not park");
            std::thread::yield_now();
        }

        // Making the video visible and notifying wakes the parked thread.
        shared.painted.store(now_ms(), Ordering::SeqCst);
        {
            let _frames = shared.frames();
            shared.room.notify_all();
        }
        handle.join().unwrap();
        assert!(!shared.hidden_wait.load(Ordering::SeqCst));

        // Stopping also wakes a parked waiter cleanly.
        let shared2 = Arc::new(Shared::default());
        let shared2_w = Arc::clone(&shared2);
        let handle2 = std::thread::spawn(move || wait_while_hidden(&shared2_w));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !shared2.hidden_wait.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "second waiter did not park");
            std::thread::yield_now();
        }
        shared2.stop.store(true, Ordering::SeqCst);
        {
            let _frames = shared2.frames();
            shared2.room.notify_all();
        }
        handle2.join().unwrap();
        assert!(!shared2.hidden_wait.load(Ordering::SeqCst));
    }

    #[test]
    fn cached_backward_seek_seeds_effective_clock_and_reopens_past_decoded_frames() {
        let hub = Arc::new(VideoHub::default());
        let handle = hub.open("tidal:video:seek-cached");
        let segment = VideoSegment {
            index: 2,
            first_frame_ms: 12_000,
            end_ms: 18_000,
            fps: 25.0,
            bytes: Arc::new(Vec::new()),
        };
        handle.push(segment);

        // Cached seek records seek_ms while preserving buffered segments.
        handle.seek_cached(12_500);
        let info = hub.info("tidal:video:seek-cached").unwrap();
        assert_eq!(info.seek_ms, Some(12_500));
        assert!(hub.segment_at("tidal:video:seek-cached", 12_500).is_some());

        // Decoder wakes before the UI updates shared.clock (still stale at 14_000):
        // effective_clock returns 12_500 until shared.clock changes.
        let mut seek_override = info.seek_ms.map(|target| (target, 14_000));
        assert_eq!(effective_clock(14_000, &mut seek_override), 12_500);
        assert_eq!(seek_override, Some((12_500, 14_000)));
        assert_eq!(resolve_clock(14_000, seek_override), 12_500);

        // Once UI updates shared.clock to 12_500, the override clears and tracks live clock.
        assert_eq!(effective_clock(12_500, &mut seek_override), 12_500);
        assert_eq!(seek_override, None);
        assert_eq!(effective_clock(12_540, &mut seek_override), 12_540);

        // Backward clock jump > 250 ms behind already-decoded frames triggers reopen,
        // while normal 3-frame lookahead does not.
        assert!(!is_backward_jump(14_000, Some(14_120), 25.0));
        assert!(!is_backward_jump(14_000, Some(14_300), 10.0));
        assert!(is_backward_jump(12_500, Some(14_000), 25.0));
        assert!(is_backward_jump(13_700, Some(14_000), 25.0));

        // Full restart clears seek_ms and segments.
        handle.restart();
        let after = hub.info("tidal:video:seek-cached").unwrap();
        assert_eq!(after.seek_ms, None);
        assert!(hub.segment_at("tidal:video:seek-cached", 12_500).is_none());
    }
}
