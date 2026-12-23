//! Scrobble to Last.fm with the listener's own API key.
//!
//! The key is a public setting; the API secret and the session key live
//! only in the platform credential store and never in logs, errors or
//! `Debug` output. The backend arms one track at a time from the engine's
//! state reports: `updateNowPlaying` goes out once per track and the
//! scrobble is queued once the track has played half (or four minutes,
//! whichever comes first). Tracks of 30 s or less never scrobble. The
//! queue (`state/lastfm_queue.json`) survives restarts and drains in
//! batches with exponential backoff.

use std::fmt;
use std::path::{Path, PathBuf};

/// Public API endpoint (tests point the client at 127.0.0.1).
pub const API_URL: &str = "https://ws.audioscrobbler.com/2.0/";
/// Page the listener authorizes: `?api_key=..&token=..`.
pub const AUTH_PAGE: &str = "https://www.last.fm/api/auth/";
/// Ceiling of the local queue of pending scrobbles.
pub const QUEUE_CAP: usize = 200;
/// How many scrobbles one `track.scrobble` call carries.
pub const SCROBBLE_BATCH: usize = 50;

/// The API secret wrapped: `Debug` shows only its length, never the value.
#[derive(Clone)]
struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Secret")
            .field("len", &self.0.len())
            .finish_non_exhaustive()
    }
}

/// The Last.fm API client (the listener's own key and secret).
#[derive(Clone)]
pub struct LastFmClient {
    key: String,
    secret: Secret,
    http: crate::http::Http,
    base_url: String,
}

impl fmt::Debug for LastFmClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LastFmClient")
            .field("key_len", &self.key.len())
            .field("secret", &self.secret)
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

/// A Last.fm failure. No variant carries the key, the secret, the
/// session key or a token: only the code and message the service sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LastFmError {
    /// The network failed (no URL, no body: either could hold a secret).
    #[error("the last.fm network request failed")]
    Network,
    /// The API answered `{"error":N,"message":".."}`.
    #[error("last.fm refused (code {code}): {message}")]
    Api { code: i64, message: String },
    /// A 200 response with an unexpected body.
    #[error("unexpected last.fm response")]
    Unexpected,
}

impl LastFmClient {
    /// Builds the client from the listener's key and secret.
    pub fn new(key: impl Into<String>, secret: impl Into<String>, http: crate::http::Http) -> Self {
        Self {
            key: key.into(),
            secret: Secret(secret.into()),
            http,
            base_url: API_URL.to_string(),
        }
    }

    /// Alternate base (tests point at 127.0.0.1).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// The `api_sig`: parameters sorted by name, concatenated as
    /// `name + value` with no separator, the secret appended, all as
    /// lowercase hex md5. The secret never leaves this function.
    pub fn api_sig(&self, params: &[(&str, &str)]) -> String {
        let mut ordenados: Vec<(&str, &str)> = params.to_vec();
        ordenados.sort_by(|a, b| a.0.cmp(b.0));
        let mut base = String::new();
        for (nome, valor) in ordenados {
            base.push_str(nome);
            base.push_str(valor);
        }
        base.push_str(&self.secret.0);
        use md5::Digest;
        format!("{:x}", md5::Md5::digest(base.as_bytes()))
    }

    /// `auth.getToken`: step 1 of the sign-in (step 2 is the listener
    /// opening the auth page with this token).
    pub async fn get_token(&self) -> Result<String, LastFmError> {
        let params = [("api_key", self.key.as_str()), ("method", "auth.getToken")];
        let sig = self.api_sig(&params);
        let resposta: serde_json::Value = self
            .post(&params, &sig)
            .await?
            .json()
            .await
            .map_err(|_| LastFmError::Unexpected)?;
        check_error(&resposta)?;
        resposta
            .get("token")
            .and_then(|t| t.as_str())
            .map(str::to_string)
            .ok_or(LastFmError::Unexpected)
    }

    /// The page the listener authorizes with the `get_token` token.
    pub fn auth_page(&self, token: &str) -> String {
        format!("{AUTH_PAGE}?api_key={}&token={token}", self.key)
    }

