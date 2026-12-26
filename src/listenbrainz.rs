//! Native ListenBrainz (and compatible server) scrobbler (off by default).
//!
//! 100% free to use with any ListenBrainz account token, or with a self-hosted
//! ListenBrainz-compatible endpoint (such as Maloja or Koito). The user token
//! is stored only in memory and the platform credential store, never written to
//! `settings.json` or logs.
//!
//! Shares [`crate::scrobble::PlayTracker`] and [`crate::scrobble::ScrobbleQueue`]
//! with [`crate::lastfm`].

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot};
use url::Url;

use crate::http::Http;
use crate::scrobble::{
    MAX_BATCH, PlayTracker, QueuedScrobble, ScrobbleOptions, ScrobbleQueue, ScrobbleSummary,
    ScrobbleTrack, backoff_ms, clean_remaster_tag, format_artist, format_title, now_ms,
};
use crate::tidal_engine::LocalState;

/// Default official ListenBrainz API root.
pub const DEFAULT_API_URL: &str = "https://api.listenbrainz.org";
/// ListenBrainz user settings page where listeners copy their free token.
pub const TOKEN_SETTINGS_URL: &str = "https://listenbrainz.org/settings/";
/// Bounded flush wait on application shutdown.
const SHUTDOWN_FLUSH: Duration = Duration::from_secs(4);
/// Cap on startup plays held while async keyring restore is still running.
const MAX_AWAITING_CREDS: usize = 8;
/// Cap on in-memory love/unlove operations queued during outages.
const MAX_PENDING_LOVES: usize = 200;
/// Cap on cached `(artist, title) -> Option<recording_mbid>` lookups.
const MAX_MBID_CACHE: usize = 256;

/// Builds a listener's public ListenBrainz profile URL (official server only).
pub fn profile_url(base_url: &str, username: &str) -> Option<String> {
    let trimmed = username.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = normalize_endpoint_url(base_url).ok()?;
    if normalized == DEFAULT_API_URL {
        Some(format!(
            "https://listenbrainz.org/user/{}/",
            urlencoding::encode(trimmed)
        ))
    } else {
        None
    }
}

/// Validates and normalizes a ListenBrainz API root URL.
///
/// Blank input resolves to [`DEFAULT_API_URL`]. Accepts `https://` for any
/// host and `http://` only for loopback hosts (`localhost`, `127.0.0.1`,
/// `::1`) so local self-hosted servers work without risking plaintext token
/// leakage over the network.
pub fn normalize_endpoint_url(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(DEFAULT_API_URL.to_string());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "Enter a valid ListenBrainz server URL.")?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("Server URL must not include credentials, query, or fragment.");
    }
    let Some(host) = parsed.host_str() else {
        return Err("Enter a valid ListenBrainz server URL.");
    };
    let is_loopback =
        host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]";
    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback => {}
        "http" => return Err("Use https:// for remote ListenBrainz servers."),
        _ => return Err("Server URL must start with https://."),
    }
    let mut normalized = parsed.as_str().trim_end_matches('/').to_string();
    // Accept users pasting ".../1" or ".../1/submit-listens" and normalize to root.
    if let Some(root) = normalized.strip_suffix("/1/submit-listens") {
        normalized = root.to_string();
    } else if let Some(root) = normalized.strip_suffix("/1") {
        normalized = root.to_string();
    }
    Ok(normalized)
}

/// Connection state surfaced to Settings UI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ListenBrainzStatus {
    #[default]
    Disconnected,
    Validating,
    Connected {
        username: String,
    },
    /// Server rejected the token (401/403 or `valid: false`).
    InvalidToken,
    /// Configuration or transient validation error.
    Error(String),
}

/// Events sent from the ListenBrainz actor back to the backend worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListenBrainzEvent {
    Status(ListenBrainzStatus),
    PendingCount(usize),
    LastScrobbled(ScrobbleSummary),
}

/// Errors returned by ListenBrainz API calls. Never carries user tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListenBrainzError {
    InvalidToken,
    RateLimited(Option<Duration>),
    Transient(u16),
    Http(u16),
    Unsupported,
    Network,
}

impl ListenBrainzError {
    pub fn user_message(&self) -> String {
        match self {
            Self::InvalidToken => "Invalid ListenBrainz token.".into(),
            Self::RateLimited(_) => "ListenBrainz rate limit reached. Retrying shortly.".into(),
            Self::Transient(_) | Self::Network => "Could not reach ListenBrainz.".into(),
            Self::Http(status) => format!("ListenBrainz returned HTTP {status}."),
            Self::Unsupported => "Endpoint not supported by this server.".into(),
        }
    }

    /// Whether the server permanently rejected the submitted payload (4xx
    /// other than auth, rate-limit, or request timeout).
    fn is_permanent_client_error(&self) -> bool {
        matches!(
            self,
            Self::Http(status)
                if (400..500).contains(status) && !matches!(status, 401 | 403 | 408 | 429)
        )
    }
}

/// ListenBrainz API 1.0 HTTP client.
#[derive(Clone)]
pub struct ListenBrainzClient {
    http: Http,
    base_url: String,
    token: String,
}

impl fmt::Debug for ListenBrainzClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListenBrainzClient")
            .field("base_url", &self.base_url)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// Borrowed metadata payload passed into [`ListenBrainzClient::build_track_metadata`].
struct TrackMetadataInput<'a> {
    artist: &'a str,
    track: &'a str,
    album: &'a str,
    album_artist: &'a str,
    track_number: Option<u32>,
    disc_number: Option<u32>,
    isrc: Option<&'a str>,
    origin_url: Option<&'a str>,
    artist_names: &'a [String],
    duration_ms: u32,
}

