// Node's modules, as the native half of a plugin has them. The answers in
// node.json are those of the Node in TIDAL's desktop app (24.22). Pages of the
// test's own server are at BASE.
const http = require("http");
const stream = require("stream");
const events = require("events");
const util = require("util");
const path = require("path");
const url = require("url");
const fs = require("fs");
const zlib = require("zlib");
const crypto = require("crypto");
const net = require("net");
const os = require("os");
const qs = require("querystring");
const assert = require("assert");
const childp = require("child_process");
const { StringDecoder } = require("string_decoder");
const timersP = require("timers/promises");
const sp = require("stream/promises");
// Waits are longer the second time a case runs (run.js).
let pace = 1;
const wait = (ms = 30) => new Promise((r) => setTimeout(r, ms * pace));
const cases = {};
const { Readable, Writable, Duplex, Transform, PassThrough, pipeline, finished } = stream;
const err = (f) => {
	try {
		f();
		return "no error";
	} catch (e) {
		return [e.name, e.code];
	}
};
const erra = async (p) => {
	try {
		await (typeof p === "function" ? p() : p);
		return "no error";
	} catch (e) {
		return [e?.name, e?.code];
	}
};
const text = async (s) => {
	let o = "";
	for await (const c of s) o += c;
	return o;
};
const get = (p, o = {}) => new Promise((res, rej) => {
	const r = http.request(BASE + p, o, async (m) => {
		try {
			const b = [];
			for await (const c of m) b.push(c);
			res({
				status: m.statusCode, headers: m.headers, raw: m.rawHeaders,
				message: m.statusMessage, body: Buffer.concat(b).toString(), m
			});
		} catch (e) {
			rej(e);
		}
	});
	r.on("error", rej);
	r.end(o.body);
});
const log = () => {
	const l = [];
	const add = (e, names) => (
		names.split(" ").forEach(
			(n) => e.on(n, (v) => l.push(v instanceof Error ? `${n}:${v.code ?? v.message}` : n))
		),
		l
	);
	return [l, add];
};

// events
cases.ev_order = () => {
	const e = new events(), l = [];
	e.on("a", () => l.push(1));
	e.prependListener("a", () => l.push(0));
	e.once("a", () => l.push(2));
	e.emit("a");
	e.emit("a");
	return [l, e.listenerCount("a"), e.emit("none")];
};
cases.ev_remove_while = () => {
	const e = new events(), l = [];
	const b = () => l.push("b");
	e.on("x", () => {
		l.push("a");
		e.off("x", b);
	});
	e.on("x", b);
	e.emit("x");
	e.emit("x");
	return l;
};
cases.ev_new_remove = () => {
	const e = new events(), l = [];
	e.on("newListener", (n) => l.push("+" + n));
	e.on("removeListener", (n) => l.push("-" + n));
	const f = () => {};
	e.on("q", f);
	e.off("q", f);
	e.on("w", f);
	e.removeAllListeners("w");
	return l;
};
cases.ev_error_monitor = () => {
	const e = new events(), l = [];
	e.on(events.errorMonitor, (x) => l.push("m" + x.message));
	let t;
	try {
		e.emit("error", new Error("z"));
	} catch (x) {
		t = x.message;
	}
	return [l, t];
};
cases.ev_error_plain = () => {
	try {
		new events().emit("error", { a: 1 });
	} catch (x) {
		return [x.message, x.code, x.context];
	}
};
cases.ev_once_promise = async () => {
	const e = new events();
	setTimeout(() => e.emit("r", 1, 2));
	const a = await events.once(e, "r");
	const p = events.once(e, "r");
	setTimeout(() => e.emit("error", new RangeError("no")));
	return [a, await erra(p)];
};
cases.ev_once_signal = async () => {
	const c = new AbortController();
	const p = events.once(new events(), "r", { signal: c.signal });
	c.abort();
	return erra(p);
};
cases.ev_on_iter = async () => {
	const e = new events();
	const c = new AbortController();
	const l = [];
	setTimeout(() => {
		e.emit("d", 1);
		e.emit("d", 2);
		setTimeout(() => c.abort(), 5);
	});
	try {
		for await (const [v] of events.on(e, "d", { signal: c.signal })) l.push(v);
	} catch (x) {
		l.push(x.name);
	}
	return [l, e.listenerCount("d")];
};
cases.ev_on_close = async () => {
	const e = new events();
	const l = [];
	setTimeout(() => {
		e.emit("d", 1);
		e.emit("end");
	});
	for await (const [v] of events.on(e, "d", { close: ["end"] })) l.push(v);
	return l;
};
cases.ev_inherits = () => {
	function A() {
		events.call(this);
	}
	util.inherits(A, events);
	const a = new A();
	let n = 0;
	a.on("x", () => n++);
	a.emit("x");
	return [n, a instanceof events, A.super_ === events];
};
cases.ev_rejections = async () => {
	const e = new events({ captureRejections: true });
	const l = [];
	e.on("error", (x) => l.push(x.message));
	e.on("a", async () => {
		throw new Error("late");
	});
	e.emit("a");
	await wait(5);
	return l;
};
cases.ev_names = () => {
	const e = new events();
	const s = Symbol("s");
	e.on("a", () => {});
	e.on(s, () => {});
	return [
		e.eventNames().map(String), e.getMaxListeners(), e.setMaxListeners(3) === e,
		e.getMaxListeners(), events.getMaxListeners?.(e), events.defaultMaxListeners
	];
};

