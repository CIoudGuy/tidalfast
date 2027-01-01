//! Native Last.fm scrobbler (off by default).
//!
//! Supports both:
//! - Direct BYOK mode using the listener's own Last.fm API key and shared
//!   secret (signed locally with MD5 `api_sig`; secret stays only in memory and
//!   the platform credential store, never in `settings.json` or logs).
//! - Optional compile-time signing-proxy mode (`TIDALFAST_LASTFM_PROXY_URL`),
//!   allowing one-click Connect without entering personal API credentials while
//!   still letting listeners override with their own key if they prefer.
//!
//! Shares [`crate::scrobble::PlayTracker`] and [`crate::scrobble::ScrobbleQueue`]
//! with [`crate::listenbrainz`] for accurate active listening time, replay and
//! pause-resume handling, tag cleanup, and atomic zero-idle-I/O persistence.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use md5::{Digest, Md5};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::credentials::LastFmSession;
use crate::http::Http;
use crate::tidal_engine::LocalState;

pub use crate::scrobble::{
    DEFAULT_SCROBBLE_PERCENT, FIRST_BACKOFF_MS, MAX_BACKOFF_MS, MAX_BATCH, MAX_QUEUE,
    MAX_SCROBBLE_PERCENT, MAX_SCROBBLE_THRESHOLD_MS, MIN_SCROBBLE_PERCENT, MIN_TRACK_MS,
    PlayTracker, QueuedScrobble, ScrobbleOptions, ScrobbleQueue, ScrobbleSummary, ScrobbleTrack,
    backoff_ms, clean_remaster_tag, format_title, scrobble_threshold_ms,
    scrobble_threshold_ms_with, strip_feat_tag,
};

/// Official Last.fm 2.0 API endpoint.
pub const API_URL: &str = "https://ws.audioscrobbler.com/2.0/";
/// Last.fm page where listeners create their own API account.
pub const API_KEY_CREATE_URL: &str = "https://www.last.fm/api/account/create";
/// Last.fm ignores scrobbles older than 14 days.
pub const MAX_SCROBBLE_AGE_SECS: i64 = 14 * 24 * 60 * 60;
/// Optional compile-time signing proxy base URL (e.g. a Cloudflare Worker).
const BUILD_PROXY_URL: Option<&str> = option_env!("TIDALFAST_LASTFM_PROXY_URL");
/// Interval between `auth.getSession` polls during browser authorization.
const AUTH_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// Maximum duration to wait for the user to approve the token in the browser.
const AUTH_POLL_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Bounded flush wait on application shutdown.
const SHUTDOWN_FLUSH: Duration = Duration::from_secs(4);
/// Cap on startup plays held while async keyring restore is still running.
const MAX_AWAITING_CREDS: usize = 8;
/// Cap on in-memory love/unlove operations queued during network outages.
const MAX_PENDING_LOVES: usize = 200;

/// Returns the trimmed compile-time signing proxy base URL, if built with one.
pub fn build_proxy_url() -> Option<&'static str> {
    BUILD_PROXY_URL
        .map(str::trim)
        .filter(|url| url.starts_with("https://"))
        .map(|url| url.trim_end_matches('/'))
}

/// Whether this build includes a Last.fm signing proxy for one-click Connect.
pub fn proxy_available() -> bool {
    build_proxy_url().is_some()
}

/// Builds a listener's public Last.fm profile URL.
pub fn profile_url(username: &str) -> String {
    format!(
        "https://www.last.fm/user/{}",
        urlencoding::encode(username.trim())
    )
}

/// Connection state surfaced to Settings UI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LastFmStatus {
    #[default]
    Disconnected,
    Authorizing,
    Connected {
        username: String,
    },
    /// Last.fm rejected the session key (error 9); retries stopped until reconnect.
    SessionExpired,
    /// Permanent auth/configuration error or authorization failure.
    Error(String),
}

/// Events sent from the scrobbler actor back to the backend worker.
#[derive(Clone, PartialEq, Eq)]
pub enum ScrobblerEvent {
    Status(LastFmStatus),
    AuthUrl(String),
    Connected(LastFmSession),
    SessionInvalidated,
    Disconnected,
    PendingCount(usize),
    LastScrobbled(ScrobbleSummary),
}

impl fmt::Debug for ScrobblerEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(status) => f.debug_tuple("Status").field(status).finish(),
            Self::AuthUrl(_) => f.write_str("AuthUrl(<redacted>)"),
            Self::Connected(session) => f
                .debug_struct("Connected")
                .field("username", &session.username)
                .field("key", &"<redacted>")
                .finish(),
            Self::SessionInvalidated => f.write_str("SessionInvalidated"),
            Self::Disconnected => f.write_str("Disconnected"),
            Self::PendingCount(count) => f.debug_tuple("PendingCount").field(count).finish(),
            Self::LastScrobbled(summary) => f.debug_tuple("LastScrobbled").field(summary).finish(),
        }
    }
}

/// Builds the browser authorization URL with properly URL-encoded parameters.
pub fn auth_url(api_key: &str, token: &str) -> String {
    format!(
        "https://www.last.fm/api/auth/?api_key={}&token={}",
        urlencoding::encode(api_key),
        urlencoding::encode(token),
    )
}

/// Computes Last.fm's MD5 `api_sig` over sorted request parameters plus `secret`.
///
/// Per Last.fm's specification, `format` and `callback` are excluded from the
/// signature.
pub fn api_sig(params: &[(&str, &str)], secret: &str) -> String {
    let mut sorted: Vec<(&str, &str)> = params
        .iter()
        .copied()
        .filter(|(k, _)| *k != "format" && *k != "callback")
        .collect();
    sorted.sort_unstable_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(b.1)));
    let mut hasher = Md5::new();
    for (k, v) in sorted {
        hasher.update(k.as_bytes());
        hasher.update(v.as_bytes());
    }
    hasher.update(secret.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Errors returned by Last.fm API calls. Never carries secrets or session keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LastFmError {
    /// Error 14: user has not authorized the token in the browser yet.
    TokenNotAuthorized,
    /// Error 4: invalid authentication / signature / token.
    AuthFailed,
    /// Error 9: session key is invalid or revoked; must reconnect.
    InvalidSession,
    /// Errors 10 or 26: invalid or suspended API key.
    InvalidApiKey,
    /// HTTP 429 or API error 29 (rate limit), carrying parsed `Retry-After` if present.
    RateLimited(Option<Duration>),
    /// Errors 8, 11, 16 or HTTP 5xx: temporary; retry with backoff.
    Transient(u32),
    /// Authorization poll timed out before approval.
    AuthTimeout,
    /// Other non-transient Last.fm API error.
    Api { code: u32, message: String },
    /// Unexpected non-JSON HTTP 4xx status.
    Http(u16),
    /// Network, proxy, offline-mode, or response-parsing failure.
    Network,
}

impl LastFmError {
    pub fn user_message(&self) -> String {
        match self {
            Self::InvalidSession => "Session expired".into(),
            Self::InvalidApiKey | Self::AuthFailed => "Invalid Last.fm API key or secret.".into(),
            Self::AuthTimeout => "Last.fm authorization timed out.".into(),
            Self::TokenNotAuthorized => "Waiting for Last.fm...".into(),
            Self::RateLimited(_) => "Last.fm rate limit reached. Retrying shortly.".into(),
            Self::Transient(_) | Self::Network => "Could not reach Last.fm.".into(),
            Self::Http(status) => format!("Last.fm returned HTTP {status}."),
            Self::Api { code, message } => {
                if message.is_empty() {
                    format!("Last.fm error {code}.")
                } else {
                    format!("Last.fm error {code}: {message}")
                }
            }
        }
    }

    /// Whether Last.fm permanently rejected the submitted payload (as opposed
    /// to an auth, rate-limit, timeout, or transient server/network error).
    fn is_permanent_submission_error(&self) -> bool {
        match self {
            Self::Http(status) => {
                (400..500).contains(status) && !matches!(status, 401 | 403 | 408 | 429)
            }
            Self::Api { code, .. } => matches!(code, 6 | 7),
            _ => false,
        }
    }
}

fn classify_api_error(code: u32, message: &str) -> LastFmError {
    match code {
        14 => LastFmError::TokenNotAuthorized,
        4 => LastFmError::AuthFailed,
        9 => LastFmError::InvalidSession,
        10 | 26 => LastFmError::InvalidApiKey,
        29 => LastFmError::RateLimited(None),
        8 | 11 | 16 => LastFmError::Transient(code),
        _ => LastFmError::Api {
            code,
            message: sanitize_message(message),
        },
    }
}

fn sanitize_message(message: &str) -> String {
    let cleaned: String = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() > 160 {
        trimmed.chars().take(160).collect()
    } else {
        trimmed.to_string()
    }
}

/// Transport mode used by [`LastFmClient`].
#[derive(Clone)]
enum Transport {
    Direct {
        base_url: String,
        api_key: String,
        secret: String,
    },
    Proxy {
        proxy_url: String,
    },
}

/// Token + browser authorization URL returned when starting Last.fm auth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthStart {
    pub token: String,
    pub auth_url: String,
}

