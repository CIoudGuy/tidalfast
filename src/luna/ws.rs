//! Browser `WebSocket` connections for Luna plugins (`globalThis.WebSocket`).
//!
//! Each socket runs on its own thread with a small current-thread Tokio
//! runtime (the same model as [`super::net`]), enforces a per-plugin socket
//! cap and message size limit, and reports lifecycle and message events back
//! to the Luna thread as [`WsEvent`]s.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};

/// WebSockets one plugin may hold open at once (each runs a small thread).
pub const MAX_SOCKETS_PER_PLUGIN: usize = 16;

/// Largest text or binary message accepted or sent on one socket (4 MiB).
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// How long the TCP + TLS + HTTP upgrade handshake may take before failing.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a client-initiated close waits for the peer's close frame before
/// reporting an unclean close.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);

/// How far the plugin may be behind before its socket is read no further: a
/// peer that sends faster than the plugin takes messages in then waits, as
/// it would for any slow reader, and its messages do not fill the memory.
const AHEAD: usize = MAX_MESSAGE_BYTES;

/// The messages the plugin has not taken in yet.
#[derive(Debug, Default)]
struct Behind {
    bytes: AtomicUsize,
    less: Notify,
}

/// One message's part of [`Behind`], given back when its event is dropped.
#[derive(Debug)]
struct Held {
    behind: Arc<Behind>,
    bytes: usize,
}

impl Held {
    fn new(behind: &Arc<Behind>, bytes: usize) -> Self {
        // Messages without content take room too.
        let bytes = bytes + size_of::<WsEvent>();
        behind.bytes.fetch_add(bytes, Ordering::AcqRel);
        Self {
            behind: behind.clone(),
            bytes,
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.behind.bytes.fetch_sub(self.bytes, Ordering::AcqRel);
        self.behind.less.notify_one();
    }
}

/// What happened on a WebSocket, delivered to `__luna_ws`.
#[derive(Debug)]
pub struct WsEvent {
    pub handle: u32,
    /// `"open"` (`data` = negotiated subprotocol), `"text"` (`data` = UTF-8),
    /// `"binary"` (`data` = base64 bytes), `"error"` (`data` = reason), or
    /// `"close"` (`code`, `data` = reason, `was_clean`).
    pub kind: &'static str,
    pub data: String,
    pub code: u16,
    pub was_clean: bool,
    _held: Option<Held>,
}

impl WsEvent {
    fn open(handle: u32, protocol: String) -> Self {
        Self {
            handle,
            kind: "open",
            data: protocol,
            code: 0,
            was_clean: false,
            _held: None,
        }
    }

    fn text(handle: u32, data: String, behind: &Arc<Behind>) -> Self {
        Self {
            handle,
            kind: "text",
            _held: Some(Held::new(behind, data.len())),
            data,
            code: 0,
            was_clean: false,
        }
    }

    fn binary(handle: u32, bytes: &[u8], behind: &Arc<Behind>) -> Self {
        Self {
            handle,
            kind: "binary",
            _held: Some(Held::new(behind, bytes.len())),
            data: B64.encode(bytes),
            code: 0,
            was_clean: false,
        }
    }

    fn error(handle: u32, why: String) -> Self {
        Self {
            handle,
            kind: "error",
            data: why,
            code: 0,
            was_clean: false,
            _held: None,
        }
    }