// readable
cases.rd_read_option = async () => {
	let n = 0;
	const r = new Readable({ read() {
		this.push(n < 3 ? String(n++) : null);
	} });
	return text(r);
};
cases.rd_read_class = async () => {
	class R extends Readable {
		constructor() {
			super();
			this.n = 0;
		}
		_read(size) {
			this.push(this.n < 3 ? `${this.n++}:${size};` : null);
		}
	}
	return text(new R());
};
cases.rd_backpressure = async () => {
	let made = 0;
	const r = new Readable({ highWaterMark: 4, read() {
		made++;
		this.push("ab");
		if (made > 50) this.push(null);
	} });
	r.once("readable", () => {});
	await wait(10);
	const a = made;
	r.destroy();
	return [a < 6, r.destroyed];
};
cases.rd_push_returns = () => {
	const r = new Readable({ highWaterMark: 3, read() {} });
	return [
		r.push("ab"), r.push("cd"), r.readableLength, r.readableHighWaterMark, r.readableFlowing
	];
};
cases.rd_events = async () => {
	const [l, add] = log();
	const r = new Readable({ read() {} });
	add(r, "end close data readable error pause resume");
	r.push("x");
	r.push(null);
	await wait(10);
	r.read();
	await wait(10);
	return l;
};
cases.rd_events_flow = async () => {
	const [l, add] = log();
	const r = Readable.from(["a", "b"]);
	add(r, "data end close");
	await wait(10);
	return [l, r.readableEnded, r.destroyed, r.closed];
};
cases.rd_read_n = async () => {
	const r = new Readable({ read() {} });
	r.push("hello world");
	r.push(null);
	await wait(1);
	const o = [r.read(5), r.read(1), r.read(20), r.read()];
	return o.map((x) => x && x.toString());
};
cases.rd_encoding = async () => {
	const r = new Readable({ read() {} });
	const b = Buffer.from("aé€😀");
	r.setEncoding("utf8");
	const o = [];
	r.on("data", (c) => o.push(c));
	for (const x of b) r.push(Buffer.from([x]));
	r.push(null);
	await wait(10);
	return [o.join("|"), o.every((x) => typeof x === "string")];
};
cases.rd_unshift = async () => {
	const r = new Readable({ read() {} });
	r.push("bc");
	r.unshift("a");
	r.push(null);
	return text(r.setEncoding("utf8"));
};
cases.rd_object = async () => {
	const r = new Readable({ objectMode: true, read() {} });
	r.push({ a: 1 });
	r.push(0);
	r.push("");
	r.push(null);
	const o = [];
	for await (const x of r) o.push(x);
	return o;
};
cases.rd_from = async () => {
	const o = [];
	for await (const x of Readable.from([1, "two", { three: 3 }])) o.push(x);
	const s = [];
	for await (const x of Readable.from("whole")) s.push(x);
	return [o, s, await text(Readable.from((async function* () {
		yield "p";
		await wait(2);
		yield "q";
	})()))];
};
cases.rd_from_lazy = async () => {
	let n = 0;
	const r = Readable.from((function* () {
		while (n < 3e3) {
			n++;
			yield n;
		}
	})());
	await wait(5);
	const a = n;
	const f = await new Promise((res) => r.once("data", (x) => {
		r.destroy();
		res(x);
	}));
	return [a, f, n < 40];
};
cases.rd_from_error = async () => erra(() => text(Readable.from((function* () {
	yield "a";
	throw Object.assign(new RangeError("gen"), { code: "EGEN" });
})())));
cases.rd_destroy_err = async () => {
	const [l, add] = log();
	const r = new Readable({ read() {} });
	add(r, "error close end data");
	r.destroy(Object.assign(new Error("x"), { code: "EX" }));
	l.push("sync");
	await wait(5);
	return [l, r.destroyed, r.errored?.code];
};
cases.rd_iter_break = async () => {
	const r = Readable.from(["a", "b", "c"]);
	for await (const x of r) break;
	return [r.destroyed];
};
cases.rd_iter_premature = async () => {
	const r = new Readable({ read() {} });
	r.push("a");
	setTimeout(() => r.destroy(), 5);
	return erra(() => text(r));
};
cases.rd_pause_resume = async () => {
	const l = [];
	const r = Readable.from(["1", "2", "3"]);
	r.on("data", (d) => {
		l.push(d);
		if (d === "2") {
			r.pause();
			l.push(r.isPaused());
			setTimeout(() => {
				l.push("r");
				r.resume();
			}, 5);
		}
	});
	await events.once(r, "end");
	return l;
};
cases.rd_after_end = async () => {
	const [l, add] = log();
	const r = new Readable({ read() {} });
	add(r, "error");
	r.push(null);
	r.push("x");
	await wait(5);
	return l;
};
cases.rd_helpers = async () => {
	const r = () => Readable.from([1, 2, 3, 4]);
	return [
		await r().map((x) => x * 2).toArray(), await r().filter((x) => x % 2).toArray(),
		await r().take(2).toArray(), await r().drop(3).toArray(),
		await r().reduce((a, b) => a + b, 0), await r().some((x) => x > 3),
		await r().find((x) => x > 2)
	];
};
cases.rd_static = () => {
	const r = new Readable({ read() {} });
	return [
		stream.isReadable(r), stream.isErrored(r), stream.isDisturbed?.(r),
		stream.getDefaultHighWaterMark?.(false) > 0, stream.getDefaultHighWaterMark?.(true)
	];
};
cases.rd_from_web = async () => {
	const w = new ReadableStream({ start(c) {
		c.enqueue(new Uint8Array([104, 105]));
		c.enqueue(new Uint8Array([33]));
		c.close();
	} });
	const r = Readable.fromWeb(w);
	return [await text(r), r instanceof Readable];
};
cases.rd_from_web_error = async () => {
	let c;
	const w = new ReadableStream({ start(x) {
		c = x;
	} });
	const r = Readable.fromWeb(w);
	setTimeout(() => c.error(new RangeError("web")), 3);
	return erra(() => text(r));
};
cases.rd_to_web = async () => {
	const w = Readable.toWeb(
		Readable.from([Buffer.from("a"), Buffer.from("b")], { objectMode: false })
	);
	return new Response(w).text();
};
cases.rd_wrap = async () => {
	const old = new events();
	old.pause = old.resume = () => {};
	const r = new Readable({ read() {} }).wrap(old);
	setTimeout(() => {
		old.emit("data", Buffer.from("w"));
		old.emit("end");
	});
	return text(r);
};

// writable
cases.wr_serial = async () => {
	const l = [];
	const w = new Writable({ async write(c, e, cb) {
		l.push("<" + c);
		await wait(2);
		l.push(c + ">");
		cb();
	} });
	w.write("a");
	w.write("b");
	w.end("c");
	await events.once(w, "finish");
	return l;
};
cases.wr_returns = async () => {
	const [l, add] = log();
	const w = new Writable({ highWaterMark: 3, write(c, e, cb) {
		setTimeout(cb, 2);
	} });
	add(w, "drain finish close");
	const a = [w.write("ab"), w.write("cd"), w.writableLength, w.writableNeedDrain];
	await wait(20);
	w.end();
	await wait(5);
	return [a, l, w.writableLength];
};
cases.wr_events = async () => {
	const [l, add] = log();
	const w = new Writable({ write(c, e, cb) {
		l.push("w" + c);
		cb();
	}, final(cb) {
		l.push("final");
		setTimeout(cb, 1);
	}, destroy(e, cb) {
		l.push("destroy");
		cb(e);
	} });
	add(w, "finish close error");
	w.end("x", () => l.push("cb"));
	l.push("sync");
	await wait(15);
	return [l, w.writableFinished, w.writableEnded, w.destroyed];
};
cases.wr_error = async () => {
	const [l, add] = log();
	const w = new Writable({ write(c, e, cb) {
		cb(Object.assign(new Error("bad"), { code: "EBAD" }));
	} });
	add(w, "error close finish");
	w.write("x", (e) => l.push("cb " + e?.code));
	await wait(5);
	return [l, w.destroyed];
};
cases.wr_after_end = async () => {
	const [l, add] = log();
	const w = new Writable({ write(c, e, cb) {
		cb();
	} });
	add(w, "error close finish");
	w.end();
	w.write("x", (e) => l.push("cb " + e?.code));
	await wait(5);
	return l;
};
cases.wr_encoding = async () => {
	const l = [];
	const w = new Writable({ decodeStrings: false, write(c, e, cb) {
		l.push([typeof c, e]);
		cb();
	} });
	w.write("a", "latin1");
	w.setDefaultEncoding("hex");
	w.write("ff");
	w.write(Buffer.from("x"));
	await wait(3);
	const m = [];
	const b = new Writable({ write(c, e, cb) {
		m.push([Buffer.isBuffer(c), e, c.length]);
		cb();
	} });
	b.write("ff", "hex");
	return [l, m];
};
cases.wr_writev = async () => {
	const l = [];
	const w = new Writable({ writev(cs, cb) {
		l.push(cs.map((c) => c.chunk.toString()));
		setTimeout(cb, 1);
	} });
	w.cork();
	w.write("a");
	w.write("b");
	w.uncork();
	w.write("c");
	w.write("d");
	w.end();
	await events.once(w, "finish");
	return l;
};
cases.wr_object = async () => {
	const l = [];
	const w = new Writable({ objectMode: true, write(c, e, cb) {
		l.push(c);
		cb();
	} });
	w.write({ a: 1 });
	w.write(5);
	w.end();
	await wait(3);
	return [l, err(() => new Writable().write(5)), err(() => w.write(null))];
};
cases.wr_construct = async () => {
	const l = [];
	const w = new Writable({ construct(cb) {
		l.push("c");
		setTimeout(cb, 2);
	}, write(c, e, cb) {
		l.push("w");
		cb();
	} });
	w.end("x");
	await events.once(w, "finish");
	return l;
};
cases.wr_to_web = async () => {
	const l = [];
	const w = Writable.toWeb(new Writable({ write(c, e, cb) {
		l.push(Buffer.from(c).toString());
		cb();
	} }));
	const x = w.getWriter();
	await x.write(new Uint8Array([65]));
	await x.close();
	return l;
};
cases.wr_state = async () => {
	const w = new Writable({ write(c, e, cb) {
		cb();
	} });
	const a = [w._writableState.finished, w._writableState.errorEmitted, w.writable];
	w.end();
	await wait(3);
	return [a, w._writableState.finished, w._writableState.ended, w.writable];
};

