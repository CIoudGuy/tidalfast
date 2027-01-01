//! Tidalfast as the Luna runtime's host: playback state goes in through a
//! snapshot the app refreshes, plugin requests come out through queues the
//! app drains every frame (so nothing a plugin does touches app state from
//! another thread), and metadata is TIDAL's own v1 JSON from the signed-in
//! client.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::backend::{TidalAccess, Waker};
use crate::luna::{
    HostCommand, LunaHost, NetRequest, NetVerdict, NotifyLevel, PlaybackSnapshot, WindowState,
};

/// Loaded lists plugins can look up by name; the oldest go first.
const KEPT_LISTS: usize = 8;

/// Something a plugin asked for that the app carries out on its thread.
#[derive(Clone, Debug, PartialEq)]
pub enum HostRequest {
    Command(HostCommand),
    Notify {
        plugin: Option<String>,
        level: NotifyLevel,
        message: String,
    },
    OpenUrl(String),
    Clipboard(String),
    /// A plugin changed a playlist of the account (`Some(id)`: its songs or
    /// details; `None`: the list, a playlist was made): what the app shows
    /// of it is out of date.
    PlaylistChanged(Option<String>),
    /// A plugin asked for the playing song's words, which TIDAL does not
    /// have: the app looks them up as it does for its Lyrics tab.
    Lyrics,
}

/// The longest a plugin's change waits for the window's next pass while
/// the window is in the background.
pub const BACKGROUND_PASS_WAIT: std::time::Duration = std::time::Duration::from_secs(1);
/// How long a plugin's change waits in the background when the window has
/// no pass of its own due.
pub const BACKGROUND_PASS_IDLE: std::time::Duration = std::time::Duration::from_millis(250);

/// Minimum interval between immediate canvas/video wakes while focused
/// (coalesces back-to-back publishes within one frame).
const FRAME_WAKE_FOCUSED: std::time::Duration = std::time::Duration::from_millis(8);
/// Minimum interval between canvas/video wakes while visible but unfocused
/// (caps ambient background animation repaints to ~30 Hz).
const FRAME_WAKE_UNFOCUSED: std::time::Duration = std::time::Duration::from_millis(33);

pub struct AppHost {
    snapshot: Mutex<PlaybackSnapshot>,
    /// The lists the app offered recently and the track JSON for their
    /// items.
    lists: Mutex<Lists>,
    /// The snapshot's songs with the lists' merged in, as the last read of
    /// the state made them: made again only when the snapshot's songs or
    /// the lists change. Every read deep-copied the queue's songs and every
    /// listed song's JSON (2,000 of each: tens of milliseconds a read of
    /// the store).
    merged: Mutex<Option<Merged>>,
    window: Mutex<WindowState>,
    clipboard: Mutex<Option<String>>,
    requests: Mutex<Vec<HostRequest>>,
    tidal: Option<TidalAccess>,
    waker: Option<Waker>,
    /// When the window paints next anyway (the playing song's next second),
    /// as the app last said; `None` when nothing is due.
    next_pass: Mutex<Option<std::time::Instant>>,
    /// Nobody sees the window (minimised, closed to the tray, covered).
    hidden: std::sync::atomic::AtomicBool,
    /// Last scheduled or issued canvas/video frame wake timestamp for pacing.
    last_frame_wake: Mutex<Option<std::time::Instant>>,
    /// Spaces out the TIDAL calls plugins make with the user's session.
    tidal_pace: Pace,
    /// In-flight deduplication for concurrent read-only `tracks/{id}` and
    /// `tracks/{id}/playbackinfo` calls from multiple plugins.
    inflight_gets: InflightDedup<Option<Value>>,
    inflight_account: InflightDedup<NetVerdict>,
    /// The words the app shows for a song (TIDAL's, or LRCLIB's where
    /// TIDAL has none), as TIDAL's lyrics JSON: `(track id, None while the
    /// app looks them up, then what it found)`.
    app_lyrics: Mutex<Option<(String, AppLyrics)>>,
    app_lyrics_ready: std::sync::Condvar,
    /// In-memory CMAF DASH segments synthesised on demand when a
    /// `SaveAudio`-permitted plugin reads `desktop.tidal.com/.../playbackinfo`
    /// and TIDAL answers a progressive `audio/mp4` BTS stream (which PKCE and
    /// Device sign-ins receive instead of Desktop's native DASH).
    dash_cache: Mutex<DashCache>,
    /// Set when the runtime publishes an unanswered prompt so `change_delay`
    /// wakes the window immediately even while unfocused or hidden.
    urgent_prompts: std::sync::atomic::AtomicBool,
    /// Shared list of favourite video ids cached by the app for `favorites.videos`.
    favorite_videos: Mutex<Arc<Vec<String>>>,
    /// Tracks natural track completion so `playbackControls/ENDED` can be emitted.
    track_end: Mutex<TrackEndTracker>,
}

fn ended_media_id_kind(uri: &str) -> Option<(&str, &'static str)> {
    if let Some(id) = uri.strip_prefix("tidal:track:") {
        Some((id.split(':').next().unwrap_or(id), "track"))
    } else if let Some(id) = uri.strip_prefix("tidal:video:") {
        Some((id.split(':').next().unwrap_or(id), "video"))
    } else {
        None
    }
}

/// Tracks the last playing media item so natural completion (advancing near
/// duration, stopping near duration, explicit engine `track_ended_seq`, or a
/// plugin-replaced stream finishing) emits `playbackControls/ENDED`.
#[derive(Default)]
struct TrackEndTracker {
    /// `(uri, sequence, id, kind, position_s, duration_s)` of the last active
    /// playing occurrence.
    last_playing: Option<(String, u64, String, &'static str, f64, f64)>,
    /// Occurrence `(uri, sequence)` whose `playbackControls/ENDED` already fired
    /// while still reported as current (e.g. awaiting autoplay), preventing
    /// subsequent frames of the same occurrence from repopulating `last_playing`
    /// and emitting a duplicate `ENDED` on transition.
    ended_occurrence: Option<(String, u64)>,
    last_replace_ended: u64,
    last_track_ended: u64,
}

impl TrackEndTracker {
    fn sync_baseline(&mut self, track_ended_seq: u64) {
        self.last_track_ended = track_ended_seq;
    }

    fn observe(
        &mut self,
        current: Option<(
            &str,
            u64,
            &str,
            &'static str,
            crate::luna::PlaybackState,
            f64,
            f64,
        )>,
        replace_ended: u64,
        explicit_ended: (u64, Option<&str>),
        opening_provisional: bool,
    ) -> Option<(String, &'static str)> {
        let mut ended = None;
        if replace_ended > self.last_replace_ended {
            self.last_replace_ended = replace_ended;
            if let Some((_, _, id, kind, _, _)) = &self.last_playing {
                ended = Some((id.clone(), *kind));
            } else if let Some((_, _, id, kind, _, _, _)) = current {
                ended = Some((id.to_string(), kind));
            }
        }
        if explicit_ended.0 == 0 {
            self.last_track_ended = 0;
        } else if explicit_ended.0 != self.last_track_ended {
            self.last_track_ended = explicit_ended.0;
            if ended.is_none() {
                if let Some(uri) = explicit_ended.1
                    && let Some((id, kind)) = ended_media_id_kind(uri)
                {
                    ended = Some((id.to_string(), kind));
                } else if let Some((_, _, id, kind, _, _)) = &self.last_playing {
                    ended = Some((id.clone(), *kind));
                }
            }
        }
        match current {
            Some((uri, seq, id, kind, state, pos, dur)) => {
                if self
                    .ended_occurrence
                    .as_ref()
                    .is_some_and(|(ended_uri, ended_seq)| ended_uri != uri || *ended_seq != seq)
                {
                    self.ended_occurrence = None;
                }
                if ended.is_none()
                    && !opening_provisional
                    && let Some((prev_uri, prev_seq, prev_id, prev_kind, prev_pos, prev_dur)) =
                        &self.last_playing
                {
                    let near_end = *prev_dur > 0.0 && (*prev_pos + 3.0 >= *prev_dur);
                    let switched = prev_uri != uri || *prev_seq != seq;
                    let stopped_same = !switched
                        && matches!(
                            state,
                            crate::luna::PlaybackState::Idle
                                | crate::luna::PlaybackState::NotPlaying
                        );
                    if near_end && (switched || stopped_same) {
                        ended = Some((prev_id.clone(), *prev_kind));
                    }
                }
                let ended_still_current = ended.as_ref().is_some_and(|(ended_id, ended_kind)| {
                    ended_id == id
                        && *ended_kind == kind
                        && match &self.last_playing {
                            Some((prev_uri, prev_seq, ..)) => prev_uri == uri && *prev_seq == seq,
                            None => dur > 0.0 && pos + 3.0 >= dur,
                        }
                });
                if ended_still_current {
                    self.last_playing = None;
                    self.ended_occurrence = Some((uri.to_string(), seq));
                } else if self.ended_occurrence.is_some() {
                    self.last_playing = None;
                } else if state == crate::luna::PlaybackState::Playing && dur > 0.0 {
                    self.last_playing =
                        Some((uri.to_string(), seq, id.to_string(), kind, pos, dur));
                } else if ended.is_some()
                    || matches!(
                        state,
                        crate::luna::PlaybackState::Idle | crate::luna::PlaybackState::NotPlaying
                    )
                {
                    self.last_playing = None;
                }
            }
            None => {
                self.ended_occurrence = None;
                if ended.is_none()
                    && let Some((_, _, prev_id, prev_kind, prev_pos, prev_dur)) =
                        self.last_playing.take()
                    && prev_dur > 0.0
                    && prev_pos + 3.0 >= prev_dur
                {
                    ended = Some((prev_id, prev_kind));
                } else {
                    self.last_playing = None;
                }
            }
        }
        ended
    }
}

/// Synthetic segment URL prefix served from [`AppHost::dash_cache`] behind the
/// plugin's `SaveAudio` grant.
const SYNTH_DASH_ORIGIN: &str = "https://sp-ad-cf.audio.tidal.com/__tidalfast_dash/";
const DASH_CACHE_MAX_ENTRIES: usize = 8;
const DASH_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
const DASH_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(600);

struct DashEntry {
    plugin: String,
    created: std::time::Instant,
    data: crate::luna::mp4::FragmentedMp4,
    bytes: usize,
}

#[derive(Default)]
struct DashCache {
    entries: VecDeque<(String, DashEntry)>,
    total_bytes: usize,
}

impl DashCache {
    fn purge_expired(&mut self, now: std::time::Instant) {
        self.entries.retain(|(_, entry)| {
            let keep = now.saturating_duration_since(entry.created) < DASH_CACHE_TTL;
            if !keep {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            }
            keep
        });
    }

    fn insert(&mut self, plugin: String, data: crate::luna::mp4::FragmentedMp4) -> String {
        let now = std::time::Instant::now();
        self.purge_expired(now);
        let bytes = data.byte_len();
        while self.entries.len() >= DASH_CACHE_MAX_ENTRIES
            || (self.total_bytes.saturating_add(bytes) > DASH_CACHE_MAX_BYTES
                && !self.entries.is_empty())
        {
            if let Some((_, evicted)) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
        }
        let token = format!("{:032x}", rand::random::<u128>());
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.push_back((
            token.clone(),
            DashEntry {
                plugin,
                created: now,
                data,
                bytes,
            },
        ));
        token
    }

    fn serve(&mut self, token: &str, file: &str, plugin: Option<&str>, whole: bool) -> NetVerdict {
        if !whole {
            return NetVerdict::Respond {
                status: 403,
                headers: vec![("Content-Type".into(), "text/plain".into())],
                body: b"save-audio permission required".to_vec(),
            };
        }
        self.purge_expired(std::time::Instant::now());
        let Some(pos) = self.entries.iter().position(|(k, _)| k == token) else {
            return NetVerdict::Respond {
                status: 404,
                headers: Vec::new(),
                body: Vec::new(),
            };
        };
        if plugin != Some(self.entries[pos].1.plugin.as_str()) {
            return NetVerdict::Respond {
                status: 403,
                headers: vec![("Content-Type".into(), "text/plain".into())],
                body: b"segment belongs to another plugin".to_vec(),
            };
        }
        if pos + 1 < self.entries.len()
            && let Some(item) = self.entries.remove(pos)
        {
            self.entries.push_back(item);
        }
        let entry = &self.entries[self.entries.len() - 1].1;
        let payload = if file == "init.mp4" {
            Some(entry.data.init.clone())
        } else if let Some(num) = file
            .strip_prefix("seg-")
            .and_then(|s| s.strip_suffix(".m4s"))
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|&n| n >= 1)
        {
            entry.data.segments.get(num - 1).cloned()
        } else {
            None
        };
        match payload {
            Some(body) => NetVerdict::Respond {
                status: 200,
                headers: vec![("Content-Type".into(), "audio/mp4".into())],
                body,
            },
            None => NetVerdict::Respond {
                status: 404,
                headers: Vec::new(),
                body: Vec::new(),
            },
        }
    }
}

/// Parses `https://sp-ad-cf.audio.tidal.com/__tidalfast_dash/<token>/<file>`.
fn synth_dash_path(url: &str) -> Option<(String, String)> {
    let parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "https"
        || parsed.host_str()? != "sp-ad-cf.audio.tidal.com"
        || parsed.port().is_some()
    {
        return None;
    }
    let rest = parsed.path().strip_prefix("/__tidalfast_dash/")?;
    let (token, file) = rest.split_once('/')?;
    if token.len() != 32
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
        || file.is_empty()
        || file.contains('/')
        || file.contains("..")
    {
        return None;
    }
    Some((token.to_string(), file.to_string()))
}

/// The app's words for a song: `None` while it looks them up, then what it
/// found (`Some(None)`: none).
type AppLyrics = Option<Option<Value>>;

/// The lists the app offered recently: `(trackListName, item ids)`, the
/// track JSON for their items, and a count of changes to either.
#[derive(Default)]
struct Lists {
    names: VecDeque<(String, Arc<Vec<String>>)>,
    items: BTreeMap<String, Value>,
    version: u64,
}

/// What [`Merged::songs`] was made from: the snapshot's songs (kept, so
/// that the pointer stays theirs) and the lists' version.
struct Merged {
    from: Arc<BTreeMap<String, Value>>,
    version: u64,
    songs: Arc<BTreeMap<String, Value>>,
}

/// How long `MediaItem.lyrics()` waits for the app's own lookup of the
/// song's words when TIDAL has none.
const APP_LYRICS_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Token-bucket rate limiter parameters for plugin TIDAL API calls:
/// allows bursts of 10 immediate requests and refills at 25 req/s (40 ms/token).
const TIDAL_BURST: usize = 10;
const TIDAL_REFILL_GAP: std::time::Duration = std::time::Duration::from_millis(40);

/// Generic cell rate limiter (token bucket). `Pace::new(gap)` is a burst-1
/// spacer (every call starts at least `gap` after the previous); `Pace::token_bucket`
/// allows an immediate burst of `burst` calls and refills at `1 / gap`.
struct Pace {
    next: Mutex<std::time::Instant>,
    gap: std::time::Duration,
    burst_cap: std::time::Duration,
}

impl Pace {
    #[cfg(test)]
    fn new(gap: std::time::Duration) -> Self {
        Self::token_bucket(1, gap)
    }

    fn token_bucket(burst: usize, gap: std::time::Duration) -> Self {
        let burst = burst.max(1) as u32;
        Pace {
            next: Mutex::new(std::time::Instant::now()),
            gap,
            burst_cap: gap.saturating_mul(burst),
        }
    }

    fn wait(&self) {
        let now = std::time::Instant::now();
        let sleep_for = {
            let mut tat = self.next.lock().unwrap_or_else(|l| l.into_inner());
            let new_tat = (*tat).max(now) + self.gap;
            *tat = new_tat;
            new_tat
                .saturating_duration_since(now)
                .saturating_sub(self.burst_cap)
        };
        if !sleep_for.is_zero() {
            std::thread::sleep(sleep_for);
        }
    }
}

enum SlotState<T> {
    Pending,
    Done(T),
    Aborted,
}

/// Coalesces identical concurrent read-only requests so N plugins requesting
/// the same `tracks/{id}` or `playbackinfo` simultaneously perform 1 network call.
struct InflightSlot<T> {
    result: Mutex<SlotState<T>>,
    ready: std::sync::Condvar,
}

struct InflightDedup<T> {
    map: Mutex<std::collections::HashMap<String, Arc<InflightSlot<T>>>>,
}

impl<T> Default for InflightDedup<T> {
    fn default() -> Self {
        Self {
            map: Mutex::new(std::collections::HashMap::new()),
        }
    }
}

