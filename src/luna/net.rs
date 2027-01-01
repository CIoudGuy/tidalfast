//! Sockets for plugin `.native` code (`net.createConnection`): TCP, and local
//! IPC to Discord (Windows named pipes `\\?\pipe\discord-ipc-N`, Unix
//! sockets named `discord-ipc-N`), or to another program's own pipe or
//! socket once the user allowed that plugin that path (`permits.rs`; the
//! runtime checks it before [`NetHub::connect`]). Each connection runs on its own thread
//! with a small current-thread Tokio runtime ([`super::socket`]) and reports
//! back to the Luna thread as [`NetEvent`]s.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use tokio::sync::mpsc;

use super::socket::{self, Cmd, Stream};

/// What happened on a socket, for `__luna_net(handle, kind, data)`.
#[derive(Debug)]
pub struct NetEvent {
    pub handle: u32,
    /// "connect" (`data` = "<peer ip> <peer port> <own ip> <own port>",
    /// empty for a pipe), "data" (base64 `data`), "wrote", "end", "error"
    /// ("<system call> <code>[ <address>[ <port>]]"), "close"; for listeners
    /// "listening" (`data` = port), "connection" (`data` = "<new handle>
    /// <peer ip> <peer port>") and "error" ("<code>: <what it says>").
    pub kind: &'static str,
    pub data: String,
    /// For "connection": the new socket, to register with [`NetHub::adopt`].
    pub accepted: Option<Accepted>,
}

/// Holds one reserved slot in a plugin's shared socket count and releases it
/// on drop so listener accept bursts cannot spawn threads past
/// [`MAX_SOCKETS_PER_PLUGIN`] before [`NetHub::adopt`] runs.
#[derive(Debug)]
struct SocketSlot(Arc<AtomicUsize>);

impl SocketSlot {
    fn try_acquire(counter: &Arc<AtomicUsize>) -> Option<Self> {
        counter
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_SOCKETS_PER_PLUGIN).then_some(n + 1)
            })
            .ok()
            .map(|_| Self(counter.clone()))
    }
}

impl Drop for SocketSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A socket a listener accepted, not yet known to the [`NetHub`].
#[derive(Debug)]
pub struct Accepted {
    pub handle: u32,
    tx: mpsc::UnboundedSender<Cmd>,
    slot: Option<SocketSlot>,
}

impl NetEvent {
    fn new(handle: u32, kind: &'static str, data: String) -> Self {
        NetEvent {
            handle,
            kind,
            data,
            accepted: None,
        }
    }
}

struct Conn {
    plugin: String,
    tx: mpsc::UnboundedSender<Cmd>,
    _slot: Option<SocketSlot>,
}

/// Where to connect.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Tcp { host: String, port: u16 },
    Ipc(String),
}

/// Only Discord's IPC endpoints on this computer are reachable as local
/// sockets/pipes.
pub fn check_ipc_path(path: &str) -> Result<(), String> {
    if is_discord_ipc_path(path) {
        Ok(())
    } else {
        Err(format!(
            "EACCES: plugins may only open Discord IPC pipes on this computer, not '{path}'"
        ))
    }
}

/// `discord-ipc-N`.
fn is_discord_ipc_name(name: &str) -> bool {
    name.strip_prefix("discord-ipc-")
        .is_some_and(|n| !n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit()))
}