// duplex, transform
cases.tr_basic = async () => {
	const t = new Transform({ transform(c, e, cb) {
		cb(null, String(c).toUpperCase());
	}, flush(cb) {
		this.push("!");
		cb();
	} });
	t.write("a");
	t.end("b");
	return text(t);
};
cases.tr_async_order = async () => {
	const t = new Transform({ transform(c, e, cb) {
		setTimeout(() => cb(null, c), c.length === 3 ? 4 : 1);
	} });
	t.write("aaa");
	t.write("b");
	t.end("c");
	return text(t.setEncoding("utf8"));
};
cases.tr_events = async () => {
	const [l, add] = log();
	const t = new PassThrough();
	add(t, "finish end close prefinish error");
	t.end("x");
	await wait(5);
	const before = [...l];
	t.resume();
	await wait(5);
	return [before, l];
};
cases.tr_error = async () => {
	const t = new Transform({ transform(c, e, cb) {
		cb(new RangeError("t"));
	} });
	const p = text(t);
	t.write("x");
	return erra(p);
};
cases.tr_object = async () => {
	const t = new Transform({ objectMode: true, transform(c, e, cb) {
		this.push(c);
		this.push(c + 1);
		cb();
	} });
	t.write(1);
	t.end(5);
	return t.toArray();
};
cases.tr_old_style = async () => {
	function U(o) {
		if (!(this instanceof U)) return new U(o);
		Transform.call(this, o);
		this.n = 0;
	}
	util.inherits(U, Transform);
	U.prototype._transform = function(c, e, cb) {
		this.n++;
		this.push(c);
		cb();
	};
	const u = U();
	u.end("k");
	return [await text(u), u.n, u instanceof Readable, u instanceof Writable, u instanceof stream];
};
cases.dx_half = async () => {
	const [l, add] = log();
	const d = new Duplex({ allowHalfOpen: false, read() {}, write(c, e, cb) {
		cb();
	} });
	add(d, "end finish close");
	d.push(null);
	d.resume();
	await wait(5);
	return [l, d.writableEnded];
};
cases.dx_from = async () => {
	const d = Duplex.from(async function* (s) {
		for await (const c of s) yield String(c) + ".";
	});
	d.write("a");
	d.end("b");
	return text(d);
};

// pipeline, finished
cases.pp_ok = async () => {
	const l = [];
	await sp.pipeline(Readable.from(["a", "b"]), new Transform({ transform(c, e, cb) {
		cb(null, c + "-");
	} }), new Writable({ write(c, e, cb) {
		l.push(String(c));
		setTimeout(cb, 1);
	} }));
	return l;
};
cases.pp_source_error = async () => {
	const w = new Writable({ write(c, e, cb) {
		cb();
	} });
	const r = await erra(sp.pipeline(Readable.from((function* () {
		yield "a";
		throw Object.assign(new RangeError("src"), { code: "ES" });
	})()), w));
	return [r, w.destroyed];
};
cases.pp_dest_error = async () => {
	const r = Readable.from(["a", "b", "c"]);
	const e = await erra(sp.pipeline(r, new Writable({ write(c, x, cb) {
		cb(Object.assign(new Error("dst"), { code: "ED" }));
	} })));
	return [e, r.destroyed];
};
cases.pp_premature = async () => {
	const r = new Readable({ read() {} });
	r.push("a");
	setTimeout(() => r.destroy(), 3);
	return erra(sp.pipeline(r, new PassThrough().resume()));
};
cases.pp_generators = async () => {
	let o = "";
	await sp.pipeline(async function* () {
		yield "x";
		yield "y";
	}, async function* (s) {
		for await (const c of s) yield c + c;
	}, async (s) => {
		for await (const c of s) o += c;
	});
	return o;
};
cases.pp_signal = async () => {
	const c = new AbortController();
	const r = new Readable({ read() {} });
	setTimeout(() => c.abort(), 3);
	const e = await erra(sp.pipeline(r, new PassThrough(), { signal: c.signal }));
	return [e, r.destroyed];
};
cases.pp_callback = async () => {
	const w = new PassThrough();
	const r = await new Promise((res) => {
		const x = pipeline(
			Readable.from(["q"]), w, (e) => res([e === void 0 || e === null, x === w])
		);
		w.resume();
	});
	return r;
};
cases.pipe_backpressure = async () => {
	let n = 0;
	const r = new Readable({ highWaterMark: 1, read() {
		this.push(n < 20 ? String(n++) : null);
	} });
	const w = new Writable({ highWaterMark: 1, write(c, e, cb) {
		this.cb = cb;
	} });
	r.pipe(w);
	await wait(5);
	const a = n;
	w.destroy();
	r.destroy();
	return a < 6;
};
cases.pipe_end_false = async () => {
	const w = new PassThrough();
	Readable.from(["a"]).pipe(w, { end: false });
	await wait(5);
	return [w.writableEnded, w.read()?.toString()];
};
cases.pipe_unpipe = async () => {
	const l = [];
	const r = new Readable({ read() {} });
	const w = new Writable({ write(c, e, cb) {
		l.push(String(c));
		cb();
	} });
	w.on("pipe", () => l.push("pipe")).on("unpipe", () => l.push("unpipe"));
	r.pipe(w);
	r.push("a");
	await wait(3);
	r.unpipe(w);
	r.push("b");
	await wait(3);
	return [l, r.isPaused(), r.readableFlowing];
};
cases.fin_ok = async () => {
	const w = new Writable({ write(c, e, cb) {
		cb();
	} });
	const p = new Promise((res) => finished(w, (e) => res(e === void 0 || e === null)));
	w.end("a");
	return p;
};
cases.fin_premature = async () => {
	const r = new Readable({ read() {} });
	const p = new Promise((res) => finished(r, (e) => res(e?.code)));
	r.destroy();
	return p;
};
cases.fin_already = async () => {
	const r = Readable.from([]);
	r.resume();
	await wait(5);
	return erra(sp.finished(r));
};
cases.stream_abort_signal = async () => {
	const c = new AbortController();
	const r = stream.addAbortSignal(c.signal, new Readable({ read() {} }));
	setTimeout(() => c.abort(), 2);
	return erra(() => text(r));
};
cases.stream_consumers = async () => {
	const c = require("stream/consumers");
	return [
		await c.text(Readable.from(["a", "b"])), await c.json(Readable.from(['{"a":', "1}"])),
		(await c.buffer(Readable.from([Buffer.from("zz")]))).length
	];
};
cases.stream_module = () => [
	typeof stream, stream.Stream === stream, typeof stream.compose, typeof stream.promises.pipeline,
	new Readable({ read() {} }) instanceof events, new PassThrough() instanceof stream.Duplex
].join();

