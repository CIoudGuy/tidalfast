//! My Activity: TIDAL's monthly top artists, and Tidalfast's own count of
//! this month's listening beside them.
//!
//! The numbers on TIDAL's cards are TIDAL's own, from the private v2
//! `my-activity` endpoints (docs/_reference/tidal-activity.md). This module
//! keeps what has been read, decides what to ask for next, and turns
//! TIDAL's tolerant models into what the pages draw. Views mark what they
//! show; the app sends [`ActivityState::take_commands`] after drawing.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::api::models::Image;
use crate::api::tidal::activity::{ActivityMonth, TopArtistsReport};
use crate::backend::{ActivityQuery, ActivityReply, Command, StatsQuery, StatsRange, StatsReport};
use crate::model::Loadable;

/// How many artists TIDAL's list shows.
pub const TOP_ARTISTS: usize = 25;
/// How many items each Tidalfast local top list shows.
pub const LOCAL_TOP_TRACKS: usize = 20;

/// Time range selector for Tidalfast's local listening stats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocalRange {
    Today,
    Last7Days,
    #[default]
    ThisMonth,
    ThisYear,
    AllTime,
}

impl LocalRange {
    pub const ALL: [Self; 5] = [
        Self::Today,
        Self::Last7Days,
        Self::ThisMonth,
        Self::ThisYear,
        Self::AllTime,
    ];

    pub fn stats_range(self) -> StatsRange {
        match self {
            Self::Today => StatsRange::Today,
            Self::Last7Days => StatsRange::LastDays(7),
            Self::ThisMonth => StatsRange::ThisMonth,
            Self::ThisYear => StatsRange::ThisYear,
            Self::AllTime => StatsRange::AllTime,
        }
    }

    pub fn granularity(self) -> crate::backend::StatsGranularity {
        match self {
            Self::Today | Self::Last7Days | Self::ThisMonth => {
                crate::backend::StatsGranularity::Day
            }
            Self::ThisYear | Self::AllTime => crate::backend::StatsGranularity::Month,
        }
    }

    pub fn query(self, top: usize) -> StatsQuery {
        StatsQuery {
            range: self.stats_range(),
            granularity: self.granularity(),
            top,
        }
    }
}

/// Active list tab under Tidalfast's local listening section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocalTab {
    #[default]
    Tracks,
    Artists,
    Albums,
    Recent,
}

impl LocalTab {
    pub const ALL: [Self; 4] = [Self::Tracks, Self::Artists, Self::Albums, Self::Recent];
}

/// Sort order for Tidalfast's local top lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocalSort {
    #[default]
    Streams,
    Time,
}

/// A calendar month.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MonthKey {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
}

impl MonthKey {
    pub fn new(year: i32, month: u32) -> Option<Self> {
        (1..=12).contains(&month).then_some(Self { year, month })
    }

    pub fn of(date: Date) -> Self {
        Self {
            year: i32::from(date.year()),
            month: date.month() as u32,
        }
    }

    fn from_tidal(month: &ActivityMonth) -> Option<Self> {
        let year = i32::try_from(month.year?).ok()?;
        let number = u32::try_from(month.month?).ok()?;
        Self::new(year, number)
    }

    /// The month before.
    pub fn previous(self) -> Self {
        if self.month == 1 {
            Self {
                year: self.year - 1,
                month: 12,
            }
        } else {
            Self {
                year: self.year,
                month: self.month - 1,
            }
        }
    }

    pub fn days(self) -> u32 {
        Date::new(self.year as i16, self.month as i8, 1)
            .map_or(30, |date| date.days_in_month() as u32)
    }
}

/// Days left in `today`'s month after today, and how far through the month
/// today is, 0 to 1: TIDAL's "17 DAYS LEFT" and its bar.
pub fn month_progress(today: Date) -> (u32, f32) {
    let days = MonthKey::of(today).days().max(1);
    let day = (today.day() as u32).min(days);
    (days - day, day as f32 / days as f32)
}

/// An artist in a month's ranking.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RankedArtist {
    pub id: String,
    pub name: String,
    pub streams: u64,
    /// The artist's own picture only: the cards show a microphone without
    /// one, as TIDAL does.
    pub picture: Vec<Image>,
    /// The picture, or an album cover when the artist has none: the list.
    pub thumbnail: Vec<Image>,
    /// TIDAL's vibrant colour for the picture, which tints the cards.
    pub color: Option<[u8; 3]>,
}

impl RankedArtist {
    pub fn uri(&self) -> String {
        crate::api::tidal::convert::uri("artist", &self.id)
    }
}

/// One month's report as the pages draw it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MonthReport {
    pub artists: Vec<RankedArtist>,
    /// TIDAL's count of days until the month closes, while it runs.
    pub days_left: Option<u32>,
    /// TIDAL's note under the list and its link.
    pub disclaimer: Option<(String, String)>,
}

/// `#rrggbb` or `#rgb`.
pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim().strip_prefix('#')?;
    let channel = |range: std::ops::Range<usize>| u8::from_str_radix(hex.get(range)?, 16).ok();
    match hex.len() {
        6 | 8 => Some([channel(0..2)?, channel(2..4)?, channel(4..6)?]),
        3 => {
            let [r, g, b] = [channel(0..1)?, channel(1..2)?, channel(2..3)?];
            Some([r * 17, g * 17, b * 17])
        }
        _ => None,
    }
}

