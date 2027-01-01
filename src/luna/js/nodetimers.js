// Node's `timers` and `readline` for plugins' native code.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const { EventEmitter, nextTick } = N;
	const kPromisify = Symbol.for("nodejs.util.promisify.custom");

	// ---- timers, on the page's (a forked process puts these in their place)
	const { setTimeout: after, setInterval: every, setImmediate: soon, clearTimeout: stop } = g;
	class Timeout {
		constructor(fn, ms, args, repeats) {
			if (typeof fn !== "function") throw N.argType("callback", "of type function", fn);
			ms = Number(ms);
			this._idleTimeout = ms >= 1 && ms <= 2 ** 31 - 1 ? Math.trunc(ms) : 1;
			this._onTimeout = fn;
			this._repeat = repeats ? this._idleTimeout : null;
			this._destroyed = false;
			for (const [k, v] of [["_args", args], ["_ref", true], ["_id", undefined]]) Object.defineProperty(this, k, { value: v, writable: true, configurable: true });
			this._start();
		}
		_start() {
			if (this._id !== undefined) this._stop();
			this._destroyed = false;
			this._id = (this._repeat === null ? after : every)(() => {
				if (this._repeat === null) this._destroyed = true;
				this._onTimeout(...this._args);
			}, this._idleTimeout);
			if (!this._ref) L.holdTimer(this._id, false);
		}
		_stop() {
			this._destroyed = true;
			stop(this._id);
		}
		ref() {
			L.holdTimer(this._id, (this._ref = true));
			return this;
		}
		unref() {
			L.holdTimer(this._id, (this._ref = false));
			return this;
		}
		hasRef() {
			return this._ref;
		}
		refresh() {
			this._start();
			return this;
		}
		close() {
			this._stop();
			return this;
		}
		[Symbol.toPrimitive]() {
			return this._id;
		}
		[Symbol.dispose ?? "dispose"]() {
			this._stop();
		}
	}
	class Immediate {
		constructor(fn, args) {
			if (typeof fn !== "function") throw N.argType("callback", "of type function", fn);
			for (const [k, v] of [["_ref", true], ["_id", soon(fn, ...args)]]) Object.defineProperty(this, k, { value: v, writable: true, configurable: true });
		}
		_stop() {
			stop(this._id);
		}
		ref() {
			L.holdTimer(this._id, (this._ref = true));
			return this;
		}
		unref() {
			L.holdTimer(this._id, (this._ref = false));
			return this;
		}
		hasRef() {
			return this._ref;
		}
		[Symbol.dispose ?? "dispose"]() {
			this._stop();
		}
	}
	for (const [C, names] of [[Timeout, ["_start", "_stop"]], [Immediate, ["_stop"]]]) for (const k of names) Object.defineProperty(C.prototype, k, { enumerable: false });
	const clear = (t) => {
		if (t instanceof Timeout || t instanceof Immediate) t._stop();
		else if (t !== null && t !== undefined) stop(t);
	};
	const timers = {
		setTimeout: (fn, ms, ...a) => new Timeout(fn, ms, a, false),
		setInterval: (fn, ms, ...a) => new Timeout(fn, ms, a, true),
		setImmediate: (fn, ...a) => new Immediate(fn, a),
		clearTimeout: clear,
		clearInterval: clear,
		clearImmediate: clear,
	};
	// One that a signal can call off.
	const waiting = (start, stop, value, opts) =>
		new Promise((resolve, reject) => {
			const { signal } = opts ?? {};
			if (signal?.aborted) return void reject(N.abortError(signal.reason));
			let forget = () => {};
			const id = start(() => {
				forget();
				resolve(value);
			});
			if (signal)
				forget = N.onAbort(signal, () => {
					stop(id);
					reject(N.abortError(signal.reason));
				});
		});
	const promises = {
		setTimeout: (ms, value, opts) => waiting((fn) => after(fn, ms), stop, value, opts),
		setImmediate: (value, opts) => waiting(soon, stop, value, opts),
		setInterval: async function* (ms, value, opts) {
			for (;;) yield await promises.setTimeout(ms, value, opts);
		},
		scheduler: { wait: (ms, opts) => promises.setTimeout(ms, undefined, opts), yield: () => promises.setImmediate() },
	};
	timers.promises = promises;
	Object.defineProperty(timers.setTimeout, kPromisify, { value: promises.setTimeout });
	Object.defineProperty(timers.setImmediate, kPromisify, { value: promises.setImmediate });
	N.timers = timers;

	// ---- readline: the lines of a stream
	const CSI = (s, cb, text) => {
		s?.write?.(text);
		if (typeof cb === "function") nextTick(cb);
		return true;
	};
	class Interface extends EventEmitter {
		constructor(input, output, completer, terminal) {
			super();
			const o = input && typeof input.on !== "function" && input.input !== undefined ? input : { input, output, completer, terminal };
			if (!o.input) throw N.argType("input", "of type object", o.input);
			Object.assign(this, { terminal: false, line: "", cursor: 0, input: o.input, output: o.output, history: [], closed: false, paused: false });
			this._prompt = o.prompt ?? "> ";
			this._crlf = Math.max(100, Number(o.crlfDelay) || 100);
			for (const [k, v] of [["_rest", ""], ["_crAt", 0], ["_asked", null], ["_ended", false]]) Object.defineProperty(this, k, { value: v, writable: true, configurable: true });
			const decoder = new N.StringDecoder(o.encoding ?? "utf8");
			const ondata = (chunk) => this._take(typeof chunk === "string" ? chunk : decoder.write(chunk));
			const onend = () => {
				const last = decoder.end();
				if (last) this._take(last);
				if (this._rest !== "") {
					const line = this._rest;
					this._rest = "";
					this._line(line);
				}
				this.close();
			};
			const onerror = (e) => this.emit("error", e);
			o.input.on("data", ondata);
			o.input.on("end", onend);
			if (this.listenerCount("error") > 0) o.input.on("error", onerror);
			this.once("close", () => {
				o.input.removeListener("data", ondata);
				o.input.removeListener("end", onend);
				o.input.removeListener("error", onerror);
			});
			if (o.signal) this.once("close", N.onAbort(o.signal, () => this.close()));
			o.input.resume?.();
		}
		_take(text) {
			if (this.closed || text === "") return;
			// "\r" and "\n" in two chunks are one line's end.
			if (this._crAt && text[0] === "\n" && Date.now() - this._crAt <= this._crlf) text = text.slice(1);
			this._crAt = text.endsWith("\r") ? Date.now() : 0;
			const lines = (this._rest + text).split(/\r\n|\n|\r|\u2028|\u2029/);
			this._rest = lines.pop();
			for (const l of lines) this._line(l);
		}
		_line(line) {
			const asked = this._asked;
			this._asked = null;
			if (asked) asked(line);
			else this.emit("line", line);
		}
		getPrompt() {
			return this._prompt;
		}
		setPrompt(p) {
			this._prompt = String(p);
		}
		prompt() {
			if (this.paused) this.resume();
			this.output?.write(this._prompt);
		}
		question(query, opts, cb) {
			if (typeof opts === "function") [cb, opts] = [opts, {}];
			if (this.closed) throw N.error(Error, "ERR_USE_AFTER_CLOSE", "readline was closed");
			if (typeof cb !== "function") return;
			if (opts?.signal) N.onAbort(opts.signal, () => (this._asked = null));
			if (this._asked) return void this.prompt();
			this.output?.write(String(query));
			this._asked = cb;
		}
		write(text) {
			if (this.closed) throw N.error(Error, "ERR_USE_AFTER_CLOSE", "readline was closed");
			if (typeof text === "string") this._take(text);
		}
		pause() {
			if (this.closed) throw N.error(Error, "ERR_USE_AFTER_CLOSE", "readline was closed");
			if (this.paused) return this;
			this.input.pause?.();
			this.paused = true;
			this.emit("pause");
			return this;
		}
		resume() {
			if (this.closed) throw N.error(Error, "ERR_USE_AFTER_CLOSE", "readline was closed");
			if (!this.paused) return this;
			this.input.resume?.();
			this.paused = false;
			this.emit("resume");
			return this;
		}
		close() {
			if (this.closed) return;
			this.input.pause?.();
			this.paused = true;
			this.closed = true;
			this.emit("close");
		}
		getCursorPos() {
			return { rows: 0, cols: this.cursor };
		}
		[Symbol.dispose ?? "dispose"]() {
			this.close();
		}
	}
	// Each value of the iterator is the line itself.
	Interface.prototype[Symbol.asyncIterator] = async function* () {
		const lines = [];
		let wake = null;
		let over = this.closed;
		const heard = () => {
			wake?.();
			wake = null;
		};
		const online = (l) => {
			lines.push(l);
			if (lines.length > 1024 && !this.closed) this.pause();
			heard();
		};
		const onclose = () => {
			over = true;
			heard();
		};
		this.on("line", online);
		this.on("close", onclose);
		try {
			for (;;) {
				while (lines.length) {
					yield lines.shift();
					if (this.paused && !this.closed && lines.length < 256) this.resume();
				}
				if (over) return;
				await new Promise((r) => (wake = r));
			}
		} finally {
			this.off("line", online);
			this.off("close", onclose);
			this.close();
		}
	};
	Object.defineProperty(Interface.prototype.question, kPromisify, {
		value(query, opts) {
			return new Promise((resolve, reject) => {
				if (opts?.signal?.aborted) return void reject(N.abortError(opts.signal.reason));
				this.question(query, opts ?? {}, resolve);
				if (opts?.signal) N.onAbort(opts.signal, () => reject(N.abortError(opts.signal.reason)));
			});
		},
	});
	class PromiseInterface extends Interface {
		question(query, opts) {
			return Interface.prototype.question[kPromisify].call({ question: (...a) => Interface.prototype.question.apply(this, a) }, query, opts);
		}
	}
	const readline = {
		Interface,
		createInterface: (...a) => new Interface(...a),
		clearLine: (s, dir, cb) => CSI(s, cb, dir < 0 ? "\u001b[1K" : dir > 0 ? "\u001b[0K" : "\u001b[2K"),
		clearScreenDown: (s, cb) => CSI(s, cb, "\u001b[0J"),
		cursorTo: (s, x, y, cb) => (typeof y === "function" ? CSI(s, y, `\u001b[${x + 1}G`) : CSI(s, cb, typeof y === "number" ? `\u001b[${y + 1};${x + 1}H` : `\u001b[${x + 1}G`)),
		moveCursor: (s, dx, dy, cb) => CSI(s, cb, `${dx < 0 ? `\u001b[${-dx}D` : dx > 0 ? `\u001b[${dx}C` : ""}${dy < 0 ? `\u001b[${-dy}A` : dy > 0 ? `\u001b[${dy}B` : ""}`),
		emitKeypressEvents() {},
		promises: { Interface: PromiseInterface, createInterface: (...a) => new PromiseInterface(...a) },
	};
	N.readline = readline;
})();
