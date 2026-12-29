//! The translation layer between TIDAL's redux world (what Luna plugins see)
//! and Tidalfast: action name -> [`HostCommand`] for `redux.actions[...]`
//! and dispatches, [`LunaEvent`] -> action for `redux.intercept(...)`, and
//! the `redux.store.getState()` slices built from a [`PlaybackSnapshot`].

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};

use super::host::{
    HostCommand, LunaEvent, NotifyLevel, PlaybackSnapshot, PluginTrack, QueueSource, RepeatMode,
};

/// Internal `PlaybackSnapshot::track_lists` key carrying favourite video ids
/// into `favorites.videos` without leaking into `content.trackLists`.
pub const FAVORITE_VIDEOS_LIST_KEY: &str = "__tidalfast_favorite_videos";

/// Every action type Tidalfast itself dispatches (from [`LunaEvent`]s and
/// context menus). Plugins intercepting anything else wait for an action
/// that only a host sending [`LunaEvent::Action`] can produce.
pub const EMITTED_ACTIONS: &[&str] = &[
    "playbackControls/MEDIA_PRODUCT_TRANSITION",
    "player/PRELOAD_ITEM",
    "playbackControls/SET_PLAYBACK_STATE",
    "playbackControls/ENDED",
    "playbackControls/SEEK",
    "playbackControls/TIME_UPDATE",
    "playbackControls/SET_VOLUME",
    "playQueue/SET_REPEAT_MODE",
    "playQueue/ENABLE_SHUFFLE_MODE",
    "playQueue/DISABLE_SHUFFLE_MODE",
    "playQueue/RESET",
    "favorites/SET_FAVORITE_IDS",
    "contextMenu/OPEN",
    "contextMenu/OPEN_MEDIA_ITEM",
    "contextMenu/OPEN_MULTI_MEDIA_ITEM",
    "contextMenu/CLOSE",
    // User actions offered to plugins before they happen (cancelable), see
    // `plugins/gate.rs`.
    "playbackControls/SKIP_NEXT",
    "playbackControls/SKIP_PREVIOUS",
    "playbackControls/PREFILL_MEDIA_PRODUCT_TRANSITION",
    "playQueue/ADD_NOW",
    "playQueue/ADD_TRACK_LIST_TO_PLAY_QUEUE",
    "playQueue/FETCH_FIRST_PAGE_AND_ADD_TO_QUEUE",
    "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE",
    "playQueue/MOVE_NEXT",
    "playQueue/MOVE_PREVIOUS",
    "playQueue/MOVE_TO",
    "playQueue/REMOVE_ELEMENT",
    "playQueue/CLEAR_ACTIVE_ITEMS",
    "playQueue/TOGGLE_SHUFFLE",
    "router/PUSH",
    "router/NAVIGATED",
    "page/SET_PAGE_ID",
    "search/SET_SEARCH_PHRASE",
    "search/SEARCH_COMMIT",
    "search/SEARCH_RESULT_SUCCESS",
    "content/ADD_MEDIA_ITEM_IDS_TO_FAVORITES",
    "content/REMOVE_MEDIA_ITEM_IDS_FROM_FAVORITES",
    "content/ADD_MEDIA_ITEMS_TO_PLAYLIST",
    "content/ADD_MEDIA_ITEMS_TO_PLAYLIST_SUCCESS",
    "content/LOAD_ITEM_LYRICS",
    "content/LOAD_ITEM_LYRICS_SUCCESS",
    "content/LOAD_ITEM_LYRICS_FAIL",
    "mix/LOAD_TRACK_MIX_ID_SUCCESS",
    "mix/LOAD_TRACK_MIX_ID_FAIL",
    "view/ENTERED_NOWPLAYING",
    "view/EXIT_NOWPLAYING",
    "settings/SET_NOW_PLAYING_ACTIVE_VIEW",
    "view/REQUEST_FULLSCREEN",
    "view/EXIT_FULLSCREEN",
    "view/FULLSCREEN_ALLOWED",
    "locale/BUNDLE_SWITCH_SUCCESS",
];

/// Why `player/SET_DEVICE_MODE` did nothing, and the store value went back.
pub const EXCLUSIVE_UNSUPPORTED: &str = "this build of Tidalfast has no exclusive (bit-perfect) output on this platform, so the output stays shared";

/// Why a plugin's `player/SET_DEVICE_MODE("exclusive")` waits: the user is
/// asked first, and the output stays shared until they allow it.
pub const EXCLUSIVE_ASKED: &str = "exclusive (bit-perfect) output is switched on for a plugin only after you allow it; you were asked, and the output stays shared until then";

/// Why a plugin's `player/SET_DEVICE_MODE("exclusive")` did nothing after
/// the user said no.
pub const EXCLUSIVE_DENIED: &str = "you did not allow this plugin to switch the output to exclusive (bit-perfect) mode, so it stays shared";

/// Why a plugin's playlist removal waited for account-write approval.
pub const ACCOUNT_WRITE_ASKED: &str =
    "changing your TIDAL playlists requires account-write permission; you were asked first";

/// Why a plugin's playlist removal did nothing after account-write denial.
pub const ACCOUNT_WRITE_DENIED: &str =
    "you did not allow this plugin to change your TIDAL playlists";