impl MonthReport {
    pub fn from_tidal(report: &TopArtistsReport) -> Self {
        let mut artists: Vec<RankedArtist> = report
            .artists
            .iter()
            .filter(|entry| !entry.artist.name.is_empty())
            .map(|entry| {
                let artist = &entry.artist;
                let picture = artist.picture.as_deref().filter(|uuid| !uuid.is_empty());
                let cover = artist
                    .selected_album_cover_fallback
                    .as_deref()
                    .filter(|uuid| !uuid.is_empty());
                RankedArtist {
                    id: artist.id.clone(),
                    name: artist.name.clone(),
                    streams: entry.nr_of_streams.unwrap_or(0).max(0) as u64,
                    picture: crate::api::tidal::convert::artist_images(picture, None),
                    thumbnail: crate::api::tidal::convert::artist_images(picture, cover),
                    color: artist.vibrant_color.as_deref().and_then(parse_color),
                }
            })
            .collect();
        // No full list: the card's summary still names the leaders.
        if artists.is_empty()
            && let Some(card) = &report.activity
        {
            artists = card
                .artists
                .iter()
                .filter(|artist| !artist.name.is_empty())
                .map(|artist| RankedArtist {
                    id: artist.id.clone(),
                    name: artist.name.clone(),
                    streams: artist.nr_of_streams.unwrap_or(0).max(0) as u64,
                    ..RankedArtist::default()
                })
                .collect();
        }
        // TIDAL ranks them; a stable sort keeps its order among equals.
        artists.sort_by_key(|artist| std::cmp::Reverse(artist.streams));
        artists.truncate(TOP_ARTISTS);
        let days_left = report
            .activity
            .as_ref()
            .and_then(|card| card.total_nr_of_days_left)
            .and_then(|days| u32::try_from(days).ok());
        let disclaimer = report
            .disclaimers
            .iter()
            .find(|note| !note.text.trim().is_empty())
            .map(|note| {
                // "Learn more" opens the address: only a web page.
                let url = note.url.trim();
                let url = if crate::opener::web_address(url).is_some() {
                    url.to_string()
                } else {
                    String::new()
                };
                (note.text.trim().to_string(), url)
            });
        Self {
            artists,
            days_left,
            disclaimer,
        }
    }
}

/// Copying a card's picture: the hero is drawn once without its Share
/// button, captured, and cropped.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Share {
    #[default]
    Idle,
    /// Asked for; the next frame that shows the whole hero captures it.
    Requested { since: f64 },
    /// The capture was asked for; the picture comes as an input event.
    Capturing {
        rect: egui::Rect,
        pixels_per_point: f32,
        since: f64,
    },
}

/// `rect` (points) out of a picture of the whole window.
pub fn crop(
    window: &egui::ColorImage,
    rect: egui::Rect,
    pixels_per_point: f32,
) -> Option<egui::ColorImage> {
    let [width, height] = window.size;
    let to_px = |value: f32, limit: usize| {
        ((value * pixels_per_point).round().max(0.0) as usize).min(limit)
    };
    let (left, right) = (to_px(rect.left(), width), to_px(rect.right(), width));
    let (top, bottom) = (to_px(rect.top(), height), to_px(rect.bottom(), height));
    if right <= left || bottom <= top {
        return None;
    }
    let mut pixels = Vec::with_capacity((right - left) * (bottom - top));
    for row in top..bottom {
        pixels.extend_from_slice(&window.pixels[row * width + left..row * width + right]);
    }
    Some(egui::ColorImage::new([right - left, bottom - top], pixels))
}

/// Maximum resolved artwork entries retained per entity kind in [`ActivityArtCache`].
const MAX_ART_CACHE: usize = 2048;
/// Cooldown after a transient artwork lookup error (429, 5xx, network blip)
/// before retrying uncached rows automatically.
const TRANSIENT_RETRY_COOLDOWN: Duration = Duration::from_secs(15);
const ART_CACHE_VERSION: u32 = 1;

/// Outcome of one background artwork lookup for local My Activity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtLookup {
    /// Found a usable image URL.
    Found(String),
    /// Confirmed absent on TIDAL (404/400/410 or item carries no artwork).
    Missing,
    /// Temporary error (network, 429, 5xx, auth not ready): never cached as missing.
    Transient,
}

#[derive(Default, Serialize, Deserialize)]
struct PersistedArtCache {
    #[serde(default)]
    v: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    #[serde(default)]
    tracks: HashMap<String, String>,
    #[serde(default)]
    albums: HashMap<String, String>,
    #[serde(default)]
    artists: HashMap<String, String>,
}

/// Session + disk cache of resolved artwork URLs for local My Activity rows
/// (`Tracks`, `Artists`, `Albums`, `Recent`), populated from disk and already-loaded
/// local caches first and filled by deduplicated background TIDAL lookups.
#[derive(Debug, Default)]
pub struct ActivityArtCache {
    /// TIDAL account ID that populated this cache (`None` for legacy v1 files
    /// written before account tagging).
    pub account: Option<String>,
    /// Monotonic generation bumped whenever the cache is wiped or reconnected so
    /// stale background `Event::ActivityArt` responses cannot repopulate it.
    pub generation: u64,
    pub tracks: HashMap<String, Option<String>>,
    pub albums: HashMap<String, Option<String>>,
    pub artists: HashMap<String, Option<String>>,
    pub tracks_in_flight: HashSet<String>,
    pub albums_in_flight: HashSet<String>,
    pub artists_in_flight: HashSet<String>,
    /// Cooldown deadline after a transient backend failure so retries never spam.
    pub retry_after: Option<Instant>,
    /// Fingerprint of the last in-memory cache seed so offline/disconnected frames
    /// skip O(N) rescans.
    pub seed_stamp: u64,
}

