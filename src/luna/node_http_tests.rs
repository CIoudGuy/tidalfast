//! `http` as a plugin's native module sees it, each case with the answers of
//! TIDAL's own Node.

use serde_json::json;

use super::super::wait_until;
use super::{results, run};

/// Runs `module.exports.go` of a native module and returns what it gave.
fn native(code: &str) -> serde_json::Value {
    let body = format!(
        r#"
const ch = await __ipcRenderer.invoke("__Luna.registerNative", "Compat/http.native.ts", {code});
R.got = await __ipcRenderer.invoke(ch, "go").catch((e) => String(e?.stack ?? e));
R.done = true;
"#,
        code = serde_json::to_string(code).unwrap()
    );
    let (_, luna, _, dir) = run("Compat", &body);
    wait_until(&luna, 30, |_| !results(&dir)["got"].is_null());
    let got = results(&dir)["got"].clone();
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
    got
}

/// A server that ends an answer twice still finishes it, and takes the next
/// request of the connection (it was never answered).
#[test]
fn an_answer_ended_twice_still_finishes() {
    let got = native(
        r#"
const http = require("http");
const net = require("net");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
exports.go = async () => {
	const said = [];
	const srv = http.createServer((req, res) => {
		res.on("error", (e) => said.push("error " + e.code));
		res.on("finish", () => said.push("finish"));
		res.on("close", () => said.push("close"));
		res.end("one", () => said.push("ended"));
		res.end("two");
	});
	await new Promise((r) => srv.listen(0, "127.0.0.1", r));
	const c = net.connect(srv.address().port, "127.0.0.1");
	let got = "";
	c.on("data", (d) => (got += d));
	const answers = () => (got.match(/HTTP\/1.1 200/g) ?? []).length;
	for (const n of [1, 2]) {
		c.write("GET / HTTP/1.1\r\nHost: x\r\n\r\n");
		for (let i = 0; i < 200 && (answers() < n || said.length < n * 4); i++) await sleep(20);
	}
	c.destroy();
	srv.close();
	return { said, answers: answers() };
};
"#,
    );
    let mut said: Vec<&str> = got["said"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .collect();
    said.sort_unstable();
    let each = [
        "close",
        "ended",
        "error ERR_STREAM_WRITE_AFTER_END",
        "finish",
    ];
    let twice: Vec<&str> = each.iter().flat_map(|e| [*e, *e]).collect();
    assert_eq!(said, twice, "{got}");
    assert_eq!(got["answers"], 2, "{got}");
}

/// A request that waits for `continue` before it sends its body gets it
/// (nothing came, and the upload never started).
#[test]
fn a_request_that_expects_100_is_told_to_go_on() {
    let got = native(
        r#"
const http = require("http");
exports.go = async () => {
	const srv = http.createServer((req, res) => {
		let body = "";
		req.on("data", (d) => (body += d));
		req.on("end", () => res.end("got " + body));
	});
	await new Promise((r) => srv.listen(0, "127.0.0.1", r));
	const said = await new Promise((done) => {
		const out = [];
		const headers = { Expect: "100-continue", "Content-Length": 4 };
		const q = http.request({ host: "127.0.0.1", port: srv.address().port, method: "PUT", headers }, (res) => {
			let b = "";
			res.on("data", (d) => (b += d));
			res.on("end", () => done([...out, b]));
		});
		q.on("continue", () => {
			out.push("continue");
			q.end("data");
		});
		setTimeout(() => done([...out, "nothing"]), 5000);
	});
	srv.closeAllConnections();
	srv.close();
	return said;
};
"#,
    );
    assert_eq!(got, json!(["continue", "got data"]), "{got}");
}

/// An address that is none is a `TypeError` with Node's `code`.
#[test]
fn a_bad_address_is_a_type_error() {
    let got = native(
        r#"
exports.go = async () => {
	try {
		new URL("nonsense");
	} catch (e) {
		return [e instanceof TypeError, e.name, e.code, e.input];
	}
};
"#,
    );
    assert_eq!(
        got,
        json!([true, "TypeError", "ERR_INVALID_URL", "nonsense"]),
        "{got}"
    );
}

/// Chunked request parsing validates chunk sizes with strict hex syntax and
/// enforces `HEAD_MAX` on chunk trailers.
#[test]
fn chunked_requests_reject_invalid_sizes_and_oversized_trailers() {
    let got = native(
        r#"
const http = require("http");
const net = require("net");
exports.go = async () => {
	const errors = [];
	let okBody = null;
	let okTrailer = null;
	const srv = http.createServer((req, res) => {
		let body = "";
		req.on("data", (d) => (body += d));
		req.on("end", () => {
			okBody = body;
			okTrailer = req.trailers["x-end"] ?? null;
			res.end("ok");
		});
	});
	srv.on("clientError", (err, sock) => {
		errors.push(err.code);
		sock.destroy();
	});
	await new Promise((r) => srv.listen(0, "127.0.0.1", r));
	const port = srv.address().port;
	const sendRaw = (payload) => new Promise((done) => {
		const c = net.connect(port, "127.0.0.1", () => c.write(payload));
		c.resume();
		c.on("close", done);
		c.on("error", () => {});
		setTimeout(() => { c.destroy(); done(); }, 3000);
	});
	await sendRaw("POST /ok HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5;ext=1\r\nhello\r\n0\r\nX-End: yes\r\n\r\n");
	await sendRaw("POST /neg HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n-1\r\n");
	await sendRaw("POST /junk HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n1xyz\r\n");
	await sendRaw("POST /trail HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nX-Big: " + "a".repeat(20000) + "\r\n\r\n");
	srv.close();
	return { okBody, okTrailer, errors };
};
"#,
    );
    assert_eq!(got["okBody"], "hello", "{got}");
    assert_eq!(got["okTrailer"], "yes", "{got}");
    assert_eq!(
        got["errors"],
        json!([
            "HPE_INVALID_CHUNK_SIZE",
            "HPE_INVALID_CHUNK_SIZE",
            "HPE_HEADER_OVERFLOW"
        ]),
        "{got}"
    );
}