/// Signed Last.fm 2.0 HTTP client (direct BYOK or signing proxy).
#[derive(Clone)]
pub struct LastFmClient {
    http: Http,
    transport: Transport,
}

impl fmt::Debug for LastFmClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.transport {
            Transport::Direct { base_url, .. } => f
                .debug_struct("LastFmClient")
                .field("mode", &"direct")
                .field("base_url", base_url)
                .field("api_key", &"<configured>")
                .field("secret", &"<redacted>")
                .finish(),
            Transport::Proxy { proxy_url } => f
                .debug_struct("LastFmClient")
                .field("mode", &"proxy")
                .field("proxy_url", proxy_url)
                .finish(),
        }
    }
}

impl LastFmClient {
    pub fn new(http: Http, api_key: String, secret: String) -> Self {
        Self::with_base_url(http, API_URL.to_string(), api_key, secret)
    }

    pub fn with_base_url(http: Http, base_url: String, api_key: String, secret: String) -> Self {
        Self {
            http,
            transport: Transport::Direct {
                base_url,
                api_key,
                secret,
            },
        }
    }

    /// Creates a client backed by a signing-proxy URL (the proxy holds the API
    /// key and shared secret and forwards signed requests to Last.fm).
    pub fn with_proxy(http: Http, proxy_url: String) -> Self {
        Self {
            http,
            transport: Transport::Proxy {
                proxy_url: proxy_url.trim_end_matches('/').to_string(),
            },
        }
    }

    pub fn api_key(&self) -> Option<&str> {
        match &self.transport {
            Transport::Direct { api_key, .. } => Some(api_key.as_str()),
            Transport::Proxy { .. } => None,
        }
    }

    fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
        headers
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|secs| Duration::from_secs(secs.clamp(1, 3_600)))
    }

    async fn post_signed(
        &self,
        proxy_path: &str,
        mut params: Vec<(String, String)>,
    ) -> Result<Value, LastFmError> {
        let client = self.http.client().map_err(|_| LastFmError::Network)?;
        let response = match &self.transport {
            Transport::Direct {
                base_url,
                api_key,
                secret,
            } => {
                params.push(("api_key".into(), api_key.clone()));
                let sig_refs: Vec<(&str, &str)> = params
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                let sig = api_sig(&sig_refs, secret);
                params.push(("api_sig".into(), sig));
                params.push(("format".into(), "json".into()));
                client
                    .post(base_url)
                    .form(&params)
                    .send()
                    .await
                    .map_err(|_| LastFmError::Network)?
            }
            Transport::Proxy { proxy_url } => {
                let url = format!("{proxy_url}{proxy_path}");
                client
                    .post(url)
                    .form(&params)
                    .send()
                    .await
                    .map_err(|_| LastFmError::Network)?
            }
        };
        let status = response.status();
        let retry_after = Self::parse_retry_after(response.headers());
        let body = response.text().await.map_err(|_| LastFmError::Network)?;

        // Always inspect the JSON body BEFORE checking the HTTP status code:
        // Last.fm returns HTTP 400/403 with JSON `{"error":14,...}` for
        // unauthorized tokens and `{"error":9,...}` for expired sessions.
        if let Ok(json) = serde_json::from_str::<Value>(&body) {
            if let Some(code) = json.get("error").and_then(Value::as_u64) {
                if code == 29 {
                    return Err(LastFmError::RateLimited(retry_after));
                }
                let message = json.get("message").and_then(Value::as_str).unwrap_or("");
                return Err(classify_api_error(code as u32, message));
            }
            if status.is_success() {
                return Ok(json);
            }
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            Err(LastFmError::RateLimited(retry_after))
        } else if status.is_server_error() {
            Err(LastFmError::Transient(u32::from(status.as_u16())))
        } else if status.is_client_error() {
            Err(LastFmError::Http(status.as_u16()))
        } else {
            Err(LastFmError::Network)
        }
    }

    /// Requests an unauthorized desktop auth token (`auth.getToken`) and
    /// returns the token plus the browser authorization URL.
    pub async fn start_auth(&self) -> Result<AuthStart, LastFmError> {
        let json = self
            .post_signed(
                "/auth/token",
                vec![("method".into(), "auth.getToken".into())],
            )
            .await?;
        let token = json
            .get("token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(str::to_string)
            .ok_or(LastFmError::Network)?;
        let url = match &self.transport {
            Transport::Direct { api_key, .. } => auth_url(api_key, &token),
            Transport::Proxy { .. } => {
                if let Some(provided) = json
                    .get("auth_url")
                    .and_then(Value::as_str)
                    .filter(|u| u.starts_with("https://www.last.fm/api/auth/"))
                {
                    provided.to_string()
                } else if let Some(key) = json
                    .get("api_key")
                    .and_then(Value::as_str)
                    .filter(|k| !k.is_empty())
                {
                    auth_url(key, &token)
                } else {
                    return Err(LastFmError::Network);
                }
            }
        };
        Ok(AuthStart {
            token,
            auth_url: url,
        })
    }

    /// Requests an unauthorized desktop auth token (`auth.getToken`).
    pub async fn get_token(&self) -> Result<String, LastFmError> {
        self.start_auth().await.map(|start| start.token)
    }

    /// Exchanges an authorized token for a permanent session (`auth.getSession`).
    pub async fn get_session(&self, token: &str) -> Result<LastFmSession, LastFmError> {
        let json = self
            .post_signed(
                "/auth/session",
                vec![
                    ("method".into(), "auth.getSession".into()),
                    ("token".into(), token.to_string()),
                ],
            )
            .await?;
        let session = json.get("session").ok_or(LastFmError::Network)?;
        let key = session
            .get("key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(LastFmError::Network)?;
        let username = session
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(LastFmError::Network)?;
        Ok(LastFmSession {
            key: key.to_string(),
            username: username.to_string(),
        })
    }

    /// Updates the listener's Now Playing status (`track.updateNowPlaying`).
    pub async fn update_now_playing(
        &self,
        session: &LastFmSession,
        track: &ScrobbleTrack,
    ) -> Result<(), LastFmError> {
        let mut params = vec![
            ("method".into(), "track.updateNowPlaying".into()),
            ("sk".into(), session.key.clone()),
            ("artist".into(), track.artist.clone()),
            ("track".into(), track.track.clone()),
        ];
        if !track.album.is_empty() {
            params.push(("album".into(), track.album.clone()));
        }
        if !track.album_artist.is_empty() {
            params.push(("albumArtist".into(), track.album_artist.clone()));
        }
        if let Some(number) = track.track_number.filter(|&n| n > 0) {
            params.push(("trackNumber".into(), number.to_string()));
        }
        let duration = track.duration_secs();
        if duration > 0 {
            params.push(("duration".into(), duration.to_string()));
        }
        self.post_signed("/now-playing", params).await?;
        Ok(())
    }

    /// Submits a batch of 1..=50 scrobbles (`track.scrobble`).
    pub async fn scrobble_batch(
        &self,
        session: &LastFmSession,
        batch: &[QueuedScrobble],
    ) -> Result<(), LastFmError> {
        if batch.is_empty() {
            return Ok(());
        }
        let mut params = Vec::with_capacity(2 + batch.len() * 7);
        params.push(("method".into(), "track.scrobble".into()));
        params.push(("sk".into(), session.key.clone()));
        for (i, item) in batch.iter().take(MAX_BATCH).enumerate() {
            params.push((format!("artist[{i}]"), item.artist.clone()));
            params.push((format!("track[{i}]"), item.track.clone()));
            params.push((format!("timestamp[{i}]"), item.timestamp.to_string()));
            if !item.album.is_empty() {
                params.push((format!("album[{i}]"), item.album.clone()));
            }
            if !item.album_artist.is_empty() {
                params.push((format!("albumArtist[{i}]"), item.album_artist.clone()));
            }
            if let Some(number) = item.track_number.filter(|&n| n > 0) {
                params.push((format!("trackNumber[{i}]"), number.to_string()));
            }
            if item.duration_secs > 0 {
                params.push((format!("duration[{i}]"), item.duration_secs.to_string()));
            }
        }
        let json = self.post_signed("/scrobble", params).await?;
        if let Some(ignored) = json
            .pointer("/scrobbles/@attr/ignored")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            && ignored > 0
        {
            log::warn!(
                "Last.fm ignored {ignored} scrobble(s) in batch of {}",
                batch.len()
            );
        }
        Ok(())
    }

    /// Loves or unloves a track on Last.fm (`track.love` / `track.unlove`).
    pub async fn set_love(
        &self,
        session: &LastFmSession,
        artist: &str,
        track: &str,
        loved: bool,
    ) -> Result<(), LastFmError> {
        let (method, path) = if loved {
            ("track.love", "/love")
        } else {
            ("track.unlove", "/unlove")
        };
        let params = vec![
            ("method".into(), method.into()),
            ("sk".into(), session.key.clone()),
            ("artist".into(), artist.to_string()),
            ("track".into(), track.to_string()),
        ];
        self.post_signed(path, params).await?;
        Ok(())
    }
}

// ---- scrobbler actor -------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingLove {
    artist: String,
    track: String,
    loved: bool,
}

