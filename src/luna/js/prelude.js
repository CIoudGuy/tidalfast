// Luna compatibility runtime: browser-ish globals for QuickJS.
// Runs once per runtime before any other shim. Rust provides:
//   __op(name, json, plugin) -> json    synchronous host operations
//   __op_async(name, json, id, plugin)  asynchronous host operations, resolved through __luna_resolve
//   __caller() -> plugin name           the plugin whose code is innermost on the live stack
//   __alone(plugin) -> boolean          whether all code on the live stack is that plugin's (the plugins' own runtime)
//   __eval(code, filename)              evaluate shim-made code under a module name
//   __utf8_enc(str) -> ArrayBuffer, __utf8_dec(ArrayBuffer, offset, length) -> string
//   __b64_enc(ArrayBuffer, offset, length) -> string, __b64_dec(string) -> ArrayBuffer
//   __fetch_take(token) -> ArrayBuffer   a large fetched body, read once from its file
//   __fetch_drop(token)                  a large fetched body nobody will read: its file goes
//   __fs_bytes(json, plugin, ArrayBuffer?) -> ArrayBuffer | undefined   fs read/write without base64
// The shims keep them (and `__lunaInternal`) in closures; Rust deletes the
// globals before any plugin code runs, so plugins reach the host only
// through the shims, and Rust checks every identity a shim passes against
// the live frames.
"use strict";
(() => {
	const g = globalThis;
	if (!g.__lunaWorker) g.window = g;
	g.self = g;
	g.global = g;
	const native = {
		op: g.__op,
		opAsync: g.__op_async,
		caller: g.__caller,
		alone: g.__alone,
		eval: g.__eval,
		utf8enc: g.__utf8_enc,
		utf8dec: g.__utf8_dec,
		b64enc: g.__b64_enc,
		b64dec: g.__b64_dec,
		fetchTake: g.__fetch_take,
		fetchDrop: g.__fetch_drop,
		fsBytes: g.__fs_bytes,
		gcMaybe: g.__gc_maybe,
		blobPut: g.__blob_put,
		blobDel: g.__blob_del,
		zlib: g.__zlib,
	};
	const stringify = JSON.stringify;
	const parse = JSON.parse;
	const hasOwn = Object.prototype.hasOwnProperty;
	const { apply } = Reflect;

	// ---------------------------------------------------------------- ops
	// The plugin an op acts for goes as its own argument (read from the
	// shim's own object, never from the serialised JSON), and Rust checks it.
	// It is read first: a `toJSON` that runs while the JSON is made could
	// write another plugin's name there.
	const actor = (arg) => (arg !== null && typeof arg === "object" && apply(hasOwn, arg, ["plugin"]) && typeof arg.plugin === "string" ? arg.plugin : null);
	// `lunaInternal.turn`: the plugin that what runs now, its promise jobs
	// included, came of, by a timer, an event or an answer of its own.
	// Undefined when another plugin has a part in it or nobody can tell.
	const turnNow = () => {
		const { turn, isOver } = lunaInternal;
		return turn !== undefined && isOver !== undefined && native.alone(turn) ? turn : undefined;
	};
	// What a plugin that was turned off a while ago (core.js `L.isOver`) no
	// longer begins in a turn of its own. Code that asks again whenever it is
	// answered, or connects again whenever its connection closes, would go on
	// for as long as the app runs.
	const BEGINS = { __proto__: null, "net.connect": 1, "net.listen": 1, "net.dgram_send": 1, "ws.open": 1, "child.spawn": 1, "fork.start": 1, "window.create": 1, fetch: 1, dns: 1, "dns.query": 1 };
	const refused = (name, plugin) => BEGINS[name] === 1 && plugin !== null && lunaInternal.isOver?.(plugin) === true && turnNow() === plugin;
	const callOp = (name, arg) => {
		const plugin = actor(arg);
		if (refused(name, plugin)) return undefined;
		const out = parse(native.op(name, stringify(arg ?? null), plugin));
		if (out && hasOwn.call(out, "err")) throw new Error(out.err);
		return out?.ok;
	};
	// `callOp` with its argument already serialised (the overlay, made into
	// JSON once to compare with the last one sent).
	const callOpJson = (name, json) => {
		const out = parse(native.op(name, json, null));
		if (out && hasOwn.call(out, "err")) throw new Error(out.err);
		return out?.ok;
	};
	const pending = new Map();
	let opSeq = 1;
	const callOpAsync = (name, arg) =>
		new Promise((resolve, reject) => {
			const id = opSeq++;
			const plugin = actor(arg);
			if (refused(name, plugin)) return;
			const turn = turnNow();
			pending.set(id, { resolve, reject, turn: plugin === null || plugin === turn ? turn : undefined });
			native.opAsync(name, stringify(arg ?? null), id, plugin);
		});
	g.__luna_resolve = (id, ok, json) => {
		const p = pending.get(id);
		if (p === undefined) return;
		pending.delete(id);
		lunaInternal.turn = p.turn;
		const value = json === undefined || json === "" ? undefined : parse(json);
		if (ok) p.resolve(value);
		else p.reject(new Error(typeof value === "string" ? value : stringify(value)));
	};
	// It inherits nothing: reading a name it lacks would hand it to a getter
	// a plugin put on `Object.prototype`.
	const lunaInternal = (g.__lunaInternal = { __proto__: null, callOp, callOpJson, callOpAsync, stringify, blobUrls: new Map(), blobModules: new Map(), engineGlobals: new Set(Object.getOwnPropertyNames(g)) });
	// Async ops still in flight (a forked process lives while it waits for one).
	lunaInternal.pendingOps = () => pending.size;
	lunaInternal.turn = undefined;
	lunaInternal.turnNow = turnNow;
	// What lasts (connections, servers, children, workers), by handle. What
	// one tells later comes in the turn it was made in.
	const lasting = [];
	lunaInternal.Lasting = class extends Map {
		#turns = new Map();
		#end;
		constructor(end) {
			super();
			this.#end = end;
			lasting.push(this);
		}
		set(handle, thing) {
			// (No handle: it was not begun.)
			if (handle === undefined) return this;
			this.#turns.set(handle, turnNow());
			return super.set(handle, thing);
		}
		delete(handle) {
			this.#turns.delete(handle);
			return super.delete(handle);
		}
		// The one that tells something now.
		tells(handle) {
			lunaInternal.turn = this.#turns.get(handle);
			return this.get(handle);
		}
		endOwn(plugin) {
			for (const [handle, turn] of [...this.#turns]) {
				if (turn !== plugin) continue;
				try {
					this.#end(this.get(handle));
				} catch (err) {
					lunaInternal.reportError(err);
				}
			}
		}
	};
	// Ends what `plugin` made in turns of its own.
	lunaInternal.endOwn = (plugin) => {
		for (const all of lasting) all.endOwn(plugin);
	};
	lunaInternal.evalAs = native.eval;
	lunaInternal.zlib = native.zlib;
	lunaInternal.fetchTake = native.fetchTake;
	lunaInternal.fetchDrop = native.fetchDrop;
	lunaInternal.b64encRaw = native.b64enc;
	lunaInternal.b64decRaw = native.b64dec;
	// fs reads and writes with the bytes as they are (node.js's fs shim).
	lunaInternal.fsBytes = (arg, data) => {
		const plugin = actor(arg);
		return native.fsBytes(stringify(arg), plugin, data);
	};

	// What the shims know of an object and a plugin that holds it must not
	// change, such as whose it is: kept here, not on the object, where a
	// plugin could write another's name and use that plugin's files,
	// connections and permissions. Nothing is kept of an object a plugin
	// made from the prototype itself. The WeakMap's methods are the ones
	// from before any plugin ran.
	const { get: weakGet, set: weakSet } = WeakMap.prototype;
	lunaInternal.notes = () => {
		const kept = new WeakMap();
		return { of: (o) => apply(weakGet, kept, [o]), set: (o, note) => void apply(weakSet, kept, [o, note]) };
	};
	const owners = lunaInternal.notes();
	lunaInternal.ownerOf = owners.of;
	lunaInternal.setOwner = owners.set;

	// Which plugin is running the current code. Without a stack: the
	// innermost plugin on the live call stack, which Rust reads from the
	// engine's frames (module "plugin:<name>@<gen>" for plugin code,
	// "native:<name>@<file>" for .native code); no plugin can shape it. With
	// a stack string (an error's): the first plugin frame in it, for logs.
	lunaInternal.pluginFromStack = (stack) => {
		if (stack === undefined || stack === null) return native.caller() ?? undefined;
		for (const line of String(stack).split("\n")) {
			const m = /^ {4}at .*\((?:plugin|native):([^@\s():]+)@[^()]*\)\s*$/.exec(line);
			if (m) return decodeURIComponent(m[1]);
		}
		return undefined;
	};
	// Active plugin identity: live stack first, falling back to `L.running`
	// across async continuations (timers, rAF, Workers, observers, listeners).
	lunaInternal.currentPlugin = () => lunaInternal.pluginFromStack() ?? lunaInternal.running;
	// Runs `fn` as `plugin`'s: the timers and requests it starts belong to it.
	lunaInternal.runAs = (plugin, fn) => {
		if (plugin === undefined) return fn();
		const prev = lunaInternal.running;
		lunaInternal.running = plugin;
		if (lunaInternal.turn !== plugin) lunaInternal.turn = undefined;
		try {
			return fn();
		} finally {
			lunaInternal.running = prev;
		}
	};

	// `onload` and the like on a class: one listener, in the place it was
	// first set.
	lunaInternal.handlers = (C, names) => {
		const set = new WeakMap();
		for (const name of names) {
			const type = name.slice(2);
			Object.defineProperty(C.prototype, name, {
				get() {
					return set.get(this)?.[name]?.fn ?? null;
				},
				set(fn) {
					let mine = set.get(this);
					if (mine === undefined) set.set(this, (mine = {}));
					if (typeof fn !== "function") {
						if (mine[name]) this.removeEventListener(type, mine[name].call);
						delete mine[name];
					} else if (mine[name]) mine[name].fn = fn;
					else {
						const h = (mine[name] = { fn, call: (ev) => h.fn.call(this, ev) === false && ev.preventDefault() });
						this.addEventListener(type, h.call);
					}
				},
				enumerable: true,
				configurable: true,
			});
		}
	};

	// ---------------------------------------------------------------- bytes
	const toU8 = (v) => {
		if (v instanceof Uint8Array) return v;
		if (v instanceof ArrayBuffer) return new Uint8Array(v);
		if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
		if (Array.isArray(v)) return Uint8Array.from(v);
		throw new TypeError("Expected bytes");
	};
	lunaInternal.toU8 = toU8;
	lunaInternal.b64enc = (bytes) => {
		const u = toU8(bytes);
		return native.b64enc(u.buffer, u.byteOffset, u.byteLength);
	};
	lunaInternal.b64dec = (s) => new Uint8Array(native.b64dec(s ?? ""));
	// Half of a surrogate pair is no character: it becomes U+FFFD.
	lunaInternal.utf8enc = (s) => new Uint8Array(native.utf8enc(String(s).toWellFormed()));
	lunaInternal.utf8dec = (bytes) => {
		const u = toU8(bytes);
		return native.utf8dec(u.buffer, u.byteOffset, u.byteLength);
	};

	g.btoa = (s) => {
		s = String(s);
		const u = new Uint8Array(s.length);
		for (let i = 0; i < s.length; i++) {
			const c = s.charCodeAt(i);
			if (c > 255) throw new g.DOMException("Failed to execute 'btoa' on 'Window': The string to be encoded contains characters outside of the Latin1 range.", "InvalidCharacterError");
			u[i] = c;
		}
		return lunaInternal.b64enc(u);
	};
	g.atob = (s) => {
		let t = String(s).replace(/[\t\n\f\r ]+/g, "");
		if (t.length % 4 === 0) t = t.replace(/==?$/, "");
		if (t.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(t)) throw new g.DOMException("Failed to execute 'atob' on 'Window': The string to be decoded is not correctly encoded.", "InvalidCharacterError");
		let out = "";
		for (const c of lunaInternal.b64dec(t + "===".slice((t.length + 3) % 4))) out += String.fromCharCode(c);
		return out;
	};

	// ---------------------------------------------------------------- console
	// An error's stack without the name and message it begins with.
	const frames = (lunaInternal.frames = (err) => {
		const stack = String(err?.stack ?? "");
		const at = stack.search(/^ {4}at /m);
		return at >= 0 ? stack.slice(at) : stack.includes(String(err?.message ?? "")) ? "" : stack;
	});
	const fmt = (a, depth = 0) => {
		if (typeof a === "string") return a;
		if (a instanceof Error) {
			const cause = a.cause === undefined || depth > 2 ? "" : `\nCaused by: ${fmt(a.cause, depth + 1)}`;
			const at = frames(a);
			return `${a.name}: ${a.message}${at ? `\n${at}` : ""}${cause}`;
		}
		if (typeof a === "function") return `[Function ${a.name || "anonymous"}]`;
		if (typeof a === "bigint") return `${a}n`;
		if (typeof a === "symbol") return a.toString();
		if (a === undefined) return "undefined";
		if (a === null || typeof a !== "object") return String(a);
		if (depth > 2) return Array.isArray(a) ? "[Array]" : "[Object]";
		try {
			const seen = new WeakSet();
			return JSON.stringify(a, (k, v) => {
				if (typeof v === "bigint") return `${v}n`;
				if (typeof v === "function") return `[Function ${v.name || "anonymous"}]`;
				if (v && typeof v === "object") {
					if (seen.has(v)) return "[Circular]";
					seen.add(v);
				}
				return v;
			});
		} catch {
			return Object.prototype.toString.call(a);
		}
	};
	lunaInternal.format = (...args) => {
		if (typeof args[0] === "string" && /%[sdifjoO%]/.test(args[0])) {
			let i = 1;
			const first = args[0].replace(/%([sdifjoO%])/g, (m, c) => {
				if (c === "%") return "%";
				if (i >= args.length) return m;
				const v = args[i++];
				switch (c) {
					case "s":
						return typeof v === "string" ? v : fmt(v);
					case "d":
					case "i":
						return String(parseInt(v));
					case "f":
						return String(parseFloat(v));
					default:
						return fmt(v);
				}
			});
			return [first, ...args.slice(i).map((a) => fmt(a))].join(" ");
		}
		return args.map((a) => fmt(a)).join(" ");
	};
	const log =
		(level) =>
		(...args) => {
			try {
				callOp("log", { plugin: lunaInternal.pluginFromStack(), level, msg: lunaInternal.format(...args) });
			} catch {}
		};
	const counts = {};
	const timersLabel = {};
	g.console = {
		log: log("info"),
		info: log("info"),
		warn: log("warn"),
		error: log("error"),
		debug: log("debug"),
		trace: log("debug"),
		dir: log("info"),
		dirxml: log("info"),
		table: log("info"),
		group: () => {},
		groupCollapsed: () => {},
		groupEnd: () => {},
		clear: () => {},
		profile: () => {},
		profileEnd: () => {},
		timeStamp: () => {},
		assert: (cond, ...a) => {
			if (!cond) log("error")("Assertion failed", ...a);
		},
		count: (l = "default") => log("info")(`${l}: ${(counts[l] = (counts[l] ?? 0) + 1)}`),
		countReset: (l = "default") => delete counts[l],
		time: (l = "default") => (timersLabel[l] = Date.now()),
		timeEnd: (l = "default") => log("info")(`${l}: ${Date.now() - (timersLabel[l] ?? Date.now())}ms`),
		timeLog: (l = "default") => log("info")(`${l}: ${Date.now() - (timersLabel[l] ?? Date.now())}ms`),
	};

	// ---------------------------------------------------------------- timers
	// All timers live here; Rust calls __luna_tick() for each due one and sleeps until the next.
	const timers = new Map();
	let timerSeq = 1;
	// The plugin whose timer or animation-frame callback is running: timers it
	// sets belong to it without reading a stack trace (which costs far more
	// than the timer itself for a 60 Hz animation loop).
	lunaInternal.running = undefined;
	// Nested timers are clamped as in browsers: a timer set by a timer task
	// (or by the promise jobs that follow it) more than 5 levels deep waits
	// at least 4 ms, and intervals repeat at most every 4 ms, so a
	// `setTimeout(f, 0)` / `setImmediate` chain cannot spin a core. While the
	// window is not focused the floor is one frame (16 ms).
	const NEST_LEVELS = 5;
	let nestNow = 0;
	let nestGen = 0;
	lunaInternal.focused = true;
	lunaInternal.setTimersFocused = (focused) => {
		lunaInternal.focused = !!focused;
	};
	const clampFloor = () => (lunaInternal.focused ? 4 : 16);
	const addTimer = (cb, ms, args, repeat, internal, shared) => {
		let delay = Math.max(0, Number(ms) || 0);
		const rawEvery = repeat ? Math.max(1, delay) : 0;
		const nesting = internal ? 0 : nestNow + 1;
		if (!internal && (repeat || nesting > NEST_LEVELS)) delay = Math.max(delay, clampFloor());
		const plugin = internal || shared ? undefined : lunaInternal.currentPlugin();
		if (plugin !== undefined) lunaInternal.lateWork?.(plugin);
		const id = timerSeq++;
		const { turn } = lunaInternal;
		timers.set(id, { cb, args, due: Date.now() + delay, every: rawEvery, plugin, internal: !!internal, nesting, turn: plugin === undefined || plugin === turn ? turn : undefined });
		return id;
	};
	// While the window is hidden (minimized, closed to the tray) plugin timers
	// run at most once a second, together, as in a browser's background tab;
	// the runtime's own timers keep their time.
	const HIDDEN_STEP = 1000;
	let hiddenRun = 0;
	lunaInternal.hidden = false;
	const dueOf = (t) => (lunaInternal.hidden && !t.internal ? Math.max(t.due, hiddenRun + HIDDEN_STEP) : t.due);
	lunaInternal.setTimersHidden = (hidden) => {
		lunaInternal.hidden = hidden;
		hiddenRun = Date.now();
	};
	// Runtime bookkeeping timers: never cleared with a plugin's own timers.
	lunaInternal.internalTimeout = (cb, ms) => addTimer(cb, ms, [], false, true);
	lunaInternal.clearInternal = (id) => void timers.delete(id);
	// Node's `timer.unref()`: a forked process does not stay for it.
	lunaInternal.holdTimer = (id, holds) => {
		const t = timers.get(id);
		if (t) t.weak = !holds;
	};
	lunaInternal.timersHold = () => {
		for (const t of timers.values()) if (!t.weak) return true;
		return false;
	};
	lunaInternal.maybeGc = () => native.gcMaybe?.();
	// A timer of the runtime's shared state (the player element's
	// `timeupdate`), started by whichever plugin's action happened to be on
	// the stack: no plugin owns it, so disabling that plugin does not stop
	// it. It keeps a plugin timer's clamps and the hidden window's pace.
	lunaInternal.sharedInterval = (cb, ms) => addTimer(cb, ms, [], true, false, true);
	const timerId = (t) => (typeof t === "object" && t !== null ? t[Symbol.toPrimitive]?.() ?? t.id : t);
	g.setTimeout = (cb, ms, ...args) => addTimer(cb, ms, args, false);
	g.setInterval = (cb, ms, ...args) => addTimer(cb, ms, args, true);
	g.setImmediate = (cb, ...args) => addTimer(cb, 0, args, false);
	g.clearTimeout = g.clearInterval = g.clearImmediate = (t) => void timers.delete(timerId(t));
	g.requestAnimationFrame = (cb) => addTimer(() => cb(g.performance.now()), 16, [], false);
	g.cancelAnimationFrame = g.clearTimeout;
	g.requestIdleCallback = (cb) => addTimer(() => cb({ didTimeout: false, timeRemaining: () => 10 }), 1, [], false);
	g.cancelIdleCallback = g.clearTimeout;
	lunaInternal.clearTimersOf = (plugin) => {
		for (const [id, t] of timers) if (t.plugin === plugin) timers.delete(id);
	};
	// `TIDALFAST_LUNA_STATS`: what ran, summed per 10 s (see LoopStats in runtime.rs).
	const stats = new Map();
	let statsSince = Date.now();
	const stat = g.__lunaStatsOn
		? (key, t0) => {
				const s = stats.get(key) ?? { n: 0, ms: 0 };
				s.n++;
				s.ms += Date.now() - t0;
				stats.set(key, s);
			}
		: null;
	lunaInternal.stat = stat;
	// The time to the next timer (-1: none).
	const nextDue = () => {
		let next = -1;
		for (const t of timers.values()) {
			const d = Math.max(0, dueOf(t) - Date.now());
			if (next < 0 || d < next) next = d;
		}
		return next;
	};
	// The timers that came due together, in their order, still to run.
	let batch = [];
	let batchAt = 0;
	const inBatch = () => {
		while (batchAt < batch.length && !timers.has(batch[batchAt][0])) batchAt++;
		return batchAt < batch.length;
	};
	// Runs one due timer and returns the time to the next: each is a task of
	// its own, and the promise jobs it leaves come before the next one.
	// `peek`: only the time to the next timer, nothing run.
	g.__luna_tick = (mode) => {
		if (mode === "peek") {
			nestNow = 0;
			return inBatch() ? 0 : nextDue();
		}
		const now = Date.now();
		if (!inBatch()) {
			batchAt = 0;
			batch = [];
			for (const [id, t] of timers) if (dueOf(t) <= now) batch.push([id, t]);
			batch.sort((a, b) => a[1].due - b[1].due || Number(b[1].internal) - Number(a[1].internal) || a[0] - b[0]);
			if (lunaInternal.hidden && batch.some(([, t]) => !t.internal)) hiddenRun = now;
		}
		if (inBatch()) {
			const [id, t] = batch[batchAt++];
			if (t.every) {
				const step = t.internal ? t.every : Math.max(t.every, clampFloor());
				t.due = now + step;
			} else timers.delete(id);
			const t0 = stat ? Date.now() : 0;
			lunaInternal.running = t.plugin;
			// Whose turn it and the promise jobs that follow it are.
			lunaInternal.turn = t.turn;
			nestNow = t.nesting ?? 0;
			try {
				// Called on the window, as in a browser, and not on the timer.
				if (typeof t.cb === "function") apply(t.cb, g, t.args);
			} catch (err) {
				lunaInternal.reportError(err);
			} finally {
				lunaInternal.running = undefined;
				if (lunaInternal.turn !== t.turn) lunaInternal.turn = undefined;
				// Its nesting carries over to the promise jobs that follow it,
				// then ends with that microtask turn.
				const gen = ++nestGen;
				nestNow = t.nesting ?? 0;
				if (nestNow > 0)
					Promise.resolve().then(() => {
						if (nestGen === gen) nestNow = 0;
					});
			}
			if (stat) stat(`timer ${t.plugin ?? "luna"}${t.every ? ` every ${t.every}ms` : ""}`, t0);
		} else {
			nestNow = 0;
			lunaInternal.turn = undefined;
		}
		if (stat && now - statsSince >= 10000) {
			const parts = [...stats].sort((a, b) => b[1].ms - a[1].ms || b[1].n - a[1].n).map(([k, s]) => `${k}: ${s.n}x ${s.ms}ms`);
			callOp("log", { plugin: null, level: "info", msg: `js stats ${Math.round((now - statsSince) / 1000)}s: ${parts.join("; ")}` });
			stats.clear();
			statsSince = now;
		}
		return inBatch() ? 0 : nextDue();
	};
	lunaInternal.reportError = (err) => {
		// A call of a plugin that was stopped meanwhile.
		if (String(err?.message ?? "").startsWith("ECANCELED: the plugin stopped")) return;
		const stack = err?.stack ?? "";
		try {
			callOp("log", { plugin: lunaInternal.pluginFromStack(stack), level: "error", msg: `Uncaught ${fmt(err)}` });
		} catch {}
	};

	// V8 stack API (`Error.captureStackTrace` + `Error.prepareStackTrace`
	// receiving CallSites), which libraries such as depd use while loading.
	// QuickJS's CallSites lack some of V8's methods; fill them in.
	{
		const callSiteDefaults = {
			getFileName: () => undefined,
			getLineNumber: () => null,
			getColumnNumber: () => null,
			getFunctionName: () => null,
			getFunction: () => undefined,
			getThis: () => undefined,
			getTypeName: () => null,
			getMethodName: () => null,
			getEvalOrigin: () => undefined,
			getScriptNameOrSourceURL() {
				return this.getFileName();
			},
			getScriptHash: () => "",
			getEnclosingLineNumber: () => null,
			getEnclosingColumnNumber: () => null,
			getPosition: () => 0,
			getPromiseIndex: () => null,
			isEval: () => false,
			isNative: () => false,
			isToplevel: () => true,
			isConstructor: () => false,
			isAsync: () => false,
			isPromiseAll: () => false,
			toString() {
				return `${this.getFunctionName() ?? "<anonymous>"} (${this.getFileName() ?? "<anonymous>"}:${this.getLineNumber()}:${this.getColumnNumber()})`;
			},
		};
		class CallSite {
			constructor(fn, file, line, col) {
				Object.assign(this, { fn, file, line, col });
			}
			getFileName() {
				return this.file;
			}
			getLineNumber() {
				return this.line;
			}
			getColumnNumber() {
				return this.col;
			}
			getFunctionName() {
				return this.fn;
			}
		}
		for (const [k, v] of Object.entries(callSiteDefaults)) if (!(k in CallSite.prototype)) CallSite.prototype[k] = v;
		const parseSites = (stack) =>
			String(stack ?? "")
				.split("\n")
				.map((l) => /^\s*at (?:(.*?) \()?(.*?)(?::(\d+):(\d+))?\)?$/.exec(l))
				.filter(Boolean)
				.map((m) => new CallSite(m[1] ?? null, m[2], m[3] ? +m[3] : null, m[4] ? +m[4] : null));
		const native = Error.captureStackTrace;
		let patched = false;
		// `getFunction` answers as V8's does for strict code: a frame may be
		// one of these shims', whose functions are not for plugins (`callOp`).
		const patchNativeSites = (sites) => {
			if (patched || !Array.isArray(sites) || !sites[0]) return;
			patched = true;
			const proto = Object.getPrototypeOf(sites[0]);
			if (proto && proto !== Object.prototype) for (const [k, v] of Object.entries(callSiteDefaults)) if (typeof proto[k] !== "function" || k === "getFunction") Object.defineProperty(proto, k, { value: v, configurable: true, writable: true });
		};
		Error.stackTraceLimit ??= 10;
		// The engine's stack has only the frames; V8's begins with the
		// error's name and message, which is all many plugins show of it.
		const text = (v, or) => (v === undefined ? or : String(v));
		const titled = (e, sites) => {
			let title = "Error";
			try {
				const [name, msg] = [text(e.name, "Error"), text(e.message, "")];
				title = msg === "" ? name : name === "" ? msg : `${name}: ${msg}`;
			} catch {}
			for (const site of sites) {
				const file = site.getFileName();
				const line = site.getLineNumber();
				title += `\n    at ${site.getFunctionName() || "<anonymous>"} (${site.isNative() || !file ? "native" : line > 0 ? `${file}:${line}:${site.getColumnNumber()}` : file})`;
			}
			return title;
		};
		const engine = Object.getOwnPropertyDescriptor(Error, "prepareStackTrace");
		const setHook = (fn) => engine.set.call(Error, fn);
		if (typeof engine?.set === "function") {
			let own;
			Object.defineProperty(Error, "prepareStackTrace", {
				get: () => own,
				set(fn) {
					own = fn;
					setHook(typeof fn === "function" ? fn : titled);
				},
				configurable: true,
			});
			// Before a plugin's hook gets to see one.
			setHook((_, sites) => (patchNativeSites(sites), ""));
			void new Error();
			setHook(titled);
		}
		Error.captureStackTrace = function captureStackTrace(obj, fn) {
			if (typeof native === "function") {
				const prep = Error.prepareStackTrace;
				if (typeof prep === "function") {
					// Let the engine build its CallSites, complete them, then hand over.
					let sites;
					setHook((e, s) => ((sites = s), ""));
					try {
						native.call(this, obj, fn);
						void obj.stack;
					} finally {
						setHook(prep);
					}
					if (Array.isArray(sites)) {
						patchNativeSites(sites);
						const v = prep(obj, sites);
						Object.defineProperty(obj, "stack", { value: v, configurable: true, writable: true });
						return;
					}
				}
				try {
					return native.call(this, obj, fn);
				} catch {}
			}
			const raw = new Error().stack ?? "";
			const prep = Error.prepareStackTrace;
			const value = typeof prep === "function" ? prep(obj, parseSites(raw).slice(1)) : raw.split("\n").slice(1).join("\n");
			Object.defineProperty(obj, "stack", { value, configurable: true, writable: true });
		};
	}

	g.queueMicrotask ??= (cb) => Promise.resolve().then(cb).catch(lunaInternal.reportError);
	Promise.withResolvers ??= function () {
		let resolve, reject;
		const promise = new this((a, b) => ((resolve = a), (reject = b)));
		return { promise, resolve, reject };
	};
	// A copy of stored settings: a function in them stays as it is, where
	// `structuredClone` (js/clone.js) refuses.
	lunaInternal.copyValue = (v) => {
		const seen = new Map();
		const clone = (x) => {
			if (x === null || typeof x !== "object") return x;
			if (seen.has(x)) return seen.get(x);
			if (x instanceof Date) return new Date(x.getTime());
			if (x instanceof RegExp) return new RegExp(x.source, x.flags);
			if (x instanceof DataView) return new DataView(x.buffer.slice(x.byteOffset, x.byteOffset + x.byteLength));
			if (ArrayBuffer.isView(x)) return x.slice();
			if (x instanceof ArrayBuffer) return x.slice(0);
			if (x instanceof Map) {
				const m = new Map();
				seen.set(x, m);
				for (const [k, val] of x) m.set(clone(k), clone(val));
				return m;
			}
			if (x instanceof Set) {
				const s = new Set();
				seen.set(x, s);
				for (const val of x) s.add(clone(val));
				return s;
			}
			const out = Array.isArray(x) ? [] : {};
			seen.set(x, out);
			for (const k of Object.keys(x)) out[k] = clone(x[k]);
			return out;
		};
		return clone(v);
	};

	// ---------------------------------------------------------------- clock and random bytes
	// The rest of `performance` and `crypto`: js/timing.js, js/crypto.js.
	// A page's clock runs from when it was opened, and TIDAL's is open for
	// seconds before a plugin's code runs: a throttle that starts at 0
	// (waveform-seekbar's `performance.now() - last < 500`) lets its first call
	// through.
	const t0 = Date.now() - 5000;
	g.performance = { now: () => Date.now() - t0, timeOrigin: t0 };
	lunaInternal.randomBytes = (n) => lunaInternal.b64dec(callOp("crypto.random", { n }));

	// ---------------------------------------------------------------- events
	class Event {
		constructor(type, init = {}) {
			// As Chromium's: the type is required, `isTrusted` is false for
			// an event a script makes (the app's input sets it true), the
			// time is milliseconds since the page started.
			if (arguments.length === 0) throw new TypeError(`Failed to construct '${new.target?.name ?? "Event"}': 1 argument required, but only 0 present.`);
			this.type = String(type);
			this.bubbles = !!init?.bubbles;
			this.cancelable = !!init?.cancelable;
			this.composed = !!init?.composed;
			this.defaultPrevented = false;
			this.eventPhase = 0;
			this.timeStamp = g.performance?.now?.() ?? Date.now();
			this.target = null;
			this.currentTarget = null;
			Object.defineProperty(this, "isTrusted", { value: false, enumerable: true, configurable: true });
		}
		// A passive listener cannot cancel the event.
		preventDefault() {
			if (this.cancelable && !this._inPassive) this.defaultPrevented = true;
		}
		stopPropagation() {}
		stopImmediatePropagation() {
			this._stop = true;
		}
	}
	// In a browser these are getters on the prototype, so an event's JSON
	// says only whether it is trusted (and never what it points at).
	Object.defineProperty(Event.prototype, "toJSON", {
		value() {
			return { isTrusted: this.isTrusted };
		},
		writable: true,
		configurable: true,
	});
	class CustomEvent extends Event {
		constructor(type, init = {}) {
			super(type, init);
			this.detail = init.detail ?? null;
		}
	}
	class EventTarget {
		#l = new Map();
		addEventListener(type, cb, opts) {
			if (!cb) return;
			const capture = typeof opts === "boolean" ? opts : !!opts?.capture;
			const once = typeof opts === "object" && !!opts?.once;
			const signal = typeof opts === "object" ? opts?.signal : undefined;
			if (signal?.aborted) return;
			let list = this.#l.get(type);
			if (!list) {
				list = [];
				this.#l.set(type, list);
			}
			if (list.some((x) => x.cb === cb && x.capture === capture)) return;
			const entry = { cb, once, capture, signal: null, onAbort: null };
			if (signal && typeof signal.addEventListener === "function") {
				entry.signal = signal;
				entry.onAbort = () => this.removeEventListener(type, cb, capture);
				signal.addEventListener("abort", entry.onAbort, { once: true });
			}
			list.push(entry);
		}
		removeEventListener(type, cb, opts) {
			const list = this.#l.get(type);
			if (!list) return;
			const capture = typeof opts === "boolean" ? opts : !!opts?.capture;
			const next = [];
			for (const x of list) {
				if (x.cb === cb && x.capture === capture) {
					if (x.signal && x.onAbort) x.signal.removeEventListener("abort", x.onAbort);
					continue;
				}
				next.push(x);
			}
			if (next.length) this.#l.set(type, next);
			else this.#l.delete(type);
		}
		dispatchEvent(ev) {
			ev.target ??= this;
			ev.currentTarget = this;
			for (const x of [...(this.#l.get(ev.type) ?? [])]) {
				if (x.once) this.removeEventListener(ev.type, x.cb, x.capture);
				try {
					typeof x.cb === "function" ? x.cb.call(this, ev) : x.cb.handleEvent(ev);
				} catch (err) {
					lunaInternal.threwIn = ev;
					lunaInternal.reportError(err);
				}
				if (ev._stop) break;
			}
			return !ev.defaultPrevented;
		}
	}
	g.Event = Event;
	g.CustomEvent = CustomEvent;
	g.EventTarget = EventTarget;
	// `code`: the legacy number browsers still give each named exception
	// (a full store is QuotaExceededError, 22, which code checks for).
	const DOM_CODES = { IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5, NoModificationAllowedError: 7, NotFoundError: 8, NotSupportedError: 9, InvalidStateError: 11, SyntaxError: 12, InvalidModificationError: 13, NamespaceError: 14, InvalidAccessError: 15, TypeMismatchError: 17, SecurityError: 18, NetworkError: 19, AbortError: 20, URLMismatchError: 21, QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24, DataCloneError: 25 };
	g.DOMException ??= class DOMException extends Error {
		constructor(message = "", name = "Error") {
			super(message);
			this.name = name;
		}
		get code() {
			return DOM_CODES[this.name] ?? 0;
		}
	};
	class AbortSignal extends EventTarget {
		constructor() {
			super();
			this.aborted = false;
			this.reason = undefined;
		}
		throwIfAborted() {
			if (this.aborted) throw this.reason;
		}
		static abort(reason) {
			const c = new AbortController();
			c.abort(reason);
			return c.signal;
		}
		static timeout(ms) {
			const c = new AbortController();
			setTimeout(() => c.abort(new DOMException("The operation timed out.", "TimeoutError")), ms);
			return c.signal;
		}
		static any(signals) {
			const c = new AbortController();
			const list = [...signals];
			for (const s of list) {
				if (s?.aborted) {
					c.abort(s.reason);
					return c.signal;
				}
			}
			const bindings = [];
			const cleanup = () => {
				for (const [sig, fn] of bindings) sig.removeEventListener("abort", fn);
				bindings.length = 0;
			};
			for (const s of list) {
				if (!s || typeof s.addEventListener !== "function") continue;
				const onAbort = () => {
					cleanup();
					c.abort(s.reason);
				};
				bindings.push([s, onAbort]);
				s.addEventListener("abort", onAbort, { once: true });
			}
			return c.signal;
		}
	}
	class AbortController {
		constructor() {
			this.signal = new AbortSignal();
		}
		abort(reason) {
			const s = this.signal;
			if (s.aborted) return;
			s.aborted = true;
			s.reason = reason ?? new DOMException("This operation was aborted", "AbortError");
			s.dispatchEvent(new Event("abort"));
		}
	}
	lunaInternal.handlers(AbortSignal, ["onabort"]);
	g.AbortController = AbortController;
	g.AbortSignal = AbortSignal;

	// ---------------------------------------------------------------- URL
	// A `%` that starts no escape stays a `%`.
	const formDecode = (x) => {
		x = x.replace(/\+/g, " ");
		try {
			return decodeURIComponent(x);
		} catch {
			return x.replace(/(?:%[0-9a-f]{2})+/gi, (run) => lunaInternal.utf8dec(Uint8Array.from(run.slice(1).split("%"), (h) => parseInt(h, 16))));
		}
	};
	class URLSearchParams {
		#p = [];
		constructor(init) {
			if (init === undefined || init === null) return;
			if (typeof init === "string") {
				const s = init.startsWith("?") ? init.slice(1) : init;
				for (const part of s.split("&")) {
					if (part === "") continue;
					const i = part.indexOf("=");
					this.#p.push(i < 0 ? [formDecode(part), ""] : [formDecode(part.slice(0, i)), formDecode(part.slice(i + 1))]);
				}
			} else if (init instanceof URLSearchParams || Array.isArray(init) || typeof init[Symbol.iterator] === "function") {
				for (const [k, v] of init) this.#p.push([String(k), String(v)]);
			} else for (const k of Object.keys(init)) if (init[k] !== undefined) this.#p.push([k, String(init[k])]);
		}
		// Takes another query without telling its URL: the URL has it already.
		static _take(params, search) {
			params.#p = new URLSearchParams(search).#p;
		}
		append(k, v) {
			this.#p.push([String(k), String(v)]);
			this._changed?.();
		}
		delete(k, v) {
			k = String(k);
			this.#p = this.#p.filter(([x, y]) => x !== k || (v !== undefined && y !== String(v)));
			this._changed?.();
		}
		get(k) {
			k = String(k);
			return this.#p.find(([x]) => x === k)?.[1] ?? null;
		}
		getAll(k) {
			k = String(k);
			return this.#p.filter(([x]) => x === k).map(([, v]) => v);
		}
		has(k, v) {
			k = String(k);
			return this.#p.some(([x, y]) => x === k && (v === undefined || y === String(v)));
		}
		set(k, v) {
			k = String(k);
			const i = this.#p.findIndex(([x]) => x === k);
			if (i < 0) this.#p.push([String(k), String(v)]);
			else {
				this.#p[i] = [String(k), String(v)];
				this.#p = this.#p.filter(([x], j) => x !== k || j === i);
			}
			this._changed?.();
		}
		sort() {
			this.#p.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
			this._changed?.();
		}
		forEach(cb, thisArg) {
			for (const [k, v] of this.#p) cb.call(thisArg, v, k, this);
		}
		keys() {
			return this.#p.map(([k]) => k)[Symbol.iterator]();
		}
		values() {
			return this.#p.map(([, v]) => v)[Symbol.iterator]();
		}
		entries() {
			return this.#p.map((x) => [...x])[Symbol.iterator]();
		}
		[Symbol.iterator]() {
			return this.entries();
		}
		get size() {
			return this.#p.length;
		}
		toString() {
			const enc = (s) => encodeURIComponent(s.toWellFormed()).replace(/%20/g, "+").replace(/[!'()~]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());
			return this.#p.map(([k, v]) => `${enc(k)}=${enc(v)}`).join("&");
		}
	}
	g.URLSearchParams = URLSearchParams;
	class URL {
		#c;
		#sp;
		constructor(href, base) {
			this.#read(String(href), base === undefined ? null : String(base));
		}
		// An address that is none is a TypeError, as in browsers, with the
		// code Node gives it.
		#read(href, base) {
			let c;
			try {
				c = callOp("url.parse", { href, base });
			} catch (e) {
				throw Object.assign(new TypeError(e.message), { code: "ERR_INVALID_URL", input: href });
			}
			this.#set(c);
		}
		#set(c) {
			this.#c = c;
			// A script may hold `searchParams` across other changes.
			if (this.#sp !== undefined) return void URLSearchParams._take(this.#sp, c.search);
			this.#sp = new URLSearchParams(c.search);
			this.#sp._changed = () => {
				const s = this.#sp.toString();
				this.#c = callOp("url.set", { href: this.#c.href, part: "search", value: s });
			};
		}
		#upd(part, value) {
			this.#set(callOp("url.set", { href: this.#c.href, part, value: String(value) }));
		}
		static canParse(h, b) {
			try {
				new URL(h, b);
				return true;
			} catch {
				return false;
			}
		}
		static parse(h, b) {
			try {
				return new URL(h, b);
			} catch {
				return null;
			}
		}
		// Blob URLs remember their blob, so an <img> or Image can load one.
		// A blob of JavaScript can be imported (a module, a Worker's script)
		// as the plugin that made the URL: its bytes are kept as they were
		// then (js/ml.js).
		static createObjectURL(blob) {
			const url = "blob:luna/" + crypto.randomUUID();
			if (blob && typeof blob === "object") {
				const owner = lunaInternal.pluginFromStack() ?? lunaInternal.running ?? null;
				lunaInternal.blobUrls.set(url, blob);
				blobOwners.set(url, owner);
				if (blob instanceof g.Blob && /^(text|application)\/(x-)?(java|ecma)script\b/i.test(blob.type)) {
					const copy = lunaInternal.blobBytes(blob).slice();
					lunaInternal.blobModules.set(url, { owner, bytes: copy });
					native.blobPut?.(url, copy.buffer, copy.byteOffset, copy.byteLength, owner);
				}
			}
			return url;
		}
		static revokeObjectURL(url) {
			const k = String(url);
			blobOwners.delete(k);
			lunaInternal.blobUrls.delete(k);
			lunaInternal.blobModules.delete(k);
			native.blobDel?.(k);
		}
		get href() {
			return this.#c.href;
		}
		set href(v) {
			this.#read(String(v), null);
		}
		get origin() {
			return this.#c.origin;
		}
		get protocol() {
			return this.#c.protocol;
		}
		set protocol(v) {
			this.#upd("protocol", v);
		}
		get username() {
			return this.#c.username;
		}
		set username(v) {
			this.#upd("username", v);
		}
		get password() {
			return this.#c.password;
		}
		set password(v) {
			this.#upd("password", v);
		}
		get host() {
			return this.#c.host;
		}
		set host(v) {
			this.#upd("host", v);
		}
		get hostname() {
			return this.#c.hostname;
		}
		set hostname(v) {
			this.#upd("hostname", v);
		}
		get port() {
			return this.#c.port;
		}
		set port(v) {
			this.#upd("port", v);
		}
		get pathname() {
			return this.#c.pathname;
		}
		set pathname(v) {
			this.#upd("pathname", v);
		}
		get search() {
			return this.#c.search;
		}
		set search(v) {
			this.#upd("search", v);
		}
		get searchParams() {
			return this.#sp;
		}
		get hash() {
			return this.#c.hash;
		}
		set hash(v) {
			this.#upd("hash", v);
		}
		toString() {
			return this.href;
		}
		toJSON() {
			return this.href;
		}
	}
	const blobOwners = new Map();
	lunaInternal.sweepBlobs = (plugin) => {
		for (const [url, owner] of [...blobOwners]) {
			if (owner !== plugin) continue;
			blobOwners.delete(url);
			lunaInternal.blobUrls.delete(url);
			lunaInternal.blobModules.delete(url);
			native.blobDel?.(url);
		}
	};
	g.URL = URL;

	// Blobs, `fetch` and form data: js/fetch.js; the streams under them:
	// js/streams.js; `structuredClone` and message channels: js/clone.js.

	// ---------------------------------------------------------------- DOMMatrix
	// 4x4 matrices in CSS's column order (m11, m12, m13, m14, m21, ...), built
	// from arrays or CSS transform lists, as `getComputedStyle(el).transform`
	// gives them (3d-cover reads TIDAL's cover tilt this way).
	const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
	const mul4 = (a, b) => {
		const out = new Array(16);
		for (let c = 0; c < 4; c++)
			for (let r = 0; r < 4; r++) {
				let s = 0;
				for (let k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k];
				out[c * 4 + r] = s;
			}
		return out;
	};
	const ANGLE = { deg: Math.PI / 180, rad: 1, grad: Math.PI / 200, turn: 2 * Math.PI };
	// One CSS transform list as a matrix and whether it is 2-D; `box` sizes
	// percentages (none: a percentage is a syntax error, as for DOMMatrix).
	const parseTransform = (text, box) => {
		const s = String(text ?? "").trim();
		if (s === "" || s === "none") return { m: IDENTITY.slice(), is2D: true };
		let m = IDENTITY.slice();
		let is2D = true;
		const re = /([a-zA-Z0-9]+)\(([^)]*)\)/gy;
		let at = 0;
		const bad = () => {
			throw new DOMException(`Failed to parse '${s}' as a transform list`, "SyntaxError");
		};
		while (at < s.length) {
			while (s[at] === " " || s[at] === "\t" || s[at] === "\n") at++;
			if (at >= s.length) break;
			re.lastIndex = at;
			const hit = re.exec(s);
			if (!hit) bad();
			at = re.lastIndex;
			const fn = hit[1].toLowerCase();
			const args = hit[2].split(",").map((a) => a.trim()).filter((a) => a !== "");
			const len = (a, axis) => {
				const v = /^(-?[\d.]+(?:e[+-]?\d+)?)(px|%)?$/i.exec(a);
				if (!v) bad();
				if (v[2] === "%") return box ? (parseFloat(v[1]) / 100) * (axis === 1 ? box[1] : box[0]) : bad();
				if (!v[2] && parseFloat(v[1]) !== 0 && fn !== "matrix" && fn !== "matrix3d") bad();
				return parseFloat(v[1]);
			};
			const num = (a) => {
				const v = Number(a);
				if (!Number.isFinite(v)) bad();
				return v;
			};
			const ang = (a) => {
				const v = /^(-?[\d.]+(?:e[+-]?\d+)?)(deg|rad|grad|turn)?$/i.exec(a);
				if (!v || (!v[2] && parseFloat(v[1]) !== 0)) bad();
				return parseFloat(v[1]) * ANGLE[(v[2] ?? "rad").toLowerCase()];
			};
			const f = IDENTITY.slice();
			const rot = (x, y, z, a) => {
				const n = Math.hypot(x, y, z) || 1;
				[x, y, z] = [x / n, y / n, z / n];
				const c = Math.cos(a);
				const sn = Math.sin(a);
				const t = 1 - c;
				f.splice(0, 16, t * x * x + c, t * x * y + sn * z, t * x * z - sn * y, 0, t * x * y - sn * z, t * y * y + c, t * y * z + sn * x, 0, t * x * z + sn * y, t * y * z - sn * x, t * z * z + c, 0, 0, 0, 0, 1);
			};
			switch (fn) {
				case "matrix":
					if (args.length !== 6) bad();
					[f[0], f[1], f[4], f[5], f[12], f[13]] = args.map(num);
					break;
				case "matrix3d":
					if (args.length !== 16) bad();
					f.splice(0, 16, ...args.map(num));
					is2D = false;
					break;
				case "translate":
					f[12] = len(args[0] ?? "0", 0);
					f[13] = len(args[1] ?? "0", 1);
					break;
				case "translatex":
					f[12] = len(args[0], 0);
					break;
				case "translatey":
					f[13] = len(args[0], 1);
					break;
				case "translatez":
					f[14] = len(args[0], 2);
					is2D = false;
					break;
				case "translate3d":
					[f[12], f[13], f[14]] = [len(args[0], 0), len(args[1], 1), len(args[2], 2)];
					is2D = false;
					break;
				case "scale":
					f[0] = num(args[0]);
					f[5] = num(args[1] ?? args[0]);
					break;
				case "scalex":
					f[0] = num(args[0]);
					break;
				case "scaley":
					f[5] = num(args[0]);
					break;
				case "scalez":
					f[10] = num(args[0]);
					is2D = false;
					break;
				case "scale3d":
					[f[0], f[5], f[10]] = args.map(num);
					is2D = false;
					break;
				case "rotate":
				case "rotatez":
					rot(0, 0, 1, ang(args[0]));
					if (fn === "rotatez") is2D = false;
					break;
				case "rotatex":
					rot(1, 0, 0, ang(args[0]));
					is2D = false;
					break;
				case "rotatey":
					rot(0, 1, 0, ang(args[0]));
					is2D = false;
					break;
				case "rotate3d":
					rot(num(args[0]), num(args[1]), num(args[2]), ang(args[3]));
					is2D = false;
					break;
				case "skew":
					f[4] = Math.tan(ang(args[0]));
					f[1] = Math.tan(ang(args[1] ?? "0"));
					break;
				case "skewx":
					f[4] = Math.tan(ang(args[0]));
					break;
				case "skewy":
					f[1] = Math.tan(ang(args[0]));
					break;
				case "perspective": {
					const d = args[0] === "none" ? 0 : len(args[0], 2);
					if (d > 0) f[11] = -1 / d;
					is2D = false;
					break;
				}
				default:
					bad();
			}
			m = mul4(m, f);
		}
		return { m, is2D };
	};
	lunaInternal.parseTransform = parseTransform;
	const NAMES = [];
	for (let c = 1; c <= 4; c++) for (let r = 1; r <= 4; r++) NAMES.push(`m${c}${r}`);
	const ALIAS = { a: 0, b: 1, c: 4, d: 5, e: 12, f: 13 };
	const inverse4 = (m) => {
		const inv = new Array(16);
		inv[0] = m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15] + m[9] * m[7] * m[14] + m[13] * m[6] * m[11] - m[13] * m[7] * m[10];
		inv[4] = -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15] - m[8] * m[7] * m[14] - m[12] * m[6] * m[11] + m[12] * m[7] * m[10];
		inv[8] = m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15] + m[8] * m[7] * m[13] + m[12] * m[5] * m[11] - m[12] * m[7] * m[9];
		inv[12] = -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14] - m[8] * m[6] * m[13] - m[12] * m[5] * m[10] + m[12] * m[6] * m[9];
		inv[1] = -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15] - m[9] * m[3] * m[14] - m[13] * m[2] * m[11] + m[13] * m[3] * m[10];
		inv[5] = m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15] + m[8] * m[3] * m[14] + m[12] * m[2] * m[11] - m[12] * m[3] * m[10];
		inv[9] = -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15] - m[8] * m[3] * m[13] - m[12] * m[1] * m[11] + m[12] * m[3] * m[9];
		inv[13] = m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14] + m[8] * m[2] * m[13] + m[12] * m[1] * m[10] - m[12] * m[2] * m[9];
		inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15] + m[5] * m[3] * m[14] + m[13] * m[2] * m[7] - m[13] * m[3] * m[6];
		inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15] - m[4] * m[3] * m[14] - m[12] * m[2] * m[7] + m[12] * m[3] * m[6];
		inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15] + m[4] * m[3] * m[13] + m[12] * m[1] * m[7] - m[12] * m[3] * m[5];
		inv[14] = -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14] - m[4] * m[2] * m[13] - m[12] * m[1] * m[6] + m[12] * m[2] * m[5];
		inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11] - m[5] * m[3] * m[10] - m[9] * m[2] * m[7] + m[9] * m[3] * m[6];
		inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11] + m[4] * m[3] * m[10] + m[8] * m[2] * m[7] - m[8] * m[3] * m[6];
		inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11] - m[4] * m[3] * m[9] - m[8] * m[1] * m[7] + m[8] * m[3] * m[5];
		inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10] + m[4] * m[2] * m[9] + m[8] * m[1] * m[6] - m[8] * m[2] * m[5];
		const det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
		return det === 0 ? null : inv.map((v) => v / det);
	};
	class DOMMatrixReadOnly {
		constructor(init) {
			let m = IDENTITY.slice();
			let is2D = true;
			if (typeof init === "string") ({ m, is2D } = parseTransform(init));
			else if (init != null && typeof init.length === "number") {
				const a = Array.from(init, Number);
				if (a.length === 6) m = [a[0], a[1], 0, 0, a[2], a[3], 0, 0, 0, 0, 1, 0, a[4], a[5], 0, 1];
				else if (a.length === 16) {
					m = a;
					is2D = false;
				} else throw new TypeError("A DOMMatrix needs 6 or 16 values");
			} else if (init !== undefined) throw new TypeError("Unsupported DOMMatrix init");
			Object.defineProperty(this, "_m", { value: m, writable: true });
			Object.defineProperty(this, "_2d", { value: is2D, writable: true });
		}
		static fromMatrix(o) {
			const copy = (m, is2D) => Object.assign(new this(m), { _2d: is2D });
			if (o instanceof DOMMatrixReadOnly) return copy(o._m.slice(), o._2d);
			const v = o ?? {};
			const flat = ![v.m13, v.m14, v.m23, v.m24, v.m31, v.m32, v.m34, v.m43].some(Boolean) && (v.m33 ?? 1) === 1 && (v.m44 ?? 1) === 1;
			return copy([v.m11 ?? v.a ?? 1, v.m12 ?? v.b ?? 0, v.m13 ?? 0, v.m14 ?? 0, v.m21 ?? v.c ?? 0, v.m22 ?? v.d ?? 1, v.m23 ?? 0, v.m24 ?? 0, v.m31 ?? 0, v.m32 ?? 0, v.m33 ?? 1, v.m34 ?? 0, v.m41 ?? v.e ?? 0, v.m42 ?? v.f ?? 0, v.m43 ?? 0, v.m44 ?? 1], v.is2D ?? flat);
		}
		static fromFloat32Array(a) {
			return new this(a);
		}
		static fromFloat64Array(a) {
			return new this(a);
		}
		get is2D() {
			return this._2d;
		}
		get isIdentity() {
			return this._m.every((v, i) => v === IDENTITY[i]);
		}
		multiply(o) {
			return DOMMatrix.fromMatrix(this).multiplySelf(o);
		}
		translate(x = 0, y = 0, z = 0) {
			return DOMMatrix.fromMatrix(this).translateSelf(x, y, z);
		}
		scale(x = 1, y = x, z = 1) {
			return DOMMatrix.fromMatrix(this).scaleSelf(x, y, z);
		}
		rotate(x = 0, y, z) {
			return DOMMatrix.fromMatrix(this).rotateSelf(x, y, z);
		}
		rotateAxisAngle(x = 0, y = 0, z = 0, a = 0) {
			return DOMMatrix.fromMatrix(this).multiplySelf(new DOMMatrix(`rotate3d(${x}, ${y}, ${z}, ${a}deg)`));
		}
		skewX(a = 0) {
			return this.multiply(new DOMMatrix(`skewX(${a}deg)`));
		}
		skewY(a = 0) {
			return this.multiply(new DOMMatrix(`skewY(${a}deg)`));
		}
		inverse() {
			return DOMMatrix.fromMatrix(this).invertSelf();
		}
		flipX() {
			return this.multiply(new DOMMatrix([-1, 0, 0, 1, 0, 0]));
		}
		flipY() {
			return this.multiply(new DOMMatrix([1, 0, 0, -1, 0, 0]));
		}
		transformPoint(p = {}) {
			const [x, y, z, w] = [p.x ?? 0, p.y ?? 0, p.z ?? 0, p.w ?? 1];
			const m = this._m;
			const rx = m[0] * x + m[4] * y + m[8] * z + m[12] * w;
			const ry = m[1] * x + m[5] * y + m[9] * z + m[13] * w;
			const rz = m[2] * x + m[6] * y + m[10] * z + m[14] * w;
			const rw = m[3] * x + m[7] * y + m[11] * z + m[15] * w;
			return g.DOMPoint ? new g.DOMPoint(rx, ry, rz, rw) : { x: rx, y: ry, z: rz, w: rw };
		}
		toFloat32Array() {
			return Float32Array.from(this._m);
		}
		toFloat64Array() {
			return Float64Array.from(this._m);
		}
		toString() {
			const m = this._m;
			return this._2d ? `matrix(${[m[0], m[1], m[4], m[5], m[12], m[13]].join(", ")})` : `matrix3d(${m.join(", ")})`;
		}
		toJSON() {
			const o = { is2D: this.is2D, isIdentity: this.isIdentity };
			for (const [k, i] of Object.entries(ALIAS)) o[k] = this._m[i];
			NAMES.forEach((k, i) => (o[k] = this._m[i]));
			return o;
		}
	}
	for (const [i, k] of NAMES.entries()) Object.defineProperty(DOMMatrixReadOnly.prototype, k, { get() { return this._m[i]; }, configurable: true });
	for (const [k, i] of Object.entries(ALIAS)) Object.defineProperty(DOMMatrixReadOnly.prototype, k, { get() { return this._m[i]; }, configurable: true });
	class DOMMatrix extends DOMMatrixReadOnly {
		multiplySelf(o) {
			const b = o instanceof DOMMatrixReadOnly ? o : DOMMatrixReadOnly.fromMatrix(o);
			this._m = mul4(this._m, b._m);
			this._2d = this._2d && b._2d;
			return this;
		}
		preMultiplySelf(o) {
			const b = o instanceof DOMMatrixReadOnly ? o : DOMMatrixReadOnly.fromMatrix(o);
			this._m = mul4(b._m, this._m);
			this._2d = this._2d && b._2d;
			return this;
		}
		translateSelf(x = 0, y = 0, z = 0) {
			return this.multiplySelf(new DOMMatrixReadOnly(z ? [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1] : [1, 0, 0, 1, x, y]));
		}
		scaleSelf(x = 1, y = x, z = 1) {
			return this.multiplySelf(new DOMMatrixReadOnly(z !== 1 ? [x, 0, 0, 0, 0, y, 0, 0, 0, 0, z, 0, 0, 0, 0, 1] : [x, 0, 0, y, 0, 0]));
		}
		rotateSelf(x = 0, y, z) {
			// One angle turns about z; three are x, then y, then z.
			if (y === undefined && z === undefined) return this.multiplySelf(new DOMMatrixReadOnly(`rotate(${x}deg)`));
			return this.multiplySelf(new DOMMatrixReadOnly(`rotateZ(${z ?? 0}deg) rotateY(${y ?? 0}deg) rotateX(${x}deg)`));
		}
		invertSelf() {
			const inv = inverse4(this._m);
			this._m = inv ?? new Array(16).fill(NaN);
			if (!inv) this._2d = false;
			return this;
		}
		setMatrixValue(text) {
			const { m, is2D } = parseTransform(text);
			this._m = m;
			this._2d = is2D;
			return this;
		}
	}
	for (const [i, k] of NAMES.entries())
		Object.defineProperty(DOMMatrix.prototype, k, {
			get() {
				return this._m[i];
			},
			set(v) {
				this._m[i] = Number(v);
				if (![0, 1, 4, 5, 12, 13].includes(i)) this._2d = false;
			},
			configurable: true,
		});
	for (const [k, i] of Object.entries(ALIAS))
		Object.defineProperty(DOMMatrix.prototype, k, {
			get() {
				return this._m[i];
			},
			set(v) {
				this._m[i] = Number(v);
			},
			configurable: true,
		});
	g.DOMMatrixReadOnly ??= DOMMatrixReadOnly;
	g.DOMMatrix ??= DOMMatrix;
	g.WebKitCSSMatrix ??= DOMMatrix;
	// ---------------------------------------------------------------- DOMRect
	// Geometry's rectangles, as Chromium has them: a plugin builds one from a
	// measured box (`new DOMRect(left, top, width, height)`). The edges are
	// worked out from a negative width or height as the spec says.
	class DOMRectReadOnly {
		constructor(x = 0, y = 0, width = 0, height = 0) {
			// Not an own enumerable property: Chromium's rect has none.
			Object.defineProperty(this, "_r", { value: [+x, +y, +width, +height] });
		}
		static fromRect(o = {}) {
			return new this(o.x ?? 0, o.y ?? 0, o.width ?? 0, o.height ?? 0);
		}
		get x() { return this._r[0]; }
		get y() { return this._r[1]; }
		get width() { return this._r[2]; }
		get height() { return this._r[3]; }
		get top() { return Math.min(this._r[1], this._r[1] + this._r[3]); }
		get bottom() { return Math.max(this._r[1], this._r[1] + this._r[3]); }
		get left() { return Math.min(this._r[0], this._r[0] + this._r[2]); }
		get right() { return Math.max(this._r[0], this._r[0] + this._r[2]); }
		toJSON() {
			const { x, y, width, height, top, right, bottom, left } = this;
			return { x, y, width, height, top, right, bottom, left };
		}
	}
	class DOMRect extends DOMRectReadOnly {
		get x() { return this._r[0]; }
		set x(v) { this._r[0] = +v; }
		get y() { return this._r[1]; }
		set y(v) { this._r[1] = +v; }
		get width() { return this._r[2]; }
		set width(v) { this._r[2] = +v; }
		get height() { return this._r[3]; }
		set height(v) { this._r[3] = +v; }
	}
	g.DOMRectReadOnly ??= DOMRectReadOnly;
	g.DOMRect ??= DOMRect;

	// ---------------------------------------------------------------- DOMPoint
	class DOMPointReadOnly {
		constructor(x = 0, y = 0, z = 0, w = 1) {
			Object.defineProperty(this, "_p", { value: [+x, +y, +z, +w] });
		}
		static fromPoint(o = {}) {
			return new this(o.x ?? 0, o.y ?? 0, o.z ?? 0, o.w ?? 1);
		}
		get x() { return this._p[0]; }
		get y() { return this._p[1]; }
		get z() { return this._p[2]; }
		get w() { return this._p[3]; }
		matrixTransform(matrix) {
			const m = matrix instanceof DOMMatrixReadOnly ? matrix : DOMMatrixReadOnly.fromMatrix(matrix);
			return m.transformPoint(this);
		}
		toJSON() {
			return { x: this.x, y: this.y, z: this.z, w: this.w };
		}
	}
	class DOMPoint extends DOMPointReadOnly {
		get x() { return this._p[0]; }
		set x(v) { this._p[0] = +v; }
		get y() { return this._p[1]; }
		set y(v) { this._p[1] = +v; }
		get z() { return this._p[2]; }
		set z(v) { this._p[2] = +v; }
		get w() { return this._p[3]; }
		set w(v) { this._p[3] = +v; }
	}
	g.DOMPointReadOnly ??= DOMPointReadOnly;
	g.DOMPoint ??= DOMPoint;

	// ---------------------------------------------------------------- FileReader
	class FileReader extends g.EventTarget {
		static EMPTY = 0;
		static LOADING = 1;
		static DONE = 2;
		EMPTY = 0;
		LOADING = 1;
		DONE = 2;
		constructor() {
			super();
			this.readyState = 0;
			this.result = null;
			this.error = null;
			this._aborted = false;
			this._seq = 0;
		}
		_fire(type, loaded = 0, total = 0) {
			const ev = new g.Event(type);
			Object.defineProperties(ev, {
				loaded: { value: loaded, enumerable: true },
				total: { value: total, enumerable: true },
				lengthComputable: { value: total > 0, enumerable: true },
			});
			this.dispatchEvent(ev);
		}
		_read(blob, mode, encoding) {
			if (this.readyState === 1) throw new g.DOMException("The object is already busy reading Blobs.", "InvalidStateError");
			if (!blob || typeof blob.arrayBuffer !== "function") throw new TypeError("Failed to execute read on 'FileReader': parameter 1 is not of type 'Blob'.");
			const seq = ++this._seq;
			this._aborted = false;
			this.readyState = 1;
			this.result = null;
			this.error = null;
			Promise.resolve()
				.then(async () => {
					if (this._aborted || seq !== this._seq) return;
					const total = Number(blob.size) || 0;
					this._fire("loadstart", 0, total);
					const buf = await blob.arrayBuffer();
					if (this._aborted || seq !== this._seq) return;
					const bytes = new Uint8Array(buf);
					if (mode === "arrayBuffer") this.result = buf;
					else if (mode === "text") this.result = new g.TextDecoder(encoding || "utf-8").decode(bytes);
					else if (mode === "dataURL") {
						const mime = blob.type || "application/octet-stream";
						this.result = `data:${mime};base64,${lunaInternal.b64enc(bytes)}`;
					} else if (mode === "binaryString") {
						let s = "";
						for (let i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
						this.result = s;
					}
					this.readyState = 2;
					this._fire("progress", bytes.byteLength, total || bytes.byteLength);
					this._fire("load", bytes.byteLength, total || bytes.byteLength);
					this._fire("loadend", bytes.byteLength, total || bytes.byteLength);
				})
				.catch((err) => {
					if (this._aborted || seq !== this._seq) return;
					this.error = err instanceof g.DOMException ? err : new g.DOMException(String(err?.message ?? err), "NotReadableError");
					this.readyState = 2;
					this._fire("error");
					this._fire("loadend");
				});
		}
		readAsArrayBuffer(blob) {
			this._read(blob, "arrayBuffer");
		}
		readAsText(blob, encoding = "utf-8") {
			this._read(blob, "text", encoding);
		}
		readAsDataURL(blob) {
			this._read(blob, "dataURL");
		}
		readAsBinaryString(blob) {
			this._read(blob, "binaryString");
		}
		abort() {
			if (this.readyState !== 1) return;
			this._aborted = true;
			this._seq++;
			this.readyState = 2;
			this.result = null;
			this._fire("abort");
			this._fire("loadend");
		}
	}
	lunaInternal.handlers(FileReader, ["onloadstart", "onprogress", "onload", "onabort", "onerror", "onloadend"]);
	g.FileReader ??= FileReader;

	// ---------------------------------------------------------------- IDBKeyRange
	class IDBKeyRange {
		constructor(lower, upper, lowerOpen = false, upperOpen = false) {
			this.lower = lower;
			this.upper = upper;
			this.lowerOpen = !!lowerOpen;
			this.upperOpen = !!upperOpen;
		}
		static only(value) {
			return new IDBKeyRange(value, value, false, false);
		}
		static lowerBound(lower, open = false) {
			return new IDBKeyRange(lower, undefined, open, false);
		}
		static upperBound(upper, open = false) {
			return new IDBKeyRange(undefined, upper, false, open);
		}
		static bound(lower, upper, lowerOpen = false, upperOpen = false) {
			return new IDBKeyRange(lower, upper, lowerOpen, upperOpen);
		}
		includes(key) {
			if (typeof lunaInternal.idbInRange === "function") return lunaInternal.idbInRange(key, this);
			return true;
		}
	}
	g.IDBKeyRange ??= IDBKeyRange;

	// WebAssembly: js/wasm.js (on src/luna/wasm.rs).

	// ---------------------------------------------------------------- misc
	// The browser identity TIDAL's Electron gives on the same system: its
	// default user agent (the system as Chromium names it, the app's name
	// and version, Chrome's and Electron's versions from `process.versions`)
	// and the user-agent client hints.
	const os = callOp("platform", null);
	const versions = g.__lunaVersions ?? {};
	const chrome = String(versions.chrome);
	const uaSystem = os === "win32" ? "Windows NT 10.0; Win64; x64" : os === "darwin" ? "Macintosh; Intel Mac OS X 10_15_7" : "X11; Linux x86_64";
	const userAgent = `Mozilla/5.0 (${uaSystem}) AppleWebKit/537.36 (KHTML, like Gecko) Tidalfast/${versions.tidal} Chrome/${chrome} Electron/${versions.electron} Safari/537.36`;
	const hintBrands = (full) => [
		{ brand: "Not/A)Brand", version: full ? "8.0.0.0" : "8" },
		{ brand: "Chromium", version: full ? chrome : chrome.split(".")[0] },
	];
	const hintPlatform = os === "win32" ? "Windows" : os === "darwin" ? "macOS" : "Linux";
	const userAgentData = {
		brands: hintBrands(false),
		mobile: false,
		platform: hintPlatform,
		getHighEntropyValues: async (hints) => {
			const arch = callOp("arch", null);
			const all = {
				architecture: arch === "arm64" ? "arm" : "x86",
				bitness: arch === "ia32" ? "32" : "64",
				fullVersionList: hintBrands(true),
				model: "",
				uaFullVersion: chrome,
				wow64: false,
			};
			const out = { brands: hintBrands(false), mobile: false, platform: hintPlatform };
			for (const h of Array.isArray(hints) ? hints : []) if (h in all) out[h] = all[h];
			return out;
		},
		toJSON() {
			return { brands: this.brands, mobile: this.mobile, platform: this.platform };
		},
	};
	g.navigator = {
		userAgent,
		appVersion: userAgent.slice("Mozilla/".length),
		appName: "Netscape",
		appCodeName: "Mozilla",
		product: "Gecko",
		productSub: "20030107",
		vendor: "Google Inc.",
		vendorSub: "",
		userAgentData,
		language: "en-US",
		languages: ["en-US", "en"],
		platform: os === "win32" ? "Win32" : os === "darwin" ? "MacIntel" : "Linux x86_64",
		maxTouchPoints: 0,
		cookieEnabled: true,
		webdriver: false,
		onLine: true,
		clipboard: { writeText: async (text) => callOp("clipboard", { text: String(text) }), readText: async () => callOp("clipboard.read", null) ?? "" },
		mediaSession: { metadata: null, setActionHandler: () => {}, playbackState: "none", setPositionState: () => {} },
		sendBeacon: () => true,
		hardwareConcurrency: 4,
	};
	g.alert = (msg) => callOp("notify", { plugin: lunaInternal.pluginFromStack(), level: "info", msg: String(msg) });
	g.confirm = () => false;
	g.prompt = () => null;
	g.open = (url) => {
		callOp("open_url", { url: String(url) });
		return null;
	};
	g.reportError = lunaInternal.reportError;
})();
