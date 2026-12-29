//! What the Luna runtime needs from Tidalfast: the [`LunaHost`] trait the
//! integration implements, and the [`LunaEvent`]s it pushes in.
//!
//! Metadata comes back as TIDAL API v1 JSON (the shape `@luna/lib` plugins
//! read through `MediaItem.tidalItem`, `Album.tidalAlbum`, ...), so the host
//! can hand over what its TIDAL client already fetched.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Playback state in TIDAL's terms (`playbackControls.playbackState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaybackState {
    Playing,
    Paused,
    /// Waiting for data (buffering).
    Stalled,
    /// Playback ended / nothing loaded.
    #[default]
    Idle,
    NotPlaying,
}

impl PlaybackState {
    /// The string TIDAL's redux store uses. Its player has no paused state
    /// of its own: a paused song is `NOT_PLAYING`.
    pub fn as_tidal(self) -> &'static str {
        match self {
            PlaybackState::Playing => "PLAYING",
            PlaybackState::Paused => "NOT_PLAYING",
            PlaybackState::Stalled => "STALLED",
            PlaybackState::Idle => "IDLE",
            PlaybackState::NotPlaying => "NOT_PLAYING",
        }
    }
}

/// TIDAL's repeat modes (`playQueue.repeatMode`: 0 off, 1 all, 2 one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn as_tidal(self) -> u8 {
        match self {
            RepeatMode::Off => 0,
            RepeatMode::All => 1,
            RepeatMode::One => 2,
        }
    }
    pub fn from_tidal(v: i64) -> Self {
        match v {
            1 => RepeatMode::All,
            2 => RepeatMode::One,
            _ => RepeatMode::Off,
        }
    }
}

/// One play-queue entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    /// TIDAL track id (numeric string).
    pub id: String,
    /// Stable id of this queue row (TIDAL's `uid`); any unique string.
    pub uid: String,
    /// "track" or "video".
    #[serde(default = "track_kind")]
    pub kind: String,
}

fn track_kind() -> String {
    "track".into()
}

/// Where the queue was started from (album, playlist, mix, ...).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QueueSource {
    /// "album", "playlist", "mix", "artist", "favoriteTracks", ...
    pub kind: String,
    pub id: String,
    pub name: Option<String>,
    /// TIDAL web path, e.g. `/playlist/<uuid>`.
    pub url: Option<String>,
}