impl<T: Clone> InflightDedup<T> {
    fn run(&self, key: String, f: impl FnOnce() -> T) -> T {
        let (slot, leader) = {
            let mut map = self.map.lock().unwrap_or_else(|l| l.into_inner());
            if let Some(existing) = map.get(&key) {
                (Arc::clone(existing), false)
            } else {
                let slot = Arc::new(InflightSlot {
                    result: Mutex::new(SlotState::Pending),
                    ready: std::sync::Condvar::new(),
                });
                map.insert(key.clone(), Arc::clone(&slot));
                (slot, true)
            }
        };
        if !leader {
            let mut guard = slot.result.lock().unwrap_or_else(|l| l.into_inner());
            while matches!(*guard, SlotState::Pending) {
                guard = slot.ready.wait(guard).unwrap_or_else(|l| l.into_inner());
            }
            if let SlotState::Done(val) = &*guard {
                return val.clone();
            }
            drop(guard);
            return f();
        }
        struct Cleanup<'a, T> {
            dedup: &'a InflightDedup<T>,
            key: String,
            slot: Arc<InflightSlot<T>>,
            done: bool,
        }
        impl<T> Drop for Cleanup<'_, T> {
            fn drop(&mut self) {
                if !self.done {
                    {
                        let mut map = self.dedup.map.lock().unwrap_or_else(|l| l.into_inner());
                        if map
                            .get(&self.key)
                            .is_some_and(|cur| Arc::ptr_eq(cur, &self.slot))
                        {
                            map.remove(&self.key);
                        }
                    }
                    {
                        let mut guard = self.slot.result.lock().unwrap_or_else(|l| l.into_inner());
                        if matches!(*guard, SlotState::Pending) {
                            *guard = SlotState::Aborted;
                        }
                    }
                    self.slot.ready.notify_all();
                }
            }
        }
        let mut cleanup = Cleanup {
            dedup: self,
            key,
            slot: Arc::clone(&slot),
            done: false,
        };
        let value = f();
        {
            let mut guard = slot.result.lock().unwrap_or_else(|l| l.into_inner());
            *guard = SlotState::Done(value.clone());
        }
        self.map
            .lock()
            .unwrap_or_else(|l| l.into_inner())
            .remove(&cleanup.key);
        slot.ready.notify_all();
        cleanup.done = true;
        value
    }
}

/// True for read-only track metadata or playbackinfo paths eligible for
/// in-flight request deduplication.
fn is_dedup_track_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["tracks", id] => numeric(id).is_some(),
        ["tracks", id, sub] => {
            numeric(id).is_some()
                && (sub.eq_ignore_ascii_case("playbackinfo")
                    || sub.eq_ignore_ascii_case("playbackinfopostpaywall"))
        }
        _ => false,
    }
}

/// Sanitizes a single dialog extension entry (stripping leading `*.` / `.`,
/// rejecting paths, wildcards, and invalid characters that break `rfd`).
fn sanitize_dialog_extension(raw: &str) -> Option<&str> {
    let mut s = raw.trim();
    if s.is_empty() || s == "*" || s == "*.*" {
        return None;
    }
    if s.contains('/') || s.contains('\\') || s.contains(':') {
        return None;
    }
    while let Some(rest) = s.strip_prefix("*.") {
        s = rest;
    }
    while let Some(rest) = s.strip_prefix('.') {
        s = rest;
    }
    if let Some((_, after_dot)) = s.rsplit_once('.') {
        s = after_dot;
    }
    if s.is_empty()
        || s.len() > 16
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '_'))
    {
        return None;
    }
    Some(s)
}

fn sanitize_dialog_filters(filters: &[(String, Vec<String>)]) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for (name, extensions) in filters {
        if extensions.is_empty() || extensions.iter().any(|e| matches!(e.trim(), "*" | "*.*")) {
            continue;
        }
        let mut clean_exts: Vec<String> = Vec::new();
        for ext in extensions {
            if let Some(clean) = sanitize_dialog_extension(ext)
                && !clean_exts.iter().any(|e| e.eq_ignore_ascii_case(clean))
            {
                clean_exts.push(clean.to_string());
            }
        }
        if clean_exts.is_empty() {
            continue;
        }
        let clean_name: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
        let clean_name = if clean_name.trim().is_empty() {
            "Files".to_string()
        } else {
            clean_name
        };
        out.push((clean_name, clean_exts));
    }
    out
}

impl AppHost {
    pub fn new(tidal: Option<TidalAccess>, waker: Option<Waker>) -> Self {
        AppHost {
            snapshot: Mutex::new(PlaybackSnapshot::default()),
            lists: Mutex::new(Lists::default()),
            merged: Mutex::new(None),
            window: Mutex::new(WindowState::default()),
            clipboard: Mutex::new(None),
            requests: Mutex::new(Vec::new()),
            tidal,
            waker,
            next_pass: Mutex::new(None),
            hidden: std::sync::atomic::AtomicBool::new(false),
            last_frame_wake: Mutex::new(None),
            tidal_pace: Pace::token_bucket(TIDAL_BURST, TIDAL_REFILL_GAP),
            inflight_gets: InflightDedup::default(),
            inflight_account: InflightDedup::default(),
            app_lyrics: Mutex::new(None),
            app_lyrics_ready: std::sync::Condvar::new(),
            dash_cache: Mutex::new(DashCache::default()),
            urgent_prompts: std::sync::atomic::AtomicBool::new(false),
            favorite_videos: Mutex::new(Arc::new(Vec::new())),
            track_end: Mutex::new(TrackEndTracker::default()),
        }
    }

    pub fn set_urgent_prompts(&self, urgent: bool) {
        self.urgent_prompts
            .store(urgent, std::sync::atomic::Ordering::Release);
    }

    pub fn set_favorite_videos(&self, videos: Vec<String>) {
        *self
            .favorite_videos
            .lock()
            .unwrap_or_else(|l| l.into_inner()) = Arc::new(videos);
    }

    pub fn favorite_videos(&self) -> Arc<Vec<String>> {
        Arc::clone(
            &self
                .favorite_videos
                .lock()
                .unwrap_or_else(|l| l.into_inner()),
        )
    }

    pub(crate) fn sync_track_ended_baseline(&self, track_ended_seq: u64) {
        self.track_end
            .lock()
            .unwrap_or_else(|l| l.into_inner())
            .sync_baseline(track_ended_seq);
    }

    pub(crate) fn observe_track_end(
        &self,
        current: Option<(
            &str,
            u64,
            &str,
            &'static str,
            crate::luna::PlaybackState,
            f64,
            f64,
        )>,
        replace_ended: u64,
        explicit_ended: (u64, Option<&str>),
        opening_provisional: bool,
    ) -> Option<(String, &'static str)> {
        self.track_end
            .lock()
            .unwrap_or_else(|l| l.into_inner())
            .observe(current, replace_ended, explicit_ended, opening_provisional)
    }

    /// The words the app has for song `id`: `None` while it looks them up,
    /// then TIDAL's lyrics JSON for what it found (`Some(None)`: none).
    pub fn set_app_lyrics(&self, id: &str, found: Option<Option<Value>>) {
        *self.app_lyrics.lock().unwrap_or_else(|l| l.into_inner()) = Some((id.to_string(), found));
        self.app_lyrics_ready.notify_all();
    }

    /// The app's words for `id`, waiting up to `wait` while it still looks
    /// them up; `None` when it has none for that song.
    pub(crate) fn app_lyrics(&self, id: &str, wait: std::time::Duration) -> Option<Value> {
        let deadline = std::time::Instant::now() + wait;
        // The playing song's words are on their way even before the app
        // says it looks them up (a plugin asks as it loads).
        let playing = {
            let snap = self.snapshot.lock().unwrap_or_else(|l| l.into_inner());
            snap.current_index
                .and_then(|i| snap.queue.get(i))
                .is_some_and(|e| e.id == id)
        };
        let mut state = self.app_lyrics.lock().unwrap_or_else(|l| l.into_inner());
        let asked = match &*state {
            Some((song, _)) if song == id => false,
            _ => playing,
        };
        if asked {
            // The app looks the words up only for its Lyrics tab: have it
            // look for this song now.
            self.push(HostRequest::Lyrics);
        }
        loop {
            let pending = match &*state {
                Some((song, Some(found))) if song == id => return found.clone(),
                Some((song, None)) if song == id => true,
                _ => playing,
            };
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if !pending || left.is_zero() {
                return None;
            }
            state = self
                .app_lyrics_ready
                .wait_timeout(state, left)
                .unwrap_or_else(|l| l.into_inner())
                .0;
        }
    }

    /// Replace the state plugins read. Returns whether it changed.
    ///
    /// The new snapshot is kept even when it is equal: its shared parts (the
    /// queue's rows and songs, the favourites) are the app's newest, so the
    /// next pass compares them by pointer. Keeping the old one made every
    /// later pass compare an equal part the app had made again (the queue's
    /// songs, when its song cache grew) element by element: 4.7 ms a pass
    /// with 2,000 songs queued.
    pub fn set_snapshot(&self, snapshot: PlaybackSnapshot) -> bool {
        let mut current = self.snapshot.lock().unwrap_or_else(|l| l.into_inner());
        let changed = *current != snapshot;
        let old = std::mem::replace(&mut *current, snapshot);
        drop(current);
        drop(old);
        changed
    }

    /// Replace the state plugins read without paying for equality comparison
    /// when the caller does not need the `changed` flag.
    pub fn replace_snapshot(&self, snapshot: PlaybackSnapshot) {
        let old = {
            let mut current = self.snapshot.lock().unwrap_or_else(|l| l.into_inner());
            std::mem::replace(&mut *current, snapshot)
        };
        drop(old);
    }

    /// A loaded list the next actions name (`content.trackLists[name]`),
    /// with the tracks' JSON for `content.mediaItems`.
    pub fn set_track_list(&self, name: &str, ids: Vec<String>, items: Vec<(String, Value)>) {
        let mut lists = self.lists.lock().unwrap_or_else(|l| l.into_inner());
        lists.names.retain(|(n, _)| n != name);
        lists.names.push_back((name.to_string(), Arc::new(ids)));
        while lists.names.len() > KEPT_LISTS {
            lists.names.pop_front();
        }
        if lists.items.len() > 4000 {
            lists.items.clear();
        }
        lists.items.extend(items);
        lists.version += 1;
    }

    /// Forget the lists and their songs: they are the signed-in account's.
    pub fn clear_track_lists(&self) {
        let mut lists = self.lists.lock().unwrap_or_else(|l| l.into_inner());
        lists.names.clear();
        lists.items.clear();
        lists.version += 1;
    }

    pub fn set_window(&self, window: WindowState) {
        *self.window.lock().unwrap_or_else(|l| l.into_inner()) = window;
    }

    /// When the window will paint next on its own (`None`: not soon).
    pub fn set_next_pass(&self, at: Option<std::time::Instant>) {
        *self.next_pass.lock().unwrap_or_else(|l| l.into_inner()) = at;
    }

    /// Whether nobody sees the window (minimised, closed to the tray,
    /// covered), as the app last said.
    pub fn set_hidden(&self, hidden: bool) {
        self.hidden
            .store(hidden, std::sync::atomic::Ordering::Relaxed);
    }

    /// How long a change plugins made may wait before the window shows it:
    /// none while the window has focus; in the background, until the
    /// window's own next pass when one is due within
    /// [`BACKGROUND_PASS_WAIT`], else [`BACKGROUND_PASS_IDLE`]. A sprite
    /// plugin's frames (oneko) and the playing song's seconds then share
    /// one pass instead of two. A change that can move boxes (`boxes`) is
    /// drawn at once in a window someone can see, as a browser lays out
    /// at its next frame: the plugin that made it may be measuring.
    pub fn change_delay(
        &self,
        now: std::time::Instant,
        boxes: bool,
    ) -> Option<std::time::Duration> {
        if self
            .urgent_prompts
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return None;
        }
        let focused = self
            .window
            .lock()
            .unwrap_or_else(|l| l.into_inner())
            .focused;
        if focused || (boxes && !self.hidden.load(std::sync::atomic::Ordering::Relaxed)) {
            return None;
        }
        let next = *self.next_pass.lock().unwrap_or_else(|l| l.into_inner());
        Some(
            next.map(|at| at.saturating_duration_since(now))
                .filter(|d| *d <= BACKGROUND_PASS_WAIT)
                .unwrap_or(BACKGROUND_PASS_IDLE),
        )
    }

    /// Whether a canvas or video frame should wake the UI immediately: true
    /// whenever the window is visible (focused or unfocused on another
    /// display), false when hidden.
    pub fn wakes_for_frame(&self) -> bool {
        !self.hidden.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Computes when the UI should wake for a newly published canvas/video
    /// frame: `None` when hidden or when a paced wake is already pending for
    /// this interval, `Some(Duration::ZERO)` for an immediate wake, or
    /// `Some(delay)` to schedule the next paced slot.
    pub fn frame_wake_delay(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        if !self.wakes_for_frame() {
            return None;
        }
        let focused = self
            .window
            .lock()
            .unwrap_or_else(|l| l.into_inner())
            .focused;
        let min_gap = if focused {
            FRAME_WAKE_FOCUSED
        } else {
            FRAME_WAKE_UNFOCUSED
        };
        let mut last = self
            .last_frame_wake
            .lock()
            .unwrap_or_else(|l| l.into_inner());
        match *last {
            Some(at) if at > now => None,
            Some(at) if now.saturating_duration_since(at) < min_gap => {
                let target = at + min_gap;
                *last = Some(target);
                Some(target.saturating_duration_since(now))
            }
            _ => {
                *last = Some(now);
                Some(std::time::Duration::ZERO)
            }
        }
    }

    /// Wake the window for a change plugins made, now or after
    /// [`AppHost::change_delay`].
    ///
    /// Pure visual/style updates (`!boxes`, no urgent prompt) pass a 1 us
    /// delay to `wake_after` rather than `Duration::ZERO`: `egui` subtracts
    /// `predicted_frame_time` so the frame still paints immediately with zero
    /// added latency, but skips egui's automatic second settle frame (`outstanding = 1`)
    /// that otherwise doubles GPU repaints on every sprite/style tick.
    fn wake_for_change(&self, boxes: bool) {
        let Some(waker) = &self.waker else {
            return;
        };
        let urgent = self
            .urgent_prompts
            .load(std::sync::atomic::Ordering::Acquire);
        match self.change_delay(std::time::Instant::now(), boxes) {
            Some(delay) if !delay.is_zero() => waker.wake_after(delay),
            _ if !boxes && !urgent => waker.wake_after(std::time::Duration::from_micros(1)),
            _ => waker.wake(),
        }
    }

    /// Text pasted into the app, for `clipboard.readText()`.
    pub fn note_clipboard(&self, text: &str) {
        *self.clipboard.lock().unwrap_or_else(|l| l.into_inner()) = Some(text.to_string());
    }

    pub fn take_requests(&self) -> Vec<HostRequest> {
        std::mem::take(&mut *self.requests.lock().unwrap_or_else(|l| l.into_inner()))
    }

    fn push(&self, request: HostRequest) {
        self.requests
            .lock()
            .unwrap_or_else(|l| l.into_inner())
            .push(request);
        if let Some(waker) = &self.waker {
            waker.wake();
        }
    }

    fn get(&self, path: String, query: Vec<(&'static str, String)>) -> Option<Value> {
        self.tidal.as_ref()?;
        let dedup_key = is_dedup_track_path(&path).then(|| {
            let mut key = path.clone();
            if !query.is_empty() {
                let mut pairs: Vec<(&str, &str)> =
                    query.iter().map(|(k, v)| (*k, v.as_str())).collect();
                pairs.sort_unstable();
                key.push('?');
                for (i, (k, v)) in pairs.into_iter().enumerate() {
                    if i > 0 {
                        key.push('&');
                    }
                    key.push_str(k);
                    key.push('=');
                    key.push_str(v);
                }
            }
            key
        });
        let run_once = || {
            let tidal = self.tidal.as_ref()?;
            self.tidal_pace.wait();
            tidal.block_on(move |client| async move { client.v1_json(&path, &query).await })
        };
        if let Some(key) = dedup_key {
            self.inflight_gets.run(key, run_once)
        } else {
            run_once()
        }
    }

    /// TIDAL's words for a track, as a plugin reads them.
    fn tidal_lyrics(&self, id: String) -> Option<Value> {
        let tidal = self.tidal.as_ref()?;
        self.tidal_pace.wait();
        tidal
            .block_on(move |client| async move { client.lyrics_for_plugin(&id).await })
            .flatten()
    }
}

/// What a playback manifest says about the stream, without its address:
/// `{ mimeType, codec, bitrate?, encrypted }`. The manifest is base64 of
/// either TIDAL's JSON (`application/vnd.tidal.bts`, with `urls`) or a DASH
/// document; only the codec, the bit rate and whether it is encrypted are
/// read from it.
fn stream_summary(manifest: &str) -> Value {
    use base64::Engine as _;
    let text = base64::engine::general_purpose::STANDARD
        .decode(manifest.trim())
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();
    let codec_name = |c: &str| {
        let c = c.to_ascii_lowercase();
        match c.as_str() {
            c if c.starts_with("mp4a") => "aac".to_string(),
            "ec-3" => "eac3".to_string(),
            _ => c,
        }
    };
    // `name="value"` in an XML tag, the first one.
    let attr = |name: &str| {
        let key = format!(" {name}=\"");
        let at = text.find(&key)? + key.len();
        let end = text[at..].find('"')?;
        Some(text[at..at + end].to_string())
    };
    if text.trim_start().starts_with('{') {
        let bts: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        return json!({
            "mimeType": bts["mimeType"],
            "codec": bts["codecs"].as_str().map(codec_name),
            "encrypted": bts["encryptionType"].as_str().is_some_and(|e| e != "NONE"),
        });
    }
    json!({
        "mimeType": attr("mimeType"),
        "codec": attr("codecs").map(|c| codec_name(&c)),
        "bitrate": attr("bandwidth").and_then(|b| b.parse::<u64>().ok()),
        "encrypted": text.contains("<ContentProtection"),
    })
}

/// The one file a BTS manifest (`application/vnd.tidal.bts`) names, for
/// asking its size; a DASH manifest has none.
fn bts_url(manifest: &str) -> Option<String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(manifest.trim())
        .ok()?;
    let bts: Value = serde_json::from_slice(&bytes).ok()?;
    let url = bts["urls"].as_array()?.first()?.as_str()?;
    url.starts_with("https://").then(|| url.to_string())
}