impl ListenBrainzClient {
    pub fn new(http: Http, base_url: String, token: String) -> Self {
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            token,
        }
    }

    fn auth_header(&self) -> String {
        format!("Token {}", self.token)
    }

    fn parse_rate_limit(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
        for name in ["x-ratelimit-reset-in", "retry-after"] {
            if let Some(secs) = headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
            {
                return Some(Duration::from_secs(secs.clamp(1, 3_600)));
            }
        }
        None
    }

    /// Parses proactive ListenBrainz rate-limit headers (`X-RateLimit-Remaining: 0`
    /// with `X-RateLimit-Reset-In`) on successful responses so callers pause
    /// before tripping HTTP 429.
    fn parse_proactive_rate_limit(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
        let remaining = headers
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())?;
        if remaining > 0 {
            return None;
        }
        Self::parse_rate_limit(headers).or(Some(Duration::from_secs(1)))
    }

    /// Validates the token (`GET /1/validate-token`) and returns the username.
    pub async fn validate_token(&self) -> Result<String, ListenBrainzError> {
        let client = self.http.client().map_err(|_| ListenBrainzError::Network)?;
        let url = format!("{}/1/validate-token", self.base_url);
        let response = client
            .get(&url)
            .header(reqwest::header::AUTHORIZATION, self.auth_header())
            .send()
            .await
            .map_err(|_| ListenBrainzError::Network)?;
        let status = response.status();
        let retry = Self::parse_rate_limit(response.headers());
        let body = response
            .text()
            .await
            .map_err(|_| ListenBrainzError::Network)?;
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ListenBrainzError::InvalidToken);
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ListenBrainzError::RateLimited(retry));
        }
        if status.is_server_error() {
            return Err(ListenBrainzError::Transient(status.as_u16()));
        }
        if !status.is_success() {
            return Err(ListenBrainzError::Http(status.as_u16()));
        }
        let json: Value = serde_json::from_str(&body).map_err(|_| ListenBrainzError::Network)?;
        let valid = json.get("valid").and_then(Value::as_bool).unwrap_or(false);
        if !valid {
            return Err(ListenBrainzError::InvalidToken);
        }
        let username = json
            .get("user_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("ListenBrainz");
        Ok(username.to_string())
    }

    fn build_track_metadata(input: TrackMetadataInput<'_>) -> Value {
        let mut info = Map::new();
        info.insert("media_player".into(), json!("Tidalfast"));
        info.insert(
            "media_player_version".into(),
            json!(env!("CARGO_PKG_VERSION")),
        );
        info.insert("submission_client".into(), json!("Tidalfast"));
        info.insert(
            "submission_client_version".into(),
            json!(env!("CARGO_PKG_VERSION")),
        );
        info.insert("music_service".into(), json!("tidal.com"));
        if input.duration_ms > 0 {
            info.insert("duration_ms".into(), json!(input.duration_ms));
        }
        if let Some(num) = input.track_number.filter(|&n| n > 0) {
            info.insert("tracknumber".into(), json!(num));
        }
        if let Some(disc) = input.disc_number.filter(|&n| n > 0) {
            info.insert("discnumber".into(), json!(disc));
        }
        if let Some(code) = input.isrc.filter(|s| !s.is_empty()) {
            info.insert("isrc".into(), json!(code));
        }
        if let Some(url) = input.origin_url.filter(|s| !s.is_empty()) {
            info.insert("origin_url".into(), json!(url));
        }
        if !input.album_artist.is_empty() {
            info.insert("release_artist_name".into(), json!(input.album_artist));
        }
        if !input.artist_names.is_empty() {
            info.insert("artist_names".into(), json!(input.artist_names));
        }
        let mut meta = Map::new();
        meta.insert("artist_name".into(), json!(input.artist));
        meta.insert("track_name".into(), json!(input.track));
        if !input.album.is_empty() {
            meta.insert("release_name".into(), json!(input.album));
        }
        meta.insert("additional_info".into(), Value::Object(info));
        Value::Object(meta)
    }

    async fn post_json(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<(Value, Option<Duration>), ListenBrainzError> {
        let client = self.http.client().map_err(|_| ListenBrainzError::Network)?;
        let url = format!("{}{path}", self.base_url);
        let response = client
            .post(&url)
            .header(reqwest::header::AUTHORIZATION, self.auth_header())
            .json(body)
            .send()
            .await
            .map_err(|_| ListenBrainzError::Network)?;
        let status = response.status();
        let retry = Self::parse_rate_limit(response.headers());
        let pace_after = Self::parse_proactive_rate_limit(response.headers());
        let text = response.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ListenBrainzError::InvalidToken);
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ListenBrainzError::RateLimited(retry));
        }
        if status == reqwest::StatusCode::NOT_FOUND
            || status == reqwest::StatusCode::NOT_IMPLEMENTED
        {
            return Err(ListenBrainzError::Unsupported);
        }
        if status.is_server_error() {
            return Err(ListenBrainzError::Transient(status.as_u16()));
        }
        if !status.is_success() {
            return Err(ListenBrainzError::Http(status.as_u16()));
        }
        Ok((
            serde_json::from_str(&text).unwrap_or(Value::Null),
            pace_after,
        ))
    }

    /// Sends a `playing_now` notification (`POST /1/submit-listens`).
    pub async fn playing_now(&self, track: &ScrobbleTrack) -> Result<(), ListenBrainzError> {
        self.playing_now_paced(track).await.map(|_| ())
    }

    async fn playing_now_paced(
        &self,
        track: &ScrobbleTrack,
    ) -> Result<Option<Duration>, ListenBrainzError> {
        let meta = Self::build_track_metadata(TrackMetadataInput {
            artist: &track.artist,
            track: &track.track,
            album: &track.album,
            album_artist: &track.album_artist,
            track_number: track.track_number,
            disc_number: track.disc_number,
            isrc: track.isrc.as_deref(),
            origin_url: track.origin_url.as_deref(),
            artist_names: &track.artist_names,
            duration_ms: track.duration_ms,
        });
        let body = json!({
            "listen_type": "playing_now",
            "payload": [{ "track_metadata": meta }],
        });
        let (_, pace) = self.post_json("/1/submit-listens", &body).await?;
        Ok(pace)
    }

    /// Submits 1 listen (`single`) or 2..=50 listens (`import`) via `POST /1/submit-listens`.
    pub async fn submit_batch(&self, batch: &[QueuedScrobble]) -> Result<(), ListenBrainzError> {
        self.submit_batch_paced(batch).await.map(|_| ())
    }

    async fn submit_batch_paced(
        &self,
        batch: &[QueuedScrobble],
    ) -> Result<Option<Duration>, ListenBrainzError> {
        if batch.is_empty() {
            return Ok(None);
        }
        let slice = &batch[..batch.len().min(MAX_BATCH)];
        let listen_type = if slice.len() == 1 { "single" } else { "import" };
        let payload: Vec<Value> = slice
            .iter()
            .map(|item| {
                let meta = Self::build_track_metadata(TrackMetadataInput {
                    artist: &item.artist,
                    track: &item.track,
                    album: &item.album,
                    album_artist: &item.album_artist,
                    track_number: item.track_number,
                    disc_number: item.disc_number,
                    isrc: item.isrc.as_deref(),
                    origin_url: item.origin_url.as_deref(),
                    artist_names: &item.artist_names,
                    duration_ms: item.effective_duration_ms(),
                });
                json!({
                    "listened_at": item.timestamp,
                    "track_metadata": meta,
                })
            })
            .collect();
        let body = json!({
            "listen_type": listen_type,
            "payload": payload,
        });
        let (_, pace) = self.post_json("/1/submit-listens", &body).await?;
        Ok(pace)
    }

    /// Looks up a MusicBrainz `recording_mbid` via `GET /1/metadata/lookup/`.
    pub async fn lookup_recording_mbid(
        &self,
        artist: &str,
        track: &str,
    ) -> Result<Option<String>, ListenBrainzError> {
        self.lookup_recording_mbid_with_release(artist, track, None)
            .await
    }

    /// Looks up a MusicBrainz `recording_mbid`, passing `release_name` when
    /// known and falling back to an artist+recording lookup if that misses.
    pub async fn lookup_recording_mbid_with_release(
        &self,
        artist: &str,
        track: &str,
        release: Option<&str>,
    ) -> Result<Option<String>, ListenBrainzError> {
        self.lookup_recording_mbid_paced(artist, track, release)
            .await
            .map(|(mbid, _)| mbid)
    }

    async fn lookup_recording_mbid_once(
        &self,
        artist: &str,
        track: &str,
        release: Option<&str>,
    ) -> Result<(Option<String>, Option<Duration>), ListenBrainzError> {
        let client = self.http.client().map_err(|_| ListenBrainzError::Network)?;
        let mut url = format!(
            "{}/1/metadata/lookup/?artist_name={}&recording_name={}",
            self.base_url,
            urlencoding::encode(artist),
            urlencoding::encode(track),
        );
        if let Some(release) = release.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&release_name=");
            url.push_str(&urlencoding::encode(release));
        }
        let response = client
            .get(&url)
            .header(reqwest::header::AUTHORIZATION, self.auth_header())
            .send()
            .await
            .map_err(|_| ListenBrainzError::Network)?;
        let status = response.status();
        let retry = Self::parse_rate_limit(response.headers());
        let pace_after = Self::parse_proactive_rate_limit(response.headers());
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ListenBrainzError::InvalidToken);
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ListenBrainzError::RateLimited(retry));
        }
        if status == reqwest::StatusCode::NOT_FOUND
            || status == reqwest::StatusCode::NOT_IMPLEMENTED
        {
            return Err(ListenBrainzError::Unsupported);
        }
        if status.is_server_error() {
            return Err(ListenBrainzError::Transient(status.as_u16()));
        }
        if !status.is_success() {
            return Ok((None, pace_after));
        }
        let body = response
            .text()
            .await
            .map_err(|_| ListenBrainzError::Network)?;
        let json: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let mbid = json
            .get("recording_mbid")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Ok((mbid, pace_after))
    }

    async fn lookup_recording_mbid_paced(
        &self,
        artist: &str,
        track: &str,
        release: Option<&str>,
    ) -> Result<(Option<String>, Option<Duration>), ListenBrainzError> {
        let release = release.map(str::trim).filter(|s| !s.is_empty());
        let (found, pace) = self
            .lookup_recording_mbid_once(artist, track, release)
            .await?;
        if found.is_some() || release.is_none() {
            return Ok((found, pace));
        }
        if let Some(wait) = pace {
            // Quota hit zero before we could run the fallback without release_name;
            // retry after the reset window rather than caching a false negative.
            return Err(ListenBrainzError::RateLimited(Some(wait)));
        }
        self.lookup_recording_mbid_once(artist, track, None).await
    }

    /// Submits love (`score = 1`) or remove-love (`score = 0`) recording feedback.
    pub async fn set_love(
        &self,
        recording_mbid: &str,
        loved: bool,
    ) -> Result<(), ListenBrainzError> {
        self.set_love_paced(recording_mbid, loved).await.map(|_| ())
    }

    async fn set_love_paced(
        &self,
        recording_mbid: &str,
        loved: bool,
    ) -> Result<Option<Duration>, ListenBrainzError> {
        let body = json!({
            "recording_mbid": recording_mbid,
            "score": if loved { 1 } else { 0 },
        });
        let (_, pace) = self
            .post_json("/1/feedback/recording-feedback", &body)
            .await?;
        Ok(pace)
    }
}

