//! A plugin's `fetch` (and Node's `http` and `https` requests): one request
//! with its redirects, each hop put to the host's outbound policy first, and
//! a body the plugin gets while it is still arriving.
//!
//! `fetch` answers once the head is here, as Chromium's does. A body that is
//! complete a moment later comes with it; any other stays *live*: its pieces
//! wait here under a token, at most [`AHEAD`] bytes of them, and the
//! connection is read no further until the plugin takes them. So a server's
//! event stream, an answer written word by word and a long download with the
//! plugin's own progress bar all work, whatever they weigh. A plugin that
//! wants the body whole gets it through [`super::downloads`] ([`rest`]).
//!
//! A live body goes when it is read to its end, when its response is dropped
//! or its fetch aborted ([`release`]), when a plugin reading it piece by
//! piece stops ([`stop_plugin`]), and soon after that when it was never
//! asked for ([`drop_unread`]); the connection closes with it. A token is
//! known to the shims alone, inside the response it came with: whoever was given that
//! response (a plugin that wraps `window.fetch`) reads its body.
//!
//! A request of Node's `http` may ask the server for another protocol on the
//! same connection (a WebSocket). The connection then waits under a token
//! too, until the plugin takes it over as a socket ([`upgraded`]).

use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::host::NetVerdict;
use super::socket::{Stream, code_of};
use super::{RuntimeId, downloads};

/// The most redirects one plugin fetch follows (as browsers do).
const MAX_REDIRECTS: usize = 20;

/// How long a server may take to answer with a head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a body asked for whole may stand still.
const IDLE: Duration = Duration::from_secs(60);

/// How long `fetch` waits for a body to be complete before it answers with
/// what is there: most are a moment after their head.
const SOON: Duration = Duration::from_millis(30);

/// How much of a live body waits for the plugin.
const AHEAD: usize = 1 << 20;

/// How much all live bodies hold together before each gets its next piece
/// only once the last one was read: a plugin may keep any number of answers
/// it never reads.
const MOST_AHEAD: usize = 64 << 20;

/// What reads a body's file or a live body calls it by when it is gone.
const GONE: &str = "TypeError: the response body is gone (read twice, or its plugin stopped)";

use super::runtime::STOPPED;

