//! The app side of plugins: the Luna runtime's snapshot and events, the cancelable-action gate and the
//! requests plugins make of the app.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::api::models::{SearchResults, TopHit};
use crate::luna::{
    HostCommand, LunaEvent, NotifyLevel, PlaybackSnapshot, PlaybackState as LunaState, QueueEntry,
    QueueSource, RepeatMode as LunaRepeat, WindowState,
};
use crate::plugins::gate::{self, GateEnv, Outcome};
use crate::plugins::luna_host::HostRequest;
use crate::tidal_engine::{AudioOrigin, SourceUrl};

/// Deterministic fingerprint covering every field serialized by [`track_json`].
/// Shared between [`App::luna_playback`] and [`App::luna_sync_fingerprint`] so
/// metadata enrichments (ISRC, album/artist names, quality tags, numbers) always
/// invalidate both the cached item JSON and the sync dirty-check.
fn track_fingerprint(t: &crate::api::models::Track) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.id.hash(&mut h);
    t.uri.hash(&mut h);
    t.name.hash(&mut h);
    t.duration_ms.hash(&mut h);
    t.explicit.hash(&mut h);
    t.track_number.hash(&mut h);
    t.disc_number.hash(&mut h);
    t.external_ids.isrc.hash(&mut h);
    t.audio_quality.hash(&mut h);
    t.quality_tags.hash(&mut h);
    t.artists.len().hash(&mut h);
    for a in &t.artists {
        a.id.hash(&mut h);
        a.name.hash(&mut h);
    }
    if let Some(a) = &t.album {
        1u8.hash(&mut h);
        a.id.hash(&mut h);
        a.name.hash(&mut h);
        pick_image(&a.images, 640).hash(&mut h);
    } else {
        0u8.hash(&mut h);
    }
    h.finish()
}

fn build_route_payload(page: &str, search: &str) -> Value {
    json!({
        "pathname": page,
        "path": page,
        "params": route_params(page),
        "search": search,
        "hash": ""
    })
}

fn cached_route_payload(
    route_cache: &mut Option<(String, Value)>,
    route: &str,
    page: &str,
    search: &str,
) -> Value {
    match route_cache {
        Some((cached_route, payload)) if cached_route == route => payload.clone(),
        _ => {
            let payload = build_route_payload(page, search);
            *route_cache = Some((route.to_string(), payload.clone()));
            payload
        }
    }
}

/// Whether `raw` points at TidaLuna's `settings/store` route.
pub(super) fn is_luna_store_path(raw: &str) -> bool {
    luna_route_path(raw).is_some_and(|p| p.eq_ignore_ascii_case("settings/store"))
}

/// Whether `raw` points at TidaLuna's `settings/plugins` route.
pub(super) fn is_luna_plugins_path(raw: &str) -> bool {
    luna_route_path(raw).is_some_and(|p| p.eq_ignore_ascii_case("settings/plugins"))
}

/// Whether `raw` points at TidaLuna's `settings` route.
pub(super) fn is_luna_settings_path(raw: &str) -> bool {
    luna_route_path(raw).is_some_and(|p| p.eq_ignore_ascii_case("settings"))
}

fn luna_route_path(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let rest = trimmed
        .get(..11)
        .filter(|scheme| scheme.eq_ignore_ascii_case("tidaluna://"))
        .map(|_| &trimmed[11..])?;
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    Some(path.trim_matches('/'))
}

/// Whether an HTTPS `installFromURL` target points at a TidaLuna store
/// (`.../store.json` or a store base URL) rather than a single plugin module.
pub(super) fn is_store_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return false;
    };
    let path = parsed.path();
    let lower = path.to_ascii_lowercase();
    if lower == "/store.json" || lower.ends_with("/store.json") {
        return true;
    }
    if lower.ends_with(".mjs")
        || lower.ends_with(".mjs.map")
        || lower.ends_with(".js")
        || lower.ends_with(".cjs")
        || lower.ends_with(".json")
        || lower.ends_with(".css")
    {
        return false;
    }
    let trimmed = lower.trim_end_matches('/');
    path == "/"
        || path.ends_with('/')
        || trimmed.ends_with("/store")
        || trimmed.ends_with("/stores")
        || trimmed.ends_with("-store")
        || trimmed.ends_with("_store")
}

/// Parses a TidaLuna store install deep link
/// (`tidaluna://settings/store?installFromURL=<https-url>`), returning the
/// validated HTTPS plugin or store URL to show in a confirmation prompt. Bare
/// `tidaluna://settings/store` links without an `installFromURL` query key
/// return `false` so they are not rejected as malformed install requests.
pub(super) fn is_luna_store_install_link(raw: &str) -> bool {
    if !is_luna_store_path(raw) {
        return false;
    }
    let trimmed = raw.trim();
    let rest = &trimmed[11..];
    let Some((_, rest_query)) = rest.split_once('?') else {
        return false;
    };
    let query = rest_query.split('#').next().unwrap_or_default();
    query.split('&').any(|pair| {
        let key = pair.split_once('=').map_or(pair, |(k, _)| k);
        key.eq_ignore_ascii_case("installfromurl")
    })
}

pub(super) fn parse_luna_store_install_url(raw: &str) -> Option<String> {
    if !is_luna_store_install_link(raw) {
        return None;
    }
    let trimmed = raw.trim();
    let rest = &trimmed[11..];
    let (_, rest_query) = rest.split_once('?')?;
    let query = rest_query.split('#').next().unwrap_or_default();
    let raw_target = query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        k.eq_ignore_ascii_case("installfromurl")
            .then_some(v)
            .filter(|v| !v.is_empty())
    })?;
    let decoded = percent_encoding::percent_decode_str(raw_target)
        .decode_utf8()
        .ok()?;
    let candidate = decoded.trim();
    if candidate.is_empty()
        || candidate.len() > crate::link::PLUGIN_LINK_MAX
        || candidate
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let parsed = url::Url::parse(candidate).ok()?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let lower_path = parsed.path().to_ascii_lowercase();
    if lower_path == "/store.json" || lower_path.ends_with("/store.json") {
        Some(parsed.as_str().to_string())
    } else {
        Some(crate::luna::normalize_plugin_url(parsed.as_str()))
    }
}

/// Per-frame cache keeping `luna_sync` allocation-free when nothing changed.
#[derive(Default)]
pub(super) struct LunaSyncCache {
    /// Fingerprint of the last snapshot handed to `host.replace_snapshot`.
    pub(super) snapshot_sig: Option<u64>,
    /// Plugin-controlled `player.forceVolume` override.
    pub(super) force_volume: bool,
    /// Cached `favorites.playlists` ids, rebuilt only when `favorites_print` changes.
    pub(super) favorite_playlists: Vec<String>,
    /// Last synced `(tidal_quality, normalisation, autoplay, allow_explicit, force_volume, locale)`.
    pub(super) settings_synced: Option<(String, bool, bool, bool, bool, &'static str)>,
    /// Last synced `(entity_kind, entity_id, fingerprint)` for active content records.
    pub(super) active_content_synced: Option<(u8, String, u64)>,
    /// Last synced `(playlist_id, fingerprint)` for the currently playing playlist context.
    pub(super) playing_playlist_synced: Option<(String, u64)>,
}

/// How long after the user's queue edit the rows it makes are taken for it.
const QUEUE_EDIT_WINDOW: Duration = Duration::from_secs(5);

/// Demo builds only: `TIDALFAST_DEMO_LUNA` runs Luna in the (offline) demo
/// and installs the comma separated plugin URLs it lists (`1` for none), so
/// plugins can be checked by eye in an off-screen demo window.
pub(super) fn demo_luna() -> Option<&'static [String]> {
    #[cfg(feature = "demo")]
    {
        static URLS: std::sync::OnceLock<Option<Vec<String>>> = std::sync::OnceLock::new();
        URLS.get_or_init(|| {
            let value = std::env::var("TIDALFAST_DEMO_LUNA").ok()?;
            Some(
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|url| url.starts_with("http") || url.starts_with("file:"))
                    .map(str::to_string)
                    .collect(),
            )
        })
        .as_deref()
    }
    #[cfg(not(feature = "demo"))]
    None
}

/// Whether the window must keep its mode: the off-screen development
/// window (`TIDALFAST_WINDOW_POS`) and the Luna harness
/// (`TIDALFAST_DEMO_LUNA`) never fill a real display, whatever a test, a
/// scripted click or a plugin asks. A plugin's request for fullscreen is
/// emulated there instead (plugins see the window fullscreen in the window
/// as it is) and logged, so its fullscreen view can be checked off the
/// screen. Always false in release builds.
pub(super) fn window_held() -> bool {
    #[cfg(feature = "demo")]
    {
        demo_luna().is_some() || std::env::var_os("TIDALFAST_WINDOW_POS").is_some()
    }
    #[cfg(not(feature = "demo"))]
    false
}

fn tidal_id(uri: &str, kind: &str) -> Option<String> {
    tidal_id_str(uri, kind).map(str::to_string)
}

/// [`tidal_id`], borrowed from the URI: the part after `tidal:<kind>:`, up
/// to the next `:`. Every pass reads the queue's ids through it (2,000
/// queued songs: 0.28 ms with a `split` iterator).
fn tidal_id_str<'a>(uri: &'a str, kind: &str) -> Option<&'a str> {
    let rest = uri
        .strip_prefix("tidal:")?
        .strip_prefix(kind)?
        .strip_prefix(':')?;
    Some(rest.split_once(':').map_or(rest, |(id, _)| id))
}

fn track_uri(id: &str) -> String {
    format!("tidal:track:{id}")
}

/// Extracts `(id, kind)` for either `tidal:track:<id>` or `tidal:video:<id>`.
fn media_id_kind(uri: &str) -> Option<(&str, &'static str)> {
    if let Some(id) = tidal_id_str(uri, "track") {
        Some((id, "track"))
    } else if let Some(id) = tidal_id_str(uri, "video") {
        Some((id, "video"))
    } else {
        None
    }
}