impl ActivityArtCache {
    /// Loads previously resolved artwork URLs from disk (ignoring missing or
    /// corrupt cache files).
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(saved) = serde_json::from_str::<PersistedArtCache>(&raw) else {
            return Self::default();
        };
        if saved.v != ART_CACHE_VERSION {
            return Self::default();
        }
        let mut cache = Self {
            account: saved.account.filter(|s| !s.is_empty()),
            tracks: saved
                .tracks
                .into_iter()
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .take(MAX_ART_CACHE)
                .map(|(k, v)| (k, Some(v)))
                .collect(),
            albums: saved
                .albums
                .into_iter()
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .take(MAX_ART_CACHE)
                .map(|(k, v)| (k, Some(v)))
                .collect(),
            artists: saved
                .artists
                .into_iter()
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .take(MAX_ART_CACHE)
                .map(|(k, v)| (k, Some(v)))
                .collect(),
            ..Self::default()
        };
        cache.trim_to_cap();
        cache
    }

    /// Saves resolved (`Some(url)`) entries atomically to disk so restarts render
    /// local My Activity artwork immediately without redundant TIDAL lookups.
    pub fn save(&self, path: &Path) {
        let payload = PersistedArtCache {
            v: ART_CACHE_VERSION,
            account: self.account.clone().filter(|s| !s.is_empty()),
            tracks: self
                .tracks
                .iter()
                .filter_map(|(k, v)| v.as_ref().map(|url| (k.clone(), url.clone())))
                .collect(),
            albums: self
                .albums
                .iter()
                .filter_map(|(k, v)| v.as_ref().map(|url| (k.clone(), url.clone())))
                .collect(),
            artists: self
                .artists
                .iter()
                .filter_map(|(k, v)| v.as_ref().map(|url| (k.clone(), url.clone())))
                .collect(),
        };
        if let Ok(json) = serde_json::to_string(&payload)
            && let Err(error) = fastframe_file::write(path, json)
        {
            log::debug!("unable to save activity art cache: {error}");
        }
    }

    /// Clears transient in-flight markers and retry state (for example on
    /// reconnect) while keeping resolved URLs and advancing `generation`.
    pub fn reset_in_flight(&mut self) {
        self.tracks_in_flight.clear();
        self.albums_in_flight.clear();
        self.artists_in_flight.clear();
        self.retry_after = None;
        self.seed_stamp = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Clears all cached artwork while advancing `generation` so any in-flight
    /// `Event::ActivityArt` from an earlier session or cleared history is ignored.
    pub fn clear_all(&mut self) {
        let generation = self.generation.wrapping_add(1);
        *self = Self {
            generation,
            ..Self::default()
        };
    }

    pub fn can_fetch_now(&self) -> bool {
        self.retry_after.is_none_or(|at| Instant::now() >= at)
    }

    pub fn track_url(&self, track_id: &str, album_id: &str) -> Option<&str> {
        if !track_id.is_empty()
            && let Some(url) = self.tracks.get(track_id).and_then(Option::as_deref)
        {
            return Some(url);
        }
        if !album_id.is_empty() {
            return self.albums.get(album_id).and_then(Option::as_deref);
        }
        None
    }

    pub fn album_url(&self, album_id: &str) -> Option<&str> {
        (!album_id.is_empty())
            .then(|| self.albums.get(album_id).and_then(Option::as_deref))
            .flatten()
    }

    pub fn artist_url(&self, artist_id: &str) -> Option<&str> {
        (!artist_id.is_empty())
            .then(|| self.artists.get(artist_id).and_then(Option::as_deref))
            .flatten()
    }

    /// Count of resolved (`Some(url)`) entries across tracks, albums, and artists.
    pub fn resolved_count(&self) -> usize {
        self.tracks.values().filter(|v| v.is_some()).count()
            + self.albums.values().filter(|v| v.is_some()).count()
            + self.artists.values().filter(|v| v.is_some()).count()
    }

    pub fn seed_track(&mut self, id: &str, url: String) {
        if id.is_empty() || url.is_empty() {
            return;
        }
        if self.tracks.get(id).is_some_and(Option::is_some) {
            return;
        }
        self.tracks.insert(id.to_string(), Some(url));
    }

    pub fn seed_album(&mut self, id: &str, url: String) {
        if id.is_empty() || url.is_empty() {
            return;
        }
        if self.albums.get(id).is_some_and(Option::is_some) {
            return;
        }
        self.albums.insert(id.to_string(), Some(url));
    }

    pub fn seed_artist(&mut self, id: &str, url: String) {
        if id.is_empty() || url.is_empty() {
            return;
        }
        if self.artists.get(id).is_some_and(Option::is_some) {
            return;
        }
        self.artists.insert(id.to_string(), Some(url));
    }

    /// Merges background lookup results. Returns `true` if any new positive URL
    /// was added (caller should persist to disk).
    pub fn receive(
        &mut self,
        tracks: Vec<(String, ArtLookup)>,
        albums: Vec<(String, ArtLookup)>,
        artists: Vec<(String, ArtLookup)>,
    ) -> bool {
        fn apply(
            map: &mut HashMap<String, Option<String>>,
            in_flight: &mut HashSet<String>,
            items: Vec<(String, ArtLookup)>,
            saw_transient: &mut bool,
            added_url: &mut bool,
        ) {
            for (id, outcome) in items {
                in_flight.remove(&id);
                match outcome {
                    ArtLookup::Found(url) => {
                        if !url.is_empty()
                            && map.get(&id).and_then(Option::as_deref) != Some(url.as_str())
                        {
                            map.insert(id, Some(url));
                            *added_url = true;
                        }
                    }
                    ArtLookup::Missing => {
                        if !map.get(&id).is_some_and(Option::is_some) {
                            map.insert(id, None);
                        }
                    }
                    ArtLookup::Transient => {
                        *saw_transient = true;
                    }
                }
            }
        }
        let mut saw_transient = false;
        let mut added_url = false;
        apply(
            &mut self.tracks,
            &mut self.tracks_in_flight,
            tracks,
            &mut saw_transient,
            &mut added_url,
        );
        apply(
            &mut self.albums,
            &mut self.albums_in_flight,
            albums,
            &mut saw_transient,
            &mut added_url,
        );
        apply(
            &mut self.artists,
            &mut self.artists_in_flight,
            artists,
            &mut saw_transient,
            &mut added_url,
        );
        if saw_transient {
            self.retry_after = Some(Instant::now() + TRANSIENT_RETRY_COOLDOWN);
        } else if added_url {
            self.retry_after = None;
        }
        self.trim_to_cap();
        added_url
    }

    /// Drops negative (`None`) entries and retry cooldown on manual refresh so
    /// transient failures and previously missing artwork can retry while
    /// preserving already-resolved image URLs.
    pub fn clear_missing(&mut self) {
        self.tracks.retain(|_, v| v.is_some());
        self.albums.retain(|_, v| v.is_some());
        self.artists.retain(|_, v| v.is_some());
        self.retry_after = None;
        self.seed_stamp = 0;
    }

    pub fn trim_to_cap(&mut self) {
        fn trim(map: &mut HashMap<String, Option<String>>) {
            if map.len() > MAX_ART_CACHE {
                let drop_n = map.len() - MAX_ART_CACHE;
                let keys: Vec<String> = map.keys().take(drop_n).cloned().collect();
                for key in keys {
                    map.remove(&key);
                }
            }
        }
        trim(&mut self.tracks);
        trim(&mut self.albums);
        trim(&mut self.artists);
    }
}