/// TIDAL's numeric ids (tracks, albums, artists).
fn numeric(id: &str) -> Option<&str> {
    (!id.is_empty() && id.len() <= 20 && id.chars().all(|c| c.is_ascii_digit())).then_some(id)
}

fn valid_isrc(isrc: &str) -> bool {
    !isrc.is_empty() && isrc.len() <= 20 && isrc.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Playlist UUIDs.
fn uuid(id: &str) -> Option<&str> {
    (!id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then_some(id)
}

/// TIDAL's largest page of album and playlist items.
const PAGE: usize = 100;
/// The most items read for one album or playlist (100 pages).
const MAX_ITEMS: usize = 10_000;

/// Every item of an album or playlist, page by page, as TidaLuna's
/// `TidalApi.playlistItems` (`limit=-1`) answers: `Playlist.mediaItems()`
/// held only the first 100 songs (multipleplaylists checks a song against
/// a whole playlist before it adds it).
fn all_items(mut page_at: impl FnMut(usize) -> Option<Value>) -> Vec<Value> {
    let mut out = Vec::new();
    while out.len() < MAX_ITEMS {
        let Some(page) = page_at(out.len()) else {
            break;
        };
        let total = page
            .get("totalNumberOfItems")
            .and_then(Value::as_u64)
            .map_or(0, |n| n as usize);
        let got = items(Some(page));
        let short = got.len() < PAGE;
        if got.is_empty() {
            break;
        }
        out.extend(got);
        if short || out.len() >= total {
            break;
        }
    }
    out.truncate(MAX_ITEMS);
    out
}

fn items(page: Option<Value>) -> Vec<Value> {
    page.and_then(|p| p.get("items").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|item| {
            // `albums/{id}/items` and `playlists/{id}/items` already wrap
            // each entry as `{ item, type }`; `.../tracks` does not.
            if item.get("item").is_some() {
                item
            } else {
                json!({ "item": item, "type": "track" })
            }
        })
        .collect()
}

impl LunaHost for AppHost {
    fn playback(&self) -> PlaybackSnapshot {
        let mut snap = self
            .snapshot
            .lock()
            .unwrap_or_else(|l| l.into_inner())
            .clone();
        let lists = self.lists.lock().unwrap_or_else(|l| l.into_inner());
        for (name, ids) in &lists.names {
            snap.track_lists.insert(name.clone(), Arc::clone(ids));
        }
        if !snap.track_lists.is_empty() {
            let mut merged = self.merged.lock().unwrap_or_else(|l| l.into_inner());
            let kept = merged
                .as_ref()
                .filter(|m| m.version == lists.version && Arc::ptr_eq(&m.from, &snap.known_items));
            if let Some(m) = kept {
                snap.known_items = Arc::clone(&m.songs);
            } else {
                let from = Arc::clone(&snap.known_items);
                let items = Arc::make_mut(&mut snap.known_items);
                for ids in snap.track_lists.values() {
                    for id in ids.iter() {
                        if let Some(item) = lists.items.get(id) {
                            items.entry(id.clone()).or_insert_with(|| item.clone());
                        }
                    }
                }
                *merged = Some(Merged {
                    from,
                    version: lists.version,
                    songs: Arc::clone(&snap.known_items),
                });
            }
        }
        drop(lists);
        snap.window = *self.window.lock().unwrap_or_else(|l| l.into_inner());
        snap
    }

    fn command(&self, command: HostCommand) {
        self.push(HostRequest::Command(command));
    }

    fn track(&self, id: &str) -> Option<Value> {
        self.get(format!("tracks/{}", numeric(id)?), Vec::new())
    }

    fn video(&self, id: &str) -> Option<Value> {
        // The off-screen Luna demo's music videos are made up (`vid0`).
        #[cfg(feature = "demo")]
        if luna_demo() {
            return crate::demo::video_json(id);
        }
        self.get(format!("videos/{}", numeric(id)?), Vec::new())
    }

    fn album(&self, id: &str) -> Option<Value> {
        // The off-screen Luna demo's albums are made up (`alb0`).
        #[cfg(feature = "demo")]
        if luna_demo() {
            return crate::demo::album_json(id);
        }
        self.get(format!("albums/{}", numeric(id)?), Vec::new())
    }

    fn artist(&self, id: &str) -> Option<Value> {
        // The off-screen Luna demo's artists are made up (`art3`).
        #[cfg(feature = "demo")]
        if luna_demo() {
            return crate::demo::artist_json(id);
        }
        self.get(format!("artists/{}", numeric(id)?), Vec::new())
    }

    fn playlist(&self, uuid_: &str) -> Option<Value> {
        self.get(format!("playlists/{}", uuid(uuid_)?), Vec::new())
    }

    fn album_items(&self, id: &str) -> Vec<Value> {
        let Some(id) = numeric(id) else {
            return Vec::new();
        };
        all_items(|offset| {
            self.get(
                format!("albums/{id}/items"),
                vec![("limit", PAGE.to_string()), ("offset", offset.to_string())],
            )
        })
    }

    fn playlist_items(&self, uuid_: &str) -> Vec<Value> {
        let Some(id) = uuid(uuid_) else {
            return Vec::new();
        };
        all_items(|offset| {
            self.get(
                format!("playlists/{id}/items"),
                vec![("limit", PAGE.to_string()), ("offset", offset.to_string())],
            )
        })
    }

    fn mix_items(&self, id: &str) -> Vec<Value> {
        // Mix ids are letters and digits, as playlist UUIDs are.
        let Some(id) = uuid(id) else {
            return Vec::new();
        };
        all_items(|offset| {
            self.get(
                format!("mixes/{id}/items"),
                vec![("limit", PAGE.to_string()), ("offset", offset.to_string())],
            )
        })
    }

    fn track_mix(&self, id: &str) -> Option<String> {
        let id = numeric(id)?;
        self.get(format!("tracks/{id}/mix"), Vec::new())?
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    fn lyrics(&self, id: &str) -> Option<Value> {
        // The off-screen Luna demo has no TIDAL: every song has the demo's
        // words, so lyrics plugins can be checked there.
        #[cfg(feature = "demo")]
        if luna_demo() {
            return crate::demo::has_words(id).then(|| demo_lyrics(id));
        }
        // TIDAL's words, else those the app shows for the song (LRCLIB's
        // where TIDAL has none): a plugin's lyrics agree with the app's
        // Lyrics tab, as in TIDAL, where both are TIDAL's.
        numeric(id)
            .and_then(|n| self.tidal_lyrics(n.to_string()))
            .or_else(|| self.app_lyrics(id, APP_LYRICS_WAIT))
    }

    fn tracks_by_isrc(&self, isrc: &str) -> Vec<Value> {
        if !valid_isrc(isrc) {
            return Vec::new();
        }
        self.get(
            "tracks".into(),
            vec![("isrc", isrc.to_string()), ("limit", "100".into())],
        )
        .and_then(|found| found.get("items").and_then(Value::as_array).cloned())
        .unwrap_or_default()
    }

    fn track_by_isrc(&self, isrc: &str) -> Option<String> {
        if !valid_isrc(isrc) {
            return None;
        }
        let found = self.get("tracks".into(), vec![("isrc", isrc.to_string())])?;
        let first = found
            .get("items")
            .and_then(Value::as_array)
            .and_then(|items| items.first())?;
        match first.get("id")? {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) => Some(s.clone()),
            _ => None,
        }
    }

    fn playback_info(&self, id: &str, quality: Option<&str>) -> Option<Value> {
        let quality = quality
            .filter(|q| q.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
            .unwrap_or("LOSSLESS");
        let answer = self.get(
            format!("tracks/{}/playbackinfo", numeric(id)?),
            vec![
                ("audioquality", quality.to_string()),
                ("playbackmode", "STREAM".into()),
                ("assetpresentation", "FULL".into()),
            ],
        )?;
        let mut info = stream_info(&answer);
        // A single file's size is asked of the server (as TidaLuna does),
        // for its bit rate.
        if let Some(url) = answer
            .get("manifest")
            .and_then(Value::as_str)
            .and_then(bts_url)
            && let Some(tidal) = self.tidal.as_ref()
            && let Some(bytes) = tidal
                .block_on(move |client| async move {
                    Ok::<_, crate::api::client::ApiError>(client.stream_size(&url).await)
                })
                .flatten()
        {
            info["stream"]["bytes"] = json!(bytes);
        }
        Some(info)
    }

    fn video_playback_info(&self, id: &str, quality: Option<&str>) -> Option<Value> {
        let quality = quality
            .filter(|q| q.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
            .unwrap_or("HIGH");
        let answer = self.get(
            format!("videos/{}/playbackinfo", numeric(id)?),
            vec![
                ("videoquality", quality.to_string()),
                ("playbackmode", "STREAM".into()),
                ("assetpresentation", "FULL".into()),
            ],
        )?;
        Some(stream_info(&answer))
    }

    fn notify(&self, plugin: Option<&str>, level: NotifyLevel, message: &str) {
        self.push(HostRequest::Notify {
            plugin: plugin.map(str::to_string),
            level,
            message: message.to_string(),
        });
    }

    fn open_url(&self, url: &str) {
        self.push(HostRequest::OpenUrl(url.to_string()));
    }

    fn clipboard_write(&self, text: &str) {
        self.note_clipboard(text);
        self.push(HostRequest::Clipboard(text.to_string()));
    }

    fn clipboard_read(&self) -> Option<String> {
        self.clipboard
            .lock()
            .unwrap_or_else(|l| l.into_inner())
            .clone()
    }

    /// The system's own open or save dialog. `TIDALFAST_PLUGIN_DIALOG_PATH`
    /// answers it without one (automated checks of the app must not open
    /// windows on a screen).
    fn file_dialog(
        &self,
        plugin: Option<&str>,
        request: &crate::luna::FileDialogRequest,
    ) -> Option<Vec<std::path::PathBuf>> {
        if let Some(answer) = std::env::var_os("TIDALFAST_PLUGIN_DIALOG_PATH") {
            return Some(vec![answer.into()]);
        }
        log::info!("Luna plugin {} opened a file dialog", plugin.unwrap_or("?"));
        let mut dialog = rfd::FileDialog::new();
        if let Some(title) = &request.title {
            dialog = dialog.set_title(title);
        }
        if let Some(start) = &request.default_path {
            let (folder, file_name) = resolve_dialog_default_path(request.save, start);
            if let Some(folder) = folder {
                dialog = dialog.set_directory(folder);
            }
            if let Some(name) = file_name {
                dialog = dialog.set_file_name(name);
            }
        }
        for (name, extensions) in sanitize_dialog_filters(&request.filters) {
            let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
            dialog = dialog.add_filter(&name, &extensions);
        }
        if request.save {
            dialog.save_file().map(|path| vec![path])
        } else if request.directory {
            dialog.pick_folder().map(|path| vec![path])
        } else if request.multiple {
            dialog.pick_files()
        } else {
            dialog.pick_file().map(|path| vec![path])
        }
    }

    /// The sign-in, for a plugin the user allowed to have it (the runtime
    /// checked): the current token, refreshed first when it is about to
    /// expire, so the plugin never gets a stale one. Never logged. The
    /// off-screen Luna demo hands a made-up token instead.
    fn credentials(&self, _plugin: Option<&str>) -> Option<Value> {
        if luna_demo() {
            return Some(json!({
                "clientId": "tidalfast-demo",
                "token": DEMO_TOKEN,
                "expires": 4_102_444_800_000_u64,
                "userId": "1",
                "grantedScopes": ["r_usr", "w_usr"],
                "requestedScopes": ["r_usr", "w_usr"],
            }));
        }
        let tidal = self.tidal.as_ref()?;
        tidal.block_on(|client| async move {
            let tokens = client.tokens()?;
            let token = tokens
                .access_token(None)
                .await
                .map_err(|_| crate::api::client::ApiError::NotSignedIn)?;
            let client_id = tokens.client_id().await;
            let grant = tokens.snapshot().await;
            let scopes: Vec<&str> = grant.scope.split_whitespace().collect();
            Ok(json!({
                "clientId": client_id,
                "token": token,
                // Milliseconds, as TIDAL's auth SDK keeps it.
                "expires": grant.expires_at.saturating_mul(1000),
                "userId": tokens.user_id().to_string(),
                "grantedScopes": scopes,
                "requestedScopes": scopes,
            }))
        })
    }

    /// A track's unencrypted stream for a plugin the user allowed to save
    /// TIDAL audio (the runtime checked), or for a stream a plugin only
    /// throws away (a CDN warm-up), which the runtime reads and drops
    /// itself. The stream is the one the app
    /// would play: TIDAL's answer is refused when it is protected (DRM,
    /// Dolby Atmos), and nothing is decrypted. The off-screen Luna demo
    /// hands a second of made-up silence instead.
    fn audio_source(
        &self,
        _plugin: Option<&str>,
        track_id: &str,
        quality: Option<&str>,
    ) -> Result<crate::luna::AudioSource, String> {
        let id = numeric(track_id)
            .ok_or_else(|| format!("not a track id: {track_id}"))?
            .to_string();
        if luna_demo() {
            return Ok(crate::luna::AudioSource {
                mime: "audio/wav".into(),
                codec: "pcm".into(),
                extension: "wav".into(),
                parts: crate::luna::AudioParts::Bytes(demo_silence()),
            });
        }
        let quality = quality
            .and_then(crate::tidal_engine::Quality::from_api)
            .unwrap_or_default();
        let tidal = self.tidal.as_ref().ok_or("TIDAL is not signed in")?;
        self.tidal_pace.wait();
        let info = tidal
            .block_on(|client| async move { client.playback_info(&id, quality).await })
            .ok_or("TIDAL did not give an unprotected stream for this song")?;
        if info.urls.is_empty() {
            return Err("TIDAL did not give a stream for this song".into());
        }
        let extension = if info.mime.contains("flac") && !info.mime.contains("mp4") {
            "flac"
        } else if info.mime.contains("mp4") {
            "m4a"
        } else {
            "bin"
        };
        Ok(crate::luna::AudioSource {
            mime: info.mime,
            codec: info.codec,
            extension: extension.into(),
            parts: crate::luna::AudioParts::Urls(info.urls),
        })
    }

    fn account_write(&self, plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
        let NetRequest::Fetch { method, url, .. } = request else {
            return NetVerdict::Deny("plugins cannot change the account here".into());
        };
        // The same check as the one that asked: only playlists and favourites.
        let allowed = account_api(url)
            .is_some_and(|(api, path, _)| write_kind_for(api, method, &path).is_some());
        if !allowed {
            return NetVerdict::Deny("plugins cannot change the account here".into());
        }
        self.account_call(plugin, request, "wrote")
    }

    /// A call to TIDAL's openapi the user allowed this plugin (the runtime
    /// checked), made with the app's session: the token stays here, and
    /// TIDAL's answer goes back as it came.
    fn open_api_call(&self, plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
        let NetRequest::Fetch {
            method,
            url,
            headers,
            body,
        } = request
        else {
            return NetVerdict::Deny("not a request".into());
        };
        // Home's feed lives on TIDAL's own API, as the v1 reads do.
        if method.eq_ignore_ascii_case("GET") && tidal_v2_home_feed(url).is_some() {
            return self.account_call(plugin, request, "read");
        }
        let Some(target) = open_api_target(url).filter(|t| open_api_open(method, t)) else {
            return NetVerdict::Deny(OPEN_API_REFUSED.into());
        };
        let body = match body.as_deref().map(std::str::from_utf8) {
            Some(Ok(text)) => Some(text.to_string()),
            Some(Err(_)) => return NetVerdict::Deny("TIDAL's API takes JSON".into()),
            None => None,
        };
        let path = target.split('?').next().unwrap_or_default().to_string();
        let method = method.to_ascii_uppercase();
        let sent = (method.clone(), target, open_api_headers(headers), body);
        let answer = self.tidal.as_ref().and_then(|tidal| {
            self.tidal_pace.wait();
            tidal.block_on(move |client| async move {
                let (method, target, headers, body) = sent;
                client.open_api_call(&method, &target, headers, body).await
            })
        });
        // The path only: a query can carry what the plugin searched for.
        log::info!(
            "Luna plugin {} called {method} openapi/{path} through the app: {}",
            plugin.unwrap_or("?"),
            match &answer {
                Some((status, ..)) => status.to_string(),
                None => "no answer".into(),
            }
        );
        let Some((status, body, etag)) = answer else {
            return NetVerdict::Respond {
                status: 503,
                headers: Vec::new(),
                body: Vec::new(),
            };
        };
        if method != "GET"
            && (200..300).contains(&status)
            && let Some(changed) = open_api_playlist_changed(&path)
        {
            self.push(HostRequest::PlaylistChanged(changed));
        }
        let mut headers = vec![(
            "Content-Type".to_string(),
            "application/vnd.api+json".to_string(),
        )];
        if let Some(etag) = etag {
            headers.push(("ETag".into(), etag));
        }
        NetVerdict::Respond {
            status,
            headers,
            body: body.into_bytes(),
        }
    }

    /// A read of a playback answer as the account: the app makes it with
    /// its session, and only a plugin the user allowed to save audio (the
    /// runtime checked) sees more than the format. When `whole` is true and
    /// TIDAL answers a desktop `playbackinfo` request with an unencrypted
    /// progressive `audio/mp4` BTS stream (as PKCE and Device sign-in clients
    /// receive), the progressive MP4 is packaged into in-memory CMAF DASH
    /// segments so plugins expecting TIDAL Desktop's `application/dash+xml`
    /// stream work identically.
    fn stream_read(&self, plugin: Option<&str>, request: &NetRequest, whole: bool) -> NetVerdict {
        if let NetRequest::Fetch { url, .. } = request
            && let Some((token, file)) = synth_dash_path(url)
        {
            return self
                .dash_cache
                .lock()
                .unwrap_or_else(|l| l.into_inner())
                .serve(&token, &file, plugin, whole);
        }
        match self.account_call(plugin, request, "read") {
            NetVerdict::Respond {
                status,
                headers,
                body,
            } if !whole && !body.is_empty() => NetVerdict::Respond {
                status,
                headers,
                body: serde_json::from_slice(&body)
                    .map_or_else(|_| json!({}), |answer| stream_info(&answer))
                    .to_string()
                    .into_bytes(),
            },
            NetVerdict::Respond {
                status: 200,
                headers,
                body,
            } if whole && !body.is_empty() && is_desktop_playbackinfo(request) => {
                let body = self.maybe_bts_mp4_to_dash(plugin, &body).unwrap_or(body);
                NetVerdict::Respond {
                    status: 200,
                    headers,
                    body,
                }
            }
            answer => answer,
        }
    }

    /// The runtime's state or the plugins' overlay changed: the window
    /// paints it (the frame reads both as it starts), now or, in the
    /// background, with its next pass ([`AppHost::change_delay`]).
    fn changed(&self) {
        if let Some(urgent) = crate::luna::urgent_change_override() {
            self.urgent_prompts
                .store(urgent, std::sync::atomic::Ordering::Release);
        }
        self.wake_for_change(false);
    }

    fn boxes_changed(&self) {
        self.wake_for_change(true);
    }

    fn frame_changed(&self) {
        let Some(delay) = self.frame_wake_delay(std::time::Instant::now()) else {
            return;
        };
        if let Some(waker) = &self.waker {
            // A non-zero sub-frame delay paints immediately (egui subtracts
            // `predicted_frame_time`) without scheduling a redundant second
            // settle frame on every canvas/video swap.
            waker.wake_after(delay.max(std::time::Duration::from_micros(1)));
        }
    }

    /// Plugins may reach the network (that is what the permissions on the
    /// Plugins page say), but never TIDAL's sign-in and token endpoints;
    /// a plugin sees the account's token only through `credentials()`, after
    /// the user allowed it.
    fn outbound(&self, plugin: Option<&str>, request: &NetRequest) -> NetVerdict {
        match request {
            NetRequest::Fetch { url, .. } if denied_url(url).is_some() => {
                log::warn!(
                    "refused a request from Luna plugin {} to {url}",
                    plugin.unwrap_or("?")
                );
                NetVerdict::Deny(denied_url(url).unwrap_or_default().into())
            }
            // TIDAL's official API as the account: only for a plugin the user
            // allowed (the runtime asks; see luna/permits.rs).
            NetRequest::Fetch {
                method,
                url,
                headers,
                ..
            } if account_request(headers) && open_api_target(url).is_some() => {
                if open_api_target(url).is_some_and(|t| open_api_open(method, &t)) {
                    NetVerdict::AskOpenApi
                } else {
                    NetVerdict::Deny(OPEN_API_REFUSED.into())
                }
            }
            // Home's feed, the same permission: the app reads it for the plugin.
            // Every decoded `/v2/home/...` path is handled here so trailing-slash,
            // percent-encoded, or other sub-route variants never fall through to
            // `account_api`.
            NetRequest::Fetch {
                method,
                url,
                headers,
                ..
            } if account_request(headers) && tidal_v2_is_home(url) => {
                if method.eq_ignore_ascii_case("GET") && tidal_v2_home_feed(url).is_some() {
                    NetVerdict::AskOpenApi
                } else {
                    NetVerdict::Deny("plugins can only read TIDAL's Home feed".into())
                }
            }
            NetRequest::Fetch {
                method,
                url,
                headers,
                ..
            } if account_request(headers) && account_api(url).is_some() => {
                let (api, path) = account_api(url)
                    .map(|(api, path, _)| (api, path))
                    .unwrap_or((Api::V1, String::new()));
                if !method.eq_ignore_ascii_case("GET") {
                    // Playlists and favourites, after the user said yes to
                    // this plugin (the runtime asks; see luna/writes.rs).
                    return match write_kind_for(api, method, &path) {
                        Some(what) => NetVerdict::Ask(what.into()),
                        None => NetVerdict::Deny(
                            "plugins can read the account through TIDAL's API, and change its playlists and favourites, nothing else".into(),
                        ),
                    };
                }
                if api == Api::V2 && !tidal_v2_read_allowed(&path) {
                    return NetVerdict::Deny(
                        "this TIDAL endpoint is not available to plugins through the account session"
                            .into(),
                    );
                }
                if stream_path(&path) {
                    return NetVerdict::ReadStream;
                }
                self.account_call(plugin, request, "read")
            }
            NetRequest::Fetch { url, headers, .. }
                if account_request(headers) && is_tidal_host(url) =>
            {
                NetVerdict::Deny(
                    "this TIDAL endpoint is not available to plugins through the account session"
                        .into(),
                )
            }
            NetRequest::Fetch { method, url, .. } if synth_dash_path(url).is_some() => {
                if method.eq_ignore_ascii_case("GET") {
                    NetVerdict::ReadStream
                } else {
                    NetVerdict::Deny("synthetic DASH segments are read-only".into())
                }
            }
            NetRequest::Fetch { .. } => NetVerdict::Allow,
            NetRequest::Tcp { host, .. } => {
                let host = host.trim_end_matches('.').to_ascii_lowercase();
                if host == "auth.tidal.com" || host == "login.tidal.com" {
                    NetVerdict::Deny("TIDAL sign-in endpoints are not available to plugins".into())
                } else {
                    NetVerdict::Allow
                }
            }
            // The off-screen Luna demo (`TIDALFAST_DEMO_LUNA`) plays made-up
            // songs: it never reaches the Discord running on this computer.
            NetRequest::Ipc { .. } if luna_demo() => {
                NetVerdict::Deny("the Luna demo does not reach other apps".into())
            }
            NetRequest::Ipc { .. } | NetRequest::Listen { .. } => NetVerdict::Allow,
        }
    }
}

impl AppHost {
    /// A v1 call a plugin made as the account, made by the app with its own
    /// session and answered as TIDAL answered it.
    fn account_call(&self, plugin: Option<&str>, request: &NetRequest, did: &str) -> NetVerdict {
        let NetRequest::Fetch {
            method,
            url,
            headers,
            body,
        } = request
        else {
            return NetVerdict::Deny("not a request".into());
        };
        let (api, path, query) = account_api(url).unwrap_or((Api::V1, String::new(), Vec::new()));
        // The off-screen Luna demo has no TIDAL: a search finds its songs.
        #[cfg(feature = "demo")]
        if luna_demo() && path == "search" && method.eq_ignore_ascii_case("GET") {
            let phrase = query
                .iter()
                .find(|(k, _)| k == "query")
                .map_or("", |(_, v)| v.as_str());
            return NetVerdict::Respond {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: crate::demo::search_json(phrase).to_string().into_bytes(),
            };
        }
        let shown = path.clone();
        let method = method.to_ascii_uppercase();
        let form: Vec<(String, String)> = body
            .as_deref()
            .map(|b| url::form_urlencoded::parse(b).into_owned().collect())
            .unwrap_or_default();
        let if_none_match = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("if-none-match"))
            .and_then(|(_, v)| v.as_str())
            .map(str::to_string);
        let dedup_key = (self.tidal.is_some()
            && method == "GET"
            && if_none_match.is_none()
            && is_dedup_track_path(&shown))
        .then(|| {
            let mut key = format!("{}/{}", if api == Api::V1 { "v1" } else { "v2" }, shown);
            if !query.is_empty() {
                let mut pairs: Vec<(&str, &str)> = query
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                pairs.sort_unstable();
                key.push('?');
                for (i, (k, v)) in pairs.into_iter().enumerate() {
                    if i > 0 {
                        key.push('&');
                    }
                    key.push_str(k);
                    key.push('=');
                    key.push_str(v);
                }
            }
            key
        });
        let exec = || {
            let verb = method.clone();
            let answer = self.tidal.as_ref().and_then(|tidal| {
                self.tidal_pace.wait();
                tidal.block_on(move |client| async move {
                    let query: Vec<(&str, String)> =
                        query.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                    match api {
                        Api::V1 => {
                            client
                                .v1_call(&verb, &path, &query, &form, if_none_match)
                                .await
                        }
                        Api::V2 => {
                            client
                                .v2_call(&verb, &path, &query, &form, if_none_match)
                                .await
                        }
                    }
                })
            });
            let log_route = redact_user_path_for_log(&shown);
            log::info!(
                "Luna plugin {} {did} {method} {}/{log_route} through the app: {}",
                plugin.unwrap_or("?"),
                if api == Api::V1 { "v1" } else { "v2" },
                match &answer {
                    Some((status, ..)) => status.to_string(),
                    None => "no answer".into(),
                }
            );
            match answer {
                Some((status, body, etag)) => {
                    // A change to the folders changes the account's list.
                    let changed = match api {
                        Api::V1 => playlist_changed(&shown),
                        Api::V2 if shown.starts_with("my-collection/") => Some(None),
                        Api::V2 => None,
                    };
                    if method != "GET"
                        && (200..300).contains(&status)
                        && let Some(changed) = changed
                    {
                        self.push(HostRequest::PlaylistChanged(changed));
                    }
                    let mut headers =
                        vec![("Content-Type".to_string(), "application/json".to_string())];
                    if let Some(etag) = etag {
                        headers.push(("ETag".into(), etag));
                    }
                    NetVerdict::Respond {
                        status,
                        headers,
                        body: body.into_bytes(),
                    }
                }
                None => NetVerdict::Respond {
                    status: 503,
                    headers: Vec::new(),
                    body: Vec::new(),
                },
            }
        };
        if let Some(key) = dedup_key {
            self.inflight_account.run(key, exec)
        } else {
            exec()
        }
    }

    /// Converts an unencrypted progressive `audio/mp4` (`mp4a.*`) BTS
    /// `playbackinfo` answer into a static CMAF `application/dash+xml` answer
    /// backed by [`AppHost::dash_cache`]. Returns `None` for FLAC, encrypted
    /// streams, existing DASH manifests, or any download/parse error so the
    /// caller falls back to TIDAL's original response unchanged.
    fn maybe_bts_mp4_to_dash(&self, plugin: Option<&str>, body: &[u8]) -> Option<Vec<u8>> {
        use base64::Engine as _;
        let plugin_name = plugin?;
        let mut answer: Value = serde_json::from_slice(body).ok()?;
        if answer.get("manifestMimeType").and_then(Value::as_str)
            != Some("application/vnd.tidal.bts")
        {
            return None;
        }
        let manifest_b64 = answer.get("manifest").and_then(Value::as_str)?;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(manifest_b64.trim())
            .ok()?;
        let bts: Value = serde_json::from_slice(&decoded).ok()?;
        if bts
            .get("encryptionType")
            .and_then(Value::as_str)
            .is_some_and(|e| !e.eq_ignore_ascii_case("NONE"))
        {
            return None;
        }
        if !bts
            .get("mimeType")
            .and_then(Value::as_str)
            .is_some_and(is_audio_mp4_mime)
        {
            return None;
        }
        let codecs = bts.get("codecs").and_then(Value::as_str)?;
        if !codecs.to_ascii_lowercase().starts_with("mp4a") {
            return None;
        }
        let url = bts
            .get("urls")
            .and_then(Value::as_array)?
            .first()?
            .as_str()?
            .to_string();
        let allowed_url = url.starts_with("https://")
            || ((cfg!(test) || luna_demo())
                && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:")));
        if !allowed_url {
            return None;
        }
        let tidal = self.tidal.as_ref()?;
        let fetch_once = || {
            let url_for_fetch = url.clone();
            tidal
                .block_on(move |client| async move {
                    Ok::<_, crate::api::client::ApiError>(
                        client
                            .fetch_stream_bytes(
                                &url_for_fetch,
                                crate::luna::mp4::MAX_FRAGMENT_INPUT_BYTES,
                            )
                            .await,
                    )
                })
                .flatten()
        };
        let Some(mp4_bytes) = fetch_once().or_else(|| {
            log::warn!(
                "Luna BTS-to-DASH fetch failed once for {plugin_name}; retrying stream download"
            );
            fetch_once()
        }) else {
            log::warn!(
                "Luna BTS-to-DASH skipped for {plugin_name}: failed to download progressive audio/mp4 stream after retry"
            );
            return None;
        };
        let fragmented = match crate::luna::mp4::fragment_mp4(&mp4_bytes, 4) {
            Ok(f) => f,
            Err(err) => {
                log::warn!("Luna BTS-to-DASH fragmentation skipped for {plugin_name}: {err}");
                return None;
            }
        };
        let codecs_owned = codecs.to_string();
        let mpd_init = |tok: &str| format!("{SYNTH_DASH_ORIGIN}{tok}/init.mp4");
        let mpd_media = |tok: &str| format!("{SYNTH_DASH_ORIGIN}{tok}/seg-$Number$.m4s");
        let (token, mpd) = {
            let mut cache = self.dash_cache.lock().unwrap_or_else(|l| l.into_inner());
            let token = cache.insert(plugin_name.to_string(), fragmented);
            let mpd = cache.entries.back().map(|(_, e)| {
                e.data
                    .mpd_xml(&mpd_init(&token), &mpd_media(&token), Some(&codecs_owned))
            })?;
            (token, mpd)
        };
        log::info!(
            "Luna plugin {plugin_name}: synthesised CMAF DASH ({}) for progressive audio/mp4 playbackinfo",
            &token[..8]
        );
        answer["manifestMimeType"] = json!("application/dash+xml");
        answer["manifest"] = json!(base64::engine::general_purpose::STANDARD.encode(mpd));
        Some(answer.to_string().into_bytes())
    }
}

fn is_audio_mp4_mime(mime: &str) -> bool {
    mime.split(';')
        .next()
        .map(str::trim)
        .is_some_and(|m| m.eq_ignore_ascii_case("audio/mp4"))
}

fn is_desktop_playbackinfo(request: &NetRequest) -> bool {
    let NetRequest::Fetch { method, url, .. } = request else {
        return false;
    };
    if !method.eq_ignore_ascii_case("GET") {
        return false;
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    matches!(
        parsed.host_str(),
        Some("desktop.tidal.com" | "api.tidal.com" | "listen.tidal.com")
    ) && account_api(url).is_some_and(|(_, path, _)| stream_path(&path))
}

/// Which playlist a write to this v1 path changed: `Some(Some(id))` one
/// playlist, `Some(None)` the account's list of them, `None` neither.
/// Masks the user-id path segment in `users/<id>/...` before writing an API
/// route to the application log so account IDs are never written in cleartext.
fn redact_user_path_for_log(path: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    if let [first, id, ..] = parts.as_mut_slice()
        && first.eq_ignore_ascii_case("users")
        && !id.is_empty()
    {
        *id = "<user>";
    }
    parts.join("/")
}

fn playlist_changed(path: &str) -> Option<Option<String>> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["playlists", id, ..] if !id.is_empty() => Some(Some((*id).to_string())),
        ["users", id, "playlists", ..] if !id.is_empty() => Some(None),
        _ => None,
    }
}

/// What a plugin's write to the account does, when it is one of the few the
/// app lets a plugin make: the playlists and favourites of the signed-in
/// account (`playlists/...`, `users/{id}/playlists`, `users/{id}/favorites/...`).
/// Nothing else (sessions, the profile, subscription, clients) is open.
fn write_kind(method: &str, path: &str) -> Option<&'static str> {
    if !matches!(
        method.to_ascii_uppercase().as_str(),
        "POST" | "PUT" | "DELETE" | "PATCH"
    ) {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["playlists", id, ..] if !id.is_empty() => Some("change a playlist"),
        ["users", id, "playlists", ..] if !id.is_empty() => Some("create or change a playlist"),
        ["users", id, "favorites", ..] if !id.is_empty() => Some("change your favourites"),
        // The account's playlist folders (v2): make, rename, move or
        // remove a folder or playlist in them.
        [
            "my-collection",
            "playlists",
            "folders",
            "create-folder" | "create-playlist" | "add-favorites" | "rename" | "move" | "remove",
        ] => Some("change your playlists and folders"),
        _ => None,
    }
}

/// A plugin request carrying the headers `TidalApi.getAuthHeaders()` gives
/// plugins (`Bearer tidalfast-account`): it means the signed-in account.
fn account_request(headers: &serde_json::Map<String, Value>) -> bool {
    headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("authorization") && v.as_str() == Some("Bearer tidalfast-account")
    })
}

