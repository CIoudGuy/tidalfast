//! Shared playback-time tracking, tag normalization, and persistent atomic
//! scrobble queue used by both [`crate::lastfm`] and [`crate::listenbrainz`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::tidal_engine::{LocalState, LocalTrack, Playback};

/// Tracks of 30 seconds or shorter are ignored by Last.fm and ListenBrainz.
pub const MIN_TRACK_MS: u32 = 30_000;
/// Maximum scrobble listening threshold (4 minutes, per Last.fm and ListenBrainz rules).
pub const MAX_SCROBBLE_THRESHOLD_MS: u64 = 240_000;
/// Default scrobble threshold percentage (50%).
pub const DEFAULT_SCROBBLE_PERCENT: u8 = 50;
/// Minimum configurable scrobble percentage.
pub const MIN_SCROBBLE_PERCENT: u8 = 50;
/// Maximum configurable scrobble percentage.
pub const MAX_SCROBBLE_PERCENT: u8 = 95;
/// Maximum pending scrobbles retained on disk; oldest are dropped first.
pub const MAX_QUEUE: usize = 2_000;
/// Maximum scrobbles per batch request.
pub const MAX_BATCH: usize = 50;
/// Initial transient-failure backoff (60 seconds).
pub const FIRST_BACKOFF_MS: i64 = 60_000;
/// Maximum transient-failure backoff (1 hour).
pub const MAX_BACKOFF_MS: i64 = 3_600_000;
/// Pause duration after which resuming re-sends Now Playing.
const NOW_PLAYING_RESEND_AFTER_PAUSE_MS: i64 = 30_000;
/// Seeking back to within this window after scrobbling re-arms a fresh replay.
const REPLAY_RESTART_MAX_MS: u32 = 5_000;

/// User-configurable scrobbling preferences shared by Last.fm and ListenBrainz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrobbleOptions {
    pub now_playing: bool,
    pub sync_loved: bool,
    pub scrobble_percent: u8,
    pub scrobble_videos: bool,
    pub all_artists: bool,
    pub strip_remaster_tags: bool,
    pub strip_feat_tags: bool,
}

impl Default for ScrobbleOptions {
    fn default() -> Self {
        Self {
            now_playing: true,
            sync_loved: false,
            scrobble_percent: DEFAULT_SCROBBLE_PERCENT,
            scrobble_videos: false,
            all_artists: false,
            strip_remaster_tags: false,
            strip_feat_tags: false,
        }
    }
}

impl ScrobbleOptions {
    pub fn clamped_percent(self) -> u8 {
        self.scrobble_percent
            .clamp(MIN_SCROBBLE_PERCENT, MAX_SCROBBLE_PERCENT)
    }
}

/// Concise summary of the most recently accepted scrobble.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScrobbleSummary {
    pub artist: String,
    pub track: String,
    pub timestamp: i64,
}

/// Current Unix timestamp in milliseconds.
pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Exponential retry backoff: 60 s, 120 s, 240 s, ..., capped at 1 hour.
pub fn backoff_ms(failures: u32) -> i64 {
    if failures == 0 {
        return 0;
    }
    FIRST_BACKOFF_MS
        .saturating_mul(1i64 << failures.saturating_sub(1).min(10))
        .min(MAX_BACKOFF_MS)
}

/// Scrobble listening threshold at the standard 50% rule:
/// `min(duration / 2, 240 s)`, or `None` for tracks of 30 s or shorter.
pub fn scrobble_threshold_ms(duration_ms: u32) -> Option<u64> {
    scrobble_threshold_ms_with(duration_ms, DEFAULT_SCROBBLE_PERCENT)
}

/// Scrobble listening threshold at a custom percentage (`50..=95`),
/// capped at 4 minutes (`240 s`).
pub fn scrobble_threshold_ms_with(duration_ms: u32, percent: u8) -> Option<u64> {
    if duration_ms <= MIN_TRACK_MS {
        return None;
    }
    let pct = u64::from(percent.clamp(MIN_SCROBBLE_PERCENT, MAX_SCROBBLE_PERCENT));
    Some((u64::from(duration_ms) * pct / 100).min(MAX_SCROBBLE_THRESHOLD_MS))
}

fn is_year_word(word: &str) -> bool {
    word.len() == 4
        && word.bytes().all(|b| b.is_ascii_digit())
        && word
            .parse::<u16>()
            .is_ok_and(|y| (1900..=2099).contains(&y))
}

fn is_ordinal_word(word: &str) -> bool {
    let Some(digits) = word
        .strip_suffix("st")
        .or_else(|| word.strip_suffix("nd"))
        .or_else(|| word.strip_suffix("rd"))
        .or_else(|| word.strip_suffix("th"))
    else {
        return false;
    };
    !digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit())
}