/// Marks the screenshot this module asked for.
#[derive(Debug)]
pub struct ShareShot;

#[derive(Debug, Default)]
pub struct ActivityState {
    /// The account the data belongs to.
    account: Option<String>,
    /// The day it was read: TIDAL updates it once a day.
    day: Option<Date>,
    /// Past months that have a report, newest first.
    pub timeline: Loadable<Vec<MonthKey>>,
    pub reports: HashMap<MonthKey, Loadable<MonthReport>>,
    /// This month's listening counted by Tidalfast (shared via `Arc` so UI
    /// frames never deep-clone the report).
    pub local: Loadable<Arc<StatsReport>>,
    /// Resolved artwork URLs for local My Activity lists.
    pub art: ActivityArtCache,
    /// The Top Artists page's tab; `None` is This Month.
    pub selected: Option<MonthKey>,
    /// Selected range, tab, and sort order for Tidalfast's local stats.
    pub local_range: LocalRange,
    pub local_tab: LocalTab,
    pub local_sort: LocalSort,
    pub share: Share,
    wanted: HashSet<MonthKey>,
    force_months: HashSet<MonthKey>,
    want_timeline: bool,
    force_timeline: bool,
    want_local: bool,
    in_flight: HashSet<u64>,
    next_request: u64,
    /// Answers to requests below this belong to an earlier account or day.
    first_request: u64,
    local_request: Option<u64>,
}

impl ActivityState {
    /// Whether any TIDAL My Activity request is currently running.
    pub fn is_refreshing(&self) -> bool {
        !self.in_flight.is_empty()
    }

    /// Clears all account-scoped activity state while advancing `first_request`
    /// and `art.generation` past any in-flight requests from the signed-out session.
    pub fn reset(&mut self) {
        let next_request = self.next_request;
        let art_generation = self.art.generation.wrapping_add(1);
        *self = Self {
            next_request,
            first_request: next_request + 1,
            art: ActivityArtCache {
                generation: art_generation,
                ..ActivityArtCache::default()
            },
            ..Self::default()
        };
    }

    /// Clears account-scoped activity reports and in-flight requests while
    /// preserving the persisted artwork cache and last known account across
    /// normal sign-in/reconnect. Account changes drop stale artwork in
    /// [`Self::bind_account`] and `Self::keep_for`.
    pub fn reset_keeping_art(&mut self) {
        let next_request = self.next_request;
        let account = self.account.clone();
        let mut art = std::mem::take(&mut self.art);
        art.reset_in_flight();
        *self = Self {
            account,
            next_request,
            first_request: next_request + 1,
            art,
            ..Self::default()
        };
    }

    /// Associates the loaded artwork cache with the active TIDAL `account`.
    /// Returns `true` if cached artwork belonged to a different account and was
    /// cleared (caller should also remove the on-disk cache file).
    pub fn bind_account(&mut self, account: &str) -> bool {
        if account.is_empty() {
            return false;
        }
        let prev = self.account.as_deref().or(self.art.account.as_deref());
        let switched = prev.is_some_and(|old| old != account);
        if switched {
            self.art.clear_all();
            self.account = Some(account.to_string());
        }
        self.art.account = Some(account.to_string());
        switched
    }

    /// Forgets everything read for another account or on another day.
    fn keep_for(&mut self, account: Option<&str>, today: Date) {
        let prev_account = self.account.as_deref().or(self.art.account.as_deref());
        let same_account = match (prev_account, account) {
            (Some(prev), Some(next)) => prev == next,
            _ => true,
        };
        let next_account = match (prev_account, account) {
            (Some(prev), None) => Some(prev),
            (_, next) => next,
        };
        if !same_account || self.account.as_deref() != next_account || self.day != Some(today) {
            let next_request = self.next_request;
            let selected = self.selected;
            let local_range = self.local_range;
            let local_tab = self.local_tab;
            let local_sort = self.local_sort;
            let next_account_owned = next_account.map(str::to_string);
            let mut art = if same_account {
                std::mem::take(&mut self.art)
            } else {
                ActivityArtCache {
                    generation: self.art.generation.wrapping_add(1),
                    ..ActivityArtCache::default()
                }
            };
            if art.account.is_none() || !same_account {
                art.account = next_account_owned.clone();
            }
            *self = Self {
                account: next_account_owned,
                day: Some(today),
                next_request,
                // Every request sent so far is someone else's.
                first_request: next_request + 1,
                selected: if same_account { selected } else { None },
                local_range,
                local_tab,
                local_sort,
                art,
                ..Self::default()
            };
        }
    }

    /// Re-fetches TIDAL's timeline, the visible month(s), and local stats
    /// while keeping already-loaded data visible until fresh answers land.
    pub fn refresh(&mut self, account: Option<&str>, today: Date) {
        self.keep_for(account, today);
        self.art.clear_missing();
        self.want_timeline = true;
        self.force_timeline = true;
        let current = MonthKey::of(today);
        let focus = self.selected.unwrap_or(current);
        self.wanted.insert(current);
        self.force_months.insert(current);
        self.wanted.insert(focus);
        self.force_months.insert(focus);
        if let Some(previous) = self.previous_month(today) {
            self.wanted.insert(previous);
            self.force_months.insert(previous);
        }
        self.want_local = true;
    }