/// A Discord IPC endpoint on this computer. On Windows: a pipe in the local
/// pipe namespace (`\\.\pipe\discord-ipc-N` or `\\?\pipe\...`); a UNC path
/// such as `\\host\pipe\discord-ipc-0` never is one, since opening it makes
/// Windows sign in to that host with the user's credentials. On Unix: a
/// socket directly in the runtime or temp directory, or in a sandboxed
/// Discord's folder there.
pub fn is_discord_ipc_path(path: &str) -> bool {
    #[cfg(windows)]
    {
        let p = path.replace('/', "\\").to_ascii_lowercase();
        [r"\\.\pipe\", r"\\?\pipe\"]
            .iter()
            .any(|prefix| p.strip_prefix(prefix).is_some_and(is_discord_ipc_name))
    }
    #[cfg(not(windows))]
    {
        use std::path::{Component, Path};
        let p = Path::new(path);
        if !p.is_absolute()
            || p.components()
                .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        {
            return false;
        }
        let (Some(parent), Some(name)) = (p.parent(), p.file_name().and_then(|n| n.to_str()))
        else {
            return false;
        };
        is_discord_ipc_name(name) && super::fsops::ipc_dirs().iter().any(|d| d == parent)
    }
}

#[derive(Default)]
pub struct NetHub {
    next: Arc<AtomicU32>,
    conns: HashMap<u32, Conn>,
    /// Shared per-plugin open socket counters enforced both on the Luna thread
    /// and on listener accept threads before spawning per-connection threads.
    counts: HashMap<String, Arc<AtomicUsize>>,
    /// Connections to another program's pipe, by handle: (plugin, the
    /// pipe's key as allowed), so a revoke closes exactly those.
    pipes: HashMap<u32, (String, String)>,
}

/// Why a free-looking port cannot be bound: on Windows, error 10013
/// (WSAEACCES) on bind means the port is in a range Windows reserved
/// (`netsh int ipv4 show excludedportrange protocol=tcp`; Hyper-V, WSL and
/// Docker reserve such ranges). TIDAL's plugins fail the same way there.
fn reserved_port_hint(e: &std::io::Error) -> &'static str {
    if cfg!(windows) && e.raw_os_error() == Some(10013) {
        " (Windows reserves this port for another use, often Hyper-V, WSL or Docker; see `netsh int ipv4 show excludedportrange protocol=tcp`. Pick another port in the plugin's settings if it has one)"
    } else {
        ""
    }
}

/// Plugin servers only ever listen on the loopback interface.
pub const LISTEN_HOST: &str = "127.0.0.1";

/// Maximum single UDP datagram payload size.
pub const MAX_DGRAM_BYTES: usize = 65_507;

/// Resolves a loopback-only target address for `dgram.send()` without DNS.
/// Rejects multicast, broadcast, unspecified, and any non-loopback host.
fn loopback_socket_addr(host: &str, port: u16) -> Result<std::net::SocketAddr, String> {
    if port == 0 {
        return Err("EINVAL: UDP port must be 1..=65535".into());
    }
    let trimmed = host.trim().trim_end_matches('.');
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("localhost") {
        return Ok(std::net::SocketAddr::from(([127, 0, 0, 1], port)));
    }
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    let ip: std::net::IpAddr = unbracketed.parse().map_err(|_| {
        format!(
            "EACCES: UDP send is restricted to loopback addresses (127.0.0.1 / ::1), not '{host}'"
        )
    })?;
    if !ip.is_loopback() {
        return Err(format!(
            "EACCES: UDP send is restricted to loopback addresses (127.0.0.1 / ::1), not '{host}'"
        ));
    }
    Ok(std::net::SocketAddr::new(ip, port))
}

/// Sends a single UDP datagram strictly to a loopback target (`127.0.0.1`,
/// `::1`, or `localhost`), refusing external, multicast, and broadcast peers.
pub fn dgram_send_loopback(host: &str, port: u16, data: &[u8]) -> Result<usize, String> {
    if data.len() > MAX_DGRAM_BYTES {
        return Err(format!(
            "EMSGSIZE: UDP datagram exceeds {MAX_DGRAM_BYTES} bytes"
        ));
    }
    let target = loopback_socket_addr(host, port)?;
    let bind_addr: std::net::SocketAddr = match target {
        std::net::SocketAddr::V4(_) => std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
        std::net::SocketAddr::V6(_) => std::net::SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 0)),
    };
    let sock = std::net::UdpSocket::bind(bind_addr).map_err(|e| format!("EIO: udp bind: {e}"))?;
    let _ = sock.set_write_timeout(Some(std::time::Duration::from_secs(2)));
    sock.send_to(data, target)
        .map_err(|e| format!("EIO: udp send: {e}"))
}