fn is_edition_tag(tag: &str) -> bool {
    let words: Vec<String> = tag
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if words.is_empty() || words.len() > 8 {
        return false;
    }
    if matches!(
        words
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice(),
        ["explicit"]
            | ["clean"]
            | ["remaster"]
            | ["remastered"]
            | ["deluxe"]
            | ["super", "deluxe"]
            | ["expanded"]
            | ["reissue"]
            | ["reissued"]
            | ["anniversary"]
            | ["bonus", "track"]
            | ["bonus", "tracks"]
            | ["bonus", "track", "version"]
            | ["bonus", "track", "edition"]
            | ["bonus", "tracks", "edition"]
            | ["deluxe", "edition"]
            | ["deluxe", "version"]
            | ["super", "deluxe", "edition"]
            | ["super", "deluxe", "version"]
            | ["expanded", "edition"]
            | ["expanded", "version"]
            | ["special", "edition"]
            | ["special", "version"]
            | ["collector", "s", "edition"]
            | ["collectors", "edition"]
            | ["complete", "edition"]
            | ["complete", "version"]
            | ["anniversary", "edition"]
            | ["anniversary", "version"]
            | ["remastered", "edition"]
            | ["remastered", "version"]
            | ["digital", "remaster"]
            | ["digital", "remastered"]
            | ["standard", "edition"]
            | ["international", "edition"]
            | ["japan", "edition"]
            | ["japanese", "edition"]
            | ["uk", "edition"]
            | ["us", "edition"]
    ) {
        return true;
    }
    let has_trigger = words.iter().any(|w| {
        matches!(
            w.as_str(),
            "remaster" | "remastered" | "deluxe" | "reissue" | "reissued" | "anniversary"
        )
    });
    if !has_trigger {
        return false;
    }
    let has_creative_variant = words.iter().any(|w| {
        matches!(
            w.as_str(),
            "live"
                | "acoustic"
                | "remix"
                | "mix"
                | "demo"
                | "instrumental"
                | "karaoke"
                | "acapella"
                | "edit"
                | "cover"
                | "dub"
                | "session"
                | "unplugged"
                | "orchestral"
                | "symphonic"
                | "stripped"
                | "slowed"
                | "sped"
                | "feat"
                | "ft"
                | "with"
        )
    });
    if has_creative_variant {
        return false;
    }
    words.iter().all(|w| {
        is_year_word(w)
            || is_ordinal_word(w)
            || matches!(
                w.as_str(),
                "remaster"
                    | "remastered"
                    | "deluxe"
                    | "super"
                    | "expanded"
                    | "special"
                    | "reissue"
                    | "reissued"
                    | "anniversary"
                    | "edition"
                    | "version"
                    | "collector"
                    | "collectors"
                    | "s"
                    | "bonus"
                    | "track"
                    | "tracks"
                    | "digital"
                    | "audio"
                    | "hd"
                    | "hi"
                    | "res"
                    | "explicit"
                    | "clean"
                    | "complete"
                    | "ultimate"
                    | "legacy"
                    | "definitive"
                    | "box"
                    | "set"
                    | "disc"
                    | "cd"
                    | "lp"
                    | "master"
                    | "mastered"
                    | "stereo"
                    | "mono"
                    | "standard"
                    | "original"
            )
    })
}

fn is_feat_tag(tag: &str) -> bool {
    let trimmed = tag.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["feat.", "feat ", "ft.", "ft ", "featuring ", "with "] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && !rest.trim().is_empty()
        {
            return true;
        }
    }
    false
}

/// Strips trailing remaster, deluxe, reissue, anniversary, or explicit edition
/// suffixes while keeping creative variants such as `(Live)`, `(Acoustic)`,
/// `(Remix)`, `(Demo)`, and `(feat. ...)`.
pub fn clean_remaster_tag(text: &str) -> String {
    strip_trailing_tags(text, true, false)
}

/// Strips trailing featuring annotations such as `(feat. X)`, `[ft. X]`, or
/// ` feat. X` from a track title without emptying the title.
pub fn strip_feat_tag(text: &str) -> String {
    strip_trailing_tags(text, false, true)
}

/// Applies optional remaster/edition and featuring tag cleanup in one pass so
/// combined suffixes like `Song (feat. Guest) (2011 Remaster)` strip cleanly in
/// either order.
pub fn format_title(text: &str, strip_remaster: bool, strip_feat: bool) -> String {
    if !strip_remaster && !strip_feat {
        return text.trim().to_string();
    }
    strip_trailing_tags(text, strip_remaster, strip_feat)
}

fn strip_trailing_tags(text: &str, strip_remaster: bool, strip_feat: bool) -> String {
    let mut current = text.trim();
    loop {
        let mut stripped = None;
        for (open, close) in [('(', ')'), ('[', ']')] {
            if let Some(before_close) = current.strip_suffix(close)
                && let Some(open_idx) = before_close.rfind(open)
            {
                let inner = &before_close[open_idx + open.len_utf8()..];
                let prefix = before_close[..open_idx].trim_end();
                let matched =
                    (strip_remaster && is_edition_tag(inner)) || (strip_feat && is_feat_tag(inner));
                if !prefix.is_empty() && matched {
                    stripped = Some(prefix);
                    break;
                }
            }
        }
        if stripped.is_none()
            && strip_remaster
            && let Some((prefix, suffix)) = current.rsplit_once(" - ")
        {
            let prefix = prefix.trim_end();
            if !prefix.is_empty() && is_edition_tag(suffix) {
                stripped = Some(prefix);
            }
        }
        if stripped.is_none() && strip_feat {
            let lower = current.to_ascii_lowercase();
            for marker in [" feat. ", " feat ", " ft. ", " ft ", " featuring "] {
                if let Some(idx) = lower.rfind(marker) {
                    let prefix = current[..idx].trim_end();
                    let rest = current[idx + marker.len()..].trim();
                    if !prefix.is_empty() && !rest.is_empty() {
                        stripped = Some(prefix);
                        break;
                    }
                }
            }
        }
        match stripped {
            Some(next) if !next.is_empty() && next != current => current = next,
            _ => break,
        }
    }
    current.to_string()
}