/// The words the app shows for song `id`, as TIDAL's lyrics JSON
/// (`subtitles` in LRC when they are timed).
fn luna_lyrics(id: &str, lyrics: &crate::lyrics::Lyrics) -> Value {
    let plain: Vec<&str> = lyrics.lines.iter().map(|x| x.text.as_str()).collect();
    let subtitles = lyrics.synced.then(|| {
        lyrics
            .lines
            .iter()
            .map(|x| {
                let at = x.at_ms.unwrap_or(0);
                format!(
                    "[{:02}:{:02}.{:02}] {}",
                    at / 60_000,
                    at / 1000 % 60,
                    at % 1000 / 10,
                    x.text
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    json!({
        "trackId": id,
        "lyricsProvider": "Tidalfast",
        "lyrics": plain.join("\n"),
        "subtitles": subtitles,
        "isRightToLeft": false,
    })
}

#[cfg(test)]
thread_local! {
    /// Tracks made into TIDAL JSON on this thread ([`track_json`]).
    static TRACK_JSONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Queue rows made for plugins on this thread (`App::luna_queue`).
    static QUEUE_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Times the favourites were made for plugins on this thread
    /// (`App::luna_favorites`).
    static FAVORITE_LISTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Times `luna_sync` rebuilt and replaced the host snapshot on this thread.
    static SNAPSHOT_REPLACES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A TIDAL v1-shaped track for plugins, from what the app already knows.
fn track_json(track: &Track) -> Value {
    #[cfg(test)]
    TRACK_JSONS.with(|n| n.set(n.get() + 1));
    let is_video = tidal_id_str(&track.uri, "video").is_some();
    let id = track
        .id
        .clone()
        .or_else(|| media_id_kind(&track.uri).map(|(id, _)| id.to_string()))
        .unwrap_or_default();
    let numeric = |id: &str| id.parse::<u64>().map_or(json!(id), |n| json!(n));
    let artists: Vec<Value> = track
        .artists
        .iter()
        .map(|a| {
            json!({
                "id": a.id.as_deref().map(numeric),
                "name": a.name,
                "type": "MAIN",
            })
        })
        .collect();
    let album = track.album.as_ref().map(|album| {
        // TIDAL covers are `resources.tidal.com/images/<uuid with />/...`.
        let url = pick_image(&album.images, 640);
        let cover = url.and_then(|url| {
            let rest = url.split("/images/").nth(1)?;
            let parts: Vec<&str> = rest.split('/').collect();
            (parts.len() > 1).then(|| parts[..parts.len() - 1].join("-"))
        });
        // Art not on TIDAL's image server goes as a plain URL
        // (`MediaItem.coverUrl()` falls back to it).
        let other = url.filter(|_| cover.is_none());
        json!({ "id": numeric(&album.id), "title": album.name, "cover": cover, "_coverUrl": other })
    });
    json!({
        "id": numeric(&id),
        "title": track.name,
        "isrc": track.external_ids.isrc,
        "duration": track.duration_ms / 1000,
        "explicit": track.explicit,
        "trackNumber": track.track_number,
        "volumeNumber": track.disc_number,
        "artist": artists.first().cloned(),
        "artists": artists,
        "album": album,
        "url": format!(
            "http://www.tidal.com/{}/{id}",
            if is_video { "video" } else { "track" }
        ),
        "streamReady": true,
        "allowStreaming": true,
        // What TIDAL said of its quality: Luna's `bestQuality` and
        // `qualityTags` (Tidal Tags' tags and column colours, star-ratings'
        // gold for HiRes).
        "audioQuality": track.audio_quality,
        "mediaMetadata": { "tags": track.quality_tags },
    })
}

/// The tier a song plays at before its stream has said: its own best
/// (HiRes when TIDAL's tags name it, else its `audioQuality`), no higher
/// than the quality asked of TIDAL. What `playbackContext` names while the
/// song loads, so that a plugin colouring by it at the song's change is
/// right for a HiRes song too.
fn expected_quality(
    track: Option<&Track>,
    asked: crate::tidal_engine::Quality,
) -> crate::tidal_engine::Quality {
    use crate::tidal_engine::Quality;
    let own = track.and_then(|track| {
        if track.quality_tags.iter().any(|tag| tag == "HIRES_LOSSLESS") {
            Some(Quality::HiResLossless)
        } else {
            track.audio_quality.as_deref().and_then(Quality::from_api)
        }
    });
    own.map_or(asked, |own| own.min(asked))
}

/// TIDAL's name of a now-playing tab (`settings.nowPlayingActiveView`).
fn tidal_view(tab: Option<crate::model::NowPlayingTab>) -> Value {
    use crate::model::NowPlayingTab as T;
    match tab {
        Some(T::Lyrics) => json!("lyrics"),
        Some(T::Credits) => json!("credits"),
        Some(T::SimilarTracks) => json!("similar"),
        None => Value::Null,
    }
}

/// TIDAL's `settings/SET_NOW_PLAYING_ACTIVE_VIEW` when the now-playing tab
/// is not the one plugins were last `told` of (none until one is chosen).
fn view_event(
    told: &mut Option<Option<crate::model::NowPlayingTab>>,
    tab: Option<crate::model::NowPlayingTab>,
) -> Option<LunaEvent> {
    if *told == Some(tab) {
        return None;
    }
    let first = told.is_none();
    *told = Some(tab);
    (!first || tab.is_some()).then(|| LunaEvent::Action {
        kind: "settings/SET_NOW_PLAYING_ACTIVE_VIEW".into(),
        payload: tidal_view(tab),
    })
}

/// TIDAL's `player/PRELOAD_ITEM` for the song the engine has started to
/// open ahead of the playing one, once for each opening (plugins such as
/// RealMAX and CoverTheme get the next song ready from it), the same song
/// opened again after it was dropped included; none while it opens
/// nothing.
fn preload_event(told: &mut Option<u64>, local: &LocalState) -> Option<LunaEvent> {
    if *told == Some(local.preload_sequence) {
        return None;
    }
    *told = Some(local.preload_sequence);
    let (id, _) = media_id_kind(local.preloading.as_deref()?)?;
    Some(LunaEvent::Preload { id: id.to_string() })
}

fn luna_repeat(mode: RepeatMode) -> LunaRepeat {
    match mode {
        RepeatMode::Off => LunaRepeat::Off,
        RepeatMode::Context => LunaRepeat::All,
        RepeatMode::Track => LunaRepeat::One,
    }
}

fn app_repeat(mode: LunaRepeat) -> RepeatMode {
    match mode {
        LunaRepeat::Off => RepeatMode::Off,
        LunaRepeat::All => RepeatMode::Context,
        LunaRepeat::One => RepeatMode::Track,
    }
}

impl App {
    /// The quality the player's badge names for the song `now` while no
    /// stream of it here says one, as TIDAL 2.46.0's selector gives it (its
    /// bundle, `fZ`): the playback context's quality, which for a song
    /// playing here is the quality it is expected at (what plugins read
    /// there until its stream says), else the user's streaming quality
    /// capped by the song's `audioQuality` (a song on another device).
    /// Never none.
    pub(crate) fn badge_quality(&self, now: &NowPlaying) -> crate::tidal_engine::Quality {
        use crate::tidal_engine::Quality;
        let track = now.id.as_deref().and_then(|id| self.track_cache.get(id));
        let asked = self.settings.quality();
        if now.local {
            return expected_quality(track, asked);
        }
        track
            .and_then(|track| track.audio_quality.as_deref())
            .and_then(Quality::from_api)
            .map_or(asked, |own| own.min(asked))
    }

    /// Offer a user action to Luna plugins first; `true` when the caller
    /// should go on and apply it now.
    pub(super) fn gate_action(&mut self, action: &Action, ctx: &egui::Context) -> bool {
        if std::mem::take(&mut self.plugins.gate_cleared) {
            return true;
        }
        if self.plugins.luna.is_none() && self.plugins.gate.is_idle() {
            return true;
        }
        let env = self.gate_env(action);
        let outcomes = self
            .plugins
            .gate
            .offer(self.plugins.luna.as_ref(), action.clone(), &env);
        self.apply_gate_outcomes(outcomes, ctx);
        if !self.plugins.gate.is_idle() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        false
    }

    fn apply_gate_outcomes(&mut self, outcomes: Vec<Outcome>, ctx: &egui::Context) {
        for outcome in outcomes {
            match outcome {
                Outcome::Go(action) => {
                    // A track is about to start: plugins that swap it (a
                    // better version) get to see it first.
                    if self.plugins.luna.is_some() {
                        let env = self.gate_env(&action);
                        if let Some(id) = gate::starts_track(&action, &env)
                            && let Some(luna) = &self.plugins.luna
                        {
                            luna.event(LunaEvent::Action {
                                kind: "playbackControls/PREFILL_MEDIA_PRODUCT_TRANSITION".into(),
                                payload: json!({
                                    "mediaProduct": { "productId": id, "productType": "track" },
                                }),
                            });
                        }
                    }
                    // An add as TIDAL's saga sends it: the add's own action
                    // before the queue changes, the success after.
                    // (`content/ADD_MEDIA_ITEMS_TO_PLAYLIST_SUCCESS`/`_FAIL`
                    // and `etag/SET_PLAYLIST_ETAG` are emitted on real backend
                    // completion in `notify_luna_playlist_items_changed` so
                    // both UI and plugin-originated writes report truth.)
                    let added = self.plugins.luna.is_some().then(|| {
                        let list = match &action {
                            Action::PlayNextContext { uri, .. } => {
                                self.context_list(uri).map(|(ids, _)| ids)
                            }
                            _ => None,
                        };
                        gate::queue_added(&action, list.as_deref())
                    });
                    let added = added.unwrap_or_default();
                    let (first, rest) = added.split_at(added.len().min(1));
                    self.send_actions(first);
                    self.apply_cleared(action, ctx);
                    self.send_actions(rest);
                }
                Outcome::Cancelled(action) => {
                    log::info!("a Luna plugin cancelled {action:?}");
                }
            }
        }
    }

    /// Note that `action` edits the queue: see [`Seen::queue_edit`].
    pub(super) fn mark_queue_edit(&mut self, action: &Action) {
        if self.plugins.luna.is_some()
            && matches!(
                action,
                Action::AddToQueue { .. }
                    | Action::QueueMany { .. }
                    | Action::InsertInQueue { .. }
                    | Action::PlayNextContext { .. }
                    | Action::MoveInQueue { .. }
                    | Action::RemoveFromQueue { .. }
                    | Action::PluginRemoveFromQueue { .. }
                    | Action::ClearQueue
            )
        {
            self.plugins.seen.queue_edit = Some(Instant::now());
        }
    }

    fn send_actions(&self, actions: &[(&'static str, Value)]) {
        if let Some(luna) = &self.plugins.luna {
            for (kind, payload) in actions {
                luna.event(LunaEvent::Action {
                    kind: (*kind).into(),
                    payload: payload.clone(),
                });
            }
        }
    }

    /// What TIDAL's actions for `action` carry that only the app knows.
    fn gate_env(&self, action: &Action) -> GateEnv {
        let mut env = GateEnv::default();
        if self.plugins.luna.is_none() {
            return env;
        }
        if let Some(uri) = gate::needs_list(action)
            && let Some((ids, items)) = self.context_list(&uri)
        {
            self.plugins
                .host
                .set_track_list(&gate::track_list_name(&uri), ids.clone(), items);
            env.lists.insert(uri, ids);
        }
        env.playing = matches!(action, Action::ClearQueue) && self.believed_playing();
        if gate::needs_queue(action) {
            let now = self.now_playing();
            env.queue = self
                .luna_queue(now.as_ref().map(|n| n.uri.as_str()))
                .into_iter()
                .map(|e| (e.uid, e.id))
                .collect();
        }
        env
    }

    /// The tracks of a context that are loaded in the app.
    fn context_tracks(&self, uri: &str) -> Option<Vec<&Track>> {
        let mut parts = uri.split(':');
        let _ = parts.next();
        let kind = parts.next()?;
        let id = parts.next()?;
        Some(match kind {
            "album" => self.album_pages.get(id)?.tracks.items.iter().collect(),
            "mix" => self.mix_pages.get(id)?.tracks.items.iter().collect(),
            "toptracks" => self.artist_top_pages.get(id)?.tracks.items.iter().collect(),
            "playlist" => self
                .playlist_pages
                .get(id)?
                .items
                .items
                .iter()
                .filter_map(|it| it.item.as_ref().or(it.track.as_ref()))
                .map(|p| {
                    let PlayableItem::Track(t) = p;
                    t.as_ref()
                })
                .collect(),
            _ => return None,
        })
    }

    /// The tracks of a context that are loaded in the app, as ids and
    /// TIDAL-shaped JSON.
    #[allow(clippy::type_complexity)]
    pub(super) fn context_list(&self, uri: &str) -> Option<(Vec<String>, Vec<(String, Value)>)> {
        let mut ids = Vec::new();
        let mut items = Vec::new();
        for t in self.context_tracks(uri)? {
            let Some(id) = t.id.clone().or_else(|| tidal_id(&t.uri, "track")) else {
                continue;
            };
            items.push((id.clone(), track_json(t)));
            ids.push(id);
        }
        (!ids.is_empty()).then_some((ids, items))
    }

    /// How many tracks [`Self::context_list`] lists for `uri`, counted
    /// without making their JSON.
    fn context_list_len(&self, uri: &str) -> usize {
        self.context_tracks(uri).map_or(0, |tracks| {
            tracks
                .iter()
                .filter(|t| t.id.is_some() || tidal_id(&t.uri, "track").is_some())
                .count()
        })
    }

    /// TIDAL keeps the open album's, playlist's or mix's track list in
    /// `content.trackLists` while its page shows: scroll-to-playing finds
    /// the playing row's place in it to scroll to a row the list has not
    /// laid out. Given again when the page or its length changes; on every
    /// other pass only the length is counted (making every song's JSON to
    /// compare its length cost a 2,000-song playlist 15 ms a pass).
    fn luna_page_list(&mut self) {
        let uri = match self.page() {
            Page::Album(id) => format!("tidal:album:{id}"),
            Page::Playlist(id) => format!("tidal:playlist:{id}"),
            Page::Mix(id) => format!("tidal:mix:{id}"),
            _ => {
                self.plugins.seen.page_list = None;
                return;
            }
        };
        let len = self.context_list_len(&uri);
        if len == 0 {
            return;
        }
        let key = (uri, len);
        if self.plugins.seen.page_list.as_ref() == Some(&key) {
            return;
        }
        let Some((ids, items)) = self.context_list(&key.0) else {
            return;
        };
        self.plugins
            .host
            .set_track_list(&gate::track_list_name(&key.0), ids, items);
        self.plugins.seen.page_list = Some(key);
    }

    /// The play queue as plugins see it: the playing item, then Next up.
    /// Row `uid`s are the item id and which copy of it this is, so a row
    /// keeps its uid when others before it go.
    fn luna_queue(&self, playing_uri: Option<&str>) -> Vec<QueueEntry> {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        self.luna_queue_ids(playing_uri)
            .map(|(id, kind)| {
                #[cfg(test)]
                QUEUE_ROWS.with(|n| n.set(n.get() + 1));
                let n = seen.entry(id).or_default();
                let row = QueueEntry {
                    uid: format!("{id}:{n}"),
                    id: id.to_string(),
                    kind: kind.into(),
                };
                *n += 1;
                row
            })
            .collect()
    }

    /// Number of played history items preceding the current track in the
    /// Luna play queue (`playQueue.currentIndex`).
    fn luna_history_len(&self) -> usize {
        self.queue_history
            .iter()
            .filter(|t| media_id_kind(&t.uri).is_some())
            .count()
    }

    /// The item `(id, kind)` pairs of [`Self::luna_queue`]'s rows in order,
    /// read from the app's queue without making anything: played history,
    /// then the playing item, then Next up.
    fn luna_queue_ids<'a>(
        &'a self,
        playing_uri: Option<&'a str>,
    ) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
        let loaded = self.queue.get().filter(|q| !q.queue.is_empty());
        // The remembered song, shown paused before anything plays: what
        // follows it is the queue it was saved with (songs queued by hand,
        // then the rest of its context or radio), as Next plays it.
        let resumed = (loaded.is_none() && self.resume_only())
            .then(|| {
                self.resume_queue
                    .iter()
                    .chain(&self.resume_upcoming)
                    .map(String::as_str)
            })
            .into_iter()
            .flatten();
        let history = playing_uri
            .is_some()
            .then(|| self.queue_history.iter().map(|t| t.uri.as_str()))
            .into_iter()
            .flatten();
        let next_up = loaded
            .into_iter()
            .flat_map(|q| q.queue.iter().map(PlayableItem::uri));
        history
            .chain(playing_uri)
            .chain(next_up)
            .chain(resumed)
            .filter_map(|uri| media_id_kind(uri))
    }

    /// What plugins read of the queue and of the library, kept from pass to
    /// pass and shared with every snapshot ([`crate::plugins::Seen`]): the
    /// queue's rows, its songs as TIDAL JSON and the favourites are made
    /// again only when what they are made of changes. Every pass made all of
    /// them again and copied the songs' JSON into the snapshot, which was
    /// then compared whole with the one plugins had.
    fn luna_shared(&mut self, now: Option<&NowPlaying>) {
        // The rows are the queue's only while something plays.
        let playing_uri = now.map(|now| now.uri.as_str());
        let rows = &self.plugins.seen.queue_rows;
        let same = if now.is_some() {
            rows.iter()
                .map(|row| (row.id.as_str(), row.kind.as_str()))
                .eq(self.luna_queue_ids(playing_uri))
        } else {
            rows.is_empty()
        };
        if !same {
            let rows = if now.is_some() {
                self.luna_queue(playing_uri)
            } else {
                Vec::new()
            };
            // The song advancing drops the head of the rows. TIDAL's queue
            // keeps its elements and moves its index, and sends no queue
            // action for it, so plugins that were up to date are not told.
            // Nor of the songs the queue then gets at its end to keep its
            // length (a pass later or in the same one); a song the user adds
            // is a change.
            let was = &self.plugins.seen.queue_rows;
            let same_ids = |a: &[crate::luna::QueueEntry], b: &[crate::luna::QueueEntry]| {
                a.iter().zip(b).all(|(a, b)| a.id == b.id)
            };
            let dropped = now.is_some()
                && was.len() > 1
                && rows.len() >= was.len() - 1
                && same_ids(&was[1..], &rows);
            let refilled = !dropped
                && rows.len() > was.len()
                && same_ids(was, &rows)
                && self
                    .plugins
                    .seen
                    .queue_topup
                    .is_some_and(|length| rows.len() <= length);
            let topup = if dropped && rows.len() < was.len() {
                Some(was.len())
            } else if refilled && rows.len() < self.plugins.seen.queue_topup.unwrap_or(0) {
                self.plugins.seen.queue_topup
            } else {
                None
            };
            // Nor is the remembered song's queue, the one it was saved with,
            // when it is shown paused at the start: TIDAL restores its queue
            // once, before plugins ask. The loaded queue that replaces it
            // when the song is opened is the change they are told of.
            let remembered = now.is_some()
                && was.is_empty()
                && self.queue.get().is_none_or(|q| q.queue.is_empty())
                && self.resume_only();
            let cur_idx = self.luna_history_len();
            // Nor are the rows between that song being started and its queue
            // loading: history + the song alone, for as long as it takes to load.
            let unloaded = now.is_some()
                && !matches!(self.queue, Loadable::Loaded(_))
                && was.len() > cur_idx + 1
                && rows.len() == cur_idx + 1
                && same_ids(&was[..cur_idx + 1], &rows);
            // Nor is the queue the user's own edit made: plugins heard
            // TIDAL's action for it (ADD_*, REMOVE_ELEMENT, MOVE_TRACK,
            // CLEAR_*), which TIDAL does not follow with a RESET. The song
            // playing stays the same one; another playing track is something
            // else (a remote play, a loaded queue) and is announced.
            let edited = self
                .plugins
                .seen
                .queue_edit
                .take_if(|at| at.elapsed() < QUEUE_EDIT_WINDOW)
                .is_some()
                && now.is_some()
                && was.get(cur_idx).map(|row| &row.id) == rows.get(cur_idx).map(|row| &row.id);
            let told = self.plugins.seen.queue == Some(self.plugins.seen.queue_made);
            self.plugins.seen.queue_rows = Arc::new(rows);
            self.plugins.seen.queue_made += 1;
            self.plugins.seen.queue_topup = topup;
            if (dropped || refilled || remembered || unloaded || edited) && told {
                self.plugins.seen.queue = Some(self.plugins.seen.queue_made);
            }
        }
        let items_key = (self.plugins.seen.queue_made, self.track_cache.len());
        if self.plugins.seen.items_key != Some(items_key) {
            let items = self.luna_queue_items(&self.plugins.seen.queue_rows);
            self.plugins.seen.items = Arc::new(items);
            self.plugins.seen.items_key = Some(items_key);
        }
        let print = self.favorites_print();
        if self.plugins.seen.favorites_key != Some(print) {
            self.plugins.seen.favorite_lists = self.luna_favorites().map(Arc::new);
            self.luna_sync_cache.favorite_playlists = self.luna_favorite_playlists();
            self.plugins
                .host
                .set_favorite_videos(self.luna_favorite_videos());
            self.plugins.seen.favorites_key = Some(print);
        }
    }

    /// Favourite ids as TIDAL's `favorites` slice: the tracks, albums and
    /// artists.
    fn luna_favorites(&self) -> [Vec<String>; 3] {
        #[cfg(test)]
        FAVORITE_LISTS.with(|n| n.set(n.get() + 1));
        let mut tracks: Vec<String> = self
            .saved
            .iter()
            .filter(|(_, saved)| **saved)
            .filter_map(|(uri, _)| tidal_id(uri, "track"))
            .collect();
        tracks.sort();
        // Saved albums and followed artists: what the library lists have
        // loaded plus what was saved or followed here, as TIDAL's
        // `favorites.albums` / `favorites.artists` (LuckyLP picks a random
        // saved album from the first).
        let mut albums: std::collections::BTreeSet<String> = self
            .library
            .albums
            .items
            .iter()
            .map(|saved| saved.album.id.clone())
            .collect();
        let mut artists: std::collections::BTreeSet<String> = self
            .library
            .artists
            .items
            .iter()
            .map(|artist| artist.id.clone())
            .collect();
        for (uri, saved) in &self.saved {
            if let Some(id) = tidal_id(uri, "album") {
                if *saved {
                    albums.insert(id);
                } else {
                    albums.remove(&id);
                }
            } else if let Some(id) = tidal_id(uri, "artist") {
                if *saved {
                    artists.insert(id);
                } else {
                    artists.remove(&id);
                }
            }
        }
        [
            tracks,
            albums.into_iter().filter(|id| !id.is_empty()).collect(),
            artists.into_iter().filter(|id| !id.is_empty()).collect(),
        ]
    }

    /// Favourite playlist UUIDs from the library list plus local saved flags.
    fn luna_favorite_playlists(&self) -> Vec<String> {
        let mut playlists: std::collections::BTreeSet<String> = self
            .library
            .playlists
            .get()
            .into_iter()
            .flat_map(|list| list.iter().map(|p| p.id.clone()))
            .collect();
        for (uri, saved) in &self.saved {
            if let Some(id) = tidal_id(uri, "playlist") {
                if *saved {
                    playlists.insert(id);
                } else {
                    playlists.remove(&id);
                }
            }
        }
        playlists.into_iter().filter(|id| !id.is_empty()).collect()
    }

    /// Favourite video ids from the library list plus local saved flags.
    fn luna_favorite_videos(&self) -> Vec<String> {
        let mut videos: std::collections::BTreeSet<String> = self
            .library
            .videos
            .items
            .iter()
            .map(|v| v.id.clone())
            .collect();
        for (uri, saved) in &self.saved {
            if let Some(id) = tidal_id(uri, "video") {
                if *saved {
                    videos.insert(id);
                } else {
                    videos.remove(&id);
                }
            }
        }
        videos.into_iter().filter(|id| !id.is_empty()).collect()
    }

    /// What [`Self::luna_favorites`] and [`Self::luna_favorite_videos`] are
    /// made of, as one number: the saved flags' revision and the library's
    /// albums, artists and videos. O(1) for populated lists via `PagedList`
    /// revisions and boundary metadata so steady UI frames never scan all items.
    fn favorites_print(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.saved.revision().hash(&mut h);
        self.library.albums.revision.hash(&mut h);
        let albums = &self.library.albums.items;
        albums.len().hash(&mut h);
        if albums.len() <= 8 {
            for saved in albums {
                saved.album.id.hash(&mut h);
            }
        } else {
            albums.as_ptr().hash(&mut h);
            albums[0].album.id.hash(&mut h);
            albums[albums.len() - 1].album.id.hash(&mut h);
        }
        let artists = &self.library.artists.items;
        self.library.artists.after.hash(&mut h);
        artists.len().hash(&mut h);
        if artists.len() <= 8 {
            for artist in artists {
                artist.id.hash(&mut h);
            }
        } else {
            artists.as_ptr().hash(&mut h);
            artists[0].id.hash(&mut h);
            artists[artists.len() - 1].id.hash(&mut h);
        }
        self.library.videos.revision.hash(&mut h);
        self.library.playlists_generation.hash(&mut h);
        if let Some(playlists) = self.library.playlists.get() {
            playlists.len().hash(&mut h);
            if let (Some(first), Some(last)) = (playlists.first(), playlists.last()) {
                first.id.hash(&mut h);
                last.id.hash(&mut h);
            }
        }
        let videos = &self.library.videos.items;
        videos.len().hash(&mut h);
        if videos.len() <= 8 {
            for video in videos {
                video.id.hash(&mut h);
            }
        } else {
            videos.as_ptr().hash(&mut h);
            videos[0].id.hash(&mut h);
            videos[videos.len() - 1].id.hash(&mut h);
        }
        h.finish()
    }

    /// The queue's songs and videos as TIDAL JSON, for `content.mediaItems`:
    /// from the app's cache, else from the queue's own rows, which carry the
    /// whole item. A plugin reading a row's length (Total Play Time sums the
    /// whole queue every second) then finds it at once; a song the store lacks
    /// is fetched from TIDAL one by one, and those answers arrive late and out
    /// of order, so the sum jumps between the queue as it was and as it is.
    fn luna_queue_items(&self, queue: &[QueueEntry]) -> std::collections::BTreeMap<String, Value> {
        let rows: HashMap<(String, &'static str), &Track> = self
            .queue_history
            .iter()
            .chain(
                self.queue
                    .get()
                    .into_iter()
                    .flat_map(|q| q.queue.iter())
                    .map(|item| {
                        let PlayableItem::Track(track) = item;
                        track.as_ref()
                    }),
            )
            .filter_map(|track| {
                media_id_kind(&track.uri).map(|(id, kind)| ((id.to_string(), kind), track))
            })
            .collect();
        queue
            .iter()
            .filter_map(|e| {
                let kind = if e.kind == "video" { "video" } else { "track" };
                let cached = if kind == "video" {
                    self.track_cache.get(&format!("video:{}", e.id))
                } else {
                    self.track_cache.get(&e.id)
                };
                cached
                    .or_else(|| rows.get(&(e.id.clone(), kind)).copied())
                    .map(|t| (e.id.clone(), track_json(t)))
            })
            .collect()
    }

    /// Apply an action plugins have already seen (or that came from one).
    fn apply_cleared(&mut self, action: Action, ctx: &egui::Context) {
        self.plugins.gate_cleared = true;
        self.apply(action, ctx);
        self.plugins.gate_cleared = false;
    }

    /// Resolve a human-readable theme display name and author for `url`,
    /// preferring explicit CSS manifest metadata, then the curated catalogue
    /// (`store_index::snapshot`), then installed Luna snapshot metadata, and
    /// falling back to `themes::name_from_url` only for unknown URLs.
    fn resolve_theme_display_name(
        &self,
        url: &str,
        manifest_name: Option<String>,
        manifest_author: Option<String>,
    ) -> (String, Option<String>) {
        let clean = |s: Option<String>| s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let mut name = clean(manifest_name);
        let mut author = clean(manifest_author);
        let id = crate::luna::themes::identity(url);
        if name.is_none() || author.is_none() {
            let index = crate::plugins::store_index::snapshot(&self.dirs.luna_dir());
            if let Some(ct) = index
                .themes
                .iter()
                .find(|t| crate::luna::themes::identity(&t.url) == id)
            {
                if name.is_none() && !ct.name.trim().is_empty() {
                    name = Some(ct.name.trim().to_string());
                }
                if author.is_none() && !ct.author.trim().is_empty() {
                    author = Some(ct.author.trim().to_string());
                }
            }
        }
        if (name.is_none() || author.is_none())
            && let Some(luna) = self.plugins.luna.as_ref()
        {
            let snap = luna.snapshot();
            if let Some(t) = snap
                .themes
                .iter()
                .find(|t| crate::luna::themes::identity(&t.url) == id)
            {
                if name.is_none() {
                    name = clean(t.name.clone());
                }
                if author.is_none() {
                    author = clean(t.author.clone());
                }
            }
        }
        let (fallback_name, fallback_author) = crate::luna::themes::name_from_url(url);
        (name.unwrap_or(fallback_name), author.or(fallback_author))
    }

    /// Consume any pending startup legacy-theme migration or fetched native
    /// theme import, respecting `user_initiated` so background fetches never
    /// overwrite an explicitly selected `settings.native_theme`.
    fn process_native_theme_migrations(&mut self, ctx: &egui::Context, luna_snapshot_ready: bool) {
        if !std::mem::replace(&mut self.older_themes_checked, true) {
            self.native_themes
                .start_recompile_stale(ctx.clone(), self.dirs.luna_dir());
        }
        if !luna_snapshot_ready {
            return;
        }
        if !self.legacy_theme_migrated && crate::luna::themes::cache_synced() {
            self.legacy_theme_migrated = true;
            if let Some(legacy) = crate::luna::themes::first_enabled_cached_theme() {
                if self.settings.native_theme.is_none() {
                    let (name, author) =
                        self.resolve_theme_display_name(&legacy.url, legacy.name, legacy.author);
                    self.apply(
                        Action::ImportCssTheme {
                            id: None,
                            name,
                            author,
                            source_url: Some(legacy.url),
                            css: legacy.css,
                            activate: true,
                        },
                        ctx,
                    );
                }
                if let Some(luna) = self.plugins.luna.clone() {
                    luna.disable_themes();
                }
            }
        }
        for (url, error) in crate::luna::themes::take_failed_themes() {
            let (name, _) = self.resolve_theme_display_name(&url, None, None);
            self.toast_error(format!("Failed to load theme {name}: {error}"));
        }
        let mut drained_any = false;
        while let Some(pending) = crate::luna::themes::take_pending_native_import() {
            drained_any = true;
            if pending.user_initiated || self.settings.native_theme.is_none() {
                let (name, author) =
                    self.resolve_theme_display_name(&pending.url, pending.name, pending.author);
                let in_use = self.native_themes.imported_by_source_url(&pending.url);
                let in_use =
                    in_use.is_some_and(|t| self.settings.native_theme.as_ref() == Some(&t.id));
                self.apply(
                    Action::ImportCssTheme {
                        id: None,
                        name,
                        author,
                        source_url: Some(pending.url),
                        css: pending.css,
                        activate: pending.enabled || in_use,
                    },
                    ctx,
                );
            }
        }
        if drained_any && let Some(luna) = self.plugins.luna.clone() {
            luna.disable_themes();
        }
    }

    /// The plugins' work for this frame.
    pub(super) fn plugins_tick(&mut self, ctx: &egui::Context) {
        // Emergency theme reset shortcut (Ctrl+Shift+T / Cmd+Shift+T): works
        // regardless of whether TidaLuna plugins are enabled, immediately
        // restoring stock Default in 1 frame with zero reveal flash and wiping
        // any stray `<style data-luna-theme>` tags.
        if ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::T)
                || i.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::T,
                )
        }) {
            let prev_reveal = self.reveal_theme_changes;
            self.reveal_theme_changes = false;
            self.apply(Action::SetNativeTheme(None), ctx);
            if self.theme_studio.is_open() {
                // Unsaved edits stay in Theme Studio, off the screen.
                self.theme_studio.suspend_preview();
                self.applied_theme_key = None;
                self.apply_theme(ctx);
            }
            self.reveal_theme_changes = prev_reveal;
            if let Some(luna) = self.plugins.luna.clone() {
                luna.disable_themes();
            }
        }
        // Luna on or off follows the master switch.
        let wanted = (self.settings.plugins.luna_enabled && !self.offline) || demo_luna().is_some();
        // In TIDAL plugins load after the sign-in: they read the account
        // (`session.userId`) as they start. Hold Luna until the account is
        // known, or for 15 s when TIDAL does not answer.
        let signing_in = !self.offline
            && self.user.is_none()
            && matches!(
                self.auth,
                crate::backend::AuthStatus::Starting
                    | crate::backend::AuthStatus::Connecting
                    | crate::backend::AuthStatus::Connected { .. }
            );
        let hold = wanted
            && self.plugins.luna.is_none()
            && signing_in
            && self
                .plugins
                .held_since
                .get_or_insert_with(std::time::Instant::now)
                .elapsed()
                < Duration::from_secs(15);
        if hold {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if wanted && !hold && self.plugins.luna.is_none() && self.plugins.luna_error.is_none() {
            // Plugins read the state as they load: the account and what is
            // playing are there before the first sync.
            let now = self.now_playing();
            let snap = self.luna_playback(now.as_ref());
            self.plugins.host.replace_snapshot(snap);
            self.plugins
                .host
                .sync_track_ended_baseline(self.local.track_ended_seq);
            self.luna_sync_cache.snapshot_sig = None;
            crate::luna::themes::set_native_theme_mode(true);
            self.plugins.start_luna(self.dirs.luna_dir());
            if let (Some(luna), Some(urls)) = (&self.plugins.luna, demo_luna()) {
                // Installed ones load from disk; installing again would reload them.
                let installed = std::fs::read_to_string(self.dirs.luna_dir().join("plugins.json"))
                    .unwrap_or_default();
                // Themes go in one after another (`crate::demo::DemoThemes`).
                #[cfg(any(test, feature = "demo"))]
                let mut themes = Vec::new();
                for url in urls.iter().filter(|url| !installed.contains(url.as_str())) {
                    if url.ends_with(".css") {
                        #[cfg(any(test, feature = "demo"))]
                        themes.push(url.clone());
                        #[cfg(not(any(test, feature = "demo")))]
                        luna.install_theme(url);
                    } else {
                        luna.install(url);
                    }
                }
                #[cfg(any(test, feature = "demo"))]
                crate::demo::themes_at_start(&mut self.plugins.demo_themes, themes);
            }
        } else if !wanted && self.plugins.luna.is_some() {
            self.plugins.stop_luna();
            // The next runtime has been told nothing yet.
            self.luna_sync_cache = LunaSyncCache::default();
            self.legacy_theme_migrated = false;
            crate::luna::themes::clear_cached_themes();
        }
        // The demo's themes (at start, and a dev script's `theme` control).
        #[cfg(any(test, feature = "demo"))]
        if let Some(luna) = &self.plugins.luna {
            if let Some(urls) = self.plugins.demo_themes.take() {
                self.plugins.demo_installer.replace(luna, urls);
            }
            if self.plugins.demo_installer.tick(luna) {
                ctx.request_repaint_after(Duration::from_millis(50));
            } else {
                crate::demo::set_themes_ready(true);
            }
        }
        if !wanted {
            self.plugins.luna_error = None;
            self.pending_plugin_links.clear();
            self.pending_plugin_install_confirm = None;
        }
        if let Some(luna) = self.plugins.luna.as_ref()
            && !self.pending_plugin_links.is_empty()
        {
            for url in std::mem::take(&mut self.pending_plugin_links) {
                luna.event(LunaEvent::OpenUrl(url));
            }
        }

        let outcomes = self.plugins.gate.poll();
        self.apply_gate_outcomes(outcomes, ctx);
        if !self.plugins.gate.is_idle() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        for request in self.plugins.host.take_requests() {
            self.handle_host_request(request, ctx);
        }
        self.draw_plugin_media_menu(ctx);

        if let Some(luna) = self.plugins.luna.as_ref() {
            let active = luna.has_active_content();
            let version_changed = luna.snapshot_version() != self.plugins.seen.snapshot_version;
            if active || version_changed {
                let now = self.now_playing();
                let window = ctx.input(|i| {
                    let v = i.viewport();
                    WindowState {
                        fullscreen: v.fullscreen.unwrap_or(false)
                            || crate::ui::plugin_dom::fullscreen_emulated(),
                        maximized: v.maximized.unwrap_or(false),
                        minimized: v.minimized.unwrap_or(false),
                        focused: v.focused.unwrap_or(true),
                    }
                });
                self.plugins.host.set_window(window);
                self.plugins
                    .host
                    .set_next_pass(self.next_pass().map(|due| std::time::Instant::now() + due));
                let hidden = self.luna_hidden(ctx, window);
                self.plugins.host.set_hidden(hidden);
                self.luna_visibility(hidden);
                let screens = crate::luna::screen::changes();
                if self.plugins.seen.screens != screens {
                    self.plugins.seen.screens = screens;
                    if let Some(luna) = &self.plugins.luna {
                        luna.screens_changed();
                    }
                }
                if self.plugins.seen.focused != Some(window.focused) {
                    self.plugins.seen.focused = Some(window.focused);
                    if let Some(luna) = &self.plugins.luna {
                        luna.set_focused(window.focused);
                    }
                }
                self.luna_sync(now.as_ref(), window);
            }
            self.luna_background(ctx);
            #[cfg(feature = "demo")]
            if demo_luna().is_some() || std::env::var_os("TIDALFAST_LUNA_DUMP").is_some() {
                self.demo_luna_dump();
            }
        }
        let luna_snapshot_ready = self
            .plugins
            .luna
            .as_ref()
            .is_some_and(|l| l.snapshot_version() > 0);
        self.process_native_theme_migrations(ctx, luna_snapshot_ready);
    }

    /// Tell plugins when the window is hidden (minimized, closed to the tray)
    /// or shown again; their timers and animation frames slow down while it
    /// is, as in a browser's background tab.
    /// Whether plugins see the page hidden (`document.hidden`: frames
    /// paused, timers at most once a second): nobody can see the window,
    /// because it is minimised, closed to the tray or covered by other
    /// windows.
    pub(super) fn luna_hidden(&self, ctx: &egui::Context, window: WindowState) -> bool {
        window.minimized || self.window_hidden || crate::occlusion::covered(ctx)
    }

    /// After drawing: tells plugins whether the Plugins tab, where their
    /// Settings are mounted, is on screen, when that changed.
    pub(crate) fn luna_settings_view(&mut self) {
        let open = std::mem::take(&mut self.plugins.settings_drawn);
        if self.plugins.seen.settings_open == Some(open) {
            return;
        }
        if let Some(luna) = &self.plugins.luna {
            self.plugins.seen.settings_open = Some(open);
            luna.set_settings_open(open);
        }
    }

    pub(crate) fn luna_visibility(&mut self, hidden: bool) {
        if self.plugins.seen.hidden == Some(hidden) {
            return;
        }
        self.plugins.seen.hidden = Some(hidden);
        if let Some(luna) = &self.plugins.luna {
            luna.set_hidden(hidden);
        }
    }

    /// Luna's background work the user should hear about, and its
    /// emergency theme shortcut (Ctrl+Shift+T turns every theme off).
    fn luna_background(&mut self, _ctx: &egui::Context) {
        let Some(luna) = self.plugins.luna.clone() else {
            return;
        };
        for u in luna.background_updates_since(self.plugins.updates_seen) {
            self.plugins.updates_seen = self.plugins.updates_seen.max(u.seq);
            let text = crate::i18n::gettext(self.locale, "{name} updated to {version}")
                .replace("{name}", &u.name)
                .replace("{version}", u.version.as_deref().unwrap_or("a new build"));
            self.toast(text);
        }
    }

    /// Demo builds with `TIDALFAST_DEMO_LUNA` (or `TIDALFAST_LUNA_DUMP` in a
    /// real, signed-in session): every two seconds, the plugins'
    /// status and logs and the DOM overlay go to `luna-dump.json` in the
    /// state directory, for checking plugins in an off-screen window.
    ///
    /// The JSON is made and written on a thread of its own: with a theme's
    /// overlay it took tens of milliseconds of the window's thread, every
    /// two seconds, which showed in the demo bench's slowest frames. A dump
    /// still being written when the next is due skips that one.
    #[cfg(feature = "demo")]
    fn demo_luna_dump(&self) {
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, Ordering};
        static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
        static WRITING: AtomicBool = AtomicBool::new(false);
        let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        *last = Some(std::time::Instant::now());
        let Some(luna) = &self.plugins.luna else {
            return;
        };
        if WRITING.swap(true, Ordering::AcqRel) {
            return;
        }
        let snap = luna.snapshot();
        let overlay = luna.dom_overlay();
        // `TIDALFAST_DEMO_LUNA_DUMP_LOGS=<n>`: how many log lines per plugin.
        let keep = std::env::var("TIDALFAST_DEMO_LUNA_DUMP_LOGS")
            .ok()
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(15);
        let path = self.dirs.luna_dir().with_file_name("luna-dump.json");
        demo_off_thread(move || {
            let plugins: Vec<Value> = snap
                .plugins
                .iter()
                .map(|p| {
                    json!({
                        "name": p.name,
                        "status": format!("{:?}", p.status),
                        "logs": p.logs.iter().rev().take(keep).map(|l| format!("{:?} {}", l.level, l.message)).collect::<Vec<_>>(),
                    })
                })
                .collect();
            let dump = json!({
                "plugins": plugins,
                "runtime": snap.runtime_log.iter().rev().take(15).map(|l| l.message.clone()).collect::<Vec<_>>(),
                "overlay": &*overlay,
            });
            let _ = std::fs::write(path, serde_json::to_vec_pretty(&dump).unwrap_or_default());
            WRITING.store(false, Ordering::Release);
        });
    }

    /// The state Luna plugins read.
    pub(super) fn luna_playback(&mut self, now: Option<&NowPlaying>) -> PlaybackSnapshot {
        self.luna_shared(now);
        let seen = &self.plugins.seen;
        let [favorite_tracks, favorite_albums, favorite_artists] = seen.favorite_lists.clone();
        let mut snap = PlaybackSnapshot {
            // The account is there whether or not a song is: plugins read
            // `session.userId` as they load, before anything plays
            // (playlist-tools: "Not logged in").
            user_id: self.user_id().map(str::to_string),
            // `session.countryCode` (TidalApi.queryArgs, catalogue reads).
            country_code: self.user.as_ref().and_then(|u| u.country.clone()),
            profile_name: self.user.as_ref().and_then(|u| u.display_name.clone()),
            // Exclusive output exists on Windows (WASAPI) and Linux (ALSA).
            exclusive_mode: cfg!(any(windows, target_os = "linux"))
                .then_some(self.settings.bit_perfect),
            favorite_tracks,
            favorite_albums,
            favorite_artists,
            favorite_playlists: self.luna_sync_cache.favorite_playlists.clone(),
            // The queue's songs, for `content.mediaItems` (empty while
            // nothing plays, as the queue is).
            known_items: Arc::clone(&seen.items),
            ..PlaybackSnapshot::default()
        };
        let fav_videos = self.plugins.host.favorite_videos();
        if !fav_videos.is_empty() {
            snap.track_lists.insert(
                crate::luna::redux::FAVORITE_VIDEOS_LIST_KEY.to_string(),
                fav_videos,
            );
        }
        let Some(now) = now else {
            snap.volume = f64::from(volume_to_percent(self.local.volume));
            return snap;
        };
        snap.state = if now.resuming {
            LunaState::Paused
        } else if now.loading {
            LunaState::Stalled
        } else if now.playing {
            LunaState::Playing
        } else {
            LunaState::Paused
        };
        snap.desired_state = if now.playing {
            LunaState::Playing
        } else {
            LunaState::Paused
        };
        // What is heard, as TIDAL's player reports it and the app's own
        // lyrics follow: the engine's position runs ahead of the speakers
        // by the sound the output has queued.
        snap.position = f64::from(self.lyrics_position_ms(now)) / 1000.0;
        snap.duration = Some(f64::from(now.duration_ms) / 1000.0);
        snap.volume = f64::from(now.volume_percent);
        snap.muted = now.volume_percent == 0;
        snap.shuffle = now.shuffle;
        snap.repeat = luna_repeat(now.repeat);
        if media_id_kind(&now.uri).is_some() {
            snap.current_index = Some(self.luna_history_len());
        }
        snap.queue = Arc::clone(&self.plugins.seen.queue_rows);
        // On this computer's queue a plugin takes out any row (the songs the
        // user queued, and the rest of a context for this pass of it, queue.md
        // rule 12); its clear takes out only the queued ones (rule 7).
        let local = self.queue_locally_reorderable();
        snap.removable_rows = if local { None } else { Some(0) };
        snap.clearable_rows = Some(if local { self.queued_rows_len() } else { 0 });
        snap.source = self.playing_context_uri().and_then(|uri| {
            let mut parts = uri.split(':');
            let _ = parts.next();
            let kind = parts.next()?.to_string();
            let id = parts.next().unwrap_or_default().to_string();
            let kind = if kind == "collection" {
                "favoriteTracks".to_string()
            } else {
                kind
            };
            let name = Page::from_uri(&uri).and_then(|_| self.station_name(&uri));
            Some(QueueSource {
                url: Some(format!("/{kind}/{id}")),
                kind,
                id,
                name,
            })
        });
        let cached_track = if tidal_id_str(&now.uri, "video").is_some() {
            now.id
                .as_ref()
                .and_then(|id| self.track_cache.get(&format!("video:{id}")))
        } else {
            now.id.as_ref().and_then(|id| self.track_cache.get(id))
        };
        let track_sig = cached_track.map_or(0usize, |t| (track_fingerprint(t) as usize).max(1));
        let reuse_current = self
            .plugins
            .seen
            .current_item_key
            .as_ref()
            .is_some_and(|(uri, sig)| *sig == track_sig && uri == &now.uri);
        if !reuse_current {
            let built = cached_track.map(track_json);
            self.plugins.seen.current_item_key = Some((now.uri.clone(), track_sig));
            self.plugins.seen.current_item_json = built;
        }
        snap.current_item = self.plugins.seen.current_item_json.clone();
        // The stream's format is the playing song's only once the engine
        // plays that song: a song just double-clicked is shown at once,
        // while the engine still reports the one before it, whose format
        // plugins took for the new song's (Tidal Tags' pill kept the
        // previous song's figures). Until the stream says, the context
        // names the tier the song is expected at and no figures.
        let format = self
            .local
            .format
            .as_ref()
            .filter(|_| self.local.track.as_ref().is_some_and(|t| t.uri == now.uri));
        if now.local
            && let Some(format) = format
        {
            snap.audio_quality = format.quality.map(|q| q.api_name().to_string());
            snap.bit_depth = format.bit_depth;
            snap.sample_rate = Some(format.sample_rate);
            snap.codec = Some(format.codec.clone());
            snap.bitrate = format.bitrate;
        } else if now.local {
            let track = now.id.as_ref().and_then(|id| self.track_cache.get(id));
            snap.audio_quality = Some(
                expected_quality(track, self.settings.quality())
                    .api_name()
                    .to_string(),
            );
        }
        if now.local
            && self
                .local
                .track
                .as_ref()
                .is_some_and(|track| track.uri == now.uri)
        {
            snap.replace_ended = self.local.replace_ended;
            snap.replaced_duration = self.local.source_ms.map(|ms| f64::from(ms) / 1000.0);
            snap.replaced_audio = if self.local.replace_failed {
                Some(false)
            } else {
                self.local
                    .format
                    .as_ref()
                    .is_some_and(|f| f.origin == AudioOrigin::Plugin)
                    .then_some(true)
            };
        }
        snap
    }

    /// Lightweight fingerprint of every input that affects `PlaybackSnapshot`
    /// or `luna_sync` events, avoiding `serde_json::Value` clones and
    /// `replace_snapshot` swaps on steady frames.
    fn luna_sync_fingerprint(&self, now: Option<&NowPlaying>, window: WindowState) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.user_id().hash(&mut h);
        self.user
            .as_ref()
            .and_then(|u| u.country.as_deref())
            .hash(&mut h);
        self.user
            .as_ref()
            .and_then(|u| u.display_name.as_deref())
            .hash(&mut h);
        self.settings.bit_perfect.hash(&mut h);
        self.settings.quality().hash(&mut h);
        self.settings.tidal_quality.hash(&mut h);
        self.settings.normalisation.hash(&mut h);
        self.settings.autoplay.hash(&mut h);
        self.settings.allow_explicit.hash(&mut h);
        self.luna_sync_cache.force_volume.hash(&mut h);
        self.locale.tag().hash(&mut h);
        self.queue_history.len().hash(&mut h);
        self.queue_history
            .last()
            .map(|t| t.uri.as_str())
            .hash(&mut h);
        self.active_content_fingerprint().hash(&mut h);
        self.playing_playlist_fingerprint().hash(&mut h);
        self.plugins.seen.queue_made.hash(&mut h);
        self.plugins.seen.items_key.hash(&mut h);
        self.plugins.seen.favorites_key.hash(&mut h);
        self.plugins.seen.page_list.hash(&mut h);
        let fav_videos = self.plugins.host.favorite_videos();
        Arc::as_ptr(&fav_videos).hash(&mut h);
        fav_videos.len().hash(&mut h);
        self.page().hash(&mut h);
        self.now_playing_view.hash(&mut h);
        std::mem::discriminant(&self.now_playing_tab).hash(&mut h);
        window.fullscreen.hash(&mut h);
        self.lyrics_uri.hash(&mut h);
        let lyrics_kind: u8 = match &self.lyrics {
            Loadable::NotLoaded => 0,
            Loadable::Loading => 1,
            Loadable::Loaded(Some(l)) if !l.lines.is_empty() => 2,
            Loadable::Loaded(_) => 3,
            Loadable::Failed(_) => 4,
        };
        lyrics_kind.hash(&mut h);
        self.local.track_sequence.hash(&mut h);
        self.local.seek_sequence.hash(&mut h);
        self.local.preload_sequence.hash(&mut h);
        self.local.position_ms.hash(&mut h);
        self.local.volume.hash(&mut h);
        self.local
            .track
            .as_ref()
            .map(|t| t.uri.as_str())
            .hash(&mut h);
        self.local.replace_ended.hash(&mut h);
        self.local.track_ended_seq.hash(&mut h);
        self.local.ended_uri.hash(&mut h);
        self.local.replace_failed.hash(&mut h);
        self.local.source_ms.hash(&mut h);
        if let Some(format) = &self.local.format {
            1u8.hash(&mut h);
            format.codec.hash(&mut h);
            format.sample_rate.hash(&mut h);
            format.bit_depth.hash(&mut h);
            format.quality.hash(&mut h);
            format.bitrate.hash(&mut h);
            (format.origin == AudioOrigin::Plugin).hash(&mut h);
        } else {
            0u8.hash(&mut h);
        }
        self.plugins
            .luna
            .as_ref()
            .map(crate::luna::Luna::snapshot_version)
            .hash(&mut h);
        if let Some(now) = now {
            1u8.hash(&mut h);
            now.uri.hash(&mut h);
            now.id.hash(&mut h);
            now.playing.hash(&mut h);
            now.loading.hash(&mut h);
            now.resuming.hash(&mut h);
            now.local.hash(&mut h);
            now.duration_ms.hash(&mut h);
            now.volume_percent.hash(&mut h);
            now.shuffle.hash(&mut h);
            std::mem::discriminant(&now.repeat).hash(&mut h);
            self.lyrics_position_ms(now).hash(&mut h);
            let context_uri = self.playing_context_uri();
            context_uri.hash(&mut h);
            context_uri
                .as_deref()
                .and_then(|uri| Page::from_uri(uri).and_then(|_| self.station_name(uri)))
                .hash(&mut h);
            self.queue_locally_reorderable().hash(&mut h);
            self.queued_rows_len().hash(&mut h);
            let cached_track = if tidal_id_str(&now.uri, "video").is_some() {
                now.id
                    .as_ref()
                    .and_then(|id| self.track_cache.get(&format!("video:{id}")))
            } else {
                now.id.as_ref().and_then(|id| self.track_cache.get(id))
            };
            cached_track.map(track_fingerprint).hash(&mut h);
        } else {
            0u8.hash(&mut h);
        }
        h.finish()
    }

    /// Refresh what plugins read and tell them what changed.
    pub(super) fn luna_sync(&mut self, now: Option<&NowPlaying>, window: WindowState) {
        let _sync_timer = crate::luna::ui_stats::time_luna_sync();
        // Keep shared queue/favorites/page-list caches current before dirty-checking.
        self.luna_shared(now);
        self.luna_page_list();
        let sync_sig = self.luna_sync_fingerprint(now, window);
        if self.luna_sync_cache.snapshot_sig == Some(sync_sig) && self.plugins.seen.page.is_some() {
            return;
        }
        // The queue, its songs and the favourites are the ones plugins have
        // until they change ([`Self::luna_shared`]).
        let snap = self.luna_playback(now);
        let now_playing_view = self.now_playing_view;
        let now_playing_tab = self.now_playing_tab;
        let lyrics_state = {
            let id = now.and_then(|n| n.id.clone());
            // The words the app holds are the playing song's only when it
            // looked them up for it (it does for its Lyrics tab, or when a
            // plugin asks): after a song change they are the song before's.
            let current = now.is_some_and(|n| self.lyrics_uri.as_deref() == Some(n.uri.as_str()));
            let status = match &self.lyrics {
                _ if !current => 0u8,
                Loadable::NotLoaded => 0u8,
                Loadable::Loading => 1,
                Loadable::Loaded(Some(l)) if !l.lines.is_empty() => 2,
                Loadable::Loaded(_) | Loadable::Failed(_) => 3,
            };
            id.map(|id| (id, status))
        };
        let lyrics_event = match (&lyrics_state, &self.plugins.seen.lyrics) {
            (Some((id, status)), prev) if prev.as_ref() != lyrics_state.as_ref() => {
                // What `MediaItem.lyrics()` answers when TIDAL has no words
                // for the song: the app's, once its lookup ends.
                match (status, &self.lyrics) {
                    (1, _) => self.plugins.host.set_app_lyrics(id, None),
                    (2, Loadable::Loaded(Some(l))) => {
                        self.plugins
                            .host
                            .set_app_lyrics(id, Some(Some(luna_lyrics(id, l))));
                    }
                    (3, _) => self.plugins.host.set_app_lyrics(id, Some(None)),
                    _ => {}
                }
                match (status, &self.lyrics) {
                    (1, _) => Some(("content/LOAD_ITEM_LYRICS", json!({ "trackId": id }))),
                    (2, Loadable::Loaded(Some(l))) => {
                        Some(("content/LOAD_ITEM_LYRICS_SUCCESS", luna_lyrics(id, l)))
                    }
                    (3, _) => Some(("content/LOAD_ITEM_LYRICS_FAIL", json!({ "trackId": id }))),
                    _ => None,
                }
            }
            _ => None,
        };
        let page = crate::plugins::gate::page_path(self.page());
        let search = crate::plugins::gate::page_search(self.page());
        let track_sequence = self.local.track_sequence;
        let seek_sequence = self.local.seek_sequence;
        let track_ended_seq = self.local.track_ended_seq;
        let ended_uri = self.local.ended_uri.clone();
        let engine_position_ms = self.local.position_ms;
        let engine_uri = self.local.track.as_ref().map(|t| t.uri.clone());
        let current_state = snap.state;
        let current_track_id: Option<String> = now
            .and_then(|n| media_id_kind(&n.uri))
            .map(|(id, _)| id.to_string());
        let route = format!("{page}{search}");
        let route_changed = self.plugins.seen.page.as_deref() != Some(route.as_str());
        // Only build or clone the route JSON when the route actually changed;
        // mid-session plugin hydration below resolves it lazily so a concurrent
        // `snapshot_version` bump can never hand a plugin `Value::Null`.
        let mut route_payload = route_changed.then(|| {
            cached_route_payload(&mut self.plugins.seen.route_cache, &route, &page, &search)
        });
        let mut emitted_track = false;
        let mut emitted_state = false;
        let mut emitted_route = false;
        let mut events = Vec::new();
        let host = &self.plugins.host;
        let seen = &mut self.plugins.seen;
        if let Some(now) = now {
            // A song the app shows before the engine has it (the one just
            // asked for, or the remembered one shown paused at the start) is
            // not yet an occurrence of the engine's: it has no sequence.
            let provisional = now.local && engine_uri.as_deref() != Some(now.uri.as_str());
            let occurrence_seq = if provisional { 0 } else { track_sequence };
            let occurrence = (now.uri.clone(), occurrence_seq);
            let opening = seen.track_provisional
                && !provisional
                && seen.track.as_ref().is_some_and(|(uri, _)| *uri == now.uri);
            if let Some((ended_id, ended_kind)) = host.observe_track_end(
                media_id_kind(&now.uri).map(|(id, kind)| {
                    (
                        now.uri.as_str(),
                        occurrence_seq,
                        id,
                        kind,
                        snap.state,
                        snap.position,
                        snap.duration.unwrap_or(0.0),
                    )
                }),
                snap.replace_ended,
                (track_ended_seq, ended_uri.as_deref()),
                opening,
            ) {
                events.push(LunaEvent::Action {
                    kind: "playbackControls/ENDED".into(),
                    payload: json!({ "productId": ended_id, "productType": ended_kind }),
                });
            }
            if seen.track.as_ref() != Some(&occurrence) {
                // The engine opening the song that was shown first is that
                // song, which plugins were told of when it was shown: TIDAL's
                // player sends one transition for it.
                seen.track = Some(occurrence);
                seen.track_provisional = provisional;
                if !opening {
                    if let Some((id, _)) = media_id_kind(&now.uri) {
                        events.push(LunaEvent::TrackChanged { id: id.to_string() });
                        emitted_track = true;
                    }
                    seen.position_s = None;
                }
            }
            if seen.seek_sequence != Some(seek_sequence) {
                if seen.seek_sequence.is_some() {
                    // Where the seek went, as TIDAL sends it, not the
                    // heard position behind it.
                    // (The engine's position is the target until it plays on.)
                    let target_ms = if now.local {
                        engine_position_ms
                    } else {
                        now.position_ms
                    };
                    events.push(LunaEvent::Seek(f64::from(target_ms) / 1000.0));
                }
                seen.seek_sequence = Some(seek_sequence);
            }
            events.extend(preload_event(&mut seen.preload_sequence, &self.local));
            let second = snap.position as u32;
            if seen.position_s != Some(second) {
                seen.position_s = Some(second);
                events.push(LunaEvent::Position(snap.position));
            }
        } else if let Some((ended_id, ended_kind)) = host.observe_track_end(
            None,
            snap.replace_ended,
            (track_ended_seq, ended_uri.as_deref()),
            false,
        ) {
            events.push(LunaEvent::Action {
                kind: "playbackControls/ENDED".into(),
                payload: json!({ "productId": ended_id, "productType": ended_kind }),
            });
        }
        if seen.state != Some(snap.state) {
            seen.state = Some(snap.state);
            events.push(LunaEvent::PlaybackState(snap.state));
            emitted_state = true;
        }
        let volume = snap.volume.round() as u8;
        if seen.volume != Some(volume) {
            if seen.volume.is_some() {
                events.push(LunaEvent::Volume(snap.volume));
            }
            seen.volume = Some(volume);
        }
        if seen.shuffle != Some(snap.shuffle) {
            if seen.shuffle.is_some() {
                events.push(LunaEvent::Shuffle(snap.shuffle));
            }
            seen.shuffle = Some(snap.shuffle);
        }
        if seen.repeat != Some(snap.repeat) {
            if seen.repeat.is_some() {
                events.push(LunaEvent::Repeat(snap.repeat));
            }
            seen.repeat = Some(snap.repeat);
        }
        // The rows are made again exactly when the queue's songs change.
        if seen.queue != Some(seen.queue_made) {
            if seen.queue.is_some() {
                events.push(LunaEvent::QueueChanged);
            }
            seen.queue = Some(seen.queue_made);
        }
        let favorites = snap.favorite_tracks.len()
            + snap.favorite_albums.len()
            + snap.favorite_artists.len()
            + host.favorite_videos().len();
        if seen.favorites != Some(favorites) {
            if seen.favorites.is_some() {
                events.push(LunaEvent::FavoritesChanged);
            }
            seen.favorites = Some(favorites);
        }
        if route_changed {
            events.push(LunaEvent::Action {
                kind: "router/NAVIGATED".into(),
                payload: route_payload.clone().unwrap_or(Value::Null),
            });
            events.push(LunaEvent::Action {
                kind: "page/SET_PAGE_ID".into(),
                payload: json!({ "pageId": page.trim_start_matches('/').replace('/', ".") }),
            });
            seen.page = Some(route.clone());
            emitted_route = true;
        }
        if seen.now_playing_view != Some(now_playing_view) {
            if seen.now_playing_view.is_some() || now_playing_view {
                events.push(LunaEvent::Action {
                    kind: if now_playing_view {
                        "view/ENTERED_NOWPLAYING"
                    } else {
                        "view/EXIT_NOWPLAYING"
                    }
                    .into(),
                    payload: Value::Null,
                });
            }
            seen.now_playing_view = Some(now_playing_view);
        }
        events.extend(view_event(&mut seen.now_playing_tab, now_playing_tab));
        if seen.fullscreen != Some(window.fullscreen) {
            if seen.fullscreen.is_none() {
                // Once, as TIDAL's player reports it when it starts.
                events.push(LunaEvent::Action {
                    kind: "view/FULLSCREEN_ALLOWED".into(),
                    payload: json!(true),
                });
            }
            if seen.fullscreen.is_some() || window.fullscreen {
                events.push(LunaEvent::Action {
                    kind: if window.fullscreen {
                        "view/REQUEST_FULLSCREEN"
                    } else {
                        "view/EXIT_FULLSCREEN"
                    }
                    .into(),
                    payload: Value::Null,
                });
            }
            seen.fullscreen = Some(window.fullscreen);
        }
        if let Some((kind, payload)) = lyrics_event {
            events.push(LunaEvent::Action {
                kind: kind.into(),
                payload,
            });
        }
        seen.lyrics = lyrics_state;
        // The Bit-perfect setting is `player.activeDeviceMode`: announced
        // once as the store starts and again whenever it changes here.
        if seen.exclusive != snap.exclusive_mode {
            if let Some(on) = snap.exclusive_mode {
                events.push(LunaEvent::Action {
                    kind: "player/SET_DEVICE_MODE".into(),
                    payload: json!(if on { "exclusive" } else { "shared" }),
                });
            }
            seen.exclusive = snap.exclusive_mode;
        }
        // Keep Redux `settings.*`, `player.forceVolume`, and `locale` aligned
        // with real Tidalfast settings on startup and whenever they change.
        let settings_now = (
            self.settings.tidal_quality.as_str(),
            self.settings.normalisation,
            self.settings.autoplay,
            self.settings.allow_explicit,
            self.luna_sync_cache.force_volume,
            self.locale.tag(),
        );
        let prev_settings = self.luna_sync_cache.settings_synced.as_ref();
        if prev_settings.is_none_or(|p| (p.0.as_str(), p.1, p.2, p.3, p.4, p.5) != settings_now) {
            if prev_settings.is_none_or(|p| p.0 != self.settings.tidal_quality) {
                events.push(LunaEvent::Action {
                    kind: "settings/SET_STREAMING_QUALITY".into(),
                    payload: json!({ "quality": self.settings.tidal_quality }),
                });
            }
            if prev_settings.is_none_or(|p| p.1 != self.settings.normalisation) {
                events.push(LunaEvent::Action {
                    kind: "settings/SET_AUDIO_NORMALIZATION".into(),
                    payload: json!(if self.settings.normalisation {
                        "ALBUM"
                    } else {
                        "NONE"
                    }),
                });
            }
            if prev_settings.is_none_or(|p| p.2 != self.settings.autoplay) {
                events.push(LunaEvent::Action {
                    kind: "settings/SET_AUTOPLAY".into(),
                    payload: json!({ "autoPlay": self.settings.autoplay }),
                });
            }
            if prev_settings.is_none_or(|p| p.3 != self.settings.allow_explicit) {
                events.push(LunaEvent::Action {
                    kind: "settings/SET_EXPLICIT_CONTENT_TOGGLE".into(),
                    payload: json!({ "isEnabled": self.settings.allow_explicit }),
                });
            }
            if prev_settings.is_none_or(|p| p.4 != self.luna_sync_cache.force_volume) {
                events.push(LunaEvent::Action {
                    kind: "player/SET_FORCE_VOLUME".into(),
                    payload: json!({ "on": self.luna_sync_cache.force_volume }),
                });
            }
            if prev_settings.is_none_or(|p| p.5 != self.locale.tag()) {
                events.push(LunaEvent::Action {
                    kind: "locale/BUNDLE_SWITCH_SUCCESS".into(),
                    payload: json!({ "bundleName": self.locale.tag().to_ascii_lowercase() }),
                });
            }
            self.luna_sync_cache.settings_synced = Some((
                self.settings.tidal_quality.clone(),
                self.settings.normalisation,
                self.settings.autoplay,
                self.settings.allow_explicit,
                self.luna_sync_cache.force_volume,
                self.locale.tag(),
            ));
        }
        self.push_content_metadata_events(&mut events);
        #[cfg(test)]
        SNAPSHOT_REPLACES.with(|n| n.set(n.get() + 1));
        self.plugins.host.replace_snapshot(snap);
        self.luna_sync_cache.snapshot_sig = Some(sync_sig);
        if let Some(luna) = &self.plugins.luna {
            for event in events {
                luna.event(event);
            }
            let version = luna.snapshot_version();
            if version != self.plugins.seen.snapshot_version {
                let luna_snap = luna.snapshot();
                self.plugins.seen.snapshot_version = luna_snap.version;
                self.plugins.seen.hydrated_plugins.retain(|name, _| {
                    luna_snap
                        .plugins
                        .iter()
                        .any(|p| p.name == *name && p.enabled)
                });
                let hydrate_route = route_payload.get_or_insert_with(|| {
                    cached_route_payload(&mut self.plugins.seen.route_cache, &route, &page, &search)
                });
                for (plugin_name, seq) in &luna_snap.loaded_seqs {
                    let already_hydrated = self
                        .plugins
                        .seen
                        .hydrated_plugins
                        .insert(plugin_name.clone(), *seq)
                        .is_some();
                    if already_hydrated {
                        continue;
                    }
                    let missed = mid_session_initial_events(
                        current_track_id.as_deref(),
                        current_state,
                        hydrate_route,
                        emitted_track,
                        emitted_state,
                        emitted_route,
                    );
                    luna.deliver_events_to_plugin(plugin_name, missed);
                }
            }
        }
    }

    /// Shows the user-confirmation modal for a `tidaluna://settings/store?installFromURL=...`
    /// deep link so external links never install plugin code silently.
    pub(super) fn show_plugin_install_confirm(&mut self, ctx: &egui::Context) {
        let Some(url) = self.pending_plugin_install_confirm.clone() else {
            return;
        };
        let is_store = is_store_url(&url);
        let palette = crate::ui::dialogs::dialog_palette(&self.palette);
        let locale = self.locale;
        let title: std::borrow::Cow<'_, str> = if is_store {
            "Add plugin store?".into()
        } else {
            gettext(locale, "Install plugin?")
        };
        let prompt_body: std::borrow::Cow<'_, str> = if is_store {
            "A link asked to add a TidaLuna plugin store from:".into()
        } else {
            gettext(locale, "A link asked to install a TidaLuna plugin from:")
        };
        let confirm_label: std::borrow::Cow<'_, str> = if is_store {
            "Add store".into()
        } else {
            gettext(locale, "Install")
        };
        let mut close = ctx.input(|input| input.key_pressed(egui::Key::Escape));
        let mut confirm = false;
        let frame = egui::Frame::new()
            .fill(palette.overlay)
            .stroke(egui::Stroke::new(1.0, palette.outline))
            .corner_radius(egui::CornerRadius::same(theme::RADIUS + 4))
            .inner_margin(egui::Margin::same(24))
            .shadow(egui::epaint::Shadow {
                offset: [0, 10],
                blur: 40,
                spread: 0,
                color: palette.shadow,
            });
        egui::Window::new(title.as_ref())
            .id(egui::Id::new("tidalfast-plugin-install-confirm"))
            .title_bar(false)
            .resizable(false)
            .auto_sized()
            .frame(frame)
            .default_width(480.0)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                theme::apply_colors(ui, &palette);
                ui.set_width(480.0_f32.min((ctx.content_rect().width() - 64.0).max(240.0)));
                theme::text(ui, title.as_ref(), theme::bold(20.0), palette.text);
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(prompt_body.as_ref())
                            .font(theme::regular(14.0))
                            .color(palette.secondary),
                    )
                    .wrap()
                    .selectable(false),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&url)
                            .font(theme::medium(13.0))
                            .color(palette.text),
                    )
                    .wrap(),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ready = self.plugins.luna.is_some();
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                theme::pill_button(ui, &palette, confirm_label.as_ref(), true)
                            })
                            .inner
                            .clicked()
                        {
                            confirm = true;
                        }
                        ui.add_space(8.0);
                        if theme::link(
                            ui,
                            gettext(locale, "Cancel"),
                            theme::medium(14.0),
                            palette.secondary,
                        )
                        .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });
        if confirm {
            if let Some(luna) = self.plugins.luna.as_ref() {
                if is_store {
                    luna.add_store(&url);
                } else {
                    luna.install(&url);
                }
                self.pending_plugin_install_confirm = None;
            }
        } else if close {
            self.pending_plugin_install_confirm = None;
        }
    }

    fn handle_host_request(&mut self, request: HostRequest, ctx: &egui::Context) {
        match request {
            HostRequest::Command(HostCommand::ReplaceAudio { track, url, own }) => {
                // The engine checks the song is still the playing one.
                let uri = track_uri(&track);
                log::debug!("a plugin gave {uri} a source (own song {own})");
                let carrier = (own && self.local.track.is_none())
                    .then(|| self.cached_item(&uri).cloned())
                    .flatten()
                    .map(|track| Box::new(crate::api::tidal_catalog::local_track(track)));
                self.backend.player(PlayerCommand::ReplaceAudio {
                    uri,
                    url: url.map(|u| SourceUrl(u.0)),
                    own,
                    carrier,
                });
            }
            HostRequest::Command(HostCommand::PreloadNext) => {
                self.backend.player(PlayerCommand::PreloadNext);
            }
            HostRequest::Command(HostCommand::PreloadItem { id, kind }) => {
                let uri = if kind.eq_ignore_ascii_case("video") {
                    format!("tidal:video:{id}")
                } else {
                    track_uri(&id)
                };
                self.backend.player(PlayerCommand::PreloadTrack(uri));
            }
            HostRequest::Command(HostCommand::CloseContextMenu) => {
                egui::Popup::close_all(ctx);
                self.luna_menu = None;
                ctx.request_repaint();
            }
            HostRequest::Command(HostCommand::ToggleNowPlayingFullscreen) => {
                if self.lyrics_fullscreen.is_some() {
                    self.apply_cleared(Action::SetLyricsFullscreen(false), ctx);
                } else {
                    self.now_playing_view = true;
                    self.apply_cleared(Action::SetLyricsFullscreen(true), ctx);
                }
                ctx.request_repaint();
            }
            HostRequest::Command(HostCommand::SetAutoplay(on)) => {
                if self.settings.autoplay != on {
                    self.settings.autoplay = on;
                    self.apply_cleared(Action::SettingsChanged, ctx);
                }
            }
            HostRequest::Command(HostCommand::SetNormalization(on)) => {
                if self.settings.normalisation != on {
                    self.settings.normalisation = on;
                    self.apply_cleared(Action::SettingsChanged, ctx);
                    self.apply_cleared(Action::RestartEngine, ctx);
                }
            }
            HostRequest::Command(HostCommand::SetExplicit(on)) => {
                if self.settings.allow_explicit != on {
                    self.settings.allow_explicit = on;
                    self.apply_cleared(Action::SettingsChanged, ctx);
                }
            }
            HostRequest::Command(HostCommand::SetForceVolume(on)) => {
                if self.luna_sync_cache.force_volume != on {
                    self.luna_sync_cache.force_volume = on;
                    if on {
                        self.apply_cleared(Action::SetVolume(100), ctx);
                    }
                    ctx.request_repaint();
                }
            }
            HostRequest::Command(HostCommand::SetExclusiveMode(on)) => {
                // As the Bit-perfect switch in Settings does: the setting,
                // saved, and the engine started again with it.
                if cfg!(any(windows, target_os = "linux")) && self.settings.bit_perfect != on {
                    self.settings.bit_perfect = on;
                    self.apply_cleared(Action::SettingsChanged, ctx);
                    self.apply_cleared(Action::RestartEngine, ctx);
                }
            }
            HostRequest::Command(command) => {
                if self.window_command(&command, ctx) {
                    return;
                }
                if let HostCommand::RetitleTracks(titles) = command {
                    self.retitle_tracks(titles);
                    ctx.request_repaint();
                    return;
                }
                if let HostCommand::SetNowPlayingView(view) = command {
                    use crate::model::NowPlayingTab as T;
                    let tab = match view.as_deref() {
                        Some("lyrics") => Some(T::Lyrics),
                        Some("credits") => Some(T::Credits),
                        Some("similar") => Some(T::SimilarTracks),
                        _ => None,
                    };
                    self.now_playing_tab = tab;
                    if tab == Some(T::Lyrics) {
                        self.lyrics_following = true;
                    }
                    // The plugin's own dispatch is not told back to it.
                    self.plugins.seen.now_playing_tab = Some(tab);
                    ctx.request_repaint();
                    return;
                }
                if let HostCommand::StoreLyrics { track_id, lyrics } = command {
                    self.plugins.store_lyrics = track_id.and_then(|id| {
                        let l = lyrics.as_ref()?;
                        let text = |k: &str| l.get(k).and_then(Value::as_str).unwrap_or("");
                        let words =
                            crate::lyrics::Lyrics::from_texts(text("subtitles"), text("lyrics"))?;
                        Some((track_uri(&id), Loadable::Loaded(Some(words))))
                    });
                    ctx.request_repaint();
                    return;
                }
                if let HostCommand::ReloadPlaylist { uuid, rows: false } = &command {
                    self.recheck_playlist(uuid);
                    return;
                }
                if let HostCommand::OpenMediaItemMenu { id, x, y } = command {
                    self.open_plugin_media_menu(ctx, &id, x, y);
                    return;
                }
                for action in self.host_command_actions(command) {
                    self.apply_cleared(action, ctx);
                }
            }
            HostRequest::Notify {
                plugin,
                level,
                message,
            } => {
                let text = match plugin {
                    Some(p) if !p.starts_with("@luna/") => format!("{p}: {message}"),
                    _ => message,
                };
                match level {
                    NotifyLevel::Error => self.toast_error(text),
                    NotifyLevel::Info | NotifyLevel::Warn => self.toast(text),
                }
            }
            HostRequest::OpenUrl(url) => {
                if url.starts_with("tidal://")
                    || url.starts_with("https://tidal.com/")
                    || url.starts_with("https://listen.tidal.com/")
                {
                    self.apply_cleared(Action::OpenLink(url), ctx);
                } else if url.starts_with("https://") || url.starts_with("http://") {
                    self.apply_cleared(Action::OpenUrl(url), ctx);
                }
            }
            HostRequest::Clipboard(text) => {
                // Demo builds: `TIDALFAST_DEMO_CLIPBOARD=<file>` keeps an
                // off-screen check's copies (copy-lyrics) out of the
                // computer's clipboard.
                #[cfg(feature = "demo")]
                let text = match std::env::var_os("TIDALFAST_DEMO_CLIPBOARD") {
                    Some(path) => {
                        let _ = std::fs::write(path, &text);
                        None
                    }
                    None => Some(text),
                };
                #[cfg(not(feature = "demo"))]
                let text = Some(text);
                if let Some(text) = text {
                    ctx.copy_text(text);
                }
            }
            HostRequest::PlaylistChanged(id) => self.plugin_changed_playlist(id),
            HostRequest::Lyrics => self.request_lyrics(),
        }
    }

    /// A plugin changed a playlist of the account (playlist-tools removing
    /// duplicates): what the app holds of it is out of date. Several changes
    /// in a row (one request per removed song) are read again once, after a
    /// short quiet ([`App::refresh_plugin_playlists`]).
    pub(super) fn plugin_changed_playlist(&mut self, id: Option<String>) {
        let (stale, at) = self
            .plugin_playlists_stale
            .get_or_insert_with(|| (Vec::new(), Instant::now()));
        if !stale.contains(&id) {
            stale.push(id);
        }
        *at = Instant::now() + PLUGIN_PLAYLIST_QUIET;
    }

    /// Reads again the playlists plugins changed, once they are quiet.
    pub(super) fn refresh_plugin_playlists(&mut self, ctx: &egui::Context) {
        let Some((_, due)) = &self.plugin_playlists_stale else {
            return;
        };
        if Instant::now() < *due {
            ctx.request_repaint_after((*due - Instant::now()).max(Duration::from_millis(50)));
            return;
        }
        let Some((stale, _)) = self.plugin_playlists_stale.take() else {
            return;
        };
        for id in stale.into_iter().flatten() {
            // The user's own edit in flight keeps its page; it reads the
            // answer when it lands.
            if self
                .playlist_pages
                .get(&id)
                .is_some_and(|page| page.pending_writes > 0)
            {
                continue;
            }
            self.playlist_pages.remove(&id);
            if matches!(self.page(), Page::Playlist(current) if *current == id) {
                self.ensure_loaded(Page::Playlist(id));
            }
        }
        self.load_playlists();
    }

    /// Window requests from plugins (`BrowserWindow`, `requestFullscreen`);
    /// `true` when `command` was one.
    fn window_command(&mut self, command: &HostCommand, ctx: &egui::Context) -> bool {
        match command {
            // An off-screen test window never fills a real display: the
            // fullscreen a plugin asks for is emulated in the window as it is.
            HostCommand::SetFullscreen(on) if self.window_held => {
                log::info!(
                    "a plugin asked for fullscreen {on}: emulated, the window keeps its mode"
                );
                crate::ui::plugin_dom::emulate_fullscreen(*on);
                ctx.request_repaint();
            }
            HostCommand::SetMaximized(on) if self.window_held => {
                log::info!("a plugin asked for maximized {on}: the window keeps its mode");
            }
            HostCommand::SetFullscreen(on) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(*on));
            }
            HostCommand::SetMaximized(on) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(*on));
            }
            HostCommand::SetMinSize(limit) => crate::ui::set_plugin_min_size(ctx, *limit),
            HostCommand::Minimize => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            HostCommand::FocusWindow => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            HostCommand::CloseModal => {
                // Close only non-security app modals; never dismiss plugin
                // program/permission/message prompts or destructive confirms.
                if self.plugins.pending_program().is_none()
                    && self.plugins.pending_permission().is_none()
                    && self.plugins.pending_message_box().is_none()
                    && !matches!(
                        self.dialog,
                        Some(
                            Dialog::ConfirmSignOut
                                | Dialog::ConfirmDeletePlaylist { .. }
                                | Dialog::ConfirmClearActivityStats,
                        )
                    )
                {
                    self.apply_cleared(Action::CloseDialog, ctx);
                }
            }
            HostCommand::CloseWindow => self.apply_cleared(Action::CloseWindow, ctx),
            HostCommand::OpenEditor {
                window,
                title,
                language,
                text,
            } => {
                self.plugins.editor = Some(crate::plugins::PluginEditor {
                    window: *window,
                    title: title.clone(),
                    language: language.clone(),
                    text: text.clone(),
                });
                ctx.request_repaint();
            }
            HostCommand::CloseEditor(window) => {
                if self
                    .plugins
                    .editor
                    .as_ref()
                    .is_some_and(|e| e.window == *window)
                {
                    self.plugins.editor = None;
                }
            }
            _ => return false,
        }
        true
    }

    /// A track the app has loaded anywhere: the track cache, else the
    /// album, mix, top-track and playlist pages it holds. Plugins name
    /// tracks by id only (quick-queue's row button), and a queue row made
    /// from the bare id would show no title until it plays.
    /// TIDAL's answer to a search, as its redux action: plugins read
    /// (and may retitle) the songs in it.
    pub(super) fn luna_search_answer(&self, query: &str, results: &SearchResults) {
        let Some(luna) = &self.plugins.luna else {
            return;
        };
        let page =
            |total: u32, items: Vec<Value>| json!({ "items": items, "totalNumberOfItems": total });
        let tracks = results.tracks.as_ref();
        let named = |id: &str, name: &str, key: &str| {
            let numeric = id.parse::<u64>().map_or(json!(id), |n| json!(n));
            json!({ "id": numeric, key: name })
        };
        let mut payload = json!({
            "query": query,
            "tracks": page(
                tracks.map_or(0, |p| p.total),
                tracks.map_or_else(Vec::new, |p| p.items.iter().map(track_json).collect()),
            ),
            "albums": page(
                results.albums.as_ref().map_or(0, |p| p.total),
                results.albums.iter().flat_map(|p| &p.items).map(|a| named(&a.id, &a.name, "title")).collect(),
            ),
            "artists": page(
                results.artists.as_ref().map_or(0, |p| p.total),
                results.artists.iter().flat_map(|p| &p.items).map(|a| named(&a.id, &a.name, "name")).collect(),
            ),
            "playlists": page(
                results.playlists.as_ref().map_or(0, |p| p.total),
                results.playlists.iter().flat_map(|p| &p.items).map(|a| named(&a.id, &a.name, "title")).collect(),
            ),
        });
        if let Some(TopHit::Track(track)) = &results.top_hit {
            payload["topHits"] = json!({ "type": "TRACKS", "value": track_json(track) });
        }
        luna.event(LunaEvent::Action {
            kind: "search/SEARCH_RESULT_SUCCESS".into(),
            payload,
        });
    }

    /// TIDAL's `content/LOAD_PLAYLIST`, which a plugin dispatches after
    /// changing a playlist through TIDAL's API: the header of a playlist
    /// the app holds is read again, and when it changed (another snapshot)
    /// its rows are read again too. A write of the app's own in flight
    /// reads it when it is confirmed.
    fn recheck_playlist(&mut self, uuid: &str) {
        let Some(page) = self.playlist_pages.get(uuid) else {
            return;
        };
        if page.pending_writes > 0 || !self.network_reachable {
            return;
        }
        self.backend.api(ApiRequest::Playlist {
            id: uuid.to_string(),
            generation: page.generation,
        });
    }

    /// A plugin retitled songs in a TIDAL answer: remember the titles the
    /// track rows show. A title equal to the song's own clears it.
    fn retitle_tracks(&mut self, titles: Vec<(String, String)>) {
        /// More than any list on screen; stops a plugin growing the map.
        const MAX_RETITLES: usize = 5000;
        for (id, title) in titles {
            let same = self.known_track(&id).is_some_and(|t| t.name == title);
            if same || title.trim().is_empty() {
                self.plugins.retitles.remove(&id);
            } else if self.plugins.retitles.len() < MAX_RETITLES
                || self.plugins.retitles.contains_key(&id)
            {
                self.plugins.retitles.insert(id, title);
            }
        }
    }

    /// The title a track row shows: the one a plugin gave the song, else
    /// its own.
    pub fn row_title<'a>(&'a self, item: &'a PlayableItem) -> &'a str {
        if self.plugins.retitles.is_empty() {
            return item.name();
        }
        item.id()
            .or_else(|| item.uri().rsplit(':').next())
            .and_then(|id| self.plugins.retitles.get(id))
            .map_or_else(|| item.name(), String::as_str)
    }

    /// `track` as a copy that carries the title a plugin gave it.
    pub fn retitled(&self, track: &Track) -> Track {
        let mut copy = track.clone();
        if !self.plugins.retitles.is_empty()
            && let Some(title) = track
                .id
                .as_deref()
                .or_else(|| track.uri.rsplit(':').next())
                .and_then(|id| self.plugins.retitles.get(id))
        {
            copy.name = title.clone();
        }
        copy
    }

    pub(super) fn known_track(&self, id: &str) -> Option<Track> {
        if let Some(t) = self.track_cache.get(id) {
            return Some(t.clone());
        }
        let is = |t: &&Track| {
            t.id.as_deref() == Some(id) || tidal_id(&t.uri, "track").as_deref() == Some(id)
        };
        let mut lists = self
            .album_pages
            .values()
            .flat_map(|p| p.tracks.items.iter())
            .chain(self.mix_pages.values().flat_map(|p| p.tracks.items.iter()))
            .chain(
                self.artist_top_pages
                    .values()
                    .flat_map(|p| p.tracks.items.iter()),
            )
            .chain(
                self.artist_pages
                    .values()
                    .filter_map(|p| p.top_tracks.get())
                    .flat_map(|tracks| tracks.iter()),
            )
            .chain(
                self.radio_pages
                    .values()
                    .filter_map(|p| p.songs.get())
                    .flat_map(|songs| songs.iter()),
            )
            .chain(self.liked_songs.tidal_tracks())
            .chain(self.search.results.get().into_iter().flat_map(|results| {
                results
                    .tracks
                    .iter()
                    .flat_map(|page| page.items.iter())
                    .chain(results.uploads.iter().flat_map(|page| page.items.iter()))
            }));
        if let Some(t) = lists.find(is) {
            return Some(t.clone());
        }
        self.playlist_pages
            .values()
            .flat_map(|p| p.items.items.iter())
            .filter_map(|it| it.item.as_ref().or(it.track.as_ref()))
            .map(|p| {
                let PlayableItem::Track(t) = p;
                t.as_ref()
            })
            .find(is)
            .cloned()
            .or_else(|| crate::luna::plugin_track(id))
    }

    /// Emits `etag/SET_PLAYLIST_ETAG` and
    /// `content/ADD_MEDIA_ITEMS_TO_PLAYLIST_SUCCESS` / `_FAIL` when a backend
    /// playlist write completes (covering both UI and plugin-originated adds).
    pub(super) fn notify_luna_playlist_items_changed(
        &self,
        playlist_id: &str,
        added_ids: Option<Vec<String>>,
        result: Result<Option<&str>, &str>,
    ) {
        let Some(luna) = self.plugins.luna.as_ref() else {
            return;
        };
        let to_json_ids = |ids: &[String]| -> Vec<Value> {
            ids.iter()
                .map(|id| id.parse::<u64>().map_or_else(|_| json!(id), |n| json!(n)))
                .collect()
        };
        match result {
            Ok(etag) => {
                if let Some(etag) = etag.filter(|s| !s.is_empty()) {
                    luna.event(LunaEvent::Action {
                        kind: "etag/SET_PLAYLIST_ETAG".into(),
                        payload: json!({
                            "playlistUUID": playlist_id,
                            "etag": etag,
                        }),
                    });
                }
                if let Some(ids) = added_ids {
                    luna.event(LunaEvent::Action {
                        kind: "content/ADD_MEDIA_ITEMS_TO_PLAYLIST_SUCCESS".into(),
                        payload: json!({
                            "playlistUUID": playlist_id,
                            "mediaItemIdsToAdd": to_json_ids(&ids),
                            "etag": etag,
                        }),
                    });
                }
            }
            Err(error) => {
                if let Some(ids) = added_ids {
                    luna.event(LunaEvent::Action {
                        kind: "content/ADD_MEDIA_ITEMS_TO_PLAYLIST_FAIL".into(),
                        payload: json!({
                            "playlistUUID": playlist_id,
                            "mediaItemIdsToAdd": to_json_ids(&ids),
                            "error": error,
                        }),
                    });
                }
            }
        }
    }

    fn active_content_fingerprint(&self) -> (u8, u64) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        match self.page() {
            Page::Playlist(id) => {
                if let Some(pl) = self.known_playlist(id) {
                    pl.id.hash(&mut h);
                    pl.name.hash(&mut h);
                    pl.public.hash(&mut h);
                    pl.snapshot_id.hash(&mut h);
                    pl.track_total().hash(&mut h);
                    return (1, h.finish());
                }
            }
            Page::Album(id) => {
                if let Some(alb) = self.album_pages.get(id).and_then(|p| p.album.get()) {
                    alb.id.hash(&mut h);
                    alb.name.hash(&mut h);
                    alb.total_tracks.hash(&mut h);
                    alb.release_date.hash(&mut h);
                    return (2, h.finish());
                }
            }
            Page::Mix(id) => {
                if let Some(mix) = self.mix_pages.get(id).and_then(|p| p.mix.get()) {
                    mix.id.hash(&mut h);
                    mix.name.hash(&mut h);
                    mix.subtitle.hash(&mut h);
                    return (3, h.finish());
                }
            }
            _ => {}
        }
        (0, 0)
    }

    fn playing_playlist_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let Some(uri) = self.playing_context_uri() else {
            return 0;
        };
        let Some(id) = tidal_id_str(&uri, "playlist") else {
            return 0;
        };
        let Some(pl) = self.known_playlist(id) else {
            return 0;
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        pl.id.hash(&mut h);
        pl.name.hash(&mut h);
        pl.public.hash(&mut h);
        pl.snapshot_id.hash(&mut h);
        pl.track_total().hash(&mut h);
        h.finish()
    }

    fn push_content_metadata_events(&mut self, events: &mut Vec<LunaEvent>) {
        let (kind, fp) = self.active_content_fingerprint();
        match (kind, self.page().clone()) {
            (1, Page::Playlist(id))
                if self
                    .luna_sync_cache
                    .active_content_synced
                    .as_ref()
                    .is_none_or(|(k, prev_id, prev_fp)| {
                        *k != 1 || prev_id != &id || *prev_fp != fp
                    }) =>
            {
                if let Some(pl) = self.known_playlist(&id) {
                    push_playlist_metadata_events(pl, events);
                    self.luna_sync_cache.active_content_synced = Some((1, id, fp));
                }
            }
            (2, Page::Album(id))
                if self
                    .luna_sync_cache
                    .active_content_synced
                    .as_ref()
                    .is_none_or(|(k, prev_id, prev_fp)| {
                        *k != 2 || prev_id != &id || *prev_fp != fp
                    }) =>
            {
                if let Some(alb) = self.album_pages.get(&id).and_then(|p| p.album.get()) {
                    let album_id = alb
                        .id
                        .parse::<u64>()
                        .map_or_else(|_| json!(alb.id), |n| json!(n));
                    events.push(LunaEvent::Action {
                        kind: "content/LOAD_ALBUM_SUCCESS".into(),
                        payload: json!({
                            "album": {
                                "id": album_id,
                                "title": alb.name,
                                "numberOfTracks": alb.total_tracks.unwrap_or(0),
                                "releaseDate": alb.release_date,
                                "audioQuality": alb.quality_tags.first(),
                            }
                        }),
                    });
                    self.luna_sync_cache.active_content_synced = Some((2, id, fp));
                }
            }
            (3, Page::Mix(id))
                if self
                    .luna_sync_cache
                    .active_content_synced
                    .as_ref()
                    .is_none_or(|(k, prev_id, prev_fp)| {
                        *k != 3 || prev_id != &id || *prev_fp != fp
                    }) =>
            {
                if let Some(mix) = self.mix_pages.get(&id).and_then(|p| p.mix.get()) {
                    events.push(LunaEvent::Action {
                        kind: "content/LOAD_MIX_SUCCESS".into(),
                        payload: json!({
                            "mix": {
                                "id": mix.id,
                                "title": mix.name,
                                "subTitle": mix.subtitle,
                                "mixType": mix.mix_type,
                            }
                        }),
                    });
                    self.luna_sync_cache.active_content_synced = Some((3, id, fp));
                }
            }
            _ => {}
        }
        if let Some(uri) = self.playing_context_uri()
            && let Some(id) = tidal_id(&uri, "playlist")
        {
            let pl_fp = self.playing_playlist_fingerprint();
            if pl_fp != 0
                && self
                    .luna_sync_cache
                    .playing_playlist_synced
                    .as_ref()
                    .is_none_or(|(prev_id, prev_fp)| prev_id != &id || *prev_fp != pl_fp)
                && let Some(pl) = self.known_playlist(&id)
            {
                push_playlist_metadata_events(pl, events);
                self.luna_sync_cache.playing_playlist_synced = Some((id, pl_fp));
            }
        }
    }

    /// Resolves `id` to `tidal:video:<id>` when known as a video in cache,
    /// library, favorites, or the active queue; otherwise `tidal:track:<id>`.
    fn resolve_media_uri(&self, id: &str) -> String {
        if id.starts_with("tidal:") {
            return id.to_string();
        }
        let is_video = self.track_cache.contains_key(&format!("video:{id}"))
            || self.library.videos.items.iter().any(|v| v.id == id)
            || self
                .saved
                .get(&format!("tidal:video:{id}"))
                .copied()
                .unwrap_or(false)
            || self
                .now_playing()
                .is_some_and(|n| tidal_id_str(&n.uri, "video") == Some(id))
            || self.queue.get().is_some_and(|q| {
                q.queue
                    .iter()
                    .any(|item| tidal_id_str(item.uri(), "video") == Some(id))
            });
        if is_video {
            format!("tidal:video:{id}")
        } else {
            track_uri(id)
        }
    }

    /// The row a plugin's song or video takes (queued, or added to a playlist):
    /// TIDAL's row where the app holds one ([`App::known_track`]), else the
    /// fullest copy it holds ([`App::known_item`]), else its address alone,
    /// which the queue then asks TIDAL to complete.
    fn queue_item(&self, id: &str) -> PlayableItem {
        let uri = self.resolve_media_uri(id);
        let is_video = crate::tidal_engine::video::is_video_uri(&uri);
        let track = if is_video {
            let bare = tidal_id_str(&uri, "video").unwrap_or(id);
            self.track_cache
                .get(&format!("video:{bare}"))
                .cloned()
                .or_else(|| self.known_item(&uri))
                .or_else(|| {
                    self.library
                        .videos
                        .items
                        .iter()
                        .find(|v| v.id == bare)
                        .map(|v| Track {
                            id: Some(v.id.clone()),
                            uri: uri.clone(),
                            name: v.name.clone(),
                            artists: v.artists.clone(),
                            duration_ms: v.duration.saturating_mul(1000),
                            explicit: v.explicit,
                            ..Track::default()
                        })
                })
        } else {
            self.known_track(id).or_else(|| self.known_item(&uri))
        }
        .unwrap_or_else(|| Track {
            id: Some(id.to_string()),
            uri: uri.clone(),
            ..Track::default()
        });
        PlayableItem::Track(track.into())
    }

    /// The actions that carry out a plugin's command.
    fn host_command_actions(&self, command: HostCommand) -> Vec<Action> {
        let playing = self.believed_playing();
        let cur_index = if self.now_playing().is_some()
            || self
                .queue
                .get()
                .and_then(|q| q.currently_playing.as_ref())
                .is_some()
        {
            self.luna_history_len()
        } else {
            0
        };
        let upcoming_base = cur_index + 1;
        let upcoming = |index: usize| -> Option<(usize, String)> {
            let i = index.checked_sub(upcoming_base)?;
            let uri = self.queue.get()?.queue.get(i)?.uri().to_string();
            Some((i, uri))
        };
        match command {
            HostCommand::Play if !playing => vec![Action::TogglePlay],
            HostCommand::Pause | HostCommand::Stop if playing => vec![Action::TogglePlay],
            HostCommand::Play | HostCommand::Pause | HostCommand::Stop => Vec::new(),
            HostCommand::TogglePlayback => vec![Action::TogglePlay],
            HostCommand::ToggleQueue => vec![Action::ToggleQueuePanel],
            HostCommand::Seek(seconds) => vec![Action::Seek((seconds.max(0.0) * 1000.0) as u32)],
            HostCommand::Next => vec![Action::Next],
            HostCommand::Previous => vec![Action::Previous],
            HostCommand::SetVolume(v) => vec![Action::SetVolume(v.clamp(0.0, 100.0).round() as u8)],
            HostCommand::SetMuted(muted) => {
                let silent = self
                    .now_playing()
                    .map_or(self.local.volume == 0, |n| n.volume_percent == 0);
                if muted != silent {
                    vec![Action::ToggleMute]
                } else {
                    Vec::new()
                }
            }
            HostCommand::SetShuffle(on) => vec![Action::SetShuffle(on)],
            HostCommand::SetRepeat(mode) => vec![Action::SetRepeat(app_repeat(mode))],
            HostCommand::MoveTo(index) => {
                if index < cur_index {
                    self.queue_history
                        .iter()
                        .filter(|t| media_id_kind(&t.uri).is_some())
                        .nth(index)
                        .map(|t| Action::PlayHistory(t.uri.clone()))
                        .into_iter()
                        .collect()
                } else {
                    upcoming(index)
                        .map(|(i, uri)| Action::PlayFromRow {
                            context: RowContext::Queue,
                            uri,
                            index: i as u32,
                        })
                        .into_iter()
                        .collect()
                }
            }
            HostCommand::PlayNow(ids) if !ids.is_empty() => vec![Action::PlayUris {
                uris: ids.iter().map(|id| self.resolve_media_uri(id)).collect(),
                index: 0,
            }],
            HostCommand::PlayNow(_) => Vec::new(),
            HostCommand::PlayNowFrom { ids, index } if !ids.is_empty() => {
                vec![Action::PlayUris {
                    uris: ids.iter().map(|id| self.resolve_media_uri(id)).collect(),
                    index: index.min(ids.len() - 1) as u32,
                }]
            }
            HostCommand::PlayNowFrom { .. } => Vec::new(),
            HostCommand::Search(phrase) => vec![Action::Search(phrase)],
            HostCommand::RetitleTracks(_)
            | HostCommand::RegisterPluginTracks(_)
            | HostCommand::StoreLyrics { .. }
            | HostCommand::SetNowPlayingView(_) => Vec::new(),
            // Luna's `Page.open()`: TIDAL's not-found route with the page's
            // name as its search.
            HostCommand::Navigate(path) if path.starts_with("/not-found?") => {
                vec![Action::Open(Page::PluginPage(
                    path["/not-found?".len()..].to_string(),
                ))]
            }
            HostCommand::Navigate(path) => {
                vec![Action::OpenPluginLink(format!("https://tidal.com{path}"))]
            }
            HostCommand::RemoveUid(uid) => {
                let now = self.now_playing();
                self.luna_queue(now.as_ref().map(|n| n.uri.as_str()))
                    .iter()
                    .position(|e| e.uid == uid)
                    .and_then(&upcoming)
                    .map(|row| Action::PluginRemoveFromQueue { rows: vec![row] })
                    .into_iter()
                    .collect()
            }
            HostCommand::SetFullscreen(_)
            | HostCommand::SetExclusiveMode(_)
            | HostCommand::SetMaximized(_)
            | HostCommand::SetMinSize(_)
            | HostCommand::Minimize
            | HostCommand::FocusWindow
            | HostCommand::CloseModal
            | HostCommand::CloseContextMenu
            | HostCommand::ToggleNowPlayingFullscreen
            | HostCommand::SetAutoplay(_)
            | HostCommand::SetNormalization(_)
            | HostCommand::SetExplicit(_)
            | HostCommand::SetForceVolume(_)
            | HostCommand::OpenMediaItemMenu { .. }
            | HostCommand::CloseWindow
            | HostCommand::OpenEditor { .. }
            | HostCommand::CloseEditor(_)
            | HostCommand::ReplaceAudio { .. }
            | HostCommand::PreloadNext
            | HostCommand::PreloadItem { .. } => Vec::new(),
            HostCommand::PlayNext(ids) => vec![Action::InsertInQueue {
                items: ids.iter().map(|id| self.queue_item(id)).collect(),
                position: 0,
            }],
            HostCommand::AddToQueue(ids) => vec![Action::QueueMany {
                songs: ids
                    .iter()
                    .map(|id| {
                        let uri = self.resolve_media_uri(id);
                        let name = if crate::tidal_engine::video::is_video_uri(&uri) {
                            self.library
                                .videos
                                .items
                                .iter()
                                .find(|v| v.id == *id)
                                .map(|v| v.name.clone())
                                .or_else(|| self.known_item(&uri).map(|t| t.name))
                                .unwrap_or_default()
                        } else {
                            self.known_track(id).map(|t| t.name).unwrap_or_default()
                        };
                        (uri, name)
                    })
                    .collect(),
            }],
            HostCommand::AddAt { ids, index } => vec![Action::InsertInQueue {
                items: ids.iter().map(|id| self.queue_item(id)).collect(),
                position: index.saturating_sub(upcoming_base),
            }],
            HostCommand::RemoveAt(index) => upcoming(index)
                .map(|row| Action::PluginRemoveFromQueue { rows: vec![row] })
                .into_iter()
                .collect(),
            HostCommand::MoveTrack { from, to } => {
                match (
                    from.checked_sub(upcoming_base),
                    to.checked_sub(upcoming_base),
                ) {
                    (Some(from), Some(to)) => vec![Action::MoveInQueue { from, to }],
                    _ => Vec::new(),
                }
            }
            HostCommand::ClearQueue => vec![Action::ClearQueue],
            HostCommand::AddFavorites { kind, ids }
            | HostCommand::RemoveFavorites { kind, ids }
                if ids.is_empty() || kind.is_empty() =>
            {
                Vec::new()
            }
            HostCommand::AddFavorites { kind, ids } => vec![Action::SetSavedMany {
                uris: favorite_uris(&kind, &ids),
                saved: true,
            }],
            HostCommand::RemoveFavorites { kind, ids } => vec![Action::SetSavedMany {
                uris: favorite_uris(&kind, &ids),
                saved: false,
            }],
            HostCommand::ReloadFavorites { all } => {
                let mut pages = vec![Page::LikedSongs];
                if all {
                    pages.extend([
                        Page::Albums,
                        Page::Artists,
                        Page::Playlists,
                        Page::Mixes,
                        Page::Videos,
                    ]);
                }
                pages.into_iter().map(Action::Reload).collect()
            }
            HostCommand::ReloadPlaylists => vec![Action::Reload(Page::Playlists)],
            // Only a playlist the app holds; the header alone is read in
            // `recheck_playlist`.
            HostCommand::ReloadPlaylist { uuid, rows } => {
                if rows && self.playlist_pages.contains_key(&uuid) {
                    vec![Action::Reload(Page::Playlist(uuid))]
                } else {
                    Vec::new()
                }
            }
            HostCommand::AddToPlaylist { playlist, ids } => {
                let name = self
                    .known_playlist(&playlist)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                vec![Action::AddToPlaylist {
                    playlist_id: playlist,
                    playlist_name: name,
                    items: ids.iter().map(|id| self.queue_item(id)).collect(),
                }]
            }
            HostCommand::RemoveFromPlaylist {
                playlist,
                indices,
                ids,
            } => {
                if !indices.is_empty() {
                    vec![Action::RemovePlaylistIndices {
                        playlist_id: playlist,
                        indices,
                    }]
                } else if !ids.is_empty() {
                    vec![Action::RemoveFromPlaylist {
                        playlist_id: playlist,
                        uris: ids
                            .iter()
                            .map(|id| self.queue_item(id).uri().to_string())
                            .collect(),
                    }]
                } else {
                    Vec::new()
                }
            }
        }
    }

    /// Opens a floating native track menu triggered by a plugin's
    /// `contextMenu/OPEN_MEDIA_ITEM` dispatch.
    fn open_plugin_media_menu(&mut self, ctx: &egui::Context, id: &str, x: f32, y: f32) {
        let item = self.queue_item(id);
        let pos = if x.is_finite() && y.is_finite() && (x > 0.0 || y > 0.0) {
            egui::pos2(x, y)
        } else {
            ctx.pointer_latest_pos()
                .unwrap_or_else(|| egui::pos2(200.0, 200.0))
        };
        let popup_id = egui::Id::new("luna-plugin-media-menu");
        ctx.data_mut(|d| d.insert_temp(popup_id, Some(PluginMediaMenu { item, pos })));
        egui::Popup::open_id(ctx, popup_id);
        ctx.request_repaint();
    }

    /// Draws any active plugin-triggered native track menu popup.
    fn draw_plugin_media_menu(&mut self, ctx: &egui::Context) {
        let popup_id = egui::Id::new("luna-plugin-media-menu");
        let Some(menu) = ctx
            .data(|d| d.get_temp::<Option<PluginMediaMenu>>(popup_id))
            .flatten()
        else {
            return;
        };
        if !egui::Popup::is_id_open(ctx, popup_id) {
            ctx.data_mut(|d| d.remove_temp::<Option<PluginMediaMenu>>(popup_id));
            return;
        }
        let frame = crate::ui::widgets::menu_frame(&self.palette);
        egui::Popup::new(
            popup_id,
            ctx.clone(),
            egui::PopupAnchor::Position(menu.pos),
            egui::LayerId::background(),
        )
        .frame(frame)
        .show(|ui| {
            crate::ui::menus::item_menu(ui, self, &menu.item, None, None);
        });
        if !egui::Popup::is_id_open(ctx, popup_id) {
            ctx.data_mut(|d| d.remove_temp::<Option<PluginMediaMenu>>(popup_id));
        }
    }
}

