// Web streams, as the Streams Standard has them: readable (byte streams
// included), writable and transform streams, their strategies, piping, tee
// and iteration, and the text and compression streams built on them. Loaded
// for plugin code, forked processes, workers and plugin windows alike.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const S = Symbol("stream");
	const own = (obj, state) => Object.defineProperty(obj, S, { value: state });
	const noop = () => {};
	const quiet = (p) => {
		p.then(noop, noop);
		return p;
	};
	const defer = () => {
		const d = {};
		d.promise = quiet(
			new Promise((resolve, reject) => {
				d.resolve = resolve;
				d.reject = reject;
			}),
		);
		return d;
	};
	const settled = (fn) => {
		const d = defer();
		fn(d);
		return d;
	};
	const failed = (err) => settled((d) => d.reject(err));
	const tried = (fn, ...args) => {
		try {
			return Promise.resolve(fn(...args));
		} catch (err) {
			return Promise.reject(err);
		}
	};
	const illegal = () => new TypeError("Illegal invocation");
	const isObject = (v) => (typeof v === "object" && v !== null) || typeof v === "function";
	const method = (obj, name) => {
		const fn = obj?.[name];
		if (fn === undefined) return undefined;
		if (typeof fn !== "function") throw new TypeError(`${name} is not a function`);
		return fn.bind(obj);
	};
	const markOf = (strategy, fallback) => {
		if (strategy?.highWaterMark === undefined) return fallback;
		const n = Number(strategy.highWaterMark);
		if (Number.isNaN(n) || n < 0) throw new RangeError("Invalid highWaterMark");
		return n;
	};
	const sizeOf = (strategy) => {
		const fn = strategy?.size;
		if (fn === undefined) return () => 1;
		if (typeof fn !== "function") throw new TypeError("size is not a function");
		return (chunk) => {
			const n = Number(fn(chunk));
			if (Number.isNaN(n) || n < 0 || n === Infinity) throw new RangeError("The return value of a queuing strategy's size function must be a finite, non-NaN, non-negative number");
			return n;
		};
	};
	const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

	class CountQueuingStrategy {
		#mark;
		constructor(init) {
			this.#mark = Number(init.highWaterMark);
		}
		get highWaterMark() {
			return this.#mark;
		}
		get size() {
			return countSize;
		}
	}
	const countSize = Object.defineProperty(() => 1, "name", { value: "size" });
	class ByteLengthQueuingStrategy {
		#mark;
		constructor(init) {
			this.#mark = Number(init.highWaterMark);
		}
		get highWaterMark() {
			return this.#mark;
		}
		get size() {
			return byteSize;
		}
	}
	const byteSize = Object.defineProperty((chunk) => chunk.byteLength, "name", { value: "size" });

	// ---------------------------------------------------------------- readable
	const close = (s) => {
		s.state = "closed";
		const { reader } = s;
		if (!reader) return;
		reader.closed.resolve(undefined);
		if (!reader.byob) for (const q of reader.requests.splice(0)) q.close();
	};
	const fail = (s, err) => {
		s.state = "errored";
		s.error = err;
		const { reader } = s;
		if (!reader) return;
		reader.closed.reject(err);
		for (const q of reader.requests.splice(0)) q.error(err);
	};
	const cancel = (s, reason) => {
		s.disturbed = true;
		if (s.state === "closed") return Promise.resolve();
		if (s.state === "errored") return Promise.reject(s.error);
		close(s);
		if (s.reader?.byob) for (const q of s.reader.requests.splice(0)) q.close(undefined);
		return s.controller.cancel(reason).then(noop);
	};
	// What both kinds of controller share: the queue and when to pull.
	const CLOSED_CONTROLLER = "Invalid state: Controller is already closed";
	class Source {
		constructor(stream, mark, pull, cancelFn) {
			Object.assign(this, { stream, mark, pullFn: pull, cancelFn, queue: [], total: 0, started: false, closing: false, pulling: false, again: false });
		}
		open() {
			return !this.closing && this.stream.state === "readable";
		}
		room() {
			return this.stream.state === "errored" ? null : this.stream.state === "closed" ? 0 : this.mark - this.total;
		}
		begin(startFn, pub) {
			const started = startFn === undefined ? undefined : startFn(pub);
			Promise.resolve(started).then(
				() => {
					this.started = true;
					this.more();
				},
				(err) => this.fail(err),
			);
		}
		more() {
			if (!this.open() || !this.started || !(this.stream.reader?.requests.length > 0 || this.room() > 0)) return;
			if (this.pulling) {
				this.again = true;
				return;
			}
			this.pulling = true;
			tried(this.pullFn, this.pub).then(
				() => {
					this.pulling = false;
					if (this.again) {
						this.again = false;
						this.more();
					}
				},
				(err) => this.fail(err),
			);
		}
		drop() {
			this.queue = [];
			this.total = 0;
			this.pullFn = noop;
		}
		cancel(reason) {
			const { cancelFn } = this;
			this.drop();
			this.cancelFn = noop;
			return tried(cancelFn, reason);
		}
		fail(err) {
			if (this.stream.state !== "readable") return;
			this.drop();
			this.cancelFn = noop;
			fail(this.stream, err);
		}
	}
	class DefaultSource extends Source {
		constructor(stream, mark, size, pull, cancelFn) {
			super(stream, mark, pull, cancelFn);
			this.size = size;
		}
		enqueue(chunk) {
			if (!this.open()) return;
			const { reader } = this.stream;
			if (reader?.requests.length) reader.requests.shift().chunk(chunk);
			else {
				let size;
				try {
					size = this.size(chunk);
				} catch (err) {
					this.fail(err);
					throw err;
				}
				this.queue.push([chunk, size]);
				this.total += size;
			}
			this.more();
		}
		close() {
			if (!this.open()) return;
			this.closing = true;
			if (this.queue.length === 0) {
				this.drop();
				close(this.stream);
			}
		}
		take(q) {
			if (this.queue.length) {
				const [chunk, size] = this.queue.shift();
				this.total = Math.max(0, this.total - size);
				if (this.closing && this.queue.length === 0) {
					this.drop();
					close(this.stream);
				} else this.more();
				q.chunk(chunk);
			} else {
				this.stream.reader.requests.push(q);
				this.more();
			}
		}
	}
	// A byte stream's queue holds stretches of buffers; a read with a buffer
	// of its own ("byob") is filled from them or by the source itself.
	class ByteSource extends Source {
		constructor(stream, mark, pull, cancelFn, auto) {
			super(stream, mark, pull, cancelFn);
			Object.assign(this, { auto, waiting: [], request: null });
		}
		enqueue(view) {
			if (view.byteLength === 0 || view.buffer.byteLength === 0) throw new TypeError("chunk must have a non-zero byteLength");
			if (!this.open()) throw new TypeError(CLOSED_CONTROLLER);
			const { reader } = this.stream;
			this.request?.[S].drop();
			this.request = null;
			if (this.waiting[0]?.auto === "released") this.waiting.shift();
			if (reader && !reader.byob) {
				while (reader.requests.length && this.queue.length) reader.requests.shift().chunk(this.shiftWhole());
				if (reader.requests.length) {
					if (this.waiting.length && this.waiting[0].auto) this.waiting.shift();
					reader.requests.shift().chunk(new Uint8Array(view.buffer, view.byteOffset, view.byteLength));
				} else this.put(view);
			} else {
				this.put(view);
				if (reader) this.fill();
			}
			this.more();
		}
		put(view) {
			this.queue.push({ buffer: view.buffer, at: view.byteOffset, length: view.byteLength });
			this.total += view.byteLength;
		}
		shiftWhole() {
			const e = this.queue.shift();
			this.total -= e.length;
			this.drained();
			return new Uint8Array(e.buffer, e.at, e.length);
		}
		drained() {
			if (this.total === 0 && this.closing) {
				this.drop();
				close(this.stream);
			} else this.more();
		}
		close() {
			if (!this.open()) throw new TypeError(CLOSED_CONTROLLER);
			this.closing = true;
			if (this.total > 0) return;
			const [first] = this.waiting;
			if (first && first.filled % first.unit !== 0) {
				const err = new TypeError("Insufficient bytes to fill elements in the given buffer");
				this.fail(err);
				throw err;
			}
			this.drop();
			close(this.stream);
		}
		fail(err) {
			this.waiting = [];
			super.fail(err);
		}
		cancel(reason) {
			this.request?.[S].drop();
			this.request = null;
			this.waiting = [];
			return super.cancel(reason);
		}
		// Copies what is queued into a waiting buffer: whether it has enough.
		pour(p) {
			let left = Math.min(this.total, p.length - p.filled);
			const whole = p.filled + left - ((p.filled + left) % p.unit);
			const ready = p.filled + left >= p.min;
			if (ready) left = whole - p.filled;
			while (left > 0) {
				const e = this.queue[0];
				const n = Math.min(left, e.length);
				new Uint8Array(p.buffer, p.at + p.filled, n).set(new Uint8Array(e.buffer, e.at, n));
				if (e.length === n) this.queue.shift();
				else {
					e.at += n;
					e.length -= n;
				}
				this.total -= n;
				p.filled += n;
				left -= n;
			}
			return ready;
		}
		viewOf(p) {
			return new p.View(p.buffer, p.at, p.filled / p.unit);
		}
		fill() {
			const { reader } = this.stream;
			while (this.waiting.length && this.total > 0 && this.pour(this.waiting[0])) {
				const p = this.waiting.shift();
				reader.requests.shift()?.chunk(this.viewOf(p));
			}
		}
		take(q) {
			if (this.total > 0) return void q.chunk(this.shiftWhole());
			if (this.auto !== undefined) {
				let buffer;
				try {
					buffer = new ArrayBuffer(this.auto);
				} catch (err) {
					return void q.error(err);
				}
				this.waiting.push({ buffer, at: 0, length: this.auto, filled: 0, min: 1, unit: 1, View: Uint8Array, auto: true });
			}
			this.stream.reader.requests.push(q);
			this.more();
		}
		takeInto(view, min, q) {
			const unit = view.constructor.BYTES_PER_ELEMENT ?? 1;
			const p = { buffer: view.buffer, at: view.byteOffset, length: view.byteLength, filled: 0, min: min * unit, unit, View: view.constructor, auto: false };
			if (this.waiting.length) {
				this.waiting.push(p);
				return void this.stream.reader.requests.push(q);
			}
			if (this.stream.state === "closed") return void q.close(new p.View(p.buffer, p.at, 0));
			if (this.total > 0) {
				if (this.pour(p)) {
					this.drained();
					return void q.chunk(this.viewOf(p));
				}
				if (this.closing) {
					const err = new TypeError("Insufficient bytes to fill elements in the given buffer");
					this.fail(err);
					return void q.error(err);
				}
			}
			this.waiting.push(p);
			this.stream.reader.requests.push(q);
			this.more();
		}
		byobRequest() {
			const [p] = this.waiting;
			if (this.request === null && p !== undefined) this.request = own(Object.create(ReadableStreamBYOBRequest.prototype), new ByobRequest(this, new Uint8Array(p.buffer, p.at + p.filled, p.length - p.filled)));
			return this.request;
		}
		respond(n, buffer) {
			const [p] = this.waiting;
			if (buffer !== undefined) p.buffer = buffer;
			this.request?.[S].drop();
			this.request = null;
			if (this.stream.state === "closed") {
				if (n !== 0) throw new TypeError("bytesWritten must be 0 when calling respond() on a closed stream");
				const { reader } = this.stream;
				while (this.waiting.length) {
					const w = this.waiting.shift();
					if (reader?.byob) reader.requests.shift()?.close(this.viewOf(w));
				}
				return;
			}
			if (n === 0) throw new TypeError("bytesWritten must be greater than 0 when calling respond() on a readable stream");
			if (p.filled + n > p.length) throw new RangeError("bytesWritten out of range");
			p.filled += n;
			if (p.filled < p.min) return void this.more();
			this.waiting.shift();
			const rest = p.filled % p.unit;
			if (rest > 0) {
				this.put(new Uint8Array(p.buffer.slice(p.at + p.filled - rest, p.at + p.filled)));
				p.filled -= rest;
			}
			this.stream.reader?.requests.shift()?.chunk(this.viewOf(p));
			if (this.stream.reader?.byob) this.fill();
			this.more();
		}
	}
	class ByobRequest {
		constructor(source, view) {
			this.source = source;
			this.view = view;
		}
		drop() {
			this.source = null;
			this.view = null;
		}
	}
	class ReadableStreamBYOBRequest {
		constructor() {
			throw new TypeError("Illegal constructor");
		}
		get view() {
			return this[S].view;
		}
		respond(bytesWritten) {
			const { source } = this[S];
			if (source === null) throw new TypeError("This BYOB request has been invalidated");
			source.respond(Number(bytesWritten));
		}
		respondWithNewView(view) {
			const { source } = this[S];
			if (source === null) throw new TypeError("This BYOB request has been invalidated");
			if (!ArrayBuffer.isView(view)) throw new TypeError("You can only respond with array buffer views");
			source.respond(view.byteLength, view.buffer);
		}
	}
	class ReadableStreamDefaultController {
		constructor() {
			throw new TypeError("Illegal constructor");
		}
		get desiredSize() {
			return this[S].room();
		}
		close() {
			if (!this[S].open()) throw new TypeError(CLOSED_CONTROLLER);
			this[S].close();
		}
		enqueue(chunk) {
			if (!this[S].open()) throw new TypeError(CLOSED_CONTROLLER);
			this[S].enqueue(chunk);
		}
		error(err) {
			this[S].fail(err);
		}
	}
	class ReadableByteStreamController {
		constructor() {
			throw new TypeError("Illegal constructor");
		}
		get byobRequest() {
			return this[S].byobRequest();
		}
		get desiredSize() {
			return this[S].room();
		}
		close() {
			this[S].close();
		}
		enqueue(chunk) {
			if (!ArrayBuffer.isView(chunk)) throw new TypeError("chunk must be an ArrayBufferView");
			this[S].enqueue(chunk);
		}
		error(err) {
			this[S].fail(err);
		}
	}
	// A stream made here, without the constructor's rules for its source.
	const makeReadable = (start, pull, cancelFn, mark = 1, size = () => 1) => {
		const stream = Object.create(ReadableStream.prototype);
		const s = { state: "readable", error: undefined, reader: null, disturbed: false, controller: null };
		own(stream, s);
		s.controller = new DefaultSource(s, mark, size, pull ?? noop, cancelFn ?? noop);
		s.controller.pub = own(Object.create(ReadableStreamDefaultController.prototype), s.controller);
		s.controller.begin(start, s.controller.pub);
		return stream;
	};

	const lock = (stream, byob) => {
		const s = stream[S];
		if (s.reader) throw new TypeError("ReadableStream is locked");
		const r = { stream: s, byob, requests: [], closed: defer() };
		s.reader = r;
		if (s.state === "closed") r.closed.resolve(undefined);
		else if (s.state === "errored") r.closed.reject(s.error);
		return r;
	};
	const unlock = (r) => {
		const s = r.stream;
		if (s === null) return;
		const err = new TypeError("Releasing reader");
		if (s.state === "readable") r.closed.reject(err);
		else r.closed = failed(err);
		if (s.controller instanceof ByteSource && s.controller.waiting.length) {
			const [p] = s.controller.waiting;
			s.controller.waiting = p.auto === true ? [] : [Object.assign(p, { auto: "released" })];
		}
		s.reader = null;
		r.stream = null;
		for (const q of r.requests.splice(0)) q.error(err);
	};
	const read = (r, q) => {
		const s = r.stream;
		s.disturbed = true;
		if (s.state === "closed") q.close();
		else if (s.state === "errored") q.error(s.error);
		else s.controller.take(q);
	};
	const readerOf = (r) => {
		if (!r || !(S in r)) throw illegal();
		return r[S];
	};
	const RELEASED = "This readable stream reader has been released and cannot be used to read from its previous owner stream";
	const readerMembers = {
		get closed() {
			return this && S in this ? this[S].closed.promise : failed(illegal()).promise;
		},
		cancel(reason) {
			const r = this?.[S];
			if (!r) return Promise.reject(illegal());
			return r.stream === null ? Promise.reject(new TypeError(RELEASED)) : cancel(r.stream, reason);
		},
		releaseLock() {
			unlock(readerOf(this));
		},
	};
	const isStream = (v) => isObject(v) && S in v && v instanceof ReadableStream;
	class ReadableStreamDefaultReader {
		constructor(stream) {
			if (!isStream(stream)) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': parameter 1 is not of type 'ReadableStream'.");
			own(this, lock(stream, false));
		}
		read() {
			const r = this?.[S];
			if (!r) return Promise.reject(illegal());
			if (r.stream === null) return Promise.reject(new TypeError(RELEASED));
			return new Promise((resolve, reject) => read(r, { chunk: (value) => resolve({ value, done: false }), close: () => resolve({ value: undefined, done: true }), error: reject }));
		}
	}
	class ReadableStreamBYOBReader {
		constructor(stream) {
			if (!isStream(stream)) throw new TypeError("Failed to construct 'ReadableStreamBYOBReader': parameter 1 is not of type 'ReadableStream'.");
			if (!(stream[S].controller instanceof ByteSource)) throw new TypeError("Cannot use a BYOB reader with a non-byte stream");
			own(this, lock(stream, true));
		}
		read(view, options) {
			const r = this?.[S];
			if (!r) return Promise.reject(illegal());
			if (!ArrayBuffer.isView(view)) return Promise.reject(new TypeError("parameter 1 is not of type 'ArrayBufferView'"));
			if (view.byteLength === 0 || view.buffer.byteLength === 0) return Promise.reject(new TypeError("view must have non-zero byteLength"));
			const min = Number(options?.min ?? 1);
			if (!(min >= 1)) return Promise.reject(new TypeError("options.min must be greater than 0"));
			if (min > (view.length ?? view.byteLength)) return Promise.reject(new RangeError("options.min must be less than or equal to view's length"));
			if (r.stream === null) return Promise.reject(new TypeError(RELEASED));
			return new Promise((resolve, reject) => {
				const q = { chunk: (value) => resolve({ value, done: false }), close: (value) => resolve({ value, done: true }), error: reject };
				r.stream.disturbed = true;
				if (r.stream.state === "errored") reject(r.stream.error);
				else r.stream.controller.takeInto(view, min, q);
			});
		}
	}
	for (const C of [ReadableStreamDefaultReader, ReadableStreamBYOBReader]) for (const [k, d] of Object.entries(Object.getOwnPropertyDescriptors(readerMembers))) Object.defineProperty(C.prototype, k, d.get ? d : { ...d, enumerable: true });

	const pipe = (from, to, { preventClose, preventAbort, preventCancel, signal }) => {
		const src = from[S];
		const dst = to[S];
		const reader = lock(from, false);
		const writer = lockWriter(to);
		src.disturbed = true;
		const out = defer();
		let over = false;
		let last = Promise.resolve();
		const finish = (bad, err) => {
			unlockWriter(writer);
			unlock(reader);
			signal?.removeEventListener("abort", onAbort);
			if (bad) out.reject(err);
			else out.resolve(undefined);
		};
		const written = () => {
			const p = last;
			return p.then(() => (p === last ? undefined : written()));
		};
		const stop = (act, bad, err) => {
			if (over) return;
			over = true;
			const go = () => (act ? act().then(() => finish(bad, err), (e) => finish(true, e)) : finish(bad, err));
			if (dst.state === "writable" && !closingSoon(dst)) written().then(go);
			else go();
		};
		const onAbort = () => {
			const err = signal.reason;
			const acts = [];
			if (!preventAbort) acts.push(() => (dst.state === "writable" ? abortWritable(dst, err) : Promise.resolve()));
			if (!preventCancel) acts.push(() => (src.state === "readable" ? cancel(src, err) : Promise.resolve()));
			stop(() => Promise.all(acts.map((fn) => fn())), true, err);
		};
		if (signal) {
			if (signal.aborted) {
				onAbort();
				return out.promise;
			}
			signal.addEventListener("abort", onAbort);
		}
		const srcFailed = (err) => (preventAbort ? stop(null, true, err) : stop(() => abortWritable(dst, err), true, err));
		const srcClosed = () => (preventClose ? stop(null, false) : stop(() => closeQuietly(writer), false));
		reader.closed.promise.then(srcClosed, srcFailed);
		const dstFailed = (err) => (preventCancel ? stop(null, true, err) : stop(() => cancel(src, err), true, err));
		writer.closed.promise.then(noop, dstFailed);
		if (closingSoon(dst) || dst.state === "closed") dstFailed(new TypeError("Destination stream closed"));
		const step = () => {
			if (over) return;
			writer.ready.promise.then(() => {
				if (over) return;
				read(reader, {
					chunk(value) {
						last = write(writer, value).then(noop, noop);
						step();
					},
					close: noop,
					error: noop,
				});
			}, noop);
		};
		step();
		return out.promise;
	};
	const tee = (stream) => {
		const s = stream[S];
		const r = lock(stream, false);
		const gone = [false, false];
		const why = [];
		const done = defer();
		let reading = false;
		let again = false;
		const both = (fn) => branches.forEach((b, i) => gone[i] || fn(b[S].controller));
		const pull = () => {
			if (reading) {
				again = true;
				return;
			}
			reading = true;
			read(r, {
				chunk(value) {
					queueMicrotask(() => {
						again = false;
						both((c) => c.enqueue(s.controller instanceof ByteSource && c !== branches[0][S].controller && !gone[0] ? value.slice() : value));
						reading = false;
						if (again) pull();
					});
				},
				close() {
					reading = false;
					both((c) => c.close());
					if (!gone[0] || !gone[1]) done.resolve(undefined);
				},
				error() {
					reading = false;
				},
			});
		};
		const stop = (i) => (reason) => {
			gone[i] = true;
			why[i] = reason;
			if (gone[0] && gone[1]) cancel(s, why).then(done.resolve, done.reject);
			return done.promise;
		};
		const branches = [0, 1].map((i) => makeReadable(undefined, pull, stop(i)));
		r.closed.promise.then(noop, (err) => {
			for (const b of branches) b[S].controller.fail(err);
			if (!gone[0] || !gone[1]) done.resolve(undefined);
		});
		return branches;
	};

	const AsyncIterator = Object.getPrototypeOf(Object.getPrototypeOf(async function* () {}).prototype);
	const iterate = (stream, preventCancel) => {
		const r = lock(stream, false);
		let over = false;
		let going = Promise.resolve();
		const after = (fn) => (going = going.then(fn, fn));
		const step = () => {
			if (over) return { value: undefined, done: true };
			return new Promise((resolve, reject) => {
				const end = (fn, v) => {
					over = true;
					unlock(r);
					fn(v);
				};
				read(r, { chunk: (value) => resolve({ value, done: false }), close: () => end(resolve, { value: undefined, done: true }), error: (err) => end(reject, err) });
			});
		};
		return Object.setPrototypeOf(
			{
				next: () => after(step),
				return: (value) =>
					after(async () => {
						if (over) return { value, done: true };
						over = true;
						const ended = preventCancel ? undefined : cancel(r.stream, value);
						unlock(r);
						await ended;
						return { value, done: true };
					}),
			},
			AsyncIterator,
		);
	};

	class ReadableStream {
		constructor(source, strategy) {
			if (source === undefined) source = {};
			else if (!isObject(source)) throw new TypeError("Failed to construct 'ReadableStream': The provided value is not of type 'UnderlyingSource'.");
			const s = { state: "readable", error: undefined, reader: null, disturbed: false, controller: null };
			own(this, s);
			const start = method(source, "start");
			const pull = method(source, "pull") ?? noop;
			const stop = method(source, "cancel") ?? noop;
			const type = source.type;
			if (type !== undefined && String(type) !== "bytes") throw new TypeError("Failed to construct 'ReadableStream': Invalid type is specified");
			if (type !== undefined) {
				if (strategy?.size !== undefined) throw new RangeError("Cannot create byte stream with size() defined on the strategy");
				const auto = source.autoAllocateChunkSize;
				if (auto !== undefined && !(Number(auto) > 0)) throw new TypeError("autoAllocateChunkSize must be greater than 0");
				s.controller = new ByteSource(s, markOf(strategy, 0), pull, stop, auto === undefined ? undefined : Number(auto));
				s.controller.pub = own(Object.create(ReadableByteStreamController.prototype), s.controller);
			} else {
				s.controller = new DefaultSource(s, markOf(strategy, 1), sizeOf(strategy), pull, stop);
				s.controller.pub = own(Object.create(ReadableStreamDefaultController.prototype), s.controller);
			}
			s.controller.begin(start, s.controller.pub);
		}
		get locked() {
			if (!isStream(this)) throw illegal();
			return this[S].reader !== null;
		}
		cancel(reason) {
			if (!isStream(this)) return Promise.reject(illegal());
			if (this[S].reader) return Promise.reject(new TypeError("Cannot cancel a locked stream"));
			return cancel(this[S], reason);
		}
		getReader(options) {
			if (!isStream(this)) throw illegal();
			const mode = options?.mode;
			if (mode === undefined) return new ReadableStreamDefaultReader(this);
			if (String(mode) !== "byob") throw new TypeError(`Failed to execute 'getReader' on 'ReadableStream': Failed to read the 'mode' property from 'ReadableStreamGetReaderOptions': The provided value '${mode}' is not a valid enum value of type ReadableStreamReaderMode.`);
			return new ReadableStreamBYOBReader(this);
		}
		pipeThrough(transform, options = {}) {
			if (!isStream(this)) throw illegal();
			if (!isStream(transform?.readable) || !isWritable(transform?.writable)) throw new TypeError("Failed to execute 'pipeThrough' on 'ReadableStream': parameter 1 is not a pair of a readable and a writable stream.");
			if (this[S].reader) throw new TypeError("Failed to execute 'pipeThrough' on 'ReadableStream': Cannot pipe a locked stream");
			if (transform.writable[S].writer) throw new TypeError("Failed to execute 'pipeThrough' on 'ReadableStream': parameter 1's 'writable' is locked");
			pipe(this, transform.writable, options ?? {});
			return transform.readable;
		}
		pipeTo(dest, options = {}) {
			if (!isStream(this)) return Promise.reject(illegal());
			if (!isWritable(dest)) return Promise.reject(new TypeError("Failed to execute 'pipeTo' on 'ReadableStream': parameter 1 is not of type 'WritableStream'."));
			if (this[S].reader) return Promise.reject(new TypeError("Failed to execute 'pipeTo' on 'ReadableStream': Cannot pipe a locked stream"));
			if (dest[S].writer) return Promise.reject(new TypeError("Failed to execute 'pipeTo' on 'ReadableStream': Cannot pipe to a locked stream"));
			return new Promise((resolve, reject) => pipe(this, dest, options ?? {}).then(resolve, reject));
		}
		tee() {
			if (!isStream(this)) throw illegal();
			return tee(this);
		}
		values(options) {
			if (!isStream(this)) throw illegal();
			return iterate(this, !!options?.preventCancel);
		}
		static from(list) {
			const it = list?.[Symbol.asyncIterator]?.() ?? list?.[Symbol.iterator]?.();
			if (!isObject(it)) throw new TypeError("ReadableStream.from: the value is not iterable");
			const stream = makeReadable(
				undefined,
				async () => {
					const r = await it.next();
					if (!isObject(r)) throw new TypeError("The iterator's result is not an object");
					if (r.done) stream[S].controller.close();
					else stream[S].controller.enqueue(await r.value);
				},
				async (reason) => void (await it.return?.(reason)),
				0,
			);
			return stream;
		}
	}
	Object.defineProperty(ReadableStream.prototype, Symbol.asyncIterator, { value: ReadableStream.prototype.values, writable: true, configurable: true });

	// ---------------------------------------------------------------- writable
	const isWritable = (v) => isObject(v) && S in v && v instanceof WritableStream;
	const closingSoon = (s) => s.closing !== null || s.closingNow !== null;
	const lockWriter = (stream) => {
		const s = stream[S];
		if (s.writer) throw new TypeError("WritableStream is locked");
		const w = { stream: s, ready: defer(), closed: defer() };
		s.writer = w;
		if (s.state === "writable") {
			if (closingSoon(s) || !s.full) w.ready.resolve(undefined);
		} else if (s.state === "erroring") w.ready.reject(s.error);
		else if (s.state === "closed") {
			w.ready.resolve(undefined);
			w.closed.resolve(undefined);
		} else {
			w.ready.reject(s.error);
			w.closed.reject(s.error);
		}
		return w;
	};
	const unlockWriter = (w) => {
		const s = w.stream;
		if (s === null) return;
		const err = new TypeError("Writer was released and can no longer be used to monitor the stream's closedness");
		w.ready.reject(err);
		w.ready = failed(err);
		w.closed.reject(err);
		w.closed = failed(err);
		s.writer = null;
		w.stream = null;
	};
	const setFull = (s, full) => {
		if (s.writer && full !== s.full) {
			if (full) s.writer.ready = defer();
			else s.writer.ready.resolve(undefined);
		}
		s.full = full;
	};
	const sinkRoom = (s) => (s.state === "errored" || s.state === "erroring" ? null : s.state === "closed" ? 0 : s.sink.mark - s.sink.total);
	const failWritable = (s, err) => {
		if (s.state === "writable") startFailing(s, err);
		else if (s.state === "erroring") finishFailing(s);
	};
	const startFailing = (s, err) => {
		s.state = "erroring";
		s.error = err;
		if (s.writer) {
			s.writer.ready.reject(err);
			s.writer.ready = failed(err);
		}
		if (s.writing === null && s.closingNow === null && s.sink.started) finishFailing(s);
	};
	const closedByError = (s) => {
		if (s.closing !== null) {
			s.closing.reject(s.error);
			s.closing = null;
		}
		s.writer?.closed.reject(s.error);
	};
	const finishFailing = (s) => {
		s.state = "errored";
		s.sink.queue = [];
		s.sink.total = 0;
		const err = s.error;
		for (const d of s.writes.splice(0)) d.reject(err);
		const a = s.aborting;
		if (a === null) return closedByError(s);
		s.aborting = null;
		if (a.wasFailing) {
			a.done.reject(err);
			return closedByError(s);
		}
		const fn = s.sink.abort;
		dropSink(s.sink);
		tried(fn, a.reason).then(
			() => {
				a.done.resolve(undefined);
				closedByError(s);
			},
			(e) => {
				a.done.reject(e);
				closedByError(s);
			},
		);
	};
	const dropSink = (sink) => {
		sink.write = sink.close = sink.abort = noop;
	};
	const CLOSE = Symbol("close");
	const advance = (s) => {
		const { sink } = s;
		if (!sink.started || s.writing !== null) return;
		if (s.state === "erroring") return finishFailing(s);
		if (sink.queue.length === 0) return;
		const [chunk] = sink.queue[0];
		if (chunk === CLOSE) {
			s.closingNow = s.closing;
			s.closing = null;
			sink.queue.shift();
			const { close: fn } = sink;
			dropSink(sink);
			tried(fn).then(
				() => {
					s.closingNow.resolve(undefined);
					s.closingNow = null;
					if (s.state === "erroring") {
						s.error = undefined;
						if (s.aborting !== null) {
							s.aborting.done.resolve(undefined);
							s.aborting = null;
						}
					}
					s.state = "closed";
					s.writer?.closed.resolve(undefined);
				},
				(err) => {
					s.closingNow.reject(err);
					s.closingNow = null;
					if (s.aborting !== null) {
						s.aborting.done.reject(err);
						s.aborting = null;
					}
					failWritable(s, err);
				},
			);
			return;
		}
		s.writing = s.writes.shift();
		tried(sink.write, chunk, sink.pub).then(
			() => {
				s.writing.resolve(undefined);
				s.writing = null;
				const [, size] = sink.queue.shift() ?? [null, 0];
				sink.total = Math.max(0, sink.total - size);
				if (!closingSoon(s) && s.state === "writable") setFull(s, sinkRoom(s) <= 0);
				advance(s);
			},
			(err) => {
				if (s.state === "writable") dropSink(sink);
				s.writing.reject(err);
				s.writing = null;
				failWritable(s, err);
			},
		);
	};
	const write = (w, chunk) => {
		const s = w.stream;
		let size = 1;
		if (s.state === "writable" && !closingSoon(s)) {
			try {
				size = s.sink.size(chunk);
			} catch (err) {
				failWritable(s, err);
			}
		}
		if (s !== w.stream) return Promise.reject(new TypeError("Cannot write to a stream using a released writer"));
		if (s.state === "errored" || s.state === "erroring") return Promise.reject(s.error);
		if (closingSoon(s) || s.state === "closed") return Promise.reject(new TypeError("The stream is closing or closed and cannot be written to"));
		const d = defer();
		s.writes.push(d);
		s.sink.queue.push([chunk, size]);
		s.sink.total += size;
		if (!closingSoon(s) && s.state === "writable") setFull(s, sinkRoom(s) <= 0);
		advance(s);
		return d.promise;
	};
	const closeWritable = (s) => {
		if (s.state === "closed" || s.state === "errored") return Promise.reject(new TypeError(`Cannot close a ${s.state.toUpperCase()} writable stream`));
		const d = defer();
		s.closing = d;
		if (s.writer && s.full && s.state === "writable") s.writer.ready.resolve(undefined);
		s.sink.queue.push([CLOSE, 0]);
		advance(s);
		return d.promise;
	};
	const closeQuietly = (w) => {
		const s = w.stream;
		if (closingSoon(s) || s.state === "closed") return Promise.resolve();
		if (s.state === "errored") return Promise.reject(s.error);
		return closeWritable(s);
	};
	const abortWritable = (s, reason) => {
		if (s.state === "closed" || s.state === "errored") return Promise.resolve();
		s.sink.stopped.abort(reason);
		if (s.state === "closed" || s.state === "errored") return Promise.resolve();
		if (s.aborting !== null) return s.aborting.done.promise;
		const wasFailing = s.state === "erroring";
		const done = defer();
		s.aborting = { done, reason: wasFailing ? undefined : reason, wasFailing };
		if (!wasFailing) startFailing(s, reason);
		return done.promise;
	};
	class WritableStreamDefaultController {
		constructor() {
			throw new TypeError("Illegal constructor");
		}
		get signal() {
			return this[S].sink.stopped.signal;
		}
		error(err) {
			if (this[S].state === "writable") startFailing(this[S], err);
		}
	}
	const openWritable = (stream, { start, write: writeFn, close: closeFn, abort: abortFn }, mark, size) => {
		const s = { state: "writable", error: undefined, writer: null, full: mark <= 0, writes: [], writing: null, closing: null, closingNow: null, aborting: null, sink: null };
		own(stream, s);
		s.sink = { queue: [], total: 0, started: false, mark, size, write: writeFn ?? noop, close: closeFn ?? noop, abort: abortFn ?? noop, stopped: new g.AbortController(), pub: null };
		s.sink.pub = own(Object.create(WritableStreamDefaultController.prototype), s);
		const started = start?.(s.sink.pub);
		Promise.resolve(started).then(
			() => {
				s.sink.started = true;
				advance(s);
			},
			(err) => {
				s.sink.started = true;
				failWritable(s, err);
			},
		);
		return stream;
	};
	class WritableStreamDefaultWriter {
		constructor(stream) {
			if (!isWritable(stream)) throw new TypeError("Failed to construct 'WritableStreamDefaultWriter': parameter 1 is not of type 'WritableStream'.");
			own(this, lockWriter(stream));
		}
		get closed() {
			return this[S].closed.promise;
		}
		get desiredSize() {
			const { stream } = this[S];
			if (stream === null) throw new TypeError("This writable stream writer has been released and cannot be used to get the desiredSize of its previous owner stream");
			return sinkRoom(stream);
		}
		get ready() {
			return this[S].ready.promise;
		}
		abort(reason) {
			const { stream } = this[S];
			return stream === null ? Promise.reject(new TypeError("This writable stream writer has been released and cannot be used to abort its previous owner stream")) : abortWritable(stream, reason);
		}
		close() {
			const { stream } = this[S];
			if (stream === null) return Promise.reject(new TypeError("This writable stream writer has been released and cannot be used to close its previous owner stream"));
			return closingSoon(stream) ? Promise.reject(new TypeError("Cannot close an already-closing stream")) : closeWritable(stream);
		}
		releaseLock() {
			unlockWriter(this[S]);
		}
		write(chunk) {
			return this[S].stream === null ? Promise.reject(new TypeError("This writable stream writer has been released and cannot be used to write to its previous owner stream")) : write(this[S], chunk);
		}
	}
	class WritableStream {
		constructor(sink, strategy) {
			if (sink === undefined) sink = {};
			else if (!isObject(sink)) throw new TypeError("Failed to construct 'WritableStream': The provided value is not of type 'UnderlyingSink'.");
			if (sink.type !== undefined) throw new RangeError("Invalid type is specified");
			openWritable(this, { start: method(sink, "start"), write: method(sink, "write"), close: method(sink, "close"), abort: method(sink, "abort") }, markOf(strategy, 1), sizeOf(strategy));
		}
		get locked() {
			if (!isWritable(this)) throw illegal();
			return this[S].writer !== null;
		}
		abort(reason) {
			if (!isWritable(this)) return Promise.reject(illegal());
			return this[S].writer ? Promise.reject(new TypeError("Cannot abort a stream that already has a writer")) : abortWritable(this[S], reason);
		}
		close() {
			if (!isWritable(this)) return Promise.reject(illegal());
			if (this[S].writer) return Promise.reject(new TypeError("Cannot close a stream that already has a writer"));
			return closingSoon(this[S]) ? Promise.reject(new TypeError("Cannot close an already-closing stream")) : closeWritable(this[S]);
		}
		getWriter() {
			if (!isWritable(this)) throw illegal();
			return new WritableStreamDefaultWriter(this);
		}
	}

	// ---------------------------------------------------------------- transform
	class TransformStreamDefaultController {
		constructor() {
			throw new TypeError("Illegal constructor");
		}
		get desiredSize() {
			return this[S].readable[S].controller.room();
		}
		enqueue(chunk) {
			const t = this[S];
			const c = t.readable[S].controller;
			if (!c.open()) throw new TypeError("Invalid state: Unable to enqueue");
			try {
				c.enqueue(chunk);
			} catch (err) {
				t.stop(err);
				throw t.readable[S].error;
			}
			if (!(c.stream.reader?.requests.length > 0 || c.room() > 0) && !t.held) t.hold(true);
		}
		error(err) {
			this[S].fail(err);
		}
		terminate() {
			const t = this[S];
			const c = t.readable[S].controller;
			if (c.open()) c.close();
			t.stop(new TypeError("The transform stream has been terminated"));
		}
	}
	class TransformStream {
		constructor(transformer, writableStrategy, readableStrategy) {
			if (transformer === undefined) transformer = {};
			else if (!isObject(transformer)) throw new TypeError("Failed to construct 'TransformStream': The provided value is not of type 'Transformer'.");
			if (transformer.readableType !== undefined || transformer.writableType !== undefined) throw new RangeError("Invalid type is specified");
			const start = method(transformer, "start");
			const flush = method(transformer, "flush") ?? noop;
			const undo = method(transformer, "cancel") ?? noop;
			let change = method(transformer, "transform");
			const pub = Object.create(TransformStreamDefaultController.prototype);
			change ??= (chunk) => pub.enqueue(chunk);
			const begun = defer();
			// `held`: the readable side is full, so writes wait for `moved`.
			const t = {
				readable: null,
				writable: null,
				held: undefined,
				moved: undefined,
				ended: null,
				hold(on) {
					t.moved?.resolve(undefined);
					t.moved = defer();
					t.held = on;
				},
				fail(err) {
					t.readable[S].controller.fail(err);
					t.stop(err);
				},
				stop(err) {
					if (t.writable[S].state === "writable") startFailing(t.writable[S], err);
					if (t.held) t.hold(false);
				},
				// The end of one side ends the other, once.
				end(fn, other) {
					if (t.ended === null) {
						t.ended = defer();
						tried(fn).then(() => other(null), (err) => other({ err }));
					}
					return t.ended.promise;
				},
			};
			own(pub, t);
			own(this, t);
			const writeMark = markOf(writableStrategy, 1);
			const writeSize = sizeOf(writableStrategy);
			const readMark = markOf(readableStrategy, 0);
			const readSize = sizeOf(readableStrategy);
			const apply = (chunk) =>
				tried(change, chunk, pub).catch((err) => {
					t.fail(err);
					throw err;
				});
			t.writable = openWritable(
				Object.create(WritableStream.prototype),
				{
					start: () => begun.promise,
					write(chunk) {
						if (!t.held) return apply(chunk);
						return t.moved.promise.then(() => {
							const s = t.writable[S];
							if (s.state === "erroring") throw s.error;
							return apply(chunk);
						});
					},
					close: () =>
						t.end(
							() => flush(pub),
							(bad) => {
								const c = t.readable[S].controller;
								if (bad) {
									c.fail(bad.err);
									t.ended.reject(bad.err);
								} else if (c.stream.state === "errored") t.ended.reject(c.stream.error);
								else {
									if (c.open()) c.close();
									t.ended.resolve(undefined);
								}
							},
						),
					abort: (reason) =>
						t.end(
							() => undo(reason),
							(bad) => {
								const c = t.readable[S].controller;
								if (bad) {
									c.fail(bad.err);
									t.ended.reject(bad.err);
								} else if (c.stream.state === "errored") t.ended.reject(c.stream.error);
								else {
									c.fail(reason);
									t.ended.resolve(undefined);
								}
							},
						),
				},
				writeMark,
				writeSize,
			);
			t.readable = makeReadable(
				() => begun.promise,
				() => {
					t.hold(false);
					return t.moved.promise;
				},
				(reason) =>
					t.end(
						() => undo(reason),
						(bad) => {
							const s = t.writable[S];
							if (bad) {
								if (s.state === "writable") startFailing(s, bad.err);
								if (t.held) t.hold(false);
								t.ended.reject(bad.err);
							} else if (s.state === "errored") t.ended.reject(s.error);
							else {
								if (s.state === "writable") startFailing(s, reason);
								if (t.held) t.hold(false);
								t.ended.resolve(undefined);
							}
						},
					),
				readMark,
				readSize,
			);
			t.hold(true);
			if (start) begun.resolve(start(pub));
			else begun.resolve(undefined);
		}
		get readable() {
			return this[S].readable;
		}
		get writable() {
			return this[S].writable;
		}
	}

	// ---------------------------------------------------------------- text and compression
	// A pair of streams around a transformer, as these classes have it.
	const through = (obj, transformer) => {
		const t = new TransformStream(transformer);
		return own(obj, { readable: t.readable, writable: t.writable });
	};
	class Pair {
		get readable() {
			return this[S].readable;
		}
		get writable() {
			return this[S].writable;
		}
	}
	class TextEncoderStream extends Pair {
		constructor() {
			super();
			// The first half of a surrogate pair waits for the other.
			let high = "";
			through(this, {
				transform(chunk, c) {
					let text = high + String(chunk);
					high = "";
					if (/[\ud800-\udbff]$/.test(text)) {
						high = text.slice(-1);
						text = text.slice(0, -1);
					}
					if (text) c.enqueue(L.utf8enc(text));
				},
				flush(c) {
					if (high) c.enqueue(new Uint8Array([0xef, 0xbf, 0xbd]));
				},
			});
		}
		get encoding() {
			return "utf-8";
		}
	}
	class TextDecoderStream extends Pair {
		#decoder;
		constructor(label = "utf-8", options = {}) {
			super();
			const d = (this.#decoder = new g.TextDecoder(label, options));
			through(this, {
				transform(chunk, c) {
					const text = d.decode(chunk, { stream: true });
					if (text) c.enqueue(text);
				},
				flush(c) {
					const text = d.decode();
					if (text) c.enqueue(text);
				},
			});
		}
		get encoding() {
			return this.#decoder.encoding;
		}
		get fatal() {
			return this.#decoder.fatal;
		}
		get ignoreBOM() {
			return this.#decoder.ignoreBOM;
		}
	}
	const joined = (parts) => {
		if (parts.length === 1) return parts[0];
		const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
		let at = 0;
		for (const p of parts) {
			out.set(p, at);
			at += p.length;
		}
		return out;
	};
	const ZIP_MAX_OUTPUT = 64 * 1024 * 1024;
	const FORMATS = { gzip: ["gzip", "gunzip"], deflate: ["deflate", "inflate"], "deflate-raw": ["deflateRaw", "inflateRaw"] };
	const zip = (obj, name, format, undoing) => {
		const mode = has(FORMATS, String(format)) ? FORMATS[format][undoing] : null;
		if (mode === null) throw new TypeError(`Failed to construct '${name}': Unsupported compression format: '${format}'`);
		const stream = L.zlib.open(mode, -1, undoing ? 0 : 15, 8, 0, null);
		if (Array.isArray(stream)) throw new TypeError(`Failed to construct '${name}': ${stream[0]}`);
		const owner = L.currentPlugin?.();
		let closed = false;
		let totalOut = 0;
		const finish = () => {
			if (closed) return;
			closed = true;
			stream.close?.();
		};
		const waitTurn = (t) =>
			new Promise((resolve) => {
				const sig = t.writable[S].sink.stopped.signal;
				if (sig.aborted || closed || t.readable[S].state !== "readable") return resolve();
				let settled = false;
				const done = () => {
					if (settled) return;
					settled = true;
					sig.removeEventListener("abort", done);
					resolve();
				};
				sig.addEventListener("abort", done, { once: true });
				t.moved.promise.then(done, done);
			});
		const yieldTurn = () =>
			new Promise((resolve) => {
				if (L.internalTimeout) L.internalTimeout(() => (L.runAs ? L.runAs(owner, resolve) : resolve()), 0);
				else setTimeout(resolve, 0);
			});
		const step = async (c, data, flush) => {
			const t = c[S];
			let { byteOffset: offset, byteLength: left } = data;
			let produced = 0;
			try {
				for (let more = true; more; ) {
					if (closed || t.readable[S].state !== "readable" || t.writable[S].sink.stopped.signal.aborted) {
						finish();
						return;
					}
					const [out, rest, full] = stream.step(data.buffer, offset, left, flush, 65536);
					if (typeof out === "string") throw new TypeError(out === "unexpected end of file" ? "Compressed input was truncated." : `The compressed data was not valid: ${out}.`);
					if (out.byteLength) {
						totalOut += out.byteLength;
						if (totalOut > ZIP_MAX_OUTPUT) throw new RangeError(`${name} output exceeded maximum allowed size of ${ZIP_MAX_OUTPUT} bytes.`);
						c.enqueue(new Uint8Array(out));
						produced += out.byteLength;
					}
					offset += left - rest;
					left = rest;
					more = full;
					if (more) {
						if (t.held) {
							await waitTurn(t);
							produced = 0;
						} else if (produced >= 1048576) {
							produced = 0;
							await yieldTurn();
						}
					}
				}
				if (left) throw new TypeError("Junk found after end of compressed data.");
			} catch (err) {
				finish();
				throw err;
			}
		};
		through(obj, {
			transform(chunk, c) {
				if (!(chunk instanceof ArrayBuffer) && !ArrayBuffer.isView(chunk)) {
					finish();
					throw new TypeError("The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.");
				}
				return step(c, L.toU8(chunk), 0);
			},
			async flush(c) {
				try {
					await step(c, new Uint8Array(0), 4);
				} finally {
					finish();
				}
			},
			cancel() {
				finish();
			},
		});
	};
	const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
	class CompressionStream extends Pair {
		constructor(format) {
			super();
			zip(this, "CompressionStream", format, 0);
		}
	}
	class DecompressionStream extends Pair {
		constructor(format) {
			super();
			zip(this, "DecompressionStream", format, 1);
		}
	}

	const classes = { ByteLengthQueuingStrategy, CompressionStream, CountQueuingStrategy, DecompressionStream, ReadableByteStreamController, ReadableStream, ReadableStreamBYOBReader, ReadableStreamBYOBRequest, ReadableStreamDefaultController, ReadableStreamDefaultReader, TextDecoderStream, TextEncoderStream, TransformStream, TransformStreamDefaultController, WritableStream, WritableStreamDefaultController, WritableStreamDefaultWriter };
	for (const [name, C] of Object.entries(classes)) {
		tag(C, name);
		Object.defineProperty(g, name, { value: C, writable: true, configurable: true });
	}
	for (const C of [TextDecoderStream, TextEncoderStream, CompressionStream, DecompressionStream]) {
		// The two streams are the class's own members, as code that looks for
		// them on the prototype expects.
		for (const k of ["readable", "writable"]) Object.defineProperty(C.prototype, k, Object.getOwnPropertyDescriptor(Pair.prototype, k));
		Object.setPrototypeOf(C.prototype, Object.prototype);
	}
	// For the bodies of requests and responses (prelude.js).
	L.streams = {
		isStream,
		isDisturbed: (stream) => stream[S].disturbed,
		isReadable: (stream) => stream[S].state === "readable",
		// Every chunk's bytes, joined.
		async bytes(stream) {
			const r = lock(stream, false);
			const parts = [];
			for (;;) {
				const chunk = await new Promise((resolve, reject) => read(r, { chunk: resolve, close: () => resolve(null), error: reject }));
				if (chunk === null) return joined(parts);
				if (!(chunk instanceof Uint8Array)) {
					const err = new TypeError("Received non-Uint8Array chunk");
					cancel(r.stream, err).catch(noop);
					throw err;
				}
				parts.push(chunk);
			}
		},
		joined,
	};
})();