/// Everything plugins can read synchronously (`redux.store.getState()`,
/// `PlayState.*`). The host should answer [`LunaHost::playback`] from a
/// cached snapshot; it is called often.
///
/// The queue, its songs and the favourites are shared (`Arc`): the host
/// hands every snapshot the same ones until they change, so a snapshot of a
/// long queue is cheap to make, to copy and to compare (the same lists
/// compare equal without being read).
#[derive(Clone, Debug, Default)]
pub struct PlaybackSnapshot {
    pub state: PlaybackState,
    /// What the user asked for (PLAYING while buffering, for instance).
    pub desired_state: PlaybackState,
    /// Seconds into the current track.
    pub position: f64,
    /// 0-100.
    pub volume: f64,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub queue: Arc<Vec<QueueEntry>>,
    /// How many rows right after the playing one the app lets a plugin
    /// remove one by one (the songs the user queued, and the rest of a
    /// playlist or album, which the plugin takes out of this pass of its
    /// context). `None`: every row.
    pub removable_rows: Option<usize>,
    /// How many rows right after the playing one a plugin's clear takes
    /// out (the songs the user queued; Clear queue keeps the context).
    /// `None`: every row.
    pub clearable_rows: Option<usize>,
    pub current_index: Option<usize>,
    pub source: Option<QueueSource>,
    /// TIDAL track JSON of the current item, if known (fills
    /// `content.mediaItems` so plugins need no extra lookup).
    pub current_item: Option<Value>,
    /// Seconds.
    pub duration: Option<f64>,
    /// "LOSSLESS", "HI_RES_LOSSLESS", "HIGH", ...
    pub audio_quality: Option<String>,
    pub bit_depth: Option<u32>,
    pub sample_rate: Option<u32>,
    pub codec: Option<String>,
    /// The stream's bit rate, bits a second (not in TIDAL's
    /// `playbackContext`: `MediaItem` formats read it, as TidaLuna reads it
    /// from the manifest and the file's size).
    pub bitrate: Option<u32>,
    pub country_code: Option<String>,
    pub user_id: Option<String>,
    /// The account's public name (`user.meta.profileName`).
    pub profile_name: Option<String>,
    /// Favourite ids, as TIDAL's `favorites` slice.
    pub favorite_tracks: Arc<Vec<String>>,
    pub favorite_albums: Arc<Vec<String>>,
    pub favorite_artists: Arc<Vec<String>>,
    pub favorite_playlists: Vec<String>,
    /// Item ids of loaded lists, by TIDAL's `trackListName` (what the
    /// `ADD_TRACK_LIST_*` actions name); `content.trackLists`. Shared with
    /// the host, which keeps them: a read of the state copies no list.
    pub track_lists: std::collections::BTreeMap<String, Arc<Vec<String>>>,
    /// TIDAL v1 track JSON for the queue and loaded-list ids the app
    /// knows, by id; `content.mediaItems`.
    pub known_items: Arc<std::collections::BTreeMap<String, Value>>,
    /// The main window, for `BrowserWindow.isFullScreen()` and friends.
    pub window: WindowState,
    /// Whether the output is asked to be exclusive (the Bit-perfect setting;
    /// TIDAL's `player.activeDeviceMode`). `None`: this build has no
    /// exclusive output, and a plugin's request for it is refused.
    pub exclusive_mode: Option<bool>,
    /// The playing track's audio from a plugin's source
    /// ([`HostCommand::ReplaceAudio`]): `Some(true)` while it plays from
    /// it, `Some(false)` once it could not be played (TIDAL's stream plays).
    pub replaced_audio: Option<bool>,
    /// How many times a plugin's own song ([`HostCommand::ReplaceAudio`]
    /// with `own`) played to its end.
    pub replace_ended: u64,
    /// The length of that song in seconds, once the engine knows it.
    pub replaced_duration: Option<f64>,
}

#[inline]
fn arc_eq<T: PartialEq>(a: &Arc<T>, b: &Arc<T>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

impl PartialEq for PlaybackSnapshot {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            state,
            desired_state,
            position,
            volume,
            muted,
            shuffle,
            repeat,
            queue,
            current_index,
            removable_rows,
            clearable_rows,
            source,
            current_item,
            duration,
            audio_quality,
            bit_depth,
            sample_rate,
            codec,
            bitrate,
            country_code,
            user_id,
            profile_name,
            favorite_tracks,
            favorite_albums,
            favorite_artists,
            favorite_playlists,
            track_lists,
            known_items,
            window,
            exclusive_mode,
            replaced_audio,
            replace_ended,
            replaced_duration,
        } = self;
        *state == other.state
            && *desired_state == other.desired_state
            && *position == other.position
            && *volume == other.volume
            && *muted == other.muted
            && *shuffle == other.shuffle
            && *repeat == other.repeat
            && *removable_rows == other.removable_rows
            && *clearable_rows == other.clearable_rows
            && *current_index == other.current_index
            && *duration == other.duration
            && *bit_depth == other.bit_depth
            && *sample_rate == other.sample_rate
            && *bitrate == other.bitrate
            && *window == other.window
            && *exclusive_mode == other.exclusive_mode
            && *replaced_audio == other.replaced_audio
            && *replace_ended == other.replace_ended
            && *replaced_duration == other.replaced_duration
            && *source == other.source
            && *audio_quality == other.audio_quality
            && *codec == other.codec
            && *country_code == other.country_code
            && *user_id == other.user_id
            && *profile_name == other.profile_name
            && *favorite_playlists == other.favorite_playlists
            && *current_item == other.current_item
            && arc_eq(queue, &other.queue)
            && arc_eq(favorite_tracks, &other.favorite_tracks)
            && arc_eq(favorite_albums, &other.favorite_albums)
            && arc_eq(favorite_artists, &other.favorite_artists)
            && track_lists.len() == other.track_lists.len()
            && track_lists
                .iter()
                .zip(&other.track_lists)
                .all(|((k1, v1), (k2, v2))| k1 == k2 && arc_eq(v1, v2))
            && arc_eq(known_items, &other.known_items)
    }
}