#[derive(Clone)]
struct PluginMediaMenu {
    item: PlayableItem,
    pos: egui::Pos2,
}

/// Pushes `content/LOAD_PLAYLIST_SUCCESS` and (when available)
/// `etag/SET_PLAYLIST_ETAG` so plugins reading `content.playlists[uuid]`
/// and playlist ETags see real metadata.
fn push_playlist_metadata_events(pl: &crate::api::models::Playlist, events: &mut Vec<LunaEvent>) {
    let public = pl.public.unwrap_or(false);
    let sharing_level = if public { "PUBLIC" } else { "PRIVATE" };
    let creator_id = pl
        .owner
        .id
        .as_deref()
        .and_then(|s| s.parse::<u64>().ok())
        .map(Value::from)
        .unwrap_or_else(|| json!(pl.owner.id.as_deref().unwrap_or("")));
    events.push(LunaEvent::Action {
        kind: "content/LOAD_PLAYLIST_SUCCESS".into(),
        payload: json!({
            "playlist": {
                "uuid": pl.id,
                "title": pl.name,
                "description": pl.description.as_deref().unwrap_or(""),
                "publicPlaylist": public,
                "sharingLevel": sharing_level,
                "numberOfTracks": pl.track_total(),
                "etag": pl.snapshot_id,
                "creator": {
                    "id": creator_id,
                    "name": pl.owner.display_name.as_deref().unwrap_or(""),
                }
            }
        }),
    });
    if let Some(etag) = pl.snapshot_id.as_deref().filter(|s| !s.is_empty()) {
        events.push(LunaEvent::Action {
            kind: "etag/SET_PLAYLIST_ETAG".into(),
            payload: json!({
                "playlistUUID": pl.id,
                "etag": etag,
            }),
        });
    }
}