    fn close(handle: u32, code: u16, reason: String, was_clean: bool) -> Self {
        Self {
            handle,
            kind: "close",
            data: reason,
            code,
            was_clean,
            _held: None,
        }
    }
}

#[derive(Debug)]
enum Cmd {
    SendText(String),
    SendBinary(Vec<u8>),
    Close { code: Option<u16>, reason: String },
}

struct Conn {
    plugin: String,
    tx: mpsc::UnboundedSender<Cmd>,
    /// Dropped with it, which its thread hears of whatever it waits for.
    _kept: oneshot::Sender<()>,
}

/// Manages open WebSockets for one Luna runtime.
#[derive(Default)]
pub struct WsHub {
    next: AtomicU32,
    conns: HashMap<u32, Conn>,
}

/// Validates a `ws://` or `wss://` URL and extracts `(host, port)` for the
/// host's outbound policy check.
pub fn parse_ws_target(raw: &str) -> Result<(url::Url, String, u16), String> {
    let parsed = url::Url::parse(raw.trim()).map_err(|e| format!("Invalid WebSocket URL: {e}"))?;
    if parsed.fragment().is_some() {
        return Err("WebSocket URL must not contain a fragment".into());
    }
    let default_port = match parsed.scheme() {
        "ws" => 80,
        "wss" => 443,
        other => return Err(format!("Unsupported WebSocket scheme '{other}'")),
    };
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "WebSocket URL is missing a host".to_string())?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = parsed.port().unwrap_or(default_port);
    Ok((parsed, host, port))
}

impl WsHub {
    fn open_by(&self, plugin: &str) -> usize {
        self.conns.values().filter(|c| c.plugin == plugin).count()
    }

    /// Starts an asynchronous WebSocket connection. Events arrive via `notify`.
    pub fn connect(
        &mut self,
        plugin: &str,
        url: String,
        protocols: Vec<String>,
        notify: impl Fn(WsEvent) + Send + 'static,
    ) -> Result<u32, String> {
        if self.open_by(plugin) >= MAX_SOCKETS_PER_PLUGIN {
            return Err(format!(
                "EMFILE: too many open WebSockets (a plugin may have {MAX_SOCKETS_PER_PLUGIN})"
            ));
        }
        let handle = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::unbounded_channel();
        let (kept, gone) = oneshot::channel();
        self.conns.insert(
            handle,
            Conn {
                plugin: plugin.to_string(),
                tx,
                _kept: kept,
            },
        );
        std::thread::Builder::new()
            .name(format!("luna-ws-{handle}"))
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_io()
                    .enable_time()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        notify(WsEvent::error(handle, e.to_string()));
                        notify(WsEvent::close(handle, 1006, String::new(), false));
                        return;
                    }
                };
                rt.block_on(async {
                    // A peer that reads nothing would keep the connection of
                    // a plugin that stopped, and what it still had to send.
                    let left = async {
                        let _ = gone.await;
                        tokio::time::sleep(CLOSE_TIMEOUT * 2).await;
                    };
                    tokio::select! {
                        () = run(handle, url, protocols, rx, &notify) => {}
                        () = left => {
                            notify(WsEvent::close(handle, 1006, String::new(), false));
                        }
                    }
                });
            })
            .map_err(|e| {
                self.conns.remove(&handle);
                e.to_string()
            })?;
        Ok(handle)
    }

    pub fn owned_by(&self, handle: u32, plugin: &str) -> bool {
        self.conns.get(&handle).is_some_and(|c| c.plugin == plugin)
    }

    pub fn send_text(&self, handle: u32, text: String) -> Result<(), String> {
        if text.len() > MAX_MESSAGE_BYTES {
            return Err("WebSocket message exceeds maximum size".into());
        }
        let conn = self
            .conns
            .get(&handle)
            .ok_or_else(|| "WebSocket is closed".to_string())?;
        conn.tx
            .send(Cmd::SendText(text))
            .map_err(|_| "WebSocket is closed".to_string())
    }

    pub fn send_binary(&self, handle: u32, bytes: Vec<u8>) -> Result<(), String> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err("WebSocket message exceeds maximum size".into());
        }
        let conn = self
            .conns
            .get(&handle)
            .ok_or_else(|| "WebSocket is closed".to_string())?;
        conn.tx
            .send(Cmd::SendBinary(bytes))
            .map_err(|_| "WebSocket is closed".to_string())
    }

    pub fn close(&self, handle: u32, code: Option<u16>, reason: String) {
        if let Some(conn) = self.conns.get(&handle) {
            let _ = conn.tx.send(Cmd::Close { code, reason });
        }
    }

    pub fn forget(&mut self, handle: u32) {
        self.conns.remove(&handle);
    }

    /// Closes every socket owned by `plugin` (on unload or runtime stop).
    pub fn close_plugin(&mut self, plugin: &str) {
        let handles: Vec<u32> = self
            .conns
            .iter()
            .filter(|(_, c)| c.plugin == plugin)
            .map(|(h, _)| *h)
            .collect();
        for h in handles {
            if let Some(conn) = self.conns.remove(&h) {
                let _ = conn.tx.send(Cmd::Close {
                    code: Some(1001),
                    reason: String::new(),
                });
            }
        }
    }
}