/// State of the app's window as Electron's `BrowserWindow` reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    pub fullscreen: bool,
    pub maximized: bool,
    pub minimized: bool,
    pub focused: bool,
}

/// Metadata for a virtual/local track registered by an active plugin via
/// `content/LAZY_LOAD_MEDIA_ITEMS_SUCCESS`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginTrack {
    pub id: String,
    pub plugin: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub duration_ms: u32,
    pub cover_url: Option<String>,
    pub track_number: u32,
    pub disc_number: u32,
    pub explicit: bool,
    pub audio_quality: Option<String>,
}

/// Something a plugin asked Tidalfast to do (translated from a TIDAL redux
/// action, see `redux.rs`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HostCommand {
    Play,
    Pause,
    TogglePlayback,
    Stop,
    /// Seconds.
    Seek(f64),
    Next,
    Previous,
    /// 0-100.
    SetVolume(f64),
    SetMuted(bool),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    /// Jump to this queue index.
    MoveTo(usize),
    /// Replace the queue with these tracks and play from the first.
    PlayNow(Vec<String>),
    /// Insert after the current track.
    PlayNext(Vec<String>),
    /// Append to the queue.
    AddToQueue(Vec<String>),
    /// Insert at an index.
    AddAt {
        ids: Vec<String>,
        index: usize,
    },
    RemoveAt(usize),
    MoveTrack {
        from: usize,
        to: usize,
    },
    ClearQueue,
    /// Add tracks (or albums, ... by `kind`) to favourites.
    AddFavorites {
        kind: String,
        ids: Vec<String>,
    },
    RemoveFavorites {
        kind: String,
        ids: Vec<String>,
    },
    /// Read the account's favourites again (`content/LOAD_FAVORITE_TRACKS`:
    /// the tracks; `content/LOAD_ALL_FAVORITES`: every kind), as plugins ask
    /// after changing them through TIDAL's API.
    ReloadFavorites {
        all: bool,
    },
    /// Read a playlist again, as plugins ask after changing it through
    /// TIDAL's API: its header (`content/LOAD_PLAYLIST`; the rows follow
    /// when it changed), or with `rows` its songs from the top
    /// (`content/LOAD_LIST_ITEMS_PAGE` of `playlists/<uuid>` with `reset`).
    ReloadPlaylist {
        uuid: String,
        rows: bool,
    },
    /// Read the account's playlists and folders again
    /// (`content/LOAD_CREATED_PLAYLISTS`, `folders/LOAD_FOLDER_ITEMS`), as
    /// plugins ask after creating a playlist through TIDAL's API.
    ReloadPlaylists,
    AddToPlaylist {
        playlist: String,
        ids: Vec<String>,
    },
    /// Remove items from a playlist by 0-based indices or media item ids
    /// (`content/REMOVE_MEDIA_ITEMS_FROM_PLAYLIST`), gated by account-write permission.
    RemoveFromPlaylist {
        playlist: String,
        indices: Vec<u32>,
        ids: Vec<String>,
    },
    /// Preload the next queued track now (`player/PRELOAD_NEXT_ITEM`).
    PreloadNext,
    /// Preload a specific track or video (`player/PRELOAD_ITEM`).
    PreloadItem {
        id: String,
        kind: String,
    },
    /// Replace the queue with these tracks and play the one at `index`.
    PlayNowFrom {
        ids: Vec<String>,
        index: usize,
    },
    /// Remove the queue row with this `uid` (as the snapshot names rows).
    RemoveUid(String),
    /// Run a search for this phrase.
    Search(String),
    /// Show these songs (TIDAL id, title) under these titles: a plugin
    /// edited the titles in a TIDAL answer (Hunminjeongeum's search
    /// results and single items) and the reducer would keep what it wrote.
    RetitleTracks(Vec<(String, String)>),
    /// Virtual/local tracks registered by a plugin via
    /// `content/LAZY_LOAD_MEDIA_ITEMS_SUCCESS`, cleared when that plugin unloads.
    RegisterPluginTracks(Vec<PluginTrack>),
    /// The words a plugin gives the playing song `track_id` in TIDAL's
    /// store (a lyrics entity and the song's relationship to it, read
    /// through the store's `getState`), as TIDAL's lyrics JSON (`lyrics`,
    /// `subtitles` in LRC, `isRightToLeft`); `track_id: None` once it gives
    /// none. TIDAL's page shows a song the store gives words as one with
    /// lyrics.
    StoreLyrics {
        track_id: Option<String>,
        lyrics: Option<Value>,
    },
    /// Open a TIDAL web path (`/album/1`, `/playlist/uuid`, ...).
    Navigate(String),
    /// The now-playing view's tab (`lyrics`, `credits`, `similar`; `None`:
    /// none), as TIDAL's `settings/SET_NOW_PLAYING_ACTIVE_VIEW`; the view
    /// itself stays open or closed.
    SetNowPlayingView(Option<String>),
    /// The main window to or from full screen.
    SetFullscreen(bool),
    /// Switch the output between the shared mode (`false`) and exclusive,
    /// bit-perfect mode (`true`), as the user's Bit-perfect setting does.
    SetExclusiveMode(bool),
    /// The main window maximized or restored.
    SetMaximized(bool),
    /// The smallest the main window may be made, as `setMinimumSize` asks
    /// (SmallWindow): `None` gives Tidalfast's own minimum back.
    SetMinSize(Option<[u32; 2]>),
    Minimize,
    /// Restore and focus the main window (`electron.app.focus()`, main `BrowserWindow.focus()`).
    FocusWindow,
    /// Close the active non-security app modal (`modal/CLOSE`).
    CloseModal,
    /// Open Tidalfast's native track context menu at `(x, y)` (`contextMenu/OPEN_MEDIA_ITEM`).
    OpenMediaItemMenu {
        id: String,
        x: f32,
        y: f32,
    },
    /// Close the main window (as its close button does).
    CloseWindow,
    /// A plugin window that is a code editor (Themer's Monaco CSS editor):
    /// Tidalfast shows its own editor with `text`; edits go back through
    /// [`crate::luna::Luna::editor_input`].
    OpenEditor {
        window: u32,
        title: String,
        language: String,
        text: String,
    },
    /// The plugin closed that editor window.
    CloseEditor(u32),
    /// Play the playing track (TIDAL id `track`) from `url` in place of
    /// TIDAL's stream, through Tidalfast's own engine; `None` goes back to
    /// TIDAL's stream. What a plugin does when it mutes TIDAL's player
    /// element and plays its own `<audio>` for the song (AltPlay).
    ReplaceAudio {
        track: String,
        url: Option<PrivateUrl>,
        /// A song of the plugin's own (see `PlayerCommand::ReplaceAudio`):
        /// it starts over and plays, and does not go on to the next song.
        own: bool,
    },
    /// Close the open native context menu (`contextMenu/CLOSE`).
    CloseContextMenu,
    /// Toggle the play queue sidebar (`view/TOGGLE_PLAY_QUEUE_VISIBILITY`).
    ToggleQueue,
    /// Toggle windowed Now Playing fullscreen (`view/TOGGLE_NOW_PLAYING_FULLSCREEN`).
    ToggleNowPlayingFullscreen,
    /// Update Autoplay setting (`settings/TOGGLE_AUTOPLAY`).
    SetAutoplay(bool),
    /// Update Loudness Normalization setting (`settings/TOGGLE_NORMALIZATION`).
    SetNormalization(bool),
    /// Update Explicit Content setting (`settings/SET_EXPLICIT_CONTENT_TOGGLE`).
    SetExplicit(bool),
    /// Update Force Volume setting (`player/SET_FORCE_VOLUME`).
    SetForceVolume(bool),
}