/// Sockets and servers one plugin may have open at once (each holds a
/// thread). Discord RPC needs one; a local server a handful.
pub const MAX_SOCKETS_PER_PLUGIN: usize = 64;

fn too_many_sockets() -> String {
    format!("EMFILE: too many open sockets (a plugin may have {MAX_SOCKETS_PER_PLUGIN})")
}

impl NetHub {
    fn open_by(&self, plugin: &str) -> usize {
        self.conns.values().filter(|c| c.plugin == plugin).count()
    }

    fn counter_for(&mut self, plugin: &str) -> Arc<AtomicUsize> {
        self.counts
            .entry(plugin.to_string())
            .or_insert_with(|| Arc::new(AtomicUsize::new(0)))
            .clone()
    }

    fn prune_counter(&mut self, plugin: &str) {
        if self
            .counts
            .get(plugin)
            .is_some_and(|c| c.load(Ordering::Acquire) == 0 && Arc::strong_count(c) == 1)
        {
            self.counts.remove(plugin);
        }
    }

    fn room_for(&self, plugin: &str) -> Result<(), String> {
        let atomic = self
            .counts
            .get(plugin)
            .map_or(0, |c| c.load(Ordering::Acquire));
        if self.open_by(plugin).max(atomic) >= MAX_SOCKETS_PER_PLUGIN {
            return Err(too_many_sockets());
        }
        Ok(())
    }

    /// Start connecting; events arrive through `notify`.
    /// `pipe`: the key of another program's pipe the user allowed (the
    /// caller checked it); without one only Discord's IPC paths connect.
    pub fn connect(
        &mut self,
        plugin: &str,
        target: Target,
        pipe: Option<String>,
        notify: impl Fn(NetEvent) + Send + 'static,
    ) -> Result<u32, String> {
        if let Target::Ipc(p) = &target
            && pipe.is_none()
        {
            check_ipc_path(p)?;
        }
        self.room_for(plugin)?;
        let handle = self.register(plugin, |rx, handle| {
            on_own_thread(handle, notify, async move |say| {
                match socket::open(&target).await {
                    Err(said) => say("error", said),
                    Ok((stream, between)) => {
                        say("connect", between);
                        // A Windows pipe has no half to close.
                        let halves = !cfg!(windows) || matches!(target, Target::Tcp { .. });
                        socket::pump(stream, halves, rx, say).await;
                    }
                }
            })
        })?;
        if let Some(key) = pipe {
            self.pipes.insert(handle, (plugin.to_string(), key));
        }
        Ok(handle)
    }

    /// A connection that is open already: what one of `plugin`'s HTTP
    /// requests was upgraded to.
    pub fn take_over(
        &mut self,
        plugin: &str,
        stream: Box<dyn Stream>,
        notify: impl Fn(NetEvent) + Send + 'static,
    ) -> Result<u32, String> {
        self.room_for(plugin)?;
        self.register(plugin, |rx, handle| {
            on_own_thread(handle, notify, async move |say| {
                socket::pump(stream, true, rx, say).await;
            })
        })
    }

    /// Gives the socket `start` runs a handle, as one of `plugin`'s.
    fn register(
        &mut self,
        plugin: &str,
        start: impl FnOnce(mpsc::UnboundedReceiver<Cmd>, u32) -> Result<(), String>,
    ) -> Result<u32, String> {
        self.room_for(plugin)?;
        let counter = self.counter_for(plugin);
        let slot = SocketSlot::try_acquire(&counter).ok_or_else(too_many_sockets)?;
        let handle = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::unbounded_channel();
        start(rx, handle)?;
        let plugin = plugin.to_string();
        self.conns.insert(
            handle,
            Conn {
                plugin,
                tx,
                _slot: Some(slot),
            },
        );
        Ok(handle)
    }