async fn run(
    handle: u32,
    url: String,
    protocols: Vec<String>,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    notify: &(impl Fn(WsEvent) + Send),
) {
    let mut request = match url.as_str().into_client_request() {
        Ok(r) => r,
        Err(e) => {
            notify(WsEvent::error(handle, e.to_string()));
            notify(WsEvent::close(handle, 1006, String::new(), false));
            return;
        }
    };
    let headers = request.headers_mut();
    headers.insert(
        "Origin",
        HeaderValue::from_static("https://desktop.tidal.com"),
    );
    if let Ok(ua) = HeaderValue::from_str(concat!("Tidalfast-Luna/", env!("CARGO_PKG_VERSION"))) {
        headers.insert("User-Agent", ua);
    }
    if !protocols.is_empty()
        && let Ok(val) = HeaderValue::from_str(&protocols.join(", "))
    {
        headers.insert("Sec-WebSocket-Protocol", val);
    }

    let mut cfg = WebSocketConfig::default();
    cfg.max_message_size = Some(MAX_MESSAGE_BYTES);
    cfg.max_frame_size = Some(MAX_MESSAGE_BYTES);

    let connect_fut = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_with_config(request, Some(cfg), false),
    );
    tokio::pin!(connect_fut);

    let (mut ws, resp) = loop {
        tokio::select! {
            res = &mut connect_fut => match res {
                Ok(Ok(pair)) => break pair,
                Ok(Err(e)) => {
                    notify(WsEvent::error(handle, e.to_string()));
                    notify(WsEvent::close(handle, 1006, String::new(), false));
                    return;
                }
                Err(_) => {
                    notify(WsEvent::error(handle, "WebSocket connection timed out".into()));
                    notify(WsEvent::close(handle, 1006, String::new(), false));
                    return;
                }
            },
            cmd = rx.recv() => match cmd {
                Some(Cmd::Close { .. }) | None => {
                    notify(WsEvent::close(handle, 1006, String::new(), false));
                    return;
                }
                Some(Cmd::SendText(_) | Cmd::SendBinary(_)) => {}
            }
        }
    };

    let negotiated = resp
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if !negotiated.is_empty() && !protocols.iter().any(|p| p == &negotiated) {
        notify(WsEvent::error(
            handle,
            format!("Server returned unrequested subprotocol '{negotiated}'"),
        ));
        notify(WsEvent::close(handle, 1006, String::new(), false));
        return;
    }

    notify(WsEvent::open(handle, negotiated));

    let behind = Arc::new(Behind::default());
    loop {
        let full = behind.bytes.load(Ordering::Acquire) >= AHEAD;
        tokio::select! {
            () = behind.less.notified(), if full => {}
            incoming = ws.next(), if !full => match incoming {
                Some(Ok(Message::Text(text))) => {
                    notify(WsEvent::text(handle, text.to_string(), &behind));
                }
                Some(Ok(Message::Binary(bytes))) => {
                    notify(WsEvent::binary(handle, &bytes, &behind));
                }
                Some(Ok(Message::Ping(payload))) => {
                    let _ = ws.send(Message::Pong(payload)).await;
                }
                Some(Ok(Message::Pong(_))) | Some(Ok(Message::Frame(_))) => {}
                Some(Ok(Message::Close(frame))) => {
                    let (code, reason) = match frame {
                        Some(f) => (u16::from(f.code), f.reason.to_string()),
                        None => (1005, String::new()),
                    };
                    // tungstenite already queued the RFC 6455 Close reply
                    // inside `read()`; flushing sends it before closing.
                    let _ = ws.flush().await;
                    notify(WsEvent::close(handle, code, reason, true));
                    return;
                }
                Some(Err(e)) => {
                    notify(WsEvent::error(handle, e.to_string()));
                    notify(WsEvent::close(handle, 1006, String::new(), false));
                    return;
                }
                None => {
                    notify(WsEvent::close(handle, 1006, String::new(), false));
                    return;
                }
            },
            cmd = rx.recv() => match cmd {
                Some(Cmd::SendText(text)) => {
                    if let Err(e) = ws.send(Message::Text(text.into())).await {
                        notify(WsEvent::error(handle, e.to_string()));
                        notify(WsEvent::close(handle, 1006, String::new(), false));
                        return;
                    }
                }
                Some(Cmd::SendBinary(bytes)) => {
                    if let Err(e) = ws.send(Message::Binary(bytes.into())).await {
                        notify(WsEvent::error(handle, e.to_string()));
                        notify(WsEvent::close(handle, 1006, String::new(), false));
                        return;
                    }
                }
                Some(Cmd::Close { code, reason }) => {
                    let req_code = code.unwrap_or(1005);
                    let req_reason = reason.clone();
                    let frame = code.map(|c| CloseFrame {
                        code: CloseCode::from(c),
                        reason: reason.into(),
                    });
                    if ws.send(Message::Close(frame)).await.is_err() {
                        notify(WsEvent::close(handle, 1006, String::new(), false));
                        return;
                    }
                    // Wait briefly for the peer's close handshake so clean
                    // closes report `wasClean: true` with the peer's code.
                    let deadline = tokio::time::Instant::now() + CLOSE_TIMEOUT;
                    loop {
                        match tokio::time::timeout_at(deadline, ws.next()).await {
                            Ok(Some(Ok(Message::Close(f)))) => {
                                let (c, r) = match f {
                                    Some(f) => (u16::from(f.code), f.reason.to_string()),
                                    None => (req_code, req_reason),
                                };
                                notify(WsEvent::close(handle, c, r, true));
                                return;
                            }
                            Ok(None)
                            | Ok(Some(Err(
                                tokio_tungstenite::tungstenite::Error::ConnectionClosed,
                            ))) => {
                                notify(WsEvent::close(handle, req_code, req_reason, true));
                                return;
                            }
                            Ok(Some(Ok(_))) => continue,
                            _ => {
                                notify(WsEvent::close(handle, 1006, String::new(), false));
                                return;
                            }
                        }
                    }
                }
                None => {
                    // Hub dropped or plugin unloaded: close cleanly and exit.
                    let _ = ws.close(None).await;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ws_target_validates_scheme_host_and_fragment() {
        let (_, host, port) = parse_ws_target("ws://127.0.0.1:9000/chat").unwrap();
        assert_eq!((host.as_str(), port), ("127.0.0.1", 9000));
        let (_, host, port) = parse_ws_target("wss://relay.example.com/ws").unwrap();
        assert_eq!((host.as_str(), port), ("relay.example.com", 443));
        let (_, host, port) = parse_ws_target("ws://[::1]:8123/").unwrap();
        assert_eq!((host.as_str(), port), ("::1", 8123));

        assert!(parse_ws_target("http://example.com").is_err());
        assert!(parse_ws_target("ws://example.com/#frag").is_err());
        assert!(parse_ws_target("not a url").is_err());
    }

    #[test]
    fn per_plugin_socket_cap_enforced() {
        let mut hub = WsHub::default();
        let mut keep = Vec::new();
        for h in 0..MAX_SOCKETS_PER_PLUGIN as u32 {
            let (tx, rx) = mpsc::unbounded_channel();
            keep.push(rx);
            hub.conns.insert(
                h + 100,
                Conn {
                    plugin: "P".into(),
                    tx,
                    _kept: oneshot::channel().0,
                },
            );
        }
        let err = hub
            .connect("P", "ws://127.0.0.1:9/".into(), Vec::new(), |_| {})
            .unwrap_err();
        assert!(err.starts_with("EMFILE"), "{err}");
        // Another plugin can still open sockets, and unloading P frees P's slots.
        hub.close_plugin("P");
        assert_eq!(hub.open_by("P"), 0);
    }

    /// A WebSocket server for one connection; returns its address.
    fn serve<F: Future<Output = ()>>(
        f: impl FnOnce(tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> F + Send + 'static,
    ) -> String {
        let (tell, at) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tell.send(format!("ws://{}/", l.local_addr().unwrap()))
                    .unwrap();
                let (stream, _) = l.accept().await.unwrap();
                f(tokio_tungstenite::accept_async(stream).await.unwrap()).await;
            });
        });
        at.recv().unwrap()
    }

    /// A plugin that has not come to its messages yet is not sent all of an
    /// endless row of them, and gets the rest once it goes on.
    #[test]
    fn a_plugin_that_is_behind_is_waited_for() {
        const SIZE: usize = 256 << 10;
        const MANY: usize = 160;
        let url = serve(async |mut ws| {
            for _ in 0..MANY {
                let part = Message::Binary(vec![7; SIZE].into());
                ws.send(part).await.unwrap();
            }
            let _ = ws.close(None).await;
            while let Some(Ok(_)) = ws.next().await {}
        });
        let (tx, events) = std::sync::mpsc::channel();
        let mut hub = WsHub::default();
        hub.connect("P", url, Vec::new(), move |ev| {
            let _ = tx.send(ev);
        })
        .unwrap();
        let mut waiting = Vec::new();
        while let Ok(ev) = events.recv_timeout(Duration::from_millis(700)) {
            waiting.push(ev);
        }
        let first = waiting.iter().filter(|e| e.kind == "binary").count();
        assert_eq!(first, MAX_MESSAGE_BYTES / SIZE);
        drop(waiting);
        let mut rest = 0;
        while let Ok(ev) = events.recv_timeout(Duration::from_secs(10)) {
            match ev.kind {
                "binary" => rest += 1,
                "close" => break,
                _ => {}
            }
        }
        assert_eq!(first + rest, MANY);
    }

    /// What a plugin that was turned off still had to send to a peer that
    /// reads nothing does not keep its connection.
    #[test]
    fn a_peer_that_reads_nothing_does_not_keep_a_socket() {
        let url = serve(async |_ws| std::future::pending().await);
        let (tx, events) = std::sync::mpsc::channel();
        let mut hub = WsHub::default();
        let there = Arc::new(());
        let held = there.clone();
        let handle = hub
            .connect("P", url, Vec::new(), move |ev| {
                let _ = (&held, tx.send(ev));
            })
            .unwrap();
        assert_eq!(events.recv().unwrap().kind, "open");
        for _ in 0..32 {
            hub.send_binary(handle, vec![0; 1 << 20]).unwrap();
        }
        std::thread::sleep(Duration::from_millis(200));
        hub.close_plugin("P");
        let mut waits = 0;
        while Arc::strong_count(&there) > 1 && waits < 100 {
            std::thread::sleep(Duration::from_millis(100));
            waits += 1;
        }
        assert_eq!(Arc::strong_count(&there), 1, "it is still open");
    }
}
