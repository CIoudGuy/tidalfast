//! The platform plugins are written for, against the real ones. Each case of
//! `fixtures/answers/*.js` ran where it belongs (Node's in the Node of TIDAL's
//! desktop app, the page's in Microsoft Edge, React's with TIDAL's own React
//! there) and what it gave stands beside it in the `.json`. Here the same
//! cases run in the plugin runtime, and must give the same.

use std::io::{BufRead, BufReader};
use std::net::TcpStream;

use super::compat_tests::{CompatHost, HEADER, results};
use super::dom::{DomEvent, DomTarget, VNode};
use super::dom_tests::{finish, overlay_until, results_until, start, tree};
use super::*;

const RUN: &str = include_str!("fixtures/answers/run.js");

macro_rules! answers {
    ($name:literal) => {
        (
            include_str!(concat!("fixtures/answers/", $name, ".js")),
            include_str!(concat!("fixtures/answers/", $name, ".json")),
        )
    };
}

#[test]
fn nodes_modules_answer_as_in_tidals_node() {
    let (cases, raw_answers) = answers!("node");
    // Node's default byte-stream highWaterMark is 16 KiB on Windows and
    // 64 KiB on POSIX; node.json was recorded on Windows.
    let answers = if cfg!(windows) {
        raw_answers.to_owned()
    } else {
        let updated = raw_answers.replace(
            "\"rd_read_class\": \"0:16384;1:16384;2:16384;\"",
            "\"rd_read_class\": \"0:65536;1:65536;2:65536;\"",
        );
        assert_ne!(
            updated, raw_answers,
            "rd_read_class entry missing in node.json"
        );
        updated
    };
    let code = format!(
        "const BASE = {};\n{cases}\n{RUN}\nexports.run = () => differing(cases, {answers});",
        json!(pages())
    );
    same(&format!(
        "const run = await native(\"answers.native.ts\", {});\nR.out = await run(\"run\");",
        json!(code)
    ));
}

#[test]
fn the_webs_apis_answer_as_in_a_browser() {
    let (cases, answers) = answers!("web");
    same(&format!(
        "const BASE = {};\n{cases}\n{RUN}\nR.out = await differing(cases, {answers});",
        json!(pages())
    ));
}

#[test]
fn the_document_answers_as_in_a_browser() {
    let (cases, answers) = answers!("dom");
    same(&format!(
        "const BASE = {};\n{cases}\n{RUN}\nR.out = await differing(cases, {answers});",
        json!(pages())
    ));
}

#[test]
fn react_answers_as_tidals_react() {
    let (cases, answers) = answers!("react");
    same(&format!(
        "{cases}\n{RUN}\nconst M = luna.core.modules;\nconst React = M.react;\n\
         const ReactDOM = M[\"react-dom\"];\nconst ReactDOMClient = M[\"react-dom/client\"];\n\
         const JSX = M[\"react/jsx-runtime\"];\n\
         R.out = await differing(cases, {answers}, {{ React, ReactDOM, ReactDOMClient, JSX }});"
    ));
}

/// Edge's pointer went over the page of `crossing.js`, from element to element
/// and out again, with some taken out or made anew under it; `crossing.json`
/// has what each listener heard. Here the UI says which of the plugin's
/// elements the pointer is over, and they hear the same.
#[test]
fn the_pointer_crosses_a_page_as_in_a_browser() {
    let (page, steps) = answers!("crossing");
    let steps: Value = serde_json::from_str(steps).unwrap();
    let (luna, _host, dir) = start(&format!(
        "{page}\nconst log = [];\n\
         const page = crossing((s) => {{ log.push(s); R.log = log.slice(); }});\n\
         document.addEventListener(\"keydown\", (e) => page[e.key]());"
    ));
    luna.sync_dom(tree());
    let mut wanted = Vec::new();
    let mut under = None;
    for step in steps.as_array().unwrap() {
        wanted.extend(step["log"].as_array().unwrap().iter().cloned());
        if let Some(what) = step["do"].as_str() {
            luna.dom_event(DomEvent {
                target: DomTarget::Host(String::new()),
                kind: "keydown".into(),
                data: json!({ "key": what }),
            });
        }
        // The overlay with the element the pointer is over now, not the one
        // that was there before.
        let mut at = None;
        if let Some(name) = step["to"].as_str() {
            overlay_until(&luna, 10, |o| {
                let shown = o.injected.iter().flat_map(|i| &i.nodes);
                at = shown.filter_map(|n| named(n, name)).next();
                o.hover && at.is_some() && at != under
            });
        }
        under = at;
        luna.dom_event(DomEvent {
            target: at.map_or(DomTarget::Host(String::new()), DomTarget::Node),
            kind: "hover".into(),
            data: json!({ "clientX": 5, "clientY": 5 }),
        });
    }
    let heard = |r: &Value| r["log"].as_array().map_or(0, Vec::len);
    let r = results_until(&luna, &dir, 20, |r| heard(r) >= wanted.len());
    finish(luna, dir);
    assert_eq!(r["log"], Value::Array(wanted));
}