    /// `auth.getSession`: trades the authorized token for the session
    /// (display name plus the key signing the scrobbles).
    pub async fn get_session(&self, token: &str) -> Result<LastFmSessionData, LastFmError> {
        let params = [
            ("api_key", self.key.as_str()),
            ("method", "auth.getSession"),
            ("token", token),
        ];
        let sig = self.api_sig(&params);
        let resposta: serde_json::Value = self
            .post(&params, &sig)
            .await?
            .json()
            .await
            .map_err(|_| LastFmError::Unexpected)?;
        check_error(&resposta)?;
        let sessao = resposta.get("session").ok_or(LastFmError::Unexpected)?;
        let name = sessao
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or(LastFmError::Unexpected)?;
        let key = sessao
            .get("key")
            .and_then(|k| k.as_str())
            .ok_or(LastFmError::Unexpected)?;
        Ok(LastFmSessionData {
            name: name.to_string(),
            session_key: key.to_string(),
        })
    }

    /// `track.updateNowPlaying`: tells what started playing.
    pub async fn update_now_playing(
        &self,
        session_key: &str,
        track: &TrackMeta,
    ) -> Result<(), LastFmError> {
        let album = track.album.as_deref().unwrap_or("");
        let params = [
            ("api_key", self.key.as_str()),
            ("artist", track.artist.as_str()),
            ("method", "track.updateNowPlaying"),
            ("sk", session_key),
            ("track", track.title.as_str()),
            ("album", album),
        ];
        let sig = self.api_sig(&params);
        let resposta: serde_json::Value = self
            .post(&params, &sig)
            .await?
            .json()
            .await
            .map_err(|_| LastFmError::Unexpected)?;
        check_error(&resposta)?;
        Ok(())
    }

    /// `track.scrobble` in batches (up to `SCROBBLE_BATCH` per call).
    pub async fn scrobble_batch(
        &self,
        session_key: &str,
        batch: &[PendingScrobble],
    ) -> Result<(), LastFmError> {
        let mut campos: Vec<(String, String)> = vec![
            ("api_key".into(), self.key.clone()),
            ("method".into(), "track.scrobble".into()),
            ("sk".into(), session_key.to_string()),
        ];
        for (i, item) in batch.iter().enumerate() {
            campos.push((format!("artist[{i}]"), item.artist.clone()));
            campos.push((format!("track[{i}]"), item.title.clone()));
            campos.push((format!("timestamp[{i}]"), item.timestamp.to_string()));
            if let Some(album) = &item.album {
                campos.push((format!("album[{i}]"), album.clone()));
            }
        }
        let refs: Vec<(&str, &str)> = campos
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let sig = self.api_sig(&refs);
        let resposta: serde_json::Value = self
            .post(&refs, &sig)
            .await?
            .json()
            .await
            .map_err(|_| LastFmError::Unexpected)?;
        check_error(&resposta)?;
        Ok(())
    }

    /// POST with `api_sig`: the secret never travels in the sent fields.
    async fn post(
        &self,
        params: &[(&str, &str)],
        sig: &str,
    ) -> Result<reqwest::Response, LastFmError> {
        let mut form = params.to_vec();
        form.push(("api_sig", sig));
        form.push(("format", "json"));
        self.http
            .client()
            .map_err(|_| LastFmError::Network)?
            .post(&self.base_url)
            .form(&form)
            .send()
            .await
            .map_err(|_| LastFmError::Network)?
            .error_for_status()
            .map_err(|_| LastFmError::Network)
    }
}

/// Returns the API error when the body holds `{"error":N,...}`.
fn check_error(resposta: &serde_json::Value) -> Result<(), LastFmError> {
    if let Some(code) = resposta.get("error").and_then(|e| e.as_i64()) {
        let message = resposta
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        return Err(LastFmError::Api { code, message });
    }
    Ok(())
}

/// The signed-in session: display name plus the key signing scrobbles.
/// `Debug` omits the key (it works as a password).
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LastFmSessionData {
    pub name: String,
    #[serde(rename = "key")]
    session_key: String,
}