enum Msg {
    Activate {
        enabled: bool,
        api_key: String,
        options: ScrobbleOptions,
    },
    Observe(Box<LocalState>),
    SetEnabled(bool),
    SetOptions(ScrobbleOptions),
    SetApiKey(String),
    SetSecret(Option<String>),
    SetSession(Option<LastFmSession>),
    CredentialsLoaded,
    SyncLove {
        artists: Vec<crate::api::models::ArtistRef>,
        title: String,
        loved: bool,
    },
    StartConnect,
    CancelConnect,
    AuthCompleted {
        attempt: u64,
        result: Result<LastFmSession, LastFmError>,
    },
    Disconnect,
    Flush,
    Shutdown(oneshot::Sender<()>),
}

type EventCallback = Box<dyn Fn(ScrobblerEvent) + Send + Sync>;

/// Cheaply cloneable handle to the background Last.fm scrobbler task.
#[derive(Clone)]
pub struct LastFmScrobbler {
    sender: mpsc::UnboundedSender<Msg>,
}

impl LastFmScrobbler {
    /// Spawns the scrobbler actor on the current Tokio runtime.
    ///
    /// When `load_queue` is `false` (demo mode / tests without restore), no
    /// disk queue is read unless explicitly activated.
    pub fn spawn(
        queue_file: PathBuf,
        http: Http,
        enabled: bool,
        api_key: String,
        options: ScrobbleOptions,
        load_queue: bool,
        on_event: impl Fn(ScrobblerEvent) + Send + Sync + 'static,
    ) -> Self {
        Self::spawn_with(
            queue_file,
            http,
            API_URL.to_string(),
            build_proxy_url().map(str::to_string),
            AUTH_POLL_INTERVAL,
            AUTH_POLL_TIMEOUT,
            enabled,
            api_key,
            options,
            load_queue,
            on_event,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_with(
        queue_file: PathBuf,
        http: Http,
        base_url: String,
        proxy_url: Option<String>,
        poll_interval: Duration,
        poll_timeout: Duration,
        enabled: bool,
        api_key: String,
        options: ScrobbleOptions,
        load_queue: bool,
        on_event: impl Fn(ScrobblerEvent) + Send + Sync + 'static,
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
            base_url,
            proxy_url,
            poll_interval,
            poll_timeout,
            enabled,
            options,
            api_key: api_key.trim().to_string(),
            secret: None,
            session: None,
            credentials_loaded: !load_queue,
            awaiting_creds: Vec::new(),
            pending_loves: Vec::new(),
            last_reported_pending: initial_pending,
            api_key_blocked: false,
            consecutive_failures: 0,
            retry_after_ms: 0,
            auth_attempt: 0,
            auth_task: None,
            self_sender: sender.clone(),
            on_event: Box::new(on_event),
        };
        tokio::spawn(actor.run(receiver));
        Self { sender }
    }

    /// Activates the scrobbler for a real (non-demo) session: loads any
    /// persisted queue once into memory and waits for async keyring restore.
    pub fn activate(&self, enabled: bool, api_key: String, options: ScrobbleOptions) {
        let _ = self.sender.send(Msg::Activate {
            enabled,
            api_key,
            options,
        });
    }

    /// Feeds an engine state report. Non-blocking; safe on the engine thread.
    pub fn observe(&self, state: &LocalState) {
        let _ = self.sender.send(Msg::Observe(Box::new(state.clone())));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.sender.send(Msg::SetEnabled(enabled));
    }

    pub fn set_options(&self, options: ScrobbleOptions) {
        let _ = self.sender.send(Msg::SetOptions(options));
    }

    pub fn set_api_key(&self, api_key: String) {
        let _ = self.sender.send(Msg::SetApiKey(api_key));
    }

    pub fn set_secret(&self, secret: Option<String>) {
        let _ = self.sender.send(Msg::SetSecret(secret));
    }

    pub fn set_session(&self, session: Option<LastFmSession>) {
        let _ = self.sender.send(Msg::SetSession(session));
    }

    pub fn set_credentials_loaded(&self) {
        let _ = self.sender.send(Msg::CredentialsLoaded);
    }

    /// Queues a `track.love` or `track.unlove` call when `sync_loved` is enabled.
    pub fn sync_love(
        &self,
        artists: Vec<crate::api::models::ArtistRef>,
        title: String,
        loved: bool,
    ) {
        let _ = self.sender.send(Msg::SyncLove {
            artists,
            title,
            loved,
        });
    }

    pub fn start_connect(&self) {
        let _ = self.sender.send(Msg::StartConnect);
    }

    pub fn cancel_connect(&self) {
        let _ = self.sender.send(Msg::CancelConnect);
    }

    pub fn disconnect(&self) {
        let _ = self.sender.send(Msg::Disconnect);
    }

    pub fn flush(&self) {
        let _ = self.sender.send(Msg::Flush);
    }

    /// Finalizes active playback, attempts a bounded flush, persists any
    /// remaining queue atomically, and stops the actor.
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
    base_url: String,
    proxy_url: Option<String>,
    poll_interval: Duration,
    poll_timeout: Duration,
    enabled: bool,
    options: ScrobbleOptions,
    api_key: String,
    secret: Option<String>,
    session: Option<LastFmSession>,
    credentials_loaded: bool,
    awaiting_creds: Vec<QueuedScrobble>,
    pending_loves: Vec<PendingLove>,
    last_reported_pending: usize,
    api_key_blocked: bool,
    consecutive_failures: u32,
    retry_after_ms: i64,
    auth_attempt: u64,
    auth_task: Option<tokio::task::AbortHandle>,
    self_sender: mpsc::UnboundedSender<Msg>,
    on_event: EventCallback,
}

impl Actor {
    fn emit(&self, event: ScrobblerEvent) {
        (self.on_event)(event);
    }

    fn sync_pending_count(&mut self) {
        let len = self.queue.len();
        if len != self.last_reported_pending {
            self.last_reported_pending = len;
            self.emit(ScrobblerEvent::PendingCount(len));
        }
    }

    fn client(&self) -> Option<LastFmClient> {
        // Explicit user API key + secret takes precedence over a compiled proxy.
        if !self.api_key.is_empty()
            && let Some(secret) = self.secret.as_deref().filter(|s| !s.is_empty())
        {
            return Some(LastFmClient::with_base_url(
                self.http.clone(),
                self.base_url.clone(),
                self.api_key.clone(),
                secret.to_string(),
            ));
        }
        if let Some(proxy_url) = self.proxy_url.as_deref().filter(|u| !u.is_empty()) {
            return Some(LastFmClient::with_proxy(
                self.http.clone(),
                proxy_url.to_string(),
            ));
        }
        None
    }

    fn ready(&self) -> bool {
        self.enabled && !self.api_key_blocked && self.client().is_some() && self.session.is_some()
    }