/// An address that may carry the user's key for their own server
/// (`api_key=`): never printed, so command logs cannot show it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivateUrl(pub String);

impl std::fmt::Debug for PrivateUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrivateUrl(..)")
    }
}

/// Severity of a plugin notification / toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotifyLevel {
    Info,
    Warn,
    Error,
}

/// A track's unencrypted TIDAL stream ([`LunaHost::audio_source`]).
#[derive(Clone, Debug, PartialEq)]
pub struct AudioSource {
    /// "audio/flac", "audio/mp4", ...
    pub mime: String,
    /// "flac", "mp4a.40.2", ...
    pub codec: String,
    /// The file name extension for these bytes: "flac", "m4a", "wav".
    pub extension: String,
    pub parts: AudioParts,
}

/// Where a stream's bytes are.
#[derive(Clone, Debug, PartialEq)]
pub enum AudioParts {
    /// Fetched one after another and joined: one URL, or DASH's
    /// initialisation segment and then its media segments.
    Urls(Vec<String>),
    /// Already here (made-up audio for the demo and tests).
    Bytes(Vec<u8>),
}

/// A plugin wants to reach outside the app (see [`LunaHost::outbound`]).
#[derive(Clone, Debug, PartialEq)]
pub enum NetRequest {
    /// `fetch` (also what Node `http`/`https` shims use).
    Fetch {
        method: String,
        url: String,
        headers: serde_json::Map<String, Value>,
        body: Option<Vec<u8>>,
    },
    /// `net.createConnection` to a TCP port.
    Tcp { host: String, port: u16 },
    /// A local IPC pipe/socket: `discord-ipc-N`, or another program's pipe
    /// the user allowed this plugin to use ([`crate::luna::Access::Pipe`]).
    Ipc { path: String },
    /// `net.createServer().listen(port)` / `http.createServer`: a TCP server
    /// on 127.0.0.1 (never other interfaces); port 0 = any free port.
    Listen { port: u16 },
}