// ---- scrobbler actor -------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingLove {
    artist: String,
    track: String,
    album: Option<String>,
    loved: bool,
}

enum Msg {
    Activate {
        enabled: bool,
        url: String,
        options: ScrobbleOptions,
    },
    Observe(Box<LocalState>),
    SetEnabled(bool),
    SetOptions(ScrobbleOptions),
    SetConfig {
        url: String,
        token: Option<String>,
    },
    SetToken(Option<String>),
    CredentialsLoaded,
    Validate,
    SyncLove {
        artists: Vec<crate::api::models::ArtistRef>,
        title: String,
        album: Option<String>,
        loved: bool,
    },
    Disconnect,
    Flush,
    Shutdown(oneshot::Sender<()>),
}

type EventCallback = Box<dyn Fn(ListenBrainzEvent) + Send + Sync>;

/// Cheaply cloneable handle to the background ListenBrainz scrobbler task.
#[derive(Clone)]
pub struct ListenBrainzScrobbler {
    sender: mpsc::UnboundedSender<Msg>,
}

impl ListenBrainzScrobbler {
    pub fn spawn(
        queue_file: PathBuf,
        http: Http,
        enabled: bool,
        url: String,
        options: ScrobbleOptions,
        load_queue: bool,
        on_event: impl Fn(ListenBrainzEvent) + Send + Sync + 'static,
    ) -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        let queue = if load_queue {
            ScrobbleQueue::load(&queue_file)
        } else {
            ScrobbleQueue::empty_at(queue_file)
        };
        let initial_pending = queue.len();
        let actor = Actor {
            queue,
            tracker: PlayTracker::with_options(options),
            http,
            enabled,
            options,
            raw_url: url,
            base_url: None,
            url_error: None,
            token: None,
            username: None,
            token_rejected: false,
            credentials_loaded: !load_queue,
            awaiting_creds: Vec::new(),
            pending_loves: Vec::new(),
            mbid_cache: HashMap::new(),
            album_cache: HashMap::new(),
            last_reported_pending: initial_pending,
            consecutive_failures: 0,
            retry_after_ms: 0,
            on_event: Box::new(on_event),
        };
        tokio::spawn(actor.run(receiver));
        Self { sender }
    }

    pub fn activate(&self, enabled: bool, url: String, options: ScrobbleOptions) {
        let _ = self.sender.send(Msg::Activate {
            enabled,
            url,
            options,
        });
    }

    pub fn observe(&self, state: &LocalState) {
        let _ = self.sender.send(Msg::Observe(Box::new(state.clone())));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.sender.send(Msg::SetEnabled(enabled));
    }

    pub fn set_options(&self, options: ScrobbleOptions) {
        let _ = self.sender.send(Msg::SetOptions(options));
    }

    pub fn set_config(&self, url: String, token: Option<String>) {
        let _ = self.sender.send(Msg::SetConfig { url, token });
    }

    pub fn set_token(&self, token: Option<String>) {
        let _ = self.sender.send(Msg::SetToken(token));
    }

    pub fn set_credentials_loaded(&self) {
        let _ = self.sender.send(Msg::CredentialsLoaded);
    }

    pub fn validate(&self) {
        let _ = self.sender.send(Msg::Validate);
    }

    pub fn sync_love(
        &self,
        artists: Vec<crate::api::models::ArtistRef>,
        title: String,
        loved: bool,
    ) {
        self.sync_love_with_album(artists, title, None, loved);
    }

    pub fn sync_love_with_album(
        &self,
        artists: Vec<crate::api::models::ArtistRef>,
        title: String,
        album: Option<String>,
        loved: bool,
    ) {
        let _ = self.sender.send(Msg::SyncLove {
            artists,
            title,
            album,
            loved,
        });
    }

    pub fn disconnect(&self) {
        let _ = self.sender.send(Msg::Disconnect);
    }

    pub fn flush(&self) {
        let _ = self.sender.send(Msg::Flush);
    }

    pub async fn shutdown(&self) {
        let (done, wait) = oneshot::channel();
        if self.sender.send(Msg::Shutdown(done)).is_ok() {
            let _ = tokio::time::timeout(SHUTDOWN_FLUSH + Duration::from_secs(1), wait).await;
        }
    }
}

struct Actor {
    queue: ScrobbleQueue,
    tracker: PlayTracker,
    http: Http,
    enabled: bool,
    options: ScrobbleOptions,
    raw_url: String,
    base_url: Option<String>,
    url_error: Option<String>,
    token: Option<String>,
    username: Option<String>,
    token_rejected: bool,
    credentials_loaded: bool,
    awaiting_creds: Vec<QueuedScrobble>,
    pending_loves: Vec<PendingLove>,
    mbid_cache: HashMap<(String, String, String), Option<String>>,
    album_cache: HashMap<(String, String), String>,
    last_reported_pending: usize,
    consecutive_failures: u32,
    retry_after_ms: i64,
    on_event: EventCallback,
}

impl Actor {
    fn apply_proactive_rate_limit(&mut self, wait: Option<Duration>, now: i64) -> bool {
        let Some(wait) = wait else {
            return false;
        };
        let ms = i64::try_from(wait.as_millis()).unwrap_or(1_000).max(1_000);
        self.retry_after_ms = self.retry_after_ms.max(now + ms);
        true
    }

    fn remember_observed_album(&mut self, state: &LocalState) {
        let Some(track) = state.track.as_ref() else {
            return;
        };
        let raw_album = track.album.trim();
        if raw_album.is_empty() {
            return;
        }
        let Some(artist) = format_artist(&track.artists, self.options.all_artists) else {
            return;
        };
        let title = format_title(
            &track.title,
            self.options.strip_remaster_tags,
            self.options.strip_feat_tags,
        );
        if title.is_empty() {
            return;
        }
        let album = if self.options.strip_remaster_tags {
            clean_remaster_tag(raw_album)
        } else {
            raw_album.to_string()
        };
        if album.is_empty() {
            return;
        }
        if self.album_cache.len() >= MAX_MBID_CACHE {
            self.album_cache.clear();
        }
        self.album_cache.insert(
            (artist.to_ascii_lowercase(), title.to_ascii_lowercase()),
            album,
        );
    }

    fn emit(&self, event: ListenBrainzEvent) {
        (self.on_event)(event);
    }

    fn sync_pending_count(&mut self) {
        let len = self.queue.len();
        if len != self.last_reported_pending {
            self.last_reported_pending = len;
            self.emit(ListenBrainzEvent::PendingCount(len));
        }
    }