    fn cancel_auth(&mut self) -> bool {
        self.auth_attempt = self.auth_attempt.wrapping_add(1);
        if let Some(task) = self.auth_task.take() {
            task.abort();
            true
        } else {
            false
        }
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
        loop {
            let wake = self.next_wake_duration(crate::scrobble::now_ms());
            tokio::select! {
                message = receiver.recv() => match message {
                    None => break,
                    Some(Msg::Shutdown(done)) => {
                        self.cancel_auth();
                        let now = crate::scrobble::now_ms();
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
                    let now = crate::scrobble::now_ms();
                    self.check_active(now).await;
                    self.flush_all(now).await;
                }
            }
        }
        self.cancel_auth();
        self.queue.save();
    }

    async fn handle(&mut self, msg: Msg) {
        let now = crate::scrobble::now_ms();
        match msg {
            Msg::Activate {
                enabled,
                api_key,
                options,
            } => {
                if let Some(path) = self.queue.path().map(PathBuf::from) {
                    self.queue = ScrobbleQueue::load(&path);
                }
                self.enabled = enabled;
                self.options = options;
                self.tracker.set_options(options);
                self.api_key = api_key.trim().to_string();
                self.credentials_loaded = false;
                self.api_key_blocked = false;
                self.retry_after_ms = 0;
                self.last_reported_pending = usize::MAX;
                self.sync_pending_count();
            }
            Msg::Observe(state) => {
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
                    if self.cancel_auth() {
                        self.emit(ScrobblerEvent::Status(self.current_status()));
                    }
                    self.awaiting_creds.clear();
                    self.pending_loves.clear();
                } else {
                    self.retry_after_ms = 0;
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
            Msg::SetApiKey(key) => {
                let key = key.trim().to_string();
                if self.api_key != key {
                    if self.cancel_auth() {
                        self.emit(ScrobblerEvent::Status(self.current_status()));
                    }
                    self.api_key = key;
                    self.api_key_blocked = false;
                    self.retry_after_ms = 0;
                }
                self.check_active(now).await;
                self.flush_all(now).await;
            }
            Msg::SetSecret(secret) => {
                let secret = secret
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                if self.secret != secret {
                    if self.cancel_auth() {
                        self.emit(ScrobblerEvent::Status(self.current_status()));
                    }
                    self.secret = secret;
                    self.api_key_blocked = false;
                    self.retry_after_ms = 0;
                }
                self.check_active(now).await;
                self.flush_all(now).await;
            }
            Msg::SetSession(session) => {
                self.session = session;
                self.consecutive_failures = 0;
                self.retry_after_ms = 0;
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
            Msg::SyncLove {
                artists,
                title,
                loved,
            } => {
                if !self.enabled || !self.options.sync_loved {
                    return;
                }
                let Some(artist) =
                    crate::scrobble::format_artist(&artists, self.options.all_artists)
                else {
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
                // Deduplicate rapid like/unlike toggles for the same track.
                self.pending_loves.retain(|entry| {
                    !(entry.artist.eq_ignore_ascii_case(&artist)
                        && entry.track.eq_ignore_ascii_case(&track))
                });
                self.pending_loves.push(PendingLove {
                    artist,
                    track,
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
            Msg::StartConnect => self.start_connect().await,
            Msg::CancelConnect => {
                self.cancel_auth();
                self.emit(ScrobblerEvent::Status(self.current_status()));
            }
            Msg::AuthCompleted { attempt, result } => {
                if attempt != self.auth_attempt {
                    return;
                }
                self.auth_task = None;
                match result {
                    Ok(session) => {
                        self.session = Some(session.clone());
                        self.api_key_blocked = false;
                        self.consecutive_failures = 0;
                        self.retry_after_ms = 0;
                        self.emit(ScrobblerEvent::Connected(session));
                        self.check_active(now).await;
                        self.flush_all(now).await;
                    }
                    Err(error) => {
                        self.emit(ScrobblerEvent::Status(LastFmStatus::Error(
                            error.user_message(),
                        )));
                    }
                }
            }
            Msg::Disconnect => {
                self.cancel_auth();
                self.session = None;
                self.awaiting_creds.clear();
                self.pending_loves.clear();
                self.consecutive_failures = 0;
                self.retry_after_ms = 0;
                self.queue.clear();
                self.queue.save();
                self.sync_pending_count();
                self.emit(ScrobblerEvent::Disconnected);
            }
            Msg::Flush => {
                self.retry_after_ms = 0;
                self.check_active(now).await;
                self.flush_all(now).await;
            }
            Msg::Shutdown(_) => {}
        }
    }

    fn current_status(&self) -> LastFmStatus {
        match &self.session {
            Some(session) => LastFmStatus::Connected {
                username: session.username.clone(),
            },
            None => LastFmStatus::Disconnected,
        }
    }

    async fn start_connect(&mut self) {
        self.cancel_auth();
        let Some(client) = self.client() else {
            self.emit(ScrobblerEvent::Status(LastFmStatus::Error(
                "Enter your Last.fm API key and secret first.".into(),
            )));
            return;
        };
        let attempt = self.auth_attempt;
        self.emit(ScrobblerEvent::Status(LastFmStatus::Authorizing));
        let started = match client.start_auth().await {
            Ok(started) => started,
            Err(error) => {
                if matches!(error, LastFmError::InvalidApiKey | LastFmError::AuthFailed) {
                    self.api_key_blocked = true;
                }
                self.emit(ScrobblerEvent::Status(LastFmStatus::Error(
                    error.user_message(),
                )));
                return;
            }
        };
        self.emit(ScrobblerEvent::AuthUrl(started.auth_url));

        let sender = self.self_sender.clone();
        let interval = self.poll_interval;
        let timeout = self.poll_timeout;
        let token = started.token;
        let task = tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + timeout;
            let result = loop {
                tokio::time::sleep(interval).await;
                match client.get_session(&token).await {
                    Ok(session) => break Ok(session),
                    Err(
                        LastFmError::TokenNotAuthorized
                        | LastFmError::RateLimited(_)
                        | LastFmError::Transient(_)
                        | LastFmError::Network,
                    ) => {
                        if tokio::time::Instant::now() >= deadline {
                            break Err(LastFmError::AuthTimeout);
                        }
                    }
                    Err(error) => break Err(error),
                }
            };
            let _ = sender.send(Msg::AuthCompleted { attempt, result });
        });
        self.auth_task = Some(task.abort_handle());
    }

    async fn check_active(&mut self, now: i64) {
        if !self.ready() {
            return;
        }
        if let Some(track) = self.tracker.take_now_playing_at(now)
            && let (Some(client), Some(session)) = (self.client(), self.session.clone())
            && let Err(error) = client.update_now_playing(&session, &track).await
        {
            match error {
                LastFmError::InvalidSession
                | LastFmError::InvalidApiKey
                | LastFmError::AuthFailed
                | LastFmError::RateLimited(_) => self.handle_api_failure(&error, now),
                other => log::debug!("Last.fm updateNowPlaying skipped: {}", other.user_message()),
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
        let expired = self
            .queue
            .prune_older_than(now / 1000, MAX_SCROBBLE_AGE_SECS);
        if expired > 0 {
            log::info!("dropped {expired} Last.fm scrobble(s) older than 14 days");
            self.queue.save();
            self.sync_pending_count();
        }
        let mut max_batch = MAX_BATCH;
        while self.ready() && !self.queue.is_empty() {
            let Some(client) = self.client() else {
                return;
            };
            let Some(session) = self.session.clone() else {
                return;
            };
            let next = self.queue.next_batch();
            let count = next.len().min(max_batch);
            let batch: Vec<QueuedScrobble> = next[..count].to_vec();
            let last_summary = batch.last().map(QueuedScrobble::summary);
            match client.scrobble_batch(&session, &batch).await {
                Ok(()) => {
                    self.consecutive_failures = 0;
                    self.retry_after_ms = 0;
                    self.queue.ack_batch(count);
                    self.queue.save();
                    self.sync_pending_count();
                    if let Some(summary) = last_summary {
                        self.emit(ScrobblerEvent::LastScrobbled(summary));
                    }
                    max_batch = MAX_BATCH;
                }
                Err(error) if error.is_permanent_submission_error() => {
                    if count > 1 {
                        // Bisect the failing batch so valid scrobbles still
                        // succeed and only rejected entries are dropped.
                        max_batch = count / 2;
                        continue;
                    }
                    let rejected = &batch[0];
                    log::warn!(
                        "Last.fm permanently rejected scrobble {} - {}; dropping: {}",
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
            let Some(session) = self.session.clone() else {
                return;
            };
            let next = self.pending_loves[0].clone();
            match client
                .set_love(&session, &next.artist, &next.track, next.loved)
                .await
            {
                Ok(()) => {
                    self.pending_loves.remove(0);
                    self.consecutive_failures = 0;
                    self.retry_after_ms = 0;
                }
                Err(error)
                    if matches!(error, LastFmError::Api { .. })
                        || error.is_permanent_submission_error() =>
                {
                    log::warn!(
                        "Last.fm love/unlove rejected for {} - {}; dropping: {}",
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

    fn handle_api_failure(&mut self, error: &LastFmError, now: i64) {
        match error {
            LastFmError::InvalidSession => {
                log::warn!("Last.fm session expired or revoked; stopping retries until reconnect");
                self.session = None;
                self.consecutive_failures = 0;
                self.retry_after_ms = 0;
                self.emit(ScrobblerEvent::SessionInvalidated);
            }
            LastFmError::InvalidApiKey | LastFmError::AuthFailed => {
                log::warn!("Last.fm rejected API key or signature; pausing scrobble retries");
                self.api_key_blocked = true;
                self.emit(ScrobblerEvent::Status(LastFmStatus::Error(
                    error.user_message(),
                )));
            }
            LastFmError::RateLimited(Some(wait)) => {
                self.consecutive_failures = self.consecutive_failures.saturating_add(1);
                let ms = i64::try_from(wait.as_millis())
                    .unwrap_or(FIRST_BACKOFF_MS)
                    .max(1_000);
                self.retry_after_ms = now + ms;
                log::debug!(
                    "Last.fm rate limited; honoring Retry-After ({} s)",
                    ms / 1000
                );
            }
            LastFmError::RateLimited(None) | LastFmError::Transient(_) | LastFmError::Network => {
                self.consecutive_failures = self.consecutive_failures.saturating_add(1);
                self.retry_after_ms = now + backoff_ms(self.consecutive_failures);
                log::debug!(
                    "Last.fm transient error ({error:?}); backing off {} s",
                    backoff_ms(self.consecutive_failures) / 1000
                );
            }
            other => {
                self.consecutive_failures = self.consecutive_failures.saturating_add(1);
                self.retry_after_ms = now + backoff_ms(self.consecutive_failures);
                log::warn!("Last.fm submission failed: {}", other.user_message());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::api::models::ArtistRef;
    use crate::tidal_engine::{LocalTrack, Playback};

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
            duration_ms,
            ..LocalTrack::default()
        }
    }

    fn parse_form(body: &str) -> HashMap<String, String> {
        body.split('&')
            .filter(|pair| !pair.is_empty())
            .filter_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                let k = urlencoding::decode(k).ok()?.into_owned();
                let v = urlencoding::decode(&v.replace('+', " ")).ok()?.into_owned();
                Some((k, v))
            })
            .collect()
    }

    type FormLog = Arc<Mutex<Vec<(String, HashMap<String, String>)>>>;

    struct MockServer {
        url: String,
        requests: FormLog,
        raw_bodies: Arc<Mutex<Vec<String>>>,
        handle: tokio::task::JoinHandle<()>,
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.handle.abort();
        }
    }

    async fn spawn_mock(
        handler: impl Fn(&str, &HashMap<String, String>, usize) -> (u16, String) + Send + Sync + 'static,
    ) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let raw_bodies = Arc::new(Mutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);
        let raw_log = Arc::clone(&raw_bodies);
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
                let path = header_str
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                let body_str = header_end
                    .map(|end| String::from_utf8_lossy(&buf[end..]).into_owned())
                    .unwrap_or_default();
                let form = parse_form(&body_str);
                raw_log.lock().unwrap().push(body_str);
                req_log.lock().unwrap().push((path.clone(), form.clone()));
                let (status, resp_body) = handler(&path, &form, index);
                index += 1;
                let reason = match status {
                    200 => "OK",
                    400 => "Bad Request",
                    403 => "Forbidden",
                    429 => "Too Many Requests",
                    503 => "Service Unavailable",
                    _ => "Status",
                };
                let reply = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        MockServer {
            url: format!("http://{addr}"),
            requests,
            raw_bodies,
            handle,
        }
    }

    #[test]
    fn api_sig_sorts_params_excludes_format_and_secret_never_leaks() {
        let sig = api_sig(
            &[
                ("method", "auth.getSession"),
                ("format", "json"),
                ("callback", "ignored"),
                ("token", "tok123"),
                ("api_key", "key456"),
            ],
            "top-secret-value",
        );
        let expected = format!(
            "{:x}",
            Md5::digest(b"api_keykey456methodauth.getSessiontokentok123top-secret-value")
        );
        assert_eq!(sig, expected);
        assert_eq!(sig.len(), 32);

        let url = auth_url("key+1&x=2", "tok/3?a=b");
        assert_eq!(
            url,
            "https://www.last.fm/api/auth/?api_key=key%2B1%26x%3D2&token=tok%2F3%3Fa%3Db"
        );
        assert_eq!(profile_url("alice 1"), "https://www.last.fm/user/alice%201");

        let client = LastFmClient::new(
            Http::default(),
            "public-key".into(),
            "super-secret-lastfm".into(),
        );
        let dbg = format!("{client:?}");
        assert!(!dbg.contains("super-secret-lastfm"));

        let ev = ScrobblerEvent::Connected(LastFmSession {
            key: "super-secret-session".into(),
            username: "alice".into(),
        });
        let ev_dbg = format!("{ev:?}");
        assert!(!ev_dbg.contains("super-secret-session"));
        assert!(ev_dbg.contains("alice"));
    }

    #[test]
    fn play_tracker_ignores_paused_stopped_seeked_short_and_video_tracks() {
        let mut tracker = PlayTracker::default();
        let base = 1_760_000_000_000i64;

        for track in [
            song("short", 30_000, &["Artist"], "Album"),
            LocalTrack {
                uri: "tidal:video:42".into(),
                title: "Clip".into(),
                artists: vec![ArtistRef {
                    name: "Artist".into(),
                    ..ArtistRef::default()
                }],
                duration_ms: 200_000,
                ..LocalTrack::default()
            },
        ] {
            let state = LocalState {
                track: Some(track),
                track_sequence: 1,
                playback: Playback::Playing,
                loading: false,
                position_ms: 100_000,
                ..LocalState::default()
            };
            assert!(tracker.observe(&state, base).is_none());
            assert!(tracker.take_now_playing_at(base).is_none());
            assert!(tracker.take_scrobble_if_ready(base + 300_000).is_none());
        }

        let track = song("1", 180_000, &["Primary", "Featured"], "Record");
        let mut state = LocalState {
            track: Some(track.clone()),
            track_sequence: 10,
            playback: Playback::Playing,
            loading: false,
            position_ms: 0,
            ..LocalState::default()
        };
        assert!(tracker.observe(&state, base).is_none());
        state.playback = Playback::Paused;
        state.position_ms = 1_000;
        assert!(tracker.observe(&state, base + 1_000).is_none());
        assert!(tracker.take_scrobble_if_ready(base + 600_000).is_none());

        state.playback = Playback::Playing;
        state.seek_sequence = 1;
        state.position_ms = 150_000;
        assert!(tracker.observe(&state, base + 601_000).is_none());
        state.playback = Playback::Paused;
        state.position_ms = 155_000;
        assert!(tracker.observe(&state, base + 606_000).is_none());
        assert!(tracker.take_scrobble_if_ready(base + 900_000).is_none());

        let stopped = LocalState {
            track: None,
            playback: Playback::Stopped,
            ..LocalState::default()
        };
        assert!(tracker.observe(&stopped, base + 901_000).is_none());
        assert!(tracker.take_scrobble_if_ready(base + 2_000_000).is_none());

        let mut play = LocalState {
            track: Some(track.clone()),
            track_sequence: 11,
            playback: Playback::Playing,
            loading: false,
            position_ms: 0,
            ..LocalState::default()
        };
        assert!(tracker.observe(&play, base + 1_000_000).is_none());
        assert!(tracker.take_scrobble_if_ready(base + 1_089_000).is_none());
        let scrobble = tracker
            .take_scrobble_if_ready(base + 1_090_000)
            .expect("90 s of 180 s reaches 50% threshold");
        assert_eq!(scrobble.artist, "Primary");
        assert_eq!(scrobble.track, "Song 1");
        assert_eq!(scrobble.album, "Record");
        assert_eq!(scrobble.duration_secs, 180);
        assert!(tracker.take_scrobble_if_ready(base + 1_120_000).is_none());

        play.track_sequence = 12;
        play.position_ms = 0;
        assert!(tracker.observe(&play, base + 1_200_000).is_none());
        assert!(tracker.take_now_playing_at(base + 1_200_000).is_some());
        assert!(tracker.take_scrobble_if_ready(base + 1_290_000).is_some());

        assert_eq!(scrobble_threshold_ms(600_000), Some(240_000));
    }

    #[test]
    fn queue_enforces_cap_batches_50_backs_off_and_deletes_file_on_empty() {
        let dir = crate::paths::unique_test_dir("lastfm-queue-test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("lastfm_queue.json");

        assert_eq!(backoff_ms(0), 0);
        assert_eq!(backoff_ms(1), 60_000);
        assert_eq!(backoff_ms(2), 120_000);
        assert_eq!(backoff_ms(6), 1_920_000);
        assert_eq!(backoff_ms(7), 3_600_000);
        assert_eq!(backoff_ms(20), 3_600_000);

        let mut q = ScrobbleQueue::load(&path);
        let total = MAX_QUEUE + 5;
        for i in 0..total as i64 {
            q.push(QueuedScrobble {
                artist: "Artist".into(),
                track: format!("Track {i}"),
                timestamp: 1_700_000_000 + i,
                duration_secs: 200,
                ..QueuedScrobble::default()
            });
        }
        assert_eq!(q.len(), MAX_QUEUE);
        assert_eq!(q.items()[0].track, "Track 5");
        assert_eq!(q.next_batch().len(), MAX_BATCH);
        q.save();
        assert!(path.exists());

        let mut reloaded = ScrobbleQueue::load(&path);
        assert_eq!(reloaded.len(), MAX_QUEUE);
        assert_eq!(reloaded.items()[0].track, "Track 5");

        while !reloaded.is_empty() {
            let n = reloaded.next_batch().len();
            reloaded.ack_batch(n);
        }
        reloaded.save();
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn auth_polls_through_http_400_and_403_error_14_until_session_succeeds() {
        let server = spawn_mock(
            |_, form, idx| match form.get("method").map(String::as_str) {
                Some("auth.getToken") => (200, r#"{"token":"tok-abc"}"#.into()),
                Some("auth.getSession") => match idx {
                    1 => (
                        400,
                        r#"{"error":14,"message":"This token has not been authorized"}"#.into(),
                    ),
                    2 => (
                        403,
                        r#"{"error":14,"message":"This token has not been authorized"}"#.into(),
                    ),
                    _ => (
                        200,
                        r#"{"session":{"name":"alice","key":"sess-key-999","subscriber":0}}"#
                            .into(),
                    ),
                },
                _ => (400, r#"{"error":3,"message":"invalid method"}"#.into()),
            },
        )
        .await;

        let dir = crate::paths::unique_test_dir("lastfm-auth-poll-test");
        let _ = std::fs::remove_dir_all(&dir);
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let scrobbler = LastFmScrobbler::spawn_with(
            dir.join("lastfm_queue.json"),
            Http::new(reqwest::Client::new()),
            format!("{}/2.0/", server.url),
            None,
            Duration::from_millis(10),
            Duration::from_secs(5),
            true,
            "my-api-key".into(),
            ScrobbleOptions::default(),
            false,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_secret(Some("my-secret".into()));
        scrobbler.start_connect();

        let mut saw_url = false;
        let mut connected = None;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while connected.is_none() && tokio::time::Instant::now() < deadline {
            let ev = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match ev {
                ScrobblerEvent::AuthUrl(url) => {
                    assert!(url.contains("api_key=my-api-key"));
                    assert!(url.contains("token=tok-abc"));
                    saw_url = true;
                }
                ScrobblerEvent::Connected(session) => connected = Some(session),
                _ => {}
            }
        }
        assert!(saw_url);
        let session = connected.expect("session succeeded after HTTP 400/403 error 14 retries");
        assert_eq!(session.username, "alice");
        assert_eq!(session.key, "sess-key-999");

        for body in server.raw_bodies.lock().unwrap().iter() {
            assert!(!body.contains("my-secret"), "secret leaked on wire: {body}");
        }
        scrobbler.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn signing_proxy_mode_connects_and_scrobbles_without_user_api_key() {
        let server = spawn_mock(|path, form, _| match path {
            "/auth/token" => (
                200,
                r#"{"token":"proxy-tok","auth_url":"https://www.last.fm/api/auth/?api_key=proxykey&token=proxy-tok"}"#.into(),
            ),
            "/auth/session" => (
                200,
                r#"{"session":{"name":"proxyuser","key":"proxy-sk"}}"#.into(),
            ),
            "/now-playing" => (200, r#"{"nowplaying":{}}"#.into()),
            "/scrobble" => {
                assert_eq!(form.get("sk").map(String::as_str), Some("proxy-sk"));
                assert!(!form.contains_key("api_sig"));
                (200, r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#.into())
            }
            _ => (404, r#"{"error":3}"#.into()),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lastfm-proxy-mode-test");
        let _ = std::fs::remove_dir_all(&dir);
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let scrobbler = LastFmScrobbler::spawn_with(
            dir.join("lastfm_queue.json"),
            Http::new(reqwest::Client::new()),
            API_URL.to_string(),
            Some(server.url.clone()),
            Duration::from_millis(10),
            Duration::from_secs(5),
            true,
            String::new(),
            ScrobbleOptions::default(),
            false,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.start_connect();

        let mut connected = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !connected && tokio::time::Instant::now() < deadline {
            if let Ok(Some(ScrobblerEvent::Connected(session))) =
                tokio::time::timeout(Duration::from_secs(1), ev_rx.recv()).await
            {
                assert_eq!(session.username, "proxyuser");
                connected = true;
            }
        }
        assert!(connected, "proxy mode should connect without local API key");

        let track = song("5", 40_000, &["Band"], "LP");
        let mut state = LocalState {
            track: Some(track),
            track_sequence: 1,
            playback: Playback::Playing,
            loading: false,
            position_ms: 0,
            ..LocalState::default()
        };
        scrobbler.observe(&state);
        state.position_ms = 22_000;
        scrobbler.observe(&state);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut got_summary = false;
        while !got_summary && tokio::time::Instant::now() < deadline {
            if let Ok(Some(ScrobblerEvent::LastScrobbled(summary))) =
                tokio::time::timeout(Duration::from_millis(200), ev_rx.recv()).await
            {
                assert_eq!(summary.artist, "Band");
                assert_eq!(summary.track, "Song 5");
                got_summary = true;
            }
        }
        assert!(got_summary);
        scrobbler.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sends_album_artist_track_number_and_love_unlove_sync() {
        let server = spawn_mock(|_, form, _| match form.get("method").map(String::as_str) {
            Some("track.updateNowPlaying") => (200, r#"{"nowplaying":{}}"#.into()),
            Some("track.scrobble") => (200, r#"{"scrobbles":{"@attr":{"accepted":1}}}"#.into()),
            Some("track.love" | "track.unlove") => (200, r#"{}"#.into()),
            _ => (400, r#"{"error":3}"#.into()),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lastfm-meta-love-test");
        let _ = std::fs::remove_dir_all(&dir);
        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let opts = ScrobbleOptions {
            sync_loved: true,
            strip_remaster_tags: true,
            ..ScrobbleOptions::default()
        };
        let scrobbler = LastFmScrobbler::spawn_with(
            dir.join("lastfm_queue.json"),
            Http::new(reqwest::Client::new()),
            format!("{}/2.0/", server.url),
            None,
            Duration::from_millis(10),
            Duration::from_secs(2),
            true,
            "my-key".into(),
            opts,
            false,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_secret(Some("my-secret".into()));
        scrobbler.set_session(Some(LastFmSession {
            key: "sk-live".into(),
            username: "alice".into(),
        }));

        let mut track = song(
            "9",
            40_000,
            &["Featured Lead", "Guest"],
            "Comp (2020 Remaster)",
        );
        track.title = "Track Nine (2020 Remaster)".into();
        track.album_artist = Some("Various Artists".into());
        track.track_number = Some(7);

        let mut state = LocalState {
            track: Some(track.clone()),
            track_sequence: 1,
            playback: Playback::Playing,
            loading: false,
            position_ms: 0,
            ..LocalState::default()
        };
        scrobbler.observe(&state);
        state.position_ms = 25_000;
        scrobbler.observe(&state);

        scrobbler.sync_love(track.artists.clone(), track.title.clone(), true);
        scrobbler.sync_love(track.artists.clone(), "Other Song".into(), false);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while server.requests.lock().unwrap().len() < 4 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        scrobbler.shutdown().await;

        let reqs = server.requests.lock().unwrap().clone();
        let np = reqs
            .iter()
            .find(|(_, r)| r.get("method").map(String::as_str) == Some("track.updateNowPlaying"))
            .unwrap();
        assert_eq!(np.1.get("track").map(String::as_str), Some("Track Nine"));
        assert_eq!(np.1.get("album").map(String::as_str), Some("Comp"));
        assert_eq!(
            np.1.get("albumArtist").map(String::as_str),
            Some("Various Artists")
        );
        assert_eq!(np.1.get("trackNumber").map(String::as_str), Some("7"));

        let scr = reqs
            .iter()
            .find(|(_, r)| r.get("method").map(String::as_str) == Some("track.scrobble"))
            .unwrap();
        assert_eq!(
            scr.1.get("albumArtist[0]").map(String::as_str),
            Some("Various Artists")
        );
        assert_eq!(scr.1.get("trackNumber[0]").map(String::as_str), Some("7"));

        let love = reqs
            .iter()
            .find(|(_, r)| r.get("method").map(String::as_str) == Some("track.love"))
            .expect("track.love sent");
        assert_eq!(
            love.1.get("artist").map(String::as_str),
            Some("Featured Lead")
        );
        assert_eq!(love.1.get("track").map(String::as_str), Some("Track Nine"));

        let unlove = reqs
            .iter()
            .find(|(_, r)| r.get("method").map(String::as_str) == Some("track.unlove"))
            .expect("track.unlove sent");
        assert_eq!(
            unlove.1.get("track").map(String::as_str),
            Some("Other Song")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn error_9_stops_retrying_and_invalidates_session_while_preserving_queue() {
        let server = spawn_mock(|_, _, _| {
            (
                403,
                r#"{"error":9,"message":"Invalid session key - Please re-authenticate"}"#.into(),
            )
        })
        .await;

        let dir = crate::paths::unique_test_dir("lastfm-err9-test");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("lastfm_queue.json");
        let mut seed = ScrobbleQueue::load(&queue_path);
        seed.push(QueuedScrobble {
            artist: "Daft Punk".into(),
            track: "Aerodynamic".into(),
            album: "Discovery".into(),
            timestamp: crate::scrobble::now_ms() / 1000 - 60,
            duration_secs: 207,
            ..QueuedScrobble::default()
        });
        seed.save();

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let scrobbler = LastFmScrobbler::spawn_with(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            format!("{}/2.0/", server.url),
            None,
            Duration::from_millis(10),
            Duration::from_secs(2),
            true,
            "my-key".into(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_secret(Some("my-secret".into()));
        scrobbler.set_session(Some(LastFmSession {
            key: "expired-sk".into(),
            username: "alice".into(),
        }));
        scrobbler.set_credentials_loaded();

        let ev = tokio::time::timeout(Duration::from_secs(5), ev_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ev, ScrobblerEvent::SessionInvalidated);
        let count_after = server.requests.lock().unwrap().len();
        scrobbler.flush();
        scrobbler.shutdown().await;
        assert_eq!(server.requests.lock().unwrap().len(), count_after);
        let remaining = ScrobbleQueue::load(&queue_path);
        assert_eq!(remaining.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn error_10_and_26_stop_retrying_and_surface_invalid_key_error() {
        for code in [10u32, 26u32] {
            let server = spawn_mock(move |_, _, _| {
                (
                    403,
                    format!(r#"{{"error":{code},"message":"Invalid API key"}}"#),
                )
            })
            .await;

            let dir = crate::paths::unique_test_dir(&format!("lastfm-err{code}-test"));
            let _ = std::fs::remove_dir_all(&dir);
            let queue_path = dir.join("lastfm_queue.json");
            let mut seed = ScrobbleQueue::load(&queue_path);
            seed.push(QueuedScrobble {
                artist: "Artist".into(),
                track: "Track".into(),
                timestamp: crate::scrobble::now_ms() / 1000 - 60,
                duration_secs: 180,
                ..QueuedScrobble::default()
            });
            seed.save();

            let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
            let scrobbler = LastFmScrobbler::spawn_with(
                queue_path.clone(),
                Http::new(reqwest::Client::new()),
                format!("{}/2.0/", server.url),
                None,
                Duration::from_millis(10),
                Duration::from_secs(2),
                true,
                "bad-key".into(),
                ScrobbleOptions::default(),
                true,
                move |event| {
                    let _ = ev_tx.send(event);
                },
            );
            scrobbler.set_secret(Some("bad-secret".into()));
            scrobbler.set_session(Some(LastFmSession {
                key: "sk".into(),
                username: "alice".into(),
            }));
            scrobbler.set_credentials_loaded();

            let ev = tokio::time::timeout(Duration::from_secs(5), ev_rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(ev, ScrobblerEvent::Status(LastFmStatus::Error(_))),
                "code {code} must surface LastFmStatus::Error, got {ev:?}"
            );
            let count_after = server.requests.lock().unwrap().len();
            scrobbler.flush();
            scrobbler.shutdown().await;
            assert_eq!(server.requests.lock().unwrap().len(), count_after);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[tokio::test]
    async fn startup_race_does_not_drop_track_and_formats_now_playing_and_scrobble() {
        let server = spawn_mock(|_, form, _| match form.get("method").map(String::as_str) {
            Some("track.updateNowPlaying") => (200, r#"{"nowplaying":{}}"#.into()),
            Some("track.scrobble") => (200, r#"{"scrobbles":{"@attr":{"accepted":1}}}"#.into()),
            _ => (400, r#"{"error":3}"#.into()),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lastfm-startup-race-test");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("lastfm_queue.json");
        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let scrobbler = LastFmScrobbler::spawn_with(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            format!("{}/2.0/", server.url),
            None,
            Duration::from_millis(10),
            Duration::from_secs(2),
            true,
            "my-key".into(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );

        let track = song("77", 40_000, &["Primary Artist", "Second Artist"], "");
        let mut state = LocalState {
            track: Some(track),
            track_sequence: 1,
            playback: Playback::Playing,
            loading: false,
            position_ms: 0,
            ..LocalState::default()
        };
        scrobbler.observe(&state);
        state.position_ms = 25_000;
        scrobbler.observe(&state);

        scrobbler.set_secret(Some("my-secret".into()));
        scrobbler.set_session(Some(LastFmSession {
            key: "live-sk".into(),
            username: "bob".into(),
        }));
        scrobbler.set_credentials_loaded();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while server.requests.lock().unwrap().len() < 2 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        scrobbler.shutdown().await;

        let reqs = server.requests.lock().unwrap().clone();
        let np = reqs
            .iter()
            .find(|(_, r)| r.get("method").map(String::as_str) == Some("track.updateNowPlaying"))
            .expect("updateNowPlaying sent once credentials arrived");
        assert_eq!(
            np.1.get("artist").map(String::as_str),
            Some("Primary Artist")
        );
        assert_eq!(np.1.get("track").map(String::as_str), Some("Song 77"));
        assert_eq!(np.1.get("duration").map(String::as_str), Some("40"));
        assert!(!np.1.contains_key("album"), "empty album must be omitted");

        let scr = reqs
            .iter()
            .find(|(_, r)| r.get("method").map(String::as_str) == Some("track.scrobble"))
            .expect("scrobble submitted once credentials arrived");
        assert_eq!(
            scr.1.get("artist[0]").map(String::as_str),
            Some("Primary Artist")
        );
        assert_eq!(scr.1.get("track[0]").map(String::as_str), Some("Song 77"));
        assert_eq!(scr.1.get("duration[0]").map(String::as_str), Some("40"));
        assert!(!scr.1.contains_key("album[0]"));
        assert!(!queue_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn disconnect_clears_session_and_deletes_queue_while_keeping_api_key_and_secret() {
        let server = spawn_mock(|_, form, _| match form.get("method").map(String::as_str) {
            Some("auth.getToken") => (200, r#"{"token":"tok-after-disconnect"}"#.into()),
            _ => (400, r#"{"error":14,"message":"pending"}"#.into()),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lastfm-disconnect-test");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("lastfm_queue.json");
        let mut seed = ScrobbleQueue::load(&queue_path);
        seed.push(QueuedScrobble {
            artist: "A".into(),
            track: "B".into(),
            timestamp: crate::scrobble::now_ms() / 1000 - 60,
            duration_secs: 180,
            ..QueuedScrobble::default()
        });
        seed.save();
        assert!(queue_path.exists());

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let scrobbler = LastFmScrobbler::spawn_with(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            format!("{}/2.0/", server.url),
            None,
            Duration::from_millis(10),
            Duration::from_secs(2),
            true,
            "kept-key".into(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_secret(Some("kept-secret".into()));
        scrobbler.disconnect();

        let mut got_disconnected = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !got_disconnected && tokio::time::Instant::now() < deadline {
            if let Ok(Some(ScrobblerEvent::Disconnected)) =
                tokio::time::timeout(Duration::from_secs(1), ev_rx.recv()).await
            {
                got_disconnected = true;
            }
        }
        assert!(got_disconnected);
        assert!(!queue_path.exists());

        scrobbler.start_connect();
        let mut got_url = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !got_url && tokio::time::Instant::now() < deadline {
            if let Ok(Some(ScrobblerEvent::AuthUrl(url))) =
                tokio::time::timeout(Duration::from_secs(1), ev_rx.recv()).await
            {
                assert!(url.contains("api_key=kept-key"));
                assert!(url.contains("token=tok-after-disconnect"));
                got_url = true;
            }
        }
        assert!(got_url);
        scrobbler.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn permanent_love_rejection_does_not_block_subsequent_loves_or_scrobbles() {
        let server = spawn_mock(|_, form, _| match form.get("method").map(String::as_str) {
            Some("track.love") => {
                if form.get("track").map(String::as_str) == Some("Bad Track") {
                    (200, r#"{"error":6,"message":"Invalid parameters"}"#.into())
                } else {
                    (200, r#"{}"#.into())
                }
            }
            Some("track.scrobble") => (
                200,
                r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#.into(),
            ),
            _ => (200, r#"{}"#.into()),
        })
        .await;

        let dir = crate::paths::unique_test_dir("lastfm-love-reject-test");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("lastfm_queue.json");
        let mut seed = ScrobbleQueue::load(&queue_path);
        seed.push(QueuedScrobble {
            artist: "Artist C".into(),
            track: "Song C".into(),
            timestamp: crate::scrobble::now_ms() / 1000 - 30,
            duration_secs: 180,
            ..QueuedScrobble::default()
        });
        seed.save();

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let scrobbler = LastFmScrobbler::spawn_with(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            format!("{}/2.0/", server.url),
            None,
            Duration::from_millis(10),
            Duration::from_secs(2),
            true,
            "k".into(),
            ScrobbleOptions {
                sync_loved: true,
                ..ScrobbleOptions::default()
            },
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_secret(Some("s".into()));
        scrobbler.set_session(Some(LastFmSession {
            username: "u".into(),
            key: "sk".into(),
        }));

        // Queue a permanently rejected love first, followed by a valid love.
        scrobbler.sync_love(
            vec![ArtistRef {
                name: "Artist A".into(),
                ..Default::default()
            }],
            "Bad Track".into(),
            true,
        );
        scrobbler.sync_love(
            vec![ArtistRef {
                name: "Artist B".into(),
                ..Default::default()
            }],
            "Good Track".into(),
            true,
        );
        scrobbler.flush();

        let mut got_scrobble = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            let reqs = server.requests.lock().unwrap().clone();
            let loved_good = reqs.iter().any(|(_, f)| {
                f.get("method").map(String::as_str) == Some("track.love")
                    && f.get("track").map(String::as_str) == Some("Good Track")
            });
            while let Ok(ev) = ev_rx.try_recv() {
                if matches!(ev, ScrobblerEvent::LastScrobbled(_)) {
                    got_scrobble = true;
                }
            }
            if loved_good && got_scrobble {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let reqs = server.requests.lock().unwrap().clone();
        assert!(
            reqs.iter().any(|(_, f)| {
                f.get("method").map(String::as_str) == Some("track.love")
                    && f.get("track").map(String::as_str) == Some("Good Track")
            }),
            "valid track.love after a permanent API error must still flush; reqs={reqs:?}"
        );
        assert!(
            got_scrobble,
            "queued scrobble must not be stalled by a permanent track.love rejection"
        );
        scrobbler.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn permanent_scrobble_4xx_bisects_batch_and_drops_only_rejected_entries() {
        let accepted_tracks = Arc::new(Mutex::new(Vec::<String>::new()));
        let accepted_clone = Arc::clone(&accepted_tracks);
        let server = spawn_mock(
            move |_, form, _| match form.get("method").map(String::as_str) {
                Some("track.scrobble") => {
                    let mut tracks = Vec::new();
                    let mut i = 0usize;
                    while let Some(track) = form.get(&format!("track[{i}]")) {
                        tracks.push(track.clone());
                        i += 1;
                    }
                    if tracks.iter().any(|t| t == "Bad Http") {
                        return (400, "Bad Request".into());
                    }
                    if tracks.iter().any(|t| t == "Bad Api") {
                        return (400, r#"{"error":6,"message":"Invalid parameters"}"#.into());
                    }
                    accepted_clone.lock().unwrap().extend(tracks);
                    (
                        200,
                        r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#.into(),
                    )
                }
                _ => (200, r#"{}"#.into()),
            },
        )
        .await;

        let dir = crate::paths::unique_test_dir("lastfm-4xx-bisect-test");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("lastfm_queue.json");
        let base_ts = crate::scrobble::now_ms() / 1000 - 300;
        let mut seed = ScrobbleQueue::load(&queue_path);
        for (i, title) in ["Good 1", "Bad Http", "Bad Api", "Good 2"]
            .into_iter()
            .enumerate()
        {
            seed.push(QueuedScrobble {
                artist: "Artist".into(),
                track: title.into(),
                timestamp: base_ts + (i as i64) * 30,
                duration_secs: 180,
                ..QueuedScrobble::default()
            });
        }
        seed.save();
        assert!(queue_path.exists());

        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let scrobbler = LastFmScrobbler::spawn_with(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            format!("{}/2.0/", server.url),
            None,
            Duration::from_millis(10),
            Duration::from_secs(2),
            true,
            "k".into(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_secret(Some("s".into()));
        scrobbler.set_session(Some(LastFmSession {
            username: "u".into(),
            key: "sk".into(),
        }));
        scrobbler.flush();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while queue_path.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        scrobbler.shutdown().await;

        assert!(
            !queue_path.exists(),
            "queue must drain after bisecting and dropping permanently rejected entries"
        );
        assert_eq!(
            *accepted_tracks.lock().unwrap(),
            vec!["Good 1".to_string(), "Good 2".to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn lastfm_429_retry_after_header_sets_backoff_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let attempts = Arc::new(Mutex::new(Vec::<std::time::Instant>::new()));
        let attempts_server = Arc::clone(&attempts);
        let server_task = tokio::spawn(async move {
            let mut idx = 0usize;
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                attempts_server
                    .lock()
                    .unwrap()
                    .push(std::time::Instant::now());
                let reply = match idx {
                    0 => {
                        let body = r#"{"error":29,"message":"Rate limit exceeded"}"#;
                        format!(
                            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                    1 => {
                        let body = "rate limited";
                        format!(
                            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                    _ => {
                        let body = r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                };
                idx += 1;
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });

        // Direct client check: parses Retry-After seconds on HTTP 429 / error 29.
        let client = LastFmClient::with_base_url(
            Http::new(reqwest::Client::new()),
            format!("http://{addr}/2.0/"),
            "k".into(),
            "s".into(),
        );
        let session = LastFmSession {
            username: "u".into(),
            key: "sk".into(),
        };
        let sample = QueuedScrobble {
            artist: "Artist".into(),
            track: "Track".into(),
            timestamp: crate::scrobble::now_ms() / 1000 - 30,
            duration_secs: 180,
            ..QueuedScrobble::default()
        };
        let err = client
            .scrobble_batch(&session, std::slice::from_ref(&sample))
            .await
            .unwrap_err();
        assert_eq!(err, LastFmError::RateLimited(Some(Duration::from_secs(7))));

        // End-to-end actor check: Retry-After: 1 overrides the 60 s default backoff
        // so the queued scrobble retries after ~1 s and drains cleanly.
        let dir = crate::paths::unique_test_dir("lastfm-429-retry-after");
        let _ = std::fs::remove_dir_all(&dir);
        let queue_path = dir.join("lastfm_queue.json");
        let mut seed = ScrobbleQueue::load(&queue_path);
        seed.push(sample);
        seed.save();

        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let scrobbler = LastFmScrobbler::spawn_with(
            queue_path.clone(),
            Http::new(reqwest::Client::new()),
            format!("http://{addr}/2.0/"),
            None,
            Duration::from_millis(10),
            Duration::from_secs(2),
            true,
            "k".into(),
            ScrobbleOptions::default(),
            true,
            move |event| {
                let _ = ev_tx.send(event);
            },
        );
        scrobbler.set_secret(Some("s".into()));
        scrobbler.set_session(Some(session));
        scrobbler.set_credentials_loaded();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while queue_path.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        scrobbler.shutdown().await;
        server_task.abort();

        assert!(
            !queue_path.exists(),
            "scrobble must retry and drain after Retry-After: 1 rather than waiting 60 s"
        );
        let times = attempts.lock().unwrap();
        assert_eq!(times.len(), 3);
        assert!(
            times[2].duration_since(times[1]) >= Duration::from_millis(800),
            "retry must honor Retry-After: 1s, gap={:?}",
            times[2].duration_since(times[1])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refusal that is not about the song (a proxy's 403) is tried again,
    /// as a scrobble is.
    #[tokio::test]
    async fn a_love_refused_by_the_way_there_is_sent_again() {
        let server = spawn_mock(|_, form, _| match form.get("method").map(String::as_str) {
            Some("track.love") => (403, "<html>blocked</html>".into()),
            _ => (200, r#"{}"#.into()),
        })
        .await;
        let dir = crate::paths::unique_test_dir("lastfm-love-403-test");
        let _ = std::fs::remove_dir_all(&dir);
        let scrobbler = LastFmScrobbler::spawn_with(
            dir.join("lastfm_queue.json"),
            Http::new(reqwest::Client::new()),
            format!("{}/2.0/", server.url),
            None,
            Duration::from_millis(10),
            Duration::from_secs(2),
            true,
            "k".into(),
            ScrobbleOptions {
                sync_loved: true,
                ..ScrobbleOptions::default()
            },
            true,
            |_| {},
        );
        scrobbler.set_secret(Some("s".into()));
        scrobbler.set_session(Some(LastFmSession {
            username: "u".into(),
            key: "sk".into(),
        }));
        scrobbler.sync_love(
            vec![ArtistRef {
                name: "A".into(),
                ..Default::default()
            }],
            "T".into(),
            true,
        );
        let loves = || {
            server
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, f)| f.get("method").map(String::as_str) == Some("track.love"))
                .count()
        };
        let wait = |wanted: usize| async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            while loves() < wanted && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            loves()
        };
        assert_eq!(wait(1).await, 1);
        // Turning it on again ends the wait after a failure.
        scrobbler.set_enabled(true);
        assert_eq!(wait(2).await, 2);
        scrobbler.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