/// The host's answer to a [`NetRequest`].
#[derive(Clone, Debug, PartialEq)]
pub enum NetVerdict {
    /// Go ahead.
    Allow,
    /// Fail it with this message (the plugin sees a network error).
    Deny(String),
    /// Answer a fetch without touching the network.
    Respond {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// Connect a socket to this IPC path instead (must still be a
    /// `discord-ipc-N` name).
    Redirect(String),
    /// A write to the signed-in account (a playlist or the favourites)
    /// that goes ahead only when the user has allowed it for that plugin;
    /// the runtime then asks [`LunaHost::account_write`] to carry it out.
    /// The text says what it is.
    Ask(String),
    /// A call to TIDAL's openapi as the account, which goes ahead only when
    /// the user has allowed that plugin [`super::Access::OpenApi`]; the
    /// runtime then asks [`LunaHost::open_api_call`] to carry it out.
    AskOpenApi,
    /// A read of a song's or video's playback answer as the account: the
    /// runtime says whether the plugin may see it whole
    /// ([`super::Access::SaveAudio`]) and asks [`LunaHost::stream_read`] to
    /// carry it out. Nothing is asked of the user.
    ReadStream,
}

/// A native file dialog a plugin asked for (Electron's
/// `dialog.showOpenDialog` / `showSaveDialog`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileDialogRequest {
    /// Save (a file name to write) rather than open.
    pub save: bool,
    pub title: Option<String>,
    /// A folder, or a file whose folder and name the dialog starts with.
    pub default_path: Option<String>,
    /// `(name, extensions)`; `*` stands for any file.
    pub filters: Vec<(String, Vec<String>)>,
    /// Pick a folder (open only).
    pub directory: bool,
    /// Pick several (open only).
    pub multiple: bool,
}