impl fmt::Debug for LastFmSessionData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LastFmSessionData")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl LastFmSessionData {
    /// Builds the session from `auth.getSession`.
    pub fn new(name: impl Into<String>, session_key: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            session_key: session_key.into(),
        }
    }

    /// The key signing `updateNowPlaying` and scrobbles.
    pub fn session_key(&self) -> &str {
        &self.session_key
    }
}

/// Least metadata for a scrobble.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackMeta {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
}

impl TrackMeta {
    /// Worth a scrobble only with a non-empty artist and title.
    pub fn has_metadata(&self) -> bool {
        !self.artist.trim().is_empty() && !self.title.trim().is_empty()
    }
}

/// Whether a track played for `played_secs` is worth a scrobble: half
/// of it, or four minutes, whichever comes first; 30 s or less never.
pub fn should_scrobble(played_secs: u64, duration_secs: u64) -> bool {
    if duration_secs <= 30 {
        return false;
    }
    if played_secs >= 240 {
        return true;
    }
    played_secs.saturating_mul(2) >= duration_secs
}

/// Arms the current track's scrobble: armed once per track when it has
/// metadata (the stamp is the start), never without metadata.
#[derive(Debug, Default, Clone)]
pub struct ScrobbleArm {
    armed_id: Option<u64>,
    armed_at_ms: Option<i64>,
    now_playing_sent: bool,
    scrobbled: bool,
}

impl ScrobbleArm {
    /// Arms track `id` when it has metadata and is not armed yet;
    /// returns `true` only on a new arming.
    pub fn on_track(&mut self, id: u64, has_metadata: bool, now_ms: i64) -> bool {
        if !has_metadata {
            return false;
        }
        if self.armed_id == Some(id) {
            return false;
        }
        self.armed_id = Some(id);
        self.armed_at_ms = Some(now_ms);
        self.now_playing_sent = false;
        self.scrobbled = false;
        true
    }

    /// Disarms (track change, sign-out): nothing more is sent.
    pub fn disarm(&mut self) {
        *self = Self::default();
    }

    /// The armed track and its start stamp, if any.
    pub fn armed(&self) -> Option<(u64, i64)> {
        Some((self.armed_id?, self.armed_at_ms?))
    }

    /// Marks `updateNowPlaying` as sent; `true` only the first time.
    pub fn mark_now_playing(&mut self) -> bool {
        if self.armed_id.is_none() || self.now_playing_sent {
            return false;
        }
        self.now_playing_sent = true;
        true
    }

    /// Marks the scrobble as queued; `true` only the first time.
    pub fn mark_scrobbled(&mut self) -> bool {
        if self.armed_id.is_none() || self.scrobbled {
            return false;
        }
        self.scrobbled = true;
        true
    }
}

/// One scrobble waiting on the network: the stamp is when playing started.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingScrobble {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub timestamp: i64,
}

/// The local queue: `state/lastfm_queue.json`.
pub fn queue_path(dirs: &crate::paths::AppDirs) -> PathBuf {
    dirs.lastfm_queue_file()
}