    fn parse_url(&mut self) {
        match normalize_endpoint_url(&self.raw_url) {
            Ok(url) => {
                self.base_url = Some(url);
                self.url_error = None;
            }
            Err(message) => {
                self.base_url = None;
                self.url_error = Some(message.to_string());
            }
        }
    }

    fn client(&self) -> Option<ListenBrainzClient> {
        let base_url = self.base_url.as_ref()?;
        let token = self.token.as_deref().filter(|s| !s.is_empty())?;
        Some(ListenBrainzClient::new(
            self.http.clone(),
            base_url.clone(),
            token.to_string(),
        ))
    }

    fn ready(&self) -> bool {
        self.enabled && !self.token_rejected && self.client().is_some()
    }

    fn next_wake_duration(&self, now: i64) -> Option<Duration> {
        let mut soonest_ms: Option<u64> = None;
        if self.ready() {
            if let Some(rem) = self.tracker.next_threshold_in_ms(now) {
                soonest_ms = Some(rem.max(50));
            }
            if !self.queue.is_empty() || !self.pending_loves.is_empty() {
                let wait = u64::try_from((self.retry_after_ms - now).max(0)).unwrap_or(0);
                soonest_ms = Some(match soonest_ms {
                    Some(existing) => existing.min(wait),
                    None => wait,
                });
            }
        }
        soonest_ms.map(Duration::from_millis)
    }