/// What a plugin-dispatched action means for Tidalfast.
#[derive(Clone, Debug, PartialEq)]
pub enum ActionOutcome {
    /// Do these, in order.
    Commands(Vec<HostCommand>),
    /// Show a toast.
    Notify(NotifyLevel, String),
    /// The payload named nothing to act on (an empty list, a queue that
    /// stays as it is).
    Ignored,
    /// An action TIDAL has that does nothing in Tidalfast, with the reason
    /// (UI-only in TIDAL, or state the host owns); the plugin's log says so.
    Bookkeeping(&'static str),
    /// Not in the table; logged.
    Unknown,
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    Value::Object(o) => {
                        o.get("id")
                            .or_else(|| o.get("itemId"))
                            .and_then(|i| match i {
                                Value::String(s) => Some(s.clone()),
                                Value::Number(n) => Some(n.to_string()),
                                _ => None,
                            })
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Play `list` starting at `from`.
fn play_now(list: Vec<String>, from: usize) -> HostCommand {
    if from > 0 {
        HostCommand::PlayNowFrom {
            ids: list,
            index: from,
        }
    } else {
        HostCommand::PlayNow(list)
    }
}

/// `forceShuffle` / `shuffle` on an ADD action turns shuffle on.
fn shuffle_flag(payload: &Value) -> Option<HostCommand> {
    (payload["forceShuffle"].as_bool() == Some(true) || payload["shuffle"].as_bool() == Some(true))
        .then_some(HostCommand::SetShuffle(true))
}

/// Put `list` in the queue where the action's `position` says.
fn place(payload: &Value, list: Vec<String>, from: usize) -> ActionOutcome {
    use HostCommand as C;
    if list.is_empty() {
        return ActionOutcome::Ignored;
    }
    let mut cmds = match payload.get("position").and_then(Value::as_str) {
        Some("next") => vec![C::PlayNext(list)],
        Some("last") => vec![C::AddToQueue(list)],
        _ => {
            let from = from.min(list.len() - 1);
            vec![play_now(list, from)]
        }
    };
    cmds.extend(shuffle_flag(payload));
    ActionOutcome::Commands(cmds)
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// Translate a plugin's `{type, payload}` into what Tidalfast should do.
pub fn action_outcome(kind: &str, payload: &Value, snap: &PlaybackSnapshot) -> ActionOutcome {
    use ActionOutcome::*;
    use HostCommand as C;
    let one = |c: HostCommand| Commands(vec![c]);
    let index = |k: &str| payload.get(k).and_then(num).map(|n| n.max(0.0) as usize);
    match kind {
        "playbackControls/PLAY" => one(C::Play),
        "playbackControls/PAUSE" | "playbackControls/SET_DESIRED_PAUSE_STATE" => one(C::Pause),
        "playbackControls/TOGGLE_PLAYBACK" => one(C::TogglePlayback),
        "playbackControls/STOP" => one(C::Stop),
        "playbackControls/SEEK" => match num(payload) {
            Some(t) => one(C::Seek(t.max(0.0))),
            None => Unknown,
        },
        "playbackControls/SEEK_FORWARDS" => {
            one(C::Seek(snap.position + num(payload).unwrap_or(10.0)))
        }
        "playbackControls/SEEK_BACKWARDS" => one(C::Seek(
            (snap.position - num(payload).unwrap_or(10.0)).max(0.0),
        )),
        "playbackControls/SKIP_NEXT" | "playQueue/MOVE_NEXT" => one(C::Next),
        "playbackControls/SKIP_PREVIOUS" | "playQueue/MOVE_PREVIOUS" => one(C::Previous),
        "playbackControls/SET_VOLUME" => {
            match payload.get("volume").and_then(num).or_else(|| num(payload)) {
                Some(v) => one(C::SetVolume(v.clamp(0.0, 100.0))),
                None => Unknown,
            }
        }
        "playbackControls/INCREASE_VOLUME" => one(C::SetVolume(
            (snap.volume + num(payload).unwrap_or(10.0)).clamp(0.0, 100.0),
        )),
        "playbackControls/DECREASE_VOLUME" => one(C::SetVolume(
            (snap.volume - num(payload).unwrap_or(10.0)).clamp(0.0, 100.0),
        )),
        "playbackControls/SET_MUTE" => one(C::SetMuted(
            payload
                .as_bool()
                .or_else(|| payload.get("mute").and_then(Value::as_bool))
                .or_else(|| payload.get("muted").and_then(Value::as_bool))
                .unwrap_or(true),
        )),
        "playbackControls/TOGGLE_MUTE" => one(C::SetMuted(!snap.muted)),
        "playQueue/ENABLE_SHUFFLE_MODE" | "playQueue/ENABLE_SHUFFLE_MODE_AND_SHUFFLE_ITEMS" => {
            one(C::SetShuffle(true))
        }
        "playQueue/DISABLE_SHUFFLE_MODE" | "playQueue/DISABLE_SHUFFLE_MODE_AND_UNSHUFFLE_ITEMS" => {
            one(C::SetShuffle(false))
        }
        "playQueue/TOGGLE_SHUFFLE" => one(C::SetShuffle(!snap.shuffle)),
        "playQueue/SET_REPEAT_MODE" => one(C::SetRepeat(RepeatMode::from_tidal(
            num(payload).unwrap_or(0.0) as i64,
        ))),
        "playQueue/TOGGLE_REPEAT_MODE" => one(C::SetRepeat(match snap.repeat {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        })),
        "playQueue/MOVE_TO" | "playQueue/SET_CURRENT_INDEX" => {
            match num(payload).or_else(|| payload.get("index").and_then(num)) {
                Some(i) => one(C::MoveTo(i.max(0.0) as usize)),
                None => Unknown,
            }
        }
        "playQueue/ADD_NOW" => {
            let list = ids(&payload["mediaItemIds"]);
            let from = index("fromIndex")
                .unwrap_or(0)
                .min(list.len().saturating_sub(1));
            let mut cmds = vec![play_now(list, from)];
            cmds.extend(shuffle_flag(payload));
            Commands(cmds)
        }
        "playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE" => place(
            payload,
            ids(&payload["items"]),
            index("fromIndex").unwrap_or(0),
        ),
        "playQueue/ADD_TRACK_LIST_TO_PLAY_QUEUE"
        | "playQueue/FETCH_FIRST_PAGE_AND_ADD_TO_QUEUE"
        | "playQueue/FETCH_REST_OF_THE_TRACKS_AND_ADD_TO_QUEUE"
        | "playQueue/ADD_NOW_REST_OF_TRACK_LIST" => {
            let Some(list) = payload
                .get("trackListName")
                .and_then(Value::as_str)
                .and_then(|n| snap.track_lists.get(n))
            else {
                return Unknown;
            };
            let rest = matches!(
                kind,
                "playQueue/FETCH_REST_OF_THE_TRACKS_AND_ADD_TO_QUEUE"
                    | "playQueue/ADD_NOW_REST_OF_TRACK_LIST"
            );
            if rest {
                // What the first page already queued stays where it is.
                let queued: std::collections::HashSet<&str> =
                    snap.queue.iter().map(|e| e.id.as_str()).collect();
                let more: Vec<String> = list
                    .iter()
                    .filter(|id| !queued.contains(id.as_str()))
                    .cloned()
                    .collect();
                return if more.is_empty() {
                    Ignored
                } else {
                    one(C::AddToQueue(more))
                };
            }
            place(payload, list.to_vec(), index("fromIndex").unwrap_or(0))
        }
        "playQueue/ADD_NEXT" => one(C::PlayNext(ids(&payload["mediaItemIds"]))),
        "playQueue/ADD_LAST" => one(C::AddToQueue(ids(&payload["mediaItemIds"]))),
        "playQueue/ADD_MEDIA_ITEMS_TO_QUEUE" => {
            let list = ids(&payload["mediaItemIds"]);
            if payload.get("position").and_then(Value::as_str).is_some() {
                place(payload, list, index("fromIndex").unwrap_or(0))
            } else if list.is_empty() {
                Ignored
            } else {
                let mut cmds = vec![C::AddToQueue(list)];
                cmds.extend(shuffle_flag(payload));
                Commands(cmds)
            }
        }
        "playQueue/ADD_AT_INDEX" => one(C::AddAt {
            ids: ids(&payload["mediaItemIds"]),
            index: index("index").unwrap_or(0),
        }),
        "playQueue/REMOVE_AT_INDEX" => match index("index") {
            Some(i) => one(C::RemoveAt(i)),
            None => Unknown,
        },
        "playQueue/REMOVE_ELEMENT" => {
            let uid = payload
                .get("uid")
                .and_then(Value::as_str)
                .unwrap_or_default();
            // The app finds the row by uid when it applies this, so several
            // removals in one tick cannot shift each other's indexes.
            if uid.is_empty() {
                Ignored
            } else {
                one(C::RemoveUid(uid.to_string()))
            }
        }
        "playQueue/MOVE_TRACK" => match (index("fromIndex"), index("toIndex")) {
            (Some(from), Some(to)) => one(C::MoveTrack { from, to }),
            _ => Unknown,
        },
        "playQueue/CLEAR_QUEUE" | "playQueue/CLEAR_ACTIVE_ITEMS" => one(C::ClearQueue),
        "search/SEARCH_COMMIT" => {
            let phrase = payload
                .as_str()
                .or_else(|| payload.get("searchPhrase").and_then(Value::as_str))
                .or_else(|| payload.get("query").and_then(Value::as_str))
                .map(str::trim)
                .unwrap_or_default();
            if phrase.is_empty() {
                Ignored
            } else {
                one(C::Search(phrase.to_string()))
            }
        }
        // TIDAL's answers a plugin edited the titles of: what the reducer
        // stores is the (mutated) payload, so the songs show those titles.
        "search/SEARCH_RESULT_SUCCESS"
        | "content/LOAD_SINGLE_MEDIA_ITEM_SUCCESS"
        | "content/LOAD_ALL_ALBUM_MEDIA_ITEMS_SUCCESS"
        | "content/LOAD_ALL_ALBUM_MEDIA_ITEMS_WITH_CREDITS_SUCCESS"
        | "content/LOAD_PLAYLIST_SUGGESTED_MEDIA_ITEMS_SUCCESS"
        | "content/LOAD_SUGGESTIONS_SUCCESS" => {
            let titles = payload_titles(payload);
            if titles.is_empty() {
                Ignored
            } else {
                one(C::RetitleTracks(titles))
            }
        }
        "router/PUSH" | "router/REPLACE" => {
            let path = payload
                .as_str()
                .or_else(|| payload.get("pathname").and_then(Value::as_str))
                .or_else(|| payload.get("path").and_then(Value::as_str));
            // `Page.open()` of a plugin's page pushes TIDAL's not-found
            // route with the page's name as the search.
            let search = payload
                .get("search")
                .and_then(Value::as_str)
                .map(|s| s.trim_start_matches('?'))
                .filter(|s| !s.is_empty());
            match (path, search) {
                (Some("/not-found"), Some(name)) => one(C::Navigate(format!("/not-found?{name}"))),
                (Some(p), _) if p.starts_with('/') => one(C::Navigate(p.to_string())),
                _ => Ignored,
            }
        }
        // `player.activeDeviceMode`: what @vmohammad/quickExclusiveMode's
        // button switches. In TIDAL that is the exclusive output; here it is
        // the Bit-perfect setting, where the platform has one.
        "player/SET_DEVICE_MODE" => {
            let mode = payload.as_str().or_else(|| payload["mode"].as_str());
            match (mode, snap.exclusive_mode) {
                (Some("exclusive" | "shared"), None) => Bookkeeping(EXCLUSIVE_UNSUPPORTED),
                (Some("exclusive"), Some(_)) => one(C::SetExclusiveMode(true)),
                (Some("shared"), Some(_)) => one(C::SetExclusiveMode(false)),
                _ => Ignored,
            }
        }
        // The now-playing view's tab (TIDAL's header switches it so; a
        // plugin switching it refreshes what TIDAL draws there).
        "settings/SET_NOW_PLAYING_ACTIVE_VIEW" => {
            one(C::SetNowPlayingView(payload.as_str().map(str::to_string)))
        }
        "view/REQUEST_FULLSCREEN" => one(C::SetFullscreen(true)),
        "view/EXIT_FULLSCREEN" => one(C::SetFullscreen(false)),
        "view/TOGGLE_PLAY_QUEUE_VISIBILITY" => one(C::ToggleQueue),
        "view/TOGGLE_NOW_PLAYING_FULLSCREEN" => one(C::ToggleNowPlayingFullscreen),
        "contextMenu/CLOSE" => one(C::CloseContextMenu),
        "player/SET_FORCE_VOLUME" => {
            match payload
                .get("on")
                .and_then(Value::as_bool)
                .or_else(|| payload.as_bool())
                .or_else(|| payload.get("enabled").and_then(Value::as_bool))
            {
                Some(on) => one(C::SetForceVolume(on)),
                None => Ignored,
            }
        }
        "settings/TOGGLE_AUTOPLAY" | "settings/SET_AUTOPLAY" => {
            match payload
                .as_bool()
                .or_else(|| payload.get("isEnabled").and_then(Value::as_bool))
                .or_else(|| payload.get("enabled").and_then(Value::as_bool))
                .or_else(|| payload.get("autoPlay").and_then(Value::as_bool))
            {
                Some(on) => one(C::SetAutoplay(on)),
                None => Ignored,
            }
        }
        "settings/TOGGLE_NORMALIZATION" | "settings/SET_AUDIO_NORMALIZATION" => {
            match payload
                .as_bool()
                .or_else(|| payload.get("isEnabled").and_then(Value::as_bool))
                .or_else(|| payload.get("enabled").and_then(Value::as_bool))
                .or_else(|| payload.as_str().map(|s| !s.eq_ignore_ascii_case("NONE")))
                .or_else(|| {
                    payload
                        .get("audioNormalization")
                        .and_then(Value::as_str)
                        .map(|s| !s.eq_ignore_ascii_case("NONE"))
                }) {
                Some(on) => one(C::SetNormalization(on)),
                None => Ignored,
            }
        }
        "settings/SET_EXPLICIT_CONTENT_TOGGLE" => {
            match payload
                .as_bool()
                .or_else(|| payload.get("isEnabled").and_then(Value::as_bool))
                .or_else(|| payload.get("enabled").and_then(Value::as_bool))
                .or_else(|| payload.get("explicitContent").and_then(Value::as_bool))
            {
                Some(on) => one(C::SetExplicit(on)),
                None => Ignored,
            }
        }
        "playQueue/RESET" => {
            let elements: Vec<String> = payload["elements"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|e| ids(&json!([e["mediaItemId"]])).pop())
                        .collect()
                })
                .unwrap_or_default();
            let current: Vec<String> = snap.queue.iter().map(|e| e.id.clone()).collect();
            let mut cmds = Vec::new();
            let playing = snap
                .current_index
                .and_then(|i| snap.queue.get(i))
                .map(|e| e.id.as_str());
            let at = index("currentIndex");
            if elements != current {
                if let (Some(playing), Some(at)) = (playing, at)
                    && elements.get(at).map(String::as_str) == Some(playing)
                {
                    // Same length & same playing index: support arbitrary-index
                    // swaps and replacements without restarting playback.
                    if elements.len() == current.len() && Some(at) == snap.current_index {
                        let changed: Vec<usize> = (0..elements.len())
                            .filter(|&i| i != at && elements[i] != current[i])
                            .collect();
                        if !changed.is_empty() {
                            let contiguous_next = changed
                                .iter()
                                .enumerate()
                                .all(|(k, &idx)| idx == at + 1 + k);
                            if contiguous_next {
                                for &idx in &changed {
                                    cmds.push(C::RemoveUid(snap.queue[idx].uid.clone()));
                                }
                                cmds.push(C::PlayNext(
                                    changed.iter().map(|&idx| elements[idx].clone()).collect(),
                                ));
                            } else {
                                for &idx in &changed {
                                    cmds.push(C::RemoveUid(snap.queue[idx].uid.clone()));
                                    cmds.push(C::AddAt {
                                        ids: vec![elements[idx].clone()],
                                        index: idx,
                                    });
                                }
                            }
                            return Commands(cmds);
                        }
                    }
                    // The playing track stays: change what comes after it
                    // (a better version swapped in for the next one) without
                    // restarting anything.
                    let old_up = snap.current_index.map_or(0, |i| i + 1);
                    let mut left: std::collections::HashMap<&str, usize> =
                        std::collections::HashMap::new();
                    for id in &elements[at + 1..] {
                        *left.entry(id.as_str()).or_default() += 1;
                    }
                    for e in snap.queue.iter().skip(old_up) {
                        match left.get_mut(e.id.as_str()) {
                            Some(n) if *n > 0 => *n -= 1,
                            _ => cmds.push(C::RemoveUid(e.uid.clone())),
                        }
                    }
                    let mut have: std::collections::HashMap<&str, usize> =
                        std::collections::HashMap::new();
                    for e in snap.queue.iter().skip(old_up) {
                        *have.entry(e.id.as_str()).or_default() += 1;
                    }
                    let mut added = Vec::new();
                    for id in &elements[at + 1..] {
                        match have.get_mut(id.as_str()) {
                            Some(n) if *n > 0 => *n -= 1,
                            _ => added.push(id.clone()),
                        }
                    }
                    if !added.is_empty() {
                        cmds.push(C::PlayNext(added));
                    }
                    return if cmds.is_empty() {
                        Ignored
                    } else {
                        Commands(cmds)
                    };
                }
                cmds.push(C::PlayNow(elements));
            }
            if let Some(i) = at
                && Some(i) != snap.current_index
            {
                cmds.push(C::MoveTo(i));
            }
            if let Some(r) = payload.get("repeatMode").and_then(num) {
                let r = RepeatMode::from_tidal(r as i64);
                if r != snap.repeat {
                    cmds.push(C::SetRepeat(r));
                }
            }
            if let Some(s) = payload.get("shuffleModeEnabled").and_then(Value::as_bool)
                && s != snap.shuffle
            {
                cmds.push(C::SetShuffle(s));
            }
            if cmds.is_empty() {
                Ignored
            } else {
                Commands(cmds)
            }
        }
        "content/ADD_MEDIA_ITEM_IDS_TO_FAVORITES" => one(C::AddFavorites {
            kind: "track".into(),
            ids: ids(&payload["mediaItemIds"]),
        }),
        "content/REMOVE_MEDIA_ITEM_IDS_FROM_FAVORITES" => one(C::RemoveFavorites {
            kind: "track".into(),
            ids: ids(&payload["mediaItemIds"]),
        }),
        // TIDAL's saga (`handleFavoriteMultiple`): every item becomes a
        // favourite when that is forced or any of them is not one yet,
        // otherwise every item stops being one; each keeps its own kind.
        "content/TOGGLE_FAVORITE_ITEMS" => {
            let items: Vec<(String, String)> = payload["items"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|it| {
                            let id = ids(&json!([it]))
                                .pop()
                                .or_else(|| ids(&json!([it["item"]])).pop())?;
                            let kind = it["itemType"]
                                .as_str()
                                .or_else(|| it["type"].as_str())
                                .unwrap_or("track")
                                .to_ascii_lowercase();
                            Some((kind, id))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if items.is_empty() {
                return Ignored;
            }
            let held = |kind: &str, id: &str| match kind {
                "track" => snap.favorite_tracks.iter().any(|f| f == id),
                "album" => snap.favorite_albums.iter().any(|f| f == id),
                "artist" => snap.favorite_artists.iter().any(|f| f == id),
                "playlist" => snap.favorite_playlists.iter().any(|f| f == id),
                "video" => snap
                    .track_lists
                    .get(FAVORITE_VIDEOS_LIST_KEY)
                    .is_some_and(|v| v.iter().any(|f| f == id)),
                _ => false,
            };
            let add = payload["forceFavorite"].as_bool() == Some(true)
                || items.iter().any(|(kind, id)| !held(kind, id));
            let mut kinds: Vec<(String, Vec<String>)> = Vec::new();
            for (kind, id) in items {
                match kinds.iter_mut().find(|(k, _)| *k == kind) {
                    Some((_, list)) => list.push(id),
                    None => kinds.push((kind, vec![id])),
                }
            }
            Commands(
                kinds
                    .into_iter()
                    .map(|(kind, ids)| {
                        if add {
                            C::AddFavorites { kind, ids }
                        } else {
                            C::RemoveFavorites { kind, ids }
                        }
                    })
                    .collect(),
            )
        }
        // What a plugin that changed the favourites through TIDAL's API
        // dispatches so that TIDAL reads them again.
        "content/LOAD_FAVORITE_TRACKS" => one(C::ReloadFavorites { all: false }),
        "content/LOAD_ALL_FAVORITES" => one(C::ReloadFavorites { all: true }),
        // TIDAL reads the playlist's header again (`content/LOAD_PLAYLIST`),
        // or its rows from the top (`content/LOAD_LIST_ITEMS_PAGE` of
        // `playlists/<uuid>` with `reset`), as plugins ask after changing
        // it through TIDAL's API.
        // The account's playlists and folders read again, as a plugin that
        // created a playlist through TIDAL's API asks for the sidebar's.
        "content/LOAD_CREATED_PLAYLISTS" | "folders/LOAD_FOLDER_ITEMS" => one(C::ReloadPlaylists),
        // A plugin removed rows through TIDAL's API and tells TIDAL's
        // reducer, which drops them from the list: the playlist is read
        // again, and the rows follow as it changed.
        "content/REMOVE_MEDIA_ITEMS_FROM_PLAYLIST_SUCCESS" => {
            match payload.get("playlistUUID").and_then(Value::as_str) {
                Some(uuid) if !uuid.is_empty() => one(C::ReloadPlaylist {
                    uuid: uuid.to_string(),
                    rows: false,
                }),
                _ => Ignored,
            }
        }
        "content/LOAD_PLAYLIST" => match payload.get("playlistUUID").and_then(Value::as_str) {
            Some(uuid) if !uuid.is_empty() => one(C::ReloadPlaylist {
                uuid: uuid.to_string(),
                rows: false,
            }),
            _ => Ignored,
        },
        "content/LOAD_LIST_ITEMS_PAGE"
            if payload.get("reset").and_then(Value::as_bool) == Some(true) =>
        {
            match payload
                .get("listName")
                .and_then(Value::as_str)
                .and_then(|name| name.strip_prefix("playlists/"))
            {
                Some(uuid) if !uuid.is_empty() && !uuid.contains('/') => one(C::ReloadPlaylist {
                    uuid: uuid.to_string(),
                    rows: true,
                }),
                _ => bookkeeping(kind).map_or(Unknown, Bookkeeping),
            }
        }
        "content/LAZY_LOAD_MEDIA_ITEMS_SUCCESS" => {
            let tracks = payload_plugin_tracks(payload);
            if tracks.is_empty() {
                Ignored
            } else {
                one(C::RegisterPluginTracks(tracks))
            }
        }
        "content/ADD_MEDIA_ITEMS_TO_PLAYLIST" => {
            match payload.get("playlistUUID").and_then(Value::as_str) {
                Some(p) => one(C::AddToPlaylist {
                    playlist: p.to_string(),
                    ids: ids(&payload["mediaItemIdsToAdd"]),
                }),
                None => Unknown,
            }
        }
        "content/REMOVE_MEDIA_ITEMS_FROM_PLAYLIST" => {
            let playlist = payload
                .get("playlistUUID")
                .or_else(|| payload.get("playlistId"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if playlist.is_empty() {
                return Ignored;
            }
            let indices: Vec<u32> = payload
                .get("removeIndices")
                .or_else(|| payload.get("indices"))
                .or_else(|| payload.get("itemIndices"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| num(v).filter(|n| n.is_finite() && *n >= 0.0))
                        .filter_map(|n| u32::try_from(n.trunc() as u64).ok())
                        .collect()
                })
                .unwrap_or_default();
            let mut item_ids = ids(payload
                .get("mediaItemIds")
                .or_else(|| payload.get("mediaItemIdsToRemove"))
                .or_else(|| payload.get("ids"))
                .unwrap_or(&Value::Null));
            if item_ids.is_empty() {
                item_ids = ids(&json!([payload["mediaItemId"]]));
            }
            if indices.is_empty() && item_ids.is_empty() {
                Ignored
            } else {
                one(C::RemoveFromPlaylist {
                    playlist: playlist.to_string(),
                    indices,
                    ids: item_ids,
                })
            }
        }
        "player/PRELOAD_NEXT_ITEM" => one(C::PreloadNext),
        "player/PRELOAD_ITEM" => {
            let id = ids(&json!([payload
                .get("productId")
                .or_else(|| payload.get("mediaProduct").and_then(|m| m.get("productId")))
                .or_else(|| payload.get("mediaItemId"))
                .or_else(|| payload.get("id"))]))
            .into_iter()
            .next();
            let kind = payload
                .get("productType")
                .or_else(|| {
                    payload
                        .get("mediaProduct")
                        .and_then(|m| m.get("productType"))
                })
                .and_then(Value::as_str)
                .unwrap_or("track")
                .to_string();
            match id {
                Some(id) if !id.is_empty() => one(C::PreloadItem { id, kind }),
                _ => Ignored,
            }
        }
        // Handled locally in core.js (async track radio lookup and playQueue source metadata).
        "mix/LOAD_TRACK_MIX_ID" | "playQueue/SET_SOURCE_PROPERTIES" => Commands(Vec::new()),
        "message/MESSAGE_INFO" | "message/MESSAGE_WARN" | "message/MESSAGE_ERROR" => {
            let level = match kind {
                "message/MESSAGE_WARN" => NotifyLevel::Warn,
                "message/MESSAGE_ERROR" => NotifyLevel::Error,
                _ => NotifyLevel::Info,
            };
            let msg = payload
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| payload.to_string());
            Notify(level, msg)
        }
        // Fullscreen, minimize and the rest of the window's own actions.
        "view/ENTER_NATIVE_FULLSCREEN" => one(C::SetFullscreen(true)),
        "view/LEAVE_NATIVE_FULLSCREEN" => one(C::SetFullscreen(false)),
        "view/MINIMIZE" => one(C::Minimize),
        "modal/CLOSE" => one(C::CloseModal),
        "contextMenu/OPEN_MEDIA_ITEM" => {
            let id = ids(&json!([payload["id"]]))
                .pop()
                .or_else(|| ids(&json!([payload["mediaItemId"]])).pop());
            match id {
                Some(id) if !id.is_empty() => {
                    let (x, y) = match payload.get("position") {
                        Some(Value::Array(pos)) => (
                            pos.first().and_then(num).unwrap_or(0.0) as f32,
                            pos.get(1).and_then(num).unwrap_or(0.0) as f32,
                        ),
                        Some(Value::Object(pos)) => (
                            pos.get("x").and_then(num).unwrap_or(0.0) as f32,
                            pos.get("y").and_then(num).unwrap_or(0.0) as f32,
                        ),
                        _ => (0.0, 0.0),
                    };
                    one(C::OpenMediaItemMenu { id, x, y })
                }
                _ => Ignored,
            }
        }
        // Play a song by id.
        "content/FETCH_AND_PLAY_MEDIA_ITEM" => {
            let list = ids(&json!([payload["mediaItemId"]]));
            let list = if list.is_empty() {
                ids(&json!([payload["itemId"]]))
            } else {
                list
            };
            if list.is_empty() {
                Unknown
            } else {
                one(C::PlayNow(list))
            }
        }
        other => match bookkeeping(other) {
            Some(why) => Bookkeeping(why),
            None => Unknown,
        },
    }
}

/// Every action type TIDAL's desktop app has (`action-types.txt`).
pub fn is_tidal_action(kind: &str) -> bool {
    use std::collections::HashSet;
    use std::sync::OnceLock;
    static TYPES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    TYPES
        .get_or_init(|| include_str!("action-types.txt").lines().collect())
        .contains(kind)
}

/// Why a TIDAL action that has no effect in Tidalfast has none, for the
/// plugin's log: `None` for a name TIDAL does not have. Every type in
/// `action-types.txt` either acts (see [`action_outcome`]) or has a reason
/// here, so a dispatch is never silently dropped.
pub fn bookkeeping(kind: &str) -> Option<&'static str> {
    let (ns, name) = kind.split_once('/').unwrap_or(("", kind));
    let known = is_tidal_action(kind)
        // Names of the former catch-all that TIDAL's list does not carry.
        || kind == "NOOP"
        || matches!(
            ns,
            "contextMenu"
                | "message"
                | "page"
                | "router"
                | "lastFm"
                | "featureFlags"
                | "activePlayer"
                | "modal"
                | "search"
                | "sortOrders"
                | "settings"
                | "player"
                | "view"
                | "locale"
        );
    if !known {
        return None;
    }
    // A reply to a request, or TIDAL's own loading of content.
    if name.ends_with("_SUCCESS")
        || name.ends_with("_FAIL")
        || name.ends_with("_MODIFIED")
        || name.starts_with("LOAD_")
        || name.starts_with("LAZY_LOAD_")
        || name.starts_with("RECEIVED_")
    {
        return Some(
            "TIDAL's own loading of content, or its reply; Tidalfast loads content itself",
        );
    }
    Some(match ns {
        "route" => {
            "a step of TIDAL's page loading; Tidalfast draws its own pages (router/PUSH opens one)"
        }
        "tidalApi" | "tidalPublicApi" | "tidalOpenPlatformApi" | "__rtkq" | "etag" => {
            "TIDAL's web app request cache; there is none in Tidalfast"
        }
        "eventTracking" | "experimentationPlatform" | "accumulatedPlaybackTime" => {
            "analytics; Tidalfast sends none"
        }
        "remotePlayback" | "cloudQueue" | "chromeCast" | "network" => {
            "TIDAL Connect, casting and TIDAL's own sync are not part of Tidalfast"
        }
        "user" | "userProfiles" | "session" | "auth" | "launchHandler" => {
            "the signed-in account and session belong to the app; a plugin cannot change them"
        }
        "settings" => "Tidalfast's settings belong to the user; a plugin cannot change them",
        "folders" => {
            "changing playlist folders is not translated; the playlists API through fetch asks the user first"
        }
        "content" => {
            "changing playlists or TIDAL's list state from an action is not translated; the playlists API through fetch asks the user first"
        }
        "playQueue"
        | "playbackControls"
        | "playbackControlsActions"
        | "player"
        | "activePlayer"
        | "favorites" => {
            "state the host owns (queue, player, favourites); it is read from the playback state, not set by an action"
        }
        "search" => "TIDAL's search page state; search/SEARCH_COMMIT runs a search",
        "contextMenu" | "message" | "page" | "router" => {
            "the host drives menus, messages and pages itself"
        }
        _ => {
            "TIDAL web UI state (dialogs, lists, prompts, flags); Tidalfast draws its own interface"
        }
    })
}

/// (id, title) of every track a TIDAL answer carries: `tracks.items` of a
/// search, a `mediaItem` / `mediaItems` entry (`{ type, item }`), or plain
/// track objects in `items`.
fn payload_titles(payload: &Value) -> Vec<(String, String)> {
    fn track(v: &Value, out: &mut Vec<(String, String)>) {
        let v = match v.get("item") {
            Some(inner)
                if v.get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t == "track") =>
            {
                inner
            }
            _ => v,
        };
        let id = match v.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => return,
        };
        if let Some(title) = v.get("title").and_then(Value::as_str) {
            out.push((id, title.to_string()));
        }
    }
    let mut out = Vec::new();
    for list in [
        payload.pointer("/tracks/items"),
        payload.get("mediaItems"),
        payload.get("items"),
    ]
    .into_iter()
    .flatten()
    {
        match list {
            Value::Array(a) => a.iter().for_each(|v| track(v, &mut out)),
            Value::Object(o) => o.values().for_each(|v| track(v, &mut out)),
            _ => {}
        }
    }
    if let Some(item) = payload.get("mediaItem") {
        track(item, &mut out);
    }
    if let Some(hit) = payload.get("topHits")
        && hit.get("type").and_then(Value::as_str) == Some("TRACKS")
        && let Some(value) = hit.get("value")
    {
        track(value, &mut out);
    }
    out
}

/// Virtual/local track entries carried by `content/LAZY_LOAD_MEDIA_ITEMS_SUCCESS`.
fn payload_plugin_tracks(payload: &Value) -> Vec<PluginTrack> {
    fn parse_one(raw: &Value, out: &mut Vec<PluginTrack>) {
        if raw
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t.eq_ignore_ascii_case("video"))
        {
            return;
        }
        let v = match raw.get("item") {
            Some(inner) if inner.is_object() => inner,
            _ => raw,
        };
        let id = match v.get("id") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => return,
        };
        let title = v
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut artists: Vec<String> = v
            .get("artists")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if artists.is_empty()
            && let Some(name) = v.pointer("/artist/name").and_then(Value::as_str)
            && !name.is_empty()
        {
            artists.push(name.to_string());
        }
        let album_obj = v.get("album");
        let album = album_obj
            .and_then(|a| a.get("title"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let cover_url = album_obj.and_then(|a| {
            a.get("_coverUrl")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    let c = a.get("cover").and_then(Value::as_str)?;
                    if c.starts_with("http://")
                        || c.starts_with("https://")
                        || c.starts_with("data:")
                    {
                        Some(c.to_string())
                    } else if c.len() == 36 && c.contains('-') {
                        Some(format!(
                            "https://resources.tidal.com/images/{}/640x640.jpg",
                            c.replace('-', "/")
                        ))
                    } else {
                        None
                    }
                })
        });
        let duration_ms = v
            .get("durationMs")
            .and_then(num)
            .map(|ms| ms.max(0.0) as u32)
            .or_else(|| {
                v.get("duration")
                    .and_then(num)
                    .map(|secs| (secs.max(0.0) * 1000.0).round() as u32)
            })
            .unwrap_or(0);
        out.push(PluginTrack {
            id,
            plugin: String::new(),
            title,
            artists,
            album,
            duration_ms,
            cover_url,
            track_number: v
                .get("trackNumber")
                .and_then(num)
                .map(|n| n.max(0.0) as u32)
                .unwrap_or(0),
            disc_number: v
                .get("volumeNumber")
                .and_then(num)
                .map(|n| n.max(0.0) as u32)
                .unwrap_or(0),
            explicit: v.get("explicit").and_then(Value::as_bool).unwrap_or(false),
            audio_quality: v
                .get("audioQuality")
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }
    let mut out = Vec::new();
    match payload {
        Value::Array(arr) => arr.iter().for_each(|v| parse_one(v, &mut out)),
        Value::Object(_) => {
            for list in [payload.get("mediaItems"), payload.get("items")]
                .into_iter()
                .flatten()
            {
                match list {
                    Value::Array(arr) => arr.iter().for_each(|v| parse_one(v, &mut out)),
                    Value::Object(map) => map.values().for_each(|v| parse_one(v, &mut out)),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

fn id_value(s: &str) -> Value {
    s.parse::<i64>()
        .map(Value::from)
        .unwrap_or_else(|_| Value::from(s))
}

fn quality_or_default(snap: &PlaybackSnapshot) -> &str {
    snap.audio_quality.as_deref().unwrap_or("LOSSLESS")
}

/// Monotonic session counter so Repeat One / replays get fresh `playbackSessionId`
/// values while repeated `getState()` reads for the active track stay stable.
static PLAYBACK_SESSION_SEQ: AtomicU64 = AtomicU64::new(0);
static PLAYBACK_SESSIONS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();

fn playback_sessions() -> &'static Mutex<HashMap<String, u64>> {
    PLAYBACK_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_playback_session_id(id: &str) -> String {
    let seq = PLAYBACK_SESSION_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let mut map = playback_sessions()
        .lock()
        .unwrap_or_else(|l| l.into_inner());
    if map.len() >= 64 && !map.contains_key(id) {
        map.clear();
    }
    map.insert(id.to_string(), seq);
    format!("tidalfast-{id}-{seq}")
}

fn current_playback_session_id(id: &str) -> String {
    let mut map = playback_sessions()
        .lock()
        .unwrap_or_else(|l| l.into_inner());
    let seq = if let Some(&seq) = map.get(id) {
        seq
    } else {
        let seq = PLAYBACK_SESSION_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        if map.len() >= 64 {
            map.clear();
        }
        map.insert(id.to_string(), seq);
        seq
    };
    format!("tidalfast-{id}-{seq}")
}

fn product_type_for(snap: &PlaybackSnapshot, id: Option<&str>) -> &'static str {
    let entry = snap
        .current_index
        .and_then(|i| snap.queue.get(i))
        .filter(|e| id.is_none() || Some(e.id.as_str()) == id)
        .or_else(|| id.and_then(|wanted| snap.queue.iter().find(|e| e.id == wanted)));
    if entry.is_some_and(|e| e.kind.eq_ignore_ascii_case("video")) {
        "video"
    } else {
        "track"
    }
}

fn playback_context_with_session(
    snap: &PlaybackSnapshot,
    id: Option<&str>,
    session_id: Option<String>,
) -> Value {
    let id = id.map(str::to_string).or_else(|| {
        snap.current_index
            .and_then(|i| snap.queue.get(i))
            .map(|e| e.id.clone())
    });
    let product_type = product_type_for(snap, id.as_deref());
    let session = session_id.or_else(|| id.as_deref().map(current_playback_session_id));
    json!({
        "actualProductId": id,
        "actualAudioMode": "STEREO",
        "actualAudioQuality": quality_or_default(snap),
        "actualAssetPresentation": "FULL",
        "actualDuration": snap.duration,
        "actualStreamType": null,
        "actualVideoQuality": if product_type == "video" { json!("HIGH") } else { Value::Null },
        "assetPosition": snap.position,
        "bitDepth": snap.bit_depth,
        "sampleRate": snap.sample_rate,
        "codec": snap.codec,
        "bitrate": snap.bitrate,
        "playbackSessionId": session,
    })
}

/// `playbackControls.playbackContext` for the current track.
pub fn playback_context(snap: &PlaybackSnapshot, id: Option<&str>) -> Value {
    playback_context_with_session(snap, id, None)
}

fn source_type(snap: &PlaybackSnapshot) -> String {
    snap.source
        .as_ref()
        .map(|s| s.kind.clone())
        .unwrap_or_default()
}

/// The store's large parts: the queue's rows (`playQueue.elements`), the
/// songs (`content.mediaItems`), the favourites and the loaded lists
/// (`content.trackLists`). A read of the state leaves out each one the
/// reader already has ([`StateParts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Queue,
    Songs,
    Favorites,
    Lists,
}

impl Part {
    const ALL: [Part; 4] = [Part::Queue, Part::Songs, Part::Favorites, Part::Lists];

    fn name(self) -> &'static str {
        match self {
            Part::Queue => "queue",
            Part::Songs => "songs",
            Part::Favorites => "favorites",
            Part::Lists => "lists",
        }
    }
}

/// What each large part of the state was made of when it was last given
/// out, and its tag: a number that changes whenever what the part says
/// may have changed. The parts' own `Arc`s are kept, so a pointer is never
/// taken for another's while its tag stands. With 2,000 songs queued and a
/// 2,000-song playlist open, every read of the store (Total Play Time's,
/// once a second) built, copied, parsed and compared about 4 MB of JSON.
#[derive(Default)]
pub struct StateParts {
    next: u64,
    queue: Option<(QueuePart, u64)>,
    songs: Option<(SongsPart, u64)>,
    favorites: Option<(FavoritesPart, u64)>,
    lists: Option<(ListsPart, u64)>,
    /// Currently playing `(id, kind, item)` tracked separately from `songs` so
    /// switching tracks within an unchanged `known_items` map sends only the
    /// single playing track delta instead of re-serializing all `known_items`.
    playing: Option<CachedPlaying>,
    /// Last observed `(current_id, position_bits, playback_state)` and the
    /// UNIX-epoch ms timestamp when it changed. Keeping this stable across
    /// reads between position updates preserves Redux object identity and
    /// gives plugins an honest clock anchor for interpolating playback time.
    time_sync: Option<(Option<String>, u64, super::host::PlaybackState, f64)>,
}

type PlayingItem = (String, String, Value);
type CachedPlaying = (Option<PlayingItem>, u64);

/// The queue's rows and the source each row names.
struct QueuePart(Arc<Vec<super::host::QueueEntry>>, Option<QueueSource>);
/// The cached songs map (`known_items`), tagged by pointer identity.
struct SongsPart(Arc<BTreeMap<String, Value>>);
/// Favourite tracks, albums, artists, playlists, and videos.
struct FavoritesPart([Arc<Vec<String>>; 3], Vec<String>, Option<Arc<Vec<String>>>);
/// The loaded lists' ids by name.
struct ListsPart(BTreeMap<String, Arc<Vec<String>>>);

impl StateParts {
    /// The tags of the parts as `snap` has them: `[queue, songs, favorites, lists, playing]`.
    fn tags(&mut self, snap: &PlaybackSnapshot) -> ([u64; 4], u64) {
        fn tag<K>(
            next: &mut u64,
            slot: &mut Option<(K, u64)>,
            key: K,
            same: impl Fn(&K, &K) -> bool,
        ) -> u64 {
            match slot {
                Some((k, t)) if same(k, &key) => *t,
                _ => {
                    *next += 1;
                    *slot = Some((key, *next));
                    *next
                }
            }
        }
        let queue = QueuePart(Arc::clone(&snap.queue), snap.source.clone());
        let songs = SongsPart(Arc::clone(&snap.known_items));
        let playing = playing_item(snap);
        let favorites = FavoritesPart(
            [
                Arc::clone(&snap.favorite_tracks),
                Arc::clone(&snap.favorite_albums),
                Arc::clone(&snap.favorite_artists),
            ],
            snap.favorite_playlists.clone(),
            snap.track_lists.get(FAVORITE_VIDEOS_LIST_KEY).cloned(),
        );
        let lists = ListsPart(
            snap.track_lists
                .iter()
                .filter(|(k, _)| k.as_str() != FAVORITE_VIDEOS_LIST_KEY)
                .map(|(k, v)| (k.clone(), Arc::clone(v)))
                .collect(),
        );
        let parts = [
            tag(&mut self.next, &mut self.queue, queue, |a, b| {
                Arc::ptr_eq(&a.0, &b.0) && a.1 == b.1
            }),
            tag(&mut self.next, &mut self.songs, songs, |a, b| {
                Arc::ptr_eq(&a.0, &b.0)
            }),
            tag(&mut self.next, &mut self.favorites, favorites, |a, b| {
                let same_videos = match (&a.2, &b.2) {
                    (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                    (None, None) => true,
                    _ => false,
                };
                a.0.iter().zip(&b.0).all(|(x, y)| Arc::ptr_eq(x, y)) && a.1 == b.1 && same_videos
            }),
            tag(&mut self.next, &mut self.lists, lists, |a, b| {
                a.0.len() == b.0.len()
                    && a.0
                        .iter()
                        .zip(&b.0)
                        .all(|((n, x), (m, y))| n == m && Arc::ptr_eq(x, y))
            }),
        ];
        let playing_tag = tag(&mut self.next, &mut self.playing, playing, |a, b| a == b);
        (parts, playing_tag)
    }

    fn time_sync_ms(&mut self, snap: &PlaybackSnapshot) -> f64 {
        let current_id = snap
            .current_index
            .and_then(|i| snap.queue.get(i))
            .map(|e| e.id.as_str());
        let pos_bits = snap.position.to_bits();
        if let Some((ref id, bits, state, ts)) = self.time_sync
            && id.as_deref() == current_id
            && bits == pos_bits
            && state == snap.state
        {
            return ts;
        }
        let ts = now_unix_ms();
        self.time_sync = Some((current_id.map(str::to_string), pos_bits, snap.state, ts));
        ts
    }
}

fn now_unix_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}

/// The playing song's id, kind and JSON, as `content.mediaItems` holds it.
fn playing_item(snap: &PlaybackSnapshot) -> Option<(String, String, Value)> {
    let entry = snap.current_index.and_then(|i| snap.queue.get(i))?;
    let item = snap.current_item.clone()?;
    Some((entry.id.clone(), entry.kind.clone(), item))
}

/// The state for a read that already has the large parts tagged in `have`
/// (`{ "queue": 3, ... }`, as the last answer gave them): those are left
/// out, and the answer's `tidalfastParts` tags the parts as they are now.
pub fn redux_state_parts(snap: &PlaybackSnapshot, have: &Value, parts: &mut StateParts) -> Value {
    let (tags, playing_tag) = parts.tags(snap);
    let sync_ms = parts.time_sync_ms(snap);
    let held = |p: Part| {
        let i = Part::ALL.iter().position(|q| *q == p).unwrap_or(0);
        have.get(p.name()).and_then(Value::as_u64) == Some(tags[i])
    };
    let send_songs = !held(Part::Songs);
    let playing_held = have.get("playing").and_then(Value::as_u64) == Some(playing_tag);
    for (idx, p) in Part::ALL.iter().enumerate() {
        if !held(*p) {
            super::ui_stats::record_redux_part(idx);
        }
    }
    let mut state = redux_state_with(snap, sync_ms, |p| !held(p));
    if let Some(o) = state.as_object_mut() {
        if !send_songs
            && !playing_held
            && let Some((id, kind, item)) = playing_item(snap)
        {
            super::ui_stats::record_redux_current_delta();
            o.insert(
                "tidalfastCurrentMediaItem".into(),
                json!({ "id": id, "entry": { "item": item, "type": kind } }),
            );
        }
        let mut tag_map: serde_json::Map<String, Value> = Part::ALL
            .iter()
            .zip(tags)
            .map(|(p, t)| (p.name().to_string(), json!(t)))
            .collect();
        tag_map.insert("playing".into(), json!(playing_tag));
        o.insert("tidalfastParts".into(), Value::Object(tag_map));
    }
    state
}

/// The redux store slices plugins read (`playbackControls`, `playQueue`,
/// `favorites`, `session`, `user`, and the current item in `content`).
pub fn redux_state(snap: &PlaybackSnapshot) -> Value {
    redux_state_with(snap, now_unix_ms(), |_| true)
}

/// [`redux_state`] with only the large parts `include` keeps.
fn redux_state_with(
    snap: &PlaybackSnapshot,
    sync_ms: f64,
    include: impl Fn(Part) -> bool,
) -> Value {
    let current_id = snap
        .current_index
        .and_then(|i| snap.queue.get(i))
        .map(|e| e.id.clone());
    let elements: Option<Vec<Value>> = include(Part::Queue).then(|| {
        snap.queue
            .iter()
            // TIDAL's rows name a track by its number (`mediaItemId: 123`).
            .map(|e| json!({ "mediaItemId": id_value(&e.id), "uid": e.uid, "priority": "priority_none", "context": { "type": source_type(snap), "id": snap.source.as_ref().map(|s| s.id.clone()) } }))
            .collect()
    });
    let media_items = include(Part::Songs).then(|| {
        // Precompute video IDs once in O(Q) instead of scanning `snap.queue`
        // per `known_items` entry (O(M * Q)). Empty in audio-only queues.
        let mut video_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for e in snap.queue.iter() {
            if e.kind.eq_ignore_ascii_case("video") {
                video_ids.insert(e.id.as_str());
            }
        }
        let mut media_items = serde_json::Map::with_capacity(snap.known_items.len() + 1);
        if let Some((id, kind, item)) = playing_item(snap) {
            media_items.insert(id, json!({ "item": item, "type": kind }));
        }
        for (id, item) in snap.known_items.iter() {
            let kind = if !video_ids.is_empty() && video_ids.contains(id.as_str()) {
                "video"
            } else {
                "track"
            };
            media_items
                .entry(id.clone())
                .or_insert_with(|| json!({ "item": item, "type": kind }));
        }
        media_items
    });
    let track_lists = include(Part::Lists).then(|| {
        snap.track_lists
            .iter()
            .filter(|(name, _)| name.as_str() != FAVORITE_VIDEOS_LIST_KEY)
            .map(|(name, list)| {
                let items: Vec<Value> = list.iter().map(|s| id_value(s)).collect();
                (
                    name.clone(),
                    json!({ "items": items, "sorted": { "defaultSort": { "items": items } } }),
                )
            })
            .collect::<serde_json::Map<String, Value>>()
    });
    let src = snap.source.clone().unwrap_or_default();
    let user_id = snap.user_id.as_deref().map(|id| {
        id.parse::<u64>()
            .map_or_else(|_| Value::from(id), Value::from)
    });
    let mut state = json!({
        "playbackControls": {
            "playbackState": snap.state.as_tidal(),
            "desiredPlaybackState": snap.desired_state.as_tidal(),
            "latestCurrentTime": snap.position,
            "latestCurrentTimeSyncTimestamp": sync_ms,
            "volume": snap.volume,
            "volumeUnmute": 100,
            "muted": snap.muted,
            "prefilled": false,
            "startAt": 0,
            "mediaProduct": {
                "productId": current_id,
                "productType": product_type_for(snap, current_id.as_deref()),
                "referenceId": src.id,
                "sourceId": src.id,
                "sourceType": src.kind,
            },
            "playbackContext": playback_context(snap, current_id.as_deref()),
            // Not TIDAL's: whether the playing song's audio comes from a
            // plugin's `<audio>` (true) or that failed (false); media.js.
            "tidalfastReplacedAudio": snap.replaced_audio,
            "tidalfastReplaceEnded": snap.replace_ended,
            "tidalfastReplacedDuration": snap.replaced_duration,
        },
        "playQueue": {
            "currentIndex": snap.current_index.map(|i| i as i64).unwrap_or(-1),
            // Not TIDAL's: the rows after the playing one a plugin can remove
            // (null: all), so core.js shows only removals the app will do.
            "tidalfastRemovableRows": snap.removable_rows,
            "tidalfastClearableRows": snap.clearable_rows,
            "shuffleModeEnabled": snap.shuffle,
            "repeatMode": snap.repeat.as_tidal(),
            "sourceEntityId": src.id,
            "sourceEntityType": src.kind,
            "sourceName": src.name,
            "sourceTrackListName": src.name,
            "sourceUrl": src.url,
            "backupElements": [],
            "backupSource": [],
            "originalSource": [],
            "lastShuffleSeed": 0,
            "type": "",
            "uniqueIdCounter": snap.queue.len(),
        },
        // TIDAL keeps the account id as a number: plugins compare it with the
        // API's `creator.id` (multipleplaylists lists the user's own playlists).
        "session": { "countryCode": snap.country_code, "userId": user_id },
        // The account's email is never given to plugins: `email` is absent.
        // Avatar hashes it for a Gravatar address; with an empty string it
        // stored the address of a stranger's identicon (the empty email's
        // md5) and the next start put that picture in place of the
        // account's, where TIDAL's own account picture stays.
        // `profileName` is what the plugin template greets the user with
        // (`user.meta.profileName`); an account without a public name has an
        // empty one.
        "user": { "meta": { "id": user_id, "countryCode": snap.country_code, "profileName": snap.profile_name.clone().unwrap_or_default() } },
        "remotePlayback": { "isConnected": false },
    });
    let favorites = include(Part::Favorites).then(|| {
        json!({
            "tracks": snap.favorite_tracks.iter().map(|s| s.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::from(s.clone()))).collect::<Vec<_>>(),
            "albums": snap.favorite_albums.iter().map(|s| s.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::from(s.clone()))).collect::<Vec<_>>(),
            "artists": snap.favorite_artists.iter().map(|s| s.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::from(s.clone()))).collect::<Vec<_>>(),
            "playlists": snap.favorite_playlists,
            "mixes": [],
            "users": [],
            "videos": snap
                .track_lists
                .get(FAVORITE_VIDEOS_LIST_KEY)
                .map(|v| v.iter().map(|s| id_value(s)).collect::<Vec<_>>())
                .unwrap_or_default(),
        })
    });
    // The parts left out are absent (not `null`): the reader keeps its own.
    if let Some(o) = state.as_object_mut() {
        if let (Some(elements), Some(q)) = (
            elements,
            o.get_mut("playQueue").and_then(Value::as_object_mut),
        ) {
            q.insert("elements".into(), Value::Array(elements));
        }
        if let Some(favorites) = favorites {
            o.insert("favorites".into(), favorites);
        }
        let mut content = serde_json::Map::new();
        if let Some(media_items) = media_items {
            content.insert("mediaItems".into(), Value::Object(media_items));
        }
        if let Some(track_lists) = track_lists {
            content.insert("trackLists".into(), Value::Object(track_lists));
        }
        o.insert("content".into(), Value::Object(content));
    }
    state
}