fn named(n: &VNode, id: &str) -> Option<u64> {
    if n.attrs.iter().any(|(k, v)| k == "id" && v == id) {
        return Some(n.id);
    }
    n.children.iter().find_map(|c| named(c, id))
}

/// Runs a plugin that leaves the cases that differ in `R.out`: none may.
fn same(body: &str) {
    let files: Files = Arc::default();
    let manifest = json!({ "name": "Compat", "version": "1.0.0", "hash": "c1" });
    files.lock().unwrap().extend([
        ("/Compat.json".into(), manifest.to_string().into_bytes()),
        (
            "/Compat.mjs".into(),
            format!("{HEADER}{body}\nR.done = true;").into_bytes(),
        ),
    ]);
    let base = serve(files);
    let dir = temp_dir("answers");
    let luna = Luna::start(config(&dir), Arc::new(CompatHost::default())).unwrap();
    luna.install(&format!("{base}/Compat.mjs"));
    wait_until(&luna, 170, |_| results(&dir)["done"] == json!(true));
    let r = results(&dir);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
    let differ = r["out"].as_array().unwrap();
    let said: Vec<String> = differ
        .iter()
        .map(|d| format!("{}\n  wanted {}\n  got    {}", d[0], d[1], d[2]))
        .collect();
    assert!(
        said.is_empty(),
        "{} differ:\n{}",
        said.len(),
        said.join("\n")
    );
}

/// The pages the cases ask for, on this computer; answers its address.
fn pages() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let _ = answer(s);
            });
        }
    });
    format!("http://{addr}")
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(s: &mut BufReader<TcpStream>) -> std::io::Result<Request> {
    let mut line = String::new();
    s.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or_default().to_string();
    let target = words.next().unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let (path, query) = (path.to_string(), query.to_string());
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        s.read_line(&mut line)?;
        let Some((name, value)) = line.trim_end().split_once(':') else {
            break;
        };
        headers.insert(name.to_lowercase(), value.trim().to_string());
    }
    let length = headers.get("content-length");
    let mut body = vec![0; length.and_then(|n| n.parse().ok()).unwrap_or(0)];
    s.read_exact(&mut body)?;
    Ok(Request {
        method,
        path,
        query,
        headers,
        body,
    })
}

/// Any page of any site may read it: the plugin's page is TIDAL's.
const OPEN: &str = "access-control-allow-origin: *\r\naccess-control-allow-headers: *\r\n\
                    access-control-allow-methods: *\r\naccess-control-expose-headers: *\r\n\
                    connection: close\r\n";

