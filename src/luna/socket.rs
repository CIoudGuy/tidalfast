//! One open socket of a plugin's `.native` code ([`super::net`]): how it is
//! reached, and its bytes in both directions at once.
//!
//! A name's addresses are tried one soon after the other, as Node does, so
//! `localhost` reaches a server that listens on `127.0.0.1` alone without
//! waiting for `::1` to be refused. What the plugin has not taken in yet is
//! bounded ([`AHEAD`]): past that the socket is read no further, and the
//! other side waits as it would for any slow reader. Writing never holds up
//! reading, or two programs that answer while they are still being written
//! to would wait for each other for good.

use std::collections::VecDeque;
use std::io::{Error, ErrorKind};
use std::net::SocketAddr;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use super::net::Target;

/// Bytes both ways: a TCP connection, a pipe, or what an HTTP request was
/// upgraded to.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// What the plugin asks of its socket.
#[derive(Debug)]
pub enum Cmd {
    /// Bytes to send. With `tell`, a "wrote" event once they are on their
    /// way: the plugin waits for it before it writes more.
    Write {
        data: Vec<u8>,
        tell: bool,
    },
    /// The plugin took in this many of the bytes it was given.
    More(usize),
    /// Nothing more is written; what the other side sends still comes in.
    End,
    Close,
}

/// How long a connection may take.
const CONNECT_WAIT: Duration = Duration::from_secs(15);

/// How long one address of a name has before the next is tried beside it.
const NEXT_ADDRESS: Duration = Duration::from_millis(250);

/// How long an answer may take that a pipe, which cannot say it is done
/// writing, still gets after [`Cmd::End`] (as in Node).
const PIPE_END_WAIT: Duration = Duration::from_millis(50);

/// How far the plugin may be behind before its socket is read no further.
const AHEAD: usize = 1 << 20;

/// How long what was written has to get out once the plugin closed the
/// socket.
const LINGER: Duration = Duration::from_secs(10);

/// Node's name for what a socket failed with.
pub fn code_of(e: &Error) -> &'static str {
    // A Windows pipe: every instance busy, and its other end gone.
    if cfg!(windows) {
        match e.raw_os_error() {
            Some(231) => return "EBUSY",
            Some(232 | 233) => return "EPIPE",
            _ => {}
        }
    }
    match e.kind() {
        ErrorKind::ConnectionRefused => "ECONNREFUSED",
        ErrorKind::ConnectionReset => "ECONNRESET",
        ErrorKind::ConnectionAborted => "ECONNABORTED",
        ErrorKind::NotConnected => "ENOTCONN",
        ErrorKind::AddrInUse => "EADDRINUSE",
        ErrorKind::AddrNotAvailable => "EADDRNOTAVAIL",
        ErrorKind::BrokenPipe | ErrorKind::WriteZero => "EPIPE",
        ErrorKind::TimedOut => "ETIMEDOUT",
        ErrorKind::HostUnreachable => "EHOSTUNREACH",
        ErrorKind::NetworkUnreachable | ErrorKind::NetworkDown => "ENETUNREACH",
        ErrorKind::PermissionDenied => "EACCES",
        ErrorKind::NotFound => "ENOENT",
        _ => "EIO",
    }
}

/// The stream to `target` and between which addresses it runs
/// ("<ip> <port> <own ip> <own port>"; nothing for a pipe), or what went
/// wrong as "<system call> <code>[ <address>[ <port>]]".
pub async fn open(target: &Target) -> Result<(Box<dyn Stream>, String), String> {
    let (host, port) = match target {
        Target::Ipc(path) => {
            let pipe = open_ipc(path).await;
            return pipe
                .map(|s| (s, String::new()))
                .map_err(|e| format!("connect {}", code_of(&e)));
        }
        Target::Tcp { host, port } => (host.as_str(), *port),
    };
    let last = async {
        let found = tokio::net::lookup_host((host, port)).await;
        let addresses: Vec<SocketAddr> = found.map(Iterator::collect).unwrap_or_default();
        if addresses.is_empty() {
            return Err(format!("getaddrinfo ENOTFOUND {host}"));
        }
        reach(addresses).await.map_err(|(at, e)| {
            let code = code_of(&e);
            format!("connect {code} {} {}", at.ip(), at.port())
        })
    };
    let stream = timeout(CONNECT_WAIT, last)
        .await
        .map_err(|_| format!("connect ETIMEDOUT {host} {port}"))??;
    let _ = stream.set_nodelay(true);
    let between = match (stream.peer_addr(), stream.local_addr()) {
        (Ok(p), Ok(l)) => format!("{} {} {} {}", p.ip(), p.port(), l.ip(), l.port()),
        _ => String::new(),
    };
    Ok((Box::new(stream), between))
}