    /// Switches the local stats range and schedules a fresh local query
    /// without blanking out the currently displayed stats.
    pub fn set_local_range(&mut self, range: LocalRange) {
        if self.local_range != range {
            self.local_range = range;
            self.want_local = true;
        }
    }

    /// Schedules a fresh read of the local listening stats (for example after
    /// importing or clearing history).
    pub fn reload_local(&mut self) {
        self.want_local = true;
    }

    /// The My Activity page opened: this month, the timeline (for the
    /// previous month's card) and the local count.
    pub fn open_overview(&mut self, account: Option<&str>, today: Date) {
        self.keep_for(account, today);
        self.want_timeline = true;
        self.wanted.insert(MonthKey::of(today));
        if let Some(previous) = self.previous_month(today) {
            self.wanted.insert(previous);
        }
        // Read afresh each visit: it is local and cheap.
        self.want_local = true;
        if self.local.get().is_none() {
            self.local = Loadable::Loading;
        }
    }

    /// The Top Artists page opened, or its tab changed.
    pub fn open_top_artists(&mut self, account: Option<&str>, today: Date) {
        self.keep_for(account, today);
        self.want_timeline = true;
        let active = self.selected.unwrap_or_else(|| MonthKey::of(today));
        self.wanted.insert(active);
    }

    /// Shows `month` (`None`: This Month) on the Top Artists page.
    pub fn select(&mut self, month: Option<MonthKey>, today: Date) {
        self.selected = month.filter(|month| *month < MonthKey::of(today));
        let active = self.selected.unwrap_or_else(|| MonthKey::of(today));
        self.wanted.insert(active);
    }

    /// The newest past month with a report.
    pub fn previous_month(&self, today: Date) -> Option<MonthKey> {
        self.past_months(today).first().copied()
    }