fn answer(s: TcpStream) -> std::io::Result<()> {
    let mut s = BufReader::new(s);
    let r = read_request(&mut s)?;
    let mut s = s.into_inner();
    let mut send = |status: &str, kind: &str, more: &str, body: &[u8]| {
        write!(
            s,
            "HTTP/1.1 {status}\r\n{OPEN}content-type: {kind}\r\ncontent-length: {}\r\n{more}\r\n",
            body.len()
        )?;
        s.write_all(if r.method == "HEAD" { b"" } else { body })
    };
    const TEXT: &str = "text/plain;charset=utf-8";
    if r.method == "OPTIONS" {
        return send("204 No Content", TEXT, "", b"");
    }
    match r.path.as_str() {
        "/json" => send(
            "200 OK",
            "application/json",
            "",
            "{\"a\":1,\"b\":\"é\"}".as_bytes(),
        ),
        "/echo" => send(
            "200 OK",
            "application/json",
            "x-reply: yes\r\nx-two: a\r\nx-two: b\r\n",
            echo(&r).to_string().as_bytes(),
        ),
        "/gzip" => send("200 OK", "text/plain", "content-encoding: gzip\r\n", ZIPPED),
        "/redirect" => send("302 Found", TEXT, "location: /json\r\n", b""),
        "/bytes" => {
            let all: Vec<u8> = (0..=255).collect();
            send("200 OK", "application/octet-stream", "", &all)
        }
        "/png" => send("200 OK", "image/png", "", PNG),
        "/slow" => {
            let ms = r.query.strip_prefix("ms=").and_then(|n| n.parse().ok());
            std::thread::sleep(Duration::from_millis(ms.unwrap_or(500)));
            send("200 OK", TEXT, "", b"slow")
        }
        "/status/200" => send("200 OK", TEXT, "", b"body of 200"),
        "/status/204" => send("204 No Content", TEXT, "", b""),
        "/status/404" => send("404 Not Found", TEXT, "", b"body of 404"),
        "/chunks" => pieces(&mut s, "text/plain", &["part0;", "part1;", "part2;"]),
        "/sse" => {
            let said = [
                "data: one\n\n",
                "event: named\nid: 7\ndata: two\ndata: lines\n\n",
                ": comment\n\ndata: three\n\n",
            ];
            pieces(&mut s, "text/event-stream", &said)?;
            std::thread::sleep(Duration::from_millis(400));
            Ok(())
        }
        // Another protocol from here on: what comes goes back.
        "/upgrade" => {
            s.write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: echo\r\n\r\nhello",
            )?;
            let mut buf = [0; 1024];
            loop {
                match s.read(&mut buf)? {
                    0 => return Ok(()),
                    n => s.write_all(&buf[..n])?,
                }
            }
        }
        _ => send("404 Not Found", TEXT, "", b"no such page"),
    }
}

/// An answer that comes in pieces, until the connection ends.
fn pieces(s: &mut TcpStream, kind: &str, all: &[&str]) -> std::io::Result<()> {
    write!(s, "HTTP/1.1 200 OK\r\n{OPEN}content-type: {kind}\r\n\r\n")?;
    for piece in all {
        s.write_all(piece.as_bytes())?;
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// What the page was sent, with a form's boundary, which is random, named `B`.
fn echo(r: &Request) -> Value {
    let kind = r.headers.get("content-type").map_or("", String::as_str);
    let form = kind.split_once("boundary=");
    let mut body = String::from_utf8_lossy(&r.body).into_owned();
    if let Some((_, boundary)) = form {
        body = body.replace(boundary, "B");
    }
    json!({
        "method": r.method,
        "type": form.map_or(kind.to_string(), |(k, _)| format!("{k}boundary=B")),
        "body": body,
        "x": r.headers.get("x-test"),
        "len": if form.is_some() { -1 } else { r.body.len() as i64 },
    })
}

/// `zipped text`, packed.
const ZIPPED: &[u8] = &[
    0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xab, 0xca, 0x2c, 0x28, 0x48, 0x4d,
    0x51, 0x28, 0x49, 0xad, 0x28, 0x01, 0x00, 0xb5, 0xbf, 0xee, 0x97, 0x0b, 0x00, 0x00, 0x00,
];
/// Two by two pixels.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xb6, 0x0d,
    0x24, 0x00, 0x00, 0x00, 0x13, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x44, 0x0c, 0x0c, 0x4c, 0x0c, 0x50, 0x00, 0x00, 0x1f, 0x05, 0x02, 0x01, 0x35, 0xde, 0x01, 0xfa,
    0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