    async fn run(mut self, mut receiver: mpsc::UnboundedReceiver<Msg>) {
        self.parse_url();
        loop {
            let wake = self.next_wake_duration(now_ms());
            tokio::select! {
                message = receiver.recv() => match message {
                    None => break,
                    Some(Msg::Shutdown(done)) => {
                        let now = now_ms();
                        if let Some(finished) = self.tracker.finish(now)
                            && self.ready()
                        {
                            self.queue.push(finished);
                        }
                        self.retry_after_ms = 0;
                        let _ = tokio::time::timeout(SHUTDOWN_FLUSH, self.flush_all(now)).await;
                        self.queue.save();
                        let _ = done.send(());
                        break;
                    }
                    Some(msg) => self.handle(msg).await,
                },
                _ = async {
                    match wake {
                        Some(duration) => tokio::time::sleep(duration).await,
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    let now = now_ms();
                    self.check_active(now).await;
                    self.flush_all(now).await;
                }
            }
        }
        self.queue.save();
    }

    async fn handle(&mut self, msg: Msg) {
        let now = now_ms();
        match msg {
            Msg::Activate {
                enabled,
                url,
                options,
            } => {
                if let Some(path) = self.queue.path().map(PathBuf::from) {
                    self.queue = ScrobbleQueue::load(&path);
                }
                self.enabled = enabled;
                self.raw_url = url;
                self.parse_url();
                self.options = options;
                self.tracker.set_options(options);
                self.credentials_loaded = false;
                self.token_rejected = false;
                self.retry_after_ms = 0;
                self.last_reported_pending = usize::MAX;
                self.sync_pending_count();
            }
            Msg::Observe(state) => {
                self.remember_observed_album(&state);
                if let Some(finished) = self.tracker.observe(&state, now) {
                    if self.ready() {
                        self.queue.push(finished);
                        self.queue.save();
                        self.sync_pending_count();
                    } else if self.enabled && !self.credentials_loaded {
                        self.awaiting_creds.push(finished);
                        if self.awaiting_creds.len() > MAX_AWAITING_CREDS {
                            let excess = self.awaiting_creds.len() - MAX_AWAITING_CREDS;
                            self.awaiting_creds.drain(..excess);
                        }
                    }
                }
                self.check_active(now).await;
                if (!self.queue.is_empty() || !self.pending_loves.is_empty())
                    && now >= self.retry_after_ms
                {
                    self.flush_all(now).await;
                }
            }
            Msg::SetEnabled(enabled) => {
                self.enabled = enabled;
                if !enabled {
                    self.awaiting_creds.clear();
                    self.pending_loves.clear();
                } else {
                    self.retry_after_ms = 0;
                    if self.username.is_none() && self.client().is_some() && !self.token_rejected {
                        self.validate_now(now).await;
                    }
                    self.check_active(now).await;
                    self.flush_all(now).await;
                }
            }
            Msg::SetOptions(options) => {
                self.options = options;
                self.tracker.set_options(options);
                if !options.sync_loved {
                    self.pending_loves.clear();
                }
                self.check_active(now).await;
            }
            Msg::SetConfig { url, token } => {
                let token = token
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
                let changed = self.raw_url != url || self.token != token;
                self.raw_url = url;
                self.parse_url();
                self.token = token;
                if changed {
                    self.username = None;
                    self.token_rejected = false;
                    self.consecutive_failures = 0;
                    self.retry_after_ms = 0;
                    self.mbid_cache.clear();
                }
                if let Some(err) = &self.url_error {
                    self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::Error(
                        err.clone(),
                    )));
                } else if self.token.is_none() || changed {
                    self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::Disconnected));
                }
            }
            Msg::SetToken(token) => {
                let token = token
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
                if self.token != token {
                    self.token = token;
                    self.username = None;
                    self.token_rejected = false;
                    self.consecutive_failures = 0;
                    self.retry_after_ms = 0;
                }
                if self.enabled && self.client().is_some() {
                    self.validate_now(now).await;
                }
                self.check_active(now).await;
                self.flush_all(now).await;
            }
            Msg::CredentialsLoaded => {
                self.credentials_loaded = true;
                let pending = std::mem::take(&mut self.awaiting_creds);
                if self.ready() {
                    for item in pending {
                        self.queue.push(item);
                    }
                    self.queue.save();
                    self.sync_pending_count();
                    self.check_active(now).await;
                    self.flush_all(now).await;
                }
            }
            Msg::Validate => {
                self.validate_now(now).await;
                self.check_active(now).await;
                self.flush_all(now).await;
            }
            Msg::SyncLove {
                artists,
                title,
                album,
                loved,
            } => {
                if !self.enabled || !self.options.sync_loved {
                    return;
                }
                let Some(artist) = format_artist(&artists, self.options.all_artists) else {
                    return;
                };
                let track = format_title(
                    &title,
                    self.options.strip_remaster_tags,
                    self.options.strip_feat_tags,
                );
                if track.is_empty() {
                    return;
                }
                let album = album
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|raw| {
                        if self.options.strip_remaster_tags {
                            clean_remaster_tag(raw)
                        } else {
                            raw.to_string()
                        }
                    })
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        self.album_cache
                            .get(&(artist.to_ascii_lowercase(), track.to_ascii_lowercase()))
                            .cloned()
                    });
                self.pending_loves.retain(|entry| {
                    !(entry.artist.eq_ignore_ascii_case(&artist)
                        && entry.track.eq_ignore_ascii_case(&track))
                });
                self.pending_loves.push(PendingLove {
                    artist,
                    track,
                    album,
                    loved,
                });
                if self.pending_loves.len() > MAX_PENDING_LOVES {
                    let excess = self.pending_loves.len() - MAX_PENDING_LOVES;
                    self.pending_loves.drain(..excess);
                }
                if now >= self.retry_after_ms {
                    self.flush_loves(now).await;
                }
            }
            Msg::Disconnect => {
                self.token = None;
                self.username = None;
                self.token_rejected = false;
                self.awaiting_creds.clear();
                self.pending_loves.clear();
                self.mbid_cache.clear();
                self.album_cache.clear();
                self.consecutive_failures = 0;
                self.retry_after_ms = 0;
                self.queue.clear();
                self.queue.save();
                self.sync_pending_count();
                self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::Disconnected));
            }
            Msg::Flush => {
                self.retry_after_ms = 0;
                if self.enabled
                    && self.username.is_none()
                    && self.client().is_some()
                    && !self.token_rejected
                {
                    self.validate_now(now).await;
                }
                self.check_active(now).await;
                self.flush_all(now).await;
            }
            Msg::Shutdown(_) => {}
        }
    }

    async fn validate_now(&mut self, now: i64) {
        if let Some(err) = &self.url_error {
            self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::Error(
                err.clone(),
            )));
            return;
        }
        let Some(client) = self.client() else {
            self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::Error(
                "Enter your ListenBrainz user token first.".into(),
            )));
            return;
        };
        self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::Validating));
        match client.validate_token().await {
            Ok(username) => {
                self.username = Some(username.clone());
                self.token_rejected = false;
                self.consecutive_failures = 0;
                self.retry_after_ms = 0;
                self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::Connected {
                    username,
                }));
            }
            Err(ListenBrainzError::InvalidToken) => {
                self.username = None;
                self.token_rejected = true;
                self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::InvalidToken));
            }
            Err(error) => {
                self.handle_api_failure(&error, now);
                self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::Error(
                    error.user_message(),
                )));
            }
        }
    }

    async fn check_active(&mut self, now: i64) {
        if !self.ready() {
            return;
        }
        if let Some(track) = self.tracker.take_now_playing_at(now)
            && let Some(client) = self.client()
        {
            match client.playing_now_paced(&track).await {
                Ok(pace) => {
                    self.apply_proactive_rate_limit(pace, now);
                }
                Err(
                    error @ (ListenBrainzError::InvalidToken | ListenBrainzError::RateLimited(_)),
                ) => {
                    self.handle_api_failure(&error, now_ms());
                }
                Err(other) => {
                    log::debug!("ListenBrainz playing_now skipped: {}", other.user_message());
                }
            }
        }
        if self.ready()
            && let Some(scrobble) = self.tracker.take_scrobble_if_ready(now)
        {
            self.queue.push(scrobble);
            self.queue.save();
            self.sync_pending_count();
            self.flush_all(now).await;
        }
    }

    async fn flush_all(&mut self, now: i64) {
        self.flush_queue(now).await;
        self.flush_loves(now).await;
    }

    async fn flush_queue(&mut self, now: i64) {
        if !self.ready() || self.queue.is_empty() || now < self.retry_after_ms {
            return;
        }
        let mut max_batch = MAX_BATCH;
        while self.ready() && !self.queue.is_empty() {
            let Some(client) = self.client() else {
                return;
            };
            let next = self.queue.next_batch();
            let count = next.len().min(max_batch);
            let batch: Vec<QueuedScrobble> = next[..count].to_vec();
            let last_summary = batch.last().map(QueuedScrobble::summary);
            match client.submit_batch_paced(&batch).await {
                Ok(pace) => {
                    self.consecutive_failures = 0;
                    self.retry_after_ms = 0;
                    self.queue.ack_batch(count);
                    self.queue.save();
                    self.sync_pending_count();
                    if let Some(summary) = last_summary {
                        self.emit(ListenBrainzEvent::LastScrobbled(summary));
                    }
                    max_batch = MAX_BATCH;
                    if self.apply_proactive_rate_limit(pace, now_ms()) {
                        break;
                    }
                }
                Err(error) if error.is_permanent_client_error() => {
                    if count > 1 {
                        // Bisect the failing batch so valid scrobbles still
                        // succeed and only rejected entries are dropped.
                        max_batch = count / 2;
                        continue;
                    }
                    let rejected = &batch[0];
                    log::warn!(
                        "ListenBrainz permanently rejected scrobble {} - {}; dropping: {}",
                        rejected.artist,
                        rejected.track,
                        error.user_message()
                    );
                    self.consecutive_failures = 0;
                    self.retry_after_ms = 0;
                    self.queue.ack_batch(1);
                    self.queue.save();
                    self.sync_pending_count();
                    max_batch = MAX_BATCH;
                }
                Err(error) => {
                    self.handle_api_failure(&error, now);
                    break;
                }
            }
        }
    }

    async fn flush_loves(&mut self, now: i64) {
        if !self.ready()
            || !self.options.sync_loved
            || self.pending_loves.is_empty()
            || now < self.retry_after_ms
        {
            return;
        }
        while self.ready() && !self.pending_loves.is_empty() {
            let Some(client) = self.client() else {
                return;
            };
            let next = self.pending_loves[0].clone();
            let key = (
                next.artist.to_ascii_lowercase(),
                next.track.to_ascii_lowercase(),
                next.album
                    .as_deref()
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default(),
            );
            let mbid = if let Some(cached) = self.mbid_cache.get(&key) {
                cached.clone()
            } else {
                match client
                    .lookup_recording_mbid_paced(&next.artist, &next.track, next.album.as_deref())
                    .await
                {
                    Ok((found, pace)) => {
                        if self.mbid_cache.len() >= MAX_MBID_CACHE {
                            self.mbid_cache.clear();
                        }
                        self.mbid_cache.insert(key, found.clone());
                        let paused = self.apply_proactive_rate_limit(pace, now_ms());
                        if found.is_none() {
                            self.pending_loves.remove(0);
                            if paused {
                                break;
                            }
                            continue;
                        }
                        if paused {
                            break;
                        }
                        found
                    }
                    Err(ListenBrainzError::Unsupported) => {
                        // Server does not expose metadata lookup; skip love feedback cleanly.
                        self.pending_loves.clear();
                        return;
                    }
                    Err(error) => {
                        self.handle_api_failure(&error, now);
                        return;
                    }
                }
            };
            let Some(mbid) = mbid else {
                // No MusicBrainz recording match; drop cleanly rather than looping forever.
                self.pending_loves.remove(0);
                continue;
            };
            match client.set_love_paced(&mbid, next.loved).await {
                Ok(pace) => {
                    self.pending_loves.remove(0);
                    self.consecutive_failures = 0;
                    self.retry_after_ms = 0;
                    if self.apply_proactive_rate_limit(pace, now_ms()) {
                        break;
                    }
                }
                Err(ListenBrainzError::Unsupported) => {
                    self.pending_loves.remove(0);
                    self.consecutive_failures = 0;
                    self.retry_after_ms = 0;
                }
                Err(error) if error.is_permanent_client_error() => {
                    log::warn!(
                        "ListenBrainz love/unlove rejected for {} - {}; dropping: {}",
                        next.artist,
                        next.track,
                        error.user_message()
                    );
                    self.pending_loves.remove(0);
                }
                Err(error) => {
                    self.handle_api_failure(&error, now);
                    break;
                }
            }
        }
    }

    fn handle_api_failure(&mut self, error: &ListenBrainzError, now: i64) {
        match error {
            ListenBrainzError::InvalidToken => {
                log::warn!("ListenBrainz rejected user token; stopping retries until updated");
                self.username = None;
                self.token_rejected = true;
                self.consecutive_failures = 0;
                self.retry_after_ms = 0;
                self.emit(ListenBrainzEvent::Status(ListenBrainzStatus::InvalidToken));
            }
            ListenBrainzError::RateLimited(Some(wait)) => {
                self.consecutive_failures = self.consecutive_failures.saturating_add(1);
                let ms = i64::try_from(wait.as_millis()).unwrap_or(60_000);
                self.retry_after_ms = now + ms.max(1_000);
            }
            ListenBrainzError::RateLimited(None)
            | ListenBrainzError::Transient(_)
            | ListenBrainzError::Network => {
                self.consecutive_failures = self.consecutive_failures.saturating_add(1);
                self.retry_after_ms = now + backoff_ms(self.consecutive_failures);
            }
            other => {
                self.consecutive_failures = self.consecutive_failures.saturating_add(1);
                self.retry_after_ms = now + backoff_ms(self.consecutive_failures);
                log::warn!("ListenBrainz submission failed: {}", other.user_message());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::api::models::ArtistRef;
    use crate::tidal_engine::{LocalTrack, Playback};

    struct RecordedRequest {
        method: String,
        path: String,
        auth: String,
        body: String,
    }

    struct MockServer {
        url: String,
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
        handle: tokio::task::JoinHandle<()>,
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.handle.abort();
        }
    }

    async fn spawn_mock(
        handler: impl Fn(&RecordedRequest, usize) -> (u16, String, Vec<(String, String)>)
        + Send
        + Sync
        + 'static,
    ) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);
        let handler = Arc::new(handler);
        let handle = tokio::spawn(async move {
            let mut index = 0usize;
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut content_length: Option<usize> = None;
                let mut header_end: Option<usize> = None;
                loop {
                    let n = match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&buf[..pos]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.eq_ignore_ascii_case("content-length")
                            {
                                content_length = v.trim().parse::<usize>().ok();
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        let expected = content_length.unwrap_or(0);
                        if buf.len() >= end + expected {
                            break;
                        }
                    }
                }
                let header_str = header_end
                    .map(|end| String::from_utf8_lossy(&buf[..end]).into_owned())
                    .unwrap_or_default();
                let mut lines = header_str.lines();
                let first = lines.next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("GET").to_string();
                let path = parts.next().unwrap_or("/").to_string();
                let mut auth = String::new();
                for line in lines {
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("authorization")
                    {
                        auth = v.trim().to_string();
                    }
                }
                let body = header_end
                    .map(|end| String::from_utf8_lossy(&buf[end..]).into_owned())
                    .unwrap_or_default();
                let rec = RecordedRequest {
                    method,
                    path,
                    auth,
                    body,
                };
                let (status, resp_body, extra_headers) = handler(&rec, index);
                req_log.lock().unwrap().push(rec);
                index += 1;
                let mut extra = String::new();
                for (k, v) in extra_headers {
                    extra.push_str(&format!("{k}: {v}\r\n"));
                }
                let reply = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        MockServer {
            url: format!("http://{addr}"),
            requests,
            handle,
        }
    }

    #[test]
    fn endpoint_url_normalization_and_debug_redaction() {
        assert_eq!(normalize_endpoint_url("").unwrap(), DEFAULT_API_URL);
        assert_eq!(
            normalize_endpoint_url("https://api.listenbrainz.org/1/submit-listens").unwrap(),
            DEFAULT_API_URL
        );
        assert_eq!(
            normalize_endpoint_url("https://maloja.example.com/apis/listenbrainz/1/").unwrap(),
            "https://maloja.example.com/apis/listenbrainz"
        );
        assert_eq!(
            normalize_endpoint_url("http://127.0.0.1:42010/").unwrap(),
            "http://127.0.0.1:42010"
        );
        assert!(normalize_endpoint_url("http://remote.example.com").is_err());
        assert!(normalize_endpoint_url("ftp://api.listenbrainz.org").is_err());
        assert_eq!(
            profile_url("", "alice"),
            Some("https://listenbrainz.org/user/alice/".into())
        );
        assert_eq!(profile_url("https://maloja.example.com", "alice"), None);

        let client = ListenBrainzClient::new(
            Http::default(),
            DEFAULT_API_URL.into(),
            "super-secret-lb-token".into(),
        );
        assert!(!format!("{client:?}").contains("super-secret-lb-token"));
    }

    #[tokio::test]
    async fn validates_token_submits_playing_now_single_and_love_feedback() {
        let server = spawn_mock(|req, _| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/1/validate-token") => (
                200,
                r#"{"code":200,"message":"Token valid.","valid":true,"user_name":"listener42"}"#
                    .into(),
                vec![],
            ),
            ("POST", "/1/submit-listens") => (200, r#"{"status":"ok"}"#.into(), vec![]),
            ("GET", p) if p.starts_with("/1/metadata/lookup/") => (
                200,
                r#"{"recording_mbid":"9f24c0f7-a644-4074-8fbd-a1dba03de129"}"#.into(),
                vec![],
            ),
            ("POST", "/1/feedback/recording-feedback") => {
                (200, r#"{"status":"ok"}"#.into(), vec![])
            }
            _ => (404, r#"{"error":"not found"}"#.into(), vec![]),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lb-full-flow-test");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("listenbrainz_queue.json");
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let opts = ScrobbleOptions {
            sync_loved: true,
            ..ScrobbleOptions::default()
        };
        let scrobbler = ListenBrainzScrobbler::spawn(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            true,
            server.url.clone(),
            opts,
            false,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_token(Some("lb-secret-tok".into()));

        let mut connected_user = None;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while connected_user.is_none() && tokio::time::Instant::now() < deadline {
            if let Ok(Some(ListenBrainzEvent::Status(ListenBrainzStatus::Connected { username }))) =
                tokio::time::timeout(Duration::from_millis(200), ev_rx.recv()).await
            {
                connected_user = Some(username);
            }
        }
        assert_eq!(connected_user.as_deref(), Some("listener42"));

        let track = LocalTrack {
            uri: "tidal:track:101".into(),
            title: "Digital Love".into(),
            artists: vec![ArtistRef {
                name: "Daft Punk".into(),
                ..ArtistRef::default()
            }],
            album: "Discovery".into(),
            album_artist: Some("Daft Punk".into()),
            track_number: Some(3),
            isrc: Some("GBDUW0000059".into()),
            duration_ms: 40_000,
            ..LocalTrack::default()
        };
        let mut state = LocalState {
            track: Some(track.clone()),
            track_sequence: 1,
            playback: Playback::Playing,
            loading: false,
            position_ms: 0,
            ..LocalState::default()
        };
        scrobbler.observe(&state);
        state.position_ms = 22_000;
        scrobbler.observe(&state);
        scrobbler.sync_love(track.artists.clone(), track.title.clone(), true);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while server.requests.lock().unwrap().len() < 5 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        scrobbler.shutdown().await;

        let reqs = server.requests.lock().unwrap();
        assert!(reqs.iter().all(|r| r.auth == "Token lb-secret-tok"));
        let submits: Vec<Value> = reqs
            .iter()
            .filter(|r| r.path == "/1/submit-listens")
            .map(|r| serde_json::from_str(&r.body).unwrap())
            .collect();
        let np = submits
            .iter()
            .find(|v| v["listen_type"] == "playing_now")
            .expect("playing_now sent");
        assert_eq!(
            np["payload"][0]["track_metadata"]["artist_name"],
            "Daft Punk"
        );
        assert_eq!(
            np["payload"][0]["track_metadata"]["additional_info"]["isrc"],
            "GBDUW0000059"
        );
        assert_eq!(
            np["payload"][0]["track_metadata"]["additional_info"]["tracknumber"],
            3
        );
        assert_eq!(
            np["payload"][0]["track_metadata"]["additional_info"]["release_artist_name"],
            "Daft Punk"
        );

        let single = submits
            .iter()
            .find(|v| v["listen_type"] == "single")
            .expect("single listen submitted");
        assert!(single["payload"][0]["listened_at"].as_i64().is_some());

        let feedback = reqs
            .iter()
            .find(|r| r.path == "/1/feedback/recording-feedback")
            .expect("recording feedback sent");
        let fb_json: Value = serde_json::from_str(&feedback.body).unwrap();
        assert_eq!(
            fb_json["recording_mbid"],
            "9f24c0f7-a644-4074-8fbd-a1dba03de129"
        );
        assert_eq!(fb_json["score"], 1);
        assert!(!queue_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn invalid_token_halts_retries_and_preserves_offline_queue_and_imports_batch() {
        let server = spawn_mock(|req, _| {
            if req.auth == "Token bad-token" {
                return (
                    401,
                    r#"{"code":401,"error":"Invalid token"}"#.into(),
                    vec![],
                );
            }
            match req.path.as_str() {
                "/1/validate-token" => (
                    200,
                    r#"{"valid":true,"user_name":"recovered"}"#.into(),
                    vec![],
                ),
                "/1/submit-listens" => (200, r#"{"status":"ok"}"#.into(), vec![]),
                _ => (404, "{}".into(), vec![]),
            }
        })
        .await;

        let dir = crate::paths::unique_test_dir("lb-invalid-tok-test");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("listenbrainz_queue.json");
        let mut seed = ScrobbleQueue::load(&queue_path);
        for i in 0..2i64 {
            seed.push(QueuedScrobble {
                artist: "Artist".into(),
                track: format!("Queued {i}"),
                timestamp: 1_760_000_000 + i * 200,
                duration_secs: 180,
                ..QueuedScrobble::default()
            });
        }
        seed.save();

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let scrobbler = ListenBrainzScrobbler::spawn(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            true,
            server.url.clone(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_token(Some("bad-token".into()));
        scrobbler.set_credentials_loaded();

        let mut saw_invalid = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !saw_invalid && tokio::time::Instant::now() < deadline {
            if let Ok(Some(ListenBrainzEvent::Status(ListenBrainzStatus::InvalidToken))) =
                tokio::time::timeout(Duration::from_millis(200), ev_rx.recv()).await
            {
                saw_invalid = true;
            }
        }
        assert!(saw_invalid);
        // Queue must survive invalid token.
        assert_eq!(ScrobbleQueue::load(&queue_path).len(), 2);

        // Replacing with valid token imports the queued batch with listen_type="import".
        scrobbler.set_token(Some("good-token".into()));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while queue_path.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        scrobbler.shutdown().await;
        assert!(!queue_path.exists());

        let reqs = server.requests.lock().unwrap();
        let import_req = reqs
            .iter()
            .find(|r| r.path == "/1/submit-listens" && r.auth == "Token good-token")
            .expect("queued listens imported after token fix");
        let parsed: Value = serde_json::from_str(&import_req.body).unwrap();
        assert_eq!(parsed["listen_type"], "import");
        assert_eq!(parsed["payload"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn set_config_change_while_connected_emits_disconnected() {
        let dir = crate::paths::unique_test_dir("lb-set-config-disconnect");
        let _ = std::fs::remove_dir_all(&dir);
        let server = spawn_mock(|req, _| match req.path.as_str() {
            "/1/validate-token" => (
                200,
                r#"{"code":200,"message":"Token valid.","valid":true,"user_name":"alice"}"#.into(),
                vec![],
            ),
            _ => (404, "{}".into(), vec![]),
        })
        .await;
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let scrobbler = ListenBrainzScrobbler::spawn(
            dir.join("lb-queue.json"),
            Http::new(reqwest::Client::new()),
            true,
            server.url.clone(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_token(Some("good-token".into()));
        scrobbler.set_credentials_loaded();
        let mut connected = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !connected && tokio::time::Instant::now() < deadline {
            if let Ok(Some(ListenBrainzEvent::Status(ListenBrainzStatus::Connected { username }))) =
                tokio::time::timeout(Duration::from_millis(200), ev_rx.recv()).await
                && username == "alice"
            {
                connected = true;
            }
        }
        assert!(connected, "must connect first");

        // Changing config while keeping a non-empty token clears the session
        // and must emit Disconnected so the UI never shows stale Connected status.
        scrobbler.set_config(server.url.clone(), Some("different-token".into()));
        let mut saw_disconnected = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !saw_disconnected && tokio::time::Instant::now() < deadline {
            if let Ok(Some(ListenBrainzEvent::Status(ListenBrainzStatus::Disconnected))) =
                tokio::time::timeout(Duration::from_millis(200), ev_rx.recv()).await
            {
                saw_disconnected = true;
            }
        }
        scrobbler.shutdown().await;
        assert!(
            saw_disconnected,
            "SetConfig changing token/url must emit Disconnected"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn permanent_love_400_is_dropped_without_stalling_subsequent_loves() {
        let server = spawn_mock(|req, _| {
            if req.path == "/1/validate-token" {
                return (200, r#"{"valid":true,"user_name":"alice"}"#.into(), vec![]);
            }
            if req.path.starts_with("/1/metadata/lookup/") {
                if req.path.contains("Bad%20Love") {
                    return (
                        200,
                        r#"{"recording_mbid":"11111111-1111-1111-1111-111111111111"}"#.into(),
                        vec![],
                    );
                }
                return (
                    200,
                    r#"{"recording_mbid":"22222222-2222-2222-2222-222222222222"}"#.into(),
                    vec![],
                );
            }
            if req.path == "/1/feedback/recording-feedback" {
                let body: Value = serde_json::from_str(&req.body).unwrap_or(Value::Null);
                if body["recording_mbid"] == "11111111-1111-1111-1111-111111111111" {
                    return (
                        400,
                        r#"{"code":400,"error":"Invalid recording MBID"}"#.into(),
                        vec![],
                    );
                }
                return (200, r#"{"status":"ok"}"#.into(), vec![]);
            }
            (404, "{}".into(), vec![])
        })
        .await;

        let dir = crate::paths::unique_test_dir("lb-love-400-test");
        let _ = std::fs::remove_dir_all(&dir);
        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let scrobbler = ListenBrainzScrobbler::spawn(
            dir.join("lb_queue.json"),
            Http::new(reqwest::Client::new()),
            true,
            server.url.clone(),
            ScrobbleOptions {
                sync_loved: true,
                ..ScrobbleOptions::default()
            },
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_token(Some("good-token".into()));
        scrobbler.set_credentials_loaded();

        scrobbler.sync_love(
            vec![ArtistRef {
                name: "Artist A".into(),
                ..Default::default()
            }],
            "Bad Love".into(),
            true,
        );
        scrobbler.sync_love(
            vec![ArtistRef {
                name: "Artist B".into(),
                ..Default::default()
            }],
            "Good Love".into(),
            true,
        );
        scrobbler.flush();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut loved_good = false;
        while tokio::time::Instant::now() < deadline {
            loved_good = server.requests.lock().unwrap().iter().any(|r| {
                r.path == "/1/feedback/recording-feedback"
                    && r.body.contains("22222222-2222-2222-2222-222222222222")
            });
            if loved_good {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        scrobbler.shutdown().await;
        assert!(
            loved_good,
            "valid love after a 400 recording-feedback rejection must still flush"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn permanent_scrobble_400_bisects_batch_and_drops_only_rejected_entry() {
        let accepted = Arc::new(Mutex::new(Vec::<String>::new()));
        let accepted_clone = Arc::clone(&accepted);
        let server = spawn_mock(move |req, _| match req.path.as_str() {
            "/1/validate-token" => (200, r#"{"valid":true,"user_name":"alice"}"#.into(), vec![]),
            "/1/submit-listens" => {
                let body: Value = serde_json::from_str(&req.body).unwrap_or(Value::Null);
                let tracks: Vec<String> = body["payload"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| {
                        entry["track_metadata"]["track_name"]
                            .as_str()
                            .map(str::to_string)
                    })
                    .collect();
                if tracks.iter().any(|t| t == "Bad Track") {
                    return (
                        400,
                        r#"{"code":400,"error":"Invalid listen metadata"}"#.into(),
                        vec![],
                    );
                }
                accepted_clone.lock().unwrap().extend(tracks);
                (200, r#"{"status":"ok"}"#.into(), vec![])
            }
            _ => (404, "{}".into(), vec![]),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lb-scrobble-400-bisect-test");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("lb_queue.json");
        let mut seed = ScrobbleQueue::load(&queue_path);
        for (i, title) in ["Good 1", "Bad Track", "Good 2"].into_iter().enumerate() {
            seed.push(QueuedScrobble {
                artist: "Artist".into(),
                track: title.into(),
                timestamp: 1_760_000_000 + (i as i64) * 200,
                duration_secs: 180,
                ..QueuedScrobble::default()
            });
        }
        seed.save();
        assert!(queue_path.exists());

        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let scrobbler = ListenBrainzScrobbler::spawn(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            true,
            server.url.clone(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_token(Some("good-token".into()));
        scrobbler.set_credentials_loaded();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while queue_path.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        scrobbler.shutdown().await;

        assert!(
            !queue_path.exists(),
            "queue must drain after bisecting and dropping the rejected listen"
        );
        assert_eq!(
            *accepted.lock().unwrap(),
            vec!["Good 1".to_string(), "Good 2".to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn listenbrainz_submits_extended_additional_info_and_honors_remaining_zero_rate_limit() {
        let submit_times = Arc::new(Mutex::new(Vec::<std::time::Instant>::new()));
        let submit_times_clone = Arc::clone(&submit_times);
        let server = spawn_mock(move |req, _| match req.path.as_str() {
            "/1/validate-token" => (200, r#"{"valid":true,"user_name":"alice"}"#.into(), vec![]),
            "/1/submit-listens" => {
                let mut times = submit_times_clone.lock().unwrap();
                let call_idx = times.len();
                times.push(std::time::Instant::now());
                let headers = if call_idx == 0 {
                    vec![
                        ("X-RateLimit-Remaining".into(), "0".into()),
                        ("X-RateLimit-Reset-In".into(), "1".into()),
                    ]
                } else {
                    vec![("X-RateLimit-Remaining".into(), "10".into())]
                };
                (200, r#"{"status":"ok"}"#.into(), headers)
            }
            _ => (404, "{}".into(), vec![]),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lb-ext-meta-ratelimit");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("lb_queue.json");
        let mut seed = ScrobbleQueue::load(&queue_path);
        // 51 items forces two batches (50 + 1) so we verify proactive pausing
        // between batch 1 (`X-RateLimit-Remaining: 0`, `Reset-In: 1`) and batch 2.
        for i in 0..51u32 {
            let local = LocalTrack {
                uri: format!("tidal:track:{}", 500 + i),
                title: format!("Track {i}"),
                artists: vec![
                    ArtistRef {
                        name: "Daft Punk".into(),
                        ..ArtistRef::default()
                    },
                    ArtistRef {
                        name: "Pharrell Williams".into(),
                        ..ArtistRef::default()
                    },
                ],
                album: "Random Access Memories".into(),
                album_artist: Some("Daft Punk".into()),
                track_number: Some(i + 1),
                disc_number: Some(2),
                isrc: Some("USQX91300108".into()),
                duration_ms: 41_234,
                ..LocalTrack::default()
            };
            let track = ScrobbleTrack::from_local(&local).unwrap();
            seed.push(QueuedScrobble::from_track(
                &track,
                1_760_000_000 + i64::from(i) * 60,
            ));
        }
        seed.save();

        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let scrobbler = ListenBrainzScrobbler::spawn(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            true,
            server.url.clone(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_token(Some("good-token".into()));
        scrobbler.set_credentials_loaded();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while queue_path.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        scrobbler.shutdown().await;

        assert!(
            !queue_path.exists(),
            "both batches must drain after reset window"
        );
        let times = submit_times.lock().unwrap();
        assert_eq!(times.len(), 2, "expected 2 batches (50 + 1)");
        assert!(
            times[1].duration_since(times[0]) >= Duration::from_millis(800),
            "batch 2 must pause for X-RateLimit-Reset-In after Remaining: 0, gap={:?}",
            times[1].duration_since(times[0])
        );

        let reqs = server.requests.lock().unwrap();
        let first_submit: Value = serde_json::from_str(
            &reqs
                .iter()
                .find(|r| r.path == "/1/submit-listens")
                .unwrap()
                .body,
        )
        .unwrap();
        let info = &first_submit["payload"][0]["track_metadata"]["additional_info"];
        assert_eq!(info["duration_ms"], 41_234);
        assert_eq!(info["discnumber"], 2);
        assert_eq!(info["origin_url"], "https://tidal.com/browse/track/500");
        assert_eq!(
            info["artist_names"],
            json!(["Daft Punk", "Pharrell Williams"])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn listenbrainz_love_lookup_passes_release_name_and_falls_back_without_it() {
        let server = spawn_mock(|req, _| match req.path.as_str() {
            "/1/validate-token" => (200, r#"{"valid":true,"user_name":"alice"}"#.into(), vec![]),
            p if p.starts_with("/1/metadata/lookup/") => {
                if p.contains("recording_name=Exact%20Album%20Hit") {
                    if p.contains("release_name=Observed%20Album") {
                        return (
                            200,
                            r#"{"recording_mbid":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"}"#.into(),
                            vec![],
                        );
                    }
                    return (200, "{}".into(), vec![]);
                }
                if p.contains("recording_name=Fallback%20Track") {
                    if p.contains("release_name=") {
                        return (200, "{}".into(), vec![]);
                    }
                    return (
                        200,
                        r#"{"recording_mbid":"bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"}"#.into(),
                        vec![],
                    );
                }
                (200, "{}".into(), vec![])
            }
            "/1/feedback/recording-feedback" => (200, r#"{"status":"ok"}"#.into(), vec![]),
            _ => (404, "{}".into(), vec![]),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lb-love-release-fallback");
        let _ = std::fs::remove_dir_all(&dir);
        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let scrobbler = ListenBrainzScrobbler::spawn(
            dir.join("lb_queue.json"),
            Http::new(reqwest::Client::new()),
            true,
            server.url.clone(),
            ScrobbleOptions {
                sync_loved: true,
                ..ScrobbleOptions::default()
            },
            false,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_token(Some("good-token".into()));

        // Observe a track so album_cache supplies release_name even via the
        // existing 3-arg `sync_love(artists, title, loved)` API.
        let observed = LocalTrack {
            uri: "tidal:track:701".into(),
            title: "Exact Album Hit".into(),
            artists: vec![ArtistRef {
                name: "Artist One".into(),
                ..ArtistRef::default()
            }],
            album: "Observed Album".into(),
            duration_ms: 180_000,
            ..LocalTrack::default()
        };
        scrobbler.observe(&LocalState {
            track: Some(observed.clone()),
            track_sequence: 1,
            playback: Playback::Paused,
            ..LocalState::default()
        });
        scrobbler.sync_love(observed.artists.clone(), observed.title.clone(), true);

        // Explicit album lookup misses with release_name and falls back to without it.
        scrobbler.sync_love_with_album(
            vec![ArtistRef {
                name: "Artist Two".into(),
                ..ArtistRef::default()
            }],
            "Fallback Track".into(),
            Some("Rare Compilation".into()),
            true,
        );

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            let fb_count = server
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.path == "/1/feedback/recording-feedback")
                .count();
            if fb_count >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        scrobbler.shutdown().await;

        let reqs = server.requests.lock().unwrap();
        let lookups: Vec<&str> = reqs
            .iter()
            .filter(|r| r.path.starts_with("/1/metadata/lookup/"))
            .map(|r| r.path.as_str())
            .collect();
        assert!(
            lookups.iter().any(|p| p.contains("Exact%20Album%20Hit")
                && p.contains("release_name=Observed%20Album")),
            "expected album_cache to supply release_name; lookups={lookups:?}"
        );
        assert!(
            lookups
                .iter()
                .any(|p| p.contains("Fallback%20Track")
                    && p.contains("release_name=Rare%20Compilation")),
            "expected first fallback attempt with release_name; lookups={lookups:?}"
        );
        assert!(
            lookups
                .iter()
                .any(|p| p.contains("Fallback%20Track") && !p.contains("release_name=")),
            "expected fallback retry without release_name; lookups={lookups:?}"
        );
        let feedback_bodies: Vec<&str> = reqs
            .iter()
            .filter(|r| r.path == "/1/feedback/recording-feedback")
            .map(|r| r.body.as_str())
            .collect();
        assert!(
            feedback_bodies
                .iter()
                .any(|b| b.contains("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"))
        );
        assert!(
            feedback_bodies
                .iter()
                .any(|b| b.contains("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