/// The v1 path and query of a TIDAL API address plugins use
/// (`https://desktop.tidal.com/v1/users/1/favorites/tracks?limit=1`); the
/// country code comes from the account.
fn tidal_v1(url: &str) -> Option<(String, Vec<(String, String)>)> {
    tidal_path(url, "/v1/")
}

/// The path (under `my-collection/`) and query of a call to the account's
/// playlist folders (`https://api.tidal.com/v2/my-collection/playlists/folders?folderId=root`),
/// which TIDAL's own app makes in v2 (star-ratings' Rated folder).
#[cfg(test)]
fn tidal_v2_collection(url: &str) -> Option<(String, Vec<(String, String)>)> {
    tidal_path(url, "/v2/").filter(|(path, _)| path.starts_with("my-collection/"))
}

/// Validates a single non-empty path segment for `/v2/home/pages/<section>/view-all`,
/// rejecting dot-segments and percent-encoded path traversal.
fn safe_home_segment(seg: &str) -> bool {
    if seg.is_empty() || seg == "." || seg == ".." {
        return false;
    }
    let decoded = percent_encoding::percent_decode_str(seg).decode_utf8_lossy();
    !decoded.is_empty()
        && decoded != "."
        && decoded != ".."
        && !decoded.contains("..")
        && !decoded.contains('/')
        && !decoded.contains('\\')
        && !decoded.contains(';')
        && decoded
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// The path and query of a read of one of Home's feeds or page view-all
/// sections (`https://api.tidal.com/v2/home/feed/static?...`,
/// `https://api.tidal.com/v2/home/pages/<section>/view-all?...`), which the
/// permission for TIDAL's official API opens.
fn tidal_v2_home_feed(url: &str) -> Option<(String, Vec<(String, String)>)> {
    tidal_path(url, "/v2/").filter(|(path, _)| {
        match path.split('/').collect::<Vec<_>>().as_slice() {
            ["home", "feed", name] => {
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())
            }
            ["home", "pages", section, "view-all"] => safe_home_segment(section),
            _ => false,
        }
    })
}