// http client
cases.http_json = async () => {
	const r = await get("/json");
	return [r.status, r.message, r.body, r.headers["content-type"], r.m.complete, r.m.httpVersion];
};
cases.http_headers = async () => {
	const r = await get(
		"/echo",
		{ method: "POST", body: "hey", headers: { "X-Test": "v", "Content-Type": "text/x" } }
	);
	return [
		JSON.parse(r.body), r.headers["x-two"],
		r.raw.filter((_, i) => /^x-/i.test(r.raw[i - i % 2]))
	];
};
cases.http_redirect = async () => {
	const r = await get("/redirect");
	return [r.status, r.headers.location];
};
cases.http_gzip = async () => {
	const r = await new Promise((res) => http.get(BASE + "/gzip", async (m) => {
		const b = [];
		for await (const c of m) b.push(c);
		res([m.headers["content-encoding"], zlib.gunzipSync(Buffer.concat(b)).toString()]);
	}));
	return r;
};
cases.http_404 = async () => {
	const r = await get("/nowhere");
	return [r.status, r.message, r.body];
};
cases.http_head = async () => {
	const r = await get("/json", { method: "HEAD" });
	return [r.status, r.body, r.headers["content-length"]];
};
cases.http_204 = async () => {
	const r = await get("/status/204");
	return [r.status, r.body];
};
cases.http_pieces = async () => {
	const t = [];
	await new Promise((res) => http.get(BASE + "/chunks", (m) => {
		m.setEncoding("utf8");
		m.on("data", (c) => t.push(c));
		m.on("end", res);
	}));
	return [t.length > 1, t.join("")];
};
cases.http_sse = async () => {
	const l = [];
	await new Promise((res) => {
		const r = http.get(BASE + "/sse", (m) => m.on("data", (c) => {
			l.push(String(c).split("\n")[0]);
			if (l.length === 2) {
				r.destroy();
				res();
			}
		}).on("error", () => {}));
		r.on("error", () => {});
	});
	return l;
};
cases.http_refused = async () => new Promise(
	(res) => http.get("http://127.0.0.1:1/", () => res("answer")).on(
		"error", (e) => res([e.code, e.syscall, e.address, e.port, e.message])
	)
);
cases.http_timeout = async () => {
	const [l, add] = log();
	const r = http.get(BASE + "/slow?ms=400", { timeout: 40 });
	add(r, "timeout error close response abort");
	r.on("timeout", () => r.destroy());
	await wait(150);
	return l;
};
cases.http_set_timeout = async () => {
	const [l, add] = log();
	const r = http.get(BASE + "/slow?ms=300");
	add(r, "error close");
	r.setTimeout(30, () => {
		l.push("t");
		r.destroy(new RangeError("mine"));
	});
	await wait(120);
	return l;
};
cases.http_abort = async () => {
	const [l, add] = log();
	const r = http.get(BASE + "/slow?ms=300");
	add(r, "error close abort response");
	setTimeout(() => r.abort(), 10);
	await wait(60);
	return [l, r.aborted, r.destroyed];
};
cases.http_abort_body = async () => {
	const [l, add] = log();
	const r = http.get(BASE + "/sse", (m) => {
		add(m, "aborted error close end");
		m.once("data", () => r.destroy());
	});
	add(r, "error");
	r.on("close", () => l.push("rclose"));
	await wait(400);
	return l.sort();
};
cases.http_signal = async () => {
	const c = new AbortController();
	const [l, add] = log();
	const r = http.get(BASE + "/slow?ms=300", { signal: c.signal });
	add(r, "close");
	const p = new Promise((res) => r.on("error", (e2) => res([e2.name, e2.code])));
	setTimeout(() => c.abort(), 5);
	const e = await p;
	await wait(5);
	return [e, l];
};
cases.http_events = async () => {
	const [l, add] = log();
	const r = http.request(BASE + "/json", { method: "GET" });
	add(r, "socket finish response close error");
	r.end();
	r.on("response", (m) => add(m, "end").push("m") && m.resume());
	await wait(80);
	return l;
};
cases.http_write = async () => {
	const r = await new Promise((res) => {
		const q = http.request(
			BASE + "/echo", { method: "PUT", headers: { "content-length": 6 } },
			(m) => text(m).then(res)
		);
		q.write("abc");
		q.write(Buffer.from("def"));
		q.end();
	});
	return JSON.parse(r);
};
cases.http_pipe_into = async () => {
	const r = await new Promise((res) => {
		const q = http.request(
			BASE + "/echo", { method: "POST", headers: { "content-length": 4 } },
			(m) => text(m).then(res)
		);
		Readable.from([Buffer.from("pi"), Buffer.from("pe")]).pipe(q);
	});
	return JSON.parse(r).body;
};
cases.http_options_object = async () => {
	const u = new URL(BASE);
	return new Promise((res) => http.request(
		{
			hostname: u.hostname, port: u.port, path: "/echo?x=1", method: "DELETE",
			headers: { "x-test": "o" }
		},
		(m) => text(m).then((t) => res(JSON.parse(t)))
	).end());
};
cases.http_url_options = async () => {
	const u = url.parse(BASE + "/json?q=1");
	return new Promise((res) => http.get(u, (m) => text(m).then((t) => res([m.statusCode, t]))));
};
cases.http_req_fields = () => {
	const r = http.request(BASE + "/json?a=b", { method: "POST", headers: { "X-A": "1" } });
	r.on("error", () => {});
	const o = [
		r.method, r.path, r.host, r.protocol, r.getHeader("x-a"), r.hasHeader("X-A"),
		r.getHeaderNames(), r.headersSent, r.writableEnded
	];
	r.destroy();
	return o;
};
cases.http_upgrade = async () => {
	const u = new URL(BASE);
	return new Promise((res) => {
		const q = http.request({
			host: u.hostname, port: u.port, path: "/upgrade",
			headers: { Connection: "Upgrade", Upgrade: "echo" }
		});
		q.on("error", (e) => res("error " + e.code));
		q.on("response", (m) => res("response " + m.statusCode));
		q.on("upgrade", (m, s, head) => {
			let got = String(head);
			s.on("data", (c) => {
				got += c;
				if (got.length >= 9) {
					s.end();
				}
			});
			s.on("close", () => res([m.statusCode, m.headers.upgrade, got]));
			s.write("ping");
		});
		q.end();
	});
};
cases.http_upgrade_refused = async () => {
	const u = new URL(BASE);
	return new Promise((res) => {
		const q = http.request({
			host: u.hostname, port: u.port, path: "/json",
			headers: { Connection: "Upgrade", Upgrade: "websocket" }
		});
		q.on("error", (e) => res("error " + e.code));
		q.on("upgrade", () => res("upgraded"));
		q.on("response", (m) => text(m).then((t) => res([m.statusCode, t])));
		q.end();
	});
};
cases.http_agent = () => {
	const a = new http.Agent({ keepAlive: true, maxSockets: 3 });
	return [
		a.keepAlive, a.maxSockets, a.maxFreeSockets, typeof a.destroy, a.protocol, a.defaultPort,
		http.globalAgent instanceof http.Agent, require("https").globalAgent?.protocol
	];
};

