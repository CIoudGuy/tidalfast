// Node's `zlib` for plugins' native code, on the native streams of
// src/luna/zlib.rs. As in Node, a stream keeps its window for as long as it
// lives (`ws` packs all messages of a connection with one), and what it gives
// comes in pieces of `chunkSize`, no faster than it is taken.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const { Buffer, nextTick } = N;
	const { Transform, finished } = N.stream;
	const native = L.zlib;

	const constants = {
		Z_NO_FLUSH: 0, Z_PARTIAL_FLUSH: 1, Z_SYNC_FLUSH: 2, Z_FULL_FLUSH: 3, Z_FINISH: 4, Z_BLOCK: 5,
		Z_OK: 0, Z_STREAM_END: 1, Z_NEED_DICT: 2, Z_ERRNO: -1, Z_STREAM_ERROR: -2, Z_DATA_ERROR: -3, Z_MEM_ERROR: -4, Z_BUF_ERROR: -5, Z_VERSION_ERROR: -6,
		Z_NO_COMPRESSION: 0, Z_BEST_SPEED: 1, Z_BEST_COMPRESSION: 9, Z_DEFAULT_COMPRESSION: -1,
		Z_FILTERED: 1, Z_HUFFMAN_ONLY: 2, Z_RLE: 3, Z_FIXED: 4, Z_DEFAULT_STRATEGY: 0,
		ZLIB_VERNUM: 4897, DEFLATE: 1, INFLATE: 2, GZIP: 3, GUNZIP: 4, DEFLATERAW: 5, INFLATERAW: 6, UNZIP: 7, BROTLI_DECODE: 8, BROTLI_ENCODE: 9,
		Z_MIN_WINDOWBITS: 8, Z_MAX_WINDOWBITS: 15, Z_DEFAULT_WINDOWBITS: 15, Z_MIN_CHUNK: 64, Z_MAX_CHUNK: Infinity, Z_DEFAULT_CHUNK: 16384,
		Z_MIN_MEMLEVEL: 1, Z_MAX_MEMLEVEL: 9, Z_DEFAULT_MEMLEVEL: 8, Z_MIN_LEVEL: -1, Z_MAX_LEVEL: 9, Z_DEFAULT_LEVEL: -1,
		BROTLI_OPERATION_PROCESS: 0, BROTLI_OPERATION_FLUSH: 1, BROTLI_OPERATION_FINISH: 2, BROTLI_OPERATION_EMIT_METADATA: 3,
		BROTLI_PARAM_MODE: 0, BROTLI_MODE_GENERIC: 0, BROTLI_MODE_TEXT: 1, BROTLI_MODE_FONT: 2, BROTLI_DEFAULT_MODE: 0,
		BROTLI_PARAM_QUALITY: 1, BROTLI_MIN_QUALITY: 0, BROTLI_MAX_QUALITY: 11, BROTLI_DEFAULT_QUALITY: 11,
		BROTLI_PARAM_LGWIN: 2, BROTLI_MIN_WINDOW_BITS: 10, BROTLI_MAX_WINDOW_BITS: 24, BROTLI_LARGE_MAX_WINDOW_BITS: 30, BROTLI_DEFAULT_WINDOW: 22,
		BROTLI_PARAM_LGBLOCK: 3, BROTLI_MIN_INPUT_BLOCK_BITS: 16, BROTLI_MAX_INPUT_BLOCK_BITS: 24,
		BROTLI_PARAM_DISABLE_LITERAL_CONTEXT_MODELING: 4, BROTLI_PARAM_SIZE_HINT: 5, BROTLI_PARAM_LARGE_WINDOW: 6, BROTLI_PARAM_NPOSTFIX: 7, BROTLI_PARAM_NDIRECT: 8,
		BROTLI_DECODER_PARAM_DISABLE_RING_BUFFER_REALLOCATION: 0, BROTLI_DECODER_PARAM_LARGE_WINDOW: 1,
	};
	const codes = {};
	for (const k of ["Z_OK", "Z_STREAM_END", "Z_NEED_DICT", "Z_ERRNO", "Z_STREAM_ERROR", "Z_DATA_ERROR", "Z_MEM_ERROR", "Z_BUF_ERROR", "Z_VERSION_ERROR"]) {
		codes[k] = constants[k];
		codes[constants[k]] = k;
	}

	// The most unpacked data given in one piece (`MAX_OUTPUT` in zlib.rs).
	const MOST = 64 * 1024 * 1024;
	const tooLarge = (most) => N.error(RangeError, "ERR_BUFFER_TOO_LARGE", `Cannot create a Buffer larger than ${most} bytes`);
	const outside = (name, want, v) => N.error(RangeError, "ERR_OUT_OF_RANGE", `The value of "${name}" is out of range. It must be ${want}. Received ${N.inspect(v)}`);
	const isGiven = (v, name) => {
		if (v === undefined || Number.isNaN(v)) return false;
		if (typeof v !== "number") throw N.argType(name, "of type number", v);
		if (!Number.isFinite(v)) throw outside(name, "a finite number", v);
		return true;
	};
	const within = (v, name, low, high, fallback) => {
		if (!isGiven(v, name)) return fallback;
		if (v < low || v > high) throw outside(name, `>= ${low} and <= ${high}`, v);
		return v;
	};
	const bytesOf = (v, name, strings) => {
		if (strings && typeof v === "string") return Buffer.from(v);
		if (ArrayBuffer.isView(v)) return Buffer.from(v.buffer, v.byteOffset, v.byteLength);
		if (N.util.types.isAnyArrayBuffer(v)) return Buffer.from(v);
		throw N.argType(name, `${strings ? "of type string or " : ""}an instance of Buffer, TypedArray, DataView, or ArrayBuffer`, v);
	};
	const answered = (r) => {
		if (r !== null && typeof r[0] === "string") {
			const e = new Error(r[0]);
			throw Object.assign(e, { errno: r[1], code: r[2] });
		}
		return r;
	};

	// The native stream, as Node's binding shows it: `writeSync` is what
	// packages that unpack by hand (pngjs) call.
	class Handle {
		#stream;
		#told;
		constructor(mode, o, told) {
			const { level = -1, window = 15, memory = 8, strategy = 0, dictionary } = o;
			this.#stream = answered(native.open(mode, level, window, memory, strategy, dictionary?.length ? dictionary.buffer.slice(dictionary.byteOffset, dictionary.byteOffset + dictionary.length) : null));
			this.#told = told;
		}
		// Up to `most` bytes as a Buffer, what was left unread, whether the room
		// was filled.
		step(flush, chunk, offset, length, most) {
			if (!this.#stream) throw new Error("zlib binding closed");
			const r = answered(this.#stream.step(chunk.buffer, chunk.byteOffset + offset, length, flush, most));
			r[0] = Buffer.from(r[0]);
			return r;
		}
		writeSync(flush, chunk, offset, length, out, outOffset, room) {
			let r;
			try {
				r = this.step(flush, chunk ?? NONE, offset, length, room);
			} catch (e) {
				return void broke(this.#told, e);
			}
			out.set(r[0], outOffset);
			this.#told._writeState[0] = room - r[0].length;
			this.#told._writeState[1] = r[1];
		}
		reset() {
			answered(this.#stream.reset());
		}
		params(level) {
			this.#stream.level(level);
		}
		close() {
			this.#stream?.close?.();
			this.#stream = null;
		}
	}

	const NONE = Buffer.alloc(0);
	const kFlush = Symbol("kFlushFlag");
	const kError = Symbol("kError");
	const kGiven = Symbol("kGiven");
	const kBusy = Symbol("kBusy");
	const broke = (self, e) => {
		self.destroy(e);
		self[kError] = e;
	};
	const shut = (self) => {
		self._handle?.close();
		self._handle = null;
	};
	// Long work lets other things have their turn.
	const inTurn = (self, fn) => void L.internalTimeout(() => L.runAs(L.ownerOf(self), fn), 0);
	const later = (self, size, fn) => {
		self[kGiven] += size;
		if (self[kGiven] < 1048576) return void nextTick(fn);
		self[kGiven] = 0;
		inTurn(self, fn);
	};

	function ZlibBase(opts, handle, flushes, top) {
		let [flush, finishFlush, fullFlush] = flushes;
		let chunkSize = constants.Z_DEFAULT_CHUNK;
		let most = MOST;
		if (opts) {
			if (isGiven(opts.chunkSize, "options.chunkSize")) {
				chunkSize = opts.chunkSize;
				if (chunkSize < 64) throw outside("options.chunkSize", ">= 64", chunkSize);
			}
			flush = within(opts.flush, "options.flush", 0, top, flush);
			finishFlush = within(opts.finishFlush, "options.finishFlush", 0, top, finishFlush);
			most = Math.min(MOST, within(opts.maxOutputLength, "options.maxOutputLength", 1, Number.MAX_SAFE_INTEGER, MOST));
			if (opts.encoding || opts.objectMode || opts.writableObjectMode) opts = { ...opts, encoding: null, objectMode: false, writableObjectMode: false };
		}
		Transform.call(this, { autoDestroy: true, ...opts });
		this[kError] = null;
		L.setOwner(this, L.currentPlugin());
		this[kGiven] = 0;
		this.bytesWritten = 0;
		this._handle = handle;
		this._outOffset = 0;
		this._chunkSize = chunkSize;
		this._defaultFlushFlag = flush;
		this._finishFlushFlag = finishFlush;
		this._defaultFullFlushFlag = fullFlush;
		this._top = top;
		this._info = opts?.info;
		this._maxOutputLength = most;
	}
	Object.setPrototypeOf(ZlibBase.prototype, Transform.prototype);
	Object.setPrototypeOf(ZlibBase, Transform);
	const P = ZlibBase.prototype;
	const lazy = (name, make) =>
		Object.defineProperty(P, name, {
			configurable: true,
			get() {
				const value = make(this);
				Object.defineProperty(this, name, { value, writable: true, enumerable: true, configurable: true });
				return value;
			},
			set(value) {
				Object.defineProperty(this, name, { value, writable: true, enumerable: true, configurable: true });
			},
		});
	// Only for those who use the handle themselves.
	lazy("_outBuffer", (self) => Buffer.allocUnsafe(self._chunkSize));
	lazy("_writeState", () => new Uint32Array(2));
	Object.defineProperty(P, "_closed", { configurable: true, enumerable: true, get() { return !this._handle; } });

	// A piece of input, until all of it is read and all it gives is taken.
	const work = (self, chunk, flush, over) => {
		const handle = self._handle;
		if (!handle) return void nextTick(over);
		self[kBusy] = true;
		const cb = () => {
			self[kBusy] = false;
			over();
		};
		let offset = 0;
		let left = chunk.byteLength;
		const step = () => {
			let r;
			try {
				r = handle.step(flush, chunk, offset, left, self._chunkSize - self._outOffset);
			} catch (e) {
				return inTurn(self, () => broke(self, e));
			}
			later(self, r[0].length, () => took(r));
		};
		const took = ([out, rest, full]) => {
			if (self.destroyed) return cb();
			self.bytesWritten += left - rest;
			offset += left - rest;
			left = rest;
			let more = true;
			if (out.length) {
				self._outOffset += out.length;
				more = self.push(out);
				if (self.destroyed) return cb();
			}
			if (full || self._outOffset >= self._chunkSize) self._outOffset = 0;
			if (full) {
				if (more) return step();
				// Goes on once what is there has been read.
				const read = self._read;
				self._read = (n) => {
					self._read = read;
					step();
					self._read(n);
				};
				return;
			}
			// What follows the end of the stream belongs to something else.
			if (left > 0) self.push(null);
			cb();
		};
		step();
	};
	// All of it at once. The stream is used up by it.
	const workSync = (self, chunk, flush) => {
		const parts = [];
		const most = self._maxOutputLength;
		let size = 0;
		let offset = 0;
		let left = chunk.byteLength;
		for (;;) {
			let r;
			try {
				if (self[kError]) throw self[kError];
				r = self._handle.step(flush, chunk, offset, left, most + 1 - size);
			} catch (e) {
				shut(self);
				throw e;
			}
			const [out, rest, full] = r;
			offset += left - rest;
			left = rest;
			if (out.length) parts.push(out);
			size += out.length;
			if (size > most) {
				shut(self);
				throw tooLarge(most);
			}
			if (!full) break;
		}
		self.bytesWritten = offset;
		shut(self);
		return parts.length === 1 ? parts[0] : Buffer.concat(parts, size);
	};

	const zlibOrder = [constants.Z_NO_FLUSH, constants.Z_BLOCK, constants.Z_PARTIAL_FLUSH, constants.Z_SYNC_FLUSH, constants.Z_FULL_FLUSH, constants.Z_FINISH];
	const brotliOrder = [constants.BROTLI_OPERATION_PROCESS, constants.BROTLI_OPERATION_EMIT_METADATA, constants.BROTLI_OPERATION_FLUSH, constants.BROTLI_OPERATION_FINISH];
	const stronger = (self, a, b) => {
		const order = self._top === constants.BROTLI_OPERATION_EMIT_METADATA ? brotliOrder : zlibOrder;
		return order.indexOf(a) > order.indexOf(b) ? a : b;
	};
	Object.assign(P, {
		reset() {
			if (!this._handle) throw N.error(N.assert.AssertionError, "ERR_ASSERTION", "zlib binding closed");
			if (this[kBusy]) throw new Error("Cannot reset zlib stream while a write is in progress");
			this._handle.reset();
		},
		_flush(cb) {
			this._transform(NONE, "", cb);
		},
		_final(cb) {
			cb();
		},
		flush(kind, cb) {
			if (typeof kind === "function" || (kind === undefined && !cb)) [cb, kind] = [kind, this._defaultFullFlushFlag];
			kind = within(kind, "kind", 0, this._top, this._defaultFullFlushFlag);
			if (this.writableFinished) {
				if (cb) nextTick(cb);
			} else if (this.writableEnded) {
				if (cb) this.once("end", cb);
			} else {
				const mark = Buffer.alloc(0);
				mark[kFlush] = kind;
				this.write(mark, "", cb);
			}
		},
		close(cb) {
			if (cb) finished(this, cb);
			this.destroy();
		},
		_destroy(err, cb) {
			shut(this);
			cb(err);
		},
		_transform(chunk, _encoding, cb) {
			let flush = chunk[kFlush] ?? this._defaultFlushFlag;
			// The last piece carries the ending.
			if (this.writableEnded && this.writableLength === chunk.byteLength) flush = stronger(this, flush, this._finishFlushFlag);
			work(this, chunk, flush, cb);
		},
		_processChunk(chunk, flush, cb) {
			return typeof cb === "function" ? work(this, chunk, flush, cb) : workSync(this, chunk, flush);
		},
	});

	// ---- the classes
	const zlib = {};
	const NORMAL = [constants.Z_NO_FLUSH, constants.Z_FINISH, constants.Z_FULL_FLUSH];
	const BROTLI = [constants.BROTLI_OPERATION_PROCESS, constants.BROTLI_OPERATION_FINISH, constants.BROTLI_OPERATION_FLUSH];
	function Zlib(opts, mode) {
		const o = { level: -1, window: 15, memory: 8, strategy: 0, dictionary: undefined };
		if (opts) {
			const readsHeader = mode === "inflate" || mode === "gunzip" || mode === "unzip";
			// A raw stream with the smallest window: zlib uses the next one.
			if (mode === "deflateRaw" && opts.windowBits === 8) opts = { ...opts, windowBits: 9 };
			o.window = readsHeader && !opts.windowBits ? 0 : within(opts.windowBits, "options.windowBits", mode === "gzip" ? 9 : 8, 15, 15);
			o.level = within(opts.level, "options.level", -1, 9, -1);
			o.memory = within(opts.memLevel, "options.memLevel", 1, 9, 8);
			o.strategy = within(opts.strategy, "options.strategy", 0, 4, 0);
			if (opts.dictionary !== undefined) o.dictionary = bytesOf(opts.dictionary, "options.dictionary");
		}
		ZlibBase.call(this, opts, new Handle(mode, o, this), NORMAL, constants.Z_BLOCK);
		this._level = o.level;
		this._strategy = o.strategy;
	}
	Object.setPrototypeOf(Zlib.prototype, P);
	Object.setPrototypeOf(Zlib, ZlibBase);
	Zlib.prototype.params = function params(level, strategy, cb) {
		within(level, "level", -1, 9);
		within(strategy, "strategy", 0, 4);
		if (this._level === level && this._strategy === strategy) return void nextTick(cb);
		this.flush(constants.Z_SYNC_FLUSH, (err) => {
			if (!err && !this.destroyed && this._handle) {
				this._handle.params(level, strategy);
				this._level = level;
				this._strategy = strategy;
			}
			cb?.(err);
		});
	};
	function Brotli(opts, mode) {
		for (const [k, v] of Object.entries(opts?.params ?? {})) {
			if (!(k >= 0 && k <= 8)) throw N.error(RangeError, "ERR_BROTLI_INVALID_PARAM", `${k} is not a valid Brotli parameter`);
			if (typeof v !== "number" && typeof v !== "boolean") throw N.argType("options.params[key]", "of type number", v);
		}
		ZlibBase.call(this, opts, new Handle(mode, {}, this), BROTLI, constants.BROTLI_OPERATION_EMIT_METADATA);
	}
	Object.setPrototypeOf(Brotli.prototype, Zlib.prototype);
	Object.setPrototypeOf(Brotli, Zlib);

	// `zlib.gunzip(buffer, [options], callback)` and `zlib.gunzipSync(…)`.
	const whole = (C) => (buffer, opts, cb) => {
		if (typeof opts === "function") [cb, opts] = [opts, {}];
		if (typeof cb !== "function") throw N.argType("callback", "of type function", cb);
		const engine = new C(opts);
		let input = bytesOf(buffer, "chunk", true);
		const parts = [];
		let size = 0;
		let offset = 0;
		let flush = engine._defaultFlushFlag;
		const done = (err, value) => {
			shut(engine);
			if (err) cb(err);
			else cb(null, engine._info ? { buffer: value, engine } : value);
		};
		const step = () => {
			let r;
			try {
				r = engine._handle.step(flush, input, offset, input.length - offset, Math.min(1048576, engine._maxOutputLength + 1 - size));
			} catch (e) {
				return done(e);
			}
			const [out, rest, full] = r;
			engine.bytesWritten += input.length - offset - rest;
			offset = input.length - rest;
			if (out.length) parts.push(out);
			size += out.length;
			if (size > engine._maxOutputLength) return done(tooLarge(engine._maxOutputLength));
			if (full) return later(engine, 1048576, step);
			if (input !== NONE && rest === 0) {
				// All of it is in: the ending, as `end()` gives it to a stream.
				[input, offset, flush] = [NONE, 0, stronger(engine, flush, engine._finishFlushFlag)];
				return step();
			}
			done(null, parts.length === 1 ? parts[0] : Buffer.concat(parts, size));
		};
		later(engine, 0, step);
	};
	const wholeSync = (C) => (buffer, opts) => {
		const engine = new C(opts);
		const out = workSync(engine, bytesOf(buffer, "buffer", true), engine._finishFlushFlag);
		return engine._info ? { buffer: out, engine } : out;
	};
	// Plain functions, which old packages call on their own object.
	const classOf = (name, mode, Base) => {
		const C = function (opts) {
			if (!(this instanceof C)) return new C(opts);
			Base.call(this, opts, mode);
		};
		Object.defineProperty(C, "name", { value: name, configurable: true });
		Object.setPrototypeOf(C.prototype, Base.prototype);
		Object.setPrototypeOf(C, Base);
		return C;
	};
	for (const [name, mode] of [
		["Deflate", "deflate"],
		["Inflate", "inflate"],
		["Gzip", "gzip"],
		["Gunzip", "gunzip"],
		["DeflateRaw", "deflateRaw"],
		["InflateRaw", "inflateRaw"],
		["Unzip", "unzip"],
		["BrotliCompress", "brotliCompress"],
		["BrotliDecompress", "brotliDecompress"],
	]) {
		const C = classOf(name, mode, name.startsWith("Brotli") ? Brotli : Zlib);
		zlib[name] = C;
		zlib[`create${name}`] = (opts) => new C(opts);
		zlib[mode] = whole(C);
		zlib[`${mode}Sync`] = wholeSync(C);
	}
	zlib.crc32 = (data, value = 0) => {
		const bytes = bytesOf(data, "data", true);
		if (typeof value !== "number") throw N.argType("value", "of type number", value);
		return native.crc32(bytes.buffer, bytes.byteOffset, bytes.byteLength, value >>> 0);
	};
	Object.defineProperty(zlib, "constants", { enumerable: true, value: Object.freeze(constants) });
	Object.defineProperty(zlib, "codes", { enumerable: true, value: Object.freeze(codes) });
	for (const [k, value] of Object.entries(constants)) if (!k.startsWith("BROTLI")) Object.defineProperty(zlib, k, { value });
	N.zlib = zlib;
})();
