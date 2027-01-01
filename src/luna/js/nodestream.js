// Node's `stream` for plugins' native code: Readable, Writable, Duplex and
// Transform with Node's order of events, back-pressure and error handling,
// and `pipeline`/`finished` on top. The state objects carry the fields
// libraries read (`_readableState.endEmitted`, `_writableState.finished`).
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const { Buffer, EventEmitter, StringDecoder, nextTick } = N;
	const err = N.error;
	const nop = () => {};
	const kConstruct = Symbol("kConstruct");
	const kDestroy = Symbol("kDestroy");
	const kOnFinished = Symbol("kOnFinished");
	const kCallback = Symbol("kCallback");
	const defaults = { bytes: L.callOp("platform", null) === "win32" ? 16384 : 65536, objects: 16 };
	const notImplemented = (what) => err(Error, "ERR_METHOD_NOT_IMPLEMENTED", `The ${what} method is not implemented`);
	const destroyedErr = (what) => err(Error, "ERR_STREAM_DESTROYED", `Cannot call ${what} after a stream was destroyed`);
	const premature = () => err(Error, "ERR_STREAM_PREMATURE_CLOSE", "Premature close");
	const twice = () => err(Error, "ERR_MULTIPLE_CALLBACK", "Callback called multiple times");
	const highOf = (that, opts, key, isDuplex) => {
		const n = opts?.highWaterMark ?? (isDuplex ? opts?.[key] : null);
		if (n === null || n === undefined) return undefined;
		if (!Number.isInteger(n) || n < 0) throw err(TypeError, "ERR_INVALID_ARG_VALUE", `The property 'options.${isDuplex ? key : "highWaterMark"}' is invalid. Received ${N.inspect(n)}`);
		return Math.floor(n);
	};

	// ---- what every stream does when it ends or breaks
	const statesOf = (s) => [s._readableState, s._writableState].filter(Boolean);
	const note = (s, e) => {
		if (e) for (const st of statesOf(s)) st.errored ??= e;
	};
	const sayError = (s, e) => {
		const states = statesOf(s);
		if (states.some((st) => st.errorEmitted)) return;
		for (const st of states) st.errorEmitted = true;
		s.emit("error", e);
	};
	const sayClose = (s) => {
		const states = statesOf(s);
		for (const st of states) st.closeEmitted = true;
		if (states.some((st) => st.emitClose)) s.emit("close");
	};
	const runDestroy = (s, e, cb) => {
		let called = false;
		const done = (e2) => {
			if (called) return;
			called = true;
			note(s, e2);
			for (const st of statesOf(s)) st.closed = true;
			if (typeof cb === "function") cb(e2);
			nextTick(() => {
				try {
					if (e2) sayError(s, e2);
				} finally {
					sayClose(s);
				}
			});
		};
		try {
			s._destroy(e || null, done);
		} catch (thrown) {
			done(thrown);
		}
	};
	const destroy = function destroy(e, cb) {
		const states = statesOf(this);
		if (states.some((st) => st.destroyed)) {
			if (typeof cb === "function") cb();
			return this;
		}
		note(this, e);
		for (const st of states) st.destroyed = true;
		if (states.some((st) => !st.constructed)) this.once(kDestroy, (e2) => runDestroy(this, e2 ?? e, cb));
		else runDestroy(this, e, cb);
		return this;
	};
	const undestroy = function () {
		const r = this._readableState;
		const w = this._writableState;
		if (r) Object.assign(r, { constructed: true, closed: false, closeEmitted: false, destroyed: false, errored: null, errorEmitted: false, reading: false, ended: r.readable === false, endEmitted: r.readable === false });
		if (w) Object.assign(w, { constructed: true, destroyed: false, closed: false, closeEmitted: false, errored: null, errorEmitted: false, finalCalled: false, prefinished: false, ended: w.writable === false, ending: w.writable === false, finished: w.writable === false });
	};
	const fail = (s, e, sync) => {
		const states = statesOf(s);
		if (states.some((st) => st.destroyed)) return;
		if (states.some((st) => st.autoDestroy)) return void s.destroy(e);
		if (!e) return;
		note(s, e);
		if (sync) nextTick(sayError, s, e);
		else sayError(s, e);
	};
	const construct = (s, cb) => {
		if (typeof s._construct !== "function") return;
		for (const st of statesOf(s)) st.constructed = false;
		s.once(kConstruct, cb);
		if (s.listenerCount(kConstruct) > 1) return;
		nextTick(() => {
			let called = false;
			const done = (e) => {
				if (called) return void fail(s, e ?? twice());
				called = true;
				const states = statesOf(s);
				for (const st of states) st.constructed = true;
				if (states.at(-1).destroyed) s.emit(kDestroy, e);
				else if (e) fail(s, e, true);
				else s.emit(kConstruct);
			};
			try {
				s._construct((e) => nextTick(done, e));
			} catch (e) {
				nextTick(done, e);
			}
		});
	};
	const isStream = (s) => !!s && (!!s._readableState || !!s._writableState || (typeof s.write === "function" && typeof s.on === "function") || (typeof s.pipe === "function" && typeof s.on === "function"));
	const canRead = (s) => !!s && typeof s.pipe === "function" && typeof s.on === "function" && (!s._writableState || s._readableState?.readable !== false) && (!s._writableState || !!s._readableState);
	const canWrite = (s) => !!s && typeof s.write === "function" && typeof s.on === "function" && (!s._readableState || s._writableState?.writable !== false);
	const isRequest = (s) => !!s && !!s.setHeader && typeof s.abort === "function";
	const readDone = (s, strict = true) => {
		const r = s?._readableState;
		if (!r) return s?.readableEnded === true ? true : typeof s?.readableEnded === "boolean" ? false : null;
		return !!(r.endEmitted || (strict === false && r.ended === true && r.length === 0));
	};
	const writeDone = (s, strict = true) => {
		const w = s?._writableState;
		if (!w) return typeof s?.writableFinished === "boolean" ? s.writableFinished : null;
		if (w.errored) return false;
		return !!(w.finished || (strict === false && w.ended === true && w.length === 0));
	};
	const isIterable = (v) => v !== null && v !== undefined && (typeof v[Symbol.asyncIterator] === "function" || typeof v[Symbol.iterator] === "function");
	const isWeb = (v) => !!v && !isStream(v) && (typeof v.getReader === "function" || typeof v.getWriter === "function" || (typeof v.readable === "object" && typeof v.writable === "object" && typeof v.readable?.getReader === "function"));
	// Ends a stream that something else gave up on.
	const giveUp = (s, e) => {
		if (!s || s.destroyed) return;
		if (!e && ((s.readable === true && !s._readableState?.endEmitted) || (s.writable === true && !s.writableEnded))) e = N.abortError();
		if (typeof s.destroy === "function") s.destroy(e);
		else if (typeof s.abort === "function") s.abort();
		else if (typeof s.close === "function") s.close();
	};

	// ---- finished
	const finished = (s, opts, cb) => {
		if (typeof opts === "function") [cb, opts] = [opts, {}];
		opts ??= {};
		if (typeof cb !== "function") throw N.argType("callback", "of type function", cb);
		if (isWeb(s)) return webFinished(s, opts, cb);
		if (!isStream(s)) throw N.argType("stream", "an instance of ReadableStream, WritableStream, or Stream", s);
		let over = false;
		let tidy = nop;
		const done = (e) => {
			if (over) return;
			over = true;
			tidy();
			e === undefined ? cb.call(s) : cb.call(s, e);
		};
		const readable = opts.readable ?? canRead(s);
		const writable = opts.writable ?? canWrite(s);
		const w = s._writableState;
		const r = s._readableState;
		const closes = (st) => !st || (st.autoDestroy && st.emitClose && st.closed === false);
		// `close` follows, and says more than the end does.
		let willClose = !!(w || r) && closes(w) && closes(r) && canRead(s) === readable && canWrite(s) === writable;
		let written = writeDone(s, false);
		let read = readDone(s, false);
		const onfinish = () => {
			written = true;
			if (s.destroyed) willClose = false;
			if (willClose && (!s.readable || readable)) return;
			if (!readable || read) done();
		};
		const onend = () => {
			read = true;
			if (s.destroyed) willClose = false;
			if (willClose && (!s.writable || writable)) return;
			if (!writable || written) done();
		};
		const onerror = (e) => done(e);
		const errored = () => w?.errored ?? r?.errored ?? null;
		let closed = w?.closed ?? r?.closed ?? false;
		const onclose = () => {
			closed = true;
			const e = errored();
			if (e) return done(e);
			if (readable && !read && canRead(s) && !readDone(s, false)) return done(premature());
			if (writable && !written && !writeDone(s, false)) return done(premature());
			done();
		};
		const onclosed = () => done(errored() ?? undefined);
		if (isRequest(s)) {
			s.on("complete", onfinish);
			if (!willClose) s.on("abort", onclose);
		} else if (writable && !w) {
			// A stream of an older kind says `end` where it means `finish`.
			s.on("end", onlegacy);
			s.on("close", onlegacy);
		}
		function onlegacy() {
			if (!s.writable) onfinish();
		}
		if (!willClose && typeof s.aborted === "boolean") s.on("aborted", onclose);
		s.on("end", onend);
		s.on("finish", onfinish);
		if (opts.error !== false) s.on("error", onerror);
		s.on("close", onclose);
		const states = statesOf(s);
		if (closed) nextTick(onclose);
		else if (states.some((st) => st.errorEmitted)) willClose || nextTick(onclosed);
		else if (!readable && (!willClose || s.readable) && (written || s.writable === false) && (!w || w.pendingcb === 0 || w.pendingcb === undefined)) nextTick(onclosed);
		else if (!writable && (!willClose || s.writable) && (read || s.readable === false)) nextTick(onclosed);
		const clean = () => {
			over = true;
			for (const [n, f] of [["aborted", onclose], ["complete", onfinish], ["abort", onclose], ["end", onlegacy], ["close", onlegacy], ["finish", onfinish], ["end", onend], ["error", onerror], ["close", onclose]]) s.removeListener(n, f);
		};
		const { signal } = opts;
		if (signal && !closed) {
			const stop = () => {
				if (over) return;
				clean();
				cb.call(s, N.abortError(signal.reason));
			};
			if (signal.aborted) nextTick(stop);
			else tidy = N.onAbort(signal, stop);
		}
		return clean;
	};
	const webFinished = (s, opts, cb) => {
		const closed = s[L.streamClosed ?? "closed"]?.() ?? null;
		if (closed && typeof closed.then === "function") closed.then(() => cb(), cb);
		else nextTick(cb);
		return nop;
	};

	// ---- Stream: the plain `pipe` of old
	function Stream(opts) {
		EventEmitter.call(this, opts);
	}
	Object.setPrototypeOf(Stream.prototype, EventEmitter.prototype);
	Object.setPrototypeOf(Stream, EventEmitter);
	Stream.prototype.pipe = function pipe(dest, opts) {
		const ondata = (c) => {
			if (dest.writable && dest.write(c) === false && this.pause) this.pause();
		};
		const ondrain = () => {
			if (this.readable && this.resume) this.resume();
		};
		this.on("data", ondata);
		dest.on("drain", ondrain);
		let ended = false;
		const onend = () => {
			if (ended) return;
			ended = true;
			dest.end();
		};
		const onclose = () => {
			if (ended) return;
			ended = true;
			if (typeof dest.destroy === "function") dest.destroy();
		};
		if (!dest._isStdio && opts?.end !== false) {
			this.on("end", onend);
			this.on("close", onclose);
		}
		const onerror = (e) => {
			clean();
			if (this.listenerCount("error") === 0) this.emit("error", e);
		};
		this.prependListener("error", onerror);
		dest.prependListener("error", onerror);
		const clean = () => {
			this.removeListener("data", ondata);
			dest.removeListener("drain", ondrain);
			this.removeListener("end", onend);
			this.removeListener("close", onclose);
			this.removeListener("error", onerror);
			dest.removeListener("error", onerror);
			this.removeListener("end", clean);
			this.removeListener("close", clean);
			dest.removeListener("close", clean);
		};
		this.on("end", clean);
		this.on("close", clean);
		dest.on("close", clean);
		dest.emit("pipe", this);
		return dest;
	};
	Stream.prototype.eventNames = function eventNames() {
		return EventEmitter.prototype.eventNames.call(this).filter((n) => n !== kDestroy && n !== kConstruct);
	};

	// ---- Readable
	class ReadableState {
		constructor(opts, that, isDuplex) {
			this.objectMode = !!(opts?.objectMode || (isDuplex && opts?.readableObjectMode));
			this.highWaterMark = highOf(that, opts, "readableHighWaterMark", isDuplex) ?? (this.objectMode ? defaults.objects : defaults.bytes);
			this.buffer = [];
			this.length = 0;
			this.pipes = [];
			this.flowing = null;
			this.ended = this.endEmitted = this.reading = false;
			this.constructed = this.sync = true;
			this.needReadable = this.emittedReadable = this.readableListening = this.resumeScheduled = false;
			this.paused = null;
			this.errorEmitted = this.destroyed = this.closed = this.closeEmitted = false;
			this.emitClose = opts?.emitClose !== false;
			this.autoDestroy = opts?.autoDestroy !== false;
			this.errored = null;
			this.defaultEncoding = opts?.defaultEncoding || "utf8";
			this.awaitDrainWriters = new Set();
			this.readingMore = this.dataEmitted = false;
			this.decoder = null;
			this.encoding = null;
			if (opts?.encoding) {
				this.decoder = new StringDecoder(opts.encoding);
				this.encoding = this.decoder.encoding;
			}
		}
		get pipesCount() {
			return this.pipes.length;
		}
	}
	function Readable(opts) {
		if (!(this instanceof Readable)) return new Readable(opts);
		const isDuplex = this instanceof Duplex;
		this._readableState = new ReadableState(opts, this, isDuplex);
		if (opts) {
			if (typeof opts.read === "function") this._read = opts.read;
			if (typeof opts.destroy === "function") this._destroy = opts.destroy;
			if (typeof opts.construct === "function") this._construct = opts.construct;
			if (opts.signal && !isDuplex) addAbortSignal(opts.signal, this);
		}
		Stream.call(this, opts);
		construct(this, () => {
			if (this._readableState.needReadable) readMore(this, this._readableState);
		});
	}
	Object.setPrototypeOf(Readable.prototype, Stream.prototype);
	Object.setPrototypeOf(Readable, Stream);
	const R = Readable.prototype;
	R.destroy = destroy;
	R._undestroy = undestroy;
	R._destroy = function (e, cb) {
		cb(e);
	};
	R[Symbol.for("nodejs.rejection")] = function (e) {
		this.destroy(e);
	};
	const addChunk = (s, st, chunk, first) => {
		if (st.flowing && st.length === 0 && !st.sync && s.listenerCount("data") > 0) {
			st.awaitDrainWriters.clear();
			st.dataEmitted = true;
			s.emit("data", chunk);
		} else {
			st.length += st.objectMode ? 1 : chunk.length;
			first ? st.buffer.unshift(chunk) : st.buffer.push(chunk);
			if (st.needReadable) sayReadable(s);
		}
		readMore(s, st);
	};
	const put = (s, chunk, encoding, first) => {
		const st = s._readableState;
		if (!st.objectMode) {
			if (typeof chunk === "string") {
				encoding ||= st.defaultEncoding;
				if (st.encoding !== N.encodingOf(encoding)) {
					chunk = Buffer.from(chunk, encoding);
					encoding = "";
					if (first && st.encoding) [chunk, encoding] = [chunk.toString(st.encoding), st.encoding];
				}
			} else if (chunk instanceof Buffer) encoding = "";
			else if (ArrayBuffer.isView(chunk)) {
				chunk = Buffer.from(chunk.buffer, chunk.byteOffset, chunk.byteLength);
				encoding = "";
			} else if (chunk !== null && chunk !== undefined) {
				fail(s, N.argType("chunk", "of type string or an instance of Buffer, TypedArray, or DataView", chunk));
				return false;
			}
		}
		if (chunk === null) {
			st.reading = false;
			atEnd(s, st);
		} else if (st.objectMode || chunk?.length > 0) {
			if (first) {
				if (st.endEmitted) fail(s, err(Error, "ERR_STREAM_UNSHIFT_AFTER_END_EVENT", "stream.unshift() after end event"));
				else if (st.destroyed || st.errored) return false;
				else addChunk(s, st, chunk, true);
			} else if (st.ended) fail(s, err(Error, "ERR_STREAM_PUSH_AFTER_EOF", "stream.push() after EOF"));
			else if (st.destroyed || st.errored) return false;
			else {
				st.reading = false;
				if (st.decoder && !encoding) {
					chunk = st.decoder.write(chunk);
					if (st.objectMode || chunk.length !== 0) addChunk(s, st, chunk, false);
					else readMore(s, st);
				} else addChunk(s, st, chunk, false);
			}
		} else if (!first) {
			st.reading = false;
			readMore(s, st);
		}
		return !st.ended && (st.length < st.highWaterMark || st.length === 0);
	};
	const atEnd = (s, st) => {
		if (st.ended) return;
		const rest = st.decoder?.end();
		if (rest?.length) {
			st.buffer.push(rest);
			st.length += st.objectMode ? 1 : rest.length;
		}
		st.ended = true;
		if (st.sync) return sayReadable(s);
		st.needReadable = false;
		st.emittedReadable = true;
		readableNow(s);
	};
	const sayReadable = (s) => {
		const st = s._readableState;
		st.needReadable = false;
		if (st.emittedReadable) return;
		st.emittedReadable = true;
		nextTick(readableNow, s);
	};
	const readableNow = (s) => {
		const st = s._readableState;
		if (!st.destroyed && !st.errored && (st.length || st.ended)) {
			s.emit("readable");
			st.emittedReadable = false;
		}
		st.needReadable = !st.flowing && !st.ended && st.length <= st.highWaterMark;
		flow(s);
	};
	const readMore = (s, st) => {
		if (st.readingMore || !st.constructed) return;
		st.readingMore = true;
		nextTick(() => {
			while (!st.reading && !st.ended && (st.length < st.highWaterMark || (st.flowing && st.length === 0))) {
				const n = st.length;
				s.read(0);
				if (n === st.length) break;
			}
			st.readingMore = false;
		});
	};
	const flow = (s) => {
		const st = s._readableState;
		while (st.flowing && s.read() !== null);
	};
	const howMuch = (n, st) => {
		if (n <= 0 || (st.length === 0 && st.ended)) return 0;
		if (st.objectMode) return 1;
		if (Number.isNaN(n)) return st.flowing && st.length ? st.buffer[0].length : st.length;
		return n <= st.length ? n : st.ended ? st.length : 0;
	};
	const take = (n, st) => {
		if (st.length === 0) return null;
		if (st.objectMode) return st.buffer.shift();
		if (!n || n >= st.length) {
			const all = st.decoder ? st.buffer.join("") : st.buffer.length === 1 ? st.buffer[0] : Buffer.concat(st.buffer, st.length);
			st.buffer.length = 0;
			return all;
		}
		const got = [];
		while (n > 0) {
			const head = st.buffer[0];
			if (head.length <= n) {
				got.push(st.buffer.shift());
				n -= head.length;
			} else {
				got.push(head.slice(0, n));
				st.buffer[0] = head.slice(n);
				n = 0;
			}
		}
		return st.decoder ? got.join("") : got.length === 1 ? got[0] : Buffer.concat(got);
	};
	const endRead = (s) => {
		const st = s._readableState;
		if (st.endEmitted) return;
		st.ended = true;
		nextTick(() => {
			if (st.errored || st.closeEmitted || st.endEmitted || st.length !== 0) return;
			st.endEmitted = true;
			s.emit("end");
			if (s.writable && s.allowHalfOpen === false)
				nextTick(() => {
					if (s.writable && !s.writableEnded && !s.destroyed) s.end();
				});
			else if (st.autoDestroy) {
				const w = s._writableState;
				if (!w || (w.autoDestroy && (w.finished || w.writable === false))) s.destroy();
			}
		});
	};
	R.push = function push(chunk, encoding) {
		return put(this, chunk, encoding, false);
	};
	R.unshift = function unshift(chunk, encoding) {
		return put(this, chunk, encoding, true);
	};
	R._read = function () {
		throw notImplemented("_read()");
	};
	R.isPaused = function isPaused() {
		return this._readableState.paused === true || this._readableState.flowing === false;
	};
	R.setEncoding = function setEncoding(enc) {
		const st = this._readableState;
		st.decoder = new StringDecoder(enc);
		st.encoding = st.decoder.encoding;
		const text = st.buffer.map((b) => st.decoder.write(b)).join("");
		st.buffer.length = 0;
		if (text !== "") st.buffer.push(text);
		st.length = text.length;
		return this;
	};
	R.read = function read(n) {
		if (n === undefined) n = Number.NaN;
		else if (!Number.isInteger(n)) n = Number.parseInt(n, 10);
		const st = this._readableState;
		const asked = n;
		if (n > st.highWaterMark) st.highWaterMark = 2 ** Math.ceil(Math.log2(n));
		if (n !== 0) st.emittedReadable = false;
		if (n === 0 && st.needReadable && ((st.highWaterMark !== 0 ? st.length >= st.highWaterMark : st.length > 0) || st.ended)) {
			if (st.length === 0 && st.ended) endRead(this);
			else sayReadable(this);
			return null;
		}
		n = howMuch(n, st);
		if (n === 0 && st.ended) {
			if (st.length === 0) endRead(this);
			return null;
		}
		const wants = st.needReadable || st.length === 0 || st.length - n < st.highWaterMark;
		if (wants && !st.ended && !st.reading && !st.destroyed && !st.errored && st.constructed) {
			st.reading = st.sync = true;
			if (st.length === 0) st.needReadable = true;
			try {
				this._read(st.highWaterMark);
			} catch (e) {
				fail(this, e);
			}
			st.sync = false;
			if (!st.reading) n = howMuch(asked, st);
		}
		const out = n > 0 ? take(n, st) : null;
		if (out === null) {
			st.needReadable = st.length <= st.highWaterMark;
			n = 0;
		} else {
			st.length -= n;
			st.awaitDrainWriters.clear();
		}
		if (st.length === 0) {
			if (!st.ended) st.needReadable = true;
			if (asked !== n && st.ended) endRead(this);
		}
		if (out !== null && !st.errorEmitted && !st.closeEmitted) {
			st.dataEmitted = true;
			this.emit("data", out);
		}
		return out;
	};
	R.pipe = function pipe(dest, opts) {
		const src = this;
		const st = this._readableState;
		st.pipes.push(dest);
		const ends = opts?.end !== false && dest !== g.process?.stdout && dest !== g.process?.stderr;
		const unpipe = () => src.unpipe(dest);
		const onend = () => dest.end();
		const last = ends ? onend : unpipe;
		if (st.endEmitted) nextTick(last);
		else src.once("end", last);
		let gone = false;
		let draining = false;
		const ondrain = () => {
			st.awaitDrainWriters.delete(dest);
			if (st.awaitDrainWriters.size === 0 && src.listenerCount("data")) src.resume();
		};
		const wait = () => {
			if (!gone) {
				if (st.pipes.includes(dest)) st.awaitDrainWriters.add(dest);
				src.pause();
			}
			if (!draining) {
				draining = true;
				dest.on("drain", ondrain);
			}
		};
		const ondata = (chunk) => {
			if (dest.write(chunk) === false) wait();
		};
		const onerror = (e) => {
			unpipe();
			dest.removeListener("error", onerror);
			if (dest.listenerCount("error") !== 0) return;
			const state = dest._writableState ?? dest._readableState;
			if (state && !state.errorEmitted) fail(dest, e);
			else dest.emit("error", e);
		};
		const onclose = () => {
			dest.removeListener("finish", onfinish);
			unpipe();
		};
		const onfinish = () => {
			dest.removeListener("close", onclose);
			unpipe();
		};
		const onunpipe = (from, info) => {
			if (from !== src || !info || info.hasUnpiped !== false) return;
			info.hasUnpiped = true;
			for (const [n, f] of [["close", onclose], ["finish", onfinish], ["error", onerror], ["unpipe", onunpipe]]) dest.removeListener(n, f);
			if (draining) dest.removeListener("drain", ondrain);
			src.removeListener("end", onend);
			src.removeListener("end", unpipe);
			src.removeListener("data", ondata);
			gone = true;
			if (draining && st.awaitDrainWriters.size && (!dest._writableState || dest._writableState.needDrain)) ondrain();
		};
		dest.on("unpipe", onunpipe);
		src.on("data", ondata);
		if (typeof dest.prependListener === "function") dest.prependListener("error", onerror);
		else dest.on("error", onerror);
		dest.once("close", onclose);
		dest.once("finish", onfinish);
		dest.emit("pipe", src);
		if (dest.writableNeedDrain === true) wait();
		else if (!st.flowing) src.resume();
		return dest;
	};
	R.unpipe = function unpipe(dest) {
		const st = this._readableState;
		if (st.pipes.length === 0) return this;
		if (!dest) {
			const all = st.pipes;
			st.pipes = [];
			this.pause();
			for (const d of all) d.emit("unpipe", this, { hasUnpiped: false });
			return this;
		}
		const i = st.pipes.indexOf(dest);
		if (i < 0) return this;
		st.pipes.splice(i, 1);
		if (st.pipes.length === 0) this.pause();
		dest.emit("unpipe", this, { hasUnpiped: false });
		return this;
	};
	R.on = function on(name, fn) {
		const out = Stream.prototype.on.call(this, name, fn);
		const st = this._readableState;
		if (name === "data") {
			st.readableListening = this.listenerCount("readable") > 0;
			if (st.flowing !== false) this.resume();
		} else if (name === "readable" && !st.endEmitted && !st.readableListening) {
			st.readableListening = st.needReadable = true;
			st.flowing = false;
			st.emittedReadable = false;
			if (st.length) sayReadable(this);
			else if (!st.reading) nextTick(() => this.read(0));
		}
		return out;
	};
	R.addListener = R.on;
	const relisten = (s) => {
		const st = s._readableState;
		st.readableListening = s.listenerCount("readable") > 0;
		if (st.resumeScheduled && st.paused === false) st.flowing = true;
		else if (s.listenerCount("data") > 0) s.resume();
		else if (!st.readableListening) st.flowing = null;
	};
	R.removeListener = function removeListener(name, fn) {
		const out = Stream.prototype.removeListener.call(this, name, fn);
		if (name === "readable") nextTick(relisten, this);
		return out;
	};
	R.off = R.removeListener;
	R.removeAllListeners = function removeAllListeners(...a) {
		const out = Stream.prototype.removeAllListeners.apply(this, a);
		if (a.length === 0 || a[0] === "readable") nextTick(relisten, this);
		return out;
	};
	R.resume = function resume() {
		const st = this._readableState;
		if (!st.flowing) {
			st.flowing = !st.readableListening;
			if (!st.resumeScheduled) {
				st.resumeScheduled = true;
				nextTick(() => {
					if (!st.reading) this.read(0);
					st.resumeScheduled = false;
					this.emit("resume");
					flow(this);
					if (st.flowing && !st.reading) this.read(0);
				});
			}
		}
		st.paused = false;
		return this;
	};
	R.pause = function pause() {
		const st = this._readableState;
		if (st.flowing !== false) {
			st.flowing = false;
			this.emit("pause");
		}
		st.paused = true;
		return this;
	};
	R.wrap = function wrap(old) {
		let waits = false;
		old.on("data", (chunk) => {
			if (!this.push(chunk) && old.pause) {
				waits = true;
				old.pause();
			}
		});
		old.on("end", () => this.push(null));
		old.on("error", (e) => fail(this, e));
		old.on("close", () => this.destroy());
		old.on("destroy", () => this.destroy());
		this._read = () => {
			if (waits && old.resume) {
				waits = false;
				old.resume();
			}
		};
		for (const k of Object.keys(old)) if (this[k] === undefined && typeof old[k] === "function") this[k] = old[k].bind(old);
		return this;
	};
	const iterate = async function* (s, opts) {
		let wake = nop;
		const onreadable = () => {
			wake();
			wake = nop;
		};
		s.on("readable", onreadable);
		let e;
		const clean = finished(s, { writable: false }, (e2) => {
			e = e2 ? (e ?? e2) : null;
			onreadable();
		});
		try {
			for (;;) {
				const chunk = s.destroyed ? null : s.read();
				if (chunk !== null) yield chunk;
				else if (e) throw e;
				else if (e === null) return;
				else await new Promise((r) => (wake = r));
			}
		} catch (thrown) {
			e ??= thrown;
			throw e;
		} finally {
			// (A connection whose other side is done may still be written to.)
			const halfOpen = e === null && s.allowHalfOpen === true && s.writable === true && s.writableEnded !== true;
			if ((e || opts?.destroyOnReturn !== false) && (e === undefined || s._readableState.autoDestroy) && !halfOpen) giveUp(s, null);
			else {
				s.off("readable", onreadable);
				clean();
			}
		}
	};
	R[Symbol.asyncIterator] = function () {
		return iterate(this);
	};
	R.iterator = function iterator(opts) {
		return iterate(this, opts);
	};
	R[Symbol.asyncDispose ?? "asyncDispose"] = function () {
		const e = this.destroyed ? null : N.abortError();
		if (e) this.destroy(e);
		return new Promise((resolve, reject) => finished(this, (e2) => (e2 && e2 !== e ? reject(e2) : resolve(null))));
	};
	const field = (proto, name, get, set) => Object.defineProperty(proto, name, { get, set, configurable: true, enumerable: false });
	const ofRead = (name, key = name) => field(R, name, function () { return this._readableState?.[key]; });
	field(R, "readable", function () {
		const r = this._readableState;
		return !!r && r.readable !== false && !r.destroyed && !r.errorEmitted && !r.endEmitted;
	}, function (v) {
		if (this._readableState) this._readableState.readable = !!v;
	});
	field(R, "destroyed", function () { return this._readableState?.destroyed ?? false; }, function (v) {
		if (this._readableState) this._readableState.destroyed = v;
	});
	field(R, "readableFlowing", function () { return this._readableState.flowing; }, function (v) {
		if (this._readableState) this._readableState.flowing = v;
	});
	field(R, "readableEnded", function () { return this._readableState?.endEmitted ?? false; });
	field(R, "readableDidRead", function () { return this._readableState.dataEmitted; });
	field(R, "readableAborted", function () { return !!(this._readableState.readable !== false && (this._readableState.destroyed || this._readableState.errored) && !this._readableState.endEmitted); });
	field(R, "closed", function () { return this._readableState?.closed ?? false; });
	field(R, "errored", function () { return this._readableState?.errored ?? null; });
	ofRead("readableHighWaterMark", "highWaterMark");
	ofRead("readableBuffer", "buffer");
	ofRead("readableLength", "length");
	ofRead("readableObjectMode", "objectMode");
	ofRead("readableEncoding", "encoding");

	// A stream of what an iterable gives, asked for the next one only when
	// there is room.
	const from = (Kind, iterable, opts) => {
		if (typeof iterable === "string" || iterable instanceof Buffer)
			return new Kind({
				objectMode: true,
				...opts,
				read() {
					this.push(iterable);
					this.push(null);
				},
			});
		if (!isIterable(iterable)) throw N.argType("iterable", "an instance of Iterable", iterable);
		const isAsync = typeof iterable[Symbol.asyncIterator] === "function";
		const it = isAsync ? iterable[Symbol.asyncIterator]() : iterable[Symbol.iterator]();
		const s = new Kind({ objectMode: true, highWaterMark: 1, ...opts });
		let reading = false;
		s._read = () => {
			if (reading) return;
			reading = true;
			next();
		};
		s._destroy = (e, cb) => {
			const over = async () => {
				if (e && typeof it.throw === "function") {
					const { value, done } = await it.throw(e);
					await value;
					if (done) return;
				}
				if (typeof it.return === "function") await (await it.return()).value;
			};
			over().then(
				() => nextTick(cb, e),
				(e2) => nextTick(cb, e2 || e),
			);
		};
		const next = async () => {
			for (;;) {
				try {
					const { value, done } = isAsync ? await it.next() : it.next();
					if (done) return void s.push(null);
					const v = value && typeof value.then === "function" ? await value : value;
					if (v === null) {
						reading = false;
						throw err(TypeError, "ERR_STREAM_NULL_VALUES", "May not write null values to stream");
					}
					if (s.push(v)) continue;
					reading = false;
				} catch (e) {
					s.destroy(e);
				}
				return;
			}
		};
		return s;
	};
	Readable.from = (iterable, opts) => from(Readable, iterable, opts);
	Readable.wrap = (old, opts) => new Readable({ objectMode: old.readableObjectMode ?? old.objectMode ?? true, ...opts, destroy: (e, cb) => (giveUp(old, e), cb(e)) }).wrap(old);
	Readable.fromWeb = (web, opts = {}) => {
		if (typeof web?.getReader !== "function") throw N.argType("readableStream", "an instance of ReadableStream", web);
		const reader = web.getReader();
		let closed = false;
		const s = new Readable({
			highWaterMark: opts.highWaterMark,
			encoding: opts.encoding,
			objectMode: opts.objectMode ?? false,
			signal: opts.signal,
			read() {
				reader.read().then(
					({ value, done }) => void s.push(done ? null : value instanceof ArrayBuffer ? new Uint8Array(value) : value),
					(e) => s.destroy(e),
				);
			},
			destroy(e, cb) {
				const done = () => cb(e);
				if (closed) done();
				else Promise.resolve(reader.cancel(e)).then(done, done);
			},
		});
		reader.closed.then(
			() => void (closed = true),
			(e) => {
				closed = true;
				s.destroy(e);
			},
		);
		return s;
	};
	Readable.toWeb = (s, opts) => {
		let control;
		const web = new ReadableStream(
			{
				start(c) {
					control = c;
					s.pause();
					s.on("data", (chunk) => {
						if (chunk instanceof Buffer && !s.readableObjectMode) chunk = new Uint8Array(chunk);
						c.enqueue(chunk);
						if (c.desiredSize <= 0) s.pause();
					});
					finished(s, { writable: false }, (e) => {
						if (e) return c.error(e.code === "ERR_STREAM_PREMATURE_CLOSE" ? N.abortError(e) : e);
						try {
							c.close();
						} catch {}
					});
				},
				pull: () => void s.resume(),
				cancel: (reason) => giveUp(s, reason),
			},
			opts?.strategy ?? (s.readableObjectMode ? { highWaterMark: s.readableHighWaterMark } : { highWaterMark: s.readableHighWaterMark, size: (c) => c.byteLength ?? c.length ?? 1 }),
		);
		return web;
	};
	Readable.ReadableState = ReadableState;

	// ---- the iterator helpers
	const helped = (name, gen) => {
		R[name] = function (fn, opts) {
			if (typeof fn === "object" && fn !== null) [fn, opts] = [undefined, fn];
			return Readable.from(gen(this, fn, opts), { objectMode: true });
		};
	};
	const callOn = (fn, v, opts) => fn(v, { signal: opts?.signal ?? new AbortController().signal });
	helped("map", async function* (s, fn, opts) {
		const width = Math.max(1, Math.floor(opts?.concurrency ?? 1));
		const queue = [];
		for await (const v of s) {
			queue.push(Promise.resolve(callOn(fn, v, opts)));
			queue.at(-1).catch(nop);
			if (queue.length >= width) yield await queue.shift();
		}
		while (queue.length) yield await queue.shift();
	});
	helped("filter", async function* (s, fn, opts) {
		for await (const v of s) if (await callOn(fn, v, opts)) yield v;
	});
	helped("flatMap", async function* (s, fn, opts) {
		for await (const v of s) yield* await callOn(fn, v, opts);
	});
	helped("take", async function* (s, n) {
		if (n <= 0) return;
		for await (const v of s) {
			yield v;
			if (--n <= 0) return;
		}
	});
	helped("drop", async function* (s, n) {
		for await (const v of s) if (n-- <= 0) yield v;
	});
	R.forEach = async function forEach(fn, opts) {
		for await (const v of this) await callOn(fn, v, opts);
	};
	R.toArray = async function toArray() {
		const out = [];
		for await (const v of this) out.push(v);
		return out;
	};
	R.some = async function some(fn, opts) {
		for await (const v of this) if (await callOn(fn, v, opts)) return true;
		return false;
	};
	R.every = async function every(fn, opts) {
		return !(await this.some(async (v, o) => !(await fn(v, o)), opts));
	};
	R.find = async function find(fn, opts) {
		for await (const v of this) if (await callOn(fn, v, opts)) return v;
		return undefined;
	};
	R.reduce = async function reduce(fn, start, opts) {
		let has = arguments.length > 1;
		let out = start;
		for await (const v of this) {
			if (has) out = await fn(out, v, { signal: opts?.signal ?? new AbortController().signal });
			else [has, out] = [true, v];
		}
		if (!has) throw err(TypeError, "ERR_INVALID_ARG_TYPE", "Reduce of an empty stream requires an initial value");
		return out;
	};
	R.compose = function (next, opts) {
		return compose(this, next, opts);
	};

	// ---- Writable
	class WritableState {
		constructor(opts, that, isDuplex) {
			this.objectMode = !!(opts?.objectMode || (isDuplex && opts?.writableObjectMode));
			this.highWaterMark = highOf(that, opts, "writableHighWaterMark", isDuplex) ?? (this.objectMode ? defaults.objects : defaults.bytes);
			this.finalCalled = this.needDrain = this.ending = this.ended = this.finished = this.destroyed = false;
			this.decodeStrings = opts?.decodeStrings !== false;
			this.defaultEncoding = opts?.defaultEncoding || "utf8";
			this.length = 0;
			this.writing = false;
			this.corked = 0;
			this.sync = true;
			this.bufferProcessing = false;
			this.writecb = null;
			this.writelen = 0;
			this.told = null;
			this.buffered = [];
			this.pendingcb = 0;
			this.constructed = true;
			this.prefinished = this.errorEmitted = this.closed = this.closeEmitted = false;
			this.emitClose = opts?.emitClose !== false;
			this.autoDestroy = opts?.autoDestroy !== false;
			this.errored = null;
			this.onwrite = (e) => written(that, e);
			this[kOnFinished] = [];
		}
		getBuffer() {
			return this.buffered;
		}
		get bufferedRequestCount() {
			return this.buffered.length;
		}
	}
	const sizeIn = (st, chunk) => (st.objectMode ? 1 : chunk.length);
	function Writable(opts) {
		const isDuplex = this instanceof Duplex;
		if (!isDuplex && !Function.prototype[Symbol.hasInstance].call(Writable, this)) return new Writable(opts);
		this._writableState = new WritableState(opts, this, isDuplex);
		if (opts) {
			if (typeof opts.write === "function") this._write = opts.write;
			if (typeof opts.writev === "function") this._writev = opts.writev;
			if (typeof opts.destroy === "function") this._destroy = opts.destroy;
			if (typeof opts.final === "function") this._final = opts.final;
			if (typeof opts.construct === "function") this._construct = opts.construct;
			if (opts.signal) addAbortSignal(opts.signal, this);
		}
		Stream.call(this, opts);
		construct(this, () => {
			const st = this._writableState;
			if (!st.writing) unbuffer(this, st);
			maybeFinish(this, st);
		});
	}
	Object.setPrototypeOf(Writable.prototype, Stream.prototype);
	Object.setPrototypeOf(Writable, Stream);
	Object.defineProperty(Writable, Symbol.hasInstance, {
		value(o) {
			return Function.prototype[Symbol.hasInstance].call(this, o) || (this === Writable && !!o && o._writableState instanceof WritableState);
		},
	});
	const W = Writable.prototype;
	W.pipe = function pipe() {
		fail(this, err(Error, "ERR_STREAM_CANNOT_PIPE", "Cannot pipe, not readable"));
	};
	// Takes a chunk; the error when it cannot be taken.
	const accept = (s, chunk, encoding, cb) => {
		const st = s._writableState;
		if (typeof cb !== "function") cb = nop;
		if (chunk === null) throw err(TypeError, "ERR_STREAM_NULL_VALUES", "May not write null values to stream");
		if (!st.objectMode) {
			if (typeof chunk === "string") {
				encoding ||= st.defaultEncoding;
				if (encoding !== "buffer" && !Buffer.isEncoding(encoding)) throw err(TypeError, "ERR_UNKNOWN_ENCODING", `Unknown encoding: ${encoding}`);
				if (st.decodeStrings) {
					chunk = Buffer.from(chunk, encoding);
					encoding = "buffer";
				}
			} else if (chunk instanceof Buffer) encoding = "buffer";
			else if (ArrayBuffer.isView(chunk)) {
				chunk = Buffer.from(chunk.buffer, chunk.byteOffset, chunk.byteLength);
				encoding = "buffer";
			} else throw N.argType("chunk", "of type string or an instance of Buffer, TypedArray, or DataView", chunk);
		} else encoding ||= st.defaultEncoding;
		const e = st.ending ? err(Error, "ERR_STREAM_WRITE_AFTER_END", "write after end") : st.destroyed ? destroyedErr("write") : null;
		if (e) {
			nextTick(cb, e);
			fail(s, e, true);
			return e;
		}
		st.pendingcb++;
		const n = sizeIn(st, chunk);
		st.length += n;
		if (st.writing || st.corked || st.errored || !st.constructed) st.buffered.push({ chunk, encoding, callback: cb });
		else send(s, st, false, n, chunk, encoding, cb);
		// What was taken at once leaves nothing to wait for.
		const room = st.length < st.highWaterMark || st.length === 0;
		if (!room) st.needDrain = true;
		return room && !st.errored && !st.destroyed;
	};
	const send = (s, st, many, n, chunk, encoding, cb) => {
		st.writelen = n;
		st.writecb = cb;
		st.writing = st.sync = true;
		if (st.destroyed) st.onwrite(destroyedErr("write"));
		else if (many) s._writev(chunk, st.onwrite);
		else s._write(chunk, encoding, st.onwrite);
		st.sync = false;
	};
	const written = (s, e) => {
		const st = s._writableState;
		const { sync, writecb: cb } = st;
		if (typeof cb !== "function") return void fail(s, twice());
		st.writing = false;
		st.writecb = null;
		st.length -= st.writelen;
		st.writelen = 0;
		if (e) {
			note(s, e);
			const broken = () => {
				--st.pendingcb;
				cb(e);
				dropBuffer(st);
				fail(s, e);
			};
			if (sync) nextTick(broken);
			else broken();
			return;
		}
		if (st.buffered.length) unbuffer(s, st);
		if (!sync) return after(s, st, [cb]);
		// Calls answered at once are told together.
		if (st.told) return void st.told.push(cb);
		const list = [cb];
		st.told = list;
		nextTick(() => {
			st.told = null;
			after(s, st, list);
		});
	};
	const after = (s, st, cbs) => {
		if (!st.ending && !s.destroyed && st.length === 0 && st.needDrain) {
			st.needDrain = false;
			s.emit("drain");
		}
		for (const cb of cbs) {
			st.pendingcb--;
			cb(null);
		}
		if (st.destroyed) dropBuffer(st);
		maybeFinish(s, st);
	};
	const dropBuffer = (st) => {
		if (st.writing) return;
		for (const { chunk, callback } of st.buffered.splice(0)) {
			st.length -= sizeIn(st, chunk);
			callback(st.errored ?? destroyedErr("write"));
		}
		for (const cb of st[kOnFinished].splice(0)) cb(st.errored ?? destroyedErr("end"));
	};
	const unbuffer = (s, st) => {
		if (st.corked || st.bufferProcessing || st.destroyed || !st.constructed || !st.buffered.length) return;
		st.bufferProcessing = true;
		if (st.buffered.length > 1 && typeof s._writev === "function") {
			const all = st.buffered.splice(0);
			st.pendingcb -= all.length - 1;
			all.allBuffers = all.every((c) => c.encoding === "buffer");
			send(s, st, true, st.length, all, "", (e) => {
				for (const c of all) c.callback(e);
			});
		} else {
			// Many short ones: taken off the front in one go afterwards.
			let i = 0;
			do {
				const { chunk, encoding, callback } = st.buffered[i++];
				send(s, st, false, sizeIn(st, chunk), chunk, encoding, callback);
			} while (i < st.buffered.length && !st.writing);
			st.buffered.splice(0, i);
		}
		st.bufferProcessing = false;
	};
	const mayFinish = (st) => st.ending && !st.destroyed && st.constructed && st.length === 0 && !st.errored && st.buffered.length === 0 && !st.finished && !st.writing && !st.errorEmitted && !st.closeEmitted;
	const maybeFinish = (s, st, sync) => {
		if (!mayFinish(st)) return;
		if (!st.prefinished && !st.finalCalled) {
			if (typeof s._final === "function" && !st.destroyed) {
				st.finalCalled = true;
				let called = false;
				const done = (e) => {
					if (called) return void fail(s, e ?? twice());
					called = true;
					st.pendingcb--;
					if (e) {
						for (const cb of st[kOnFinished].splice(0)) cb(e);
						fail(s, e, st.sync);
					} else if (mayFinish(st)) {
						st.prefinished = true;
						s.emit("prefinish");
						st.pendingcb++;
						nextTick(finish, s, st);
					}
				};
				st.sync = true;
				st.pendingcb++;
				try {
					s._final(done);
				} catch (e) {
					done(e);
				}
				st.sync = false;
			} else {
				st.prefinished = true;
				s.emit("prefinish");
			}
		}
		if (st.pendingcb !== 0) return;
		if (sync) {
			st.pendingcb++;
			nextTick(() => {
				if (mayFinish(st)) finish(s, st);
				else st.pendingcb--;
			});
		} else if (mayFinish(st)) {
			st.pendingcb++;
			finish(s, st);
		}
	};
	const finish = (s, st) => {
		st.pendingcb--;
		st.finished = true;
		for (const cb of st[kOnFinished].splice(0)) cb();
		s.emit("finish");
		if (!st.autoDestroy) return;
		const r = s._readableState;
		if (!r || (r.autoDestroy && (r.endEmitted || r.readable === false))) s.destroy();
	};
	W.write = function write(chunk, encoding, cb) {
		if (typeof encoding === "function") [cb, encoding] = [encoding, null];
		return accept(this, chunk, encoding, cb) === true;
	};
	W.cork = function cork() {
		this._writableState.corked++;
	};
	W.uncork = function uncork() {
		const st = this._writableState;
		if (st.corked && --st.corked === 0 && !st.writing) unbuffer(this, st);
	};
	W.setDefaultEncoding = function setDefaultEncoding(encoding) {
		if (!Buffer.isEncoding(encoding)) throw err(TypeError, "ERR_UNKNOWN_ENCODING", `Unknown encoding: ${encoding}`);
		this._writableState.defaultEncoding = String(encoding).toLowerCase();
		return this;
	};
	W._write = function (chunk, encoding, cb) {
		if (typeof this._writev !== "function") throw notImplemented("_write()");
		this._writev([{ chunk, encoding }], cb);
	};
	W._writev = null;
	W.end = function end(chunk, encoding, cb) {
		const st = this._writableState;
		if (typeof chunk === "function") [cb, chunk, encoding] = [chunk, null, null];
		else if (typeof encoding === "function") [cb, encoding] = [encoding, null];
		let e;
		if (chunk !== null && chunk !== undefined) {
			const out = accept(this, chunk, encoding);
			if (out instanceof Error) e = out;
		}
		if (st.corked) {
			st.corked = 1;
			this.uncork();
		}
		if (e) {
		} else if (!st.errored && !st.ending) {
			st.ending = true;
			maybeFinish(this, st, true);
			st.ended = true;
		} else if (st.finished) e = err(Error, "ERR_STREAM_ALREADY_FINISHED", "Cannot call end after a stream was finished");
		else if (st.destroyed) e = destroyedErr("end");
		if (typeof cb === "function") {
			if (e) nextTick(cb, e);
			else if (st.finished) nextTick(cb);
			else st[kOnFinished].push(cb);
		}
		return this;
	};
	W.destroy = function (e, cb) {
		const st = this._writableState;
		if (!st.destroyed && (st.buffered.length || st[kOnFinished].length)) nextTick(dropBuffer, st);
		return destroy.call(this, e, cb);
	};
	W._undestroy = undestroy;
	W._destroy = function (e, cb) {
		cb(e);
	};
	W[Symbol.for("nodejs.rejection")] = function (e) {
		this.destroy(e);
	};
	W[Symbol.asyncDispose ?? "asyncDispose"] = R[Symbol.asyncDispose ?? "asyncDispose"];
	const ofWrite = (name, get) => field(W, name, function () {
		return this._writableState ? get(this._writableState) : undefined;
	});
	field(W, "writable", function () {
		const w = this._writableState;
		return !!w && w.writable !== false && !w.destroyed && !w.errored && !w.ending && !w.ended;
	}, function (v) {
		if (this._writableState) this._writableState.writable = !!v;
	});
	field(W, "destroyed", function () { return this._writableState?.destroyed ?? false; }, function (v) {
		if (this._writableState) this._writableState.destroyed = v;
	});
	ofWrite("closed", (w) => w.closed);
	ofWrite("errored", (w) => w.errored);
	ofWrite("writableFinished", (w) => w.finished);
	ofWrite("writableEnded", (w) => w.ending);
	ofWrite("writableObjectMode", (w) => w.objectMode);
	ofWrite("writableBuffer", (w) => w.getBuffer());
	ofWrite("writableNeedDrain", (w) => !w.destroyed && !w.ending && w.needDrain);
	ofWrite("writableHighWaterMark", (w) => w.highWaterMark);
	ofWrite("writableCorked", (w) => w.corked);
	ofWrite("writableLength", (w) => w.length);
	ofWrite("writableAborted", (w) => !!(w.writable !== false && (w.destroyed || w.errored) && !w.finished));
	Writable.WritableState = WritableState;
	Writable.fromWeb = (web, opts = {}) => {
		const writer = web.getWriter();
		return new Writable({
			highWaterMark: opts.highWaterMark,
			objectMode: opts.objectMode ?? false,
			decodeStrings: opts.decodeStrings,
			signal: opts.signal,
			write(chunk, _encoding, cb) {
				writer.ready.then(() => writer.write(chunk)).then(() => cb(), cb);
			},
			final(cb) {
				writer.close().then(() => cb(), cb);
			},
			destroy(e, cb) {
				if (!e) return void cb(e);
				const done = () => cb(e);
				writer.abort(e).then(done, done);
			},
		});
	};
	Writable.toWeb = (s) => {
		let ready;
		s.on("drain", () => ready?.());
		return new WritableStream(
			{
				start(c) {
					finished(s, { readable: false }, (e) => {
						if (e) c.error(e);
					});
				},
				write(chunk) {
					if (s.writableNeedDrain || !s.write(chunk)) return new Promise((r) => (ready = r));
				},
				abort: (reason) => giveUp(s, reason),
				close: () => new Promise((resolve, reject) => s.end((e) => (e ? reject(e) : resolve()))),
			},
			s.writableObjectMode ? { highWaterMark: s.writableHighWaterMark } : { highWaterMark: s.writableHighWaterMark, size: (c) => c.byteLength ?? c.length ?? 1 },
		);
	};

	// ---- Duplex and Transform
	function Duplex(opts) {
		if (!(this instanceof Duplex)) return new Duplex(opts);
		this.allowHalfOpen = opts?.allowHalfOpen !== false;
		const { construct: own, signal, ...rest } = opts ?? {};
		// Both halves start once `_construct` is done.
		if (typeof own === "function") this._construct = own;
		Readable.call(this, opts ? rest : opts);
		Writable.call(this, opts ? rest : opts);
		if (opts?.readable === false) {
			Object.assign(this._readableState, { readable: false, ended: true, endEmitted: true });
		}
		if (opts?.writable === false) {
			Object.assign(this._writableState, { writable: false, ending: true, ended: true, finished: true });
		}
		if (signal) addAbortSignal(signal, this);
	}
	Object.setPrototypeOf(Duplex.prototype, Readable.prototype);
	Object.setPrototypeOf(Duplex, Readable);
	for (const k of Reflect.ownKeys(W)) if (!(k in Duplex.prototype) || ["_write", "_writev", "write", "end"].includes(k)) Object.defineProperty(Duplex.prototype, k, Object.getOwnPropertyDescriptor(W, k));
	Duplex.prototype.destroy = W.destroy;
	field(Duplex.prototype, "destroyed", function () {
		return !!(this._readableState && this._writableState && this._readableState.destroyed && this._writableState.destroyed);
	}, function (v) {
		if (this._readableState && this._writableState) this._readableState.destroyed = this._writableState.destroyed = v;
	});
	field(Duplex.prototype, "closed", function () { return !!(this._readableState?.closed || this._writableState?.closed); });
	field(Duplex.prototype, "errored", function () { return this._readableState?.errored ?? this._writableState?.errored ?? null; });
	function Transform(opts) {
		if (!(this instanceof Transform)) return new Transform(opts);
		// One that keeps nothing to read keeps nothing written either.
		if (opts && highOf(this, opts, "readableHighWaterMark", true) === 0) opts = { ...opts, highWaterMark: null, readableHighWaterMark: 0, writableHighWaterMark: opts.writableHighWaterMark || 0 };
		Duplex.call(this, opts);
		this._readableState.sync = false;
		this[kCallback] = null;
		if (opts) {
			if (typeof opts.transform === "function") this._transform = opts.transform;
			if (typeof opts.flush === "function") this._flush = opts.flush;
		}
		this.on("prefinish", () => {
			// One with a `_final` of its own is flushed here.
			if (this._final !== lastly) lastly.call(this);
		});
	}
	Object.setPrototypeOf(Transform.prototype, Duplex.prototype);
	Object.setPrototypeOf(Transform, Duplex);
	function lastly(cb) {
		if (typeof this._flush !== "function" || this.destroyed) {
			this.push(null);
			cb?.();
			return;
		}
		this._flush((e, data) => {
			if (e) return void (cb ? cb(e) : this.destroy(e));
			if (data !== null && data !== undefined) this.push(data);
			this.push(null);
			cb?.();
		});
	}
	Transform.prototype._final = lastly;
	Transform.prototype._transform = function () {
		throw notImplemented("_transform()");
	};
	Transform.prototype._write = function (chunk, encoding, cb) {
		const r = this._readableState;
		const n = r.length;
		this._transform(chunk, encoding, (e, out) => {
			if (e) return void cb(e);
			if (out !== null && out !== undefined) this.push(out);
			if (r.ended) nextTick(cb);
			else if (this._writableState.ended || n === r.length || r.length < r.highWaterMark) cb();
			else this[kCallback] = cb;
		});
	};
	Transform.prototype._read = function () {
		const cb = this[kCallback];
		if (!cb) return;
		this[kCallback] = null;
		cb();
	};
	function PassThrough(opts) {
		if (!(this instanceof PassThrough)) return new PassThrough(opts);
		Transform.call(this, opts);
	}
	Object.setPrototypeOf(PassThrough.prototype, Transform.prototype);
	Object.setPrototypeOf(PassThrough, Transform);
	PassThrough.prototype._transform = function (chunk, _encoding, cb) {
		cb(null, chunk);
	};
	// A stream over two halves of something else: what is written goes to
	// `into`, what is read comes from `out`.
	const joinHalves = (into, out, opts) => {
		let onread = null;
		let ondrain = null;
		let onfinish = null;
		const d = new Duplex({ objectMode: !!(out?.readableObjectMode || into?.writableObjectMode), readable: !!out, writable: !!into, ...opts });
		const over = (e) => {
			const cb = onfinish;
			onfinish = null;
			if (cb) cb(e);
			else if (e) d.destroy(e);
		};
		if (into) {
			finished(into, { readable: false }, over);
			d._write = (chunk, encoding, cb) => {
				if (into.write(chunk, encoding)) cb();
				else ondrain = cb;
			};
			d._final = (cb) => {
				into.end();
				onfinish = cb;
			};
			into.on("drain", () => {
				const cb = ondrain;
				ondrain = null;
				cb?.();
			});
		}
		if (out) {
			finished(out, { writable: false }, (e) => {
				if (e) d.destroy(e);
				else d.push(null);
			});
			const pump = () => {
				for (;;) {
					const chunk = out.read();
					if (chunk === null) return void (onread = pump);
					if (!d.push(chunk)) return;
				}
			};
			d._read = pump;
			out.on("readable", () => {
				const cb = onread;
				onread = null;
				cb?.();
			});
		}
		d._destroy = (e, cb) => {
			onread = null;
			ondrain = null;
			giveUp(into, e);
			giveUp(out, e);
			cb(e);
		};
		return d;
	};
	Duplex.from = (body) => {
		if (body instanceof Duplex) return body;
		if (isStream(body)) return joinHalves(canWrite(body) ? body : null, canRead(body) ? body : null);
		if (typeof body?.getReader === "function") return Duplex.from(Readable.fromWeb(body));
		if (typeof body?.getWriter === "function") return Duplex.from(Writable.fromWeb(body));
		if (typeof body === "function") {
			const into = new PassThrough({ objectMode: true });
			const out = body(iterate(into), { signal: new AbortController().signal });
			if (isIterable(out)) return joinHalves(into, from(Readable, out, { objectMode: true }), { objectMode: true });
			if (typeof out?.then === "function") {
				const none = new PassThrough({ objectMode: true }).resume();
				Promise.resolve(out).then(
					(v) => (v !== undefined && v !== null ? none.destroy(err(TypeError, "ERR_INVALID_RETURN_VALUE", "Expected nully to be returned from the body function")) : none.end()),
					(e) => none.destroy(e),
				);
				return joinHalves(into, none, { objectMode: true });
			}
			throw err(TypeError, "ERR_INVALID_RETURN_VALUE", "Expected Iterable, AsyncIterable or AsyncFunction to be returned from the body function");
		}
		if (typeof g.Blob === "function" && body instanceof g.Blob) return Duplex.from(Readable.fromWeb(body.stream()));
		if (isIterable(body)) return from(Duplex, body, { objectMode: true, writable: false });
		if (body && (body.readable || body.writable)) {
			const half = (v, Kind) => (v === undefined || v === null ? null : isStream(v) ? v : typeof v.getReader === "function" ? Readable.fromWeb(v) : typeof v.getWriter === "function" ? Writable.fromWeb(v) : Kind.from(v));
			return joinHalves(half(body.writable, Duplex), half(body.readable, Readable));
		}
		if (typeof body?.then === "function")
			return from(
				Duplex,
				(async function* () {
					const v = await body;
					if (v !== undefined && v !== null) yield v;
				})(),
				{ objectMode: true, writable: false },
			);
		throw N.argType("stream", "of type function or an instance of Blob, ReadableStream, WritableStream, Stream, Iterable, AsyncIterable, Promise or { readable, writable } pair", body);
	};
	Duplex.fromWeb = (pair, opts) => joinHalves(Writable.fromWeb(pair.writable, opts), Readable.fromWeb(pair.readable, opts), opts);
	Duplex.toWeb = (d) => ({ readable: Readable.toWeb(d), writable: Writable.toWeb(d) });

	// ---- pipeline
	const pump = async (iterable, into, done, ends) => {
		let e = null;
		let wake = null;
		const resume = (e2) => {
			if (e2) e = e2;
			const cb = wake;
			wake = null;
			cb?.();
		};
		const room = () =>
			new Promise((resolve, reject) => {
				if (e) reject(e);
				else wake = () => (e ? reject(e) : resolve());
			});
		into.on("drain", resume);
		const clean = finished(into, { readable: false }, resume);
		try {
			if (into.writableNeedDrain) await room();
			for await (const chunk of iterable) if (!into.write(chunk)) await room();
			if (ends) {
				into.end();
				await room();
			}
			done();
		} catch (e2) {
			done(e ?? e2);
		} finally {
			clean();
			into.off("drain", resume);
		}
	};
	const pipelineOf = (list, callback, opts) => {
		if (list.length === 1 && Array.isArray(list[0])) [list] = list;
		if (list.length < 2) throw err(TypeError, "ERR_MISSING_ARGS", 'The "streams" argument must be specified');
		list = list.map((s) => (typeof s?.getReader === "function" ? Readable.fromWeb(s, { objectMode: true }) : typeof s?.getWriter === "function" ? Writable.fromWeb(s, { objectMode: true }) : isWeb(s) ? Duplex.fromWeb(s, { objectMode: true }) : s));
		const stop = new AbortController();
		const { signal } = stop;
		const ends = opts?.end !== false;
		const onAbort = () => overAll(N.abortError(opts.signal.reason));
		let unlisten = nop;
		if (opts?.signal) {
			if (opts.signal.aborted) nextTick(onAbort);
			else unlisten = N.onAbort(opts.signal, onAbort);
		}
		let error;
		let value;
		let open = 0;
		let told = false;
		const wreck = [];
		const tidy = [];
		const overAll = (e, final) => {
			if (e && (!error || error.code === "ERR_STREAM_PREMATURE_CLOSE")) error = e;
			if (!error && !final) return;
			while (wreck.length) wreck.shift()(error);
			unlisten();
			stop.abort();
			if (!final || told) return;
			told = true;
			if (!error) for (const fn of tidy) fn();
			nextTick(callback, error, value);
		};
		const done = (e) => overAll(e, --open === 0);
		const breakable = (s, reading, writing) => {
			let finishedIt = false;
			s.on("close", () => void (finishedIt = true));
			const clean = finished(s, { readable: reading, writable: writing }, (e) => void (finishedIt = !e));
			wreck.push((e) => {
				if (finishedIt) return;
				finishedIt = true;
				giveUp(s, e || destroyedErr("pipe"));
			});
			return clean;
		};
		let at;
		list.forEach((s, i) => {
			const last = i === list.length - 1;
			const reading = !last;
			const closes = reading || ends;
			if (isStream(s)) {
				if (closes) {
					const clean = breakable(s, reading, i > 0);
					if (canRead(s) && last) tidy.push(clean);
				}
				const onerror = (e) => {
					if (e && e.name !== "AbortError" && e.code !== "ERR_STREAM_PREMATURE_CLOSE") overAll(e, false);
				};
				s.on("error", onerror);
				if (canRead(s) && last) tidy.push(() => s.removeListener("error", onerror));
			}
			if (i === 0) {
				at = typeof s === "function" ? s({ signal }) : isIterable(s) || isStream(s) ? s : Duplex.from(s);
				if (!isIterable(at) && !isStream(at)) throw err(TypeError, "ERR_INVALID_RETURN_VALUE", `Expected Iterable, AsyncIterable or Stream to be returned from the "source" function`);
				return;
			}
			if (typeof s === "function") {
				at = s(isStream(at) && !(at instanceof Readable) ? iterate(Readable.wrap(at)) : at, { signal });
				if (reading) {
					if (!isIterable(at)) throw err(TypeError, "ERR_INVALID_RETURN_VALUE", `Expected AsyncIterable to be returned from the "transform[${i - 1}]" function`);
					return;
				}
				const pt = new PassThrough({ objectMode: true });
				if (typeof at?.then === "function") {
					open++;
					at.then(
						(v) => {
							value = v;
							if (v !== null && v !== undefined) pt.write(v);
							if (closes) pt.end();
							nextTick(done);
						},
						(e) => {
							pt.destroy(e);
							nextTick(done, e);
						},
					);
				} else if (isIterable(at)) {
					open++;
					pump(at, pt, done, closes);
				} else throw err(TypeError, "ERR_INVALID_RETURN_VALUE", 'Expected AsyncIterable or Promise to be returned from the "destination" function');
				at = pt;
				tidy.push(breakable(pt, false, true));
				return;
			}
			if (!isStream(s)) {
				at = Duplex.from(s);
				return;
			}
			if (isStream(at)) {
				open += 2;
				const src = at;
				let ended = false;
				s.on("close", () => {
					if (!ended) overAll(premature(), false);
				});
				src.pipe(s, { end: false });
				if (closes) {
					const endIt = () => {
						ended = true;
						s.end();
					};
					if (readDone(src)) nextTick(endIt);
					else src.once("end", endIt);
				} else done();
				finished(src, { readable: true, writable: false }, (e) => {
					const r = src._readableState;
					if (e?.code === "ERR_STREAM_PREMATURE_CLOSE" && r?.ended && !r.errored && !r.errorEmitted) src.once("end", () => done()).once("error", done);
					else done(e);
				});
				const clean = finished(s, { readable: false, writable: true }, done);
				if (canRead(s) && last) tidy.push(clean);
			} else {
				open++;
				pump(at, s, done, closes);
			}
			at = s;
		});
		return at;
	};
	const once = (fn) => {
		let called = false;
		return (...a) => {
			if (called) return;
			called = true;
			fn(...a);
		};
	};
	const pipeline = (...list) => {
		const cb = list.pop();
		if (typeof cb !== "function") throw N.argType("streams[stream.length - 1]", "of type function", cb);
		return pipelineOf(list, once(cb));
	};
	const compose = (...list) => {
		if (list.length > 1 && (list.at(-1) === undefined || (Object.getPrototypeOf(list.at(-1) ?? 0) === Object.prototype && !isStream(list.at(-1))))) list.pop();
		if (list.length === 0) throw err(TypeError, "ERR_MISSING_ARGS", 'The "streams" argument must be specified');
		if (list.length === 1) return Duplex.from(list[0]);
		const streams = list.map((s) => (isStream(s) ? s : Duplex.from(s)));
		const d = joinHalves(canWrite(streams[0]) ? streams[0] : null, canRead(streams.at(-1)) ? streams.at(-1) : null, { objectMode: true });
		pipelineOf(streams, (e) => {
			if (e) d.destroy(e);
		});
		return d;
	};
	const addAbortSignal = (signal, s) => {
		if (typeof signal !== "object" || !("aborted" in signal)) throw N.argType("signal", "an instance of AbortSignal", signal);
		const stop = () => s.destroy(N.abortError(signal.reason));
		if (signal.aborted) nextTick(stop);
		else {
			const forget = N.onAbort(signal, stop);
			nextTick(() => finished(s, forget));
		}
		return s;
	};
	const promises = {
		finished: (s, opts) =>
			new Promise((resolve, reject) => {
				const clean = finished(s, opts, (e) => {
					if (opts?.cleanup) clean();
					e ? reject(e) : resolve();
				});
			}),
		pipeline: (...list) =>
			new Promise((resolve, reject) => {
				const last = list.at(-1);
				const opts = last && typeof last === "object" && !isStream(last) && !isIterable(last) && !isWeb(last) ? list.pop() : undefined;
				pipelineOf(list, once((e, v) => (e ? reject(e) : resolve(v))), opts);
			}),
	};
	Object.assign(Stream, {
		Stream,
		Readable,
		Writable,
		Duplex,
		Transform,
		PassThrough,
		pipeline,
		finished,
		compose,
		addAbortSignal,
		promises,
		destroy: giveUp,
		isReadable: (s) => (s && typeof s.readable === "boolean" ? s.readable && !readDone(s, false) : s ? null : false),
		isWritable: (s) => (s && typeof s.writable === "boolean" ? s.writable : s ? null : false),
		isErrored: (s) => !!(s && (s._readableState?.errored || s._writableState?.errored)),
		isDisturbed: (s) => !!(s && (s.locked ?? (s.readableDidRead || s.readableAborted))),
		isDestroyed: (s) => (isStream(s) ? !!s.destroyed : null),
		getDefaultHighWaterMark: (objects) => (objects ? defaults.objects : defaults.bytes),
		setDefaultHighWaterMark: (objects, n) => void (defaults[objects ? "objects" : "bytes"] = n),
		_isUint8Array: (v) => v instanceof Uint8Array,
		_isArrayBufferView: (v) => ArrayBuffer.isView(v),
		_uint8ArrayToBuffer: (v) => Buffer.from(v.buffer, v.byteOffset, v.byteLength),
	});
	promisified(pipeline, promises.pipeline);
	promisified(finished, promises.finished);
	function promisified(fn, as) {
		Object.defineProperty(fn, Symbol.for("nodejs.util.promisify.custom"), { value: as, configurable: true });
	}
	N.stream = Stream;
})();