/// The redux action an event becomes, `(type, payload)`. `None` for events
/// that are not actions ([`LunaEvent::OpenUrl`]).
pub fn event_action(event: &LunaEvent, snap: &PlaybackSnapshot) -> Option<(String, Value)> {
    let s = |t: &str| t.to_string();
    Some(match event {
        LunaEvent::TrackChanged { id } => {
            let src = snap.source.clone().unwrap_or_default();
            let product_type = product_type_for(snap, Some(id));
            let session_id = next_playback_session_id(id);
            (
                s("playbackControls/MEDIA_PRODUCT_TRANSITION"),
                json!({
                    "mediaProduct": { "productId": id, "productType": product_type, "referenceId": src.id, "sourceId": src.id, "sourceType": src.kind },
                    "playbackContext": playback_context_with_session(snap, Some(id), Some(session_id)),
                }),
            )
        }
        LunaEvent::Preload { id } => {
            let ref_id = snap
                .queue
                .iter()
                .skip(snap.current_index.map_or(0, |i| i + 1))
                .find(|e| e.id == *id)
                .or_else(|| snap.queue.iter().find(|e| e.id == *id))
                .map(|e| e.uid.as_str())
                .unwrap_or(id.as_str());
            (
                s("player/PRELOAD_ITEM"),
                json!({
                    "productId": id,
                    "productType": product_type_for(snap, Some(id)),
                    "referenceId": ref_id,
                }),
            )
        }
        LunaEvent::PlaybackState(st) => (
            s("playbackControls/SET_PLAYBACK_STATE"),
            json!(st.as_tidal()),
        ),
        LunaEvent::Seek(t) => (s("playbackControls/SEEK"), json!(t)),
        LunaEvent::Position(t) => (s("playbackControls/TIME_UPDATE"), json!(t)),
        LunaEvent::Volume(v) => (s("playbackControls/SET_VOLUME"), json!({ "volume": v })),
        LunaEvent::Repeat(r) => (s("playQueue/SET_REPEAT_MODE"), json!(r.as_tidal())),
        LunaEvent::Shuffle(on) => (
            s(if *on {
                "playQueue/ENABLE_SHUFFLE_MODE"
            } else {
                "playQueue/DISABLE_SHUFFLE_MODE"
            }),
            Value::Null,
        ),
        LunaEvent::QueueChanged => (
            s("playQueue/RESET"),
            redux_state_with(snap, 0.0, |p| p == Part::Queue)["playQueue"].take(),
        ),
        LunaEvent::FavoritesChanged => (
            s("favorites/SET_FAVORITE_IDS"),
            redux_state_with(snap, 0.0, |p| p == Part::Favorites)["favorites"].take(),
        ),
        LunaEvent::OpenUrl(_) => return None,
        LunaEvent::Action { kind, payload } => (kind.clone(), payload.clone()),
    })
}