/// The route's parameters as TIDAL 2.47.0's router gives them
/// (`router.currentParams`): `/playlist/:playlistId`, `/album/:albumId`,
/// `/album/:albumId/track/:trackId`, `/artist/:artistId/video/:videoId`...
fn route_params(path: &str) -> Value {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let mut params = serde_json::Map::new();
    for pair in parts.windows(2) {
        let name = match pair[0] {
            "album" => "albumId",
            "artist" => "artistId",
            "playlist" => "playlistId",
            "mix" => "mixId",
            "track" => "trackId",
            "video" => "videoId",
            "folder" => "folderId",
            "user" | "profile" => "userId",
            _ => continue,
        };
        params
            .entry(name)
            .or_insert_with(|| Value::String(pair[1].to_string()));
    }
    Value::Object(params)
}

fn favorite_uris(kind: &str, ids: &[String]) -> Vec<String> {
    let kind = match kind.trim_end_matches('s') {
        "album" => "album",
        "artist" => "artist",
        "playlist" => "playlist",
        "video" => "video",
        "mix" => "mix",
        _ => "track",
    };
    ids.iter().map(|id| format!("tidal:{kind}:{id}")).collect()
}

/// Runs `job` on the demo's own writer thread (`demo-dump`), in order, or
/// here when that thread cannot start.
#[cfg(feature = "demo")]
fn demo_off_thread(job: impl FnOnce() + Send + 'static) {
    type Job = Box<dyn FnOnce() + Send>;
    static WRITER: std::sync::OnceLock<Option<std::sync::mpsc::Sender<Job>>> =
        std::sync::OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("demo-dump".into())
            .spawn(move || rx.into_iter().for_each(|job| job()))
            .ok()
            .map(|_| tx)
    });
    let job: Job = Box::new(job);
    match writer {
        Some(tx) => {
            if let Err(std::sync::mpsc::SendError(job)) = tx.send(job) {
                job();
            }
        }
        None => job(),
    }
}