    /// Past months with a report, newest first: the tabs after This Month.
    pub fn past_months(&self, today: Date) -> Vec<MonthKey> {
        let current = MonthKey::of(today);
        self.timeline
            .get()
            .map(|months| {
                months
                    .iter()
                    .copied()
                    .filter(|month| *month < current)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn report(&self, month: MonthKey) -> &Loadable<MonthReport> {
        static NOT_LOADED: Loadable<MonthReport> = Loadable::NotLoaded;
        self.reports.get(&month).unwrap_or(&NOT_LOADED)
    }

    /// Whether anything failed, so Retry asks again.
    pub fn retry(&mut self) {
        for report in self.reports.values_mut() {
            if matches!(report, Loadable::Failed(_)) {
                *report = Loadable::NotLoaded;
            }
        }
        if matches!(self.timeline, Loadable::Failed(_)) {
            self.timeline = Loadable::NotLoaded;
        }
    }

    fn request(&mut self) -> u64 {
        self.next_request += 1;
        self.next_request
    }

    /// The requests to send for what the pages want and is not read yet.
    pub fn take_commands(&mut self) -> Vec<Command> {
        let mut commands = Vec::new();
        let force_timeline = std::mem::take(&mut self.force_timeline);
        if std::mem::take(&mut self.want_timeline) && (force_timeline || self.timeline.needs_load())
        {
            if !matches!(self.timeline, Loadable::Loaded(_)) {
                self.timeline = Loadable::Loading;
            }
            let request = self.request();
            self.in_flight.insert(request);
            commands.push(Command::MyActivity {
                request,
                query: ActivityQuery::Timeline,
            });
        }
        let mut wanted: Vec<MonthKey> = self.wanted.drain().collect();
        wanted.sort_unstable_by(|a, b| b.cmp(a));
        for month in wanted {
            let forced = self.force_months.remove(&month);
            let report = self.reports.entry(month).or_default();
            if !forced && !report.needs_load() {
                continue;
            }
            if !matches!(report, Loadable::Loaded(_)) {
                *report = Loadable::Loading;
            }
            let request = self.request();
            self.in_flight.insert(request);
            commands.push(Command::MyActivity {
                request,
                query: ActivityQuery::TopArtists {
                    year: month.year,
                    month: month.month,
                },
            });
        }
        if std::mem::take(&mut self.want_local) {
            let request = self.request();
            self.local_request = Some(request);
            commands.push(Command::Stats {
                request,
                query: self.local_range.query(LOCAL_TOP_TRACKS),
            });
        }
        commands
    }

    fn merge_timeline(&mut self, months: &[ActivityMonth], replace: bool) {
        let mut keys: Vec<MonthKey> = months.iter().filter_map(MonthKey::from_tidal).collect();
        if !replace && let Some(known) = self.timeline.get() {
            keys.extend(known.iter().copied());
        }
        keys.sort_unstable_by(|a, b| b.cmp(a));
        keys.dedup();
        self.timeline = Loadable::Loaded(keys);
    }

    /// TIDAL's answer to a My Activity request.
    pub fn receive(
        &mut self,
        request: u64,
        query: ActivityQuery,
        result: Result<ActivityReply, String>,
        today: Date,
    ) {
        self.in_flight.remove(&request);
        if request < self.first_request {
            return;
        }
        match (query, result) {
            (ActivityQuery::Timeline, Ok(ActivityReply::Timeline(timeline))) => {
                self.merge_timeline(&timeline.timeline, true);
                // The previous month's card needs its report.
                if let Some(previous) = self.previous_month(today)
                    && self.report(previous).needs_load()
                {
                    self.wanted.insert(previous);
                }
            }
            (ActivityQuery::Timeline, Err(error)) => {
                // A report's own copy of the timeline may already be here.
                if self.timeline.get().is_none() {
                    self.timeline = Loadable::Failed(error);
                }
            }
            (ActivityQuery::TopArtists { year, month }, result) => {
                let Some(key) = MonthKey::new(year, month) else {
                    return;
                };
                match result {
                    Ok(ActivityReply::TopArtists(report)) => {
                        if !report.metadata.timeline.is_empty()
                            && !matches!(self.timeline, Loadable::Loaded(_))
                        {
                            self.merge_timeline(&report.metadata.timeline, false);
                        }
                        self.reports
                            .insert(key, Loadable::Loaded(MonthReport::from_tidal(&report)));
                    }
                    Ok(ActivityReply::Timeline(_)) => {}
                    Err(error) => {
                        // Preserve already-loaded data when a background refresh fails.
                        if self.reports.get(&key).and_then(Loadable::get).is_none() {
                            self.reports.insert(key, Loadable::Failed(error));
                        }
                    }
                }
            }
            (ActivityQuery::Timeline, Ok(ActivityReply::TopArtists(_))) => {}
        }
    }

    /// The answer to the local statistics request.
    pub fn receive_stats(&mut self, request: u64, result: Result<Box<StatsReport>, String>) {
        if self.local_request != Some(request) {
            return;
        }
        self.local_request = None;
        self.local = match result {
            Ok(report) => Loadable::Loaded(Arc::new(*report)),
            Err(error) => Loadable::Failed(error),
        };
    }

    /// The hero cut out of the window's picture taken for Share; Share is
    /// done either way.
    pub fn take_shot(&mut self, window: &egui::ColorImage) -> Option<egui::ColorImage> {
        let Share::Capturing {
            rect,
            pixels_per_point,
            ..
        } = std::mem::take(&mut self.share)
        else {
            return None;
        };
        crop(window, rect, pixels_per_point)
    }

    /// Demo and tests: the data as read.
    pub fn fill(
        &mut self,
        account: Option<&str>,
        today: Date,
        past: Vec<MonthKey>,
        reports: Vec<(MonthKey, MonthReport)>,
        local: StatsReport,
    ) {
        self.keep_for(account, today);
        self.timeline = Loadable::Loaded(past);
        for (month, report) in reports {
            self.reports.insert(month, Loadable::Loaded(report));
        }
        self.local = Loadable::Loaded(Arc::new(local));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tidal::activity::ActivityTimeline;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn report(json: &str) -> TopArtistsReport {
        serde_json::from_str(json).unwrap()
    }

    fn top_artists(commands: &[Command]) -> Vec<(i32, u32)> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::MyActivity {
                    query: ActivityQuery::TopArtists { year, month },
                    ..
                } => Some((*year, *month)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn days_left_and_progress_follow_the_calendar() {
        assert_eq!(month_progress(day("2026-10-14")).0, 17);
        let (left, progress) = month_progress(day("2026-02-28"));
        assert_eq!(left, 0);
        assert!((progress - 1.0).abs() < f32::EPSILON);
        assert_eq!(
            MonthKey::new(2026, 1).unwrap().previous(),
            MonthKey {
                year: 2025,
                month: 12
            }
        );
        assert_eq!(MonthKey::new(2024, 2).unwrap().days(), 29);
        assert!(MonthKey::new(2026, 13).is_none());
    }

    #[test]
    fn colors_read_as_tidal_writes_them() {
        assert_eq!(parse_color("#aabbcc"), Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(parse_color("#abc"), Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(parse_color("aabbcc"), None);
        assert_eq!(parse_color("#zzzzzz"), None);
    }

    #[test]
    fn a_report_ranks_artists_with_pictures_and_cover_fallbacks() {
        let month = MonthReport::from_tidal(&report(
            r##"{
              "activity": {"totalNrOfDaysLeft": 17, "artists": []},
              "artists": [
                {"artist": {"id": 2, "name": "Second", "picture": "aa-bb", "vibrantColor": "#802020"},
                 "nrOfStreams": 69},
                {"artist": {"id": 1, "name": "First", "picture": null,
                            "selectedAlbumCoverFallback": "cc-dd"}, "nrOfStreams": 84},
                {"artist": null, "nrOfStreams": 3}
              ],
              "disclaimers": [{"text": " We do our best. ", "url": "https://example.com/x"}]
            }"##,
        ));
        assert_eq!(month.days_left, Some(17));
        let names: Vec<_> = month
            .artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect();
        assert_eq!(names, ["First", "Second"]);
        assert!(
            month.artists[0].picture.is_empty(),
            "no picture: the mic disc"
        );
        assert!(month.artists[0].thumbnail[0].url.contains("cc/dd"));
        assert!(month.artists[1].picture[0].url.contains("aa/bb"));
        assert_eq!(month.artists[1].color, Some([0x80, 0x20, 0x20]));
        assert_eq!(month.artists[0].uri(), "tidal:artist:1");
        assert_eq!(
            month.disclaimer,
            Some(("We do our best.".into(), "https://example.com/x".into()))
        );
    }

    /// The note's "Learn more" goes to the system's opener, which runs
    /// whatever the address names: a settings page, a program on a network
    /// share, a file. Only a web address is kept.
    #[test]
    fn a_disclaimer_link_is_kept_only_when_it_is_a_web_address() {
        let link = |url: &str| {
            let text = format!(r#"{{"disclaimers": [{{"text": "Note", "url": {url:?}}}]}}"#);
            MonthReport::from_tidal(&report(&text))
                .disclaimer
                .map(|(_, url)| url)
        };
        assert_eq!(
            link("https://tidal.com/x").as_deref(),
            Some("https://tidal.com/x")
        );
        for url in [
            "ms-settings:privacy",
            "file:///C:/Windows/System32/calc.exe",
            r"\\host\share\run.exe",
            "javascript:alert(1)",
            "tidal://track/1",
        ] {
            assert_eq!(link(url).as_deref(), Some(""), "{url}");
        }
    }

    #[test]
    fn the_card_summary_stands_in_for_a_missing_list() {
        let month = MonthReport::from_tidal(&report(
            r#"{"activity": {"artists": [{"id": 9, "name": "Only", "nrOfStreams": 5}]}}"#,
        ));
        assert_eq!(month.artists.len(), 1);
        assert_eq!(month.artists[0].streams, 5);
        let many = format!(
            r#"{{"artists": [{}]}}"#,
            (0..40)
                .map(|index| format!(
                    r#"{{"artist": {{"id": {index}, "name": "A{index}"}}, "nrOfStreams": {index}}}"#
                ))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert_eq!(
            MonthReport::from_tidal(&report(&many)).artists.len(),
            TOP_ARTISTS
        );
    }

    #[test]
    fn the_overview_asks_once_then_follows_the_timeline() {
        let today = day("2026-10-14");
        let mut state = ActivityState::default();
        state.open_overview(Some("u1"), today);
        let commands = state.take_commands();
        assert_eq!(top_artists(&commands), [(2026, 10)]);
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::MyActivity {
                query: ActivityQuery::Timeline,
                ..
            }
        )));
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Stats { .. }))
        );
        // Nothing twice while in flight.
        state.open_overview(Some("u1"), today);
        assert_eq!(state.take_commands().len(), 1, "only the local count again");

        let timeline: ActivityTimeline = serde_json::from_str(
            r#"{"timeline":[{"year":2026,"month":8},{"year":2026,"month":10},{"year":2026,"month":9}]}"#,
        )
        .unwrap();
        let request = commands
            .iter()
            .find_map(|command| match command {
                Command::MyActivity {
                    request,
                    query: ActivityQuery::Timeline,
                } => Some(*request),
                _ => None,
            })
            .unwrap();
        state.receive(
            request,
            ActivityQuery::Timeline,
            Ok(ActivityReply::Timeline(timeline)),
            today,
        );
        assert_eq!(
            state.past_months(today),
            [
                MonthKey {
                    year: 2026,
                    month: 9
                },
                MonthKey {
                    year: 2026,
                    month: 8
                }
            ]
        );
        assert_eq!(top_artists(&state.take_commands()), [(2026, 9)]);
    }

    #[test]
    fn answers_for_another_account_or_day_are_dropped() {
        let today = day("2026-10-14");
        let mut state = ActivityState::default();
        state.open_top_artists(Some("u1"), today);
        let commands = state.take_commands();
        state.open_top_artists(Some("u2"), today);
        for command in commands {
            if let Command::MyActivity { request, query } = command {
                state.receive(request, query, Err("late".into()), today);
            }
        }
        assert!(
            state
                .reports
                .values()
                .all(|report| !matches!(report, Loadable::Failed(_)))
        );
        // A new day reads everything again.
        let _ = state.take_commands();
        state.reports.insert(
            MonthKey::of(today),
            Loadable::Loaded(MonthReport::default()),
        );
        state.open_top_artists(Some("u2"), day("2026-10-15"));
        assert_eq!(top_artists(&state.take_commands()), [(2026, 10)]);
    }

    #[test]
    fn a_failed_timeline_falls_back_to_the_reports_copy() {
        let today = day("2026-10-14");
        let mut state = ActivityState::default();
        state.open_top_artists(Some("u1"), today);
        let commands = state.take_commands();
        for command in commands {
            if let Command::MyActivity { request, query } = command {
                let result = match query {
                    ActivityQuery::Timeline => Err("404".into()),
                    ActivityQuery::TopArtists { .. } => {
                        Ok(ActivityReply::TopArtists(Box::new(report(
                            r#"{"metadata":{"timeline":[{"year":2026,"month":7,"title":"July"}]}}"#,
                        ))))
                    }
                };
                state.receive(request, query, result, today);
            }
        }
        assert_eq!(
            state.past_months(today),
            [MonthKey {
                year: 2026,
                month: 7
            }]
        );
    }

    #[test]
    fn tabs_select_past_months_only_and_retry_clears_failures() {
        let today = day("2026-10-14");
        let mut state = ActivityState::default();
        state.select(
            Some(MonthKey {
                year: 2026,
                month: 11,
            }),
            today,
        );
        assert_eq!(state.selected, None);
        assert_eq!(
            top_artists(&state.take_commands()),
            [(2026, 10)],
            "This Month"
        );
        state.select(
            Some(MonthKey {
                year: 2026,
                month: 5,
            }),
            today,
        );
        assert_eq!(top_artists(&state.take_commands()), [(2026, 5)]);
        state.reports.insert(
            MonthKey {
                year: 2026,
                month: 5,
            },
            Loadable::Failed("x".into()),
        );
        state.retry();
        state.open_top_artists(None, today);
        assert_eq!(top_artists(&state.take_commands()), [(2026, 5)]);
    }

    #[test]
    fn share_crops_the_hero_in_pixels() {
        let pixels = (0..16u8).map(egui::Color32::from_gray).collect();
        let window = egui::ColorImage::new([4, 4], pixels);
        let mut state = ActivityState {
            share: Share::Capturing {
                rect: egui::Rect::from_min_max(egui::pos2(0.5, 0.5), egui::pos2(1.5, 2.0)),
                pixels_per_point: 2.0,
                since: 0.0,
            },
            ..ActivityState::default()
        };
        let picture = state.take_shot(&window).unwrap();
        assert_eq!(picture.size, [2, 3]);
        assert_eq!(picture.pixels[0], egui::Color32::from_gray(5));
        assert_eq!(state.share, Share::Idle);
        assert!(state.take_shot(&window).is_none(), "only once");
        assert!(
            crop(
                &window,
                egui::Rect::from_min_max(egui::pos2(9.0, 9.0), egui::pos2(10.0, 10.0)),
                1.0
            )
            .is_none()
        );
    }

    #[test]
    fn stats_answers_only_count_for_the_latest_request() {
        let today = day("2026-10-14");
        let mut state = ActivityState::default();
        state.open_overview(None, today);
        let request = state
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Stats { request, query } => {
                    assert_eq!(query.range, StatsRange::ThisMonth);
                    Some(request)
                }
                _ => None,
            })
            .unwrap();
        state.receive_stats(request + 100, Ok(Box::default()));
        assert!(state.local.is_loading());
        state.receive_stats(request, Ok(Box::default()));
        assert!(state.local.get().is_some());
    }