// http server
cases.srv_roundtrip = async () => {
	const s = http.createServer(async (q, r2) => {
		const b = await text(q);
		r2.setHeader("X-Q", q.headers["x-q"] ?? "none");
		r2.writeHead(201, { "Content-Type": "text/plain" });
		r2.end(`${q.method} ${q.url} ${b}`);
	});
	await new Promise((r2) => s.listen(0, "127.0.0.1", r2));
	const { port } = s.address();
	const r = await new Promise((res) => http.request(
		{ port, host: "127.0.0.1", path: "/p?x", method: "POST", headers: { "x-q": "1" } },
		async (m) => res([m.statusCode, m.headers["x-q"], await text(m)])
	).end("body"));
	await new Promise((r2) => s.close(r2));
	return r;
};
cases.srv_stream = async () => {
	const s = http.createServer((q, r2) => {
		r2.write("a");
		setTimeout(() => {
			r2.write("b");
			r2.end("c");
		}, 10);
	});
	await new Promise((r2) => s.listen(0, "127.0.0.1", r2));
	const r = await new Promise((res) => http.get(
		{ port: s.address().port, host: "127.0.0.1" },
		async (m) => res([m.headers["transfer-encoding"], await text(m)])
	));
	s.close();
	return r;
};
cases.srv_pipe = async () => {
	const s = http.createServer(
		(q, r2) => Readable.from([Buffer.from("x"), Buffer.from("y")]).pipe(r2)
	);
	await new Promise((r2) => s.listen(0, "127.0.0.1", r2));
	const r = await new Promise((res) => http.get(
		{ port: s.address().port, host: "127.0.0.1" }, async (m) => res(await text(m))
	));
	s.close();
	return r;
};
cases.srv_client_gone = async () => {
	const l = [];
	const s = http.createServer((q2, r) => {
		r.write("a");
		r.on("close", () => l.push("res close", r.writableFinished));
		q2.on("close", () => l.push("req close"));
	});
	await new Promise((r) => s.listen(0, "127.0.0.1", r));
	const q = http.get({ port: s.address().port, host: "127.0.0.1" }, (m) => {
		m.on("error", () => {});
		m.once("data", () => q.destroy());
	});
	q.on("error", () => {});
	await wait(400);
	s.close();
	return l;
};
cases.srv_header_api = async () => {
	const o = [];
	const s = http.createServer((q, r2) => {
		r2.setHeader("Set-Cookie", ["a=1", "b=2"]);
		r2.appendHeader?.("X-M", "1");
		o.push(r2.getHeaderNames(), r2.hasHeader("x-m"), r2.headersSent, r2.writableEnded);
		r2.end();
		o.push(r2.headersSent, r2.writableEnded, err(() => r2.setHeader("a", "b")));
	});
	await new Promise((r2) => s.listen(0, "127.0.0.1", r2));
	const r = await new Promise((res) => http.get(
		{ port: s.address().port, host: "127.0.0.1" },
		(m) => (
			m.resume(), res([m.statusMessage, m.headers["set-cookie"], m.headers["content-length"]])
		)
	));
	s.close();
	return [o, r];
};
cases.srv_in_use = async () => {
	const a = http.createServer();
	await new Promise((r) => a.listen(0, "127.0.0.1", r));
	const b = http.createServer();
	const e = await new Promise((r) => {
		b.on("error", r);
		b.listen(a.address().port, "127.0.0.1");
	});
	a.close();
	return [e.code, e.syscall, e.address, e.port === void 0];
};

// net
cases.net_echo = async () => {
	const s = net.createServer((c2) => c2.pipe(c2));
	await new Promise((r) => s.listen(0, "127.0.0.1", r));
	const [l, add] = log();
	const c = net.connect(s.address().port, "127.0.0.1");
	add(c, "connect ready end finish close error");
	let t = "";
	c.setEncoding("utf8");
	c.on("data", (d) => t += d);
	c.write("one ");
	c.end("two");
	await events.once(c, "close");
	s.close();
	return [t, l, c.destroyed, c.bytesWritten, c.bytesRead];
};
cases.net_refused = async () => new Promise((res) => net.connect(1, "127.0.0.1").on(
	"error", (e) => res([e.code, e.syscall, e.address, e.port, e.message])
));
cases.net_timeout = async () => {
	const s = net.createServer(() => {});
	await new Promise((r) => s.listen(0, "127.0.0.1", r));
	const c = net.connect(s.address().port, "127.0.0.1");
	const l = [];
	c.setTimeout(30, () => {
		l.push("timeout", c.destroyed);
		c.destroy();
	});
	c.on("close", () => l.push("close"));
	await wait(100);
	s.close();
	return l;
};
cases.net_fields = async () => {
	const s = net.createServer(() => {});
	await new Promise((r) => s.listen(0, "127.0.0.1", r));
	const c = net.connect(s.address().port, "127.0.0.1");
	const a = [c.connecting, c.readyState, c.pending];
	await events.once(c, "connect");
	const b = [
		c.connecting, c.readyState, c.pending, c.remoteAddress, c.remoteFamily,
		c.remotePort === s.address().port, typeof c.address().port
	];
	c.destroy();
	s.close();
	return [a, b];
};
cases.net_destroy_err = async () => {
	const s = net.createServer(() => {});
	await new Promise((r) => s.listen(0, "127.0.0.1", r));
	const [l, add] = log();
	const c = net.connect(s.address().port, "127.0.0.1");
	add(c, "error close");
	await events.once(c, "connect");
	c.destroy(Object.assign(new Error("q"), { code: "EQ" }));
	await wait(10);
	s.close();
	return l;
};

// Buffer
cases.buf_from = () => [
	Buffer.from("héllo").toString("hex"), Buffer.from("aGk", "base64").toString(),
	Buffer.from("_-8", "base64url").toString("hex"), Buffer.from("zz", "hex").length,
	Buffer.from("abc", "hex").toString("hex"), Buffer.from([256, -1, 1.7]).toString("hex"),
	Buffer.from(new Uint16Array([1, 2])).length,
	Buffer.from({ type: "Buffer", data: [1, 2] }).length, err(() => Buffer.from(5)),
	err(() => Buffer.from(null))
];
cases.buf_strings = () => {
	const b = Buffer.from([97, 255, 233, 0, 122]);
	return ["utf8", "latin1", "ascii", "hex", "base64", "base64url", "ucs2"].map((e) => {
		const s = b.toString(e);
		return [...s].map((c) => c.codePointAt(0)).join();
	}).concat(b.toString("utf8", 0, 1), Buffer.from("ab", "utf16le").toString("hex"));
};
cases.buf_ints = () => {
	const b = Buffer.alloc(16);
	const o = [
		b.writeUInt32BE(3735928559, 0), b.writeInt16LE(-2, 4), b.writeUIntBE(1193046, 6, 3),
		b.writeIntLE(-5, 9, 3), b.writeUInt8(7, 12)
	];
	return [
		o, b.toString("hex"), b.readUInt32BE(0), b.readInt16LE(4), b.readUIntBE(6, 3),
		b.readIntLE(9, 3), b.readUint8(12), err(() => b.readUInt32LE(14)),
		err(() => b.writeUInt8(300, 0))
	];
};
cases.buf_floats = () => {
	const b = Buffer.alloc(16);
	b.writeDoubleBE(1.5, 0);
	b.writeFloatLE(-2.25, 8);
	return [b.toString("hex"), b.readDoubleBE(0), b.readFloatLE(8)];
};
cases.buf_bigint = () => {
	const b = Buffer.alloc(16);
	b.writeBigUInt64BE(1234567890123456789n, 0);
	b.writeBigInt64LE(-5n, 8);
	return [b.toString("hex"), String(b.readBigUInt64BE(0)), String(b.readBigInt64LE(8))];
};
cases.buf_search = () => {
	const b = Buffer.from("this is a buffer");
	return [
		b.indexOf("is"), b.lastIndexOf("is"), b.indexOf(Buffer.from("a b")), b.indexOf(97),
		b.includes("buf"), b.indexOf("zz"), b.indexOf("is", 3), b.indexOf("")
	];
};
cases.buf_cmp = () => {
	const a = Buffer.from("a"), b = Buffer.from("b");
	return [
		a.equals(Buffer.from("a")), a.compare(b), Buffer.compare(b, a),
		[b, a].sort(Buffer.compare).map(String), err(() => a.equals("a"))
	];
};
cases.buf_slice = () => {
	const b = Buffer.from("hello");
	const s = b.slice(1, 3);
	s[0] = 65;
	const t = b.subarray(-2);
	return [b.toString(), t.toString(), s instanceof Buffer, b.slice(-3, -1).toString()];
};
cases.buf_fill = () => [
	Buffer.alloc(5, "ab").toString(), Buffer.alloc(3).fill(65).toString(),
	Buffer.alloc(4).fill("6162", "hex").toString(), Buffer.alloc(5, "x").fill("y", 1, 3).toString(),
	Buffer.allocUnsafe(3).length
];
cases.buf_copy_write = () => {
	const a = Buffer.from("abcdef"), b = Buffer.alloc(4, "-");
	const n = a.copy(b, 1, 2, 5);
	const w = Buffer.alloc(5);
	return [
		n, b.toString(), w.write("€€"), w.write("hi", 3), w.write("ffee", 0, "hex"),
		w.toString("hex")
	];
};
cases.buf_concat = () => [
	Buffer.concat([Buffer.from("ab"), new Uint8Array([99])]).toString(),
	Buffer.concat([Buffer.from("abc")], 2).toString(),
	Buffer.concat([Buffer.from("a")], 3).toString("hex"), Buffer.byteLength("é€"),
	Buffer.byteLength("aGk=", "base64"), Buffer.isBuffer(new Uint8Array(1)),
	Buffer.isEncoding("UTF-8"), Buffer.isEncoding("nope")
];
cases.buf_misc = () => [
	JSON.stringify(Buffer.from("a")), util.inspect(Buffer.from("ab")),
	Buffer.from("abcd").swap16().toString(), Buffer.from("abcd").swap32().toString(),
	Buffer.from("abcdefgh").swap64().toString(), Buffer.of(1, 2).length,
	[...Buffer.from("ab").entries()], Buffer.from("abc").at(-1), Buffer.poolSize
];
cases.buf_module = () => {
	const m = require("buffer");
	return [
		typeof m.Blob, typeof m.File, typeof m.atob, m.constants?.MAX_LENGTH > 1e6,
		typeof m.transcode, m.kMaxLength > 1e6, typeof m.isUtf8, m.isUtf8?.(Buffer.from([255])),
		typeof m.SlowBuffer === "undefined" || true
	];
};