#[cfg(test)]
mod parity_tests {
    use super::*;
    use crate::luna::host::QueueEntry;

    #[test]
    fn add_media_items_to_queue_honors_position_and_defaults_to_last() {
        let snap = PlaybackSnapshot::default();
        assert_eq!(
            action_outcome(
                "playQueue/ADD_MEDIA_ITEMS_TO_QUEUE",
                &json!({ "mediaItemIds": ["10", "20"], "position": "next" }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::PlayNext(vec!["10".into(), "20".into()])])
        );
        assert_eq!(
            action_outcome(
                "playQueue/ADD_MEDIA_ITEMS_TO_QUEUE",
                &json!({ "mediaItemIds": ["10", "20"], "position": "now", "fromIndex": 1 }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::PlayNowFrom {
                ids: vec!["10".into(), "20".into()],
                index: 1,
            }])
        );
        assert_eq!(
            action_outcome(
                "playQueue/ADD_MEDIA_ITEMS_TO_QUEUE",
                &json!({ "mediaItemIds": ["10"] }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::AddToQueue(vec!["10".into()])])
        );
    }

    #[test]
    fn set_mute_accepts_bool_or_object_fields() {
        let snap = PlaybackSnapshot::default();
        assert_eq!(
            action_outcome("playbackControls/SET_MUTE", &json!(false), &snap),
            ActionOutcome::Commands(vec![HostCommand::SetMuted(false)])
        );
        assert_eq!(
            action_outcome(
                "playbackControls/SET_MUTE",
                &json!({ "mute": false }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::SetMuted(false)])
        );
        assert_eq!(
            action_outcome(
                "playbackControls/SET_MUTE",
                &json!({ "muted": true }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::SetMuted(true)])
        );
    }