/// Like [`write_kind`], scoped to the matching TIDAL API version so v2
/// writes stay restricted to playlist folder operations and favourite mixes.
fn write_kind_for(api: Api, method: &str, path: &str) -> Option<&'static str> {
    match api {
        Api::V1 => {
            if path.starts_with("my-collection/") || path.starts_with("favorites/mixes/") {
                return None;
            }
            write_kind(method, path)
        }
        Api::V2 => {
            if path.starts_with("my-collection/") {
                return write_kind(method, path);
            }
            if method.eq_ignore_ascii_case("PUT")
                && matches!(path, "favorites/mixes/add" | "favorites/mixes/remove")
            {
                return Some("change your favourites");
            }
            None
        }
    }
}

/// True if `url` targets TIDAL's own domain (`*.tidal.com`).
fn is_tidal_host(url: &str) -> bool {
    url::Url::parse(url).ok().is_some_and(|u| {
        u.host_str().is_some_and(|h| {
            let h = h.trim_end_matches('.').to_ascii_lowercase();
            h == "tidal.com" || h.ends_with(".tidal.com")
        })
    })
}

/// Resolves `(directory, file_name)` for an `rfd::FileDialog` from a plugin's
/// `default_path`. For save dialogs, a bare filename (no path separator or
/// drive/colon prefix) is treated strictly as a file name and never redirects
/// the dialog directory even if a matching subdirectory exists in CWD.
fn resolve_dialog_default_path(
    save: bool,
    raw: &str,
) -> (Option<&std::path::Path>, Option<String>) {
    let has_dir_sep = raw.contains('/') || raw.contains('\\') || raw.contains(':');
    if save && !has_dir_sep {
        let name = raw.trim();
        if name.is_empty() || name == "." || name == ".." {
            return (None, None);
        }
        return (None, Some(name.to_string()));
    }
    let start = std::path::Path::new(raw);
    if start.is_dir() {
        (Some(start), None)
    } else {
        let folder = start
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && p.is_dir());
        let name = save
            .then(|| start.file_name().map(|n| n.to_string_lossy().into_owned()))
            .flatten();
        (folder, name)
    }
}

/// True for any TIDAL `/v2/` path whose decoded first non-empty path word is
/// `"home"`, so all `/v2/home/...` variants stay inside the Home gate and
/// never fall through to `account_api`.
fn tidal_v2_is_home(url: &str) -> bool {
    tidal_v2(url).is_some_and(|(path, _)| {
        path_words(&path)
            .into_iter()
            .find(|word| !word.is_empty())
            .is_some_and(|word| word == "home")
    })
}

/// Read-only TIDAL `/v2/` top-level prefixes plugins may read through the
/// app's session without an interactive prompt.
const V2_READ_ALLOWLIST: &[&str] = &[
    "my-collection",
    "playlists",
    "tracks",
    "albums",
    "artists",
    "videos",
    "mixes",
    "search",
    "suggestions",
    "favorites",
    "profiles",
    "user-playlists",
    "recommendations",
    "artist",
    "album",
    "pages",
];

fn tidal_v2_read_allowed(path: &str) -> bool {
    let first = path.split('/').next().unwrap_or_default();
    V2_READ_ALLOWLIST.contains(&first)
}

/// Any TIDAL v2 path on `api|desktop|listen.tidal.com/v2/*`.
fn tidal_v2(url: &str) -> Option<(String, Vec<(String, String)>)> {
    tidal_path(url, "/v2/")
}

/// Which API a plugin's call to the account goes to, its path and query.
fn account_api(url: &str) -> Option<(Api, String, Query)> {
    tidal_v1(url)
        .map(|(path, query)| (Api::V1, path, query))
        .or_else(|| tidal_v2(url).map(|(path, query)| (Api::V2, path, query)))
}

/// A path as a server reads it: decoded, in one case, cut at its separators.
fn path_words(path: &str) -> Vec<String> {
    percent_encoding::percent_decode_str(path)
        .decode_utf8_lossy()
        .to_ascii_lowercase()
        .split(['/', ';'])
        .map(str::to_string)
        .collect()
}

/// Whether a call under TIDAL's v1/v2 reads a song's or video's playback answer
/// (`tracks/{id}/playbackinfo`, `videos/{id}/urlpostpaywall`, `trackmanifests`,
/// `videomanifests`, ...), however it is spelled.
fn stream_path(path: &str) -> bool {
    path_words(path).iter().any(|word| {
        [
            "playbackinfo",
            "urlpostpaywall",
            "streamurl",
            "offlineurl",
            "trackmanifests",
            "videomanifests",
        ]
        .iter()
        .any(|name| word.contains(name))
    })
}

/// What any plugin may read of a playback answer. A list of what is open
/// rather than of what is not: a field TIDAL adds stays closed.
const STREAM_INFO_FIELDS: [&str; 20] = [
    "trackId",
    "videoId",
    "assetPresentation",
    "audioMode",
    "audioQuality",
    "videoQuality",
    "soundQuality",
    "streamType",
    "manifestMimeType",
    "bitDepth",
    "sampleRate",
    "codec",
    "codecs",
    "albumReplayGain",
    "albumPeakAmplitude",
    "trackReplayGain",
    "trackPeakAmplitude",
    "status",
    "subStatus",
    "userMessage",
];

/// A playback answer as any plugin reads it: the format, never the stream.
/// What the manifest says about the codec and bit rate is kept (as `stream`);
/// its addresses and keys never leave.
fn stream_info(answer: &Value) -> Value {
    let mut info: serde_json::Map<String, Value> = STREAM_INFO_FIELDS
        .iter()
        .filter_map(|field| Some(((*field).to_string(), answer.get(*field)?.clone())))
        .collect();
    if let Some(manifest) = answer.get("manifest").and_then(Value::as_str) {
        info.insert("stream".into(), stream_summary(manifest));
    }
    Value::Object(info)
}

/// Why a plugin's call to openapi as the account is refused.
const OPEN_API_REFUSED: &str = "TIDAL's streams stay behind the save-audio permission, and plugins use TIDAL's API with GET, POST, PATCH, PUT and DELETE only";

/// Returns true if `path` contains literal or percent-encoded `..` traversal
/// (including mixed-case `%2e%2e`, `.%2e`, `%2e.`, or double-encoded `%252e%252e`).
fn has_dotdot_path(path: &str) -> bool {
    let cleaned: std::borrow::Cow<'_, str> =
        if path.bytes().any(|b| matches!(b, b'\t' | b'\r' | b'\n')) {
            std::borrow::Cow::Owned(
                path.chars()
                    .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
                    .collect(),
            )
        } else {
            std::borrow::Cow::Borrowed(path)
        };
    if cleaned.contains("..") {
        return true;
    }
    let decoded = percent_encoding::percent_decode_str(&cleaned).decode_utf8_lossy();
    decoded.contains("..")
        || (decoded.contains('%')
            && percent_encoding::percent_decode_str(&decoded)
                .decode_utf8_lossy()
                .contains(".."))
}

/// The raw path slice of `url` before `?query` / `#fragment`, used to catch
/// dot-segment traversals (`%2e%2e`) before `url::Url::parse` normalizes them.
fn raw_url_path(url: &str) -> &str {
    let without_qf = url.split(['?', '#']).next().unwrap_or(url);
    let Some((_, after_scheme)) = without_qf.split_once("://") else {
        return "";
    };
    after_scheme
        .find(['/', '\\'])
        .map_or("", |idx| &after_scheme[idx..])
}

/// What follows `/v2/` in a call to TIDAL's openapi, query included: only
/// `https://openapi.tidal.com/v2/...`, on its own port, whatever else the
/// address names. The app's session goes nowhere else.
fn open_api_target(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "https"
        || parsed.host_str()? != "openapi.tidal.com"
        || parsed.port().is_some()
    {
        return None;
    }
    let path = parsed.path().strip_prefix("/v2/")?;
    if path.is_empty() || has_dotdot_path(path) || has_dotdot_path(raw_url_path(url)) {
        return None;
    }
    Some(match parsed.query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_string(),
    })
}

/// Whether a plugin allowed TIDAL's openapi may make this call. Streams are
/// the one thing left out: a plugin gets TIDAL's audio only through the
/// save-audio permission, which never shows it a stream's address.
fn open_api_open(method: &str, target: &str) -> bool {
    matches!(
        method.to_ascii_uppercase().as_str(),
        "GET" | "HEAD" | "POST" | "PATCH" | "PUT" | "DELETE"
    ) && !open_api_names_a_manifest(target)
}

/// Whether an openapi call reaches a stream's manifest, however it is
/// spelled: in its path, or asked along by `include`.
fn open_api_names_a_manifest(target: &str) -> bool {
    let manifest = |word: &str| matches!(word, "trackmanifests" | "videomanifests");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    path_words(path).iter().any(|word| manifest(word))
        || url::form_urlencoded::parse(query.as_bytes()).any(|(name, value)| {
            name.eq_ignore_ascii_case("include")
                && value.to_ascii_lowercase().split([',', '.']).any(manifest)
        })
}

/// The plugin's headers TIDAL reads on an openapi call. The placeholder
/// sign-in and everything else stay behind; the body's type is the app's,
/// and `Accept` defaults to `application/vnd.api+json` when omitted.
fn open_api_headers(headers: &serde_json::Map<String, Value>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = headers
        .iter()
        .filter(|(k, _)| {
            ["accept", "idempotency-key", "if-match", "if-none-match"]
                .iter()
                .any(|name| k.eq_ignore_ascii_case(name))
        })
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect();
    if !out.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept")) {
        out.push(("Accept".to_string(), "application/vnd.api+json".to_string()));
    }
    out
}

/// Which playlist an openapi write changed, as [`playlist_changed`] says it
/// for v1: `playlists` makes one, `playlists/{id}...` changes that one.
fn open_api_playlist_changed(path: &str) -> Option<Option<String>> {
    match path.split('/').collect::<Vec<_>>().as_slice() {
        ["playlists"] => Some(None),
        ["playlists", id, ..] if !id.is_empty() => Some(Some((*id).to_string())),
        _ => None,
    }
}

/// A call's query, `(name, value)` in order.
type Query = Vec<(String, String)>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Api {
    V1,
    V2,
}

fn tidal_path(url: &str, version: &str) -> Option<(String, Vec<(String, String)>)> {
    let parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "https"
        || !matches!(
            parsed.host_str()?,
            "desktop.tidal.com" | "api.tidal.com" | "listen.tidal.com"
        )
    {
        return None;
    }
    let path = parsed.path().strip_prefix(version)?.to_string();
    if path.is_empty() || has_dotdot_path(&path) || has_dotdot_path(raw_url_path(url)) {
        return None;
    }
    let query = parsed
        .query_pairs()
        .filter(|(k, _)| k != "countryCode")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    Some((path, query))
}

/// Demo builds running Luna off-screen with `TIDALFAST_DEMO_LUNA`.
/// The made-up token the off-screen Luna demo hands a plugin allowed the
/// TIDAL sign-in: nothing real ever leaves in a demo.
pub const DEMO_TOKEN: &str = "demo-token-not-a-real-tidal-sign-in";

/// One second of 8 kHz mono silence as a WAV file: the demo's TIDAL audio.
fn demo_silence() -> Vec<u8> {
    let data = vec![0u8; 16_000];
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&8000u32.to_le_bytes());
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

/// TIDAL's lyrics answer, in the off-screen Luna demo, with the demo's
/// words.
#[cfg(feature = "demo")]
fn demo_lyrics(id: &str) -> Value {
    let lyrics = crate::demo::sample_lyrics();
    let plain: Vec<&str> = lyrics.lines.iter().map(|l| l.text.as_str()).collect();
    let subtitles: Vec<String> = lyrics
        .lines
        .iter()
        .map(|l| {
            let ms = l.at_ms.unwrap_or(0);
            format!(
                "[{:02}:{:02}.{:02}] {}",
                ms / 60_000,
                ms / 1000 % 60,
                ms % 1000 / 10,
                l.text
            )
        })
        .collect();
    serde_json::json!({
        "trackId": id,
        "lyricsProvider": "Tidalfast demo",
        "providerCommontrackId": "",
        "providerLyricsId": "",
        "lyrics": plain.join("\n"),
        "subtitles": subtitles.join("\n"),
        "isRightToLeft": false,
    })
}

fn luna_demo() -> bool {
    cfg!(feature = "demo") && std::env::var_os("TIDALFAST_DEMO_LUNA").is_some()
}