    /// Listen on `127.0.0.1:port` (0 = any free port). Accepted sockets
    /// arrive as "connection" events; register them with [`NetHub::adopt`].
    pub fn listen(
        &mut self,
        plugin: &str,
        port: u16,
        notify: impl Fn(NetEvent) + Send + Sync + Clone + 'static,
    ) -> Result<u32, String> {
        self.room_for(plugin)?;
        let counter = self.counter_for(plugin);
        let slot = SocketSlot::try_acquire(&counter).ok_or_else(too_many_sockets)?;
        let handle = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let next = self.next.clone();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let accept_counter = counter.clone();
        std::thread::Builder::new()
            .name(format!("luna-listen-{handle}"))
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_io()
                    .enable_time()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        notify(NetEvent::new(handle, "error", e.to_string()));
                        notify(NetEvent::new(handle, "close", String::new()));
                        return;
                    }
                };
                rt.block_on(async {
                    let l = match tokio::net::TcpListener::bind((LISTEN_HOST, port)).await {
                        Ok(l) => l,
                        Err(e) => {
                            let code = if e.kind() == std::io::ErrorKind::AddrInUse {
                                "EADDRINUSE"
                            } else {
                                "EACCES"
                            };
                            notify(NetEvent::new(
                                handle,
                                "error",
                                format!(
                                    "{code}: listen {LISTEN_HOST}:{port}: {e}{}",
                                    reserved_port_hint(&e)
                                ),
                            ));
                            return;
                        }
                    };
                    let port = l.local_addr().map(|a| a.port()).unwrap_or(port);
                    notify(NetEvent::new(handle, "listening", port.to_string()));
                    loop {
                        tokio::select! {
                            a = l.accept() => match a {
                                Ok((stream, peer)) => {
                                    // Enforce the plugin's socket cap before
                                    // spawning a thread or Tokio runtime.
                                    let Some(conn_slot) = SocketSlot::try_acquire(&accept_counter) else {
                                        drop(stream);
                                        continue;
                                    };
                                    let _ = stream.set_nodelay(true);
                                    let Ok(stream) = stream.into_std() else { continue };
                                    let h = next.fetch_add(1, Ordering::Relaxed) + 1;
                                    let (ctx, crx) = mpsc::unbounded_channel();
                                    notify(NetEvent {
                                        handle,
                                        kind: "connection",
                                        data: format!("{h} {} {}", peer.ip(), peer.port()),
                                        accepted: Some(Accepted {
                                            handle: h,
                                            tx: ctx,
                                            slot: Some(conn_slot),
                                        }),
                                    });
                                    // To a runtime of its own.
                                    if on_own_thread(h, notify.clone(), async move |say| {
                                        match tokio::net::TcpStream::from_std(stream) {
                                            Ok(s) => socket::pump(Box::new(s), true, crx, say).await,
                                            Err(e) => say("error", format!("read {}", socket::code_of(&e))),
                                        }
                                    })
                                    .is_err()
                                    {
                                        notify(NetEvent::new(h, "close", String::new()));
                                    }
                                }
                                Err(e) => {
                                    notify(NetEvent::new(handle, "error", e.to_string()));
                                    break;
                                }
                            },
                            cmd = rx.recv() => match cmd {
                                Some(Cmd::Close) | None => break,
                                Some(Cmd::Write { .. } | Cmd::More(_) | Cmd::End) => {}
                            },
                        }
                    }
                });
                notify(NetEvent::new(handle, "close", String::new()));
            })
            .map_err(|e| e.to_string())?;
        self.conns.insert(
            handle,
            Conn {
                plugin: plugin.to_string(),
                tx,
                _slot: Some(slot),
            },
        );
        Ok(handle)
    }

    /// Register a socket a listener accepted (owned by the listener's
    /// plugin). When the listener was closed meanwhile (its plugin stopped),
    /// the socket is closed: owned by nobody, nothing would ever close it.
    pub fn adopt(&mut self, listener: u32, a: Accepted) {
        match self.conns.get(&listener).map(|c| c.plugin.clone()) {
            // Over the plugin's share: refused like a full backlog.
            Some(plugin) if self.open_by(&plugin) >= MAX_SOCKETS_PER_PLUGIN => {
                let _ = a.tx.send(Cmd::Close);
            }
            Some(plugin) => {
                let slot = a.slot.or_else(|| {
                    let counter = self.counter_for(&plugin);
                    SocketSlot::try_acquire(&counter)
                });
                if let Some(slot) = slot {
                    self.conns.insert(
                        a.handle,
                        Conn {
                            plugin,
                            tx: a.tx,
                            _slot: Some(slot),
                        },
                    );
                } else {
                    let _ = a.tx.send(Cmd::Close);
                }
            }
            None => {
                let _ = a.tx.send(Cmd::Close);
            }
        }
    }

    /// The socket is open and belongs to `plugin`.
    pub fn owned_by(&self, handle: u32, plugin: &str) -> bool {
        self.conns.get(&handle).is_some_and(|c| c.plugin == plugin)
    }

    /// Sends `data`; with `tell`, a "wrote" event says when it is on its
    /// way.
    pub fn write(&mut self, handle: u32, data: Vec<u8>, tell: bool) -> Result<(), String> {
        let c = self.conns.get(&handle).ok_or("EPIPE: socket is closed")?;
        c.tx.send(Cmd::Write { data, tell })
            .map_err(|_| "EPIPE: socket is closed".to_string())
    }

    /// The plugin took in `bytes` of what it was given: there is room for
    /// more.
    pub fn more(&mut self, handle: u32, bytes: usize) {
        if let Some(c) = self.conns.get(&handle) {
            let _ = c.tx.send(Cmd::More(bytes));
        }
    }

    /// The plugin writes nothing more (it still reads).
    pub fn end(&mut self, handle: u32) {
        if let Some(c) = self.conns.get(&handle) {
            let _ = c.tx.send(Cmd::End);
        }
    }

    pub fn close(&mut self, handle: u32) {
        if let Some(c) = self.conns.remove(&handle) {
            let plugin = c.plugin.clone();
            let _ = c.tx.send(Cmd::Close);
            drop(c);
            self.prune_counter(&plugin);
        }
    }

    /// The socket's thread finished.
    pub fn forget(&mut self, handle: u32) {
        if let Some(c) = self.conns.remove(&handle) {
            let plugin = c.plugin.clone();
            drop(c);
            self.prune_counter(&plugin);
        }
        self.pipes.remove(&handle);
    }

    /// The user took back `plugin`'s permission for pipe `key`: its
    /// connections there close.
    pub fn close_pipe(&mut self, plugin: &str, key: &str) {
        let handles: Vec<u32> = self
            .pipes
            .iter()
            .filter(|(_, (p, k))| p == plugin && k == key)
            .map(|(h, _)| *h)
            .collect();
        for h in handles {
            self.close(h);
        }
    }

    pub fn close_plugin(&mut self, plugin: &str) {
        let handles: Vec<u32> = self
            .conns
            .iter()
            .filter(|(_, c)| c.plugin == plugin)
            .map(|(h, _)| *h)
            .collect();
        for h in handles {
            self.close(h);
        }
    }
}

