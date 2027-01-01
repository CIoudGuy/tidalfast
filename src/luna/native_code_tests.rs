//! What libraries bundled into plugins' native code do with Node: an SDK
//! that looks for a browser, a socket library's compression, a picture
//! decoder that drives zlib's stream by hand. Each is rebuilt here small.

use super::run;

fn done(luna: super::Luna, dir: std::path::PathBuf) {
    luna.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Native code is no page's: an SDK that finds `window` and `document` takes
/// itself to be in a browser and refuses the key it is given. The timers it
/// gets are Node's, and what it leaves on the global object it finds again.
#[test]
fn native_code_finds_no_page_around_it() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/sdk.native.ts", `"use strict";
const inBrowser = typeof window !== "undefined" && typeof window.document !== "undefined" && typeof navigator !== "undefined";
class Client {
	constructor(key) {
		if (inBrowser) throw new Error("a key does not belong in a browser");
		this.key = key;
	}
}
exports.key = () => new Client("k1").key;
exports.page = () => [typeof window, typeof document, typeof self, typeof localStorage, typeof XMLHttpRequest, typeof HTMLElement].join();
exports.node = () => [typeof process, typeof Buffer, typeof require, typeof module, typeof fetch, navigator.userAgent.startsWith("Node.js/")].join();
exports.timer = () => {
	const t = setInterval(() => {}, 1000);
	const kind = [typeof t.unref, t.unref() === t, t.hasRef()].join();
	clearInterval(t);
	return kind;
};
globalThis.kept = 0;
exports.kept = () => ++kept;
`);
for (const what of ["key", "page", "node", "timer"]) await check(what, () => n(what));
await n("kept");
await check("kept", () => n("kept"));
R.outside = [typeof window, typeof document].join();
R.done = true;
"#,
    );
    assert_eq!(r["key"], "k1", "{r}");
    let nothing = ["undefined"; 6].join(",");
    assert_eq!(r["page"], nothing, "{r}");
    assert_eq!(
        r["node"], "object,function,function,object,function,true",
        "{r}"
    );
    assert_eq!(r["timer"], "function,true,false", "{r}");
    assert_eq!(r["kept"], 2, "{r}");
    assert_eq!(r["outside"], "object,object", "{r}");
    done(luna, dir);
}

/// A socket library packs every message with one stream it keeps and flushes
/// after each, less the four bytes a flush ends with, and unpacks them the
/// same way: a later message refers back to an earlier one.
#[test]
fn a_kept_stream_packs_message_after_message() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/packed.native.ts", `"use strict";
const zlib = require("zlib");
const TAIL = Buffer.from([0, 0, 255, 255]);
const through = (stream) => {
	const parts = [];
	stream.on("data", (part) => parts.push(part));
	return (...pieces) => new Promise((resolve, reject) => {
		stream.once("error", reject);
		for (const piece of pieces) stream.write(piece);
		stream.flush(zlib.constants.Z_SYNC_FLUSH, () => {
			stream.off("error", reject);
			resolve(Buffer.concat(parts.splice(0)));
		});
	});
};
exports.go = async () => {
	const pack = through(zlib.createDeflateRaw({ windowBits: 15 }));
	const unpack = through(zlib.createInflateRaw({ windowBits: 15 }));
	const said = "a message with some words in it, said again and again ";
	const sizes = [], back = [];
	for (const words of [said + 1, said + 2, "short", said + 3]) {
		const packed = await pack(words);
		if (!packed.subarray(-4).equals(TAIL)) return "no tail";
		const sent = packed.subarray(0, -4);
		sizes.push(sent.length);
		back.push((await unpack(sent, TAIL)).toString() === words);
	}
	return [back.join(), sizes[1] < sizes[0] / 3].join();
};
`);
await check("back", () => n("go"));
R.done = true;
"#,
    );
    assert_eq!(r["back"], "true,true,true,true,true", "{r}");
    done(luna, dir);
}

/// A picture decoder makes a kind of `zlib.Inflate` of its own and turns the
/// stream's handle by hand, a buffer at a time, until it has the bytes the
/// picture needs.
#[test]
fn a_decoder_turns_zlibs_handle_itself() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/picture.native.ts", `"use strict";
const zlib = require("zlib"), util = require("util");
function Pieces(options) {
	zlib.Inflate.call(this, options);
	this.most = options.most;
}
util.inherits(Pieces, zlib.Inflate);
Pieces.prototype.all = function (input) {
	const out = [];
	let at = 0, left = input.length, need = this.most;
	for (let turns = 0; turns < 10000; turns++) {
		const room = Buffer.allocUnsafe(this._chunkSize);
		const state = this._handle.writeSync(zlib.constants.Z_FINISH, input, at, left, room, 0, room.length) || this._writeState;
		const [freeOut, leftIn] = state;
		out.push(room.subarray(0, Math.min(need, room.length - freeOut)));
		need -= out.at(-1).length;
		at += left - leftIn;
		left = leftIn;
		if (need === 0 || freeOut > 0) break;
	}
	this._handle.close();
	this._handle = null;
	return Buffer.concat(out);
};
exports.go = () => {
	const picture = Buffer.from(Array.from({ length: 5000 }, (_, i) => (i * i) % 251));
	const packed = zlib.deflateSync(picture);
	const all = new Pieces({ chunkSize: 256, most: 5000 }).all(packed);
	const some = new Pieces({ chunkSize: 256, most: 700 }).all(packed);
	return [all.equals(picture), some.equals(picture.subarray(0, 700))].join();
};
`);
await check("same", () => n("go"));
R.done = true;
"#,
    );
    assert_eq!(r["same"], "true,true", "{r}");
    done(luna, dir);
}

/// Unpacking stops at `maxOutputLength`, and at a limit of its own when a
/// plugin sets none: a small file cannot fill the memory.
#[test]
fn unpacking_has_a_limit() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/bomb.native.ts", `"use strict";
const zlib = require("zlib"), util = require("util");
const code = (fn) => { try { return fn().length; } catch (e) { return e.name + " " + e.code; } };
exports.asked = () => {
	const packed = zlib.gzipSync(Buffer.alloc(1000));
	return [1000, 999].map((maxOutputLength) => code(() => zlib.gunzipSync(packed, { maxOutputLength }))).join();
};
exports.bomb = async () => {
	const piece = zlib.gzipSync(Buffer.alloc(16 << 20));
	const bomb = Buffer.concat(Array(5).fill(piece));
	const later = await util.promisify(zlib.gunzip)(bomb).then((b) => b.length, (e) => e.code);
	return [bomb.length < 200000, code(() => zlib.gunzipSync(bomb)), later].join();
};
`);
await check("asked", () => n("asked"));
await check("bomb", () => n("bomb"));
R.done = true;
"#,
    );
    assert_eq!(r["asked"], "1000,RangeError ERR_BUFFER_TOO_LARGE", "{r}");
    assert_eq!(
        r["bomb"], "true,RangeError ERR_BUFFER_TOO_LARGE,ERR_BUFFER_TOO_LARGE",
        "{r}"
    );
    done(luna, dir);
}

/// A number that is none is refused, as in Node: a file cut to such a length
/// was emptied, a key made with such a count had a single round, and a stream
/// that starts past every file gave the file's first bytes without end.
#[test]
fn numbers_that_are_none_are_refused() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/numbers.native.ts", `"use strict";
const fs = require("fs");
const crypto = require("crypto");
const said = (f) => {
	try {
		f();
		return "ok";
	} catch (e) {
		return e.code;
	}
};
const wrong = [NaN, 1.5, "3", null];
exports.lengths = () => {
	fs.writeFileSync("t.txt", "0123456789");
	const fd = fs.openSync("t.txt", "r+");
	const all = [...wrong, 1e300, Infinity].flatMap((x) => [said(() => fs.truncateSync("t.txt", x)), said(() => fs.ftruncateSync(fd, x))]);
	fs.closeSync(fd);
	const kept = fs.readFileSync("t.txt", "utf8");
	fs.truncateSync("t.txt", 4);
	const four = fs.readFileSync("t.txt", "utf8");
	fs.truncateSync("t.txt", -1);
	return [...new Set(all), kept, four, fs.statSync("t.txt").size].join();
};
exports.keys = () => {
	const key = (rounds, size) => said(() => crypto.pbkdf2Sync("a", "b", rounds, size, "sha256"));
	return [...new Set([0, ...wrong].map((x) => key(x, 8))), ...new Set([-1, ...wrong].map((x) => key(1, x))), key(1, 0), key(2, 8)].join();
};
exports.starts = () => [2 ** 53, 1e300, 0].map((start) => said(() => fs.createReadStream("t.txt", { start }).destroy())).join();
`);
for (const what of ["lengths", "keys", "starts"]) await check(what, () => n(what));
R.done = true;
"#,
    );
    let refused = "ERR_OUT_OF_RANGE,ERR_INVALID_ARG_TYPE";
    assert_eq!(r["lengths"], format!("{refused},0123456789,0123,0"), "{r}");
    assert_eq!(r["keys"], format!("{refused},{refused},ok,ok"), "{r}");
    assert_eq!(r["starts"], "ERR_OUT_OF_RANGE,ERR_OUT_OF_RANGE,ok", "{r}");
    done(luna, dir);
}

/// Files a plugin read one after the other and is done with do not stay in
/// the memory, though what held them refers to itself, as a response and its
/// listeners do, and the engine does not count their bytes.
#[test]
fn what_was_read_and_dropped_does_not_stay() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/read.native.ts", `
const fs = require("fs");
exports.left = async () => {
	fs.writeFileSync("t.bin", Buffer.alloc(24 << 20));
	const read = [];
	for (let i = 0; i < 16; i++) {
		const one = { bytes: fs.readFileSync("t.bin") };
		one.self = one;
		read.push(new WeakRef(one));
		await null;
	}
	return read.filter((r) => r.deref() !== undefined).length;
};
`);
R.left = await n("left");
R.done = true;
"#,
    );
    assert!(r["left"].as_i64() < Some(12), "{r}");
    done(luna, dir);
}

/// Web `DecompressionStream`/`CompressionStream` close their native zlib
/// handle immediately on flush/cancel/error (never exhausting `MAX_OPEN`),
/// apply backpressure on large outputs, and enforce the 64 MiB output cap.
#[test]
fn web_decompression_stream_enforces_backpressure_output_cap_and_closes_handle() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/bomb_web.native.ts", `"use strict";
const zlib = require("zlib");
exports.bomb = () => {
	const piece = zlib.gzipSync(Buffer.alloc(16 << 20));
	return Buffer.concat(Array(5).fill(piece)).toString("base64");
};
`);
// Opening and cancelling more streams than MAX_OPEN (1024) must not hit Z_MEM_ERROR.
for (let i = 0; i < 1100; i++) {
	const ds = new DecompressionStream("gzip");
	await ds.readable.cancel();
}
// Basic round-trip still succeeds and closes on flush.
const cs = new CompressionStream("gzip");
const cw = cs.writable.getWriter();
const cr = cs.readable.getReader();
const cWrite = cw.write(new TextEncoder().encode("hello web stream")).then(() => cw.close());
const cParts = [];
for (;;) {
	const { done, value } = await cr.read();
	if (done) break;
	cParts.push(value);
}
await cWrite;
const ds0 = new DecompressionStream("gzip");
const dw0 = ds0.writable.getWriter();
const dr0 = ds0.readable.getReader();
const dWrite0 = (async () => {
	for (const p of cParts) await dw0.write(p);
	await dw0.close();
})();
let plain = "";
for (;;) {
	const { done, value } = await dr0.read();
	if (done) break;
	plain += new TextDecoder().decode(value);
}
await dWrite0;
R.roundtrip = plain;

const b64 = await n("bomb");
const raw = atob(b64);
const bomb = new Uint8Array(raw.length);
for (let i = 0; i < raw.length; i++) bomb[i] = raw.charCodeAt(i);

// Backpressure: reading a single chunk from an 80 MiB gzip bomb yields one bounded
// chunk and cancels cleanly without expanding the full bomb in one turn.
const ds1 = new DecompressionStream("gzip");
const w1 = ds1.writable.getWriter();
const r1 = ds1.readable.getReader();
const w1p = w1.write(bomb).catch(() => {});
const first = await r1.read();
await r1.cancel();
await w1p;
R.firstLen = first.done ? -1 : first.value.byteLength;

// Output cap: draining an 80 MiB gzip bomb hits the 64 MiB RangeError cap.
const ds2 = new DecompressionStream("gzip");
const w2 = ds2.writable.getWriter();
const r2 = ds2.readable.getReader();
const w2p = w2.write(bomb).then(() => w2.close()).catch(() => {});
let capErr = "none";
try {
	for (;;) {
		const { done } = await r2.read();
		if (done) break;
	}
} catch (e) {
	capErr = e.name;
}
await w2p;
R.capErr = capErr;
R.done = true;
"#,
    );
    assert_eq!(r["roundtrip"], "hello web stream", "{r}");
    let first_len = r["firstLen"].as_i64().unwrap_or(-1);
    assert!((1..=65_536).contains(&first_len), "{r}");
    assert_eq!(r["capErr"], "RangeError", "{r}");
    done(luna, dir);
}

/// `fs.cpSync` rejects copying a directory into itself or a descendant with
/// `ERR_FS_CP_EINVAL`, and Brotli streams finalize properly even when the
/// default flush is `BROTLI_OPERATION_EMIT_METADATA`.
#[test]
fn cp_sync_rejects_descendant_dest_and_brotli_finalizes_after_emit_metadata() {
    let (r, luna, _, dir) = run(
        "Compat",
        r#"
const n = await native("Compat/shims_fix.native.ts", `"use strict";
const fs = require("fs");
const zlib = require("zlib");
const codeOf = (fn) => {
	try {
		fn();
		return "ok";
	} catch (e) {
		return e.code;
	}
};
exports.cp = () => {
	fs.mkdirSync("cp_src/nested", { recursive: true });
	fs.writeFileSync("cp_src/nested/a.txt", "hello");
	const intoSub = codeOf(() => fs.cpSync("cp_src", "cp_src/sub", { recursive: true }));
	const ontoSelf = codeOf(() => fs.cpSync("cp_src", "cp_src", { recursive: true }));
	const sibling = codeOf(() => fs.cpSync("cp_src", "cp_src_copy", { recursive: true }));
	const copied = fs.readFileSync("cp_src_copy/nested/a.txt", "utf8");
	return [intoSub, ontoSelf, sibling, copied].join("|");
};
exports.brotli = () => new Promise((resolve, reject) => {
	const z = zlib.createBrotliCompress({ flush: zlib.constants.BROTLI_OPERATION_EMIT_METADATA });
	const chunks = [];
	z.on("data", (c) => chunks.push(c));
	z.on("error", reject);
	z.on("end", () => {
		try {
			resolve(zlib.brotliDecompressSync(Buffer.concat(chunks)).toString("utf8"));
		} catch (e) {
			reject(e);
		}
	});
	z.end("hello brotli");
});
`);
await check("cp", () => n("cp"));
await check("brotli", () => n("brotli"));
R.done = true;
"#,
    );
    assert_eq!(r["cp"], "ERR_FS_CP_EINVAL|ERR_FS_CP_EINVAL|ok|hello", "{r}");
    assert_eq!(r["brotli"], "hello brotli", "{r}");
    done(luna, dir);
}