    #[test]
    fn video_product_type_and_favorite_videos_are_exposed_cleanly() {
        let mut snap = PlaybackSnapshot {
            queue: Arc::new(vec![QueueEntry {
                uid: "555:0".into(),
                id: "555".into(),
                kind: "video".into(),
            }]),
            current_index: Some(0),
            ..Default::default()
        };
        snap.track_lists.insert(
            FAVORITE_VIDEOS_LIST_KEY.into(),
            Arc::new(vec!["555".into(), "777".into()]),
        );
        let state = redux_state(&snap);
        assert_eq!(
            state["playbackControls"]["mediaProduct"]["productType"],
            "video"
        );
        assert_eq!(
            state["playbackControls"]["playbackContext"]["actualVideoQuality"],
            "HIGH"
        );
        assert_eq!(state["favorites"]["videos"], json!([555, 777]));
        assert!(
            state["content"]["trackLists"]
                .as_object()
                .is_some_and(|m| !m.contains_key(FAVORITE_VIDEOS_LIST_KEY)),
            "internal favorite videos key must not leak into content.trackLists"
        );
        let (_, payload) =
            event_action(&LunaEvent::TrackChanged { id: "555".into() }, &snap).unwrap();
        assert_eq!(payload["mediaProduct"]["productType"], "video");
        let (_, preload) = event_action(&LunaEvent::Preload { id: "555".into() }, &snap).unwrap();
        assert_eq!(preload["productType"], "video");
    }