/// Build the missed state events (playback state, active track, current route)
/// to deliver exclusively to a plugin that finished loading mid-session.
fn mid_session_initial_events(
    track_id: Option<&str>,
    state: LunaState,
    route_payload: &Value,
    emitted_track: bool,
    emitted_state: bool,
    emitted_route: bool,
) -> Vec<LunaEvent> {
    let mut out = Vec::new();
    if !emitted_state {
        out.push(LunaEvent::PlaybackState(state));
    }
    if !emitted_track && let Some(id) = track_id {
        out.push(LunaEvent::TrackChanged { id: id.to_string() });
    }
    if !emitted_route {
        out.push(LunaEvent::Action {
            kind: "router/NAVIGATED".into(),
            payload: route_payload.clone(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "demo")]
    #[test]
    fn the_demo_luna_dump_is_made_on_a_thread_of_its_own() {
        let (tx, rx) = std::sync::mpsc::channel();
        for i in 0..3 {
            let tx = tx.clone();
            demo_off_thread(move || {
                let _ = tx.send((i, std::thread::current().name().map(str::to_string)));
            });
        }
        let ran: Vec<_> = (0..3)
            .map(|_| {
                rx.recv_timeout(Duration::from_secs(10))
                    .expect("the job ran")
            })
            .collect();
        assert_eq!(
            ran,
            (0..3)
                .map(|i| (i, Some("demo-dump".to_string())))
                .collect::<Vec<_>>(),
            "each job on the dump thread, in the order given"
        );
    }

    #[test]
    fn favourite_kinds_become_uris() {
        assert_eq!(
            favorite_uris("tracks", &["1".into()]),
            vec!["tidal:track:1".to_string()]
        );
        assert_eq!(
            favorite_uris("ALBUM".to_lowercase().as_str(), &["2".into()]),
            vec!["tidal:album:2".to_string()]
        );
    }

    #[test]
    fn plugin_tracks_carry_tidal_shapes() {
        let track = Track {
            id: Some("5".into()),
            name: "Song".into(),
            uri: "tidal:track:5".into(),
            duration_ms: 61_000,
            ..Track::default()
        };
        let j = track_json(&track);
        assert_eq!(j["id"], 5);
        assert_eq!(j["duration"], 61);
        assert_eq!(j["title"], "Song");
    }

    /// `MediaItem.onPreload` never fired: the engine opens the next song
    /// ahead of the playing one, but plugins were never told. They are,
    /// once for each song it opens, and not while it opens nothing.
    #[test]
    fn plugins_are_told_of_the_song_the_engine_opens_ahead_once() {
        let mut told = None;
        let mut local = LocalState::default();
        assert_eq!(preload_event(&mut told, &local), None);
        let open = |local: &mut LocalState, uri: Option<&str>| {
            local.preloading = uri.map(str::to_string);
            if uri.is_some() {
                local.preload_sequence += 1;
            }
        };
        open(&mut local, Some("tidal:track:42"));
        assert_eq!(
            preload_event(&mut told, &local),
            Some(LunaEvent::Preload { id: "42".into() })
        );
        assert_eq!(preload_event(&mut told, &local), None, "told twice");
        // Another song opened in its place (the queue changed): told again.
        open(&mut local, Some("tidal:track:43"));
        assert_eq!(
            preload_event(&mut told, &local),
            Some(LunaEvent::Preload { id: "43".into() })
        );
        // The next song started: nothing is open ahead, then the one after.
        open(&mut local, None);
        assert_eq!(preload_event(&mut told, &local), None);
        open(&mut local, Some("tidal:track:43"));
        assert_eq!(
            preload_event(&mut told, &local),
            Some(LunaEvent::Preload { id: "43".into() })
        );
    }

    /// The song opened ahead was dropped (the queue changed under it) and
    /// opened again before the app looked: the engine still names the
    /// same song, and plugins were not told of the second opening, where
    /// TIDAL's player sends `player/PRELOAD_ITEM` again for it.
    #[test]
    fn the_same_song_opened_ahead_again_is_told_again() {
        let mut told = None;
        let mut local = LocalState {
            preloading: Some("tidal:track:42".into()),
            preload_sequence: 1,
            ..LocalState::default()
        };
        assert!(preload_event(&mut told, &local).is_some());
        local.preload_sequence = 2;
        assert_eq!(
            preload_event(&mut told, &local),
            Some(LunaEvent::Preload { id: "42".into() })
        );
    }

    /// Luna's `bestQuality` and `qualityTags` read a track's `audioQuality`
    /// and `mediaMetadata.tags`. Tidalfast's tracks for plugins had
    /// neither, so every song was the lowest quality: Tidal Tags drew no
    /// HiRes tag and coloured its columns grey, star-ratings' stars never
    /// turned gold for HiRes.
    #[test]
    fn plugin_tracks_carry_tidals_quality() {
        let track = Track {
            id: Some("5".into()),
            uri: "tidal:track:5".into(),
            audio_quality: Some("LOSSLESS".into()),
            quality_tags: vec!["LOSSLESS".into(), "HIRES_LOSSLESS".into()],
            ..Track::default()
        };
        let j = track_json(&track);
        assert_eq!(j["audioQuality"], "LOSSLESS");
        assert_eq!(
            j["mediaMetadata"]["tags"],
            json!(["LOSSLESS", "HIRES_LOSSLESS"])
        );
    }

    /// The open page's list (`content.trackLists`) is made again when the
    /// page or its length changes, and only then: every pass made each
    /// song's JSON to compare the length, 15 ms of every frame on a
    /// 2,000-song playlist while it scrolled.
    #[test]
    fn the_page_list_is_made_again_only_when_the_page_or_its_length_changes() {
        use crate::luna::LunaHost as _;
        let mut app = app("page-list-changes");
        crate::demo::populate(&mut app);
        app.open(Page::Playlist("pl1".into()));
        let window = WindowState::default();
        let made = || TRACK_JSONS.with(std::cell::Cell::get);
        let listed = |app: &App, name: &str| {
            app.plugins
                .host
                .playback()
                .track_lists
                .get(name)
                .map(|ids| ids.len())
        };
        app.luna_sync(None, window);
        let len = listed(&app, "playlist/pl1").expect("the open playlist's list");
        assert!(len > 5, "{len}");
        let before = made();
        app.luna_sync(None, window);
        app.luna_sync(None, window);
        assert_eq!(made(), before, "passes with nothing changed made song JSON");

        // More rows loaded: the longer list is given at once.
        let row = PlaylistItem {
            item: Some(PlayableItem::Track(
                Track {
                    id: Some("987654".into()),
                    uri: "tidal:track:987654".into(),
                    name: "One more".into(),
                    ..Track::default()
                }
                .into(),
            )),
            ..PlaylistItem::default()
        };
        app.playlist_pages
            .get_mut("pl1")
            .expect("loaded")
            .items
            .items
            .push(row);
        app.luna_sync(None, window);
        assert_eq!(listed(&app, "playlist/pl1"), Some(len + 1));
        assert!(made() > before);

        // Another page with a list: its own, at once.
        app.open(Page::Album("alb0".into()));
        app.luna_sync(None, window);
        assert!(
            listed(&app, "album/alb0").is_some_and(|n| n > 0),
            "the album's list"
        );
        app.backend.shutdown();
    }

    /// What plugins read of the queue and the library is made again only
    /// when it changes, and every change reaches them on the next pass: a
    /// song added, one swapped for another in its place (the queue as long
    /// as before), the next song playing, a pause, and a liked song swapped
    /// for another in one pass (as many favourites as before). Every pass
    /// made each queue row and the favourites again, and copied every queue
    /// song's JSON into the snapshot, compared whole with the last one:
    /// milliseconds of every frame with a long queue.
    #[test]
    fn plugins_read_the_queue_as_it_is_and_it_is_made_only_when_it_changes() {
        use crate::luna::LunaHost as _;
        use std::cell::Cell;
        let mut app = app("plugin-queue-shared");
        let song = |n: usize| {
            PlayableItem::Track(
                Track {
                    id: Some(n.to_string()),
                    name: format!("Song {n}"),
                    uri: format!("tidal:track:{n}"),
                    duration_ms: 100_000 + n as u32,
                    ..Track::default()
                }
                .into(),
            )
        };
        let queue = |playing: usize, next: std::ops::Range<usize>| {
            Loadable::Loaded(crate::api::models::Queue {
                currently_playing: Some(song(playing)),
                queue: next.map(song).collect(),
            })
        };
        let now = |n: usize, playing: bool| NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: format!("tidal:track:{n}"),
            id: Some(n.to_string()),
            title: String::new(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 200_000,
            position_ms: 1_000,
            playing,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            resuming: false,
        };
        let window = WindowState::default();
        let ids = |app: &App| -> Vec<String> {
            let snap = app.plugins.host.playback();
            snap.queue.iter().map(|row| row.id.clone()).collect()
        };
        let has_song =
            |app: &App, id: &str| app.plugins.host.playback().known_items.contains_key(id);
        app.queue = queue(0, 1..500);
        app.luna_sync(Some(&now(0, true)), window);
        assert_eq!(ids(&app).len(), 500);
        assert!(has_song(&app, "499"));
        // Passes with nothing changed make none of it again.
        let made = || {
            (
                QUEUE_ROWS.with(Cell::get),
                TRACK_JSONS.with(Cell::get),
                FAVORITE_LISTS.with(Cell::get),
            )
        };
        let before = made();
        app.luna_sync(Some(&now(0, true)), window);
        app.luna_sync(Some(&now(0, true)), window);
        assert_eq!(made(), before, "(rows, songs, favourites) made again");

        // A song added at the end.
        app.queue = queue(0, 1..501);
        app.luna_sync(Some(&now(0, true)), window);
        assert_eq!(ids(&app).last().map(String::as_str), Some("500"));
        assert!(has_song(&app, "500"));
        // A song swapped for another in its place.
        if let Loadable::Loaded(q) = &mut app.queue {
            q.queue[9] = song(900);
        }
        app.luna_sync(Some(&now(0, true)), window);
        assert_eq!(ids(&app)[10], "900");
        assert_eq!(ids(&app).len(), 501);
        assert!(has_song(&app, "900"));
        // The next song plays, then pauses.
        app.queue = queue(1, 2..501);
        app.luna_sync(Some(&now(1, true)), window);
        let snap = app.plugins.host.playback();
        assert_eq!(snap.queue.first().map(|row| row.id.as_str()), Some("1"));
        assert_eq!((snap.queue.len(), snap.current_index), (500, Some(0)));
        assert_eq!(snap.state, LunaState::Playing);
        app.luna_sync(Some(&now(1, false)), window);
        assert_eq!(app.plugins.host.playback().state, LunaState::Paused);
        // A liked song, then swapped for another in one pass.
        let liked = |app: &App| app.plugins.host.playback().favorite_tracks.to_vec();
        app.saved.insert("tidal:track:7".into(), true);
        app.saved.insert("tidal:track:8".into(), false);
        app.luna_sync(Some(&now(1, false)), window);
        assert_eq!(liked(&app), ["7"]);
        app.saved.insert("tidal:track:7".into(), false);
        app.saved.insert("tidal:track:8".into(), true);
        app.luna_sync(Some(&now(1, false)), window);
        assert_eq!(liked(&app), ["8"]);
        // Nothing plays: no queue.
        app.luna_sync(None, window);
        assert!(ids(&app).is_empty());
        app.backend.shutdown();
    }

    fn app(name: &str) -> App {
        let root = crate::paths::unique_test_dir(&format!("{name}-test"));
        let _ = std::fs::remove_dir_all(&root);
        App::new(
            &crate::backend::Waker::default(),
            crate::app::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            crate::settings::Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        )
    }

    /// A window that keeps its mode (the off-screen test window) never
    /// goes fullscreen or maximized for a plugin: betterFullscreen's button
    /// (`view/REQUEST_FULLSCREEN`) took the off-screen window onto the
    /// owner's display. The fullscreen is emulated instead, so plugins see
    /// the window fullscreen (`.is-fullscreen`) and draw their view in the
    /// window as it is, and leaving it ends the emulation.
    #[test]
    fn a_held_window_emulates_the_fullscreen_a_plugin_asks_for() {
        let mut app = app("held-window");
        app.window_held = true;
        let ctx = egui::Context::default();
        let mut sent = Vec::new();
        for (command, fullscreen) in [
            (HostCommand::SetFullscreen(true), true),
            (HostCommand::SetMaximized(true), true),
            (HostCommand::SetFullscreen(false), false),
        ] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(app.window_command(&command, ui.ctx()));
            });
            output.textures_delta.clear();
            sent.extend(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .iter()
                    .filter(|c| {
                        matches!(
                            c,
                            egui::ViewportCommand::Fullscreen(_)
                                | egui::ViewportCommand::Maximized(_)
                        )
                    })
                    .cloned(),
            );
            assert_eq!(
                crate::ui::plugin_dom::window_fullscreen(&ctx),
                fullscreen,
                "after {command:?}"
            );
        }
        assert!(sent.is_empty(), "the window was asked to change: {sent:?}");
        app.backend.shutdown();
    }

    /// TIDAL's own fullscreen (the now-playing view's full screen button)
    /// is the one plugins see in a real window: in a held test window it
    /// is emulated too, as a plugin's request is, and ends with the view's
    /// fullscreen. Plugins never saw it there (betterFullscreen's player
    /// waits for TIDAL's `.is-fullscreen`).
    #[test]
    fn a_held_window_emulates_the_apps_own_fullscreen_for_plugins() {
        let mut app = app("held-window-lyrics");
        app.window_held = true;
        let ctx = egui::Context::default();
        for (action, fullscreen) in [
            (Action::SetLyricsFullscreen(true), true),
            (Action::SetLyricsFullscreen(false), false),
        ] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.apply(action.clone(), ui.ctx());
            });
            output.textures_delta.clear();
            assert!(
                !output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::Fullscreen(true)),
                "the window was asked to fill the display"
            );
            assert_eq!(
                crate::ui::plugin_dom::window_fullscreen(&ctx),
                fullscreen,
                "after {action:?}"
            );
        }
        app.backend.shutdown();
    }

    /// A song just started is shown at once while the engine still reports
    /// the song before it. The playbackContext plugins read named the new
    /// song with the old one's format (Tidal Tags' pill kept "16-bit
    /// 44.1kHz 569kb/s" on a 24-bit song), and the "LOSSLESS" it fell back
    /// to before the stream said coloured a HiRes song as lossless. Until
    /// the engine plays the song, the context names the tier it is expected
    /// at and no figures; then the stream's own.
    #[test]
    fn the_playing_songs_context_never_carries_the_song_befores_format() {
        use crate::tidal_engine::{LocalTrack, Quality, StreamFormat};
        let mut app = app("plugin-format");
        app.settings.tidal_quality = "HI_RES_LOSSLESS".into();
        app.local.track = Some(LocalTrack {
            uri: "tidal:track:1".into(),
            ..LocalTrack::default()
        });
        app.local.format = Some(StreamFormat {
            codec: "flac".into(),
            sample_rate: 44_100,
            bit_depth: Some(16),
            quality: Some(Quality::Lossless),
            bitrate: Some(569_000),
            ..StreamFormat::default()
        });
        app.track_cache.insert(
            "2".into(),
            Track {
                id: Some("2".into()),
                uri: "tidal:track:2".into(),
                audio_quality: Some("LOSSLESS".into()),
                quality_tags: vec!["LOSSLESS".into(), "HIRES_LOSSLESS".into()],
                ..Track::default()
            },
        );
        let now = NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: "tidal:track:2".into(),
            id: Some("2".into()),
            title: String::new(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 200_000,
            position_ms: 0,
            playing: true,
            loading: true,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            resuming: false,
        };
        let snap = app.luna_playback(Some(&now));
        assert_eq!(snap.audio_quality.as_deref(), Some("HI_RES_LOSSLESS"));
        assert_eq!(
            (snap.sample_rate, snap.bit_depth, snap.bitrate),
            (None, None, None),
            "none of the song before's figures"
        );
        // No higher than the quality asked of TIDAL.
        app.settings.tidal_quality = "LOSSLESS".into();
        let snap = app.luna_playback(Some(&now));
        assert_eq!(snap.audio_quality.as_deref(), Some("LOSSLESS"));
        // The engine plays it: the stream's own figures.
        app.local.track = Some(LocalTrack {
            uri: "tidal:track:2".into(),
            ..LocalTrack::default()
        });
        app.local.format = Some(StreamFormat {
            codec: "flac".into(),
            sample_rate: 96_000,
            bit_depth: Some(24),
            quality: Some(Quality::HiResLossless),
            bitrate: Some(1_960_000),
            ..StreamFormat::default()
        });
        let snap = app.luna_playback(Some(&now));
        assert_eq!(snap.audio_quality.as_deref(), Some("HI_RES_LOSSLESS"));
        assert_eq!(
            (snap.sample_rate, snap.bit_depth, snap.bitrate),
            (Some(96_000), Some(24), Some(1_960_000))
        );
        app.backend.shutdown();
    }

    /// Plugins read where the song is from `playbackControls` and TIDAL's
    /// player signal, which in TIDAL follow what is heard. The engine's
    /// position runs ahead of the speakers by the sound the output has
    /// queued; plugins were given it, so lyric plugins (lyrics-everywhere's
    /// line above the bar) showed each line before it was sung, a line ahead
    /// of the app's own lyrics. They get the heard position, as the app's
    /// lyrics use.
    #[test]
    fn plugins_get_the_position_that_is_heard() {
        let mut app = app("plugin-heard-position");
        app.local.output_delay_ms = 1_800;
        let now = NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: "tidal:track:2".into(),
            id: Some("2".into()),
            title: String::new(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 200_000,
            position_ms: 116_500,
            playing: true,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            resuming: false,
        };
        let snap = app.luna_playback(Some(&now));
        assert!(
            (snap.position - 114.7).abs() < 1e-6,
            "the heard position, not the engine's: {}",
            snap.position
        );
        assert_eq!(
            f64::from(app.lyrics_position_ms(&now)) / 1000.0,
            snap.position,
            "the same position the app's own lyrics follow"
        );
        app.backend.shutdown();
    }

    /// The words plugins get for the playing song are the ones the app
    /// looked up for it. The app keeps a song's words after it ends (it
    /// looks again only for its Lyrics tab or a plugin), and they were
    /// handed on as the next song's.
    #[test]
    fn plugins_get_the_playing_songs_own_words() {
        let mut app = app("plugin-own-words");
        let song = |id: &str| NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: format!("tidal:track:{id}"),
            id: Some(id.into()),
            title: String::new(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 200_000,
            position_ms: 1_000,
            playing: true,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            resuming: false,
        };
        app.lyrics_uri = Some("tidal:track:1".into());
        app.lyrics = Loadable::Loaded(Some(crate::lyrics::Lyrics {
            lines: vec![crate::lyrics::Line {
                at_ms: Some(1_000),
                text: "first song".into(),
            }],
            synced: true,
            instrumental: false,
        }));
        let window = WindowState::default();
        let first = song("1");
        app.luna_sync(Some(&first), window);
        let words = app
            .plugins
            .host
            .app_lyrics("1", std::time::Duration::ZERO)
            .expect("the playing song's words");
        assert_eq!(words["subtitles"], "[00:01.00] first song");
        // The next song: the words held are the song before's.
        let second = song("2");
        app.luna_sync(Some(&second), window);
        assert_eq!(
            app.plugins.host.app_lyrics("2", std::time::Duration::ZERO),
            None,
            "the song before's words are not this song's"
        );
        app.backend.shutdown();
    }

    /// A song TIDAL and the app have no words for, which a plugin gives
    /// words in TIDAL's store: the app shows those words (its Lyrics tab and
    /// views read them), as TIDAL's page does; what plugins are told the app
    /// found stays its own lookup's (TIDAL's lyrics answer stays empty), and
    /// the words go once the plugin gives none.
    #[test]
    fn words_a_plugin_gives_the_store_show_where_the_app_has_none() {
        let mut app = app("plugin-store-lyrics");
        let ctx = egui::Context::default();
        app.lyrics_uri = Some("tidal:track:77".into());
        app.lyrics = Loadable::Loaded(None);
        assert!(matches!(app.shown_lyrics(), Loadable::Loaded(None)));
        app.handle_host_request(
            HostRequest::Command(HostCommand::StoreLyrics {
                track_id: Some("77".into()),
                lyrics: Some(json!({
                    "trackId": "77",
                    "lyrics": "One\nTwo",
                    "subtitles": "[00:01.00] One\n[00:02.00] Two",
                    "isRightToLeft": false,
                })),
            }),
            &ctx,
        );
        match app.shown_lyrics() {
            Loadable::Loaded(Some(l)) => {
                assert!(l.synced);
                assert_eq!(
                    l.lines.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
                    ["One", "Two"]
                );
            }
            other => panic!("{other:?}"),
        }
        // The app's own lookup is unchanged: what plugins are told.
        assert!(matches!(app.lyrics, Loadable::Loaded(None)));
        // Another song's lookup does not show them.
        app.lyrics_uri = Some("tidal:track:78".into());
        assert!(matches!(app.shown_lyrics(), Loadable::Loaded(None)));
        app.lyrics_uri = Some("tidal:track:77".into());
        app.handle_host_request(
            HostRequest::Command(HostCommand::StoreLyrics {
                track_id: None,
                lyrics: None,
            }),
            &ctx,
        );
        assert!(matches!(app.shown_lyrics(), Loadable::Loaded(None)));
        app.backend.shutdown();
    }

    /// Words a plugin gave a song in TIDAL's store go with the runtime when
    /// plugins are switched off (no word that there are none comes from a
    /// runtime that stopped): the app shows its own lookup's at once.
    #[test]
    fn words_a_plugin_gave_the_store_go_when_plugins_stop() {
        let mut app = app("plugin-store-lyrics-stop");
        let ctx = egui::Context::default();
        app.lyrics_uri = Some("tidal:track:77".into());
        app.lyrics = Loadable::Loaded(None);
        app.handle_host_request(
            HostRequest::Command(HostCommand::StoreLyrics {
                track_id: Some("77".into()),
                lyrics: Some(json!({
                    "trackId": "77",
                    "lyrics": "One\nTwo",
                    "subtitles": "",
                    "isRightToLeft": false,
                })),
            }),
            &ctx,
        );
        assert!(matches!(app.shown_lyrics(), Loadable::Loaded(Some(_))));
        app.plugins.stop_luna();
        assert!(matches!(app.shown_lyrics(), Loadable::Loaded(None)));
        app.backend.shutdown();
    }

    /// The now-playing tab is TIDAL's `settings.nowPlayingActiveView`: the
    /// user's switch is told to plugins; a plugin's switch changes the tab
    /// without opening the view, and is not told back to it.
    #[test]
    fn the_now_playing_tab_and_tidals_active_view_follow_each_other() {
        use crate::model::NowPlayingTab;
        let mut app = app("plugin-np-view");
        let ctx = egui::Context::default();
        let views = |app: &mut App| -> Vec<Value> {
            view_event(&mut app.plugins.seen.now_playing_tab, app.now_playing_tab)
                .into_iter()
                .map(|e| match e {
                    LunaEvent::Action { kind, payload } => {
                        assert_eq!(kind, "settings/SET_NOW_PLAYING_ACTIVE_VIEW");
                        payload
                    }
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert!(views(&mut app).is_empty(), "no tab chosen yet");
        app.now_playing_tab = Some(NowPlayingTab::Credits);
        assert_eq!(views(&mut app), [json!("credits")]);
        assert!(views(&mut app).is_empty());
        app.handle_host_request(
            HostRequest::Command(HostCommand::SetNowPlayingView(Some("lyrics".into()))),
            &ctx,
        );
        assert_eq!(app.now_playing_tab, Some(NowPlayingTab::Lyrics));
        assert!(!app.now_playing_view, "the view stays closed");
        assert!(views(&mut app).is_empty(), "not told back");
        app.now_playing_tab = Some(NowPlayingTab::SimilarTracks);
        assert_eq!(views(&mut app), [json!("similar")]);
        app.backend.shutdown();
    }

    /// quick-queue's row button queues a track by id. The queue row shows
    /// the song the album page already has (it showed an empty row with no
    /// title until the song played).
    #[test]
    fn a_plugins_device_mode_switches_the_bit_perfect_setting_and_the_snapshot_follows() {
        let mut app = app("plugin-exclusive");
        let ctx = egui::Context::default();
        assert!(!app.settings.bit_perfect);
        if !cfg!(any(windows, target_os = "linux")) {
            // macOS has no exclusive output: plugins are told so, and the
            // command changes nothing.
            assert_eq!(app.luna_playback(None).exclusive_mode, None);
            app.handle_host_request(
                HostRequest::Command(HostCommand::SetExclusiveMode(true)),
                &ctx,
            );
            assert!(!app.settings.bit_perfect);
            app.backend.shutdown();
            return;
        }
        assert_eq!(app.luna_playback(None).exclusive_mode, Some(false));
        app.handle_host_request(
            HostRequest::Command(HostCommand::SetExclusiveMode(true)),
            &ctx,
        );
        assert!(app.settings.bit_perfect);
        assert_eq!(app.luna_playback(None).exclusive_mode, Some(true));
        app.handle_host_request(
            HostRequest::Command(HostCommand::SetExclusiveMode(false)),
            &ctx,
        );
        assert!(!app.settings.bit_perfect);
        app.backend.shutdown();
    }

    #[test]
    fn tracks_a_plugin_queues_by_id_come_with_what_the_app_knows() {
        let mut app = app("plugin-queue-names");
        app.album_pages.insert(
            "1".into(),
            crate::model::AlbumPage {
                tracks: crate::model::PagedList {
                    items: vec![Track {
                        id: Some("7".into()),
                        name: "Happily Losing My Mind".into(),
                        uri: "tidal:track:7".into(),
                        ..Track::default()
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let actions = app.host_command_actions(HostCommand::PlayNext(vec!["7".into()]));
        let Some(Action::InsertInQueue { items, .. }) = actions.first() else {
            panic!("{actions:?}");
        };
        assert_eq!(items[0].name(), "Happily Losing My Mind");
        let actions = app.host_command_actions(HostCommand::AddToQueue(vec!["7".into()]));
        let Some(Action::QueueMany { songs }) = actions.first() else {
            panic!("{actions:?}");
        };
        assert_eq!(songs[0].1, "Happily Losing My Mind");
        app.backend.shutdown();
    }

    /// TIDAL's router parameters for the app's paths.
    #[test]
    fn routes_name_their_parameters_as_tidals_router() {
        assert_eq!(
            route_params("/playlist/u-1"),
            json!({ "playlistId": "u-1" })
        );
        assert_eq!(
            route_params("/album/5/track/9"),
            json!({ "albumId": "5", "trackId": "9" })
        );
        assert_eq!(
            route_params("/artist/3/top-tracks"),
            json!({ "artistId": "3" })
        );
        assert_eq!(route_params("/my-collection/tracks"), json!({}));
        assert_eq!(route_params("/"), json!({}));
    }

    /// A plugin's favourites reload reads the liked songs again, and with
    /// `LOAD_ALL_FAVORITES` the other favourite lists too.
    #[test]
    fn a_plugins_favourites_reload_reads_the_lists_again() {
        let mut app = app("plugin-favourites-reload");
        let tracks = app.host_command_actions(HostCommand::ReloadFavorites { all: false });
        assert!(
            matches!(tracks.as_slice(), [Action::Reload(Page::LikedSongs)]),
            "{tracks:?}"
        );
        let all = app.host_command_actions(HostCommand::ReloadFavorites { all: true });
        for page in [
            Page::LikedSongs,
            Page::Albums,
            Page::Artists,
            Page::Playlists,
        ] {
            assert!(
                all.iter()
                    .any(|a| matches!(a, Action::Reload(p) if *p == page)),
                "{page:?} in {all:?}"
            );
        }
        app.backend.shutdown();
    }

    /// A plugin that created a playlist through TIDAL's API asks for the
    /// account's playlists and folders: the library's are read again.
    #[test]
    fn a_plugins_playlists_reload_reads_the_library_playlists_again() {
        let mut app = app("plugin-playlists-reload");
        let lists = app.host_command_actions(HostCommand::ReloadPlaylists);
        assert!(
            matches!(lists.as_slice(), [Action::Reload(Page::Playlists)]),
            "{lists:?}"
        );
        app.backend.shutdown();
    }

    /// A plugin that changed a playlist through TIDAL's API asks for it
    /// again: `content/LOAD_PLAYLIST` reads the header of the playlist the
    /// app holds (its rows follow when it changed), a reset
    /// `content/LOAD_LIST_ITEMS_PAGE` its rows from the top. A playlist the
    /// app does not hold is not loaded for it.
    #[test]
    fn a_plugins_playlist_reload_reads_the_held_playlist_again() {
        let mut app = app("plugin-playlist-reload");
        let ctx = egui::Context::default();
        app.network_reachable = true;
        app.playlist_pages.insert(
            "held".into(),
            crate::model::PlaylistPage {
                generation: 7,
                ..Default::default()
            },
        );
        let reload = |uuid: &str, rows| {
            HostRequest::Command(HostCommand::ReloadPlaylist {
                uuid: uuid.into(),
                rows,
            })
        };
        app.handle_host_request(reload("held", false), &ctx);
        assert_eq!(app.backend.take_playlist_requests(), [("held".into(), 7)]);
        assert!(app.backend.take_playlist_item_requests().is_empty());
        app.handle_host_request(reload("held", true), &ctx);
        let generation = app.playlist_pages["held"].generation;
        assert_eq!(
            app.backend.take_playlist_item_requests(),
            [("held".into(), 0, generation)]
        );
        app.handle_host_request(reload("other", false), &ctx);
        app.handle_host_request(reload("other", true), &ctx);
        assert!(
            app.backend
                .take_playlist_requests()
                .iter()
                .all(|(id, _)| id == "held")
        );
        assert!(app.backend.take_playlist_item_requests().is_empty());
        assert!(!app.playlist_pages.contains_key("other"));
        app.backend.shutdown();
    }

    /// A song a plugin queues takes TIDAL's row from the page the app holds
    /// it on, with its explicit mark, album and ISRC, not the player's copy
    /// of it in Next up, which has none of those.
    #[test]
    fn a_song_a_plugin_queues_keeps_tidals_row_over_the_players_copy() {
        let mut app = app("plugin-queue-tidal-row");
        let row = Track {
            id: Some("9".into()),
            name: "Song 9".into(),
            uri: "tidal:track:9".into(),
            explicit: true,
            external_ids: crate::api::models::ExternalIds {
                isrc: Some("USRC10009".into()),
            },
            artists: vec![crate::api::models::ArtistRef {
                name: "Artist".into(),
                ..Default::default()
            }],
            album: Some(crate::api::models::Album {
                id: "A9".into(),
                uri: "tidal:album:A9".into(),
                images: vec![crate::api::models::Image {
                    url: "https://resources.tidal.com/images/9.jpg".into(),
                    width: Some(640),
                    height: Some(640),
                }],
                ..Default::default()
            }),
            ..Track::default()
        };
        app.album_pages.insert(
            "A9".into(),
            crate::model::AlbumPage {
                tracks: crate::model::PagedList {
                    items: vec![row.clone()],
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let players_copy = PlayableItem::Track(
            crate::backend::track_from_local(&crate::api::tidal_catalog::local_track(row.clone()))
                .into(),
        );
        app.queue = crate::model::Loadable::Loaded(crate::api::models::Queue {
            currently_playing: None,
            queue: vec![players_copy],
        });
        let actions = app.host_command_actions(HostCommand::PlayNext(vec!["9".into()]));
        let Some(Action::InsertInQueue { items, .. }) = actions.first() else {
            panic!("{actions:?}");
        };
        assert_eq!(items.as_slice(), [PlayableItem::Track(row.into())]);
        app.backend.shutdown();
    }

    /// A song a plugin queues by its id has the row of wherever the app
    /// holds it (an artist's Popular tracks here, which the plugins' own
    /// lookup used to miss), and one the app holds nothing of is asked of
    /// TIDAL, whose answer completes its row.
    #[test]
    fn a_song_a_plugin_queues_has_its_whole_row() {
        let mut app = app("plugin-queue-rows");
        let song = |id: &str| Track {
            id: Some(id.into()),
            name: format!("Song {id}"),
            uri: format!("tidal:track:{id}"),
            artists: vec![crate::api::models::ArtistRef {
                name: "Artist".into(),
                ..Default::default()
            }],
            album: Some(crate::api::models::Album {
                images: vec![crate::api::models::Image {
                    url: format!("https://resources.tidal.com/images/{id}.jpg"),
                    width: Some(640),
                    height: Some(640),
                }],
                ..Default::default()
            }),
            ..Track::default()
        };
        app.artist_pages.insert(
            "1".into(),
            crate::model::ArtistPage {
                top_tracks: crate::model::Loadable::Loaded(Arc::new(vec![song("7")])),
                ..Default::default()
            },
        );
        app.queue = crate::model::Loadable::Loaded(crate::api::models::Queue::default());
        let actions = app.host_command_actions(HostCommand::PlayNext(vec!["7".into(), "8".into()]));
        let Some(Action::InsertInQueue { items, .. }) = actions.first() else {
            panic!("{actions:?}");
        };
        assert_eq!(items[0], PlayableItem::Track(song("7").into()));
        let ctx = egui::Context::default();
        for action in actions {
            app.apply(action, &ctx);
        }
        assert!(
            app.track_requests.contains("8"),
            "the unknown song is asked for"
        );
        app.handle_api(crate::backend::ApiResponse::Track {
            id: "8".into(),
            result: Ok(song("8")),
        });
        let rows = &app.queue.get().unwrap().queue;
        assert_eq!(
            rows.as_slice(),
            [
                PlayableItem::Track(song("7").into()),
                PlayableItem::Track(song("8").into())
            ]
        );
        app.backend.shutdown();
    }

    /// A plugin moving the page (`router/PUSH`: AltPlay's artist links,
    /// track-radio) opens it like a link but never brings the window
    /// forward, which took focus from whatever the user was doing.
    #[test]
    fn a_plugin_navigating_does_not_raise_the_window() {
        let mut app = app("plugin-navigate");
        let actions = app.host_command_actions(HostCommand::Navigate("/album/5".into()));
        assert!(
            matches!(actions.as_slice(), [Action::OpenPluginLink(a)] if a == "https://tidal.com/album/5"),
            "{actions:?}"
        );
        let ctx = egui::Context::default();
        for action in actions {
            app.apply(action, &ctx);
        }
        assert!(
            !app.actions.iter().any(|a| matches!(a, Action::ShowWindow)),
            "{:?}",
            app.actions
        );
        assert_eq!(app.pending_link.as_deref(), Some("tidal:album:5"));
        app.backend.shutdown();
    }

    /// A title a plugin gave a song in a TIDAL answer is what its row shows;
    /// the song's own title comes back once the plugin hands it back, and
    /// stopping the runtime forgets them.
    #[test]
    fn a_title_a_plugin_gave_a_song_is_what_its_row_shows() {
        let mut app = app("plugin-retitle");
        let track = Track {
            id: Some("7".into()),
            name: "Song".into(),
            uri: "tidal:track:7".into(),
            ..Track::default()
        };
        let song = PlayableItem::Track(track.clone().into());
        assert_eq!(app.row_title(&song), "Song");
        app.retitle_tracks(vec![("7".into(), "노래".into()), ("8".into(), "x".into())]);
        assert_eq!(app.row_title(&song), "노래");
        app.track_cache.insert("7".into(), track);
        app.retitle_tracks(vec![("7".into(), "Song".into())]);
        assert_eq!(app.row_title(&song), "Song");
        app.retitle_tracks(vec![("7".into(), "노래".into())]);
        app.plugins.stop_luna();
        assert_eq!(app.row_title(&song), "Song");
        app.backend.shutdown();
    }

    /// Luna's `Page.open()` pushes TIDAL's not-found route with the page's
    /// name as its search: the app opens that plugin page, tells plugins
    /// the route as TIDAL's router shows it, and does not bring it back after
    /// a restart (the plugin may be gone).
    #[test]
    fn a_plugins_page_opens_as_the_not_found_route_with_its_name() {
        let mut app = app("plugin-page-route");
        let actions = app.host_command_actions(HostCommand::Navigate("/not-found?Mine".into()));
        assert!(
            matches!(actions.as_slice(), [Action::Open(Page::PluginPage(n))] if n == "Mine"),
            "{actions:?}"
        );
        let ctx = egui::Context::default();
        for action in actions {
            app.apply(action, &ctx);
        }
        assert_eq!(app.page(), &Page::PluginPage("Mine".into()));
        assert_eq!(crate::plugins::gate::page_path(app.page()), "/not-found");
        assert_eq!(crate::plugins::gate::page_search(app.page()), "?Mine");
        assert_eq!(crate::plugins::gate::page_search(&Page::Home), "");
        let name = Page::PluginPage("a:b".into());
        assert_eq!(Page::decode(&name.encode()), Some(name));
        app.backend.shutdown();
    }

    /// The remembered song, shown paused after a restart: plugins see the
    /// queue it was saved with after it (Total Play Time counted only the
    /// paused song, as if nothing followed it on a radio or album).
    #[test]
    fn the_remembered_songs_queue_reaches_plugins_before_playback() {
        let mut app = app("plugin-resume-queue");
        app.resume_track = Some("tidal:track:10".into());
        app.resume_queue = vec!["tidal:track:9".into()];
        app.resume_upcoming = vec!["tidal:track:11".into(), "tidal:track:12".into()];
        let ids: Vec<String> = app
            .luna_queue(Some("tidal:track:10"))
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(ids, ["10", "9", "11", "12"]);
        app.backend.shutdown();
    }

    /// Total Play Time sums the length of every queue row each second. The
    /// rows' lengths are in the store at once (from the queue's own rows),
    /// not fetched from TIDAL one song at a time, whose late answers made
    /// the sum jump between the queue as it was and as it is.
    #[test]
    fn the_queues_songs_are_in_the_store_with_their_lengths() {
        let mut app = app("plugin-queue-items");
        let song = |id: &str, ms: u32| {
            PlayableItem::Track(
                Track {
                    id: Some(id.into()),
                    name: format!("Song {id}"),
                    uri: format!("tidal:track:{id}"),
                    duration_ms: ms,
                    ..Track::default()
                }
                .into(),
            )
        };
        app.queue = Loadable::Loaded(crate::api::models::Queue {
            currently_playing: Some(song("1", 100_000)),
            queue: vec![song("2", 200_000), song("3", 300_000)],
        });
        let queue = app.luna_queue(Some("tidal:track:1"));
        let items = app.luna_queue_items(&queue);
        let seconds: Vec<_> = ["2", "3"]
            .iter()
            .map(|id| items.get(*id).map(|item| item["duration"].clone()))
            .collect();
        assert_eq!(seconds, [Some(json!(200)), Some(json!(300))], "{items:?}");
        app.backend.shutdown();
    }

    /// With plugins on, the queue plugins read follows each new song as the
    /// open panel's does: after a new context or autoplay they saw the
    /// previous rows (or none) for up to a minute.
    #[test]
    fn the_queue_plugins_read_is_asked_again_when_a_song_starts() {
        let mut app = app("plugin-queue-refresh");
        app.auth = crate::backend::AuthStatus::Connected {
            username: "alice".into(),
        };
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:5".into(),
            ..Default::default()
        });
        app.local.playback = crate::player::Playback::Playing;
        let before = app.queue_seq;
        app.on_now_playing_changed();
        assert_eq!(app.queue_seq, before, "Luna off: nothing is asked");
        app.plugins
            .start_luna(crate::paths::unique_test_dir("plugin-queue-refresh-luna"));
        assert!(app.plugins.luna.is_some());
        app.last_now_playing_uri = None;
        app.on_now_playing_changed();
        assert!(app.queue_seq > before, "Luna on: the queue is asked for");
        app.plugins.stop_luna();
        app.backend.shutdown();
    }

    /// What a plugin hears while a song plays, as TIDAL's player sends it:
    /// each change is one action, at the pass the app sees it, with TIDAL's
    /// payload, and a pass with nothing new says nothing (a real Luna runtime
    /// with a recording plugin on the app's own host).
    #[test]
    fn plugins_hear_each_playback_change_once_with_tidals_payload() {
        use std::io::{Read, Write};
        let files: HashMap<String, Vec<u8>> = [
            (
                "/Recorder.json".to_string(),
                json!({ "name": "Recorder", "version": "1.0.0", "hash": "r1" })
                    .to_string()
                    .into_bytes(),
            ),
            (
                "/Recorder.mjs".to_string(),
                br#"export const unloads = new Set();
var lib = luna?.core?.modules?.["@luna/lib"];
for (const t of ["playbackControls/SET_PLAYBACK_STATE", "playbackControls/SEEK", "playbackControls/MEDIA_PRODUCT_TRANSITION", "playbackControls/TIME_UPDATE", "playbackControls/SET_VOLUME", "playQueue/SET_REPEAT_MODE", "playQueue/ENABLE_SHUFFLE_MODE", "playQueue/DISABLE_SHUFFLE_MODE", "playQueue/RESET", "player/PRELOAD_ITEM", "playQueue/ADD_LAST", "playQueue/ADD_NEXT", "playQueue/ADD_AT_INDEX", "playQueue/ADD_STREAMABLE_ITEMS_TO_QUEUE_SUCCESS", "playQueue/REMOVE_ELEMENT", "playQueue/MOVE_TRACK", "playQueue/CLEAR_QUEUE_REQUESTED", "playQueue/CLEAR_UPCOMING", "playQueue/CLEAR_QUEUE"])
	lib.redux.intercept(t, unloads, (p) => console.log("EV " + t + " " + JSON.stringify(t.endsWith("TRANSITION") ? p.mediaProduct.productId : t.endsWith("RESET") ? p.elements.length : (p ?? null))));
"#
                .to_vec(),
            ),
        ]
        .into();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let reply = match files.get(&path) {
                    Some(body) => [
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .into_bytes(),
                        body.clone(),
                    ]
                    .concat(),
                    None => {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    }
                };
                let _ = stream.write_all(&reply);
            }
        });

        let mut app = app("plugin-playback-events");
        let data = crate::paths::unique_test_dir("plugin-playback-events-luna");
        let mut config = crate::luna::LunaConfig::new(data.clone());
        config.auto_update = false;
        config.default_stores = false;
        let host: Arc<dyn crate::luna::LunaHost> = app.plugins.host.clone();
        let luna = crate::luna::Luna::start(config, host).unwrap();
        luna.install(&format!("{base}/Recorder"));
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !luna
            .snapshot()
            .plugins
            .iter()
            .any(|p| p.name == "Recorder" && p.status == crate::luna::PluginStatus::Running)
        {
            luna.sync(Duration::from_secs(5));
            assert!(std::time::Instant::now() < end, "the plugin never ran");
            std::thread::sleep(Duration::from_millis(20));
        }
        app.plugins.luna = Some(luna);

        let song = |n: usize| {
            PlayableItem::Track(
                Track {
                    id: Some(n.to_string()),
                    name: format!("Song {n}"),
                    uri: format!("tidal:track:{n}"),
                    duration_ms: 200_000,
                    ..Track::default()
                }
                .into(),
            )
        };
        let queue = |playing: usize, next: std::ops::Range<usize>| {
            Loadable::Loaded(crate::api::models::Queue {
                currently_playing: Some(song(playing)),
                queue: next.map(song).collect(),
            })
        };
        let mut now = NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: "tidal:track:1".into(),
            id: Some("1".into()),
            title: String::new(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 200_000,
            position_ms: 10_000,
            playing: true,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            resuming: false,
        };
        let window = WindowState::default();
        let told = std::cell::Cell::new(0usize);
        let step = |app: &mut App, now: &NowPlaying| -> Vec<String> {
            app.luna_sync(Some(now), window);
            let luna = app.plugins.luna.as_ref().unwrap();
            let mut last = (usize::MAX, 0);
            let end = std::time::Instant::now() + Duration::from_secs(10);
            // Settled: the plugin's log stopped growing.
            let lines = loop {
                luna.sync(Duration::from_secs(5));
                let lines: Vec<String> = luna
                    .snapshot()
                    .plugins
                    .iter()
                    .find(|p| p.name == "Recorder")
                    .map(|p| {
                        p.logs
                            .iter()
                            .filter_map(|l| l.message.strip_prefix("EV ").map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if lines.len() == last.0 {
                    last.1 += 1;
                } else {
                    last = (lines.len(), 0);
                }
                if last.1 >= 3 || std::time::Instant::now() > end {
                    break lines;
                }
                std::thread::sleep(Duration::from_millis(30));
            };
            let new = lines[told.get().min(lines.len())..].to_vec();
            told.set(lines.len());
            new
        };
        let said = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        app.queue = queue(1, 2..6);
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:1".into(),
            ..Default::default()
        });
        assert_eq!(
            step(&mut app, &now),
            said(&[
                "playbackControls/MEDIA_PRODUCT_TRANSITION \"1\"",
                "playbackControls/TIME_UPDATE 10",
                "playbackControls/SET_PLAYBACK_STATE \"PLAYING\"",
            ])
        );
        assert!(step(&mut app, &now).is_empty(), "a pass with nothing new");
        now.playing = false;
        assert_eq!(
            step(&mut app, &now),
            said(&["playbackControls/SET_PLAYBACK_STATE \"NOT_PLAYING\""])
        );
        now.playing = true;
        assert_eq!(
            step(&mut app, &now),
            said(&["playbackControls/SET_PLAYBACK_STATE \"PLAYING\""])
        );
        // SEEK carries where the user seeked to, as TIDAL sends it; the
        // time updates are what is heard, the output's delay behind it.
        now.position_ms = 30_007;
        app.local.position_ms = 30_000;
        app.local.seek_sequence += 1;
        app.local.output_delay_ms = 250;
        assert_eq!(
            step(&mut app, &now),
            said(&[
                "playbackControls/SEEK 30",
                "playbackControls/TIME_UPDATE 29.757"
            ])
        );
        app.local.output_delay_ms = 0;
        now.position_ms = 30_000;
        assert!(
            step(&mut app, &now)
                .iter()
                .all(|l| l.starts_with("playbackControls/TIME_UPDATE")),
            "the delay going away is a time update, not a seek"
        );
        now.shuffle = true;
        assert_eq!(
            step(&mut app, &now),
            said(&["playQueue/ENABLE_SHUFFLE_MODE null"])
        );
        now.shuffle = false;
        assert_eq!(
            step(&mut app, &now),
            said(&["playQueue/DISABLE_SHUFFLE_MODE null"])
        );
        now.repeat = RepeatMode::Track;
        assert_eq!(step(&mut app, &now), said(&["playQueue/SET_REPEAT_MODE 2"]));
        now.repeat = RepeatMode::Context;
        assert_eq!(step(&mut app, &now), said(&["playQueue/SET_REPEAT_MODE 1"]));
        now.volume_percent = 20;
        assert_eq!(
            step(&mut app, &now),
            said(&["playbackControls/SET_VOLUME {\"volume\":20}"])
        );
        app.queue = queue(1, 2..8);
        assert_eq!(step(&mut app, &now), said(&["playQueue/RESET 7"]));
        // The next song: one transition and its time from the start. TIDAL
        // moves its queue's index and says nothing of the queue; here the
        // rows are made again without the song that began, and plugins are
        // not told of a queue change that is the song advancing.
        now.uri = "tidal:track:2".into();
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:2".into(),
            ..Default::default()
        });
        now.id = Some("2".into());
        now.position_ms = 0;
        app.queue = queue(2, 3..8);
        app.local.track_sequence += 1;
        assert_eq!(
            step(&mut app, &now),
            said(&[
                "playbackControls/MEDIA_PRODUCT_TRANSITION \"2\"",
                "playbackControls/TIME_UPDATE 0",
            ])
        );
        // The queue gets its length back with a song at its end, a pass
        // later: not a queue change either. One added by the user is.
        app.queue = queue(2, 3..9);
        assert!(step(&mut app, &now).is_empty(), "the queue's top-up");
        app.queue = queue(2, 3..10);
        assert_eq!(step(&mut app, &now), said(&["playQueue/RESET 8"]));
        // The user's own edits are TIDAL's own actions and no RESET: TIDAL
        // sends one only for a queue it loads (the cloud's, the saved one, a
        // remote play), not after an add, a remove, a move or a clear.
        let ctx = egui::Context::default();
        app.apply(
            Action::AddToQueue {
                uri: "tidal:track:40".into(),
                label: "Song 40".into(),
            },
            &ctx,
        );
        assert_eq!(
            step(&mut app, &now),
            said(&[
                "playQueue/ADD_LAST {\"context\":{\"type\":\"UNKNOWN\"},\"mediaItemIds\":[40]}",
                "playQueue/ADD_STREAMABLE_ITEMS_TO_QUEUE_SUCCESS {\"offsetNumberOfItems\":1}",
            ])
        );
        app.apply(
            Action::InsertInQueue {
                items: vec![song(41)],
                position: 0,
            },
            &ctx,
        );
        let said_next = step(&mut app, &now);
        assert_eq!(
            said_next,
            said(&[
                "playQueue/ADD_NEXT {\"context\":{\"type\":\"UNKNOWN\"},\"mediaItemIds\":[41]}",
                "playQueue/ADD_STREAMABLE_ITEMS_TO_QUEUE_SUCCESS {\"offsetNumberOfItems\":1}",
            ])
        );
        let (_, rows) = {
            let q = app.luna_queue(Some("tidal:track:2"));
            (0, q.iter().map(|r| r.id.clone()).collect::<Vec<_>>())
        };
        assert_eq!(&rows[..3], ["2", "40", "41"], "rows: {rows:?}");
        app.apply(
            Action::RemoveFromQueue {
                rows: vec![(0, "tidal:track:40".into())],
            },
            &ctx,
        );
        let removed = step(&mut app, &now);
        assert!(
            removed.len() == 1 && removed[0].starts_with("playQueue/REMOVE_ELEMENT {\"uid\":"),
            "a removed row: TIDAL's action, no RESET: {removed:?}"
        );
        app.apply(
            Action::AddToQueue {
                uri: "tidal:track:42".into(),
                label: "Song 42".into(),
            },
            &ctx,
        );
        assert_eq!(step(&mut app, &now).len(), 2);
        app.apply(Action::MoveInQueue { from: 0, to: 2 }, &ctx);
        assert_eq!(
            step(&mut app, &now),
            said(&["playQueue/MOVE_TRACK {\"fromIndex\":1,\"toIndex\":3}"])
        );
        app.optimistic_playing = Some((true, std::time::Instant::now()));
        app.apply(Action::ClearQueue, &ctx);
        assert_eq!(
            step(&mut app, &now),
            said(&[
                "playQueue/CLEAR_QUEUE_REQUESTED null",
                "playQueue/CLEAR_UPCOMING null",
            ])
        );
        // A queue that changes any other way is still a RESET (the edit's
        // mark is spent or five seconds old by then; the clear's rows came
        // with the engine's answer, which this test does not run).
        app.plugins.seen.queue_edit = None;
        app.queue = queue(2, 3..10);
        assert_eq!(step(&mut app, &now), said(&["playQueue/RESET 8"]));
        // Repeat one: the same song again is a transition again, as TIDAL
        // sends one (TidaLuna's scrobbler counts on it).
        app.local.track_sequence += 1;
        assert_eq!(
            step(&mut app, &now),
            said(&[
                "playbackControls/MEDIA_PRODUCT_TRANSITION \"2\"",
                "playbackControls/TIME_UPDATE 0",
            ])
        );
        // The song remembered from the last run: shown paused before
        // anything plays, then opened by the engine when the user starts
        // it. TIDAL's player announces its song once (it restores its queue
        // once), not once for what is shown and again as the engine opens
        // it, and the queue's change is the loaded queue replacing the
        // remembered one, once.
        app.luna_sync(None, window);
        app.queue = Loadable::NotLoaded;
        app.resume_track = Some("tidal:track:7".into());
        app.resume_upcoming = vec!["tidal:track:8".into(), "tidal:track:9".into()];
        now.uri = "tidal:track:7".into();
        now.id = Some("7".into());
        now.position_ms = 5_000;
        now.playing = false;
        now.resuming = true;
        app.local.track = None;
        let shown = step(&mut app, &now);
        now.resuming = false;
        now.playing = true;
        app.local.track_sequence += 1;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:7".into(),
            ..Default::default()
        });
        app.local.playback = crate::player::Playback::Playing;
        let loading = step(&mut app, &now);
        app.queue = queue(7, 8..14);
        let opened = step(&mut app, &now);
        let transitions: Vec<&String> = shown
            .iter()
            .chain(&loading)
            .chain(&opened)
            .filter(|l| l.starts_with("playbackControls/MEDIA_PRODUCT_TRANSITION"))
            .collect();
        assert_eq!(
            transitions,
            vec!["playbackControls/MEDIA_PRODUCT_TRANSITION \"7\""],
            "one transition for the remembered song, shown and then opened"
        );
        // The first is the pass with no song (the queue of the song before
        // gone); the rows made of the remembered song's saved queue are not
        // announced, and the loaded queue is, once.
        let resets: Vec<&String> = shown
            .iter()
            .chain(&loading)
            .chain(&opened)
            .filter(|l| l.starts_with("playQueue/RESET"))
            .collect();
        assert_eq!(resets, vec!["playQueue/RESET 3", "playQueue/RESET 7"]);
        assert!(
            loading
                .iter()
                .chain(&opened)
                .all(|l| !l.starts_with("playbackControls/TIME_UPDATE")),
            "the position is not told again as the engine opens the song: {loading:?} {opened:?}"
        );
        // A song asked for while another plays is shown at once and then
        // opened by the engine: one transition, at the pass it is shown.
        now.uri = "tidal:track:11".into();
        now.id = Some("11".into());
        now.position_ms = 0;
        now.loading = true;
        let asked = step(&mut app, &now);
        now.loading = false;
        app.local.track_sequence += 1;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:11".into(),
            ..Default::default()
        });
        let started = step(&mut app, &now);
        let transitions: Vec<&String> = asked
            .iter()
            .chain(&started)
            .filter(|l| l.starts_with("playbackControls/MEDIA_PRODUCT_TRANSITION"))
            .collect();
        assert_eq!(
            transitions,
            vec!["playbackControls/MEDIA_PRODUCT_TRANSITION \"11\""],
            "one transition for the song asked for, shown and then opened"
        );
        // A plugin reloaded while the song plays (a store update) hears the
        // next change once, not twice, and nothing it heard before again.
        app.plugins.luna.as_ref().unwrap().reload("Recorder");
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while app.plugins.luna.as_ref().is_some_and(|l| {
            l.sync(Duration::from_secs(5));
            !l.snapshot()
                .plugins
                .iter()
                .any(|p| p.name == "Recorder" && p.status == crate::luna::PluginStatus::Running)
        }) {
            assert!(
                std::time::Instant::now() < end,
                "the plugin did not come back"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let quiet = step(&mut app, &now);
        assert!(quiet.is_empty(), "heard again after the reload: {quiet:?}");
        now.playing = false;
        assert_eq!(
            step(&mut app, &now),
            said(&["playbackControls/SET_PLAYBACK_STATE \"NOT_PLAYING\""])
        );
        app.backend.shutdown();
        let _ = app.plugins.luna.take().map(|l| l.shutdown());
    }

    #[test]
    fn close_modal_closes_regular_dialog_but_protects_confirm_dialogs() {
        let mut app = app("close-modal-guard");
        let ctx = egui::Context::default();

        // A normal non-security dialog is closed by HostCommand::CloseModal.
        app.dialog = Some(Dialog::Shortcuts);
        assert!(app.window_command(&HostCommand::CloseModal, &ctx));
        assert!(app.dialog.is_none(), "regular modal should close");

        // Destructive confirm dialogs are never closed by a plugin modal/CLOSE.
        app.dialog = Some(Dialog::ConfirmSignOut);
        assert!(app.window_command(&HostCommand::CloseModal, &ctx));
        assert!(
            matches!(app.dialog, Some(Dialog::ConfirmSignOut)),
            "ConfirmSignOut must not be closed by plugins"
        );

        app.dialog = Some(Dialog::ConfirmDeletePlaylist {
            id: "pl-1".into(),
            name: "Favorites".into(),
            owned: true,
        });
        assert!(app.window_command(&HostCommand::CloseModal, &ctx));
        assert!(
            matches!(app.dialog, Some(Dialog::ConfirmDeletePlaylist { .. })),
            "ConfirmDeletePlaylist must not be closed by plugins"
        );

        app.backend.shutdown();
    }

    #[test]
    fn luna_queue_and_favorites_expose_video_kind_and_favorite_videos() {
        let mut app = app("video-parity");
        app.saved.insert("tidal:video:888".into(), true);
        let q = app.luna_queue(Some("tidal:video:888"));
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].id, "888");
        assert_eq!(q[0].kind, "video");
        let snap = app.luna_playback(None);
        let state = crate::luna::redux::redux_state(&snap);
        assert_eq!(state["favorites"]["videos"], json!([888]));
        app.backend.shutdown();
    }

    #[test]
    fn mid_session_initial_events_only_includes_events_not_already_broadcast() {
        let route = json!({
            "pathname": "/home",
            "path": "/home",
            "params": {},
            "search": "",
            "hash": ""
        });
        let all = mid_session_initial_events(
            Some("12345"),
            LunaState::Playing,
            &route,
            false,
            false,
            false,
        );
        assert_eq!(all.len(), 3);
        assert!(matches!(
            all[0],
            LunaEvent::PlaybackState(LunaState::Playing)
        ));
        assert!(matches!(&all[1], LunaEvent::TrackChanged { id } if id == "12345"));
        assert!(matches!(
            &all[2],
            LunaEvent::Action { kind, payload } if kind == "router/NAVIGATED" && payload["pathname"] == "/home"
        ));

        let none_when_already_sent =
            mid_session_initial_events(Some("12345"), LunaState::Playing, &route, true, true, true);
        assert!(none_when_already_sent.is_empty());

        let without_track =
            mid_session_initial_events(None, LunaState::Idle, &route, false, false, false);
        assert_eq!(without_track.len(), 2);
        assert!(matches!(
            without_track[0],
            LunaEvent::PlaybackState(LunaState::Idle)
        ));
        assert!(matches!(
            &without_track[1],
            LunaEvent::Action { kind, .. } if kind == "router/NAVIGATED"
        ));
    }

    #[test]
    fn luna_sync_skips_snapshot_replace_when_inputs_are_unchanged() {
        let mut app = app("luna-sync-dirty-check");
        let window = WindowState::default();
        let now = NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: "tidal:track:42".into(),
            id: Some("42".into()),
            title: "Track".into(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 180_000,
            position_ms: 5_000,
            playing: false,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            resuming: false,
        };
        app.luna_sync(Some(&now), window);
        let before = SNAPSHOT_REPLACES.with(std::cell::Cell::get);
        app.luna_sync(Some(&now), window);
        app.luna_sync(Some(&now), window);
        assert_eq!(
            SNAPSHOT_REPLACES.with(std::cell::Cell::get),
            before,
            "steady frames must skip rebuilding and replacing the host snapshot"
        );

        let mut moved = now.clone();
        moved.position_ms = 6_000;
        app.luna_sync(Some(&moved), window);
        assert_eq!(
            SNAPSHOT_REPLACES.with(std::cell::Cell::get),
            before + 1,
            "a playback position change must update the snapshot"
        );
        app.backend.shutdown();
    }

    #[test]
    fn play_context_prefill_resolves_first_loaded_track_via_gate_env() {
        let mut app = app("play-context-prefill");
        let mut page = AlbumPage::default();
        page.tracks.items.push(Track {
            id: Some("999".into()),
            uri: "tidal:track:999".into(),
            name: "First".into(),
            ..Default::default()
        });
        app.album_pages.insert("alb1".into(), page);
        let action = Action::PlayContext {
            uri: "tidal:album:alb1".into(),
            offset_uri: None,
            offset_index: None,
        };
        let (ids, _) = app
            .context_list("tidal:album:alb1")
            .expect("album context list loaded");
        let mut env = GateEnv::default();
        env.lists.insert("tidal:album:alb1".into(), ids);
        assert_eq!(gate::starts_track(&action, &env).as_deref(), Some("999"));
        assert_eq!(
            gate::starts_track(&action, &GateEnv::default()),
            None,
            "empty GateEnv would miss PlayContext prefill"
        );
        app.backend.shutdown();
    }

    #[test]
    fn luna_sync_hydration_builds_non_null_route_payload_on_lazy_version_bump() {
        let mut cache: Option<(String, Value)> = None;
        let mut route_payload: Option<Value> = None;
        let resolved = route_payload
            .get_or_insert_with(|| cached_route_payload(&mut cache, "/album/42", "/album/42", ""));
        assert_eq!(resolved["pathname"], json!("/album/42"));
        assert_eq!(resolved["params"]["albumId"], json!("42"));
        assert!(!resolved.is_null());

        let events = mid_session_initial_events(
            Some("9"),
            LunaState::Playing,
            resolved,
            false,
            false,
            false,
        );
        assert!(events.iter().any(|ev| matches!(
            ev,
            LunaEvent::Action { kind, payload }
                if kind == "router/NAVIGATED" && payload["pathname"] == json!("/album/42")
        )));
    }

    #[test]
    fn luna_sync_fingerprint_detects_station_name_and_track_metadata_changes() {
        let mut app = app("luna-sync-fp-coverage");
        let window = WindowState::default();
        app.local_ready = true;
        app.frame_context = Some(Some("tidal:station:playlist:pl-fp".into()));
        let now = NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: "tidal:track:42".into(),
            id: Some("42".into()),
            title: "Track".into(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 180_000,
            position_ms: 5_000,
            playing: false,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            resuming: false,
        };
        app.track_cache.insert(
            "42".into(),
            Track {
                id: Some("42".into()),
                uri: "tidal:track:42".into(),
                name: "Track".into(),
                duration_ms: 180_000,
                quality_tags: vec!["LOSSLESS".into()],
                artists: vec![ArtistRef {
                    id: Some("1".into()),
                    name: "Alpha".into(),
                    ..Default::default()
                }],
                album: Some(Album {
                    id: "alb-1".into(),
                    name: "Old Album".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let base = app.luna_sync_fingerprint(Some(&now), window);

        // Resolving playlist metadata changes station_name(&uri) without changing URI.
        let pl = PlaylistPage {
            playlist: Loadable::Loaded(Playlist {
                id: "pl-fp".into(),
                name: "Late Night Mix".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        app.playlist_pages.insert("pl-fp".into(), pl);
        let with_station = app.luna_sync_fingerprint(Some(&now), window);
        assert_ne!(
            base, with_station,
            "station_name resolution must invalidate luna_sync_fingerprint"
        );

        // Enriching track_cache fields without changing Vec lengths must also invalidate.
        app.track_cache.get_mut("42").unwrap().external_ids.isrc = Some("USRC17607839".into());
        let with_isrc = app.luna_sync_fingerprint(Some(&now), window);
        assert_ne!(with_station, with_isrc);

        app.track_cache
            .get_mut("42")
            .unwrap()
            .album
            .as_mut()
            .unwrap()
            .name = "New Album".into();
        let with_album_name = app.luna_sync_fingerprint(Some(&now), window);
        assert_ne!(with_isrc, with_album_name);

        app.track_cache.get_mut("42").unwrap().quality_tags = vec!["HIRES_LOSSLESS".into()];
        let with_quality_tag = app.luna_sync_fingerprint(Some(&now), window);
        assert_ne!(with_album_name, with_quality_tag);

        app.track_cache.get_mut("42").unwrap().artists[0].name = "Beta".into();
        let with_artist_name = app.luna_sync_fingerprint(Some(&now), window);
        assert_ne!(with_quality_tag, with_artist_name);
        app.backend.shutdown();
    }

    #[test]
    fn wave5d_ctrl_shift_t_consumes_synthetic_shortcut_and_clears_native_theme() {
        let _guard = crate::luna::themes::test_cache_lock();
        crate::native_theme::clear();
        let mut app = app("w5d-ctrl-shift-t");
        app.settings.plugins.luna_enabled = false;
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        ctx.set_theme(egui::ThemePreference::Dark);
        app.reveal_theme_changes = false;
        ctx.run_ui(
            egui::RawInput {
                time: Some(0.0),
                ..Default::default()
            },
            |ui| {
                app.apply(
                    Action::SetNativeTheme(Some("builtin:amoled-midnight".into())),
                    ui.ctx(),
                );
            },
        )
        .textures_delta
        .clear();
        assert_eq!(
            app.settings.native_theme.as_deref(),
            Some("builtin:amoled-midnight")
        );
        assert!(crate::native_theme::is_active());

        // Normal UI reset (`SetNativeTheme(None)`) with `reveal_theme_changes = true`
        // must keep `native_theme::ACTIVE` alive during the transition screenshot hold
        // frame (zero 1-frame un-themed flash), and clear once the hold completes.
        app.reveal_theme_changes = true;
        ctx.run_ui(
            egui::RawInput {
                time: Some(0.1),
                ..Default::default()
            },
            |ui| {
                app.apply(Action::SetNativeTheme(None), ui.ctx());
            },
        )
        .textures_delta
        .clear();
        assert_eq!(app.settings.native_theme, None);
        assert!(
            crate::native_theme::is_active(),
            "SetNativeTheme(None) must not clear ACTIVE before theme_transition hold ends"
        );
        ctx.run_ui(
            egui::RawInput {
                time: Some(0.5),
                ..Default::default()
            },
            |ui| {
                app.apply_theme(ui.ctx());
            },
        )
        .textures_delta
        .clear();
        assert!(
            !crate::native_theme::is_active(),
            "ACTIVE must clear once theme_transition hold finishes"
        );

        // Re-apply a NativeTheme, turn reveal on, and send a synthetic Ctrl+Shift+T
        // key event (with `RawInput::modifiers == NONE`, matching accessibility / test
        // events): emergency reset must clear in 1 frame with zero reveal hold.
        app.reveal_theme_changes = false;
        ctx.run_ui(
            egui::RawInput {
                time: Some(0.6),
                ..Default::default()
            },
            |ui| {
                app.apply(
                    Action::SetNativeTheme(Some("builtin:amoled-midnight".into())),
                    ui.ctx(),
                );
            },
        )
        .textures_delta
        .clear();
        assert!(crate::native_theme::is_active());

        app.reveal_theme_changes = true;
        let raw = egui::RawInput {
            time: Some(1.0),
            events: vec![egui::Event::Key {
                key: egui::Key::T,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
            }],
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| {
            app.plugins_tick(ui.ctx());
        })
        .textures_delta
        .clear();
        assert_eq!(app.settings.native_theme, None);
        assert!(
            !crate::native_theme::is_active(),
            "Ctrl+Shift+T must clear NativeTheme in 1 frame without holding"
        );
        crate::native_theme::clear();
        app.backend.shutdown();
    }

    #[test]
    fn the_theme_reset_shortcut_shows_stock_over_unsaved_studio_edits() {
        let _guard = crate::luna::themes::test_cache_lock();
        crate::native_theme::clear();
        let mut app = app("reset-over-studio");
        app.settings.plugins.luna_enabled = false;
        app.reveal_theme_changes = false;
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        app.apply(Action::OpenThemeStudio(Some("builtin:nord".into())), &ctx);
        app.theme_studio.edit_for_test(|d| d.name = "Edited".into());
        app.apply_theme(&ctx);
        assert!(crate::native_theme::is_active());

        let raw = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::T,
                physical_key: Some(egui::Key::T),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
            }],
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| app.plugins_tick(ui.ctx()))
            .textures_delta
            .clear();
        app.apply_theme(&ctx);
        assert!(!crate::native_theme::is_active(), "stock look at once");
        assert!(app.theme_studio.is_dirty(), "the draft stays");
        assert!(!app.theme_studio.asks_to_leave());
        // Drawing the drawer does not bring it back.
        ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::ui::theme_studio::draw(ui.ctx(), &mut app);
            app.apply_theme(ui.ctx());
        })
        .textures_delta
        .clear();
        assert!(!crate::native_theme::is_active());

        // The next edit shows the draft again.
        app.theme_studio.edit_for_test(|d| d.name = "Again".into());
        app.apply_theme(&ctx);
        assert!(crate::native_theme::is_active());
        crate::native_theme::clear();
        app.backend.shutdown();
    }

    #[test]
    fn a_theme_that_cannot_be_loaded_is_named_with_the_reason() {
        use crate::luna::themes;
        let _guard = themes::test_cache_lock();
        themes::clear_cached_themes();
        let mut app = app("theme-gone");
        let ctx = egui::Context::default();
        themes::queue_failed_theme("https://example.com/ocean.css", "HTTP 404");
        app.process_native_theme_migrations(&ctx, true);
        let told = |app: &App| {
            let said = "Failed to load theme Ocean: HTTP 404";
            app.toasts.iter().any(|t| t.message == said)
        };
        assert!(told(&app));
        app.toasts.clear();
        app.process_native_theme_migrations(&ctx, true);
        assert!(!told(&app), "it is told once");
        app.backend.shutdown();
    }

    /// The author's changes come in with "Reload theme"; which theme is in
    /// use stays the user's choice.
    #[test]
    fn a_reloaded_theme_is_converted_and_not_chosen() {
        use crate::luna::themes::{self, CachedThemeCss};
        let _guard = themes::test_cache_lock();
        themes::clear_cached_themes();
        let mut app = app("theme-reload");
        app.reveal_theme_changes = false;
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let url = "https://example.com/ocean.css";
        let reload = |app: &mut App, colour: &str, enabled: bool| {
            themes::queue_pending_native_import(CachedThemeCss {
                url: url.into(),
                identity: themes::identity(url),
                css: format!(":root {{ --wave-color-solid-accent-fill: {colour}; }}"),
                name: Some("Ocean".into()),
                author: None,
                enabled,
                user_initiated: true,
            });
            app.process_native_theme_migrations(&ctx, true);
        };
        let accent = |app: &App| {
            let theme = app.native_themes.find("luna:ocean").expect("the import");
            crate::native_theme::resolve(theme, true, 1)
                .expect("a dark side")
                .palette
                .accent
        };
        reload(&mut app, "#ff6070", true);
        assert_eq!(app.settings.native_theme.as_deref(), Some("luna:ocean"));

        app.apply(Action::SetNativeTheme(Some("builtin:nord".into())), &ctx);
        reload(&mut app, "#60a0ff", false);
        assert_eq!(accent(&app), egui::Color32::from_rgb(0x60, 0xa0, 0xff));
        assert_eq!(app.settings.native_theme.as_deref(), Some("builtin:nord"));
        // Also where the user is back to the app's own look.
        app.apply(Action::SetNativeTheme(None), &ctx);
        reload(&mut app, "#60a0fe", false);
        assert_eq!(app.settings.native_theme, None);

        app.apply(Action::SetNativeTheme(Some("luna:ocean".into())), &ctx);
        reload(&mut app, "#60ff70", false);
        assert_eq!(app.settings.native_theme.as_deref(), Some("luna:ocean"));
        assert_eq!(
            app.palette.accent,
            egui::Color32::from_rgb(0x60, 0xff, 0x70)
        );
        crate::native_theme::clear();
        themes::clear_cached_themes();
        app.backend.shutdown();
    }

    /// Multiple reloads completing before one UI tick are all drained rather
    /// than dropping earlier pending imports.
    #[test]
    fn multiple_pending_native_imports_are_all_drained_in_one_tick() {
        use crate::luna::themes::{self, CachedThemeCss};
        let _guard = themes::test_cache_lock();
        themes::clear_cached_themes();
        let mut app = app("theme-reload-multi");
        app.reveal_theme_changes = false;
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);

        for (url, name, colour) in [
            ("https://example.com/ocean.css", "Ocean", "#ff6070"),
            ("https://example.com/forest.css", "Forest", "#40c060"),
        ] {
            themes::queue_pending_native_import(CachedThemeCss {
                url: url.into(),
                identity: themes::identity(url),
                css: format!(":root {{ --wave-color-solid-accent-fill: {colour}; }}"),
                name: Some(name.into()),
                author: None,
                enabled: false,
                user_initiated: true,
            });
        }

        app.process_native_theme_migrations(&ctx, true);

        let ocean = app
            .native_themes
            .find("luna:ocean")
            .expect("first queued import must be processed");
        let forest = app
            .native_themes
            .find("luna:forest")
            .expect("second queued import must be processed");
        assert_eq!(
            crate::native_theme::resolve(ocean, true, 1)
                .unwrap()
                .palette
                .accent,
            egui::Color32::from_rgb(0xff, 0x60, 0x70)
        );
        assert_eq!(
            crate::native_theme::resolve(forest, true, 1)
                .unwrap()
                .palette
                .accent,
            egui::Color32::from_rgb(0x40, 0xc0, 0x60)
        );
        assert_eq!(themes::take_pending_native_import(), None);

        crate::native_theme::clear();
        themes::clear_cached_themes();
        app.backend.shutdown();
    }

    #[test]
    fn imports_from_an_older_importer_are_compiled_again_with_plugins_off_too() {
        use crate::native_theme::schema::IMPORTER_REV;
        let _guard = crate::luna::themes::test_cache_lock();
        crate::luna::themes::clear_cached_themes();
        let mut app = app("stale-import");
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let url = "https://example.com/stale.css";
        let edited_url = "https://example.com/edited.css";
        for (id, url) in [("luna:stale", url), ("luna:edited", edited_url)] {
            app.native_themes
                .save(crate::native_theme::NativeTheme {
                    id: id.into(),
                    name: id.into(),
                    importer_rev: IMPORTER_REV - 1,
                    source_url: Some(url.into()),
                    ..Default::default()
                })
                .unwrap();
        }
        // Edited by hand in Theme Studio: that must stay as it is.
        app.apply(Action::OpenThemeStudio(Some("luna:edited".into())), &ctx);
        app.theme_studio
            .edit_for_test(|d| d.name = "My Edit".into());
        let draft = preview_of(&app);
        app.apply(Action::SaveNativeTheme(Box::new(draft)), &ctx);
        app.theme_studio.close();

        let mut themes = serde_json::Map::new();
        for url in [url, edited_url] {
            themes.insert(
                url.into(),
                serde_json::json!({
                    "enabled": false,
                    "css": ":root { --wave-color-solid-accent-fill: #c02030; }",
                }),
            );
        }
        // What the plugin runtime saved when it last ran.
        let saved = app.dirs.luna_dir().join("storage");
        std::fs::create_dir_all(&saved).unwrap();
        std::fs::write(
            saved.join("luna_storage-945bc779.json"),
            serde_json::json!({ "themes": themes }).to_string(),
        )
        .unwrap();
        assert!(!app.settings.plugins.luna_enabled);
        app.plugins_tick(&ctx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.native_themes.find("luna:stale").unwrap().importer_rev != IMPORTER_REV
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.poll_native_themes(&ctx);
        }
        let stale = app.native_themes.find("luna:stale").unwrap();
        assert_eq!(stale.importer_rev, IMPORTER_REV);
        // It is kept as it was, in case it held edits from before they were
        // marked, and is not listed as another theme.
        let kept = app.dirs.native_themes_dir().join("before-update");
        let was = |name: &str| {
            let raw = std::fs::read_to_string(kept.join(name)).unwrap();
            crate::native_theme::NativeTheme::from_local_json_str(&raw)
                .unwrap()
                .importer_rev
        };
        assert_eq!(was("luna-stale.tidalfast-theme.json"), IMPORTER_REV - 1);
        assert!(!kept.join("luna-edited.tidalfast-theme.json").exists());
        let again = crate::native_theme::NativeThemeStore::load(app.dirs.native_themes_dir());
        assert_eq!(again.all_custom().len(), 2);
        assert_eq!(again.find("luna:stale").unwrap(), stale);
        let edited = app.native_themes.find("luna:edited").unwrap();
        assert_eq!(edited.name, "My Edit");
        assert!(edited.importer_rev < IMPORTER_REV);
        crate::native_theme::clear();
        crate::luna::themes::clear_cached_themes();
        app.backend.shutdown();
    }

    fn preview_of(app: &App) -> crate::native_theme::NativeTheme {
        app.theme_studio.preview_theme().expect("open").clone()
    }

    #[test]
    fn wave5d_startup_migration_and_background_fetch_guard_and_catalog_names() {
        let _guard = crate::luna::themes::test_cache_lock();
        crate::luna::themes::clear_cached_themes();

        let mut app = app("w5d-migration-guard");
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        app.reveal_theme_changes = false;

        // Real catalogue names resolve instead of ugly URL slugs.
        let index = crate::plugins::store_index::snapshot(&app.dirs.luna_dir());
        if let Some(first) = index.themes.first() {
            let (name, _author) = app.resolve_theme_display_name(&first.url, None, None);
            assert_eq!(name, first.name);
        }

        // Before `cache_synced()` becomes true, `legacy_theme_migrated` must NOT flip.
        app.process_native_theme_migrations(&ctx, true);
        assert!(!app.legacy_theme_migrated);

        // Once cache syncs, `legacy_theme_migrated` flips on `App` (not a global static).
        let empty = serde_json::Map::new();
        crate::luna::themes::sync_cached_themes(&empty, |_| (None, None));
        app.process_native_theme_migrations(&ctx, true);
        assert!(app.legacy_theme_migrated);

        // Explicit user NativeTheme must NOT be overwritten by a background fetch
        // (`user_initiated == false`).
        app.apply(Action::SetNativeTheme(Some("builtin:nord".into())), &ctx);
        assert_eq!(app.settings.native_theme.as_deref(), Some("builtin:nord"));
        crate::luna::themes::queue_pending_native_import(crate::luna::themes::CachedThemeCss {
            url: "https://example.com/bg-theme.css".into(),
            identity: crate::luna::themes::identity("https://example.com/bg-theme.css"),
            css: ":root { --wave-color-solid-accent-fill: #ff0099; }".into(),
            name: Some("Background Legacy".into()),
            author: None,
            enabled: true,
            user_initiated: false,
        });
        app.process_native_theme_migrations(&ctx, true);
        assert_eq!(
            app.settings.native_theme.as_deref(),
            Some("builtin:nord"),
            "background fetch must not overwrite explicit settings.native_theme"
        );

        // User-initiated import DOES activate and emits ToastKind::Info (never Error),
        // even when structural CSS produces CompatBadge::VisualImportSimplified.
        app.toasts.clear();
        let structural_css = "/* {\"name\": \"Complex TUI\"} */\n\
            :root { --wave-color-solid-accent-fill: #15cfa0; }\n\
            #a::before { content: \"Tabs\"; position: fixed; top: -12px; }\n\
            #b::before { content: \"Main\"; position: absolute; left: -20px; }\n\
            #c::before { content: \"Bar\"; position: fixed; bottom: -8px; }\n\
            #d::before { content: \"Queue\"; position: absolute; right: -10px; }\n\
            #e::before { content: \"Nav\"; position: fixed; top: -5px; }\n";
        crate::luna::themes::queue_pending_native_import(crate::luna::themes::CachedThemeCss {
            url: "https://example.com/complex.css".into(),
            identity: crate::luna::themes::identity("https://example.com/complex.css"),
            css: structural_css.into(),
            name: Some("Complex TUI".into()),
            author: None,
            enabled: true,
            user_initiated: true,
        });
        app.process_native_theme_migrations(&ctx, true);
        assert!(
            app.settings
                .native_theme
                .as_deref()
                .is_some_and(|id| id != "builtin:nord")
        );
        assert!(
            !app.toasts.is_empty() && app.toasts.iter().all(|t| t.kind == ToastKind::Info),
            "import toast must be ToastKind::Info, got {:?}",
            app.toasts
                .iter()
                .map(|t| (&t.kind, &t.message))
                .collect::<Vec<_>>()
        );

        crate::native_theme::clear();
        crate::luna::themes::clear_cached_themes();
        app.backend.shutdown();
    }

    struct Wave5DHost;
    impl crate::luna::LunaHost for Wave5DHost {
        fn playback(&self) -> PlaybackSnapshot {
            PlaybackSnapshot::default()
        }
        fn command(&self, _command: HostCommand) {}
    }

    fn start_wave5d_server(
        routes: Vec<(String, Vec<u8>)>,
    ) -> (
        String,
        Arc<std::sync::atomic::AtomicBool>,
        std::net::SocketAddr,
        std::thread::JoinHandle<()>,
    ) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::Ordering;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_srv.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("");
                let (status, body): (&str, &[u8]) = routes
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, b)| ("200 OK", b.as_slice()))
                    .unwrap_or(("404 Not Found", b"not found"));
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        (format!("http://{addr}"), stop, addr, handle)
    }

    #[test]
    fn wave5d_multi_plugin_host_mutation_stack_restores_plugin_a_when_plugin_b_disables() {
        let code_a = r##"
document.documentElement.style.setProperty("--wave-color-solid-accent-fill", "#11aa22");
const box = document.getElementById("stack-box");
if (box) {
    box.style.opacity = "0.5";
    box.setAttribute("data-tag", "from-a");
    box.classList.add("shared-cls");
    box.onclick = () => {};
    box.textContent = "text-a";
}
"##;
        let code_b = r##"
document.documentElement.style.setProperty("--wave-color-solid-accent-fill", "#ee3344");
const box = document.getElementById("stack-box");
if (box) {
    box.style.opacity = "0.8";
    box.setAttribute("data-tag", "from-b");
    box.classList.add("shared-cls");
    box.onclick = () => {};
    box.textContent = "text-b";
}
"##;
        let pkg_a = json!({ "name": "StackA", "version": "1.0.0", "hash": "sa1" }).to_string();
        let pkg_b = json!({ "name": "StackB", "version": "1.0.0", "hash": "sb1" }).to_string();
        let (base, stop, addr, srv) = start_wave5d_server(vec![
            ("/StackA.json".into(), pkg_a.into_bytes()),
            ("/StackA.mjs".into(), code_a.as_bytes().to_vec()),
            ("/StackB.json".into(), pkg_b.into_bytes()),
            ("/StackB.mjs".into(), code_b.as_bytes().to_vec()),
        ]);
        let dir = crate::paths::unique_test_dir("w5d-stack");
        let mut cfg = crate::luna::LunaConfig::new(dir.clone());
        cfg.auto_update = false;
        cfg.default_stores = false;
        cfg.dev_store = None;
        let luna = crate::luna::Luna::start(cfg, Arc::new(Wave5DHost)).unwrap();
        luna.sync_dom(Arc::new(crate::luna::dom::HostTree {
            viewport: [1280.0, 800.0],
            nodes: vec![crate::luna::dom::HostNode {
                key: "box".into(),
                tag: "div".into(),
                attrs: vec![("id".into(), "stack-box".into())],
                text: Some("orig-text".into()),
                rect: Some([10.0, 10.0, 100.0, 40.0]),
                ..crate::luna::dom::HostNode::default()
            }],
            ..crate::luna::dom::HostTree::default()
        }));
        luna.sync(Duration::from_secs(5));

        luna.install(&format!("{base}/StackA"));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            if ov
                .vars
                .get("--wave-color-solid-accent-fill")
                .is_some_and(|v| v.contains("11aa22"))
            {
                break;
            }
            assert!(Instant::now() < deadline, "StackA never applied: {ov:?}");
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(25));
        }

        luna.install(&format!("{base}/StackB"));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            if ov
                .vars
                .get("--wave-color-solid-accent-fill")
                .is_some_and(|v| v.contains("ee3344"))
                && ov
                    .hosts
                    .get("box")
                    .is_some_and(|h| h.text.as_deref() == Some("text-b"))
            {
                break;
            }
            assert!(Instant::now() < deadline, "StackB never applied: {ov:?}");
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(25));
        }

        // Disable StackB: StackA's active overrides MUST be restored, not wiped!
        luna.set_enabled("StackB", false);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            let a_restored = ov
                .vars
                .get("--wave-color-solid-accent-fill")
                .is_some_and(|v| v.contains("11aa22"))
                && ov.hosts.get("box").is_some_and(|h| {
                    h.style.opacity.as_deref() == Some("0.5")
                        && h.attrs
                            .iter()
                            .any(|(k, v)| k == "data-tag" && v == "from-a")
                        && h.classes.iter().any(|c| c == "shared-cls")
                        && h.listens.iter().any(|l| l == "click")
                        && h.text.as_deref() == Some("text-a")
                });
            if a_restored {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Disabling StackB clobbered StackA overrides: {ov:?}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(25));
        }

        // Now disable StackA: original host state must fully restore with zero ghosts.
        luna.set_enabled("StackA", false);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            let clean = !ov.vars.contains_key("--wave-color-solid-accent-fill")
                && ov.hosts.get("box").is_none_or(|h| {
                    h.style.opacity.is_none()
                        && h.attrs.is_empty()
                        && h.classes.is_empty()
                        && !h.listens.iter().any(|l| l == "click")
                        && h.text.is_none()
                });
            if clean {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Disabling StackA left ghosts: {ov:?}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(25));
        }

        luna.shutdown();
        stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wave5d_css_invalidation_resets_on_host_author_drop_and_root_style_container() {
        let code_widget = r##"
const st = document.createElement("style");
st.textContent = ".w5d-widget-only { color: #ff00ff; } @container style(--w5d-flag: on) { #cq-box { color: #22cc88; } }";
document.head.appendChild(st);
const host = document.getElementById("cq-box");
if (host) {
    const badge = document.createElement("span");
    badge.className = "w5d-widget-only";
    badge.textContent = "W5D_WIDGET";
    host.appendChild(badge);
}
"##;
        let code_root_var = r##"
const st = document.createElement("style");
st.textContent = ":root { --w5d-flag: on; } #cq-box { opacity: 0.75; }";
document.head.appendChild(st);
"##;
        let pkg_w = json!({ "name": "W5DWidget", "version": "1.0.0", "hash": "ww1" }).to_string();
        let pkg_r = json!({ "name": "W5DRootVar", "version": "1.0.0", "hash": "wr1" }).to_string();
        let (base, stop, addr, srv) = start_wave5d_server(vec![
            ("/W5DWidget.json".into(), pkg_w.into_bytes()),
            ("/W5DWidget.mjs".into(), code_widget.as_bytes().to_vec()),
            ("/W5DRootVar.json".into(), pkg_r.into_bytes()),
            ("/W5DRootVar.mjs".into(), code_root_var.as_bytes().to_vec()),
        ]);
        let dir = crate::paths::unique_test_dir("w5d-css-inv");
        let mut cfg = crate::luna::LunaConfig::new(dir.clone());
        cfg.auto_update = false;
        cfg.default_stores = false;
        cfg.dev_store = None;
        let luna = crate::luna::Luna::start(cfg, Arc::new(Wave5DHost)).unwrap();
        luna.sync_dom(Arc::new(crate::luna::dom::HostTree {
            viewport: [1280.0, 800.0],
            nodes: vec![crate::luna::dom::HostNode {
                key: "cq-box".into(),
                tag: "div".into(),
                attrs: vec![("id".into(), "cq-box".into())],
                rect: Some([0.0, 0.0, 400.0, 200.0]),
                ..crate::luna::dom::HostNode::default()
            }],
            ..crate::luna::dom::HostTree::default()
        }));
        luna.sync(Duration::from_secs(5));

        luna.install(&format!("{base}/W5DWidget"));
        luna.install(&format!("{base}/W5DRootVar"));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            let matched = ov.hosts.get("cq-box").is_some_and(|h| {
                h.style.color.is_some() && h.style.opacity.as_deref() == Some("0.75")
            });
            if matched {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "@container style(--w5d-flag: on) never matched: {ov:?}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(25));
        }

        // Disable W5DRootVar while W5DWidget stays active: `:root` var removal
        // must invalidate `@container style(--w5d-flag: on)` AND reset `#cq-box` color.
        luna.set_enabled("W5DRootVar", false);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            let cleared = ov
                .hosts
                .get("cq-box")
                .is_none_or(|h| h.style.color.is_none() && h.style.opacity.is_none());
            if cleared {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "@container style() remained stale after :root var removal: {ov:?}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(25));
        }

        luna.shutdown();
        stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_url_detection_and_deep_link_routes() {
        assert!(is_store_url(
            "https://inrixia.github.io/luna-plugins/store.json"
        ));
        assert!(is_store_url("https://jxnxsdev.github.io/luna-plugins/"));
        assert!(is_store_url("https://example.com/plugin/store"));
        assert!(!is_store_url(
            "https://inrixia.github.io/luna-plugins/RealMAX.mjs"
        ));
        assert!(!is_store_url(
            "https://inrixia.github.io/luna-plugins/RealMAX"
        ));

        assert_eq!(
            parse_luna_store_install_url(
                "tidaluna://settings/store?installFromURL=https%3A%2F%2Fexample.com%2Fstore.json"
            )
            .as_deref(),
            Some("https://example.com/store.json")
        );
        assert!(is_luna_plugins_path("tidaluna://settings/plugins"));
        assert!(is_luna_plugins_path("tidaluna://settings/plugins/?tab=all"));
        assert!(is_luna_settings_path("tidaluna://settings"));
        assert!(!is_luna_settings_path("tidaluna://settings/plugins"));

        let mut app = app("luna-route-links");
        app.settings.plugins.luna_enabled = true;
        app.open(Page::Home);
        app.deliver_plugin_link("tidaluna://settings/plugins".into());
        assert_eq!(app.page(), &Page::Plugins);
        app.deliver_plugin_link("tidaluna://settings".into());
        assert_eq!(app.page(), &Page::Settings);
        app.backend.shutdown();
    }

    #[test]
    fn luna_queue_preserves_played_history_and_current_index() {
        use crate::luna::LunaHost as _;
        let mut app = app("luna-queue-history-index");
        let track = |id: &str| Track {
            id: Some(id.into()),
            uri: format!("tidal:track:{id}"),
            name: format!("Track {id}"),
            duration_ms: 180_000,
            ..Track::default()
        };
        app.queue_history = vec![track("10"), track("20")];
        app.queue = Loadable::Loaded(crate::api::models::Queue {
            currently_playing: Some(PlayableItem::Track(track("30").into())),
            queue: vec![
                PlayableItem::Track(track("40").into()),
                PlayableItem::Track(track("50").into()),
            ],
        });
        let now = NowPlaying {
            local: true,
            device_name: None,
            device_kind: None,
            uri: "tidal:track:30".into(),
            id: Some("30".into()),
            title: "Track 30".into(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 180_000,
            position_ms: 1_000,
            playing: true,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: true,
            can_set_volume: true,
            resuming: false,
        };
        app.local.track = Some(crate::api::tidal_catalog::local_track(track("30")));
        app.luna_sync(Some(&now), WindowState::default());
        let snap = app.plugins.host.playback();
        let ids: Vec<&str> = snap.queue.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["10", "20", "30", "40", "50"]);
        assert_eq!(snap.current_index, Some(2));
        assert!(snap.known_items.contains_key("10"));
        assert!(snap.known_items.contains_key("20"));

        // MoveTo into history replays history; MoveTo after currentIndex indexes upcoming rows.
        assert!(matches!(
            app.host_command_actions(HostCommand::MoveTo(0)).as_slice(),
            [Action::PlayHistory(uri)] if uri == "tidal:track:10"
        ));
        assert!(matches!(
            app.host_command_actions(HostCommand::MoveTo(3)).as_slice(),
            [Action::PlayFromRow {
                context: RowContext::Queue,
                uri,
                index: 0,
            }] if uri == "tidal:track:40"
        ));
        assert!(matches!(
            app.host_command_actions(HostCommand::ToggleQueue)
                .as_slice(),
            [Action::ToggleQueuePanel]
        ));
        app.backend.shutdown();
    }

    #[test]
    fn queue_item_resolves_known_videos_to_video_uri() {
        let mut app = app("luna-video-uri");
        app.library.videos.items.push(crate::api::models::Video {
            id: "777".into(),
            name: "Live Video".into(),
            duration: 210,
            ..Default::default()
        });
        let item = app.queue_item("777");
        assert_eq!(item.uri(), "tidal:video:777");
        assert_eq!(item.name(), "Live Video");
        let audio = app.queue_item("888");
        assert_eq!(audio.uri(), "tidal:track:888");
        app.backend.shutdown();
    }

    #[test]
    fn apply_theme_never_triggers_reveal_wipe_on_scroll_or_overlay_ticks() {
        crate::native_theme::clear();
        let mut app = app("apply-theme-no-scroll-wipe");
        let ctx = egui::Context::default();
        app.reveal_theme_changes = false;
        ctx.run_ui(
            egui::RawInput {
                time: Some(0.0),
                ..Default::default()
            },
            |ui| {
                app.apply(
                    Action::SetNativeTheme(Some("builtin:amoled-midnight".into())),
                    ui.ctx(),
                );
            },
        )
        .textures_delta
        .clear();
        assert!(crate::native_theme::is_active());

        // Turn reveal animations on and seed an accent entry to verify unchanged
        // scroll / plugin DOM overlay ticks neither start `theme_transition` nor
        // flush `app.accents`.
        app.reveal_theme_changes = true;
        app.accents
            .insert("https://example.com/art.jpg".into(), egui::Color32::RED);

        for tick in 1u64..=4 {
            crate::ui::plugin_dom::test_overlay(Some(crate::luna::dom::DomOverlay {
                version: tick,
                root_theme_version: if tick >= 3 { 2 } else { 1 },
                ..crate::luna::dom::DomOverlay::default()
            }));
            ctx.run_ui(
                egui::RawInput {
                    time: Some(tick as f64 * 0.05),
                    ..Default::default()
                },
                |ui| {
                    app.apply_theme(ui.ctx());
                    assert!(
                        !app.theme_transition.holding(ui.ctx()),
                        "scroll/overlay tick {tick} must never trigger theme_transition reveal wipe"
                    );
                },
            )
            .textures_delta
            .clear();
        }
        assert!(
            app.accents.contains_key("https://example.com/art.jpg"),
            "unchanged theme/palette overlay ticks must not clear cached art accents"
        );
        crate::ui::plugin_dom::test_overlay(None);
        crate::native_theme::clear();
        app.backend.shutdown();
    }

    /// The track lists plugins read (an open playlist's songs) are the
    /// account's: they go when it signs out.
    #[test]
    fn signing_out_takes_the_track_lists_from_plugins() {
        use crate::luna::LunaHost as _;
        let mut app = app("sign-out-lists");
        app.plugins.host.set_track_list(
            "playlist/mine",
            vec!["42".into()],
            vec![("42".into(), json!({ "id": 42 }))],
        );
        app.handle_auth(crate::backend::AuthStatus::SignedOut);
        let snap = app.plugins.host.playback();
        assert!(snap.track_lists.is_empty(), "{:?}", snap.track_lists);
        assert!(!snap.known_items.contains_key("42"));
        app.backend.shutdown();
    }

    /// A runtime started again (plugins off and on, offline and back) hears
    /// the app's settings, not the defaults its store begins with.
    #[test]
    fn plugins_switched_off_and_on_again_hear_the_settings() {
        let code = r#"export const unloads = new Set();
const lib = luna.core.modules["@luna/lib"];
const t = setInterval(() => console.log("autoPlay=" + lib.redux.store.getState().settings.autoPlay), 50);
unloads.add(() => clearInterval(t));
"#;
        let pkg = json!({ "name": "Reads", "version": "1.0.0", "hash": "r1" }).to_string();
        let (base, stop, addr, srv) = start_wave5d_server(vec![
            ("/Reads.json".into(), pkg.into_bytes()),
            ("/Reads.mjs".into(), code.as_bytes().to_vec()),
        ]);
        let mut app = app("luna-restart-settings");
        app.auth = crate::backend::AuthStatus::SignedOut;
        app.settings.autoplay = false;
        app.settings.plugins.luna_enabled = true;
        let ctx = egui::Context::default();
        let last = |app: &mut App, ctx: &egui::Context| {
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut since = None;
            loop {
                app.plugins_tick(ctx);
                app.luna_sync(None, WindowState::default());
                let luna = app.plugins.luna.clone().expect("Luna runs");
                luna.sync(Duration::from_secs(5));
                let line = luna.snapshot().plugins.iter().find_map(|p| {
                    p.logs
                        .iter()
                        .rev()
                        .find(|l| l.message.contains("autoPlay="))
                        .map(|l| l.message.clone())
                });
                if let Some(line) = line {
                    // A second more, for what the sync sent to arrive.
                    let at = *since.get_or_insert_with(Instant::now);
                    if at.elapsed() > Duration::from_secs(1) {
                        return line;
                    }
                }
                assert!(Instant::now() < deadline, "the plugin said nothing");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        // Started here, not by a tick: a tick's start also sets the themes'
        // mode for the whole test run.
        app.plugins.start_luna(app.dirs.luna_dir());
        app.plugins
            .luna
            .as_ref()
            .expect("Luna runs")
            .install(&format!("{base}/Reads"));
        assert!(last(&mut app, &ctx).ends_with("autoPlay=false"));
        app.settings.plugins.luna_enabled = false;
        app.plugins_tick(&ctx);
        std::thread::sleep(Duration::from_secs(1));
        app.settings.plugins.luna_enabled = true;
        app.plugins.start_luna(app.dirs.luna_dir());
        let after = last(&mut app, &ctx);
        assert!(after.ends_with("autoPlay=false"), "{after}");
        app.plugins.stop_luna();
        stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        app.backend.shutdown();
    }
}