/// What Tidalfast offers the runtime. Called on the Luna thread (sync
/// methods) or on short-lived worker threads (the metadata lookups, which may
/// block on the network). Everything except [`LunaHost::playback`] and
/// [`LunaHost::command`] has a do-nothing default.
pub trait LunaHost: Send + Sync + 'static {
    /// Current playback state; cheap, from a cached snapshot.
    fn playback(&self) -> PlaybackSnapshot;
    /// Carry out a plugin's request. Must not block.
    fn command(&self, command: HostCommand);

    /// TIDAL v1 track JSON (`/tracks/{id}`). May block.
    fn track(&self, _id: &str) -> Option<Value> {
        None
    }
    /// TIDAL v1 video JSON (`/videos/{id}`; `MediaItem.fromId(id, "video")`).
    /// May block.
    fn video(&self, _id: &str) -> Option<Value> {
        None
    }
    /// TIDAL v1 album JSON. May block.
    fn album(&self, _id: &str) -> Option<Value> {
        None
    }
    /// TIDAL v1 artist JSON. May block.
    fn artist(&self, _id: &str) -> Option<Value> {
        None
    }
    /// TIDAL v1 playlist JSON. May block.
    fn playlist(&self, _uuid: &str) -> Option<Value> {
        None
    }
    /// Album tracks as `[{ "item": track, "type": "track" }]`. May block.
    fn album_items(&self, _id: &str) -> Vec<Value> {
        Vec::new()
    }
    /// Playlist items as `[{ "item": track, "type": "track" }]`. May block.
    fn playlist_items(&self, _uuid: &str) -> Vec<Value> {
        Vec::new()
    }
    /// A mix's items as TIDAL's `mixes/{id}/items` lists them
    /// (`[{ "item": track, "type": "track" }]`). May block.
    fn mix_items(&self, _id: &str) -> Vec<Value> {
        Vec::new()
    }
    /// Track radio mix id (`/tracks/{id}/mix`; `mix/LOAD_TRACK_MIX_ID`). May block.
    fn track_mix(&self, _id: &str) -> Option<String> {
        None
    }
    /// TIDAL lyrics JSON. May block.
    fn lyrics(&self, _id: &str) -> Option<Value> {
        None
    }
    /// A track id for an ISRC. May block.
    fn track_by_isrc(&self, _isrc: &str) -> Option<String> {
        None
    }
    /// Every track with an ISRC, as TIDAL v1 track JSON (the versions of one
    /// recording on different albums: `MediaItem.max()` picks the best). The
    /// default is the one track [`LunaHost::track_by_isrc`] names. May block.
    fn tracks_by_isrc(&self, isrc: &str) -> Vec<Value> {
        self.track_by_isrc(isrc)
            .and_then(|id| self.track(&id))
            .into_iter()
            .collect()
    }
    /// Playback info for a track (no stream URLs need be included). May block.
    fn playback_info(&self, _id: &str, _quality: Option<&str>) -> Option<Value> {
        None
    }
    /// Playback info for a video (no stream URLs need be included). May block.
    fn video_playback_info(&self, _id: &str, _quality: Option<&str>) -> Option<Value> {
        None
    }

    /// A toast from a plugin (`trace.msg.*`, `alert`, notifications).
    fn notify(&self, _plugin: Option<&str>, _level: NotifyLevel, _message: &str) {}
    /// Open a URL in the browser (`window.open`, `shell.openExternal`).
    fn open_url(&self, _url: &str) {}
    /// Put text on the clipboard.
    fn clipboard_write(&self, _text: &str) {}
    /// The clipboard's text as far as the host knows it (nothing reads the
    /// OS clipboard off the UI thread: this is what was last copied here).
    /// `None` when unknown.
    fn clipboard_read(&self) -> Option<String> {
        None
    }
    /// Properties plugins look up with `findModuleProperty` in TIDAL's
    /// bundle, e.g. `{"lastFmApiKey": "...", "lastFmSecret": "..."}`.
    fn module_properties(&self) -> serde_json::Map<String, Value> {
        serde_json::Map::new()
    }
    /// TIDAL credentials for `getCredentials()`, for a plugin the user
    /// allowed to have them ([`crate::luna::Access::Credentials`]; the
    /// runtime checks that before it asks): the current access token
    /// (refreshed when it is about to expire), in the shape TidaLuna gives
    /// (`{ clientId, token, expires, userId, grantedScopes, requestedScopes }`).
    /// Never log it. `None` (the default): there is none to give. Called on
    /// a worker thread.
    fn credentials(&self, _plugin: Option<&str>) -> Option<Value> {
        None
    }
    /// A track's TIDAL audio for a plugin the user allowed to save it
    /// ([`crate::luna::Access::SaveAudio`]; the runtime checks that before
    /// it asks), or for a stream a plugin consumes only by dropping every
    /// chunk (a CDN warm-up), whose bytes the runtime reads and drops
    /// without handing them to the plugin (no permission). Only
    /// an unencrypted stream: a protected one (Dolby Atmos,
    /// any DRM) is an error, never handed out. Called on a worker thread.
    /// The default has none.
    fn audio_source(
        &self,
        _plugin: Option<&str>,
        _track_id: &str,
        _quality: Option<&str>,
    ) -> Result<AudioSource, String> {
        Err("TIDAL audio is not available here".into())
    }
    /// Every plugin `fetch` and socket goes through here first (on the Luna
    /// thread for sockets, a worker thread for fetches). `plugin` is the
    /// plugin that started it, when known. Default: allow.
    fn outbound(&self, _plugin: Option<&str>, _request: &NetRequest) -> NetVerdict {
        NetVerdict::Allow
    }
    /// Carry out an account write the user allowed ([`NetVerdict::Ask`]):
    /// the answer the plugin gets. The default refuses.
    fn account_write(&self, _plugin: Option<&str>, _request: &NetRequest) -> NetVerdict {
        NetVerdict::Deny("plugins cannot change the account here".into())
    }
    /// Carry out a call to TIDAL's openapi the user allowed
    /// ([`NetVerdict::AskOpenApi`]) with the app's own session: the answer
    /// the plugin gets. The default refuses.
    fn open_api_call(&self, _plugin: Option<&str>, _request: &NetRequest) -> NetVerdict {
        NetVerdict::Deny("plugins cannot use TIDAL's API as the account here".into())
    }
    /// Carry out a read of a playback answer ([`NetVerdict::ReadStream`]):
    /// TIDAL's answer as it came when `whole`, its format alone otherwise.
    fn stream_read(
        &self,
        _plugin: Option<&str>,
        _request: &NetRequest,
        _whole: bool,
    ) -> NetVerdict {
        NetVerdict::Deny("plugins cannot read streams here".into())
    }
    /// A native open or save dialog for a plugin (on a worker thread; it
    /// returns when the user has chosen). The paths chosen, or `None` when
    /// the user cancelled or the host has no dialogs (the default). The
    /// plugin may then use exactly those paths with `fs`.
    fn file_dialog(
        &self,
        _plugin: Option<&str>,
        _request: &FileDialogRequest,
    ) -> Option<Vec<std::path::PathBuf>> {
        None
    }
    /// Something in [`crate::luna::LunaSnapshot`] changed; repaint the
    /// Plugins page. Called on the Luna thread.
    fn changed(&self) {}
    /// The plugins' overlay changed in a way that can move the page's
    /// boxes ([`crate::luna::dom::DomOverlay::may_move_boxes`]): a plugin
    /// may be about to measure them, so the window draws it at its next
    /// frame. Called on the Luna thread.
    fn boxes_changed(&self) {
        self.changed();
    }
    /// A plugin `<canvas>` or `<video>` published a new frame. Unlike
    /// arbitrary DOM changes, visual frame updates repaint right away while
    /// the window is visible (even unfocused on another display) and stay
    /// quiet while hidden. Called on the Luna thread or video decoder thread.
    fn frame_changed(&self) {
        self.changed();
    }
}