// util
cases.ut_format = () => [
	util.format("%s %d %i %f %j %o %O %%", "a", "42", 4.9, "1.5", { a: 1 }, [1], { b: 2 }),
	util.format("x", 1, { a: 1 }), util.format("%s", null, void 0, "z"), util.format(1, 2),
	util.format("%s", { a: 1 }), util.format("%c styled", "css"), util.format("%s", 5n, Symbol("q"))
];
cases.ut_inspect = () => [
	util.inspect({ a: 1, b: "x", c: [1, 2, { d: null }], e: void 0 }),
	util.inspect(new Map([["a", { b: 1 }]])), util.inspect(new Set([1, "2"])),
	util.inspect([1, , 3]), util.inspect(new Date(0)), util.inspect(/a/g), util.inspect(() => {}),
	util.inspect(class A {}), util.inspect(Symbol("s")), util.inspect("it's"), util.inspect(-0),
	util.inspect(10n), util.inspect(null)
];
cases.ut_inspect_deep = () => {
	class P {
		constructor() {
			this.x = 1;
		}
	}
	const c = { n: 1 };
	c.self = c;
	return [util.inspect(new P()), util.inspect(c), util.inspect({ a: { b: { c: { d: 1 } } } }), util.inspect(
		{ a: { b: { c: { d: 1 } } } }, { depth: 0 }
	), util.inspect(
		{ a: { b: { c: { d: 1 } } } }, false, null
	), util.inspect(Object.create(null)), util.inspect(
		{ [Symbol("k")]: 1, "a-b": 2 }
	), util.inspect({ get a() {
		return 1;
	}, set b(v) {} })];
};
cases.ut_inspect_long = () => [
	util.inspect(Array.from({ length: 120 }, (_, i) => i)).split("\n").length,
	util.inspect({
		aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa: 1, bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb: 2,
		cccccccccccccccccccccccccc: 3
	}),
	util.inspect(new Uint8Array(3)), util.inspect("a".repeat(5)), util.inspect({ s: "line\nbreak" })
];
cases.ut_custom = () => {
	const o = { [util.inspect.custom]: (d, op, i) => "custom " + typeof d + typeof op.depth };
	return [util.inspect(o), util.format("%s|%O", o, o)];
};
cases.ut_promisify = async () => {
	const f = util.promisify((a, cb) => cb(null, a + 1));
	const g2 = util.promisify((cb) => cb(new RangeError("p")));
	const c = util.callbackify(async (x) => x * 2);
	const cv = await new Promise((r) => c(4, (e, v) => r([e, v])));
	return [
		await f(1), await erra(g2), cv,
		util.promisify(setTimeout) === timersP.setTimeout || await util.promisify(setTimeout)(1, "v") === "v",
		util.promisify(f) === f || typeof util.promisify.custom
	];
};
cases.ut_types = () => [
	util.types.isPromise(Promise.resolve()), util.types.isRegExp(/a/),
	util.types.isDate(new Date()), util.types.isMap(new Map()),
	util.types.isUint8Array(Buffer.alloc(1)), util.types.isArrayBuffer(new ArrayBuffer(1)),
	util.types.isAsyncFunction(async () => {}), util.types.isGeneratorFunction(function* () {}),
	util.types.isNativeError(new TypeError()), util.isArray?.([]),
	util.types.isTypedArray(new Float32Array(1)), util.types.isBoxedPrimitive(Object(1))
];
cases.ut_deep = () => [
	util.isDeepStrictEqual({ a: [1, { b: 2 }] }, { a: [1, { b: 2 }] }),
	util.isDeepStrictEqual([1], ["1"]),
	util.isDeepStrictEqual(new Map([[1, { a: 1 }]]), new Map([[1, { a: 1 }]])),
	util.isDeepStrictEqual(new Set([1, 2]), new Set([2, 1])), util.isDeepStrictEqual(NaN, NaN),
	util.isDeepStrictEqual(0, -0), util.isDeepStrictEqual(new Date(1), new Date(2)),
	util.isDeepStrictEqual({ a: void 0 }, {})
];
cases.ut_misc = () => [
	util.stripVTControlCharacters("\x1B[31mred\x1B[0m"), util.toUSVString?.("a\uD800"),
	typeof util.debuglog("x"), util.deprecate((a) => a + 1, "old")(1),
	util.parseArgs({
		args: ["-f", "--bar", "b", "pos"],
		options: { f: { type: "boolean", short: "f" }, bar: { type: "string" } },
		allowPositionals: true
	}).values.bar
];

// path, url, querystring
cases.pa_all = () => {
	const w = path.win32, p = path.posix;
	return [
		w.join("C:\\a", "..", "b", "c.txt"), w.normalize("C:/a//b/../c/"),
		w.basename("C:\\x\\y.html", ".html"), w.extname("a.b.c"), w.dirname("C:\\a\\b"),
		w.isAbsolute("\\a"), w.parse("C:\\d\\f.txt"), w.format({ dir: "C:\\q", base: "z" }),
		w.relative("C:\\a\\b", "C:\\a\\c\\d"), w.resolve("C:\\a", "..\\b"),
		p.join("/a", "../b", "./c/"), p.relative("/a/b", "/a/c"), p.normalize("a//b/../../.."),
		p.parse("/x/y.tar.gz"), p.extname(".bashrc"), p.basename("/a/b/"),
		w.toNamespacedPath("C:\\a"), p.resolve("/a", "b", "../c"),
		w.sep + w.delimiter + p.sep + p.delimiter
	];
};
cases.pa_glob = () => [path.matchesGlob?.("a/b.js", "a/*.js")];
cases.url_legacy = () => {
	const u = url.parse("http://user:pa%20ss@host.com:8080/p/a/t/h?query=string&a=1#hash", true);
	return [
		{ ...u, query: { ...u.query } }, url.parse("/a?b=c").pathname,
		url.parse("mailto:a@b.c").href,
		url.format({ protocol: "http", host: "a.b", pathname: "/x", query: { q: "1 2" } }),
		url.resolve("http://a.com/b/c", "../d"), url.resolve("/one/two/three", "four")
	];
};
cases.url_files = () => [
	url.fileURLToPath("file:///C:/a%20b/c.txt", { windows: true }),
	url.pathToFileURL("C:\\a b\\#c.txt", { windows: true }).href,
	err(() => url.fileURLToPath("http://x/")),
	url.urlToHttpOptions?.(new URL("http://a:b@c.d:1/e?f#g")).path, url.domainToASCII("español.com")
];
cases.qs_all = () => [
	qs.parse("a=1&b=2&a=3&c=%20x+y&d"),
	qs.stringify({ a: [1, 2], b: "x y", c: "", d: null, e: true }), qs.escape("a b&ü"),
	qs.unescape("a%20b"), qs.parse("a:1;b:2", ";", ":"), qs.stringify({ a: 1, b: 2 }, ";", ":")
];