/// Reads the queue from disk; a missing or corrupt file is an empty
/// queue (nothing is deleted: the next conscious write replaces it).
pub fn load_queue(path: &Path) -> Vec<PendingScrobble> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Writes the queue (creates the directory; ignores errors: the next
/// tick tries again).
fn store_queue(path: &Path, queue: &[PendingScrobble]) {
    if path
        .parent()
        .is_some_and(|p| std::fs::create_dir_all(p).is_err())
    {
        return;
    }
    if let Ok(text) = serde_json::to_string(queue) {
        let _ = std::fs::write(path, text);
    }
}

/// Queues a scrobble; past the ceiling the oldest one drops.
pub fn push_scrobble(path: &Path, item: PendingScrobble) {
    let mut queue = load_queue(path);
    queue.push(item);
    while queue.len() > QUEUE_CAP {
        queue.remove(0);
    }
    store_queue(path, &queue);
}

/// Takes up to `SCROBBLE_BATCH` from the front to send.
pub fn take_batch(path: &Path) -> Vec<PendingScrobble> {
    let queue = load_queue(path);
    queue.into_iter().take(SCROBBLE_BATCH).collect()
}

/// Confirms a sent batch: removes its first `n` items.
pub fn ack_batch(path: &Path, n: usize) {
    let mut queue = load_queue(path);
    queue.drain(..n.min(queue.len()));
    store_queue(path, &queue);
}

/// Wait between queue flushes: 60 s, 120 s, 240 s, up to one hour.
pub fn retry_delay_secs(fails: u32) -> u64 {
    60u64.saturating_mul(1u64 << fails.min(6)).min(3600)
}

/// Builds the client from the settings key and the vault secret;
/// `None` when either is missing or blank.
pub fn client_from_parts(
    key: &str,
    secret: &str,
    http: &crate::http::Http,
) -> Option<LastFmClient> {
    if key.trim().is_empty() || secret.is_empty() {
        return None;
    }
    Some(LastFmClient::new(key.trim(), secret, http.clone()))
}

/// Step 1 of the sign-in: asks for the token and returns it with the
/// page the listener authorizes in the browser.
pub async fn begin_login(client: &LastFmClient) -> Result<(String, String), LastFmError> {
    let token = client.get_token().await?;
    let url = client.auth_page(&token);
    Ok((token, url))
}

/// Step 2 of the sign-in: waits for the listener to authorize the
/// token, polling every 5 s; the caller caps the total (300 s).
/// Error 14 ("token not authorized yet") is not an error: wait more.
pub async fn wait_session(
    client: &LastFmClient,
    token: &str,
) -> Result<LastFmSessionData, LastFmError> {
    loop {
        match client.get_session(token).await {
            Ok(session) => return Ok(session),
            Err(LastFmError::Api { code: 14, .. }) => {}
            Err(other) => return Err(other),
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}

/// What the engine reports about the playing track, cheaply copied off
/// the engine thread.
#[derive(Clone, Debug)]
pub struct TrackSnapshot {
    /// The engine's `track_sequence`: a new play arms anew.
    pub seq: u64,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub duration_secs: u64,
    /// Music videos never scrobble.
    pub video: bool,
}

impl TrackSnapshot {
    /// Builds the snapshot the scrobbler arms from an engine report.
    pub fn of(seq: u64, track: &crate::tidal_engine::LocalTrack) -> Self {
        Self {
            seq,
            artist: track.artist_names(),
            title: track.title.clone(),
            album: (!track.album.is_empty()).then(|| track.album.clone()),
            duration_secs: u64::from(track.duration_ms) / 1000,
            video: track.is_video(),
        }
    }

    /// Worth ever tracking: music with a named artist and title.
    pub fn has_metadata(&self) -> bool {
        !self.video
            && TrackMeta {
                artist: self.artist.clone(),
                title: self.title.clone(),
                album: None,
            }
            .has_metadata()
    }

    fn meta(&self) -> TrackMeta {
        TrackMeta {
            artist: self.artist.clone(),
            title: self.title.clone(),
            album: self.album.clone(),
        }
    }
}

enum Msg {
    Observe(TrackSnapshot),
    Enabled(bool),
    Creds(Option<(LastFmClient, LastFmSessionData)>),
    Flush,
    Disarm,
    Shutdown(tokio::sync::oneshot::Sender<()>),
}

/// The scrobble worker, owned by the backend. It runs on the runtime:
/// the 250 ms tick arms each track once, sends `updateNowPlaying`,
/// queues the scrobble at the threshold and drains the file queue in
/// batches with backoff. Nothing here touches the UI thread.
#[derive(Clone)]
pub struct Scrobbler {
    sender: tokio::sync::mpsc::UnboundedSender<Msg>,
}

impl Scrobbler {
    /// Starts the worker on the current runtime.
    pub fn spawn(queue_file: PathBuf) -> Self {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(run(receiver, queue_file));
        Self { sender }
    }

    /// Takes one engine report. Cheap; called on the engine's thread.
    pub fn observe(&self, snapshot: TrackSnapshot) {
        let _ = self.sender.send(Msg::Observe(snapshot));
    }

    /// The settings toggle.
    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.sender.send(Msg::Enabled(enabled));
    }

    /// The signed-in client and session, or `None` when signed out.
    pub fn set_creds(&self, creds: Option<(LastFmClient, LastFmSessionData)>) {
        let _ = self.sender.send(Msg::Creds(creds));
    }

    /// Drains what waits, for a few seconds (quit, sign-out).
    pub fn flush(&self) {
        let _ = self.sender.send(Msg::Flush);
    }

    /// Forgets the armed track (disconnect): nothing more is sent.
    pub fn disarm(&self) {
        let _ = self.sender.send(Msg::Disarm);
    }

    /// Ends the worker; the file queue keeps what was not sent.
    pub async fn shutdown(&self) {
        let (done, wait) = tokio::sync::oneshot::channel();
        if self.sender.send(Msg::Shutdown(done)).is_err() {
            return;
        }
        let _ = wait.await;
    }
}

async fn run(mut receiver: tokio::sync::mpsc::UnboundedReceiver<Msg>, queue_file: PathBuf) {
    let mut arm = ScrobbleArm::default();
    let mut current: Option<TrackSnapshot> = None;
    let mut creds: Option<(LastFmClient, LastFmSessionData)> = None;
    let mut enabled = false;
    let mut fails: u32 = 0;
    let mut retry_at_ms: i64 = 0;
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            msg = receiver.recv() => {
                let Some(msg) = msg else { break };
                match msg {
                    Msg::Observe(snapshot) => {
                        let now = crate::play_report::now_ms();
                        arm.on_track(snapshot.seq, snapshot.has_metadata(), now);
                        current = Some(snapshot);
                    }
                    Msg::Enabled(on) => enabled = on,
                    Msg::Creds(next) => creds = next,
                    Msg::Flush => {
                        let pair = creds.as_ref().map(|(c, s)| (c, s));
                        flush(&queue_file, pair, &mut fails, &mut retry_at_ms).await;
                    }
                    Msg::Disarm => {
                        arm.disarm();
                        current = None;
                    }
                    Msg::Shutdown(done) => {
                        let _ = done.send(());
                        break;
                    }
                }
            }
            _ = tick.tick() => {
                if !enabled {
                    continue;
                }
                let Some((id, inicio_ms)) = arm.armed() else {
                    continue;
                };
                let Some(track) = current.as_ref() else {
                    continue;
                };
                if track.seq != id {
                    continue;
                }
                let now = crate::play_report::now_ms();
                let played_secs = (now.saturating_sub(inicio_ms).max(0) as u64) / 1000;
                let want_np = arm.mark_now_playing();
                let want_sc = should_scrobble(played_secs, track.duration_secs)
                    && arm.mark_scrobbled();
                let queue_waiting =
                    now >= retry_at_ms && queue_file.exists() && !load_queue(&queue_file).is_empty();
                if !want_np && !want_sc && !queue_waiting {
                    continue;
                }
                let Some((client, session)) = creds.as_ref() else {
                    continue;
                };
                let key = session.session_key().to_string();
                if want_np
                    && let Err(error) = client.update_now_playing(&key, &track.meta()).await
                {
                    log::warn!("last.fm: now-playing failed: {error}");
                }
                if want_sc {
                    push_scrobble(
                        &queue_file,
                        PendingScrobble {
                            artist: track.artist.clone(),
                            title: track.title.clone(),
                            album: track.album.clone(),
                            timestamp: inicio_ms / 1000,
                        },
                    );
                }
                flush(&queue_file, Some((client, session)), &mut fails, &mut retry_at_ms).await;
            }
        }
    }
}