/// Connects to the first of `addresses` that answers.
async fn reach(addresses: Vec<SocketAddr>) -> Result<TcpStream, (SocketAddr, Error)> {
    let mut tries = tokio::task::JoinSet::new();
    let mut rest = addresses.into_iter();
    let mut failed = None;
    loop {
        if let Some(at) = rest.next() {
            tries.spawn(async move { TcpStream::connect(at).await.map_err(|e| (at, e)) });
        }
        tokio::select! {
            tried = tries.join_next() => match tried {
                Some(Ok(Ok(stream))) => return Ok(stream),
                Some(Ok(Err(e))) => failed = Some(e),
                Some(Err(_)) => {}
                None => {
                    let none = || (([0, 0, 0, 0], 0).into(), ErrorKind::AddrNotAvailable.into());
                    return Err(failed.unwrap_or_else(none));
                }
            },
            () = sleep(NEXT_ADDRESS), if rest.len() > 0 => {}
        }
    }
}

#[cfg(windows)]
async fn open_ipc(path: &str) -> std::io::Result<Box<dyn Stream>> {
    use tokio::net::windows::named_pipe::ClientOptions;
    let path = path.replace('/', "\\");
    // ERROR_PIPE_BUSY: all instances busy, try again shortly.
    let mut last = Error::from_raw_os_error(231);
    for _ in 0..20 {
        match ClientOptions::new().open(&path) {
            Ok(c) => return Ok(Box::new(c)),
            Err(e) if e.raw_os_error() == Some(231) => {
                last = e;
                sleep(PIPE_END_WAIT).await;
            }
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

#[cfg(unix)]
async fn open_ipc(path: &str) -> std::io::Result<Box<dyn Stream>> {
    let s = tokio::net::UnixStream::connect(std::path::Path::new(path)).await?;
    Ok(Box::new(s))
}

#[cfg(not(any(windows, unix)))]
async fn open_ipc(_path: &str) -> std::io::Result<Box<dyn Stream>> {
    Err(ErrorKind::Unsupported.into())
}

struct Out {
    data: Vec<u8>,
    tell: bool,
}

enum Step {
    Wrote(usize),
    Flushed,
    Shut,
}

/// The next thing to do on the writing side: `next` (the rest of the first
/// bytes in line), else a flush, else the end.
async fn step(
    w: &mut (impl AsyncWrite + Unpin),
    next: Option<&[u8]>,
    flushed: bool,
    halves: bool,
) -> std::io::Result<Step> {
    match next {
        Some([]) => Ok(Step::Wrote(0)),
        Some(bytes) => match w.write(bytes).await? {
            0 => Err(ErrorKind::WriteZero.into()),
            n => Ok(Step::Wrote(n)),
        },
        None if !flushed => w.flush().await.map(|()| Step::Flushed),
        None => {
            if halves {
                let _ = w.shutdown().await;
            }
            Ok(Step::Shut)
        }
    }
}

/// Moves bytes between `stream` and the plugin until both sides are done
/// writing or the plugin closes it. `halves`: one direction can end alone,
/// which a Windows pipe cannot. `say(kind, data)` tells the plugin: "data"
/// (base64), "end", "wrote" and "error" ("<system call> <code>").
pub async fn pump(
    stream: Box<dyn Stream>,
    halves: bool,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    say: impl Fn(&'static str, String),
) {
    let (mut r, mut w) = tokio::io::split(stream);
    let mut buf = vec![0u8; 64 * 1024];
    let mut out: VecDeque<Out> = VecDeque::new();
    // How much of the first in line is out.
    let mut at = 0;
    let (mut reading, mut ending, mut shut, mut flushed) = (true, false, false, true);
    let mut behind = 0usize;
    // The plugin closed it: only what was written still goes, until then.
    let mut until: Option<Instant> = None;
    loop {
        let left = !out.is_empty() || !flushed;
        if !left && (until.is_some() || (shut && !reading)) {
            break;
        }
        tokio::select! {
            n = r.read(&mut buf), if reading && behind < AHEAD => match n {
                Ok(n) if n > 0 => {
                    behind += n;
                    say("data", B64.encode(&buf[..n]));
                }
                // How a Windows pipe says that its other end is closed.
                Err(e) if e.kind() != ErrorKind::BrokenPipe => {
                    say("error", format!("read {}", code_of(&e)));
                    break;
                }
                _ => {
                    say("end", String::new());
                    reading = false;
                }
            },
            done = step(&mut w, out.front().map(|o| &o.data[at..]), flushed, halves),
                if left || (ending && !shut) => match done {
                Ok(Step::Wrote(n)) => {
                    at += n;
                    flushed = false;
                    if out.front().is_some_and(|o| at == o.data.len()) {
                        at = 0;
                        if out.pop_front().is_some_and(|o| o.tell) {
                            say("wrote", String::new());
                        }
                    }
                }
                Ok(Step::Flushed) => flushed = true,
                Ok(Step::Shut) => shut = true,
                Err(e) => {
                    if until.is_none() {
                        say("error", format!("write {}", code_of(&e)));
                    }
                    break;
                }
            },
            cmd = rx.recv(), if until.is_none() => match cmd {
                Some(Cmd::Write { data, tell }) if !ending => out.push_back(Out { data, tell }),
                Some(Cmd::Write { .. }) => {}
                Some(Cmd::More(n)) => behind = behind.saturating_sub(n),
                Some(Cmd::End) => ending = true,
                Some(Cmd::Close) | None => {
                    until = Some(Instant::now() + LINGER);
                    reading = false;
                }
            },
            () = sleep(PIPE_END_WAIT), if !halves && shut && reading => {
                say("end", String::new());
                break;
            }
            () = sleep_until(until.unwrap_or_else(Instant::now)), if until.is_some() => break,
        }
    }
    if !shut {
        let _ = timeout(PIPE_END_WAIT, w.shutdown()).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use tokio::net::TcpListener;

    use super::*;

    type Said = Arc<Mutex<Vec<(&'static str, String)>>>;

    fn run<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async { timeout(Duration::from_secs(30), f).await.expect("in time") })
    }

    fn hear(said: &Said) -> impl Fn(&'static str, String) + use<> {
        let said = said.clone();
        move |kind, data| said.lock().unwrap().push((kind, data))
    }

    fn got(said: &Said) -> usize {
        let said = said.lock().unwrap();
        let data = said.iter().filter(|(k, _)| *k == "data");
        data.map(|(_, d)| B64.decode(d).unwrap().len()).sum()
    }

    async fn pair() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let (a, b) = tokio::join!(TcpStream::connect(l.local_addr().unwrap()), l.accept());
        (a.unwrap(), b.unwrap().0)
    }

    /// A program that answers while it is still being written to, with more
    /// than the system keeps for either: each side waited for the other.
    #[test]
    fn writing_does_not_hold_up_reading() {
        run(async {
            const MUCH: usize = 24 << 20;
            let (ours, theirs) = pair().await;
            let (mut r, mut w) = theirs.into_split();
            let echo = tokio::spawn(async move { tokio::io::copy(&mut r, &mut w).await });
            let (tx, rx) = mpsc::unbounded_channel();
            let said = Said::default();
            let bytes = Cmd::Write {
                data: vec![7; MUCH],
                tell: true,
            };
            tx.send(bytes).unwrap();
            tx.send(Cmd::End).unwrap();
            let hear = hear(&said);
            pump(Box::new(ours), true, rx, |kind, data| {
                if kind == "data" {
                    tx.send(Cmd::More(B64.decode(&data).unwrap().len()))
                        .unwrap();
                }
                hear(kind, data);
            })
            .await;
            assert_eq!(got(&said), MUCH);
            let kinds: Vec<_> = said.lock().unwrap().iter().map(|(k, _)| *k).collect();
            assert_eq!(kinds.iter().filter(|k| **k == "wrote").count(), 1);
            assert_eq!(kinds.last(), Some(&"end"));
            echo.await.unwrap().unwrap();
        });
    }

    /// A plugin that stops reading is not sent the whole of an endless
    /// answer, and gets the rest once it reads on.
    #[test]
    fn a_plugin_that_is_behind_is_waited_for() {
        run(async {
            const MUCH: usize = 32 << 20;
            let (ours, mut theirs) = pair().await;
            let sent = tokio::spawn(async move {
                theirs.write_all(&vec![1; MUCH]).await.unwrap();
            });
            let (tx, rx) = mpsc::unbounded_channel();
            let (said, reads) = (Said::default(), Arc::new(AtomicBool::new(false)));
            let (hear, taken, takes) = (hear(&said), tx.clone(), reads.clone());
            let pump = tokio::spawn(pump(Box::new(ours), true, rx, move |kind, data| {
                if takes.load(Ordering::SeqCst) {
                    let _ = taken.send(Cmd::More(B64.decode(&data).unwrap().len()));
                }
                hear(kind, data);
            }));
            sleep(Duration::from_millis(300)).await;
            let first = got(&said);
            assert!((AHEAD..AHEAD + (64 << 10)).contains(&first), "{first}");
            reads.store(true, Ordering::SeqCst);
            tx.send(Cmd::More(first)).unwrap();
            sent.await.unwrap();
            tx.send(Cmd::End).unwrap();
            pump.await.unwrap();
            assert_eq!(got(&said), MUCH);
        });
    }

    /// What was written goes out although the plugin closes the socket at
    /// once; to a side that reads nothing, not for ever.
    #[test]
    fn closing_sends_what_was_written() {
        run(async {
            let (ours, mut theirs) = pair().await;
            let (tx, rx) = mpsc::unbounded_channel();
            for part in [b"one".to_vec(), Vec::new(), b"two".to_vec()] {
                tx.send(Cmd::Write {
                    data: part,
                    tell: false,
                })
                .unwrap();
            }
            tx.send(Cmd::Close).unwrap();
            pump(Box::new(ours), true, rx, |_, _| {}).await;
            let mut all = Vec::new();
            theirs.read_to_end(&mut all).await.unwrap();
            assert_eq!(all, b"onetwo");
        });
    }

    /// `localhost` names `::1` first on Windows, where being refused takes
    /// two seconds: a server on `127.0.0.1` alone answers long before.
    #[test]
    fn a_server_on_one_of_the_addresses_is_reached_soon() {
        run(async {
            let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let there = l.local_addr().unwrap();
            // Nothing answers here.
            let nowhere = SocketAddr::from(([192, 0, 2, 1], there.port()));
            let t = Instant::now();
            let s = reach(vec![nowhere, there]).await.unwrap();
            assert_eq!(s.peer_addr().unwrap(), there);
            assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        });
    }

    #[test]
    fn a_failed_connection_says_which_and_why() {
        run(async {
            let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let port = l.local_addr().unwrap().port();
            drop(l);
            let to = |host: &str| Target::Tcp {
                host: host.into(),
                port,
            };
            let said = open(&to("127.0.0.1")).await.err();
            let want = format!("connect ECONNREFUSED 127.0.0.1 {port}");
            assert_eq!(said.as_deref(), Some(want.as_str()));
        });
    }
}