    #[test]
    fn playback_session_id_increments_on_replay_and_stays_stable_within_session() {
        let snap = PlaybackSnapshot {
            queue: Arc::new(vec![QueueEntry {
                uid: "9001:0".into(),
                id: "9001".into(),
                kind: "track".into(),
            }]),
            current_index: Some(0),
            ..Default::default()
        };
        let (_, first_ev) =
            event_action(&LunaEvent::TrackChanged { id: "9001".into() }, &snap).unwrap();
        let s1 = first_ev["playbackContext"]["playbackSessionId"]
            .as_str()
            .unwrap()
            .to_string();
        let read1 = redux_state(&snap)["playbackControls"]["playbackContext"]["playbackSessionId"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(s1, read1, "getState must keep the active session id");
        let (_, replay_ev) =
            event_action(&LunaEvent::TrackChanged { id: "9001".into() }, &snap).unwrap();
        let s2 = replay_ev["playbackContext"]["playbackSessionId"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(
            s1, s2,
            "Repeat One / replay must get a fresh playbackSessionId"
        );
        assert!(EMITTED_ACTIONS.contains(&"playbackControls/ENDED"));
    }

    #[test]
    fn latest_current_time_sync_timestamp_stays_stable_until_playback_advances() {
        let mut parts = StateParts::default();
        let mut snap = PlaybackSnapshot {
            state: super::super::host::PlaybackState::Playing,
            position: 12.5,
            queue: Arc::new(vec![QueueEntry {
                uid: "42:0".into(),
                id: "42".into(),
                kind: "track".into(),
            }]),
            current_index: Some(0),
            ..Default::default()
        };
        let have = json!({});
        let s1 = redux_state_parts(&snap, &have, &mut parts);
        let ts1 = s1["playbackControls"]["latestCurrentTimeSyncTimestamp"]
            .as_f64()
            .unwrap();
        assert!(ts1 > 0.0);
        std::thread::sleep(std::time::Duration::from_millis(15));
        let s2 = redux_state_parts(&snap, &have, &mut parts);
        let ts2 = s2["playbackControls"]["latestCurrentTimeSyncTimestamp"]
            .as_f64()
            .unwrap();
        assert_eq!(
            ts1, ts2,
            "sync timestamp must stay stable when track, position, and state are unchanged"
        );
        snap.position = 13.0;
        let s3 = redux_state_parts(&snap, &have, &mut parts);
        let ts3 = s3["playbackControls"]["latestCurrentTimeSyncTimestamp"]
            .as_f64()
            .unwrap();
        assert!(
            ts3 >= ts1 + 10.0,
            "sync timestamp must refresh when position advances: ts1={ts1} ts3={ts3}"
        );
    }

    #[test]
    fn changing_current_item_reuses_songs_part_and_sends_single_delta() {
        let mut parts = StateParts::default();
        let known = Arc::new(BTreeMap::from([
            ("1".into(), json!({ "id": 1, "title": "One" })),
            ("2".into(), json!({ "id": 2, "title": "Two" })),
        ]));
        let queue = Arc::new(vec![
            QueueEntry {
                uid: "1:0".into(),
                id: "1".into(),
                kind: "track".into(),
            },
            QueueEntry {
                uid: "2:1".into(),
                id: "2".into(),
                kind: "video".into(),
            },
        ]);
        let mut snap = PlaybackSnapshot {
            queue,
            known_items: Arc::clone(&known),
            current_index: Some(0),
            current_item: Some(json!({ "id": 1, "title": "One" })),
            ..Default::default()
        };
        let s1 = redux_state_parts(&snap, &json!({}), &mut parts);
        assert_eq!(s1["content"]["mediaItems"]["2"]["type"], "video");
        let tags1 = s1["tidalfastParts"].clone();

        // Advance to track 2 with the exact same `known_items` Arc.
        snap.current_index = Some(1);
        snap.current_item = Some(json!({ "id": 2, "title": "Two (fresh)" }));
        let s2 = redux_state_parts(&snap, &tags1, &mut parts);
        assert!(
            s2["content"].get("mediaItems").is_none(),
            "full mediaItems must not rebuild when known_items Arc is unchanged"
        );
        assert_eq!(s2["tidalfastCurrentMediaItem"]["id"], "2");
        assert_eq!(
            s2["tidalfastCurrentMediaItem"]["entry"]["item"]["title"],
            "Two (fresh)"
        );
        assert_eq!(s2["tidalfastCurrentMediaItem"]["entry"]["type"], "video");

        // Reading again with the updated tags sends neither full songs nor delta.
        let tags2 = s2["tidalfastParts"].clone();
        let s3 = redux_state_parts(&snap, &tags2, &mut parts);
        assert!(s3["content"].get("mediaItems").is_none());
        assert!(s3.get("tidalfastCurrentMediaItem").is_none());
    }

    #[test]
    fn settings_and_view_toggle_actions_map_to_host_commands() {
        let snap = PlaybackSnapshot::default();
        assert_eq!(
            action_outcome("contextMenu/CLOSE", &Value::Null, &snap),
            ActionOutcome::Commands(vec![HostCommand::CloseContextMenu])
        );
        assert_eq!(
            action_outcome("view/TOGGLE_PLAY_QUEUE_VISIBILITY", &Value::Null, &snap),
            ActionOutcome::Commands(vec![HostCommand::ToggleQueue])
        );
        assert_eq!(
            action_outcome("view/TOGGLE_NOW_PLAYING_FULLSCREEN", &Value::Null, &snap),
            ActionOutcome::Commands(vec![HostCommand::ToggleNowPlayingFullscreen])
        );
        assert_eq!(
            action_outcome(
                "player/SET_FORCE_VOLUME",
                &json!({ "deviceId": "default", "on": true }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::SetForceVolume(true)])
        );
        assert_eq!(
            action_outcome("settings/TOGGLE_AUTOPLAY", &json!(false), &snap),
            ActionOutcome::Commands(vec![HostCommand::SetAutoplay(false)])
        );
        assert_eq!(
            action_outcome(
                "settings/TOGGLE_NORMALIZATION",
                &json!({ "audioNormalization": "ALBUM" }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::SetNormalization(true)])
        );
        assert_eq!(
            action_outcome(
                "settings/TOGGLE_NORMALIZATION",
                &json!({ "audioNormalization": "NONE" }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::SetNormalization(false)])
        );
        assert_eq!(
            action_outcome(
                "settings/SET_EXPLICIT_CONTENT_TOGGLE",
                &json!({ "isEnabled": true }),
                &snap
            ),
            ActionOutcome::Commands(vec![HostCommand::SetExplicit(true)])
        );
    }

    #[test]
    fn play_queue_reset_supports_arbitrary_index_swaps_without_restarting() {
        let snap = PlaybackSnapshot {
            queue: Arc::new(vec![
                QueueEntry {
                    uid: "1:0".into(),
                    id: "1".into(),
                    kind: "track".into(),
                },
                QueueEntry {
                    uid: "2:0".into(),
                    id: "2".into(),
                    kind: "track".into(),
                },
                QueueEntry {
                    uid: "3:0".into(),
                    id: "3".into(),
                    kind: "track".into(),
                },
                QueueEntry {
                    uid: "4:0".into(),
                    id: "4".into(),
                    kind: "track".into(),
                },
            ]),
            current_index: Some(0),
            ..Default::default()
        };
        let reset = |ids: &[&str], at: usize| {
            let elements: Vec<Value> = ids.iter().map(|i| json!({ "mediaItemId": i })).collect();
            action_outcome(
                "playQueue/RESET",
                &json!({ "elements": elements, "currentIndex": at }),
                &snap,
            )
        };
        // Non-adjacent single replacement at index 2 preserves index 2 via AddAt.
        assert_eq!(
            reset(&["1", "2", "9", "4"], 0),
            ActionOutcome::Commands(vec![
                HostCommand::RemoveUid("3:0".into()),
                HostCommand::AddAt {
                    ids: vec!["9".into()],
                    index: 2,
                },
            ])
        );
        // Arbitrary swap of indices 1 and 3 uses exact per-index RemoveUid + AddAt.
        assert_eq!(
            reset(&["1", "4", "3", "2"], 0),
            ActionOutcome::Commands(vec![
                HostCommand::RemoveUid("2:0".into()),
                HostCommand::AddAt {
                    ids: vec!["4".into()],
                    index: 1,
                },
                HostCommand::RemoveUid("4:0".into()),
                HostCommand::AddAt {
                    ids: vec!["2".into()],
                    index: 3,
                },
            ])
        );
    }
}