/// Things that happened in Tidalfast, pushed into the runtime with
/// [`crate::luna::Luna::event`]. Each becomes the TIDAL redux action plugins
/// intercept.
#[derive(Clone, Debug, PartialEq)]
pub enum LunaEvent {
    /// A new track started (`playbackControls/MEDIA_PRODUCT_TRANSITION`).
    TrackChanged { id: String },
    /// Next track is being prepared (`player/PRELOAD_ITEM`).
    Preload { id: String },
    /// `playbackControls/SET_PLAYBACK_STATE`.
    PlaybackState(PlaybackState),
    /// The user seeked (`playbackControls/SEEK`), seconds.
    Seek(f64),
    /// Periodic position update (`playbackControls/TIME_UPDATE`), seconds.
    Position(f64),
    /// `playbackControls/SET_VOLUME`, 0-100.
    Volume(f64),
    /// `playQueue/SET_REPEAT_MODE`.
    Repeat(RepeatMode),
    /// `playQueue/ENABLE_SHUFFLE_MODE` / `DISABLE_SHUFFLE_MODE`.
    Shuffle(bool),
    /// The queue changed (`playQueue/RESET`).
    QueueChanged,
    /// Favourites changed (`favorites/SET_FAVORITE_IDS`).
    FavoritesChanged,
    /// A `tidal://` or `https://tidal.com` link was opened (`__Luna.openUrl`).
    OpenUrl(String),
    /// Any other TIDAL action, verbatim.
    Action { kind: String, payload: Value },
}

