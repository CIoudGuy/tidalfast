// Node's `events` for plugins' native code. The constructors here and in
// nodestream.js are plain functions, as Node's are: libraries call them on
// their own objects (`EventEmitter.call(this)` with `util.inherits`) and
// copy their methods off the prototype.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	// The parts of the Node modules, each from its own file; node.js puts
	// them together.
	const N = (L.nodeLib ??= {});
	const microtask = g.queueMicrotask;
	N.nextTick = (fn, ...args) => microtask(() => void fn(...args));
	// An error as Node throws them: `code` beside the message.
	N.error = (C, code, message, extra) => {
		const e = new C(message);
		Object.defineProperty(e, "code", { value: code, enumerable: true, writable: true, configurable: true });
		return extra ? Object.assign(e, extra) : e;
	};
	const kindOf = (v) => {
		if (v === null || v === undefined) return ` Received ${v}`;
		if (typeof v === "function") return ` Received function ${v.name}`;
		if (typeof v === "object") return v.constructor?.name ? ` Received an instance of ${v.constructor.name}` : ` Received ${N.inspect(v, { depth: -1 })}`;
		const said = N.inspect(v);
		return ` Received type ${typeof v} (${said.length > 28 ? `${said.slice(0, 25)}...` : said})`;
	};
	// What `inspect` says once nodeutil.js is there.
	N.inspect = String;
	N.argType = (name, wants, v) => N.error(TypeError, "ERR_INVALID_ARG_TYPE", `The "${name}" ${name.includes(".") ? "property" : "argument"} must be ${wants}.${kindOf(v)}`);
	N.abortError = (reason) => {
		const e = N.error(Error, "ABORT_ERR", "The operation was aborted", { cause: reason });
		e.name = "AbortError";
		return e;
	};

	const kRejection = Symbol.for("nodejs.rejection");
	const kMonitor = Symbol("events.errorMonitor");
	const kCapture = Symbol("kCapture");
	let maxListeners = 10;
	let capture = false;
	const checked = (fn) => {
		if (typeof fn !== "function") throw N.argType("listener", "of type function", fn);
	};
	const heard = (fn) => fn.listener ?? fn;

	function EventEmitter(opts) {
		EventEmitter.init.call(this, opts);
	}
	EventEmitter.init = function init(opts) {
		if (this._events === undefined || this._events === Object.getPrototypeOf(this)._events) {
			this._events = Object.create(null);
			this._eventsCount = 0;
		}
		this._maxListeners = this._maxListeners || undefined;
		if (opts?.captureRejections ?? capture) this[kCapture] = true;
	};
	const P = EventEmitter.prototype;
	P._events = undefined;
	P._eventsCount = 0;
	P._maxListeners = undefined;
	const eventsOf = (that) => {
		if (that._events === undefined) EventEmitter.init.call(that);
		return that._events;
	};
	// An async listener that fails, on an emitter that asked to hear of it.
	const watch = (that, result, type, args) => {
		if (!that[kCapture]) return;
		const then = result.then;
		if (typeof then !== "function") return;
		then.call(result, undefined, (err) =>
			N.nextTick(() => {
				if (typeof that[kRejection] === "function") return void that[kRejection](err, type, ...args);
				that[kCapture] = false;
				try {
					that.emit("error", err);
				} finally {
					that[kCapture] = true;
				}
			}),
		);
	};
	P.emit = function emit(type, ...args) {
		const events = eventsOf(this);
		if (type === "error") {
			if (events[kMonitor] !== undefined) this.emit(kMonitor, ...args);
			if (events.error === undefined) {
				if (args[0] instanceof Error) throw args[0];
				throw N.error(Error, "ERR_UNHANDLED_ERROR", `Unhandled error. (${N.inspect(args[0])})`, { context: args[0] });
			}
		}
		const handler = events[type];
		if (handler === undefined) return false;
		if (typeof handler === "function") {
			const r = Reflect.apply(handler, this, args);
			if (r !== undefined && r !== null) watch(this, r, type, args);
		} else
			for (const fn of [...handler]) {
				const r = Reflect.apply(fn, this, args);
				if (r !== undefined && r !== null) watch(this, r, type, args);
			}
		return true;
	};
	const add = (that, type, fn, first) => {
		checked(fn);
		let events = eventsOf(that);
		if (events.newListener !== undefined) {
			that.emit("newListener", type, heard(fn));
			events = that._events;
		}
		const had = events[type];
		if (had === undefined) {
			events[type] = fn;
			++that._eventsCount;
		} else if (typeof had === "function") events[type] = first ? [fn, had] : [had, fn];
		else first ? had.unshift(fn) : had.push(fn);
		return that;
	};
	const onceOf = (that, type, fn) => {
		checked(fn);
		let fired = false;
		const wrap = function (...args) {
			if (fired) return;
			fired = true;
			that.removeListener(type, wrap);
			return Reflect.apply(fn, that, args);
		};
		wrap.listener = fn;
		return wrap;
	};
	P.addListener = function addListener(type, fn) {
		return add(this, type, fn, false);
	};
	P.on = P.addListener;
	P.prependListener = function prependListener(type, fn) {
		return add(this, type, fn, true);
	};
	P.once = function once(type, fn) {
		return this.on(type, onceOf(this, type, fn));
	};
	P.prependOnceListener = function prependOnceListener(type, fn) {
		return this.prependListener(type, onceOf(this, type, fn));
	};
	P.removeListener = function removeListener(type, fn) {
		checked(fn);
		const events = eventsOf(this);
		const list = events[type];
		if (list === undefined) return this;
		if (typeof list === "function") {
			if (list !== fn && list.listener !== fn) return this;
			if (--this._eventsCount === 0) this._events = Object.create(null);
			else delete events[type];
		} else {
			const i = list.findLastIndex((x) => x === fn || x.listener === fn);
			if (i < 0) return this;
			list.splice(i, 1);
			if (list.length === 1) events[type] = list[0];
		}
		if (events.removeListener !== undefined) this.emit("removeListener", type, heard(fn));
		return this;
	};
	P.off = P.removeListener;
	P.removeAllListeners = function removeAllListeners(type) {
		const events = eventsOf(this);
		if (events.removeListener === undefined) {
			if (arguments.length === 0) {
				this._events = Object.create(null);
				this._eventsCount = 0;
			} else if (events[type] !== undefined) {
				if (--this._eventsCount === 0) this._events = Object.create(null);
				else delete events[type];
			}
			return this;
		}
		if (arguments.length === 0) {
			for (const key of Reflect.ownKeys(events)) if (key !== "removeListener") this.removeAllListeners(key);
			this.removeAllListeners("removeListener");
			this._events = Object.create(null);
			this._eventsCount = 0;
			return this;
		}
		for (const fn of [events[type] ?? []].flat().reverse()) this.removeListener(type, fn);
		return this;
	};
	P.rawListeners = function rawListeners(type) {
		return [eventsOf(this)[type] ?? []].flat();
	};
	P.listeners = function listeners(type) {
		return this.rawListeners(type).map(heard);
	};
	P.listenerCount = function listenerCount(type, fn) {
		const list = eventsOf(this)[type];
		if (list === undefined) return 0;
		if (fn) return [list].flat().filter((x) => x === fn || x.listener === fn).length;
		return typeof list === "function" ? 1 : list.length;
	};
	P.eventNames = function eventNames() {
		return this._eventsCount > 0 ? Reflect.ownKeys(this._events) : [];
	};
	P.setMaxListeners = function setMaxListeners(n) {
		if (typeof n !== "number" || n < 0 || Number.isNaN(n)) throw N.error(RangeError, "ERR_OUT_OF_RANGE", `The value of "setMaxListeners" is out of range. It must be >= 0.${kindOf(n)}`);
		this._maxListeners = n;
		return this;
	};
	P.getMaxListeners = function getMaxListeners() {
		return this._maxListeners === undefined ? EventEmitter.defaultMaxListeners : this._maxListeners;
	};

	// ---- the module's functions
	const listen = (target, name, fn, once) => {
		if (typeof target.on === "function") once ? target.once(name, fn) : target.on(name, fn);
		else if (typeof target.addEventListener === "function") target.addEventListener(name, fn, { once });
		else throw N.argType("emitter", "an instance of EventEmitter", target);
	};
	const unlisten = (target, name, fn) => (typeof target.removeListener === "function" ? target.removeListener(name, fn) : target.removeEventListener?.(name, fn));
	const addAbortListener = (signal, fn) => {
		if (signal.aborted) {
			microtask(() => fn({ type: "abort", target: signal }));
			return { [Symbol.dispose ?? "dispose"]() {} };
		}
		signal.addEventListener("abort", fn, { once: true });
		return { [Symbol.dispose ?? "dispose"]: () => signal.removeEventListener("abort", fn) };
	};
	N.onAbort = (signal, fn) => {
		const stop = addAbortListener(signal, fn);
		return () => stop[Symbol.dispose ?? "dispose"]();
	};
	const once = async (target, name, { signal } = {}) => {
		if (signal?.aborted) throw N.abortError(signal.reason);
		return new Promise((resolve, reject) => {
			let stop;
			const clean = () => {
				unlisten(target, name, done);
				if (name !== "error" && typeof target.once === "function") unlisten(target, "error", failed);
				stop?.();
			};
			const failed = (err) => (clean(), reject(err));
			const done = (...args) => (clean(), resolve(args));
			listen(target, name, done, true);
			if (name !== "error" && typeof target.once === "function") target.once("error", failed);
			if (signal) stop = N.onAbort(signal, () => (clean(), reject(N.abortError(signal.reason))));
		});
	};
	const on = (target, name, opts = {}) => {
		const { signal } = opts;
		if (signal?.aborted) throw N.abortError(signal.reason);
		const high = opts.highWaterMark ?? opts.highWatermark ?? Number.MAX_SAFE_INTEGER;
		const low = opts.lowWaterMark ?? opts.lowWatermark ?? 1;
		const values = [];
		const waiting = [];
		let error = null;
		let finished = false;
		let paused = false;
		const heardOne = (...args) => {
			if (waiting.length) return void waiting.shift().resolve({ value: args, done: false });
			values.push(args);
			if (!paused && values.length > high) {
				paused = true;
				target.pause?.();
			}
		};
		const failed = (err) => {
			if (waiting.length) waiting.shift().reject(err);
			else error = err;
			over();
		};
		const over = () => {
			stop?.();
			unlisten(target, name, heardOne);
			if (name !== "error") unlisten(target, "error", failed);
			for (const end of opts.close ?? []) unlisten(target, end, over);
			finished = true;
			for (const w of waiting.splice(0)) w.resolve({ value: undefined, done: true });
			return Promise.resolve({ value: undefined, done: true });
		};
		listen(target, name, heardOne, false);
		if (name !== "error" && typeof target.on === "function") target.on("error", failed);
		for (const end of opts.close ?? []) target.on(end, over);
		const stop = signal ? N.onAbort(signal, () => failed(N.abortError(signal.reason))) : undefined;
		return Object.setPrototypeOf(
			{
				next() {
					if (values.length) {
						const value = values.shift();
						if (paused && values.length < low) {
							paused = false;
							target.resume?.();
						}
						return Promise.resolve({ value, done: false });
					}
					if (error) {
						const err = error;
						error = null;
						return Promise.reject(err);
					}
					if (finished) return Promise.resolve({ value: undefined, done: true });
					return new Promise((resolve, reject) => waiting.push({ resolve, reject }));
				},
				return: over,
				throw(err) {
					failed(err);
				},
				[Symbol.asyncIterator]() {
					return this;
				},
			},
			Object.getPrototypeOf(Object.getPrototypeOf(async function* () {}).prototype),
		);
	};
	class EventEmitterAsyncResource extends EventEmitter {
		constructor(opts) {
			super(opts);
			this.asyncId = 1;
			this.triggerAsyncId = 0;
		}
		emitDestroy() {}
	}
	Object.assign(EventEmitter, {
		once,
		on,
		addAbortListener,
		getEventListeners: (target, type) => (typeof target.listeners === "function" ? target.listeners(type) : []),
		getMaxListeners: (target) => target.getMaxListeners?.() ?? maxListeners,
		setMaxListeners(n = maxListeners, ...targets) {
			if (targets.length === 0) maxListeners = n;
			for (const t of targets) t.setMaxListeners?.(n);
		},
		listenerCount: (target, type) => (typeof target.listenerCount === "function" ? target.listenerCount(type) : 0),
		errorMonitor: kMonitor,
		captureRejectionSymbol: kRejection,
		usingDomains: false,
		EventEmitterAsyncResource,
		EventEmitter,
		default: EventEmitter,
	});
	Object.defineProperties(EventEmitter, {
		defaultMaxListeners: { get: () => maxListeners, set: (n) => void (maxListeners = n), enumerable: true, configurable: true },
		captureRejections: { get: () => capture, set: (on) => void (capture = !!on), enumerable: true, configurable: true },
	});
	N.EventEmitter = EventEmitter;
})();