/// The client behind a plugin's `fetch` (and Node `http`/`https`). It speaks
/// HTTP/1.1 only, as Node's `https` does and as TIDAL's Electron plugins
/// reach their services. Google's translate endpoint answers every HTTP/2
/// request from this client with 429 (TranslateLyrics, TidalLyricsTranslate)
/// and the same request over HTTP/1.1 with 200. It follows no redirect
/// itself: see [`fetch`].
pub fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(concat!("Tidalfast-Luna/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .tcp_keepalive(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .http1_only()
}

/// The client of one runtime's plugins and the thread its connections run
/// on.
pub struct Http {
    client: reqwest::Client,
    /// For Node's `http`, which hands a packed body on as it came.
    raw: OnceLock<reqwest::Client>,
    io: Option<tokio::runtime::Runtime>,
}

impl Http {
    pub fn new() -> Result<Http, String> {
        let io = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("luna-fetch")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let client = client_builder().build().map_err(|e| e.to_string())?;
        Ok(Http {
            client,
            raw: OnceLock::new(),
            io: Some(io),
        })
    }

    fn client(&self, redirects: Redirects) -> Result<&reqwest::Client, String> {
        if redirects != Redirects::Show {
            return Ok(&self.client);
        }
        if let Some(raw) = self.raw.get() {
            return Ok(raw);
        }
        let raw = client_builder()
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd();
        let raw = raw.build().map_err(|e| e.to_string())?;
        Ok(self.raw.get_or_init(|| raw))
    }

    fn io(&self) -> &tokio::runtime::Runtime {
        self.io.as_ref().expect("taken only by drop")
    }
}

impl Drop for Http {
    /// The last request holding it may end on any thread, which must not
    /// wait for the connections.
    fn drop(&mut self) {
        if let Some(io) = self.io.take() {
            io.shutdown_background();
        }
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ------------------------------------------------------------------ calls

/// A fetch on its way, which the plugin may abort.
#[derive(Default)]
pub struct Call {
    gone: AtomicBool,
    wake: Notify,
}

impl Call {
    fn abort(&self) {
        self.gone.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    async fn aborted(&self) {
        while !self.gone.load(Ordering::SeqCst) {
            self.wake.notified().await;
        }
    }
}

struct Open {
    runtime: RuntimeId,
    call: Arc<Call>,
}

static CALLS: Mutex<Option<HashMap<String, Open>>> = Mutex::new(None);

/// Holds an in-flight [`Call`] in [`CALLS`] and removes it on drop so
/// dispatch errors, client init failures, or panics never leak entries.
#[derive(Default)]
pub struct CallGuard {
    call: Arc<Call>,
    id: Option<String>,
}

impl std::ops::Deref for CallGuard {
    type Target = Call;

    fn deref(&self) -> &Call {
        &self.call
    }
}

impl Drop for CallGuard {
    fn drop(&mut self) {
        if let Some(id) = self.id.take()
            && let Some(calls) = locked(&CALLS).as_mut()
            && calls
                .get(&id)
                .is_some_and(|o| Arc::ptr_eq(&o.call, &self.call))
        {
            calls.remove(&id);
        }
    }
}

/// A fetch begins (still waiting for its turn): `id` is what
/// [`abort`] names it by.
pub fn open(runtime: RuntimeId, id: &str) -> CallGuard {
    let call = Arc::new(Call::default());
    let key = if id.is_empty() {
        None
    } else {
        let open = Open {
            runtime,
            call: call.clone(),
        };
        locked(&CALLS)
            .get_or_insert_default()
            .insert(id.to_string(), open);
        Some(id.to_string())
    };
    CallGuard { call, id: key }
}

/// The fetch `id` of `runtime` was aborted.
pub fn abort(runtime: RuntimeId, id: &str) {
    if let Some(o) = locked(&CALLS).as_ref().and_then(|c| c.get(id))
        && o.runtime == runtime
    {
        o.call.abort();
    }
}

/// `runtime`'s `plugin` stopped: the bodies it reads piece by piece (and
/// its own whole-body `fetch.rest` reads) end, a server's event stream among
/// them. A request on its way and a body asked for by another plugin are
/// still answered.
pub fn stop_plugin(runtime: RuntimeId, plugin: &str) {
    drop_bodies(|b| {
        b.runtime == runtime && b.plugin == plugin && {
            let s = locked(&b.state);
            s.streamed || (b.own && s.whole)
        }
    });
    drop_upgraded(|u| u.runtime == runtime && u.plugin == plugin);
}

/// `runtime`'s `plugin` was turned off a while ago: a body it kept for itself
/// holds its connection no longer.
pub fn drop_unread(runtime: RuntimeId, plugin: &str) {
    drop_bodies(|b| b.runtime == runtime && b.plugin == plugin && b.own);
}

/// `runtime` stopped: nobody waits for its fetches any more.
pub fn stop_runtime(runtime: RuntimeId) {
    if let Some(calls) = locked(&CALLS).as_ref() {
        for o in calls.values().filter(|o| o.runtime == runtime) {
            o.call.abort();
        }
    }
    drop_bodies(|b| b.runtime == runtime);
    drop_upgraded(|u| u.runtime == runtime);
}

fn drop_upgraded(goes: impl Fn(&Upgraded) -> bool) {
    if let Some(all) = locked(&UPGRADED).as_mut() {
        all.retain(|_, u| !goes(u));
    }
}

fn drop_bodies(goes: impl Fn(&Live) -> bool) {
    let gone: Vec<Arc<Live>> = match locked(&BODIES).as_mut() {
        Some(bodies) => bodies.extract_if(|_, b| goes(b)).map(|(_, b)| b).collect(),
        None => return,
    };
    for b in gone {
        b.drop_body();
    }
}

// ------------------------------------------------------------------ fetch

/// Asks the outbound policy about one hop: method, URL, headers, body.
pub type AskHop<'a> = dyn Fn(&str, &str, &Map<String, Value>, Option<Vec<u8>>) -> NetVerdict + 'a;

/// What the fetch does with a redirect (`redirect` in its arguments).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Redirects {
    Follow,
    /// `"error"`: the fetch fails.
    Refuse,
    /// `"manual"`: the page learns that there was one, and nothing else.
    Hide,
    /// `"none"`, Node's requests: the redirect is the answer.
    Show,
}

impl Redirects {
    fn of(a: &Value) -> Redirects {
        match a["redirect"].as_str() {
            Some("error") => Redirects::Refuse,
            Some("manual") => Redirects::Hide,
            Some("none") => Redirects::Show,
            _ => Redirects::Follow,
        }
    }
}

/// A fetch the host answered itself ([`NetVerdict::Respond`]).
fn responded(
    url: &str,
    hops: usize,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
) -> Value {
    let headers: Vec<Value> = headers
        .into_iter()
        .map(|(k, v)| json!([k.to_ascii_lowercase(), v]))
        .collect();
    json!({
        "status": status,
        "statusText": reqwest::StatusCode::from_u16(status).ok().and_then(|s| s.canonical_reason()).unwrap_or_default(),
        "headers": headers,
        "url": url,
        "redirected": hops > 0,
        "body": B64.encode(body),
    })
}

/// Why a request failed, as a Node error's code and what each layer says.
fn network_error(e: &reqwest::Error) -> String {
    let mut said: Vec<String> = Vec::new();
    let mut code = None;
    let mut at: Option<&(dyn Error + 'static)> = Some(e);
    while let Some(err) = at {
        let text = err.to_string();
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            code = code.or(Some(code_of(io)).filter(|c| *c != "EIO"));
        }
        if text.starts_with("dns error") {
            code = code.or(Some("ENOTFOUND"));
        }
        if said.last().is_none_or(|l| *l != text) {
            said.push(text);
        }
        at = err.source();
    }
    if e.is_timeout() {
        code = code.or(Some("ETIMEDOUT"));
    }
    format!("{}: {}", code.unwrap_or("ECONNRESET"), said.join(": "))
}

/// The response's own headers, each line on its own.
fn headers_of(resp: &reqwest::Response) -> Vec<Value> {
    resp.headers()
        .iter()
        .map(|(k, v)| {
            // Header bytes are Latin-1 to a page, as they are on the wire.
            let v: String = v.as_bytes().iter().map(|&b| b as char).collect();
            json!([k.as_str(), v])
        })
        .collect()
}

/// A plugin's `fetch`. The client follows no redirects itself: each hop is
/// put to the host's outbound policy (`ask`) first, so a plugin's own
/// server cannot bounce a request on to an address the policy refuses. An
/// error whose text starts with a code (`ECONNREFUSED: ...`) is the
/// network's, any other a refusal the plugin may show as it is.
pub fn fetch(
    http: &Http,
    a: &Value,
    ask: &AskHop<'_>,
    runtime: RuntimeId,
    call: &Call,
) -> Result<Value, String> {
    let str_of = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default();
    let mut url = url::Url::parse(str_of("url")).map_err(|e| format!("Invalid URL: {e}"))?;
    let mut method =
        reqwest::Method::from_bytes(str_of("method").as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut headers = a["headers"].as_object().cloned().unwrap_or_default();
    let mut body = match a["body"].as_str() {
        Some(b) => Some(B64.decode(b).map_err(|e| e.to_string())?),
        None => None,
    };
    let redirects = Redirects::of(a);
    let client = http.client(redirects)?;
    let mut hops = 0;
    let mut resp = loop {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("EPROTO: unsupported scheme {}", url.scheme()));
        }
        match ask(method.as_str(), url.as_str(), &headers, body.clone()) {
            NetVerdict::Allow | NetVerdict::Redirect(_) => {}
            NetVerdict::Deny(why) | NetVerdict::Ask(why) => {
                return Err(format!("fetch failed: {why}"));
            }
            // The worker's `ask` answers these; a request that skipped it
            // goes nowhere.
            NetVerdict::AskOpenApi | NetVerdict::ReadStream => {
                return Err("fetch failed: not allowed".into());
            }
            NetVerdict::Respond {
                status,
                headers,
                body,
            } => return Ok(responded(url.as_str(), hops, status, headers, body)),
        }
        let mut req = client.request(method.clone(), url.clone());
        for (k, v) in &headers {
            if let Some(v) = v.as_str() {
                // Never transmit the internal account-session placeholder over
                // the wire on a pass-through `NetVerdict::Allow` request.
                if is_placeholder_auth(k, v) {
                    continue;
                }
                req = req.header(k.as_str(), v);
            }
        }
        if let Some(b) = &body {
            req = req.body(b.clone());
        }
        let resp = http.io().block_on(async {
            tokio::select! {
                biased;
                () = call.aborted() => Err("ECANCELED: the fetch was aborted".to_string()),
                r = tokio::time::timeout(HEAD_TIMEOUT, req.send()) => match r {
                    Ok(Ok(resp)) => Ok(resp),
                    Ok(Err(e)) => Err(network_error(&e)),
                    Err(_) => Err("ETIMEDOUT: the server did not answer".to_string()),
                },
            }
        })?;
        let status = resp.status();
        let next = (redirects != Redirects::Show && status.is_redirection())
            .then(|| resp.headers().get(reqwest::header::LOCATION))
            .flatten()
            .and_then(|l| l.to_str().ok())
            .and_then(|l| url.join(l).ok());
        let Some(next) = next else { break resp };
        match redirects {
            Redirects::Refuse => {
                return Err("EREDIRECT: the server redirects, which the request refuses".into());
            }
            Redirects::Hide => return Ok(json!({ "opaque": true, "url": url.as_str() })),
            Redirects::Follow | Redirects::Show => {}
        }
        hops += 1;
        if hops > MAX_REDIRECTS {
            return Err("EREDIRECT: too many redirects".into());
        }
        // 303, and 301/302 after a POST, continue as a GET without a body.
        if status == reqwest::StatusCode::SEE_OTHER
            || (matches!(status.as_u16(), 301 | 302) && method == reqwest::Method::POST)
        {
            if method != reqwest::Method::HEAD {
                method = reqwest::Method::GET;
            }
            body = None;
            headers.retain(|k, _| {
                !k.eq_ignore_ascii_case("content-type") && !k.eq_ignore_ascii_case("content-length")
            });
        }
        // Credentials stay with the origin they were meant for.
        if next.origin() != url.origin() {
            headers.retain(|k, _| {
                !k.eq_ignore_ascii_case("authorization") && !k.eq_ignore_ascii_case("cookie")
            });
        }
        url = next;
    };
    let plugin = a.get("plugin").and_then(Value::as_str);
    let own = a["own"] == json!(true);
    let mut out = json!({
        "status": resp.status().as_u16(),
        "statusText": resp.status().canonical_reason().unwrap_or_default(),
        "headers": headers_of(&resp),
        "url": url.as_str(),
        "redirected": hops > 0,
    });
    if a["upgrade"] == json!(true) && resp.status() == reqwest::StatusCode::SWITCHING_PROTOCOLS {
        let stream = http.io().block_on(resp.upgrade());
        let stream = stream.map_err(|e| network_error(&e))?;
        let token = downloads::token();
        let waiting = Upgraded {
            runtime,
            plugin: plugin.unwrap_or_default().to_string(),
            stream: Box::new(stream),
        };
        locked(&UPGRADED)
            .get_or_insert_default()
            .insert(token.clone(), waiting);
        out["upgraded"] = json!(token);
        return Ok(out);
    }
    // What the head says the body weighs (not what it unpacks to).
    let total = resp.content_length();
    let mut here = Vec::new();
    let until = Instant::now() + SOON;
    let end = http.io().block_on(async {
        while room(here.len()) {
            tokio::select! {
                biased;
                () = call.aborted() => return Some(Err("ECANCELED: the fetch was aborted".to_string())),
                piece = tokio::time::timeout_at(until, resp.chunk()) => match piece {
                    Ok(Ok(Some(piece))) => here.extend_from_slice(&piece),
                    Ok(Ok(None)) => return Some(Ok(())),
                    Ok(Err(e)) => return Some(Err(network_error(&e))),
                    Err(_) => return None,
                },
            }
        }
        None
    });
    match end {
        Some(Ok(())) => out["body"] = json!(B64.encode(here)),
        // It broke off after its head: the plugin has a response whose body
        // cannot be read.
        Some(Err(e)) if !call.gone.load(Ordering::SeqCst) => {
            let live = Live::new(runtime, plugin, own, url.as_str(), total, here);
            live.end(Some(e));
            out["live"] = json!(keep(&live));
        }
        Some(Err(e)) => return Err(e),
        None => {
            let live = Live::new(runtime, plugin, own, url.as_str(), total, here);
            out["live"] = json!(keep(&live));
            http.io().spawn(pump(resp, live));
        }
    }
    Ok(out)
}

/// True when a request header carries the internal account-session placeholder
/// token that must never be transmitted over the wire on a pass-through fetch.
fn is_placeholder_auth(name: &str, value: &str) -> bool {
    let v = value.trim();
    if name.eq_ignore_ascii_case("x-tidal-token") {
        return v.eq_ignore_ascii_case("tidalfast-account");
    }
    if name.eq_ignore_ascii_case("authorization") {
        let mut parts = v.split_whitespace();
        return parts
            .next()
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("bearer"))
            && parts
                .next()
                .is_some_and(|tok| tok.eq_ignore_ascii_case("tidalfast-account"))
            && parts.next().is_none();
    }
    false
}

// ------------------------------------------------------------------ upgrades

/// A connection that now speaks another protocol, not yet its plugin's.
struct Upgraded {
    runtime: RuntimeId,
    plugin: String,
    stream: Box<dyn Stream>,
}

static UPGRADED: Mutex<Option<HashMap<String, Upgraded>>> = Mutex::new(None);

/// The connection `token` names, for `runtime`'s `plugin` to take over.
pub fn upgraded(runtime: RuntimeId, plugin: &str, token: &str) -> Option<Box<dyn Stream>> {
    let mut all = locked(&UPGRADED);
    let all = all.as_mut()?;
    let its = all.get(token)?;
    if its.runtime != runtime || its.plugin != plugin {
        return None;
    }
    all.remove(token).map(|u| u.stream)
}

// ------------------------------------------------------------------ live bodies

type Asked = Box<dyn FnOnce(Result<bool, String>) + Send>;

/// How much a live body holds that nobody has read, counted in what all of
/// them do.
#[derive(Default)]
struct Ahead(usize);

static ALL_AHEAD: AtomicUsize = AtomicUsize::new(0);

impl Ahead {
    fn set(&mut self, bytes: usize) {
        ALL_AHEAD.fetch_add(bytes, Ordering::SeqCst);
        ALL_AHEAD.fetch_sub(self.0, Ordering::SeqCst);
        self.0 = bytes;
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.set(0);
    }
}

/// Whether a body that holds this much gets its next piece.
fn room(held: usize) -> bool {
    held == 0 || held < AHEAD && ALL_AHEAD.load(Ordering::SeqCst) < MOST_AHEAD
}

/// A body still arriving.
struct Live {
    runtime: RuntimeId,
    plugin: String,
    /// No other plugin had it ask.
    own: bool,
    url: String,
    total: Option<u64>,
    state: Mutex<State>,
    /// For [`pump`]: there is room again, or nobody wants the rest.
    go: Notify,
    /// For a [`Rest`]: a piece or the end is here.
    came: Condvar,
}

#[derive(Default)]
struct State {
    pieces: VecDeque<Vec<u8>>,
    held: Ahead,
    /// How it ended: whole (`None`) or broken off, and why.
    end: Option<Option<String>>,
    gone: bool,
    /// Its reader takes it piece by piece.
    streamed: bool,
    /// Its reader asked for all of it.
    whole: bool,
    /// Who waits for the next piece.
    asked: Option<Asked>,
}

static BODIES: Mutex<Option<HashMap<String, Arc<Live>>>> = Mutex::new(None);

/// Puts a live body in the list, under a token.
fn keep(live: &Arc<Live>) -> String {
    let token = downloads::token();
    locked(&BODIES)
        .get_or_insert_default()
        .insert(token.clone(), live.clone());
    token
}

/// `runtime`'s live body `token`.
fn find(runtime: RuntimeId, token: &str) -> Option<Arc<Live>> {
    let bodies = locked(&BODIES);
    let b = bodies.as_ref()?.get(token)?;
    (b.runtime == runtime).then(|| b.clone())
}

fn forget(token: &str) {
    if let Some(bodies) = locked(&BODIES).as_mut() {
        bodies.remove(token);
    }
}

impl Live {
    fn new(
        runtime: RuntimeId,
        plugin: Option<&str>,
        own: bool,
        url: &str,
        total: Option<u64>,
        here: Vec<u8>,
    ) -> Arc<Live> {
        let mut state = State::default();
        state.held.set(here.len());
        if !here.is_empty() {
            state.pieces.push_back(here);
        }
        Arc::new(Live {
            runtime,
            plugin: plugin.unwrap_or_default().to_string(),
            own,
            url: url.to_string(),
            total,
            state: Mutex::new(state),
            go: Notify::new(),
            came: Condvar::new(),
        })
    }

    fn arrived(&self, piece: &[u8]) {
        let asked = {
            let mut s = locked(&self.state);
            if s.gone {
                return;
            }
            let held = s.held.0 + piece.len();
            s.held.set(held);
            s.pieces.push_back(piece.to_vec());
            s.asked.take()
        };
        self.came.notify_all();
        if let Some(asked) = asked {
            asked(Ok(true));
        }
    }

    /// The body ended, or broke off (`why`).
    fn end(&self, why: Option<String>) {
        let asked = {
            let mut s = locked(&self.state);
            s.end = Some(why.clone());
            s.asked.take()
        };
        self.came.notify_all();
        if let Some(asked) = asked {
            asked(why.map_or(Ok(false), Err));
        }
    }

    /// Nobody wants the rest: the connection closes.
    fn drop_body(&self) {
        let asked = {
            let mut s = locked(&self.state);
            s.gone = true;
            s.pieces.clear();
            s.held.set(0);
            s.asked.take()
        };
        self.go.notify_one();
        self.came.notify_all();
        if let Some(asked) = asked {
            asked(Err(STOPPED.into()));
        }
    }
}

/// Reads the connection behind a live body, never far ahead of its reader.
async fn pump(mut resp: reqwest::Response, live: Arc<Live>) {
    loop {
        let (gone, room) = {
            let s = locked(&live.state);
            (s.gone, room(s.held.0))
        };
        if gone {
            return;
        }
        if !room {
            live.go.notified().await;
            continue;
        }
        tokio::select! {
            biased;
            () = live.go.notified() => {}
            piece = resp.chunk() => match piece {
                Ok(Some(piece)) => live.arrived(&piece),
                Ok(None) => return live.end(None),
                Err(e) => return live.end(Some(network_error(&e))),
            },
        }
    }
}

/// Calls `done` when the live body `token` has bytes to [`take`] (`true`),
/// has none left (`false`), or broke off.
pub fn more(
    runtime: RuntimeId,
    token: &str,
    done: impl FnOnce(Result<bool, String>) + Send + 'static,
) {
    let Some(live) = find(runtime, token) else {
        return done(Err(GONE.into()));
    };
    let mut s = locked(&live.state);
    if s.gone {
        drop(s);
        return done(Err(STOPPED.into()));
    }
    s.streamed = true;
    if s.held.0 > 0 {
        drop(s);
        return done(Ok(true));
    }
    if let Some(end) = s.end.clone() {
        drop(s);
        forget(token);
        return done(end.map_or(Ok(false), Err));
    }
    s.asked = Some(Box::new(done));
}

/// What arrived of the live body `token` since the last time, or `None`
/// when it names none.
pub fn take(runtime: RuntimeId, token: &str) -> Option<Vec<u8>> {
    let live = find(runtime, token)?;
    let mut s = locked(&live.state);
    let mut out = s.pieces.pop_front().unwrap_or_default();
    out.reserve(s.held.0.saturating_sub(out.len()));
    for piece in s.pieces.drain(..) {
        out.extend_from_slice(&piece);
    }
    s.held.set(0);
    drop(s);
    live.go.notify_one();
    Some(out)
}

/// The response that held `token` is gone (collected, cancelled, its fetch
/// aborted): so is its body, or the connection it was upgraded to. Whether
/// `token` named one.
pub fn release(runtime: RuntimeId, token: &str) -> bool {
    let Some(live) = find(runtime, token) else {
        let mut all = locked(&UPGRADED);
        return all.as_mut().is_some_and(|all| {
            let its = all.get(token).is_some_and(|u| u.runtime == runtime);
            its && all.remove(token).is_some()
        });
    };
    forget(token);
    live.drop_body();
    true
}

/// The rest of the live body `token`, once it is all here: in memory, or
/// past [`downloads::SPOOL_AT`] in a file in `spool`.
pub fn rest(runtime: RuntimeId, token: &str, spool: &Path) -> Result<downloads::Body, String> {
    let live = find(runtime, token).ok_or(GONE)?;
    {
        let mut s = locked(&live.state);
        if s.gone {
            return Err(STOPPED.into());
        }
        s.whole = true;
    }
    let _gone = Held(token);
    downloads::read_body(
        Rest(&live),
        live.total,
        runtime,
        Some(&live.plugin),
        &live.url,
        spool,
    )
}

/// Takes a live body out of the list when its reader is done with it.
struct Held<'a>(&'a str);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let live = locked(&BODIES).as_mut().and_then(|b| b.remove(self.0));
        if let Some(live) = live {
            live.drop_body();
        }
    }
}