/// Formats the artist string for scrobbling under `options`.
pub fn format_artist(
    artists: &[crate::api::models::ArtistRef],
    all_artists: bool,
) -> Option<String> {
    let names: Vec<&str> = artists
        .iter()
        .map(|a| a.name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    let first = *names.first()?;
    if all_artists && names.len() > 1 {
        Some(names.join(", "))
    } else {
        Some(first.to_string())
    }
}

/// Normalized track metadata eligible for scrobbling.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrobbleTrack {
    pub artist: String,
    pub track: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album_artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artist_names: Vec<String>,
    pub duration_ms: u32,
}

impl ScrobbleTrack {
    /// Extracts scrobble-eligible metadata from a [`LocalTrack`] with default options.
    pub fn from_local(track: &LocalTrack) -> Option<Self> {
        Self::from_local_with(track, ScrobbleOptions::default())
    }

    /// Extracts scrobble-eligible metadata from a [`LocalTrack`] under `options`.
    pub fn from_local_with(track: &LocalTrack, options: ScrobbleOptions) -> Option<Self> {
        if (track.is_video() && !options.scrobble_videos)
            || scrobble_threshold_ms_with(track.duration_ms, options.scrobble_percent).is_none()
        {
            return None;
        }
        let artist = format_artist(&track.artists, options.all_artists)?;
        let raw_title = track.title.trim();
        if raw_title.is_empty() {
            return None;
        }
        let title = format_title(
            raw_title,
            options.strip_remaster_tags,
            options.strip_feat_tags,
        );
        let raw_album = track.album.trim();
        let album = if raw_album.is_empty() {
            String::new()
        } else if options.strip_remaster_tags {
            clean_remaster_tag(raw_album)
        } else {
            raw_album.to_string()
        };
        let album_artist = track
            .album_artist
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_default();
        let isrc = track
            .isrc
            .as_deref()
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(str::to_ascii_uppercase);
        let artist_names: Vec<String> = track
            .artists
            .iter()
            .map(|a| a.name.trim())
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        Some(Self {
            artist,
            track: title,
            album,
            album_artist,
            track_number: track.track_number.filter(|&n| n > 0),
            disc_number: track.disc_number.filter(|&n| n > 0),
            isrc,
            origin_url: crate::util::open_tidal_url(&track.uri),
            artist_names,
            duration_ms: track.duration_ms,
        })
    }

    pub fn duration_secs(&self) -> u32 {
        self.duration_ms / 1000
    }
}

/// One queued scrobble awaiting delivery.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedScrobble {
    pub artist: String,
    pub track: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album_artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artist_names: Vec<String>,
    /// Unix timestamp (seconds) when playback of this track started.
    pub timestamp: i64,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub duration_secs: u32,
    /// Exact track duration in milliseconds, preserved for ListenBrainz
    /// `additional_info.duration_ms` without losing sub-second precision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

impl QueuedScrobble {
    pub fn from_track(track: &ScrobbleTrack, started_at_secs: i64) -> Self {
        Self {
            artist: track.artist.clone(),
            track: track.track.clone(),
            album: track.album.clone(),
            album_artist: track.album_artist.clone(),
            track_number: track.track_number,
            disc_number: track.disc_number,
            isrc: track.isrc.clone(),
            origin_url: track.origin_url.clone(),
            artist_names: track.artist_names.clone(),
            timestamp: started_at_secs,
            duration_secs: track.duration_secs(),
            duration_ms: (track.duration_ms > 0).then_some(track.duration_ms),
        }
    }

    /// Exact track duration in milliseconds, falling back to `duration_secs * 1000`
    /// for queued items written before `duration_ms` was stored.
    pub fn effective_duration_ms(&self) -> u32 {
        self.duration_ms
            .filter(|&ms| ms > 0)
            .unwrap_or_else(|| self.duration_secs.saturating_mul(1_000))
    }

    pub fn summary(&self) -> ScrobbleSummary {
        ScrobbleSummary {
            artist: self.artist.clone(),
            track: self.track.clone(),
            timestamp: self.timestamp,
        }
    }
}

// ---- playback time tracker -------------------------------------------------

/// How late the threshold's timer may be before its reading is not believed.
const TIMER_LATE_MS: i64 = 30_000;

struct ArmedTrack {
    sequence: u64,
    seek_sequence: u64,
    track: ScrobbleTrack,
    /// Unix seconds when active playback of this track first started.
    started_at_secs: Option<i64>,
    playing: bool,
    position_ms: u32,
    observed_ms: i64,
    segment_start_ms: u32,
    listened_ms: u64,
    now_playing_sent: bool,
    last_now_playing_ms: Option<i64>,
    now_playing_remaining_ms: u64,
    paused_at_ms: Option<i64>,
    scrobbled: bool,
}