    /// The Tidalfast section lists the month's top 20 songs, not only 5.
    #[test]
    fn the_overview_asks_for_twenty_top_songs() {
        let mut state = ActivityState::default();
        state.open_overview(None, day("2026-10-14"));
        let top = state
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Stats { query, .. } => Some(query.top),
                _ => None,
            });
        assert_eq!(top, Some(20));
    }

    #[test]
    fn refresh_keeps_loaded_reports_visible_and_local_range_queries_match() {
        let today = day("2026-10-14");
        let oct = MonthKey {
            year: 2026,
            month: 10,
        };
        let sep = MonthKey {
            year: 2026,
            month: 9,
        };
        let mut state = ActivityState::default();
        state.fill(
            Some("u1"),
            today,
            vec![sep],
            vec![
                (
                    oct,
                    MonthReport {
                        artists: vec![RankedArtist {
                            id: "a2".into(),
                            name: "B".into(),
                            streams: 20,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                ),
                (
                    sep,
                    MonthReport {
                        artists: vec![
                            RankedArtist {
                                id: "a1".into(),
                                name: "A".into(),
                                streams: 30,
                                ..Default::default()
                            },
                            RankedArtist {
                                id: "a2".into(),
                                name: "B".into(),
                                streams: 15,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                ),
            ],
            StatsReport::default(),
        );

        state.refresh(Some("u1"), today);
        let cmds = state.take_commands();
        assert!(state.is_refreshing());
        assert!(
            state.report(oct).get().is_some(),
            "stale-while-revalidate keeps existing report visible"
        );
        // A failing refresh preserves already-loaded report.
        for cmd in cmds {
            if let Command::MyActivity { request, query } = cmd {
                state.receive(request, query, Err("offline".into()), today);
            }
        }
        assert!(!state.is_refreshing());
        assert!(state.report(oct).get().is_some());

        // Switching local range sends a query with matching range & granularity.
        state.set_local_range(LocalRange::AllTime);
        let range_cmd = state.take_commands();
        assert!(range_cmd.iter().any(|c| matches!(
            c,
            Command::Stats { query, .. }
                if query.range == StatsRange::AllTime
                    && query.granularity == crate::backend::StatsGranularity::Month
        )));
    }

    #[test]
    fn past_month_selection_only_fetches_selected_month() {
        let today = day("2026-10-14");
        let jul = MonthKey {
            year: 2026,
            month: 7,
        };
        let mut state = ActivityState::default();
        // Select July before timeline has loaded, then open Top Artists.
        state.select(Some(jul), today);
        state.open_top_artists(Some("u1"), today);
        let cmds = state.take_commands();
        let timeline_req = cmds
            .iter()
            .find_map(|c| match c {
                Command::MyActivity {
                    request,
                    query: ActivityQuery::Timeline,
                } => Some(*request),
                _ => None,
            })
            .unwrap();
        let timeline: ActivityTimeline = serde_json::from_str(
            r#"{"timeline":[{"year":2026,"month":9},{"year":2026,"month":7},{"year":2026,"month":6}]}"#,
        )
        .unwrap();
        state.receive(
            timeline_req,
            ActivityQuery::Timeline,
            Ok(ActivityReply::Timeline(timeline)),
            today,
        );
        let follow = top_artists(&state.take_commands());
        assert!(
            !follow.contains(&(2026, 6)),
            "timeline arrival must not issue an extra fetch for the month before the selected tab: {follow:?}"
        );
        // Refresh while viewing July refreshes July without also forcing June.
        state.refresh(Some("u1"), today);
        let refreshed = top_artists(&state.take_commands());
        assert!(
            refreshed.contains(&(2026, 7)) && !refreshed.contains(&(2026, 6)),
            "refresh on past month must refresh July without extra June fetch: {refreshed:?}"
        );
    }

    #[test]
    fn persisted_art_survives_pre_me_open_and_scrubs_on_cross_restart_account_change() {
        let dir = crate::paths::unique_test_dir("activity-art-cross-restart");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("activity-art.json");
        let today = day("2026-10-14");

        let mut alice_art = ActivityArtCache {
            account: Some("alice".into()),
            ..ActivityArtCache::default()
        };
        alice_art.seed_artist("art-1", "https://img/alice-1.jpg".into());
        alice_art.save(&path);

        // Cold restart on restored Page::MyActivity before `Me` arrives (`account: None`).
        let mut restarted = ActivityState {
            art: ActivityArtCache::load(&path),
            ..ActivityState::default()
        };
        restarted.open_overview(None, today);
        assert_eq!(
            restarted.art.artist_url("art-1"),
            Some("https://img/alice-1.jpg"),
            "pre-Me My Activity open must not wipe persisted artwork"
        );
        // Same account arriving via `Me` preserves it.
        assert!(!restarted.bind_account("alice"));
        assert_eq!(
            restarted.art.artist_url("art-1"),
            Some("https://img/alice-1.jpg")
        );

        // Different account arriving after cold restart scrubs it and bumps generation.
        let mut bob_restart = ActivityState {
            art: ActivityArtCache::load(&path),
            ..ActivityState::default()
        };
        let gen_before = bob_restart.art.generation;
        assert!(bob_restart.bind_account("bob"));
        assert_eq!(bob_restart.art.artist_url("art-1"), None);
        assert_ne!(bob_restart.art.generation, gen_before);
        assert_eq!(bob_restart.art.account.as_deref(), Some("bob"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