// crypto
cases.cr_hash = () => ["md5", "sha1", "sha256", "sha384", "sha512"].map(
	(a) => crypto.createHash(a).update("héy").digest("hex").slice(0, 16)
).concat(crypto.createHash("sha256").update("a").copy().update("b").digest("base64").slice(0, 10), crypto.hash?.("sha1", "x") ?? "", err(
	() => crypto.createHash("nope")
), err(() => {
	const h = crypto.createHash("md5");
	h.digest();
	h.digest();
}));
cases.cr_hmac = () => [
	crypto.createHmac("sha256", "k").update("d").digest("hex"),
	crypto.createHmac("sha1", Buffer.from("k")).update("d").digest("base64"),
	crypto.createHash("sha256").update("ff", "hex").digest("base64url")
];
cases.cr_random = () => [
	crypto.randomBytes(8).length, Buffer.isBuffer(crypto.randomBytes(1)),
	/^[0-9a-f-]{36}$/.test(crypto.randomUUID()), crypto.randomInt(5) < 5, crypto.randomInt(3, 4),
	crypto.timingSafeEqual(Buffer.from("a"), Buffer.from("a")),
	err(() => crypto.timingSafeEqual(Buffer.from("a"), Buffer.from("ab"))),
	crypto.randomFillSync(Buffer.alloc(4)).length, crypto.getHashes?.().includes("sha256")
];
cases.cr_stream = async () => {
	const h = crypto.createHash("sha1");
	await sp.pipeline(Readable.from([Buffer.from("a"), Buffer.from("b")]), h);
	return h.digest("hex");
};
cases.cr_kdf = async () => [
	crypto.pbkdf2Sync("p", "s", 1e3, 16, "sha256").toString("hex"),
	Buffer.from(crypto.hkdfSync("sha256", "k", "s", "i", 16)).toString("hex")
];

// zlib
cases.zl_sync = () => {
	const d = "abc".repeat(100);
	return [
		zlib.gunzipSync(zlib.gzipSync(d)).toString() === d,
		zlib.inflateSync(zlib.deflateSync(d)).toString() === d,
		zlib.inflateRawSync(zlib.deflateRawSync(d)).toString() === d,
		zlib.unzipSync(zlib.gzipSync("q")).toString(),
		err(() => zlib.gunzipSync(Buffer.from("nope"))),
		err(() => zlib.inflateSync(zlib.deflateSync(d).subarray(0, 10))),
		zlib.gzipSync(d).length < 60
	];
};
cases.zl_stream = async () => {
	const l = [];
	await sp.pipeline(Readable.from(
		[Buffer.from("he"), Buffer.from("llo")]
	), zlib.createGzip(), zlib.createGunzip(), new Writable({ write(c, e, cb) {
		l.push(c);
		cb();
	} }));
	return Buffer.concat(l).toString();
};
cases.zl_stream_error = async () => erra(sp.pipeline(
	Readable.from([Buffer.from("not gzip")]), zlib.createGunzip(), new PassThrough().resume()
));
cases.zl_async = async () => {
	const z = util.promisify(zlib.gzip), u = util.promisify(zlib.gunzip);
	return [(await u(await z("x"))).toString(), await erra(u(Buffer.from("bad")))];
};
cases.zl_crc = () => [
	zlib.crc32?.("hello"),
	zlib.crc32?.(Buffer.from("lo"), zlib.crc32("hel")) === zlib.crc32?.("hello"), zlib.codes?.Z_OK,
	zlib.constants.Z_BEST_SPEED
];
cases.zl_brotli = () => zlib.brotliDecompressSync(Buffer.from("CwKAaGVsbG8D", "base64")).toString();

// timers, process
cases.pr_order = async () => {
	const l = [];
	setImmediate(() => l.push("imm"));
	setTimeout(() => l.push("t0"), 0);
	Promise.resolve().then(() => l.push("micro"));
	process.nextTick((a, b) => l.push("tick" + a + b), 1, 2);
	l.push("sync");
	await wait(20);
	return [l[0], l.slice(1, 3).sort(), l.length];
};
cases.pr_timers_promises = async () => {
	const c = new AbortController();
	const p = timersP.setTimeout(1e3, 1, { signal: c.signal });
	p.catch(() => {});
	c.abort();
	const l = [];
	for await (const v of timersP.setInterval(2, "i")) {
		l.push(v);
		if (l.length === 2) break;
	}
	return [await timersP.setTimeout(1, "v"), await erra(p), await timersP.setImmediate("im"), l];
};
cases.pr_timer_object = () => {
	const t = setTimeout(() => {}, 1e3);
	const o = [
		typeof t.ref, typeof t.unref, t.hasRef(), t.unref() === t, t.hasRef(), typeof t.refresh,
		typeof t[Symbol.toPrimitive]
	];
	clearTimeout(t);
	return o;
};
cases.pr_process = () => [
	typeof process.pid, typeof process.uptime(), process.hrtime().length,
	typeof process.hrtime.bigint(), typeof process.memoryUsage().heapUsed, process.version[0],
	typeof process.versions.node, typeof process.platform, process.arch.length > 1,
	typeof process.cwd(), Array.isArray(process.argv), process.exitCode ?? null,
	typeof process.stdout.write, typeof process.emitWarning, typeof process.cpuUsage,
	typeof process.title, typeof process.release
];