impl ArmedTrack {
    fn position_at(&self, now_ms: i64) -> u32 {
        if !self.playing {
            return self.position_ms;
        }
        let elapsed = u32::try_from((now_ms - self.observed_ms).max(0)).unwrap_or(u32::MAX);
        let position = self.position_ms.saturating_add(elapsed);
        match self.track.duration_ms {
            0 => position,
            duration => position.min(duration),
        }
    }

    fn listened_ms_at(&self, now_ms: i64) -> u64 {
        if !self.playing {
            return self.listened_ms;
        }
        let current = self.position_at(now_ms);
        self.listened_ms + u64::from(current.saturating_sub(self.segment_start_ms))
    }

    /// Well past the time the threshold was due with no report since: the
    /// computer slept, and nothing says the music played.
    fn overslept(&self, now_ms: i64, percent: u8) -> bool {
        if !self.playing {
            return false;
        }
        let left = self
            .threshold_ms(percent)
            .saturating_sub(self.listened_ms_at(self.observed_ms));
        let due = self
            .observed_ms
            .saturating_add(i64::try_from(left).unwrap_or(i64::MAX));
        now_ms.saturating_sub(due) > TIMER_LATE_MS
    }

    fn threshold_ms(&self, percent: u8) -> u64 {
        scrobble_threshold_ms_with(self.track.duration_ms, percent).unwrap_or(u64::MAX)
    }

    fn remaining_until_threshold_ms(&self, now_ms: i64, percent: u8) -> Option<u64> {
        if self.scrobbled || !self.playing || self.overslept(now_ms, percent) {
            return None;
        }
        let listened = self.listened_ms_at(now_ms);
        Some(self.threshold_ms(percent).saturating_sub(listened))
    }

    fn start(&mut self, position_ms: u32, now_ms: i64) {
        if self.now_playing_sent {
            let long_pause = self
                .paused_at_ms
                .is_some_and(|at| now_ms.saturating_sub(at) >= NOW_PLAYING_RESEND_AFTER_PAUSE_MS);
            let expired = self.last_now_playing_ms.is_some_and(|sent| {
                now_ms.saturating_sub(sent) as u64 >= self.now_playing_remaining_ms
            });
            if long_pause || expired {
                self.now_playing_sent = false;
            }
        }
        self.paused_at_ms = None;
        self.started_at_secs.get_or_insert(now_ms / 1000);
        self.segment_start_ms = position_ms;
        self.playing = true;
    }

    fn stop(&mut self, position_ms: u32, now_ms: i64) {
        self.listened_ms += u64::from(position_ms.saturating_sub(self.segment_start_ms));
        self.playing = false;
        self.paused_at_ms = Some(now_ms);
    }

    fn rearm_for_replay(&mut self, position_ms: u32, now_ms: i64, playing: bool) {
        self.started_at_secs = None;
        self.listened_ms = 0;
        self.scrobbled = false;
        self.now_playing_sent = false;
        self.last_now_playing_ms = None;
        self.now_playing_remaining_ms = 0;
        self.paused_at_ms = None;
        self.playing = false;
        self.segment_start_ms = position_ms;
        if playing {
            self.start(position_ms, now_ms);
        }
    }

    fn to_scrobble(&self, now_ms: i64) -> QueuedScrobble {
        let started = self.started_at_secs.unwrap_or(now_ms / 1000);
        QueuedScrobble::from_track(&self.track, started)
    }

    fn finish(mut self, now_ms: i64, percent: u8) -> Option<QueuedScrobble> {
        if self.playing {
            // The engine reports once a second while playing; a long silence
            // means the computer slept and the music did not advance.
            if now_ms.saturating_sub(self.observed_ms) > TIMER_LATE_MS {
                self.stop(self.position_ms, self.observed_ms);
            } else {
                let position = self.position_at(now_ms);
                self.stop(position, now_ms);
            }
        }
        if !self.scrobbled
            && self.started_at_secs.is_some()
            && self.listened_ms >= self.threshold_ms(percent)
        {
            Some(self.to_scrobble(now_ms))
        } else {
            None
        }
    }
}

/// Tracks active listening duration across play, pause, seek, stop, and replay.
///
/// Mirrors [`crate::play_report::listen::ListenTracker`]: paused, stopped,
/// loading, and seeked-over time never count toward the scrobble threshold.
#[derive(Default)]
pub struct PlayTracker {
    options: ScrobbleOptions,
    current: Option<ArmedTrack>,
}

impl PlayTracker {
    pub fn with_options(options: ScrobbleOptions) -> Self {
        Self {
            options,
            current: None,
        }
    }

    pub fn options(&self) -> ScrobbleOptions {
        self.options
    }

    pub fn set_options(&mut self, options: ScrobbleOptions) {
        self.options = options;
    }