#[cfg(test)]
mod snapshot_eq_tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn playback_snapshot_partial_eq_uses_ptr_eq_and_preserves_value_equality() {
        let map_a = Arc::new(BTreeMap::from([
            (
                "1".to_string(),
                serde_json::json!({ "id": 1, "title": "A" }),
            ),
            (
                "2".to_string(),
                serde_json::json!({ "id": 2, "title": "B" }),
            ),
        ]));
        let map_b = Arc::new((*map_a).clone());
        let map_c = Arc::new(BTreeMap::from([(
            "1".to_string(),
            serde_json::json!({ "id": 1, "title": "Changed" }),
        )]));

        let snap1 = PlaybackSnapshot {
            known_items: Arc::clone(&map_a),
            ..Default::default()
        };
        let snap_same_arc = PlaybackSnapshot {
            known_items: Arc::clone(&map_a),
            ..Default::default()
        };
        let snap_equal_arc = PlaybackSnapshot {
            known_items: map_b,
            ..Default::default()
        };
        let snap_diff_arc = PlaybackSnapshot {
            known_items: map_c,
            ..Default::default()
        };

        assert!(Arc::ptr_eq(&snap1.known_items, &snap_same_arc.known_items));
        assert_eq!(snap1, snap_same_arc);
        assert!(!Arc::ptr_eq(
            &snap1.known_items,
            &snap_equal_arc.known_items
        ));
        assert_eq!(snap1, snap_equal_arc);
        assert_ne!(snap1, snap_diff_arc);
    }
}