/// Sends every queued batch; on failure backs off and tries later.
async fn flush(
    queue_file: &Path,
    creds: Option<(&LastFmClient, &LastFmSessionData)>,
    fails: &mut u32,
    retry_at_ms: &mut i64,
) {
    let Some((client, session)) = creds else {
        return;
    };
    let key = session.session_key().to_string();
    loop {
        let batch = take_batch(queue_file);
        if batch.is_empty() {
            break;
        }
        let sent = batch.len();
        match client.scrobble_batch(&key, &batch).await {
            Ok(()) => {
                ack_batch(queue_file, sent);
                *fails = 0;
            }
            Err(error) => {
                log::warn!("last.fm: scrobble failed: {error}");
                *fails = fails.saturating_add(1);
                break;
            }
        }
    }
    *retry_at_ms = if *fails == 0 {
        0
    } else {
        crate::play_report::now_ms() + (retry_delay_secs(*fails).saturating_mul(1000) as i64)
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Minimal HTTP/1.1 server on 127.0.0.1: answers the script in
    /// order and keeps the bodies it received (the query never holds
    /// the secret).
    struct Fixture {
        base_url: String,
        bodies: Arc<Mutex<Vec<String>>>,
    }

    async fn fixture(respostas: Vec<&str>) -> Fixture {
        let fila: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(
            respostas.into_iter().map(str::to_string).collect(),
        ));
        let bodies: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/", listener.local_addr().unwrap());
        let fila_task = fila.clone();
        let bodies_task = bodies.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let fila = fila_task.clone();
                let bodies = bodies_task.clone();
                tokio::spawn(async move {
                    let mut pedido = vec![0u8; 65536];
                    let Ok(n) = socket.read(&mut pedido).await else {
                        return;
                    };
                    let texto = String::from_utf8_lossy(&pedido[..n]).into_owned();
                    let corpo = texto.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                    bodies.lock().unwrap().push(corpo);
                    let corpo_resp = fila
                        .lock()
                        .unwrap()
                        .pop_front()
                        .unwrap_or_else(|| r#"{"error":1,"message":"sem roteiro"}"#.into());
                    let resposta = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{corpo_resp}",
                        corpo_resp.len()
                    );
                    let _ = socket.write_all(resposta.as_bytes()).await;
                });
            }
        });
        Fixture { base_url, bodies }
    }

    fn cliente(base_url: String) -> (LastFmClient, &'static str, &'static str) {
        // Fixed test secrets (never real, never on the network).
        let secret = "segredo-de-teste-07";
        let sessao = "sessao-de-teste-07";
        let http = crate::http::Http::new(reqwest::Client::new());
        let client =
            LastFmClient::new("chave-de-teste", secret, http).with_base_url(base_url.clone());
        let _ = base_url;
        (client, secret, sessao)
    }

    fn temp_queue() -> (TempGuard, PathBuf) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-lastfm-tests-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lastfm_queue.json");
        (TempGuard(dir), path)
    }

    struct TempGuard(PathBuf);

    impl Drop for TempGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn api_sig_matches_reference_vector() {
        // Reference vector: parameters out of order, `api_sig` sorts
        // (api_key, method, token), concatenates with no separator,
        // appends the secret and takes the md5. Checked with `md5sum(1)`.
        let http = crate::http::Http::new(reqwest::Client::new());
        let client = LastFmClient::new(
            "b25b959554ed76058ac220b7b2e0a026",
            "4f7b2a8af982926f808481cf16b2627ff7",
            http,
        );
        let sig = client.api_sig(&[
            ("token", "9c35a9a0ca7a498a4497df1b2294ae14"),
            ("method", "auth.getSession"),
            ("api_key", "b25b959554ed76058ac220b7b2e0a026"),
        ]);
        assert_eq!(sig, "446d7011c862dfa0e07f13c59221ffc9");
    }

    #[test]
    fn should_scrobble_halves_and_caps() {
        // Half counts...
        assert!(should_scrobble(100, 200));
        assert!(!should_scrobble(99, 200));
        assert!(should_scrobble(16, 31));
        assert!(!should_scrobble(15, 31));
        // ...the four-minute ceiling comes before half on long tracks...
        assert!(should_scrobble(240, 600));
        assert!(!should_scrobble(239, 600));
        // ...and 30 s or less never counts, not even whole.
        assert!(!should_scrobble(30, 30));
        assert!(!should_scrobble(20, 20));
        assert!(!should_scrobble(0, 200));
    }

    #[test]
    fn secret_never_in_error_or_debug() {
        let secret = "segredo-sensivel-xyz";
        let key = "chave-sensivel-xyz";
        let http = crate::http::Http::new(reqwest::Client::new());
        let client = LastFmClient::new(key, secret, http);
        let redigido = format!("{client:?}");
        assert!(
            !redigido.contains(secret),
            "Debug leaked the secret: {redigido}"
        );
        assert!(!redigido.contains(key), "Debug leaked the key: {redigido}");

        let sessao = LastFmSessionData::new("ouvinte", "sessao-sensivel-xyz");
        let redigida = format!("{sessao:?}");
        assert!(
            !redigida.contains("sessao-sensivel-xyz"),
            "Debug leaked the session: {redigida}"
        );

        for erro in [
            LastFmError::Network,
            LastFmError::Api {
                code: 9,
                message: "chave inválida".into(),
            },
            LastFmError::Unexpected,
        ] {
            assert!(!format!("{erro}").contains(secret));
            assert!(!format!("{erro:?}").contains(secret));
        }
    }

    fn local_track(
        uri: &str,
        artist: &str,
        title: &str,
        duration_ms: u32,
    ) -> crate::tidal_engine::LocalTrack {
        crate::tidal_engine::LocalTrack {
            uri: uri.into(),
            title: title.into(),
            artists: vec![crate::api::models::ArtistRef {
                name: artist.into(),
                ..Default::default()
            }],
            album: "Álbum".into(),
            duration_ms,
            ..Default::default()
        }
    }

    #[test]
    fn snapshot_carries_what_the_scrobble_needs() {
        let snapshot = TrackSnapshot::of(
            7,
            &local_track("tidal:track:1", "Artista", "Faixa", 200_000),
        );
        assert_eq!(snapshot.seq, 7);
        assert_eq!(snapshot.artist, "Artista");
        assert_eq!(snapshot.title, "Faixa");
        assert_eq!(snapshot.album.as_deref(), Some("Álbum"));
        assert_eq!(snapshot.duration_secs, 200);
        assert!(!snapshot.video);
        assert!(snapshot.has_metadata());

        // Videos never arm, and an empty album is no album.
        let video = TrackSnapshot::of(
            8,
            &local_track("tidal:video:1", "Artista", "Clipe", 200_000),
        );
        assert!(video.video);
        assert!(!video.has_metadata());
        let mut bare = local_track("tidal:track:2", "Artista", "Faixa", 200_000);
        bare.album.clear();
        assert_eq!(TrackSnapshot::of(9, &bare).album, None);
    }

    #[test]
    fn scrobble_arms_once_and_never_without_metadata() {
        let mut arm = ScrobbleArm::default();
        // Arms once at the start...
        assert!(arm.on_track(7, true, 1_000));
        assert_eq!(arm.armed(), Some((7, 1_000)));
        // ...re-arming the same track is a no-op...
        assert!(!arm.on_track(7, true, 2_000));
        assert_eq!(arm.armed(), Some((7, 1_000)));
        // ...a new track without metadata never arms...
        assert!(!arm.on_track(8, false, 3_000));
        assert_eq!(arm.armed(), Some((7, 1_000)));
        // ...and a new track with metadata re-arms from scratch.
        assert!(arm.on_track(9, true, 4_000));
        assert_eq!(arm.armed(), Some((9, 4_000)));

        // Without metadata from the start: nothing armed.
        let mut vazio = ScrobbleArm::default();
        assert!(!vazio.on_track(9, false, 5_000));
        assert_eq!(vazio.armed(), None);
        // Each send counts once per arming.
        assert!(arm.mark_now_playing());
        assert!(!arm.mark_now_playing());
        assert!(arm.mark_scrobbled());
        assert!(!arm.mark_scrobbled());
        arm.disarm();
        assert_eq!(arm.armed(), None);
    }

    #[test]
    fn queue_caps_at_200_and_batches_50() {
        let (_guard, caminho) = temp_queue();
        for i in 0..210 {
            push_scrobble(
                &caminho,
                PendingScrobble {
                    artist: format!("artista {i}"),
                    title: format!("faixa {i}"),
                    album: None,
                    timestamp: i64::from(i),
                },
            );
        }
        let fila = load_queue(&caminho);
        assert_eq!(fila.len(), QUEUE_CAP);
        // The oldest dropped: the first is index 10.
        assert_eq!(fila[0].timestamp, 10);
        assert_eq!(take_batch(&caminho).len(), SCROBBLE_BATCH);
        ack_batch(&caminho, SCROBBLE_BATCH);
        assert_eq!(load_queue(&caminho).len(), QUEUE_CAP - SCROBBLE_BATCH);
        // A corrupt file is an empty queue, without deleting the file.
        std::fs::write(&caminho, "{isto nao e json").unwrap();
        assert!(load_queue(&caminho).is_empty());
    }

    #[test]
    fn retry_delay_grows_exponentially_with_cap() {
        assert_eq!(retry_delay_secs(0), 60);
        assert_eq!(retry_delay_secs(1), 120);
        assert_eq!(retry_delay_secs(2), 240);
        assert_eq!(retry_delay_secs(6), 3600);
        assert_eq!(retry_delay_secs(100), 3600);
    }

    #[tokio::test]
    async fn get_token_posts_sig_without_secret() {
        let servidor = fixture(vec![r#"{"token":"tok-123"}"#]).await;
        let (client, secret, _) = cliente(servidor.base_url.clone());
        let token = client.get_token().await.unwrap();
        assert_eq!(token, "tok-123");
        let corpos = servidor.bodies.lock().unwrap();
        assert_eq!(corpos.len(), 1);
        assert!(corpos[0].contains("method=auth.getToken"));
        assert!(corpos[0].contains("api_sig="));
        assert!(
            !corpos[0].contains(secret),
            "the secret went on the network"
        );
    }

    #[tokio::test]
    async fn get_session_returns_name_and_key() {
        let servidor = fixture(vec![r#"{"session":{"name":"ouvinte","key":"sess-456"}}"#]).await;
        let (client, secret, _) = cliente(servidor.base_url.clone());
        let sessao = client.get_session("tok-123").await.unwrap();
        assert_eq!(sessao.name, "ouvinte");
        assert_eq!(sessao.session_key(), "sess-456");
        let corpos = servidor.bodies.lock().unwrap();
        assert!(corpos[0].contains("method=auth.getSession"));
        assert!(!corpos[0].contains(secret));
    }

    #[tokio::test]
    async fn api_error_maps_code_and_message() {
        let servidor = fixture(vec![r#"{"error":9,"message":"Invalid session key"}"#]).await;
        let (client, _, _) = cliente(servidor.base_url.clone());
        let erro = client.get_token().await.unwrap_err();
        assert_eq!(
            erro,
            LastFmError::Api {
                code: 9,
                message: "Invalid session key".into()
            }
        );
    }

    #[tokio::test]
    async fn network_failure_is_network_without_leak() {
        let (client, secret, _) = cliente("http://127.0.0.1:1/".into());
        let erro = client.get_token().await.unwrap_err();
        assert_eq!(erro, LastFmError::Network);
        assert!(!format!("{erro:?}").contains(secret));
    }

    #[tokio::test]
    async fn scrobble_batch_sends_indexed_fields() {
        let servidor = fixture(vec![r#"{"scrobbles":{"@attr":{}}}"#]).await;
        let (client, secret, sessao) = cliente(servidor.base_url.clone());
        client
            .scrobble_batch(
                sessao,
                &[PendingScrobble {
                    artist: "Artista".into(),
                    title: "Faixa".into(),
                    album: Some("Álbum".into()),
                    timestamp: 1_700_000_000,
                }],
            )
            .await
            .unwrap();
        let corpos = servidor.bodies.lock().unwrap();
        assert!(corpos[0].contains("method=track.scrobble"));
        assert!(corpos[0].contains("artist%5B0%5D=Artista"));
        assert!(corpos[0].contains("timestamp%5B0%5D=1700000000"));
        assert!(!corpos[0].contains(secret));
    }
}