    /// Processes one engine state snapshot at `now_ms` (Unix ms).
    ///
    /// Returns a [`QueuedScrobble`] if an outgoing track just ended or stopped
    /// after reaching its threshold without having been scrobbled yet.
    pub fn observe(&mut self, state: &LocalState, now_ms: i64) -> Option<QueuedScrobble> {
        let percent = self.options.clamped_percent();
        let active = state.track.is_some() && state.playback != Playback::Stopped;
        let same = self
            .current
            .as_ref()
            .is_some_and(|armed| active && armed.sequence == state.track_sequence);
        let finished = if same {
            None
        } else {
            self.current
                .take()
                .and_then(|armed| armed.finish(now_ms, percent))
        };
        if !active {
            return finished;
        }
        let position = state.position_now();
        let Some(track) = state.track.as_ref() else {
            return finished;
        };
        if self.current.is_none() {
            let Some(scrobble_track) = ScrobbleTrack::from_local_with(track, self.options) else {
                return finished;
            };
            self.current = Some(ArmedTrack {
                sequence: state.track_sequence,
                seek_sequence: state.seek_sequence,
                track: scrobble_track,
                started_at_secs: None,
                playing: false,
                position_ms: position,
                observed_ms: now_ms,
                segment_start_ms: position,
                listened_ms: 0,
                now_playing_sent: false,
                last_now_playing_ms: None,
                now_playing_remaining_ms: 0,
                paused_at_ms: None,
                scrobbled: false,
            });
        }
        let Some(armed) = self.current.as_mut() else {
            return finished;
        };
        let playing = state.playback == Playback::Playing && !state.loading;
        let expected = armed.position_at(now_ms);
        let seek_changed = state.seek_sequence != armed.seek_sequence;
        let seeked =
            seek_changed || (armed.playing && playing && position.saturating_add(3_000) < expected);
        // If the listener already scrobbled this track and explicitly restarted
        // it back to the beginning (e.g. Previous > 3 s in or dragging to 0:00),
        // re-arm a fresh play so full manual replays scrobble too.
        if armed.scrobbled && seek_changed && position <= REPLAY_RESTART_MAX_MS {
            armed.rearm_for_replay(position, now_ms, playing);
        } else if seeked {
            if armed.playing {
                // Behind the clock with no seek and no jump back: the music
                // only got this far (the computer slept).
                let slept = !seek_changed && position >= armed.position_ms;
                let reached = if slept {
                    position.min(expected)
                } else {
                    expected
                };
                armed.stop(reached, now_ms);
            }
            if playing {
                armed.start(position, now_ms);
            }
        } else if playing && !armed.playing {
            armed.start(position, now_ms);
        } else if !playing && armed.playing {
            armed.stop(position.max(armed.segment_start_ms), now_ms);
        }
        armed.seek_sequence = state.seek_sequence;
        armed.position_ms = position;
        armed.observed_ms = now_ms;
        finished
    }

    /// Finalizes the active track on shutdown or session end.
    pub fn finish(&mut self, now_ms: i64) -> Option<QueuedScrobble> {
        let percent = self.options.clamped_percent();
        self.current
            .take()
            .and_then(|armed| armed.finish(now_ms, percent))
    }

    /// Returns the track for Now Playing if actively playing, enabled, and
    /// not yet reported (or expired after a pause). Callers MUST only invoke
    /// this when credentials/session are ready.
    pub fn take_now_playing_if_ready(&mut self) -> Option<ScrobbleTrack> {
        self.take_now_playing_at(now_ms())
    }

    pub fn take_now_playing_at(&mut self, now_ms: i64) -> Option<ScrobbleTrack> {
        if !self.options.now_playing {
            return None;
        }
        let armed = self.current.as_mut()?;
        if armed.playing && !armed.now_playing_sent {
            armed.now_playing_sent = true;
            armed.last_now_playing_ms = Some(now_ms);
            armed.now_playing_remaining_ms = u64::from(
                armed
                    .track
                    .duration_ms
                    .saturating_sub(armed.position_at(now_ms)),
            );
            Some(armed.track.clone())
        } else {
            None
        }
    }

    /// Returns the scrobble if the active track has reached its threshold and
    /// has not been scrobbled yet. Callers MUST only invoke this when
    /// credentials/session are ready.
    pub fn take_scrobble_if_ready(&mut self, now_ms: i64) -> Option<QueuedScrobble> {
        let percent = self.options.clamped_percent();
        let armed = self.current.as_mut()?;
        if !armed.scrobbled
            && armed.started_at_secs.is_some()
            && !armed.overslept(now_ms, percent)
            && armed.listened_ms_at(now_ms) >= armed.threshold_ms(percent)
        {
            armed.scrobbled = true;
            Some(armed.to_scrobble(now_ms))
        } else {
            None
        }
    }

    /// Milliseconds remaining until the active playing track reaches its
    /// scrobble threshold, or `None` if idle, paused, stopped, or already scrobbled.
    pub fn next_threshold_in_ms(&self, now_ms: i64) -> Option<u64> {
        let percent = self.options.clamped_percent();
        self.current
            .as_ref()
            // No timer for one that overslept: the next report decides.
            .filter(|armed| !armed.overslept(now_ms, percent))
            .and_then(|armed| armed.remaining_until_threshold_ms(now_ms, percent))
    }
}