/// Why a plugin's request to `url` is refused, if it is: TIDAL's sign-in
/// and token hosts are off limits, so no plugin can mint, refresh or revoke
/// tokens for the signed-in account. The address is read the way the fetch
/// itself reads it (`url::Url`: any letter case, `\` for `/`, tabs and
/// newlines dropped, a trailing dot, percent escapes), and the whole host is
/// refused, whatever the path; the runtime asks again for every redirect.
pub fn denied_url(url: &str) -> Option<&'static str> {
    const WHY: &str = "TIDAL sign-in endpoints are not available to plugins";
    let host = match url::Url::parse(url.trim()) {
        Ok(u) => u.host_str()?.trim_end_matches('.').to_ascii_lowercase(),
        // Not an address the fetch could reach either.
        Err(_) => return None,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    matches!(host, "auth.tidal.com" | "login.tidal.com").then_some(WHY)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_manifest_gives_plugins_its_codec_and_bit_rate_never_its_address() {
        use base64::Engine as _;
        let b64 = |t: &str| base64::engine::general_purpose::STANDARD.encode(t);
        let bts = stream_summary(&b64(
            r#"{"mimeType":"audio/flac","codecs":"flac","encryptionType":"NONE","urls":["https://cdn.example/secret.flac?token=1"]}"#,
        ));
        assert_eq!(
            bts,
            json!({ "mimeType": "audio/flac", "codec": "flac", "encrypted": false })
        );
        let dash = stream_summary(&b64(
            r#"<MPD><Period><AdaptationSet mimeType="audio/mp4"><Representation id="0" codecs="mp4a.40.2" bandwidth="320000"><SegmentTemplate media="https://cdn.example/s/$Number$.mp4"/></Representation></AdaptationSet></Period></MPD>"#,
        ));
        assert_eq!(
            dash,
            json!({ "mimeType": "audio/mp4", "codec": "aac", "bitrate": 320000, "encrypted": false })
        );
        let atmos = stream_summary(&b64(
            r#"{"mimeType":"audio/mp4","codecs":"ec-3","encryptionType":"MAXIMUM","keyId":"abc","urls":["u"]}"#,
        ));
        assert_eq!(atmos["codec"], "eac3");
        assert_eq!(atmos["encrypted"], true);
        for summary in [&bts, &dash, &atmos] {
            let text = summary.to_string();
            assert!(
                !text.contains("cdn.example") && !text.contains("abc") && !text.contains("http")
            );
        }
        assert_eq!(stream_summary("not base64!")["codec"], Value::Null);
    }

    use super::*;

    #[test]
    fn token_endpoints_are_refused_and_the_rest_allowed() {
        for url in [
            "https://auth.tidal.com/v1/oauth2/token",
            "https://AUTH.tidal.com./v1/oauth2/token?x=1",
            "https://login.tidal.com/authorize?client_id=x",
            "http://user@auth.tidal.com:443/v1/oauth2/device_authorization",
            // Spellings the fetch reads as the same address.
            "HTTPS://auth.tidal.com/v1/oauth2/token",
            "https://auth.tidal.com\\v1/oauth2/token",
            "https://auth.ti\tdal.com/v1/oauth2/token",
            "https://auth.tidal.com\n/v1/oauth2/token",
            "https://auth%2Etidal.com/v1/oauth2/token",
            "https://auth.tidal.com/v1/%6Fauth2/%74oken",
            " https://login.tidal.com./oauth2/token",
        ] {
            assert!(denied_url(url).is_some(), "{url}");
        }
        for url in [
            "https://api.tidal.com/v1/tracks/1",
            "https://openapi.tidal.com/v2/tracks/1",
            "https://ws.audioscrobbler.com/2.0/",
            "https://auth.tidal.com.example.org/v1/oauth2/token",
        ] {
            assert!(denied_url(url).is_none(), "{url}");
        }
    }

    #[test]
    fn only_openapi_itself_is_called_as_the_account() {
        assert_eq!(
            open_api_target("https://openapi.tidal.com/v2/tracks?filter[id]=1,2").as_deref(),
            Some("tracks?filter[id]=1,2")
        );
        assert_eq!(
            open_api_target("https://OPENAPI.tidal.com:443/v2/playlists").as_deref(),
            Some("playlists")
        );
        for url in [
            "http://openapi.tidal.com/v2/playlists",
            "https://openapi.tidal.com:8443/v2/playlists",
            "https://openapi.tidal.com.evil.org/v2/playlists",
            "https://evil.org/v2/playlists",
            "https://evil.org#openapi.tidal.com/v2/playlists",
            "https://openapi.tidal.com@evil.org/v2/playlists",
            "https://openapi.tidal.com/v1/playlists",
            "https://openapi.tidal.com/v2/",
            "https://openapi.tidal.com/v2/%2e%2e/%2e%2e/admin",
            "https://openapi.tidal.com/v2/a/..%2f..%2fb",
            "https://openapi.tidal.com/v2/tracks/%2e%2e%2fsecret",
            "https://openapi.tidal.com/v2/tracks/%2E%2e%2Fsecret",
            "https://openapi.tidal.com/v2/tracks/.%2E%2fsecret",
            "https://openapi.tidal.com/v2/tracks/%2E%2e/playlists",
            "https://openapi.tidal.com/v2/tracks/%252e%252e/playlists",
            "not an address",
        ] {
            assert_eq!(open_api_target(url), None, "{url}");
        }
    }

    #[test]
    fn tidal_path_rejects_percent_encoded_dotdot_traversal() {
        for bad in [
            "https://api.tidal.com/v1/tracks/1/%2e%2e%2fsecret",
            "https://api.tidal.com/v1/tracks/1/%2E%2e%2Fsecret",
            "https://api.tidal.com/v1/tracks/1/.%2e%2fsecret",
            "https://api.tidal.com/v1/tracks/1/%2e.%2fsecret",
            "https://api.tidal.com/v1/tracks/1/%2E%2E/users/1",
            "https://api.tidal.com/v1/tracks/1/%252e%252e/users/1",
            "https://desktop.tidal.com/v1/users/1/..%2ffavorites",
        ] {
            assert_eq!(tidal_path(bad, "/v1/"), None, "{bad}");
        }
        // Legitimate paths (including `..` inside query values) remain allowed.
        let (path, query) = tidal_path("https://api.tidal.com/v1/search/tracks?query=a..b", "/v1/")
            .expect("valid v1 path");
        assert_eq!(path, "search/tracks");
        assert_eq!(query, vec![("query".into(), "a..b".into())]);
    }

    #[test]
    fn a_plugin_reaches_openapi_only_behind_the_question() {
        let host = AppHost::new(None, None);
        let mut account = serde_json::Map::new();
        account.insert(
            "Authorization".into(),
            Value::from("Bearer tidalfast-account"),
        );
        let fetch =
            |method: &str, url: &str, headers: &serde_json::Map<String, Value>| NetRequest::Fetch {
                method: method.into(),
                url: url.into(),
                headers: headers.clone(),
                body: None,
            };
        let base = "https://openapi.tidal.com/v2";
        for (method, path) in [
            ("GET", "tracks/1/relationships/similarTracks"),
            ("POST", "playlists"),
            ("PATCH", "playlists/x"),
            ("DELETE", "playlists/x/relationships/items"),
        ] {
            assert_eq!(
                host.outbound(
                    Some("P"),
                    &fetch(method, &format!("{base}/{path}"), &account)
                ),
                NetVerdict::AskOpenApi,
                "{method} {path}"
            );
        }
        // Streams stay behind the save-audio permission, asked or not.
        for path in [
            "trackManifests/1?manifestType=HLS",
            "trackManifests",
            "videoManifests/1",
        ] {
            let request = fetch("GET", &format!("{base}/{path}"), &account);
            assert!(
                matches!(host.outbound(Some("P"), &request), NetVerdict::Deny(_)),
                "{path}"
            );
            assert!(
                matches!(host.open_api_call(Some("P"), &request), NetVerdict::Deny(_)),
                "{path}"
            );
        }
        assert_eq!(
            host.outbound(
                Some("P"),
                &fetch(
                    "GET",
                    "https://api.tidal.com/v2/home/pages/HOME_PAGE_MY_MIXES/view-all?deviceType=BROWSER",
                    &account
                )
            ),
            NetVerdict::AskOpenApi,
            "home/pages/<section>/view-all GET is behind OpenApi"
        );
        assert!(
            matches!(
                host.outbound(
                    Some("P"),
                    &fetch(
                        "POST",
                        "https://api.tidal.com/v2/home/pages/HOME_PAGE_MY_MIXES/view-all",
                        &account
                    )
                ),
                NetVerdict::Deny(_)
            ),
            "home/pages/<section>/view-all is read-only"
        );
        for bad in [
            "https://api.tidal.com/v2/home/pages/../view-all",
            "https://api.tidal.com/v2/home/pages/%2e%2e/view-all",
            "https://api.tidal.com/v2/home/pages/a%2fb/view-all",
            "https://api.tidal.com/v2/home/pages//view-all",
            "https://api.tidal.com/v2/home/pages/a/b/view-all",
        ] {
            assert_eq!(tidal_v2_home_feed(bad), None, "{bad}");
        }
        assert!(matches!(
            host.outbound(
                Some("P"),
                &fetch("TRACE", &format!("{base}/tracks"), &account)
            ),
            NetVerdict::Deny(_)
        ));
        // Without the account's headers it is any other address: the app's
        // session is not used.
        let own = serde_json::Map::new();
        assert_eq!(
            host.outbound(Some("P"), &fetch("GET", &format!("{base}/tracks"), &own)),
            NetVerdict::Allow
        );
        // The placeholder elsewhere means nothing.
        assert_eq!(
            host.outbound(
                Some("P"),
                &fetch("GET", "https://evil.org/v2/tracks", &account)
            ),
            NetVerdict::Allow
        );
        // A write the user allowed changes the app's list of playlists.
        assert_eq!(open_api_playlist_changed("playlists"), Some(None));
        assert_eq!(
            open_api_playlist_changed("playlists/x/relationships/items"),
            Some(Some("x".to_string()))
        );
        assert_eq!(open_api_playlist_changed("userCollectionAlbums/me"), None);
    }

    /// A manifest stays behind however its address is spelled, and what
    /// only looks like one (a search for the word) goes on.
    #[test]
    fn openapi_refuses_a_manifest_in_any_spelling() {
        for target in [
            "trackManifests/1",
            "TrackManifests/1",
            "track%4Danifests/1",
            "/trackManifests/1",
            "videoManifests/1?manifestType=HLS",
            "video%4Danifests%2F1",
            "tracks/1/relationships/trackManifests",
            "tracks/1?include=trackManifests",
            "tracks/1?include=albums,Track%4Danifests",
        ] {
            assert!(!open_api_open("GET", target), "{target}");
        }
        for target in [
            "tracks/1/relationships/similarTracks",
            "searchResults/manifest/relationships/tracks",
            "tracks/1?include=albums",
        ] {
            assert!(open_api_open("GET", target), "{target}");
        }
    }

    /// Reads of a playback answer are told apart from the v1 reads plugins
    /// make all day, which keep going straight through.
    #[test]
    fn only_a_playback_answer_counts_as_a_stream() {
        for path in [
            "tracks/1/playbackinfo",
            "tracks/1/playbackinfopostpaywall",
            "tracks/1/playbackinfopostpaywall/v4",
            "videos/1/urlpostpaywall",
            "videos/1/streamUrl",
            "tracks/1/offlineUrl",
            "tracks/1%2Fplayback%69nfo",
            "tracks/1/PLAYBACKINFO;a=b",
            "trackManifests/1",
            "tracks/1/trackmanifests",
            "videoManifests/1",
            "videos/1/videomanifests",
            "track%4Danifests/1",
        ] {
            assert!(stream_path(path), "{path}");
        }
        for path in [
            "tracks/1",
            "tracks/1/radio",
            "tracks/1/lyrics",
            "videos/1",
            "playlists/x/items",
            "users/1/favorites/tracks",
            "search/tracks",
        ] {
            assert!(!stream_path(path), "{path}");
        }
    }

    /// The format of a stream, and nothing a field TIDAL adds might carry.
    #[test]
    fn a_playback_answer_keeps_only_its_format() {
        use base64::Engine as _;
        let manifest = base64::engine::general_purpose::STANDARD
            .encode(r#"{"mimeType":"audio/flac","codecs":"flac","urls":["https://x/y"]}"#);
        let info = stream_info(&json!({
            "audioQuality": "LOSSLESS",
            "bitDepth": 24,
            "manifest": manifest,
            "manifestHash": "h",
            "somethingNew": "https://x/y",
        }));
        assert_eq!(
            info,
            json!({
                "audioQuality": "LOSSLESS",
                "bitDepth": 24,
                "stream": { "mimeType": "audio/flac", "codec": "flac", "encrypted": false },
            })
        );
        assert_eq!(stream_info(&json!(["a list"])), json!({}));
    }

    /// Home's feed is the permission's to open, for reading, and nothing
    /// else under v2 comes with it.
    #[test]
    fn homes_feed_opens_with_the_official_api_permission_and_for_reading_only() {
        let host = AppHost::new(None, None);
        let account = serde_json::Map::from_iter([(
            "Authorization".to_string(),
            json!("Bearer tidalfast-account"),
        )]);
        let fetch =
            |method: &str, url: &str, headers: &serde_json::Map<String, Value>| NetRequest::Fetch {
                method: method.into(),
                url: url.into(),
                headers: headers.clone(),
                body: None,
            };
        let feed = "https://api.tidal.com/v2/home/feed/static?deviceType=BROWSER";
        assert_eq!(
            host.outbound(Some("P"), &fetch("GET", feed, &account)),
            NetVerdict::AskOpenApi
        );
        assert!(matches!(
            host.outbound(Some("P"), &fetch("POST", feed, &account)),
            NetVerdict::Deny(_)
        ));
        // Not as the account: an ordinary request.
        assert_eq!(
            host.outbound(Some("P"), &fetch("GET", feed, &serde_json::Map::new())),
            NetVerdict::Allow
        );
        // Only the feeds themselves.
        for other in [
            "https://api.tidal.com/v2/home/feed/static/more",
            "https://api.tidal.com/v2/home/feed/",
            "https://api.tidal.com/v2/home/pages/x",
            "https://api.tidal.com/v2/feed/activities",
            "https://evil.test/v2/home/feed/static",
            "http://api.tidal.com/v2/home/feed/static",
        ] {
            assert!(tidal_v2_home_feed(other).is_none(), "{other}");
        }
    }

    #[test]
    fn the_placeholder_sign_in_stays_behind_on_an_openapi_call() {
        let headers = json!({
            "Authorization": "Bearer tidalfast-account",
            "x-tidal-token": "tidalfast-account",
            "Accept": "application/vnd.api+json",
            "Idempotency-Key": "key",
            "Cookie": "a=b",
            "content-type": "text/plain",
        });
        let headers = headers.as_object().unwrap();
        let mut sent = open_api_headers(headers);
        sent.sort();
        assert_eq!(
            sent,
            [
                ("Accept".to_string(), "application/vnd.api+json".to_string()),
                ("Idempotency-Key".to_string(), "key".to_string()),
            ]
        );
    }

    #[test]
    fn account_reads_go_through_the_app_and_writes_are_refused() {
        let (path, query) = tidal_v1(
            "https://desktop.tidal.com/v1/users/7/favorites/tracks?countryCode=NZ&limit=1",
        )
        .unwrap();
        assert_eq!(path, "users/7/favorites/tracks");
        assert_eq!(query, vec![("limit".to_string(), "1".to_string())]);
        assert!(tidal_v1("https://openapi.tidal.com/v2/tracks/1").is_none());
        assert!(tidal_v1("http://desktop.tidal.com/v1/tracks/1").is_none());
        assert!(tidal_v1("https://desktop.tidal.com.evil.org/v1/tracks/1").is_none());
        let mut headers = serde_json::Map::new();
        headers.insert(
            "authorization".into(),
            Value::from("Bearer tidalfast-account"),
        );
        assert!(account_request(&headers));
        let host = AppHost::new(None, None);
        let request = |method: &str| NetRequest::Fetch {
            method: method.into(),
            url: "https://desktop.tidal.com/v1/playlists/x/items".into(),
            headers: headers.clone(),
            body: None,
        };
        // Playlists and favourites ask the user first (the runtime does).
        assert!(matches!(
            host.outbound(Some("P"), &request("DELETE")),
            NetVerdict::Ask(_)
        ));
        // Nothing else of the account is open to a write, and the host
        // itself refuses what the question was not asked for.
        let other = |method: &str, path: &str| NetRequest::Fetch {
            method: method.into(),
            url: format!("https://desktop.tidal.com/v1/{path}"),
            headers: headers.clone(),
            body: None,
        };
        for (method, path) in [
            ("DELETE", "sessions/abc"),
            ("POST", "users/7"),
            ("PUT", "users/7/clients/1"),
            ("DELETE", "users/7/subscription"),
            ("POST", "oauth2/token"),
        ] {
            assert!(
                matches!(
                    host.outbound(Some("P"), &other(method, path)),
                    NetVerdict::Deny(_)
                ),
                "{method} {path}"
            );
            assert!(
                matches!(
                    host.account_write(Some("P"), &other(method, path)),
                    NetVerdict::Deny(_)
                ),
                "{method} {path}"
            );
        }
        for (method, path) in [
            ("POST", "playlists/x/items"),
            ("DELETE", "playlists/x/items/3"),
            ("POST", "users/7/favorites/tracks"),
            ("DELETE", "users/7/favorites/tracks/9"),
            ("POST", "users/7/playlists"),
        ] {
            assert!(
                matches!(
                    host.outbound(Some("P"), &other(method, path)),
                    NetVerdict::Ask(_)
                ),
                "{method} {path}"
            );
        }
        // Allowed, with no TIDAL client (signed out): service unavailable.
        assert!(matches!(
            host.account_write(Some("P"), &request("DELETE")),
            NetVerdict::Respond { status: 503, .. }
        ));
        // No TIDAL client (signed out): service unavailable.
        assert!(matches!(
            host.outbound(Some("P"), &request("GET")),
            NetVerdict::Respond { status: 503, .. }
        ));
    }

    /// The account's playlist folders are TIDAL v2 calls
    /// (`api.tidal.com/v2/my-collection/playlists/folders`): star-ratings
    /// lists the root to find its Rated folder. They went out as they were,
    /// with the stand-in `Bearer tidalfast-account`, TIDAL refused them and
    /// the plugin's Rated sync gave up ("folder not ready yet"). They are
    /// made by the app with its session, as v1 calls are; their writes ask
    /// first, and nothing else of v2 is opened.
    #[test]
    fn playlist_folder_calls_go_through_the_app() {
        let mut headers = serde_json::Map::new();
        headers.insert(
            "authorization".into(),
            Value::from("Bearer tidalfast-account"),
        );
        let host = AppHost::new(None, None);
        let call = |method: &str, url: &str| NetRequest::Fetch {
            method: method.into(),
            url: url.into(),
            headers: headers.clone(),
            body: None,
        };
        let folders = "https://api.tidal.com/v2/my-collection/playlists/folders";
        // A read: made by the app (signed out here, so 503), not sent
        // to TIDAL with the stand-in token.
        assert!(matches!(
            host.outbound(
                Some("P"),
                &call("GET", &format!("{folders}?folderId=root&countryCode=US"))
            ),
            NetVerdict::Respond { status: 503, .. }
        ));
        assert_eq!(
            tidal_v2_collection(&format!("{folders}?folderId=root&countryCode=US")),
            Some((
                "my-collection/playlists/folders".into(),
                vec![("folderId".into(), "root".into())]
            )),
            "the account's own country code is used"
        );
        for op in [
            "create-folder",
            "create-playlist",
            "rename",
            "move",
            "remove",
        ] {
            let url = format!("{folders}/{op}?folderId=root&name=Rated");
            assert!(
                matches!(
                    host.outbound(Some("P"), &call("PUT", &url)),
                    NetVerdict::Ask(_)
                ),
                "{op}"
            );
            assert!(
                matches!(
                    host.account_write(Some("P"), &call("PUT", &url)),
                    NetVerdict::Respond { status: 503, .. }
                ),
                "{op}"
            );
        }
        for url in [
            "https://api.tidal.com/v2/my-collection/playlists/folders/delete-everything",
            "https://api.tidal.com/v2/my-collection/tracks",
        ] {
            assert!(
                matches!(
                    host.outbound(Some("P"), &call("PUT", url)),
                    NetVerdict::Deny(_)
                ),
                "{url}"
            );
        }
        // Other v2 addresses are not the account's to open.
        assert_eq!(
            tidal_v2_collection("https://api.tidal.com/v2/feed/activities"),
            None
        );
        assert_eq!(
            tidal_v2_collection("https://evil.example/v2/my-collection/playlists/folders"),
            None
        );
    }

    /// A 253-song playlist comes whole, as TidaLuna's `limit=-1` read
    /// gives it, not just its first page of 100.
    #[test]
    fn playlist_and_album_items_come_whole() {
        let mut asked = Vec::new();
        let got = all_items(|offset| {
            asked.push(offset);
            let n = 253usize.saturating_sub(offset).min(PAGE);
            Some(json!({
                "totalNumberOfItems": 253,
                "items": (offset..offset + n)
                    .map(|i| json!({ "item": { "id": i }, "type": "track" }))
                    .collect::<Vec<_>>(),
            }))
        });
        assert_eq!(asked, vec![0, 100, 200]);
        assert_eq!(got.len(), 253);
        assert_eq!(got[252]["item"]["id"], 252);
        // A failed page ends the read with what came.
        let got = all_items(|offset| {
            (offset == 0).then(
                || json!({ "totalNumberOfItems": 300, "items": vec![json!({ "id": 1 }); PAGE] }),
            )
        });
        assert_eq!(got.len(), PAGE);
        assert_eq!(got[0]["type"], "track");
    }

    #[test]
    fn ids_are_checked_before_they_reach_a_url() {
        assert_eq!(numeric("123"), Some("123"));
        assert_eq!(numeric("1/../2"), None);
        assert_eq!(uuid("ab-12"), Some("ab-12"));
        assert_eq!(uuid("a?b"), None);
    }

    /// M4: TIDAL calls for plugins start at least the gap apart, from any
    /// number of threads.
    #[test]
    fn tidal_calls_for_plugins_are_spaced_out() {
        let pace = std::sync::Arc::new(Pace::new(std::time::Duration::from_millis(20)));
        let start = std::time::Instant::now();
        let threads: Vec<_> = (0..6)
            .map(|_| {
                let pace = pace.clone();
                std::thread::spawn(move || pace.wait())
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        // Six starts: the last one at least five gaps after the first.
        assert!(
            start.elapsed() >= std::time::Duration::from_millis(100),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn a_write_names_the_playlist_it_changed() {
        assert_eq!(
            playlist_changed("playlists/abc/items/3"),
            Some(Some("abc".into()))
        );
        assert_eq!(playlist_changed("users/7/playlists"), Some(None));
        assert_eq!(playlist_changed("users/7/favorites/tracks"), None);
        assert_eq!(playlist_changed("sessions/x"), None);
    }

    /// The app makes the queue's songs again (its song cache grew) equal to
    /// the ones plugins have: the host keeps the newest snapshot all the same,
    /// whose shared parts are the app's newest, so the next pass compares
    /// them by pointer. It kept the old one, and every later pass compared
    /// 2,000 queued songs' JSON element by element (4.7 ms a pass).
    #[test]
    fn an_equal_snapshot_is_kept_so_the_next_pass_compares_by_pointer() {
        use std::sync::Arc;
        let host = AppHost::new(None, None);
        let songs = || {
            Arc::new(
                (0..3)
                    .map(|i| (i.to_string(), serde_json::json!({ "id": i })))
                    .collect::<BTreeMap<String, Value>>(),
            )
        };
        let snap = |items: &Arc<BTreeMap<String, Value>>| PlaybackSnapshot {
            known_items: Arc::clone(items),
            ..PlaybackSnapshot::default()
        };
        let first = songs();
        assert!(host.set_snapshot(snap(&first)));
        let again = songs();
        assert!(!Arc::ptr_eq(&first, &again));
        assert!(!host.set_snapshot(snap(&again)), "equal: no change");
        let kept = host.snapshot.lock().unwrap().known_items.clone();
        assert!(Arc::ptr_eq(&kept, &again), "the newest copy is kept");
    }

    /// A read of the state gets the snapshot's songs with the listed ones
    /// merged in. The merge is kept while neither changes, and made again
    /// at once when the snapshot's songs or a list change; the snapshot the
    /// app set keeps its own songs.
    #[test]
    fn the_merged_songs_follow_the_snapshot_and_the_lists() {
        let host = AppHost::new(None, None);
        let song = |id: &str, title: &str| (id.to_string(), json!({ "id": id, "title": title }));
        let titles = |snap: &PlaybackSnapshot| {
            snap.known_items
                .iter()
                .map(|(id, v)| format!("{id} {}", v["title"].as_str().unwrap_or("")))
                .collect::<Vec<_>>()
        };
        host.set_snapshot(PlaybackSnapshot {
            known_items: Arc::new(BTreeMap::from([song("1", "A")])),
            ..PlaybackSnapshot::default()
        });
        host.set_track_list(
            "album/7",
            vec!["1".into(), "2".into()],
            vec![song("2", "B")],
        );
        let first = host.playback();
        assert_eq!(titles(&first), ["1 A", "2 B"]);
        let again = host.playback();
        assert!(Arc::ptr_eq(&first.known_items, &again.known_items), "kept");
        assert!(Arc::ptr_eq(
            &first.track_lists["album/7"],
            &again.track_lists["album/7"]
        ));
        host.set_track_list(
            "album/7",
            vec!["2".into(), "3".into()],
            vec![song("3", "C")],
        );
        let listed = host.playback();
        assert_eq!(titles(&listed), ["1 A", "2 B", "3 C"], "a list changed");
        assert_eq!(*listed.track_lists["album/7"], ["2", "3"]);
        host.set_snapshot(PlaybackSnapshot {
            known_items: Arc::new(BTreeMap::from([song("1", "A (live)")])),
            ..PlaybackSnapshot::default()
        });
        let now = host.playback();
        assert_eq!(
            titles(&now),
            ["1 A (live)", "2 B", "3 C"],
            "the songs changed"
        );
        assert_eq!(host.snapshot.lock().unwrap().known_items.len(), 1);
    }

    #[test]
    fn requests_queue_until_the_app_takes_them() {
        let host = AppHost::new(None, None);
        host.command(HostCommand::Next);
        host.notify(Some("P"), NotifyLevel::Info, "hi");
        let taken = host.take_requests();
        assert_eq!(taken.len(), 2);
        assert_eq!(taken[0], HostRequest::Command(HostCommand::Next));
        assert!(host.take_requests().is_empty());
        // No TIDAL client: lookups answer nothing instead of blocking.
        assert!(host.track("1").is_none());
        assert!(host.set_snapshot(PlaybackSnapshot {
            volume: 40.0,
            ..PlaybackSnapshot::default()
        }));
        assert!(!host.set_snapshot(host.playback()));
        let fetch = |url: &str| NetRequest::Fetch {
            method: "POST".into(),
            url: url.into(),
            headers: serde_json::Map::new(),
            body: None,
        };
        assert!(matches!(
            host.outbound(Some("P"), &fetch("https://auth.tidal.com/v1/oauth2/token")),
            NetVerdict::Deny(_)
        ));
        assert_eq!(
            host.outbound(Some("P"), &fetch("https://api.tidal.com/v1/tracks/1")),
            NetVerdict::Allow
        );
    }

    /// In the background a plugin's change waits for the window's own next
    /// pass (the playing song's second) when one is due soon; with focus it
    /// shows at once.
    #[test]
    fn background_changes_wait_for_the_windows_next_pass() {
        use std::time::{Duration, Instant};
        let host = AppHost::new(None, None);
        let now = Instant::now();
        host.set_window(WindowState {
            focused: true,
            ..WindowState::default()
        });
        assert_eq!(host.change_delay(now, false), None);
        host.set_window(WindowState::default());
        assert_eq!(host.change_delay(now, false), Some(BACKGROUND_PASS_IDLE));
        host.set_next_pass(Some(now + Duration::from_millis(600)));
        assert_eq!(
            host.change_delay(now, false),
            Some(Duration::from_millis(600))
        );
        host.set_next_pass(Some(now + Duration::from_secs(5)));
        assert_eq!(host.change_delay(now, false), Some(BACKGROUND_PASS_IDLE));
        // A change that can move boxes goes at once while the window shows,
        // and waits as any other while nobody sees it.
        assert_eq!(host.change_delay(now, true), None);
        host.set_hidden(true);
        assert_eq!(host.change_delay(now, true), Some(BACKGROUND_PASS_IDLE));
    }

    /// TIDAL has no words for many songs the app shows lyrics for (from
    /// LRCLIB). `MediaItem.lyrics()` answered nothing for them, so
    /// lyrics plugins hid their line and OneClickLyrics greyed its button
    /// while the app's Lyrics tab showed the words. It answers the app's
    /// words, waiting for the app's lookup when it is still running.
    #[test]
    fn lyrics_a_song_has_in_the_app_reach_plugins() {
        use std::sync::Arc;
        use std::time::Duration;
        let host = Arc::new(AppHost::new(None, None));
        let words = json!({ "trackId": "125155092", "subtitles": "[00:13.46] Yeah" });
        // Nothing known for the song: nothing, at once.
        assert_eq!(host.lyrics("125155092"), None);
        // The app is still looking: the answer waits for it.
        host.set_app_lyrics("125155092", None);
        let setter = {
            let host = host.clone();
            let words = words.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                host.set_app_lyrics("125155092", Some(Some(words)));
            })
        };
        assert_eq!(host.lyrics("125155092"), Some(words.clone()));
        setter.join().unwrap();
        // Another song's words are not this one's.
        assert_eq!(host.lyrics("1"), None);
        // The app found none: none.
        host.set_app_lyrics("125155092", Some(None));
        assert_eq!(host.lyrics("125155092"), None);
        // A plugin asking for the playing song as it loads, before the app
        // has said it looks: the answer waits for the app's words.
        host.set_snapshot(crate::luna::PlaybackSnapshot {
            queue: vec![crate::luna::QueueEntry {
                id: "777".into(),
                uid: "777:0".into(),
                kind: "track".into(),
            }]
            .into(),
            current_index: Some(0),
            ..Default::default()
        });
        let setter = {
            let host = host.clone();
            let words = words.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                host.set_app_lyrics("777", Some(Some(words)));
            })
        };
        assert_eq!(host.lyrics("777"), Some(words));
        setter.join().unwrap();
    }

    #[test]
    fn dash_cache_serve_promotes_recently_used_entry() {
        let mut cache = DashCache::default();
        let mk = || crate::luna::mp4::FragmentedMp4 {
            init: vec![1, 2, 3, 4],
            segments: vec![vec![5, 6, 7, 8]],
            timescale: 44_100,
            total_duration: 44_100,
            segment_durations: vec![44_100],
            sample_rate: 44_100,
            codecs: "mp4a.40.2".into(),
            bandwidth: 320_000,
        };
        let mut tokens = Vec::new();
        for _ in 0..DASH_CACHE_MAX_ENTRIES {
            tokens.push(cache.insert("P".into(), mk()));
        }
        // Serve the oldest entry (#0), promoting it so #1 becomes the LRU victim.
        let hit = cache.serve(&tokens[0], "init.mp4", Some("P"), true);
        assert!(matches!(hit, NetVerdict::Respond { status: 200, .. }));
        // Insert one more entry (#8), forcing one eviction.
        let _newest = cache.insert("P".into(), mk());
        let after_first = cache.serve(&tokens[0], "init.mp4", Some("P"), true);
        let after_second = cache.serve(&tokens[1], "init.mp4", Some("P"), true);
        assert!(
            matches!(after_first, NetVerdict::Respond { status: 200, .. }),
            "recently served DashCache entry must stay cached across eviction"
        );
        assert!(
            matches!(after_second, NetVerdict::Respond { status: 404, .. }),
            "unaccessed oldest DashCache entry #1 must be evicted first"
        );
    }

    #[test]
    fn urgent_prompts_bypass_background_change_delay() {
        let host = AppHost::new(None, None);
        host.set_window(WindowState {
            focused: false,
            ..Default::default()
        });
        host.set_hidden(true);
        let now = std::time::Instant::now();
        assert!(host.change_delay(now, false).is_some());
        host.set_urgent_prompts(true);
        assert_eq!(host.change_delay(now, false), None);
        // Plain non-prompt changed() calls (canvas/DOM/page) must not clear urgent_prompts.
        host.changed();
        assert_eq!(host.change_delay(now, false), None);
        // Only an explicit non-urgent publish clears it.
        crate::luna::with_urgent_change(false, || host.changed());
        assert!(host.change_delay(now, false).is_some());
    }

    #[test]
    fn audio_mp4_mime_strips_parameters_and_playbackinfo_accepts_tidal_hosts() {
        assert!(is_audio_mp4_mime("audio/mp4"));
        assert!(is_audio_mp4_mime("audio/mp4; codecs=\"mp4a.40.2\""));
        assert!(is_audio_mp4_mime(" AUDIO/MP4 ; profile=lc "));
        assert!(!is_audio_mp4_mime("audio/flac"));
        for host in ["desktop.tidal.com", "api.tidal.com", "listen.tidal.com"] {
            let req = NetRequest::Fetch {
                method: "GET".into(),
                url: format!("https://{host}/v1/tracks/42/playbackinfo?audioquality=LOSSLESS"),
                headers: serde_json::Map::new(),
                body: None,
            };
            assert!(is_desktop_playbackinfo(&req), "{host} should be accepted");
        }
        let other = NetRequest::Fetch {
            method: "GET".into(),
            url: "https://example.com/v1/tracks/42/playbackinfo".into(),
            headers: serde_json::Map::new(),
            body: None,
        };
        assert!(!is_desktop_playbackinfo(&other));
    }

    #[test]
    fn track_end_tracker_emits_only_on_natural_completion() {
        use crate::luna::PlaybackState as S;
        let mut t = TrackEndTracker::default();
        // Mid-track manual skip must NOT emit ENDED.
        assert_eq!(
            t.observe(
                Some(("tidal:track:1", 1, "1", "track", S::Playing, 30.0, 200.0)),
                0,
                (0, None),
                false
            ),
            None
        );
        assert_eq!(
            t.observe(
                Some(("tidal:track:2", 2, "2", "track", S::Playing, 0.0, 180.0)),
                0,
                (0, None),
                false
            ),
            None
        );
        // Playing near end then advancing to next track emits ENDED for track 2.
        assert_eq!(
            t.observe(
                Some(("tidal:track:2", 2, "2", "track", S::Playing, 178.5, 180.0)),
                0,
                (0, None),
                false
            ),
            None
        );
        assert_eq!(
            t.observe(
                Some(("tidal:track:3", 3, "3", "track", S::Playing, 0.0, 150.0)),
                0,
                (0, None),
                false
            ),
            Some(("2".into(), "track"))
        );
        // Repeat One replay near end (same URI, new sequence) emits ENDED for track 3.
        assert_eq!(
            t.observe(
                Some(("tidal:track:3", 3, "3", "track", S::Playing, 149.0, 150.0)),
                0,
                (0, None),
                false
            ),
            None
        );
        assert_eq!(
            t.observe(
                Some(("tidal:track:3", 4, "3", "track", S::Playing, 0.0, 150.0)),
                0,
                (0, None),
                false
            ),
            Some(("3".into(), "track"))
        );
        // Stopping at end of queue emits ENDED once and does not double-fire.
        assert_eq!(
            t.observe(
                Some(("tidal:video:9", 5, "9", "video", S::Playing, 119.0, 120.0)),
                0,
                (0, None),
                false
            ),
            None
        );
        assert_eq!(
            t.observe(None, 0, (0, None), false),
            Some(("9".into(), "video"))
        );
        assert_eq!(t.observe(None, 0, (0, None), false), None);
    }

    #[test]
    fn track_end_tracker_emits_from_explicit_engine_seq_even_after_long_sleep() {
        use crate::luna::PlaybackState as S;
        let mut t = TrackEndTracker::default();
        // Last observed UI snapshot was 45 s before track end (occluded sleep).
        assert_eq!(
            t.observe(
                Some(("tidal:track:10", 1, "10", "track", S::Playing, 30.0, 180.0)),
                0,
                (0, None),
                false
            ),
            None
        );
        // Engine jumped straight to track 11 with explicit track_ended_seq = 1.
        assert_eq!(
            t.observe(
                Some(("tidal:track:11", 2, "11", "track", S::Playing, 0.0, 200.0)),
                0,
                (1, Some("tidal:track:10")),
                false
            ),
            Some(("10".into(), "track"))
        );
        // Repeating the same sequence does not double-fire.
        assert_eq!(
            t.observe(
                Some(("tidal:track:11", 2, "11", "track", S::Playing, 1.0, 200.0)),
                0,
                (1, Some("tidal:track:10")),
                false
            ),
            None
        );
        // Session reset (seq = 0) clears the baseline without emitting a fake ENDED,
        // and the next session's first natural end (seq = 1) emits cleanly.
        assert_eq!(t.observe(None, 0, (0, None), false), None);
        assert_eq!(
            t.observe(None, 0, (1, Some("tidal:video:77")), false),
            Some(("77".into(), "video"))
        );
    }

    #[test]
    fn track_end_tracker_does_not_double_emit_across_intermediate_ended_state() {
        use crate::luna::PlaybackState as S;
        let mut t = TrackEndTracker::default();
        // Track A playing near end.
        assert_eq!(
            t.observe(
                Some(("tidal:track:20", 1, "20", "track", S::Playing, 178.5, 180.0)),
                0,
                (0, None),
                false,
            ),
            None
        );
        // Intermediate state while waiting for autoplay: track A is still
        // reported as current/playing, and explicit track_ended_seq bumps to 1.
        assert_eq!(
            t.observe(
                Some(("tidal:track:20", 1, "20", "track", S::Playing, 179.5, 180.0)),
                0,
                (1, Some("tidal:track:20")),
                false,
            ),
            Some(("20".into(), "track"))
        );
        // Another tick still on the same ended occurrence must not re-arm last_playing.
        assert_eq!(
            t.observe(
                Some(("tidal:track:20", 1, "20", "track", S::Playing, 180.0, 180.0)),
                0,
                (1, Some("tidal:track:20")),
                false,
            ),
            None
        );
        // Subsequent transition to Track B must NOT emit a duplicate ENDED for Track A.
        assert_eq!(
            t.observe(
                Some(("tidal:track:21", 2, "21", "track", S::Playing, 0.0, 200.0)),
                0,
                (1, Some("tidal:track:20")),
                false,
            ),
            None
        );
        // Track B is now tracked normally and emits ENDED when it finishes.
        assert_eq!(
            t.observe(
                Some(("tidal:track:21", 2, "21", "track", S::Playing, 198.5, 200.0)),
                0,
                (1, Some("tidal:track:20")),
                false,
            ),
            None
        );
        assert_eq!(
            t.observe(
                Some(("tidal:track:21", 2, "21", "track", S::Idle, 200.0, 200.0)),
                0,
                (1, Some("tidal:track:20")),
                false,
            ),
            Some(("21".into(), "track"))
        );

        // Repeat-track atomic transition (same URI, new occurrence seq = 3 -> 4)
        // emits once and keeps tracking the new occurrence.
        assert_eq!(
            t.observe(
                Some(("tidal:track:30", 3, "30", "track", S::Playing, 179.0, 180.0)),
                0,
                (1, Some("tidal:track:20")),
                false,
            ),
            None
        );
        assert_eq!(
            t.observe(
                Some(("tidal:track:30", 4, "30", "track", S::Playing, 0.0, 180.0)),
                0,
                (2, Some("tidal:track:30")),
                false,
            ),
            Some(("30".into(), "track"))
        );
        assert_eq!(
            t.observe(
                Some(("tidal:track:30", 4, "30", "track", S::Playing, 179.0, 180.0)),
                0,
                (2, Some("tidal:track:30")),
                false,
            ),
            None
        );
        assert_eq!(
            t.observe(None, 0, (2, Some("tidal:track:30")), false),
            Some(("30".into(), "track"))
        );
    }

    #[test]
    fn frame_changed_wakes_while_unfocused_visible_and_stops_when_hidden() {
        let host = AppHost::new(None, None);
        host.set_window(WindowState {
            focused: false,
            ..Default::default()
        });
        host.set_hidden(false);
        // DOM changes still coalesce in the background, while visible canvas/video
        // frames wake immediately.
        assert!(
            host.change_delay(std::time::Instant::now(), false)
                .is_some()
        );
        assert!(host.wakes_for_frame());
        let t0 = std::time::Instant::now();
        assert_eq!(host.frame_wake_delay(t0), Some(std::time::Duration::ZERO));
        // Unfocused publishes inside the 33 ms cadence schedule one paced slot
        // and suppress redundant wakes until that slot passes.
        assert_eq!(
            host.frame_wake_delay(t0 + std::time::Duration::from_millis(10)),
            Some(std::time::Duration::from_millis(23))
        );
        assert_eq!(
            host.frame_wake_delay(t0 + std::time::Duration::from_millis(20)),
            None
        );
        host.set_hidden(true);
        assert!(!host.wakes_for_frame());
        assert_eq!(
            host.frame_wake_delay(t0 + std::time::Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn redact_user_path_for_log_masks_user_ids_only() {
        assert_eq!(
            redact_user_path_for_log("users/987654321/favorites/tracks"),
            "users/<user>/favorites/tracks"
        );
        assert_eq!(redact_user_path_for_log("users/42"), "users/<user>");
        assert_eq!(
            redact_user_path_for_log("playlists/abc-123/items"),
            "playlists/abc-123/items"
        );
        assert_eq!(redact_user_path_for_log("tracks/555"), "tracks/555");
    }

    #[test]
    fn visual_and_frame_wakes_avoid_egui_double_pass_while_boxes_keep_settle() {
        use std::time::Duration;
        let ctx = egui::Context::default();
        // Run startup frames until egui settles idle and populates `predicted_dt`.
        for _ in 0..3 {
            let mut seed = ctx.run_ui(egui::RawInput::default(), |_| {});
            seed.textures_delta.clear();
        }
        assert!(!ctx.has_requested_repaint(), "context should start idle");

        let waker = fastframe_shell::Waker::default();
        waker.attach(&ctx);
        let host = AppHost::new(None, Some(waker));
        host.set_window(WindowState {
            focused: true,
            ..Default::default()
        });
        host.set_hidden(false);

        // 1. Style/visual-only `changed()`: wakes immediately (delay 0) and
        // paints ONCE (no second settle frame requested after the pass).
        let delays = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Duration>::new()));
        let delays_cb = std::sync::Arc::clone(&delays);
        ctx.set_request_repaint_callback(move |info| {
            delays_cb.lock().unwrap().push(info.delay);
        });
        host.changed();
        assert_eq!(
            *delays.lock().unwrap(),
            vec![Duration::ZERO],
            "visual-only wake must still fire immediately with zero added latency"
        );
        let mut pass1 = ctx.run_ui(egui::RawInput::default(), |_| {});
        pass1.textures_delta.clear();
        assert!(
            !ctx.has_requested_repaint(),
            "visual-only wake must not schedule a redundant second settle frame"
        );

        // 2. Canvas/video `frame_changed()`: same immediate single-pass wake.
        delays.lock().unwrap().clear();
        host.frame_changed();
        assert_eq!(*delays.lock().unwrap(), vec![Duration::ZERO]);
        let mut pass2 = ctx.run_ui(egui::RawInput::default(), |_| {});
        pass2.textures_delta.clear();
        assert!(
            !ctx.has_requested_repaint(),
            "frame_changed wake must not schedule a redundant second settle frame"
        );

        // 3. Layout-moving `boxes_changed()`: keeps egui's 2-pass settle.
        host.boxes_changed();
        let mut pass3 = ctx.run_ui(egui::RawInput::default(), |_| {});
        pass3.textures_delta.clear();
        assert!(
            ctx.has_requested_repaint(),
            "boxes_changed keeps egui's settle pass for newly laid-out plugin elements"
        );
    }

    #[test]
    fn allowlisted_tidal_v2_gets_are_proxied_and_unallowlisted_routes_are_denied() {
        let mut headers = serde_json::Map::new();
        headers.insert(
            "Authorization".into(),
            Value::from("Bearer tidalfast-account"),
        );
        let host = AppHost::new(None, None);
        let call = |method: &str, url: &str| NetRequest::Fetch {
            method: method.into(),
            url: url.into(),
            headers: headers.clone(),
            body: None,
        };
        // Allowlisted read-only v2 endpoints are proxied via the app session
        // (503 when signed out) rather than NetVerdict::Allow.
        for url in [
            "https://api.tidal.com/v2/my-collection/playlists/folders?folderId=root",
            "https://api.tidal.com/v2/playlists/abc/items",
            "https://api.tidal.com/v2/tracks/12345",
            "https://api.tidal.com/v2/albums/67890",
            "https://api.tidal.com/v2/artists/12345",
            "https://api.tidal.com/v2/videos/98765",
            "https://api.tidal.com/v2/mixes/0123/items",
            "https://api.tidal.com/v2/search/?query=test&countryCode=US",
            "https://api.tidal.com/v2/search?query=test",
            "https://api.tidal.com/v2/suggestions/?query=test",
            "https://api.tidal.com/v2/favorites/mixes/ids?limit=500",
            "https://api.tidal.com/v2/profiles/42",
            "https://api.tidal.com/v2/user-playlists/42/public",
            "https://api.tidal.com/v2/recommendations/tracks",
            "https://desktop.tidal.com/v2/artist/12345",
            "https://listen.tidal.com/v2/album/67890",
            "https://api.tidal.com/v2/pages/explore",
        ] {
            assert!(
                matches!(
                    host.outbound(Some("P"), &call("GET", url)),
                    NetVerdict::Respond { status: 503, .. }
                ),
                "expected proxied 503 response for {url}"
            );
            // Non-GET writes on arbitrary v2 routes remain denied.
            assert!(
                matches!(
                    host.outbound(Some("P"), &call("POST", url)),
                    NetVerdict::Deny(_)
                ),
                "expected deny for POST {url}"
            );
        }
        // Unallowlisted v2 endpoints and arbitrary TIDAL hosts with the account
        // placeholder are explicitly denied (never proxied or leaked as Allow).
        for url in [
            "https://api.tidal.com/v2/feed/activities",
            "https://api.tidal.com/v2/my-activity/timeline",
            "https://api.tidal.com/v2/users/1/subscription",
            "https://api.tidal.com/v2/sessions",
            "https://api.tidal.com/v2/trackmanifests/1",
            "https://api.tidal.com/v2/videomanifests/1",
            "https://api.tidal.com/v2/search-evil/test",
            "https://api.tidal.com/v3/other",
        ] {
            assert!(
                matches!(
                    host.outbound(Some("P"), &call("GET", url)),
                    NetVerdict::Deny(_)
                ),
                "expected deny for GET {url}"
            );
        }
        // Manifest reads under allowlisted prefixes still route to ReadStream.
        assert_eq!(
            host.outbound(
                Some("P"),
                &call("GET", "https://api.tidal.com/v2/tracks/1/trackmanifests")
            ),
            NetVerdict::ReadStream
        );
        assert_eq!(
            host.outbound(
                Some("P"),
                &call("GET", "https://api.tidal.com/v1/videos/1/videomanifests")
            ),
            NetVerdict::ReadStream
        );
    }

    #[test]
    fn v2_home_variants_never_bypass_open_api_gate() {
        let mut headers = serde_json::Map::new();
        headers.insert(
            "Authorization".into(),
            Value::from("Bearer tidalfast-account"),
        );
        let host = AppHost::new(None, None);
        let get = |url: &str| NetRequest::Fetch {
            method: "GET".into(),
            url: url.into(),
            headers: headers.clone(),
            body: None,
        };
        // Valid Home reads require explicit OpenAPI permission.
        for ok in [
            "https://api.tidal.com/v2/home/feed/static?deviceType=BROWSER",
            "https://api.tidal.com/v2/home/pages/HOME_PAGE_MY_MIXES/view-all?deviceType=BROWSER",
        ] {
            assert_eq!(
                host.outbound(Some("P"), &get(ok)),
                NetVerdict::AskOpenApi,
                "{ok}"
            );
        }
        // Trailing-slash, percent-encoded, uppercase, leading-slash, and other
        // `/v2/home/...` variants must be denied and never fall through to
        // `account_api`.
        for bypass in [
            "https://api.tidal.com/v2/home/feed/static/",
            "https://api.tidal.com/v2/home/feed/%73tatic",
            "https://api.tidal.com/v2/%68ome/feed/static",
            "https://api.tidal.com/v2/HOME/feed/static",
            "https://api.tidal.com/v2//home/feed/static",
            "https://api.tidal.com/v2/home/pages/HOME_PAGE_MY_MIXES/view-all/",
            "https://api.tidal.com/v2/home/pages/x",
            "https://api.tidal.com/v2/home/feed/static/more",
            "https://api.tidal.com/v2/home/pages/%2e%2e/view-all",
        ] {
            assert!(
                matches!(host.outbound(Some("P"), &get(bypass)), NetVerdict::Deny(_)),
                "expected deny for home bypass candidate {bypass}"
            );
        }
    }

    #[test]
    fn inflight_dedup_wakes_followers_when_leader_panics() {
        use std::sync::mpsc;
        let dedup = std::sync::Arc::new(InflightDedup::<usize>::default());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();

        let d_leader = std::sync::Arc::clone(&dedup);
        let leader = std::thread::spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                d_leader.run("tracks/99".into(), || {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv();
                    panic!("leader boom");
                })
            }));
        });

        entered_rx.recv().unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        let d_follower = std::sync::Arc::clone(&dedup);
        let follower = std::thread::spawn(move || {
            let val = d_follower.run("tracks/99".into(), || 42usize);
            let _ = done_tx.send(val);
        });

        // Give the follower a moment to observe the slot and park on the condvar.
        std::thread::sleep(std::time::Duration::from_millis(30));
        release_tx.send(()).unwrap();

        let follower_val = done_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("follower must wake up and run fallback when leader panics");
        assert_eq!(follower_val, 42);
        leader.join().unwrap();
        follower.join().unwrap();

        // Subsequent callers under the same key run cleanly after cleanup.
        assert_eq!(dedup.run("tracks/99".into(), || 99usize), 99);
    }

    #[test]
    fn resolve_dialog_default_path_keeps_save_basename_without_directory() {
        // Bare filename for a save dialog never sets a directory even when a
        // matching directory name exists on disk in CWD (e.g. `src`).
        assert_eq!(
            resolve_dialog_default_path(true, "src"),
            (None, Some("src".into()))
        );
        assert_eq!(
            resolve_dialog_default_path(true, "playlist.json"),
            (None, Some("playlist.json".into()))
        );
        assert_eq!(resolve_dialog_default_path(true, ".."), (None, None));
        assert_eq!(resolve_dialog_default_path(true, "."), (None, None));
        // An existing directory path for an open dialog still sets `directory`.
        let temp = std::env::temp_dir();
        let temp_str = temp.to_string_lossy().into_owned();
        let (dir, name) = resolve_dialog_default_path(false, &temp_str);
        assert_eq!(dir, Some(temp.as_path()));
        assert_eq!(name, None);
    }

    #[test]
    fn token_bucket_bursts_immediately_then_paces_refills() {
        let pace = Pace::token_bucket(5, std::time::Duration::from_millis(20));
        let start = std::time::Instant::now();
        for _ in 0..5 {
            pace.wait();
        }
        let burst_elapsed = start.elapsed();
        assert!(
            burst_elapsed < std::time::Duration::from_millis(50),
            "5-token burst should complete immediately, took {burst_elapsed:?}"
        );
        // 2 more calls past burst must wait ~40 ms total.
        pace.wait();
        pace.wait();
        assert!(
            start.elapsed() >= std::time::Duration::from_millis(35),
            "post-burst calls must pace at refill gap, elapsed {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn inflight_dedup_coalesces_concurrent_identical_calls() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dedup = std::sync::Arc::new(InflightDedup::<usize>::default());
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let d = std::sync::Arc::clone(&dedup);
                let c = std::sync::Arc::clone(&calls);
                std::thread::spawn(move || {
                    d.run("tracks/42".into(), || {
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        c.fetch_add(1, Ordering::SeqCst) + 1
                    })
                })
            })
            .collect();
        let results: Vec<usize> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(results, vec![1, 1, 1, 1]);
    }

    #[test]
    fn file_dialog_filters_sanitize_extensions() {
        let cleaned = sanitize_dialog_filters(&[
            ("All".into(), vec!["*".into()]),
            (
                "Audio".into(),
                vec![
                    ".flac".into(),
                    "*.mp3".into(),
                    "FLAC".into(),
                    "song.m4a".into(),
                    "C:\\bad\\path.wav".into(),
                    "../evil".into(),
                    "bad;ext".into(),
                ],
            ),
            ("".into(), vec!["json".into()]),
        ]);
        assert_eq!(
            cleaned,
            vec![
                (
                    "Audio".into(),
                    vec!["flac".into(), "mp3".into(), "m4a".into()]
                ),
                ("Files".into(), vec!["json".into()]),
            ]
        );
    }

    #[test]
    fn v2_favorite_mix_writes_and_openapi_accept_and_dedup_paths_match_dec_2026_rules() {
        let mut headers = serde_json::Map::new();
        headers.insert(
            "authorization".into(),
            Value::from("Bearer tidalfast-account"),
        );
        let host = AppHost::new(None, None);
        let call = |method: &str, url: &str| NetRequest::Fetch {
            method: method.into(),
            url: url.into(),
            headers: headers.clone(),
            body: None,
        };
        for op in ["add", "remove"] {
            let url = format!("https://api.tidal.com/v2/favorites/mixes/{op}?mixIds=m1");
            assert_eq!(
                host.outbound(Some("P"), &call("PUT", &url)),
                NetVerdict::Ask("change your favourites".into()),
                "PUT v2/favorites/mixes/{op} should ask for favourites write"
            );
            assert!(
                matches!(
                    host.account_write(Some("P"), &call("PUT", &url)),
                    NetVerdict::Respond { status: 503, .. }
                ),
                "approved PUT v2/favorites/mixes/{op} returns 503 when signed out"
            );
            assert!(
                matches!(
                    host.outbound(Some("P"), &call("POST", &url)),
                    NetVerdict::Deny(_)
                ),
                "POST v2/favorites/mixes/{op} must be denied"
            );
            let v1_url = format!("https://api.tidal.com/v1/favorites/mixes/{op}?mixIds=m1");
            assert!(
                matches!(
                    host.outbound(Some("P"), &call("PUT", &v1_url)),
                    NetVerdict::Deny(_)
                ),
                "PUT v1/favorites/mixes/{op} must be denied"
            );
        }
        assert!(matches!(
            host.outbound(
                Some("P"),
                &call("PUT", "https://api.tidal.com/v2/favorites/mixes/other")
            ),
            NetVerdict::Deny(_)
        ));

        // open_api_headers adds default Accept when caller omits it, and keeps custom Accept.
        let omitted = json!({"Authorization": "Bearer tidalfast-account", "Idempotency-Key": "k1"});
        let mut defaulted = open_api_headers(omitted.as_object().unwrap());
        defaulted.sort();
        assert_eq!(
            defaulted,
            [
                ("Accept".to_string(), "application/vnd.api+json".to_string()),
                ("Idempotency-Key".to_string(), "k1".to_string()),
            ]
        );
        let custom = json!({"accept": "application/json"});
        assert_eq!(
            open_api_headers(custom.as_object().unwrap()),
            [("accept".to_string(), "application/json".to_string())]
        );

        // In-flight dedup covers both playbackinfo and playbackinfopostpaywall.
        assert!(is_dedup_track_path("tracks/12345"));
        assert!(is_dedup_track_path("tracks/12345/playbackinfo"));
        assert!(is_dedup_track_path("tracks/12345/playbackinfopostpaywall"));
        assert!(is_dedup_track_path("tracks/12345/PLAYBACKINFOPOSTPAYWALL"));
        assert!(!is_dedup_track_path("tracks/12345/lyrics"));
        assert!(!is_dedup_track_path(
            "tracks/not-a-number/playbackinfopostpaywall"
        ));
    }
}