/// Runs one open socket on a thread of its own, which ends with it.
fn on_own_thread(
    handle: u32,
    notify: impl Fn(NetEvent) + Send + 'static,
    run: impl AsyncFnOnce(&dyn Fn(&'static str, String)) + Send + 'static,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name(format!("luna-net-{handle}"))
        .spawn(move || {
            let say = |kind, data| notify(NetEvent::new(handle, kind, data));
            match tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .enable_time()
                .build()
            {
                Ok(rt) => rt.block_on(run(&say)),
                Err(e) => say("error", format!("connect {}", socket::code_of(&e))),
            }
            say("close", String::new());
        })
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_discord_pipes_are_allowed() {
        assert!(check_ipc_path("/var/run/docker.sock").is_err());
        assert!(check_ipc_path(r"\\.\pipe\discord-ipc-x").is_err());
        assert!(check_ipc_path(r"\\.\pipe\discord-ipc-").is_err());
        if cfg!(windows) {
            assert!(check_ipc_path(r"\\?\pipe\discord-ipc-0").is_ok());
            assert!(check_ipc_path(r"\\.\pipe\discord-ipc-9").is_ok());
            assert!(check_ipc_path("//./pipe/discord-ipc-1").is_ok());
        } else {
            let dir = std::env::temp_dir();
            let ok = dir.join("discord-ipc-3");
            assert!(check_ipc_path(&ok.to_string_lossy()).is_ok());
            let flatpak = dir.join("app/com.discordapp.Discord/discord-ipc-0");
            assert!(check_ipc_path(&flatpak.to_string_lossy()).is_ok());
            let elsewhere = dir.join("x/discord-ipc-0");
            assert!(check_ipc_path(&elsewhere.to_string_lossy()).is_err());
            assert!(check_ipc_path("/home/u/discord-ipc-0").is_err());
        }
    }

    /// A remote pipe (UNC) would make Windows authenticate to that host with
    /// the user's credentials: it is refused before anything is opened,
    /// whatever its last component says.
    #[test]
    fn network_paths_are_never_ipc_endpoints() {
        for p in [
            r"\\evil.example\pipe\discord-ipc-0",
            "//evil.example/pipe/discord-ipc-0",
            r"\\?\UNC\evil.example\pipe\discord-ipc-0",
            r"\\.\pipe\..\..\evil.example\pipe\discord-ipc-0",
            r"\\.\pipe\x\discord-ipc-0",
            r"\\evil.example\share\discord-ipc-0",
            "discord-ipc-0",
        ] {
            assert!(!is_discord_ipc_path(p), "{p}");
            assert!(check_ipc_path(p).is_err(), "{p}");
        }
    }

    /// A connection accepted just as its listener closed is closed too, not
    /// left open with no owner (`close_plugin` would never find it).
    #[test]
    fn a_socket_accepted_after_its_listener_closed_is_closed() {
        let mut hub = NetHub::default();
        let (ltx, _lrx) = mpsc::unbounded_channel();
        hub.conns.insert(
            1,
            Conn {
                plugin: "P".into(),
                tx: ltx,
                _slot: None,
            },
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.adopt(
            1,
            Accepted {
                handle: 2,
                tx,
                slot: None,
            },
        );
        assert_eq!(hub.conns.get(&2).map(|c| c.plugin.as_str()), Some("P"));
        hub.close_plugin("P");
        assert!(matches!(rx.try_recv(), Ok(Cmd::Close)));

        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.adopt(
            1,
            Accepted {
                handle: 3,
                tx,
                slot: None,
            },
        );
        assert!(!hub.conns.contains_key(&3));
        assert!(matches!(rx.try_recv(), Ok(Cmd::Close)));
    }

    /// M4: a plugin's open sockets are capped (each holds a thread):
    /// connecting, listening and accepting past the cap are refused, and
    /// another plugin is not affected.
    #[test]
    fn a_plugins_open_sockets_are_capped() {
        let mut hub = NetHub::default();
        let mut keep = Vec::new();
        for h in 0..MAX_SOCKETS_PER_PLUGIN as u32 {
            let (tx, rx) = mpsc::unbounded_channel();
            keep.push(rx);
            hub.conns.insert(
                h + 100,
                Conn {
                    plugin: "P".into(),
                    tx,
                    _slot: None,
                },
            );
        }
        let e = hub
            .connect(
                "P",
                Target::Tcp {
                    host: "127.0.0.1".into(),
                    port: 9,
                },
                None,
                |_| {},
            )
            .unwrap_err();
        assert!(e.starts_with("EMFILE"), "{e}");
        assert!(
            hub.listen("P", 0, |_| {})
                .unwrap_err()
                .starts_with("EMFILE")
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.adopt(
            100,
            Accepted {
                handle: 5000,
                tx,
                slot: None,
            },
        );
        assert!(!hub.conns.contains_key(&5000));
        assert!(matches!(rx.try_recv(), Ok(Cmd::Close)));
        // Another plugin still connects (to a closed port: the error comes
        // later as an event, not as a refusal).
        let h = hub
            .connect(
                "Q",
                Target::Tcp {
                    host: "127.0.0.1".into(),
                    port: 9,
                },
                None,
                |_| {},
            )
            .unwrap();
        hub.close(h);
    }

    #[test]
    fn a_reserved_windows_port_says_why() {
        let hint = reserved_port_hint(&std::io::Error::from_raw_os_error(10013));
        assert_eq!(hint.contains("excludedportrange"), cfg!(windows));
        let other = std::io::Error::from(std::io::ErrorKind::AddrInUse);
        assert_eq!(reserved_port_hint(&other), "");
    }

    #[test]
    fn dgram_send_permits_only_loopback_targets() {
        for bad in [
            "8.8.8.8",
            "192.168.1.1",
            "224.0.0.251",
            "255.255.255.255",
            "0.0.0.0",
            "::",
            "ff02::1",
            "example.com",
        ] {
            let err = dgram_send_loopback(bad, 9999, b"hi").unwrap_err();
            assert!(err.starts_with("EACCES"), "{bad}: {err}");
        }
        assert!(
            dgram_send_loopback("127.0.0.1", 0, b"hi")
                .unwrap_err()
                .starts_with("EINVAL")
        );
        assert!(loopback_socket_addr("localhost", 1234).is_ok());
        assert!(loopback_socket_addr("::1", 1234).is_ok());
        assert!(loopback_socket_addr("[::1]", 1234).is_ok());

        let rx = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let port = rx.local_addr().unwrap().port();
        let sent = dgram_send_loopback("127.0.0.1", port, b"lyrics-ping").unwrap();
        assert_eq!(sent, 11);
        let mut buf = [0u8; 32];
        let (n, _) = rx.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"lyrics-ping");
    }

    #[test]
    fn listener_enforces_socket_cap_before_adopt() {
        let mut hub = NetHub::default();
        let (tx, rx) = std::sync::mpsc::channel::<NetEvent>();
        let listener = hub
            .listen("burst-plugin", 0, move |ev| {
                let _ = tx.send(ev);
            })
            .unwrap();
        let port: u16 = loop {
            let ev = rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("listening event");
            if ev.kind == "listening" {
                break ev.data.parse().unwrap();
            }
        };
        // Open more connections than MAX_SOCKETS_PER_PLUGIN without ever calling `adopt()`.
        let total = MAX_SOCKETS_PER_PLUGIN + 16;
        let mut clients = Vec::with_capacity(total);
        for _ in 0..total {
            if let Ok(s) = std::net::TcpStream::connect(("127.0.0.1", port)) {
                clients.push(s);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        let mut connections = 0usize;
        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if ev.kind == "connection" {
                connections += 1;
            }
            events.push(ev);
        }
        // Listener itself takes 1 slot, leaving at most MAX_SOCKETS_PER_PLUGIN - 1 accepted.
        assert!(
            connections < MAX_SOCKETS_PER_PLUGIN,
            "accepted {connections} sockets before adopt (cap {})",
            MAX_SOCKETS_PER_PLUGIN - 1
        );
        assert!(connections > 0, "expected accepted connections");
        drop(clients);
        drop(events);
        hub.close(listener);
        drop(rx);
        // After listener and un-adopted events drop, the shared counter returns to 0.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while hub
            .counts
            .get("burst-plugin")
            .is_some_and(|c| c.load(Ordering::Acquire) > 0)
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