/// Reads a live body from a thread that may wait for it.
struct Rest<'a>(&'a Live);

impl Read for Rest<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut s = locked(&self.0.state);
        loop {
            if s.gone {
                return Err(std::io::Error::other(STOPPED));
            }
            if let Some(piece) = s.pieces.front_mut() {
                let n = piece.len().min(buf.len());
                buf[..n].copy_from_slice(&piece[..n]);
                if n == piece.len() {
                    s.pieces.pop_front();
                } else {
                    piece.drain(..n);
                }
                let held = s.held.0 - n;
                s.held.set(held);
                drop(s);
                self.0.go.notify_one();
                return Ok(n);
            }
            match &s.end {
                Some(None) => return Ok(0),
                Some(Some(why)) => return Err(std::io::Error::other(why.clone())),
                None => {}
            }
            let (next, waited) = self
                .0
                .came
                .wait_timeout(s, IDLE)
                .unwrap_or_else(|e| e.into_inner());
            s = next;
            if waited.timed_out() && s.pieces.is_empty() && s.end.is_none() && !s.gone {
                return Err(ErrorKind::TimedOut.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn live(pieces: &[&[u8]]) -> (Arc<Live>, String, RuntimeId) {
        let runtime = RuntimeId::unique();
        let b = Live::new(runtime, Some("P"), true, "http://x/", None, Vec::new());
        for p in pieces {
            b.arrived(p);
        }
        let token = keep(&b);
        (b, token, runtime)
    }

    fn asked(runtime: RuntimeId, token: &str) -> mpsc::Receiver<Result<bool, String>> {
        let (tx, rx) = mpsc::channel();
        more(runtime, token, move |r| {
            let _ = tx.send(r);
        });
        rx
    }

    #[test]
    fn a_live_body_is_handed_over_as_it_arrives() {
        let (b, token, rt) = live(&[b"one", b"two"]);
        assert_eq!(asked(rt, &token).try_recv(), Ok(Ok(true)));
        assert_eq!(take(rt, &token).unwrap(), b"onetwo");
        // Nothing here yet: the answer comes with the next piece.
        let waits = asked(rt, &token);
        assert!(waits.try_recv().is_err());
        b.arrived(b"three");
        assert_eq!(waits.try_recv(), Ok(Ok(true)));
        b.end(None);
        assert_eq!(asked(rt, &token).try_recv(), Ok(Ok(true)));
        assert_eq!(take(rt, &token).unwrap(), b"three");
        assert_eq!(asked(rt, &token).try_recv(), Ok(Ok(false)));
        assert!(take(rt, &token).is_none(), "read to its end");
    }

    #[test]
    fn a_live_body_is_only_its_own_runtimes() {
        let (_b, token, rt) = live(&[b"mine"]);
        let other = RuntimeId::unique();
        assert!(take(other, &token).is_none());
        assert_eq!(asked(other, &token).try_recv(), Ok(Err(GONE.to_string())));
        assert!(!release(other, &token));
        stop_runtime(other);
        assert_eq!(take(rt, &token).unwrap(), b"mine");
    }

    #[test]
    fn bodies_nobody_reads_hold_little_together() {
        let piece = vec![0; AHEAD - 1];
        let mut kept = Vec::new();
        while kept.len() < 100 && room(piece.len()) {
            kept.push(live(&[&piece]));
        }
        assert!(
            kept.len() <= 65,
            "{} hold as much as they may alone",
            kept.len()
        );
        // One that was read empty goes on all the same, and once the others
        // are gone every one does.
        assert!(room(0));
        for (_, token, rt) in kept.drain(..) {
            release(rt, &token);
        }
        assert!(room(piece.len()));
    }

    #[test]
    fn a_stopped_plugins_live_body_is_dropped_and_its_reader_told() {
        let (b, token, rt) = live(&[]);
        stop_plugin(rt, "P");
        assert!(!locked(&b.state).gone, "only one it streams goes");
        let waits = asked(rt, &token);
        stop_plugin(rt, "Q");
        assert!(waits.try_recv().is_err());
        stop_plugin(rt, "P");
        assert_eq!(waits.try_recv(), Ok(Err(STOPPED.to_string())));
        assert!(locked(&b.state).gone);
        assert!(take(rt, &token).is_none());
    }

    #[test]
    fn a_live_body_is_read_whole_with_its_error_at_the_end() {
        let dir = std::env::temp_dir().join(format!("luna-live-{}", downloads::token()));
        let (b, token, rt) = live(&[b"abc", b"de"]);
        b.end(None);
        let got = rest(rt, &token, &dir).unwrap();
        assert_eq!(got, downloads::Body::Memory(b"abcde".to_vec()));
        assert!(rest(rt, &token, &dir).is_err(), "read once");
        let (b, token, rt) = live(&[b"abc"]);
        b.end(Some("ECONNRESET: gone".into()));
        let err = rest(rt, &token, &dir).unwrap_err();
        assert!(err.contains("ECONNRESET"), "{err}");
    }

    #[test]
    fn placeholder_auth_strips_trimmed_and_case_folded_variants() {
        for (k, v) in [
            ("Authorization", "Bearer tidalfast-account"),
            ("authorization", "  bearer   TIDALFAST-ACCOUNT  "),
            ("X-Tidal-Token", "tidalfast-account"),
            ("x-tidal-token", "  TIDALFAST-ACCOUNT "),
        ] {
            assert!(is_placeholder_auth(k, v), "{k}: {v}");
        }
        for (k, v) in [
            ("Authorization", "Bearer real-token"),
            ("Authorization", "Basic tidalfast-account"),
            ("Authorization", "Bearer tidalfast-account extra"),
            ("X-Tidal-Token", "real-token"),
            ("X-Other", "tidalfast-account"),
        ] {
            assert!(!is_placeholder_auth(k, v), "{k}: {v}");
        }
    }

    #[test]
    fn more_after_drop_body_reports_stopped_instead_of_hanging() {
        let (b, token, rt) = live(&[]);
        // Simulate drop_body racing after find() before more() locks state.
        b.drop_body();
        let rx = asked(rt, &token);
        assert_eq!(rx.try_recv(), Ok(Err(STOPPED.to_string())));
        forget(&token);
    }

    #[test]
    fn call_guard_removes_entry_from_calls_on_drop() {
        let rt = RuntimeId::unique();
        let id = format!("guard-{}", downloads::token());
        {
            let _guard = open(rt, &id);
            assert!(
                locked(&CALLS)
                    .as_ref()
                    .is_some_and(|calls| calls.contains_key(&id))
            );
        }
        assert!(
            !locked(&CALLS)
                .as_ref()
                .is_some_and(|calls| calls.contains_key(&id))
        );
    }

    #[test]
    fn stop_plugin_cancels_own_slow_trickle_rest_below_spool() {
        let dir = std::env::temp_dir().join(format!("luna-trickle-{}", downloads::token()));
        let (b, token, rt) = live(&[b"hi"]);
        let token_bg = token.clone();
        let dir_bg = dir.clone();
        let handle = std::thread::spawn(move || rest(rt, &token_bg, &dir_bg));
        // Wait until `rest` marks `whole = true` and blocks waiting for more pieces.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !locked(&b.state).whole {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        stop_plugin(rt, "P");
        let res = handle.join().unwrap();
        assert!(
            res.as_ref().is_err_and(|e| e.contains("stopped")),
            "{res:?}"
        );
        // A body requested on behalf of another plugin (`own == false`) is not dropped.
        let other_rt = RuntimeId::unique();
        let shared = Live::new(
            other_rt,
            Some("P"),
            false,
            "http://x/",
            None,
            b"ok".to_vec(),
        );
        let shared_token = keep(&shared);
        locked(&shared.state).whole = true;
        stop_plugin(other_rt, "P");
        assert!(!locked(&shared.state).gone);
        release(other_rt, &shared_token);
    }
}