// ---- persistent scrobble queue ---------------------------------------------

const QUEUE_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct QueueFile {
    version: u32,
    items: Vec<QueuedScrobble>,
}

/// In-memory scrobble queue backed by an atomic JSON file.
///
/// The file is loaded once at startup and deleted when empty so there is zero
/// idle disk I/O and `[]` is never left behind.
#[derive(Default)]
pub struct ScrobbleQueue {
    path: Option<PathBuf>,
    items: Vec<QueuedScrobble>,
    dirty: bool,
}

impl ScrobbleQueue {
    pub fn empty_at(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            items: Vec::new(),
            dirty: false,
        }
    }

    pub fn load(path: &Path) -> Self {
        let items = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<QueueFile>(&text).ok())
            .filter(|file| file.version == QUEUE_VERSION)
            .map(|file| {
                let mut items = file.items;
                if items.len() > MAX_QUEUE {
                    let excess = items.len() - MAX_QUEUE;
                    items.drain(..excess);
                }
                items
            })
            .unwrap_or_default();
        Self {
            path: Some(path.to_path_buf()),
            items,
            dirty: false,
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> &[QueuedScrobble] {
        &self.items
    }

    pub fn push(&mut self, item: QueuedScrobble) {
        if self.items.iter().any(|existing| {
            existing.timestamp == item.timestamp
                && existing.artist == item.artist
                && existing.track == item.track
        }) {
            return;
        }
        self.items.push(item);
        if self.items.len() > MAX_QUEUE {
            let excess = self.items.len() - MAX_QUEUE;
            self.items.drain(..excess);
        }
        self.dirty = true;
    }

    /// Drops queued entries older than `max_age_secs` relative to `now_secs`.
    pub fn prune_older_than(&mut self, now_secs: i64, max_age_secs: i64) -> usize {
        let before = self.items.len();
        self.items
            .retain(|item| now_secs.saturating_sub(item.timestamp) <= max_age_secs);
        let dropped = before.saturating_sub(self.items.len());
        if dropped > 0 {
            self.dirty = true;
        }
        dropped
    }

    pub fn next_batch(&self) -> &[QueuedScrobble] {
        let count = self.items.len().min(MAX_BATCH);
        &self.items[..count]
    }

    pub fn ack_batch(&mut self, count: usize) {
        let take = count.min(self.items.len());
        if take > 0 {
            self.items.drain(..take);
            self.dirty = true;
        }
    }

    pub fn clear(&mut self) {
        if !self.items.is_empty() || self.path.as_ref().is_some_and(|p| p.exists()) {
            self.items.clear();
            self.dirty = true;
        }
    }

    /// Persists pending scrobbles atomically when modified, or deletes the
    /// queue file once empty.
    pub fn save(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        if !self.dirty {
            return;
        }
        let result = if self.items.is_empty() {
            match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            let file = QueueFile {
                version: QUEUE_VERSION,
                items: self.items.clone(),
            };
            serde_json::to_string(&file)
                .map_err(std::io::Error::other)
                .and_then(|text| fastframe_file::write(path, text))
        };
        match result {
            Ok(()) => self.dirty = false,
            Err(error) => log::warn!("unable to save scrobble queue: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::ArtistRef;

    fn song(id: &str, duration_ms: u32, artists: &[&str], album: &str) -> LocalTrack {
        LocalTrack {
            uri: format!("tidal:track:{id}"),
            title: format!("Song {id}"),
            artists: artists
                .iter()
                .map(|name| ArtistRef {
                    name: (*name).to_string(),
                    ..ArtistRef::default()
                })
                .collect(),
            album: album.to_string(),
            album_artist: Some("Album Artist".into()),
            track_number: Some(4),
            isrc: Some("USRC17507839".into()),
            duration_ms,
            ..LocalTrack::default()
        }
    }

    #[test]
    fn remaster_and_feat_cleaners_preserve_creative_variants_and_never_empty() {
        assert_eq!(
            clean_remaster_tag("Bohemian Rhapsody - Remastered 2011"),
            "Bohemian Rhapsody"
        );
        assert_eq!(clean_remaster_tag("Dreams (2004 Remaster)"), "Dreams");
        assert_eq!(clean_remaster_tag("Rumours (Super Deluxe)"), "Rumours");
        assert_eq!(
            clean_remaster_tag("Thriller (25th Anniversary Edition) [Explicit]"),
            "Thriller"
        );
        assert_eq!(
            clean_remaster_tag("Hotel California (Live) (2013 Remaster)"),
            "Hotel California (Live)"
        );
        // Creative variants must stay untouched.
        assert_eq!(clean_remaster_tag("Song (Acoustic)"), "Song (Acoustic)");
        assert_eq!(
            clean_remaster_tag("Song (Live at Wembley)"),
            "Song (Live at Wembley)"
        );
        assert_eq!(
            clean_remaster_tag("Come Together (2019 Mix)"),
            "Come Together (2019 Mix)"
        );
        assert_eq!(
            clean_remaster_tag("Song (feat. Guest)"),
            "Song (feat. Guest)"
        );
        assert_eq!(clean_remaster_tag("Remastered"), "Remastered");

        // Feat stripping works across parenthesized, bracketed, and inline forms.
        assert_eq!(strip_feat_tag("Starboy (feat. Daft Punk)"), "Starboy");
        assert_eq!(strip_feat_tag("Track [ft. Guest]"), "Track");
        assert_eq!(strip_feat_tag("Track feat. Guest"), "Track");
        assert_eq!(strip_feat_tag("feat. Only"), "feat. Only");

        // Combined cleaning handles either ordering.
        assert_eq!(
            format_title("Track (feat. Guest) (2020 Remaster)", true, true),
            "Track"
        );
        assert_eq!(
            format_title("Track (2020 Remaster) (feat. Guest)", true, true),
            "Track"
        );
    }

    #[test]
    fn options_control_threshold_artists_videos_and_metadata_fields() {
        let mut local = song(
            "1",
            200_000,
            &["Primary", "Guest"],
            "Album (Deluxe Edition)",
        );
        local.title = "Title (feat. Guest) (2015 Remaster)".into();

        // Default: primary artist, raw tags, 50% threshold.
        let def = ScrobbleTrack::from_local(&local).unwrap();
        assert_eq!(def.artist, "Primary");
        assert_eq!(def.track, "Title (feat. Guest) (2015 Remaster)");
        assert_eq!(def.album, "Album (Deluxe Edition)");
        assert_eq!(def.album_artist, "Album Artist");
        assert_eq!(def.track_number, Some(4));
        assert_eq!(def.isrc.as_deref(), Some("USRC17507839"));
        assert_eq!(scrobble_threshold_ms_with(200_000, 50), Some(100_000));
        assert_eq!(scrobble_threshold_ms_with(200_000, 80), Some(160_000));
        assert_eq!(scrobble_threshold_ms_with(600_000, 90), Some(240_000));

        // All artists + tag cleaning.
        let opts = ScrobbleOptions {
            all_artists: true,
            strip_remaster_tags: true,
            strip_feat_tags: true,
            scrobble_videos: true,
            scrobble_percent: 75,
            ..ScrobbleOptions::default()
        };
        let custom = ScrobbleTrack::from_local_with(&local, opts).unwrap();
        assert_eq!(custom.artist, "Primary, Guest");
        assert_eq!(custom.track, "Title");
        assert_eq!(custom.album, "Album");

        // Music video accepted only when scrobble_videos is true.
        let video = LocalTrack {
            uri: "tidal:video:99".into(),
            title: "Live Clip".into(),
            artists: vec![ArtistRef {
                name: "Band".into(),
                ..ArtistRef::default()
            }],
            duration_ms: 180_000,
            ..LocalTrack::default()
        };
        assert!(ScrobbleTrack::from_local(&video).is_none());
        assert!(ScrobbleTrack::from_local_with(&video, opts).is_some());
    }

    #[test]
    fn tracker_rearms_on_manual_replay_and_resends_now_playing_after_long_pause() {
        let mut tracker = PlayTracker::default();
        let base = 1_760_000_000_000i64;
        let track = song("10", 120_000, &["Artist"], "Album");
        let mut state = LocalState {
            track: Some(track),
            track_sequence: 1,
            seek_sequence: 0,
            playback: Playback::Playing,
            loading: false,
            position_ms: 0,
            ..LocalState::default()
        };
        tracker.observe(&state, base);
        assert!(tracker.take_now_playing_at(base).is_some());
        assert!(tracker.take_now_playing_at(base + 1_000).is_none());

        // Long pause (45 s) causes resume to re-send Now Playing.
        state.playback = Playback::Paused;
        state.position_ms = 20_000;
        tracker.observe(&state, base + 20_000);
        state.playback = Playback::Playing;
        tracker.observe(&state, base + 65_000);
        assert!(
            tracker.take_now_playing_at(base + 65_000).is_some(),
            "resuming after >= 30 s pause should refresh Now Playing"
        );

        // Complete first scrobble (20 s + 40 s = 60 s = 50% of 120 s).
        assert!(tracker.take_scrobble_if_ready(base + 105_000).is_some());
        assert!(tracker.take_scrobble_if_ready(base + 110_000).is_none());

        // User presses Previous (> 3 s in) / seeks to 0:00 to replay the track.
        state.seek_sequence = 1;
        state.position_ms = 0;
        tracker.observe(&state, base + 120_000);
        assert!(
            tracker.take_now_playing_at(base + 120_000).is_some(),
            "manual replay should re-send Now Playing"
        );
        assert!(tracker.take_scrobble_if_ready(base + 179_000).is_none());
        assert!(
            tracker.take_scrobble_if_ready(base + 180_000).is_some(),
            "full manual replay should scrobble a second time"
        );
    }

    #[test]
    fn queue_prunes_entries_older_than_max_age() {
        let mut q = ScrobbleQueue::default();
        let now = 1_760_000_000i64;
        q.push(QueuedScrobble {
            artist: "Old".into(),
            track: "Expired".into(),
            timestamp: now - 15 * 86_400,
            duration_secs: 180,
            ..QueuedScrobble::default()
        });
        q.push(QueuedScrobble {
            artist: "Fresh".into(),
            track: "Recent".into(),
            timestamp: now - 3_600,
            duration_secs: 180,
            ..QueuedScrobble::default()
        });
        let dropped = q.prune_older_than(now, 14 * 86_400);
        assert_eq!(dropped, 1);
        assert_eq!(q.len(), 1);
        assert_eq!(q.items()[0].track, "Recent");
    }

    #[test]
    fn queued_scrobble_round_trips_extended_fields_and_reads_legacy_json() {
        let mut local = song("42", 214_678, &["Daft Punk", "Pharrell Williams"], "RAM");
        local.disc_number = Some(2);
        let track = ScrobbleTrack::from_local(&local).unwrap();
        assert_eq!(track.disc_number, Some(2));
        assert_eq!(
            track.origin_url.as_deref(),
            Some("https://tidal.com/browse/track/42")
        );
        assert_eq!(track.artist_names, vec!["Daft Punk", "Pharrell Williams"]);

        let queued = QueuedScrobble::from_track(&track, 1_760_000_123);
        assert_eq!(queued.duration_secs, 214);
        assert_eq!(queued.duration_ms, Some(214_678));
        assert_eq!(queued.effective_duration_ms(), 214_678);

        let encoded = serde_json::to_string(&queued).unwrap();
        let decoded: QueuedScrobble = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, queued);

        let legacy = r#"{"artist":"Daft Punk","track":"Aerodynamic","album":"Discovery","timestamp":1760000000,"duration_secs":207}"#;
        let parsed: QueuedScrobble = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.disc_number, None);
        assert_eq!(parsed.origin_url, None);
        assert!(parsed.artist_names.is_empty());
        assert_eq!(parsed.duration_ms, None);
        assert_eq!(parsed.effective_duration_ms(), 207_000);
    }

    #[test]
    fn a_computer_that_slept_does_not_scrobble_the_song() {
        let base = 1_760_000_000_000;
        let mut state = LocalState {
            track: Some(song("1", 180_000, &["A"], "R")),
            track_sequence: 1,
            playback: Playback::Playing,
            ..LocalState::default()
        };
        let playing = |tracker: &mut PlayTracker| {
            let mut state = state.clone();
            state.position_ms = 0;
            assert!(tracker.observe(&state, base).is_none());
            state.position_ms = 5_000;
            assert!(tracker.observe(&state, base + 5_000).is_none());
        };
        // The timer for the threshold fires on waking, before any report.
        let mut tracker = PlayTracker::default();
        playing(&mut tracker);
        assert!(tracker.take_scrobble_if_ready(base + 3_600_000).is_none());
        assert_eq!(tracker.next_threshold_in_ms(base + 3_600_000), None);
        // And the first report after it says where the music really is.
        let mut tracker = PlayTracker::default();
        playing(&mut tracker);
        state.position_ms = 6_000;
        assert!(tracker.observe(&state, base + 3_600_000).is_none());
        assert!(tracker.finish(base + 3_600_000).is_none());
    }

    /// Waking from sleep straight into a track change, Stop, or quit/sign-out
    /// must not extrapolate the slept hour into a false scrobble.
    #[test]
    fn waking_into_track_change_stop_or_quit_does_not_emit_false_scrobble() {
        let base = 1_760_000_000_000i64;
        let start = || {
            let mut tracker = PlayTracker::default();
            let mut state = LocalState {
                track: Some(song("1", 180_000, &["A"], "R")),
                track_sequence: 1,
                playback: Playback::Playing,
                position_ms: 0,
                ..LocalState::default()
            };
            assert!(tracker.observe(&state, base).is_none());
            state.position_ms = 5_000;
            assert!(tracker.observe(&state, base + 5_000).is_none());
            tracker
        };

        // Wake and immediately skip to track 2.
        let mut skip = start();
        let next = LocalState {
            track: Some(song("2", 200_000, &["A"], "R")),
            track_sequence: 2,
            playback: Playback::Playing,
            position_ms: 0,
            ..LocalState::default()
        };
        assert!(skip.observe(&next, base + 3_600_000).is_none());

        // Wake and immediately stop playback.
        let mut stop = start();
        let stopped = LocalState {
            track: None,
            track_sequence: 1,
            playback: Playback::Stopped,
            ..LocalState::default()
        };
        assert!(stop.observe(&stopped, base + 3_600_000).is_none());

        // Wake and quit / sign out before another progress tick arrives.
        let mut quit = start();
        assert!(quit.finish(base + 3_600_000).is_none());

        // A track that already crossed the threshold *before* sleeping still
        // scrobbles cleanly when waking into quit / skip / stop.
        let mut earned = PlayTracker::default();
        let mut state = LocalState {
            track: Some(song("3", 180_000, &["A"], "R")),
            track_sequence: 1,
            playback: Playback::Playing,
            position_ms: 0,
            ..LocalState::default()
        };
        assert!(earned.observe(&state, base).is_none());
        state.position_ms = 95_000;
        assert!(earned.observe(&state, base + 95_000).is_none());
        let scrobble = earned
            .finish(base + 3_600_000)
            .expect("already-earned pre-sleep playback must still scrobble on wake");
        assert_eq!(scrobble.track, "Song 3");
    }
}