// fs
cases.fs_basic = async () => {
	const d = path.join(process.cwd(), "cfn-basic");
	fs.rmSync(d, { recursive: true, force: true });
	fs.mkdirSync(path.join(d, "a/b"), { recursive: true });
	fs.writeFileSync(path.join(d, "f.txt"), "one");
	fs.appendFileSync(path.join(d, "f.txt"), " two");
	const o = [
		fs.readFileSync(path.join(d, "f.txt"), "utf8"), fs.existsSync(path.join(d, "zz")),
		fs.readdirSync(d).sort(),
		fs.readdirSync(d, { withFileTypes: true }).map(
			(e) => [e.name, e.isDirectory(), e.isFile()]
		).sort(),
		fs.statSync(path.join(d, "f.txt")).size, fs.statSync(d).isDirectory(),
		fs.statSync(path.join(d, "no"), { throwIfNoEntry: false })
	];
	fs.renameSync(path.join(d, "f.txt"), path.join(d, "a", "g.txt"));
	fs.copyFileSync(path.join(d, "a/g.txt"), path.join(d, "h.txt"));
	o.push(fs.readdirSync(d, { recursive: true }).map((x) => x.replaceAll("\\", "/")).sort());
	fs.rmSync(d, { recursive: true });
	o.push(fs.existsSync(d));
	return o;
};
cases.fs_errors = async () => {
	const d = process.cwd();
	const e = (f) => {
		try {
			f();
			return "ok";
		} catch (x) {
			return [x.code, x.syscall, x.errno < 0, x.message.split(",")[0]];
		}
	};
	return [
		e(() => fs.readFileSync(path.join(d, "missing.txt"))),
		e(() => fs.readdirSync(path.join(d, "missing"))),
		e(() => fs.unlinkSync(path.join(d, "missing.txt"))), e(() => fs.mkdirSync(d)),
		e(() => fs.accessSync(path.join(d, "missing.txt"))),
		await erra(fs.promises.stat(path.join(d, "missing.txt"))),
		await new Promise((r) => fs.readFile(path.join(d, "missing.txt"), (x) => r(x.code)))
	];
};
cases.fs_streams = async () => {
	const f = path.join(process.cwd(), "cfn-stream.bin");
	const w = fs.createWriteStream(f);
	const [l, add] = log();
	add(w, "open ready finish close");
	w.write("abc");
	w.end("def");
	await events.once(w, "close");
	const [m, add2] = log();
	const r = fs.createReadStream(f, { start: 1, end: 4, encoding: "utf8" });
	add2(r, "open ready end close");
	let t = "";
	for await (const c of r) t += c;
	await wait(5);
	const pieces = [];
	for await (const c of fs.createReadStream(f, { highWaterMark: 2 })) pieces.push(c.length);
	fs.unlinkSync(f);
	return [l, w.bytesWritten, t, m, r.bytesRead, pieces];
};
cases.fs_stream_missing = async () => {
	const [l, add] = log();
	const r = fs.createReadStream(path.join(process.cwd(), "nope.bin"));
	add(r, "open error close");
	await wait(20);
	return [
		l,
		await erra(sp.pipeline(
			fs.createReadStream(path.join(process.cwd(), "nope.bin")), new PassThrough().resume()
		))
	];
};
cases.fs_promises = async () => {
	const f = path.join(process.cwd(), "cfn-p.json");
	const p = fs.promises;
	await p.writeFile(f, JSON.stringify({ a: 1 }));
	const o = [JSON.parse(await p.readFile(f, "utf8")), (await p.stat(f)).isFile()];
	const h = await p.open(f, "r+");
	const b = Buffer.alloc(3);
	const r = await h.read(b, 0, 3, 1);
	o.push(r.bytesRead, b.toString());
	await h.write("Z", 0);
	await h.close();
	o.push((await p.readFile(f)).toString());
	await p.appendFile(f, "!");
	await p.truncate?.(f, 2);
	o.push(await p.readFile(f, { encoding: "utf8" }));
	await p.rm(f);
	o.push(await erra(p.access(f)));
	return o;
};
cases.fs_fd = () => {
	const f = path.join(process.cwd(), "cfn-fd.bin");
	const h = fs.openSync(f, "w+");
	const o = [
		fs.writeSync(h, "hello"), fs.writeSync(h, Buffer.from("XY"), 0, 2, 1), fs.fstatSync(h).size
	];
	const b = Buffer.alloc(5);
	o.push(fs.readSync(h, b, 0, 5, 0), b.toString());
	fs.closeSync(h);
	o.push(err(() => fs.openSync(path.join(process.cwd(), "none.bin"), "r")));
	fs.unlinkSync(f);
	return o;
};
cases.fs_flags = () => {
	const f = path.join(process.cwd(), "cfn-fl.txt");
	fs.writeFileSync(f, "a");
	const o = [err(() => fs.writeFileSync(f, "b", { flag: "wx" }))];
	fs.writeFileSync(f, "b", { flag: "a" });
	o.push(fs.readFileSync(f, "utf8"));
	fs.unlinkSync(f);
	return o;
};

// others
cases.sd_all = () => {
	const d = new StringDecoder("utf8");
	const b = Buffer.from("€");
	const h = new StringDecoder("base64");
	const u = new StringDecoder("utf16le");
	return [
		d.write(b.subarray(0, 1)), d.write(b.subarray(1)), d.end(b.subarray(0, 2)),
		h.write(Buffer.from("ab")) + "|" + h.end(Buffer.from("c")),
		u.write(Buffer.from([65])) + "|" + u.write(Buffer.from([0, 66])) + "|" + u.end()
	];
};
cases.as_all = async () => [err(() => assert.strictEqual(1, 2)), err(
	() => assert.deepStrictEqual({ a: 1 }, { a: 1 })
), err(
	() => assert.deepStrictEqual([1], [2])
), err(() => assert(0)), err(() => assert.throws(() => {
	throw new TypeError("x");
}, TypeError)), err(() => assert.throws(() => {})), await erra(assert.rejects(async () => {
	throw new Error("q");
}, /q/)), err(() => assert.match("abc", /z/)), err(
	() => assert.notStrictEqual(1, 1)
), err(() => assert.ifError(null)), err(() => assert.equal(1, "1"))];
cases.as_message = () => {
	try {
		assert.strictEqual(1, 2, "mine");
	} catch (e) {
		return [e.message, e.actual, e.expected, e.operator, e.generatedMessage];
	}
};
cases.os_all = () => [
	typeof os.EOL, typeof os.hostname(), typeof os.cpus().length, typeof os.platform(),
	typeof os.type(), typeof os.release(), typeof os.totalmem(), typeof os.tmpdir(),
	os.endianness(), typeof os.networkInterfaces(), os.constants.signals.SIGTERM,
	typeof os.uptime(), typeof os.arch(), typeof os.userInfo().username, os.loadavg().length,
	typeof os.version?.(), typeof os.availableParallelism?.()
];
cases.cp_exports = () => [
	"spawn", "exec", "execFile", "fork", "spawnSync", "execSync", "execFileSync"
].map((k) => typeof childp[k]);
cases.mod_list = () => require("module").builtinModules.includes("fs") && [
	"module", "vm", "tty", "readline", "dns", "tls", "async_hooks", "perf_hooks", "worker_threads",
	"v8", "constants", "punycode", "timers", "console", "sys"
].map((m) => {
	try {
		return typeof require(m);
	} catch {
		return "none:" + m;
	}
});
cases.als_all = async () => {
	const { AsyncLocalStorage } = require("async_hooks");
	const a = new AsyncLocalStorage();
	const o = [];
	await a.run({ id: 1 }, () => o.push(a.getStore()?.id));
	o.push(a.getStore());
	return o;
};
cases.rl_lines = async () => {
	const rl = require("readline");
	const l = [];
	for await (
		const x of rl.createInterface(
			{ input: Readable.from(["a\nb", "c\r\nd"]), crlfDelay: Infinity }
		)
	) l.push(x);
	return l;
};
cases.rl_events = async () => {
	const rl = require("readline").createInterface(
		{ input: Readable.from([Buffer.from("x\ny\n")]) }
	);
	const l = [];
	rl.on("line", (x) => l.push(x));
	await events.once(rl, "close");
	return l;
};
cases.web_globals = () => [
	typeof structuredClone, typeof fetch, typeof AbortController, typeof TextEncoder, typeof URL,
	typeof Blob, typeof queueMicrotask, typeof performance.now(), typeof btoa,
	typeof global === "object" && global === globalThis, typeof MessageChannel, typeof EventTarget,
	typeof WebSocket, typeof navigator
];
cases.inspect_error = () => {
	const e = new TypeError("bad");
	return [
		util.inspect(e).split("\n")[0], util.format("%s", e).split("\n")[0],
		util.inspect({ e }).split("\n")[1]?.trim().split("\n")[0], Object.keys(e), String(e)
	];
};
