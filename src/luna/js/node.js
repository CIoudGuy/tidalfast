// Node's modules for plugins' `.native` code (which in Luna runs in
// Electron's main process), put together from the `node*.js` files, and
// Electron's own. Everything is scoped to the plugin: `fs` only reaches the
// plugin's own data directory, `net` reaches local IPC pipes and TCP,
// `child_process` starts programs only after the user said yes, and there is
// no native addon loading.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = L.nodeLib;
	const { callOp } = L;
	const { Buffer, EventEmitter, assert, http, makeFs, net, nextTick, ownerOf, path, setOwner, sockets, stream, url, util } = N;
	const { Readable, Writable } = stream;
	// The name `.native` code is compiled under says whose it is: made by the
	// function from before any plugin ran.
	const { encodeURIComponent } = g;
	const PLATFORM = callOp("platform", null);
	const ENV = callOp("env", null) ?? {};
	g.Buffer = Buffer;

	L.node = { __proto__: null };
	L.node.netEvent = (handle, kind, data) => {
		const s = sockets.tells(handle);
		if (s !== undefined) L.runAs(ownerOf(s) ?? undefined, () => s._event(kind, data));
	};
	g.__luna_net = (handle, kind, data) => L.node.netEvent(handle, kind, data);
	L.node.closeAll = (plugin) => {
		for (const s of [...sockets.values()]) if (ownerOf(s) === plugin) s.destroy();
		N.closeFiles(plugin);
		L.node.closeWindows?.(plugin);
	};
	// A native Node addon (`.node`) is machine code built against Electron's
	// Node.js ABI; Tidalfast runs plugins in QuickJS, which has no such ABI to
	// load it into. The plugin's card says so even when the plugin catches
	// the error.
	L.node.nativeAddonError = (plugin, path) => {
		const file = String(path).replace(/^.*[\\/]/, "");
		const why = `Needs a native Node addon (${file}). Native addons are compiled for Electron's Node.js, and Tidalfast runs plugins in its own JavaScript engine, which cannot load them: a technical limit, not a setting`;
		if (plugin !== undefined) {
			callOp("plugin.status", { name: plugin, plugin, state: "message", error: why });
			callOp("log", { plugin, level: "warn", msg: why });
		}
		return Object.assign(new Error(`${why}.`), { code: "ERR_DLOPEN_FAILED" });
	};
	const homes = {};
	L.node.homeOf = (plugin) => {
		if (plugin === undefined) return undefined;
		return (homes[plugin] ??= callOp("fs", { plugin, op: "home" }));
	};
	// A plugin window's HTML or preload script, always scoped to `who` (or the caller)
	// rather than whichever plugin last called `require("fs")`.
	L.node.readText = (p, who) => makeFs(who ?? L.pluginFromStack()).readFileSync(p, "utf8");

	// ---------------------------------------------------------------- process
	const HOME_VARS = PLATFORM === "win32" ? ["USERPROFILE", "APPDATA", "LOCALAPPDATA"] : ["HOME"];
	// A text stream of the process: each piece written is a line of the
	// plugin's log. Made when first asked for.
	const output = (fd, log) =>
		Object.assign(
			new Writable({
				decodeStrings: false,
				write: (chunk, _encoding, cb) => {
					log((typeof chunk === "string" ? chunk : Buffer.from(chunk).toString()).replace(/\n$/, ""));
					cb();
				},
			}),
			{ fd, isTTY: false, columns: 80 },
		);
	const process = Object.create(Object.create(EventEmitter.prototype, { constructor: { value: function process() {}, writable: true, configurable: true } }));
	EventEmitter.call(process);
	Object.defineProperty(process, Symbol.toStringTag, { value: "process", configurable: true });
	Object.assign(process, {
		platform: PLATFORM,
		arch: callOp("arch", null) ?? "x64",
		// The plugin's own folder is its home (as `os.homedir()` says).
		env: Object.defineProperties(
			{ ...ENV },
			Object.fromEntries(
				HOME_VARS.map((name) => [
					name,
					{
						get: () => process.cwd(),
						set(value) {
							Object.defineProperty(this, name, { value: String(value), writable: true, enumerable: true, configurable: true });
						},
						enumerable: true,
						configurable: true,
					},
				]),
			),
		),
		argv: ["tidalfast"],
		argv0: "tidalfast",
		execArgv: [],
		execPath: "tidalfast",
		pid: 1,
		ppid: 0,
		title: "tidalfast",
		version: `v${g.__lunaVersions.node}`,
		versions: { node: g.__lunaVersions.node, v8: g.__lunaVersions.v8, uv: g.__lunaVersions.uv, modules: g.__lunaVersions.modules, electron: g.__lunaVersions.electron, chrome: g.__lunaVersions.chrome, quickjs: "luna" },
		release: { name: "node" },
		features: {},
		config: { variables: {} },
		resourcesPath: "",
		type: "browser",
		exitCode: undefined,
		cwd: () => L.node.homeOf(L.pluginFromStack()) ?? "/",
		chdir: () => {},
		umask: () => 0o22,
		uptime: () => performance.now() / 1000,
		hrtime: Object.assign(
			(prev) => {
				const ns = Math.round(performance.now() * 1e6);
				let s = Math.floor(ns / 1e9);
				let n = ns % 1e9;
				if (prev) {
					s -= prev[0];
					n -= prev[1];
					if (n < 0) {
						s--;
						n += 1e9;
					}
				}
				return [s, n];
			},
			{ bigint: () => BigInt(Math.round(performance.now() * 1e6)) },
		),
		memoryUsage: (() => {
			const read = () => {
				const m = callOp("heap.stats", null) || {};
				const rss = Number(m.mallocSize) || 0;
				const heapTotal = Number(m.limit) || rss;
				const heapUsed = Number(m.usedSize) || rss;
				return { rss, heapTotal, heapUsed, external: 0, arrayBuffers: 0 };
			};
			return Object.assign(read, { rss: () => read().rss });
		})(),
		cpuUsage: () => ({ user: 0, system: 0 }),
		resourceUsage: () => ({}),
		nextTick: (cb, ...a) => {
			if (typeof cb !== "function") throw N.argType("callback", "of type function", cb);
			nextTick(cb, ...a);
		},
		emitWarning: (w, type, code) => {
			if (type !== null && typeof type === "object") ({ type, code } = type);
			if (!(w instanceof Error)) {
				w = new Error(String(w));
				w.name = typeof type === "string" && type !== "" ? type : "Warning";
				if (code !== undefined) w.code = code;
			}
			console.warn(`${w.code ? `[${w.code}] ` : ""}${w.name}: ${w.message}`);
			nextTick(() => process.emit("warning", w));
		},
		exit: () => {
			throw new Error("process.exit is not available to plugins");
		},
		abort: () => {
			throw new Error("process.abort is not available to plugins");
		},
		dlopen: (_module, path) => {
			throw L.node.nativeAddonError(L.pluginFromStack(), path ?? "addon.node");
		},
		kill: () => {
			throw new Error("process.kill is not available to plugins");
		},
		binding: () => {
			throw new Error("process.binding is not available");
		},
		getBuiltinModule: (name) => {
			name = String(name).replace(/^node:/, "");
			return Object.prototype.hasOwnProperty.call(core, name) ? core[name] : name === "fs" || name === "fs/promises" ? makeRequire(L.pluginFromStack() ?? L.running, {})(name) : undefined;
		},
	});
	if (PLATFORM !== "win32") for (const k of ["getuid", "getgid", "geteuid", "getegid"]) process[k] = () => 1000;
	for (const [name, make] of [
		["stdout", () => output(1, (s) => console.log(s))],
		["stderr", () => output(2, (s) => console.error(s))],
		["stdin", () => Object.assign(new Readable({ read() {} }), { fd: 0, isTTY: false })],
	]) {
		let made;
		Object.defineProperty(process, name, { get: () => (made ??= make()), enumerable: true, configurable: true });
	}
	g.process ??= process;

	// ---------------------------------------------------------------- the rest
	const notAvailable = (what) => () => {
		throw new Error(`${what} is not available to plugins in Tidalfast`);
	};
	// Whether `fn(chunk, encoding, callback)` throws the chunk away: its
	// whole body calls back and nothing else (`(_c, _e, cb) => cb()`,
	// `function (c, e, done) { done(null); }`, `write(c, e, next) {
	// setImmediate(next) }`). Read from its source; anything else, or a
	// function whose source is not there, keeps the chunk.
	const discardsChunk = (fn) => {
		if (typeof fn !== "function") return false;
		let src;
		try {
			src = Function.prototype.toString.call(fn);
		} catch {
			return false;
		}
		const m = /^\s*(?:async\s+)?(?:function\b\s*[\w$]*|[\w$]+)?\s*\(([^()]*)\)\s*(=>)?\s*([\s\S]*)$/.exec(src);
		if (!m) return false;
		const params = m[1].split(",").map((p) => p.trim());
		if (params.length !== 3 || !params.every((p) => /^[A-Za-z_$][\w$]*$/.test(p))) return false;
		let body = m[3].trim();
		if (body.startsWith("{")) {
			if (!body.endsWith("}")) return false;
			body = body.slice(1, -1).trim().replace(/;+$/, "").trim().replace(/^return\b/, "");
		} else if (!m[2]) return false;
		const cb = params[2];
		const calls = [`${cb}()`, `${cb}(null)`, `${cb}(undefined)`, `${cb}(void0)`, `void${cb}()`, `setImmediate(${cb})`, `process.nextTick(${cb})`, `queueMicrotask(${cb})`];
		return calls.includes(body.replace(/\s+/g, ""));
	};
	// A sink that drops everything written to it: a Writable (not a Duplex
	// or Transform, which pass data on) whose `write` is its own and whose
	// `_write` throws the chunk away, given as the `write` option or by a
	// subclass.
	const discards = (dest) =>
		dest instanceof Writable && !(dest instanceof Readable) && dest.write === Writable.prototype.write && typeof dest._writev !== "function" && dest._write !== Writable.prototype._write && discardsChunk(dest._write);
	const os = {
		platform: () => PLATFORM,
		type: () => (PLATFORM === "win32" ? "Windows_NT" : PLATFORM === "darwin" ? "Darwin" : "Linux"),
		arch: () => process.arch,
		release: () => "0.0.0",
		version: () => "",
		machine: () => process.arch,
		hostname: () => "tidalfast",
		homedir: () => process.cwd(),
		// The plugin's own temporary folder, in its data folder: the one place
		// its `fs` (and a program or forked script it hands the path to) can
		// write. The system's temporary folder is outside the sandbox.
		tmpdir: () => {
			const plugin = L.pluginFromStack();
			const home = L.node.homeOf(plugin);
			if (home === undefined) return ENV.TMPDIR ?? ENV.TEMP ?? ENV.TMP ?? (PLATFORM === "win32" ? "C:\\Windows\\Temp" : "/tmp");
			const dir = path.join(home, "tmp");
			try {
				callOp("fs", { plugin, op: "mkdir", path: dir, recursive: true });
			} catch {}
			return dir;
		},
		EOL: PLATFORM === "win32" ? "\r\n" : "\n",
		cpus: () => [],
		totalmem: () => 0,
		freemem: () => 0,
		loadavg: () => [0, 0, 0],
		uptime: () => 0,
		networkInterfaces: () => ({}),
		userInfo: () => ({ username: "user", uid: 1000, gid: 1000, shell: null, homedir: process.cwd() }),
		endianness: () => "LE",
		availableParallelism: () => 1,
		constants: {
			signals:
				PLATFORM === "win32"
					? { SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGILL: 4, SIGABRT: 22, SIGFPE: 8, SIGKILL: 9, SIGSEGV: 11, SIGTERM: 15, SIGBREAK: 21, SIGWINCH: 28 }
					: { SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGILL: 4, SIGTRAP: 5, SIGABRT: 6, SIGFPE: 8, SIGKILL: 9, SIGSEGV: 11, SIGPIPE: 13, SIGALRM: 14, SIGTERM: 15 },
			errno: N.errnoConstants,
			priority: { PRIORITY_LOW: 19, PRIORITY_BELOW_NORMAL: 10, PRIORITY_NORMAL: 0, PRIORITY_ABOVE_NORMAL: -7, PRIORITY_HIGH: -14, PRIORITY_HIGHEST: -20 },
		},
		devNull: PLATFORM === "win32" ? "\\\\.\\nul" : "/dev/null",
	};
	class Channel {
		constructor(name) {
			this.name = name;
			this._heard = [];
		}
		get hasSubscribers() {
			return this._heard.length > 0;
		}
		subscribe(fn) {
			this._heard = [...this._heard, fn];
		}
		unsubscribe(fn) {
			const n = this._heard.indexOf(fn);
			if (n >= 0) this._heard = this._heard.toSpliced(n, 1);
			return n >= 0;
		}
		publish(message) {
			for (const fn of this._heard) {
				try {
					fn(message, this.name);
				} catch (err) {
					L.reportError(err);
				}
			}
		}
		bindStore() {}
		unbindStore() {}
		runStores(message, fn, thisArg, ...a) {
			this.publish(message);
			return fn.apply(thisArg, a);
		}
	}
	const channels = new Map();
	const channel = (name) => {
		if (!channels.has(name)) channels.set(name, new Channel(name));
		return channels.get(name);
	};
	const diagnosticsChannel = {
		channel,
		hasSubscribers: (name) => channel(name).hasSubscribers,
		subscribe: (name, fn) => channel(name).subscribe(fn),
		unsubscribe: (name, fn) => channel(name).unsubscribe(fn),
		tracingChannel: (n) => ({ start: channel(`tracing:${n}:start`), end: channel(`tracing:${n}:end`), asyncStart: channel(`tracing:${n}:asyncStart`), asyncEnd: channel(`tracing:${n}:asyncEnd`), error: channel(`tracing:${n}:error`), hasSubscribers: false, subscribe() {}, unsubscribe() {}, traceSync: (fn, _c, thisArg, ...a) => fn.apply(thisArg, a), tracePromise: (fn, _c, thisArg, ...a) => fn.apply(thisArg, a), traceCallback: (fn, _p, _c, thisArg, ...a) => fn.apply(thisArg, a) }),
		Channel,
	};
	class AsyncResource {
		constructor(type) {
			this.type = type;
		}
		runInAsyncScope(fn, thisArg, ...a) {
			return fn.apply(thisArg, a);
		}
		bind(fn, thisArg) {
			const resource = this;
			return function (...a) {
				return resource.runInAsyncScope(fn, thisArg === undefined ? this : thisArg, ...a);
			};
		}
		emitDestroy() {
			return this;
		}
		asyncId() {
			return 1;
		}
		triggerAsyncId() {
			return 0;
		}
		static bind(fn) {
			return fn;
		}
	}
	class AsyncLocalStorage {
		constructor() {
			this._store = undefined;
		}
		getStore() {
			return this._store;
		}
		run(store, fn, ...a) {
			const prev = this._store;
			this._store = store;
			try {
				return fn(...a);
			} finally {
				this._store = prev;
			}
		}
		enterWith(store) {
			this._store = store;
		}
		exit(fn, ...a) {
			return this.run(undefined, fn, ...a);
		}
		disable() {}
		static bind(fn) {
			return fn;
		}
		static snapshot() {
			return (fn, ...a) => fn(...a);
		}
	}
	const asyncHooks = { AsyncResource, AsyncLocalStorage, createHook: () => ({ enable() {}, disable() {} }), executionAsyncId: () => 1, triggerAsyncId: () => 0, executionAsyncResource: () => ({}) };

	// ---------------------------------------------------------------- dgram
	// UDP is not available; sockets exist (so modules load) but error on use.
	class UdpSocket extends EventEmitter {
		constructor(type) {
			super();
			this.type = typeof type === "object" ? type?.type : type;
		}
		_fail(what, cb) {
			const err = Object.assign(new Error(`dgram.${what}: UDP is not available to plugins`), { code: "EACCES" });
			setTimeout(() => (typeof cb === "function" ? cb(err) : this.emit("error", err)));
			return this;
		}
		bind(...a) {
			return this._fail("bind", a.find((x) => typeof x === "function") && undefined);
		}
		send(...a) {
			let cb = typeof a[a.length - 1] === "function" ? a.pop() : undefined;
			let msg = a[0];
			let offset = 0;
			let length;
			let port;
			let address;
			if (typeof a[1] === "number" && typeof a[2] === "number" && typeof a[3] === "number") {
				offset = a[1];
				length = a[2];
				port = a[3];
				address = a[4];
			} else {
				port = a[1];
				address = a[2];
			}
			if (Array.isArray(msg)) msg = Buffer.concat(msg.map((c) => (typeof c === "string" ? Buffer.from(c) : Buffer.from(c))));
			else if (typeof msg === "string") msg = Buffer.from(msg);
			else if (msg instanceof Uint8Array) msg = new Buffer(msg.buffer, msg.byteOffset, msg.byteLength);
			else msg = Buffer.from(msg ?? []);
			const slice = length !== undefined ? msg.subarray(offset, offset + length) : offset ? msg.subarray(offset) : msg;
			const host = address ? String(address) : this.type === "udp6" ? "::1" : "127.0.0.1";
			const plugin = L.pluginFromStack?.() ?? L.running ?? null;
			try {
				const sent = callOp("net.dgram_send", { plugin, host, port: Number(port), data: L.b64enc(slice) });
				setTimeout(() => cb?.(null, sent));
			} catch (raw) {
				const m = /^([A-Z][A-Z0-9_]+): ([\s\S]*)$/.exec(String(raw?.message ?? raw));
				const err = Object.assign(new Error(m ? m[2] : String(raw?.message ?? raw)), { code: m?.[1] ?? "EACCES" });
				setTimeout(() => (typeof cb === "function" ? cb(err) : this.emit("error", err)));
			}
			return this;
		}
		connect(...a) {
			return this._fail("connect", a.find((x) => typeof x === "function"));
		}
		close(cb) {
			if (cb) setTimeout(cb);
			setTimeout(() => this.emit("close"));
			return this;
		}
		address() {
			return { address: "0.0.0.0", family: "IPv4", port: 0 };
		}
		addMembership() {}
		dropMembership() {}
		setBroadcast() {}
		setMulticastTTL() {}
		setMulticastLoopback() {}
		setMulticastInterface() {}
		setTTL() {}
		setRecvBufferSize() {}
		setSendBufferSize() {}
		ref() {
			return this;
		}
		unref() {
			return this;
		}
	}
	const dgram = { createSocket: (type, listener) => {
		const s = new UdpSocket(type);
		if (listener) s.on("message", listener);
		return s;
	}, Socket: UdpSocket };

	// ---------------------------------------------------------------- child_process
	// Every program is started by the host, which first asks the user (Allow
	// once / Always / Deny) and tells the plugin the answer as events. Nothing
	// is spawned from here. `fork` runs the plugin's own script as a process
	// of its own (src/luna/fork.rs): no program, nothing to ask.
	const children = new L.Lasting((c) => c.kill());
	const cpError = (message, extra) => {
		const m = /^([A-Z][A-Z0-9_]+): ([\s\S]*)$/.exec(String(message));
		const err = new Error(m ? m[2] : String(message));
		if (m) err.code = m[1];
		if (m && N.errno[m[1]] !== undefined) err.errno = N.errno[m[1]];
		return Object.assign(err, extra);
	};
	// A copy of `process.env` passed on gives a program the user's own home.
	const envOf = (env) => {
		if (env === undefined || env === null || typeof env !== "object") return undefined;
		const out = {};
		for (const [k, v] of Object.entries(env)) if (v !== undefined && v !== null && !(HOME_VARS.includes(k) && v === process.cwd())) out[k] = String(v);
		return out;
	};
	const pipesOf = (stdio) => {
		const one = (v) => v === undefined || v === null || v === "pipe" || v === "overlapped";
		if (Array.isArray(stdio)) return [one(stdio[0]), one(stdio[1]), one(stdio[2])];
		if (typeof stdio === "string") return [one(stdio), one(stdio), one(stdio)];
		return [true, true, true];
	};
	const parseExit = (data) => {
		try {
			return JSON.parse(data);
		} catch {
			return { code: null, signal: null };
		}
	};
	class ChildProcess extends EventEmitter {
		constructor(plugin, file, args, pipes) {
			super();
			setOwner(this, plugin);
			this.handle = undefined;
			this.pid = undefined;
			this.exitCode = null;
			this.signalCode = null;
			this.killed = false;
			this.connected = false;
			this.spawnfile = file;
			this.spawnargs = [file, ...args];
			this._over = false;
			this._failed = false;
			this.stdin = pipes[0]
				? new Writable({
						write: (chunk, enc, cb) => {
							if (this._over) return cb();
							try {
								callOp("child.stdin", { plugin: ownerOf(this), handle: this.handle, data: L.b64enc(chunk) });
								cb();
							} catch (err) {
								cb(cpError(err.message));
							}
						},
						final: (cb) => {
							if (!this._over && this.handle !== undefined) {
								try {
									callOp("child.stdinEnd", { plugin: ownerOf(this), handle: this.handle });
								} catch {}
							}
							cb();
						},
					})
				: null;
			this.stdout = pipes[1] ? new Readable({ read() {} }) : null;
			this.stderr = pipes[2] ? new Readable({ read() {} }) : null;
			this.stdio = [this.stdin, this.stdout, this.stderr];
		}
		get plugin() {
			return ownerOf(this);
		}
		kill(signal) {
			if (this._over || this.handle === undefined) return false;
			let sent = false;
			try {
				sent = callOp("child.kill", { plugin: ownerOf(this), handle: this.handle, signal: typeof signal === "string" ? signal : "SIGTERM" });
			} catch {}
			if (sent) this.killed = true;
			return sent;
		}
		ref() {}
		unref() {}
		disconnect() {}
		send() {
			throw cpError("ERR_IPC_CHANNEL_CLOSED: Channel closed");
		}
		[Symbol.dispose]() {
			this.kill();
		}
		_event(kind, data) {
			switch (kind) {
				case "spawn":
					this.pid = Number(data);
					this.emit("spawn");
					break;
				case "stdout":
				case "stderr": {
					const s = this[kind];
					if (s) s.push(Buffer.from(L.b64dec(data)));
					break;
				}
				case "error": {
					const err = cpError(data, { syscall: `spawn ${this.spawnfile}`, path: this.spawnfile, spawnargs: this.spawnargs.slice(1) });
					this._failed = err.errno ?? -1;
					this.emit("error", err);
					break;
				}
				case "exit": {
					const { code, signal } = parseExit(data);
					this._over = true;
					this.exitCode = code;
					this.signalCode = signal;
					this.emit("exit", code, signal);
					break;
				}
				case "close": {
					const { code, signal } = parseExit(data);
					this._over = true;
					if (this.exitCode === null && this.signalCode === null) {
						this.exitCode = this._failed || code;
						this.signalCode = signal;
					}
					if (children.get(this.handle) === this) children.delete(this.handle);
					this.stdin?.destroy();
					// "close" comes when its output was read to the end; what
					// nobody reads is let go, as in Node.
					let open = 1;
					const done = () => {
						if (--open === 0) this.emit("close", this.exitCode, this.signalCode);
					};
					for (const s of [this.stdout, this.stderr]) {
						if (!s || s.closed) continue;
						open++;
						s.once("close", done);
						s.push(null);
						if (s._readableState.readableListening) s.read(0);
						else s.resume();
					}
					nextTick(done);
					break;
				}
			}
		}
	}
	L.node.childEvent = (handle, kind, data) => {
		const c = children.tells(handle);
		if (c !== undefined) L.runAs(ownerOf(c) ?? undefined, () => c._event(kind, data));
	};
	g.__luna_child = (handle, kind, data) => L.node.childEvent(handle, kind, data);
	const startChild = ({ file, args, command, opts }) => {
		const plugin = L.pluginFromStack() ?? L.running ?? null;
		const pipes = pipesOf(opts.stdio);
		const child = new ChildProcess(plugin, command ?? file, args, pipes);
		try {
			child.handle = callOp("child.spawn", {
				plugin: plugin ?? null,
				file: command === undefined ? file : "",
				args,
				command,
				shell: !!opts.shell,
				cwd: opts.cwd === undefined || opts.cwd === null ? undefined : String(opts.cwd),
				env: envOf(opts.env),
				pipes,
			});
			children.set(child.handle, child);
		} catch (err) {
			nextTick(() => {
				try {
					child._event("error", err.message);
				} finally {
					child._event("close", JSON.stringify({ code: null, signal: null }));
				}
			});
			return child;
		}
		if (opts.timeout > 0) {
			const timer = setTimeout(() => child.kill(typeof opts.killSignal === "string" ? opts.killSignal : "SIGTERM"), opts.timeout);
			child.once("close", () => clearTimeout(timer));
		}
		return child;
	};
	const argsOpts = (args, opts) => {
		if (!Array.isArray(args)) return [[], args ?? {}];
		return [args.map(String), opts ?? {}];
	};
	const cpSpawn = (file, args, opts) => {
		if (typeof file !== "string" || file === "") throw cpError("ERR_INVALID_ARG_TYPE: The \"file\" argument must be of type string and non-empty");
		const [a, o] = argsOpts(args, opts);
		return startChild({ file, args: a, opts: o });
	};
	// exec / execFile: buffer the output and call back when the program ends.
	const buffered = (child, opts, cmd, cb) => {
		const encoding = opts.encoding === undefined ? "utf8" : opts.encoding;
		const max = opts.maxBuffer ?? 1024 * 1024;
		const out = { stdout: [], stderr: [] };
		let size = 0;
		let overflow = false;
		for (const k of ["stdout", "stderr"]) {
			child[k]?.on("data", (d) => {
				if (overflow) return;
				size += d.length;
				if (size > max) {
					overflow = true;
					child.kill(typeof opts.killSignal === "string" ? opts.killSignal : "SIGTERM");
					return;
				}
				out[k].push(d);
			});
		}
		let finished = false;
		const text = (chunks) => {
			const all = Buffer.concat(chunks);
			return encoding === "buffer" || encoding === null ? all : all.toString(encoding);
		};
		const finish = (err, code, signal) => {
			if (finished) return;
			finished = true;
			if (!cb) return;
			const stdout = text(out.stdout);
			const stderr = text(out.stderr);
			if (!err && overflow) err = cpError("ERR_CHILD_PROCESS_STDIO_MAXBUFFER: stdout maxBuffer length exceeded");
			if (!err && (code !== 0 || signal)) {
				err = Object.assign(new Error(`Command failed: ${cmd}\n${typeof stderr === "string" ? stderr : stderr.toString()}`), {
					code,
					killed: child.killed,
					signal,
				});
			}
			if (err) Object.assign(err, { cmd });
			cb(err ?? null, stdout, stderr);
		};
		child.on("error", (e) => finish(e));
		child.on("close", (code, signal) => finish(null, code, signal));
		return child;
	};
	const cpExec = (command, opts, cb) => {
		if (typeof opts === "function") [cb, opts] = [opts, undefined];
		opts = opts ?? {};
		if (typeof command !== "string") throw cpError("ERR_INVALID_ARG_TYPE: The \"command\" argument must be of type string");
		return buffered(startChild({ file: command, args: [], command, opts }), opts, command, cb);
	};
	const cpExecFile = (file, args, opts, cb) => {
		if (typeof args === "function") [cb, args, opts] = [args, undefined, undefined];
		else if (typeof opts === "function") [cb, opts] = [opts, undefined];
		if (typeof file !== "string" || file === "") throw cpError("ERR_INVALID_ARG_TYPE: The \"file\" argument must be of type string and non-empty");
		const [a, o] = argsOpts(args, opts);
		return buffered(startChild({ file, args: a, opts: o }), o, [file, ...a].join(" "), cb);
	};
	const promisified = (fn) => (...a) => {
		let child;
		const ended = new Promise((res, rej) => {
			child = fn(...a, (e, stdout, stderr) => {
				if (e) rej(Object.assign(e, { stdout, stderr }));
				else res({ stdout, stderr });
			});
		});
		return Object.assign(ended, { child });
	};
	cpExec[Symbol.for("nodejs.util.promisify.custom")] = promisified(cpExec);
	cpExecFile[Symbol.for("nodejs.util.promisify.custom")] = promisified(cpExecFile);
	// The synchronous forms wait for the program here, so only a program the
	// user already allowed for good can run (there is nobody to ask meanwhile);
	// otherwise the host asks and the call fails, to be retried.
	const runSync = ({ file, args, command, opts }) => {
		const plugin = L.pluginFromStack() ?? L.running ?? null;
		const pipes = pipesOf(opts.stdio);
		const empty = { pid: 0, output: null, stdout: null, stderr: null, status: null, signal: null };
		let r;
		try {
			r = callOp("child.spawnSync", {
				plugin: plugin ?? null,
				file: command === undefined ? file : "",
				args,
				command,
				shell: !!opts.shell,
				cwd: opts.cwd === undefined || opts.cwd === null ? undefined : String(opts.cwd),
				env: envOf(opts.env),
				pipes,
				input: opts.input === undefined ? undefined : L.b64enc(typeof opts.input === "string" ? Buffer.from(opts.input) : opts.input),
				timeout: opts.timeout > 0 ? opts.timeout : undefined,
				maxBuffer: opts.maxBuffer,
			});
		} catch (err) {
			return { ...empty, error: cpError(err.message, { syscall: `spawnSync ${command ?? file}`, path: command ?? file }) };
		}
		const enc = opts.encoding === undefined || opts.encoding === null || opts.encoding === "buffer" ? null : opts.encoding;
		const conv = (b64) => {
			const b = Buffer.from(L.b64dec(b64));
			return enc ? b.toString(enc) : b;
		};
		const stdout = pipes[1] ? conv(r.stdout) : null;
		const stderr = pipes[2] ? conv(r.stderr) : null;
		return {
			pid: r.pid,
			output: [null, stdout, stderr],
			stdout,
			stderr,
			status: r.status,
			signal: r.signal,
			...(r.error ? { error: cpError(r.error, { syscall: `spawnSync ${command ?? file}` }) } : {}),
		};
	};
	const failedSync = (r, cmd) => {
		const text = (v) => (v === null || v === undefined ? "" : typeof v === "string" ? v : v.toString());
		const err = r.error ?? Object.assign(new Error(`Command failed: ${cmd}${text(r.stderr) ? "\n" + text(r.stderr) : ""}`), {});
		return Object.assign(err, { status: r.status, signal: r.signal, output: r.output, pid: r.pid, stdout: r.stdout, stderr: r.stderr });
	};
	const cpSpawnSync = (file, args, opts) => {
		if (typeof file !== "string" || file === "") throw cpError("ERR_INVALID_ARG_TYPE: The \"file\" argument must be of type string and non-empty");
		const [a, o] = argsOpts(args, opts);
		return runSync({ file, args: a, opts: o });
	};
	const cpExecFileSync = (file, args, opts) => {
		if (typeof file !== "string" || file === "") throw cpError("ERR_INVALID_ARG_TYPE: The \"file\" argument must be of type string and non-empty");
		const [a, o] = argsOpts(args, opts);
		const r = runSync({ file, args: a, opts: o });
		if (r.error || r.status !== 0 || r.signal) throw failedSync(r, [file, ...a].join(" "));
		return r.stdout;
	};
	const cpExecSync = (command, opts) => {
		if (typeof command !== "string") throw cpError("ERR_INVALID_ARG_TYPE: The \"command\" argument must be of type string");
		opts = opts ?? {};
		const r = runSync({ file: command, args: [], command, opts });
		if (r.error || r.status !== 0 || r.signal) throw failedSync(r, command);
		return r.stdout;
	};
	// IPC messages, as Node serialises them: JSON (the default), or with
	// `serialization: "advanced"` what the structured clone keeps (Map, Set,
	// Date, RegExp, BigInt, undefined, typed arrays, errors), tagged in JSON.
	const TAG = "\u0000luna";
	const ipcEncode = (value, advanced) => {
		if (!advanced) return JSON.stringify(value);
		const seen = new Set();
		const enc = (x) => {
			if (x === undefined) return { [TAG]: "u" };
			if (typeof x === "bigint") return { [TAG]: "n", v: String(x) };
			if (typeof x === "number") return Number.isFinite(x) && !Object.is(x, -0) ? x : { [TAG]: "f", v: Object.is(x, -0) ? "-0" : String(x) };
			if (typeof x === "function" || typeof x === "symbol") throw Object.assign(new Error(`${String(x)} could not be cloned.`), { name: "DataCloneError" });
			if (x === null || typeof x !== "object") return x;
			if (seen.has(x)) throw Object.assign(new Error("A circular value could not be cloned."), { name: "DataCloneError" });
			seen.add(x);
			try {
				if (x instanceof Date) return { [TAG]: "d", v: x.getTime() };
				if (x instanceof RegExp) return { [TAG]: "r", v: x.source, f: x.flags };
				if (x instanceof Map) return { [TAG]: "m", v: [...x].map(([k, v]) => [enc(k), enc(v)]) };
				if (x instanceof Set) return { [TAG]: "s", v: [...x].map(enc) };
				if (x instanceof ArrayBuffer) return { [TAG]: "ab", v: L.b64enc(new Uint8Array(x)) };
				if (ArrayBuffer.isView(x)) return { [TAG]: "ta", c: x.constructor?.name ?? "Uint8Array", v: L.b64enc(new Uint8Array(x.buffer, x.byteOffset, x.byteLength)) };
				if (x instanceof Error) return { [TAG]: "e", n: x.name, m: x.message, s: x.stack };
				if (Array.isArray(x)) return x.map(enc);
				const out = {};
				for (const k of Object.keys(x)) out[k] = enc(x[k]);
				return out;
			} finally {
				seen.delete(x);
			}
		};
		return JSON.stringify(enc(value));
	};
	const VIEWS = { Buffer, Uint8Array, Int8Array, Uint8ClampedArray, Uint16Array, Int16Array, Uint32Array, Int32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array, DataView };
	const ipcDecode = (text, advanced) => {
		const value = JSON.parse(text);
		if (!advanced) return value;
		const dec = (x) => {
			if (x === null || typeof x !== "object") return x;
			if (Array.isArray(x)) return x.map(dec);
			switch (Object.prototype.hasOwnProperty.call(x, TAG) ? x[TAG] : undefined) {
				case "u":
					return undefined;
				case "n":
					return BigInt(x.v);
				case "f":
					return x.v === "-0" ? -0 : Number(x.v);
				case "d":
					return new Date(x.v);
				case "r":
					return new RegExp(x.v, x.f);
				case "m":
					return new Map(x.v.map(([k, v]) => [dec(k), dec(v)]));
				case "s":
					return new Set(x.v.map(dec));
				case "ab":
					return L.b64dec(x.v).buffer;
				case "ta": {
					const bytes = L.b64dec(x.v);
					const View = VIEWS[x.c] ?? Uint8Array;
					if (View === DataView) return new DataView(bytes.buffer);
					return View === Buffer ? Buffer.from(bytes) : new View(bytes.buffer, 0, bytes.byteLength / (View.BYTES_PER_ELEMENT ?? 1));
				}
				case "e": {
					const e = new Error(x.m);
					e.name = x.n;
					if (x.s) e.stack = x.s;
					return e;
				}
			}
			const out = {};
			for (const k of Object.keys(x)) out[k] = dec(x[k]);
			return out;
		};
		return dec(value);
	};
	L.node.ipcEncode = ipcEncode;
	L.node.ipcDecode = ipcDecode;

	// A forked process: the plugin's script in a runtime of its own, with
	// the IPC channel Node gives `fork`.
	const forks = new L.Lasting((c) => c.kill());
	class ForkedProcess extends ChildProcess {
		constructor(plugin, file, args, pipes, advanced) {
			super(plugin, file, args, [false, pipes[0], pipes[1]]);
			this._advanced = advanced;
			this.connected = true;
			this.channel = { ref() {}, unref() {}, hasRef: () => true };
		}
		kill(signal) {
			if (this._over || this.handle === undefined) return false;
			let sent = false;
			try {
				sent = callOp("fork.kill", { plugin: ownerOf(this), handle: this.handle, signal: typeof signal === "string" ? signal : "SIGTERM" });
			} catch {}
			if (sent) this.killed = true;
			return sent;
		}
		send(message, sendHandle, options, callback) {
			if (typeof sendHandle === "function") [callback, sendHandle] = [sendHandle, undefined];
			else if (typeof options === "function") [callback, options] = [options, undefined];
			if (message === undefined) throw cpError('ERR_MISSING_ARGS: The "message" argument must be specified');
			const fail = (err) => {
				if (typeof callback === "function") queueMicrotask(() => callback(err));
				else queueMicrotask(() => this.emit("error", err));
				return false;
			};
			if (!this.connected || this.handle === undefined) return fail(cpError("ERR_IPC_CHANNEL_CLOSED: Channel closed"));
			const data = ipcEncode(message, this._advanced);
			try {
				callOp("fork.send", { plugin: ownerOf(this), handle: this.handle, data });
			} catch (err) {
				return fail(cpError(err.message));
			}
			if (typeof callback === "function") queueMicrotask(() => callback(null));
			return true;
		}
		disconnect() {
			if (!this.connected) {
				queueMicrotask(() => this.emit("error", cpError("ERR_IPC_DISCONNECTED: IPC channel is already disconnected")));
				return;
			}
			this._closed();
			try {
				callOp("fork.disconnect", { plugin: ownerOf(this), handle: this.handle });
			} catch {}
			queueMicrotask(() => this.emit("disconnect"));
		}
		_closed() {
			this.connected = false;
			this.channel = undefined;
		}
		_event(kind, data) {
			switch (kind) {
				case "message": {
					if (!this.connected) return;
					let message;
					try {
						message = ipcDecode(data, this._advanced);
					} catch (err) {
						L.reportError(err);
						return;
					}
					this.emit("message", message, undefined);
					return;
				}
				case "disconnect":
					if (this.connected) {
						this._closed();
						this.emit("disconnect");
					}
					return;
				case "close":
					if (this.connected) {
						this._closed();
						this.emit("disconnect");
					}
					forks.delete(this.handle);
					break;
			}
			super._event(kind, data);
		}
	}
	L.node.forkEvent = (handle, kind, data) => {
		const c = forks.tells(handle);
		if (c !== undefined) L.runAs(ownerOf(c) ?? undefined, () => c._event(kind, data));
	};
	g.__luna_fork = (handle, kind, data) => L.node.forkEvent(handle, kind, data);
	// What keeps a forked process alive besides its timers and ops.
	L.node.openHandles = () => children.size + [...sockets.values()].filter((s) => !s._weak).length + forks.size;
	const cpFork = (modulePath, args, opts) => {
		if (modulePath instanceof g.URL) modulePath = url.fileURLToPath(modulePath);
		if (typeof modulePath !== "string" || modulePath === "") throw cpError('ERR_INVALID_ARG_TYPE: The "modulePath" argument must be of type string or an instance of URL');
		if (!Array.isArray(args)) [args, opts] = [[], args];
		opts = opts ?? {};
		const stdio = opts.stdio ?? (opts.silent ? "pipe" : "inherit");
		if (Array.isArray(stdio) && !stdio.includes("ipc")) {
			throw cpError("ERR_CHILD_PROCESS_IPC_REQUIRED: Forked processes must have an IPC channel, missing value 'ipc' in options.stdio");
		}
		const pipes = pipesOf(stdio);
		const plugin = L.pluginFromStack();
		const execArgv = Array.isArray(opts.execArgv) ? opts.execArgv.map(String) : [...process.execArgv];
		// Node runs `node <modulePath>` in the child's working directory.
		const file = path.resolve(opts.cwd === undefined || opts.cwd === null ? process.cwd() : String(opts.cwd), modulePath);
		const strArgs = args.map(String);
		const advanced = opts.serialization === "advanced";
		const child = new ForkedProcess(plugin, process.execPath, [...execArgv, file, ...strArgs], [pipes[1], pipes[2]], advanced);
		try {
			child.handle = callOp("fork.start", {
				plugin: plugin ?? null,
				path: file,
				args: strArgs,
				execArgv,
				env: envOf(opts.env),
				cwd: opts.cwd === undefined || opts.cwd === null ? undefined : String(opts.cwd),
				stdout: pipes[1],
				stderr: pipes[2],
				serialization: advanced ? "advanced" : "json",
			});
			forks.set(child.handle, child);
		} catch (err) {
			const m = /^MODULE_NOT_FOUND: ([\s\S]*)$/.exec(err.message);
			queueMicrotask(() => {
				if (m) {
					// As in Node: the process starts, cannot load the script and
					// ends with code 1, saying why on its stderr.
					const why = `Error: ${m[1]}\n`;
					if (child.stderr) child.stderr.push(Buffer.from(why));
					else callOp("log", { plugin: plugin ?? null, level: "error", msg: `fork: ${m[1]}` });
					child._event("spawn", "0");
					child._event("exit", JSON.stringify({ code: 1, signal: null }));
					child._event("close", JSON.stringify({ code: 1, signal: null }));
				} else {
					child._closed();
					try {
						child._event("error", err.message);
					} finally {
						child._event("close", JSON.stringify({ code: null, signal: null }));
					}
				}
			});
			return child;
		}
		if (opts.timeout > 0) {
			const timer = setTimeout(() => child.kill(typeof opts.killSignal === "string" ? opts.killSignal : "SIGTERM"), opts.timeout);
			child.once("close", () => clearTimeout(timer));
		}
		return child;
	};
	const childProcess = {
		ChildProcess,
		spawn: cpSpawn,
		exec: cpExec,
		execFile: cpExecFile,
		spawnSync: cpSpawnSync,
		execSync: cpExecSync,
		execFileSync: cpExecFileSync,
		fork: cpFork,
	};

	// ---------------------------------------------------------------- electron
	// Electron main-process API. Tidalfast has no Electron: windows, menus,
	// trays and global shortcuts exist (so plugins load and run) but are never
	// shown; each warns once per plugin.
	const warnedElectron = new Set();
	const electronWarn = (what) => {
		const plugin = L.pluginFromStack();
		const key = `${plugin}:${what}`;
		if (warnedElectron.has(key)) return;
		warnedElectron.add(key);
		console.warn(`[Luna] electron ${what} has no effect in Tidalfast`);
	};
	const windowState = () => {
		try {
			return callOp("window.state", null) ?? {};
		} catch {
			return {};
		}
	};
	// Electron's `screen`: the computer's displays as the UI last saw them
	// (op `screen`, DIPs), the primary first.
	const screenNow = () => {
		try {
			return callOp("screen", null) ?? {};
		} catch {
			return {};
		}
	};
	const rect = { x: 0, y: 0, width: 1920, height: 1080 };
	const oneDisplay = { id: 1, label: "Display", bounds: rect, workArea: rect, size: { width: 1920, height: 1080 }, workAreaSize: { width: 1920, height: 1080 }, scaleFactor: 1, rotation: 0, internal: false, detected: true, touchSupport: "unknown", monochrome: false, accelerometerSupport: "unknown", colorDepth: 24, colorSpace: "", depthPerComponent: 8, displayFrequency: 60, nativeOrigin: { x: 0, y: 0 }, maximumCursorSize: { width: 0, height: 0 } };
	// The displays plugins were last given, to tell them what changed.
	let displaysSeen = null;
	const displays = () => {
		const all = screenNow().displays;
		displaysSeen = Array.isArray(all) && all.length ? all : [oneDisplay];
		return displaysSeen.map((d) => structuredClone(d));
	};
	const inRect = (r, p) => p.x >= r.x && p.y >= r.y && p.x < r.x + r.width && p.y < r.y + r.height;
	const distance = (r, p) => Math.hypot(Math.max(r.x - p.x, 0, p.x - (r.x + r.width)), Math.max(r.y - p.y, 0, p.y - (r.y + r.height)));
	const nearest = (p) => {
		const all = displays();
		return all.find((d) => inRect(d.bounds, p)) ?? all.reduce((a, b) => (distance(b.bounds, p) < distance(a.bounds, p) ? b : a));
	};
	const overlap = (a, b) => Math.max(0, Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x)) * Math.max(0, Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y));
	const electronScreen = Object.assign(new EventEmitter(), {
		getPrimaryDisplay: () => displays()[0],
		getAllDisplays: () => displays(),
		getDisplayNearestPoint: (p) => nearest({ x: Number(p?.x) || 0, y: Number(p?.y) || 0 }),
		// The display the rectangle overlaps most, else the one nearest its middle.
		getDisplayMatching: (r) => {
			const box = { x: Number(r?.x) || 0, y: Number(r?.y) || 0, width: Number(r?.width) || 0, height: Number(r?.height) || 0 };
			const all = displays();
			const best = all.reduce((a, b) => (overlap(b.bounds, box) > overlap(a.bounds, box) ? b : a));
			return overlap(best.bounds, box) > 0 ? best : nearest({ x: box.x + box.width / 2, y: box.y + box.height / 2 });
		},
		getCursorScreenPoint: () => ({ x: 0, y: 0 }),
		// Physical pixels to DIPs and back, on the display that holds the point.
		screenToDipPoint: (p) => {
			const d = displays().find((d) => inRect({ ...d.nativeOrigin, width: d.size.width * d.scaleFactor, height: d.size.height * d.scaleFactor }, p));
			return d ? { x: d.bounds.x + (p.x - d.nativeOrigin.x) / d.scaleFactor, y: d.bounds.y + (p.y - d.nativeOrigin.y) / d.scaleFactor } : { x: p.x, y: p.y };
		},
		dipToScreenPoint: (p) => {
			const d = displays().find((d) => inRect(d.bounds, p));
			return d ? { x: d.nativeOrigin.x + (p.x - d.bounds.x) * d.scaleFactor, y: d.nativeOrigin.y + (p.y - d.bounds.y) * d.scaleFactor } : { x: p.x, y: p.y };
		},
	});
	// The monitors changed (the UI noticed): what plugins were given before
	// against what there is now, as Electron reports it.
	L.node.screenChanged = () => {
		const before = displaysSeen;
		if (!before) return;
		const now = displays();
		const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
		for (const d of before) if (!now.some((n) => n.id === d.id)) electronScreen.emit("display-removed", {}, structuredClone(d));
		for (const d of now) {
			const was = before.find((b) => b.id === d.id);
			if (!was) {
				electronScreen.emit("display-added", {}, d);
				continue;
			}
			const changed = [["bounds", "bounds"], ["workArea", "workArea"], ["scaleFactor", "scaleFactor"], ["rotation", "rotation"]].filter(([k]) => !same(was[k], d[k])).map(([, name]) => name);
			if (changed.length) electronScreen.emit("display-metrics-changed", {}, d, changed);
		}
	};
	class WebContents extends EventEmitter {
		constructor(id) {
			super();
			this.id = id;
			this.session = electronSession;
			this._url = "";
		}
		// A plugin window's page hears it with `ipcRenderer.on` (page.js);
		// the arguments are copied as Electron's structured clone copies them.
		send(channel, ...args) {
			const win = windows.get(this.id);
			if (win?._live && !win._destroyed) win._call("window.send", { channel: String(channel), args: ipcEncode(args, true) });
		}
		postMessage(channel, message) {
			this.send(channel, message);
		}
		insertCSS(css) {
			const win = windows.get(this.id);
			if (win?._live && !win._destroyed) {
				const id = `css-${(this._cssSeq = (this._cssSeq ?? 0) + 1)}`;
				win._call("window.insert_css", { cssId: id, css: String(css ?? "") });
				return Promise.resolve(id);
			}
			return Promise.resolve("");
		}
		removeInsertedCSS(key) {
			const win = windows.get(this.id);
			if (win?._live && !win._destroyed && key) {
				win._call("window.remove_css", { cssId: String(key) });
			}
			return Promise.resolve();
		}
		setWindowOpenHandler() {}
		getURL() {
			return this._url;
		}
		getTitle() {
			return this._title ?? "";
		}
		isDestroyed() {
			if (this._viewOnly) return !!this._destroyed;
			return !!windows.get(this.id)?._destroyed;
		}
		isCrashed() {
			return false;
		}
		close() {
			if (this._viewOnly) {
				if (this._destroyed) return;
				this._destroyed = true;
				this.emit("destroyed");
				return;
			}
			windows.get(this.id)?.close();
		}
		isLoading() {
			return !!this._loading;
		}
		isLoadingMainFrame() {
			return !!this._loading;
		}
		loadURL(u) {
			this._url = String(u);
			this._editor = editorPage(this._url);
			const win = windows.get(this.id);
			if (this._editor || !win?._live) return Promise.resolve();
			return win._load(this._url, pageSource(this._url, ownerOf(win)));
		}
		loadFile(f) {
			this._url = `file://${f}`;
			const win = windows.get(this.id);
			if (!win?._live) return Promise.resolve();
			let html = null;
			try {
				html = L.node.readText(String(f), ownerOf(win));
			} catch (err) {
				return Promise.reject(err);
			}
			return win._load(this._url, html);
		}
		// A Monaco editor page (Themer's CSS editor) is shown as Tidalfast's
		// own editor: `window.editor.setValue(text)` opens it with the text.
		// Live plugin windows execute code in their page runtime (`page.rs`).
		// Detached `WebContentsView` stubs reject clearly instead of resolving
		// `undefined` (which produced cryptic `JSON.parse(undefined)` errors).
		executeJavaScript(code) {
			if (this._viewOnly) {
				return Promise.reject(new Error("WebContentsView needs a browser engine, which Tidalfast does not have"));
			}
			const m = this._editor && /^\s*window\.editor\.setValue\(([\s\S]*)\)\s*;?\s*$/.exec(String(code));
			if (m) {
				let text = "";
				try {
					text = String(JSON.parse(m[1]) ?? "");
				} catch {}
				this._editor.open = true;
				// The preload may be a temporary file (Themer removes it once
				// the page is filled): what it exposes is read now.
				const win = windows.get(this.id);
				if (win && !win._exposed) win._exposed = win._preload ? runPreload(win, win._preload) : {};
				callOp("editor.open", { window: this.id, title: this._editor.title, language: this._editor.language, text });
				return Promise.resolve(undefined);
			}
			const win = windows.get(this.id);
			if (win?._live && !win._destroyed && !this._editor) {
				const pending = (this._evals ??= new Map());
				const op = (this._evalSeq = (this._evalSeq ?? 0) + 1);
				return new Promise((resolve, reject) => {
					pending.set(op, { resolve, reject });
					try {
						win._call("window.eval", { op, code: String(code ?? "") });
					} catch (err) {
						pending.delete(op);
						reject(err);
					}
				});
			}
			return Promise.resolve(undefined);
		}
		openDevTools() {}
		closeDevTools() {}
		reload() {}
		setZoomFactor() {}
		getZoomFactor() {
			return 1;
		}
		setAudioMuted() {}
		isAudioMuted() {
			return false;
		}
		focus() {}
		setUserAgent() {}
		getUserAgent() {
			return "Tidalfast";
		}
		capturePage() {
			return Promise.resolve(nativeImage.createEmpty());
		}
	}
	// The page a plugin window loads, when it is a Monaco editor: its title,
	// language and the call its change handler makes with the text
	// (`ipcRenderer.setCSS`), resolved against what the preload exposed.
	const editorPage = (url) => {
		const m = /^data:text\/html(;charset=[\w-]+)?(;base64)?,([\s\S]*)$/i.exec(url);
		if (!m) return null;
		let html = "";
		try {
			html = m[2] ? Buffer.from(m[3], "base64").toString("utf8") : decodeURIComponent(m[3]);
		} catch {
			return null;
		}
		if (!/monaco\.editor\.create/.test(html)) return null;
		const handler = /onDidChangeModelContent\(\s*\(\)\s*=>\s*([\w.$]+)\(\s*[\w$]+\.getValue\(\)\s*\)/.exec(html)?.[1] ?? null;
		return {
			title: /<title>([^<]*)<\/title>/i.exec(html)?.[1] ?? "Editor",
			language: /language\s*:\s*["'](\w+)["']/.exec(html)?.[1] ?? "plaintext",
			handler: handler?.replace(/^window\./, "") ?? null,
			open: false,
		};
	};
	// The HTML of a page a plugin window loads: a `data:` URL's, or a
	// `file:` URL's file (read through the plugin's own `fs`). Pages from
	// the web are not loaded (`null`).
	const pageSource = (address, who) => {
		const m = /^data:text\/html([^,]*?)(;base64)?,([\s\S]*)$/i.exec(address);
		if (m) {
			try {
				return m[2] ? Buffer.from(m[3], "base64").toString("utf8") : decodeURIComponent(m[3]);
			} catch {
				return "";
			}
		}
		if (/^file:/i.test(address)) {
			try {
				return L.node.readText(url.fileURLToPath(address), who);
			} catch {
				return null;
			}
		}
		return null;
	};
	// A plugin window's options as `page.rs` keeps them (`WindowSpec`).
	const specOf = (o) => {
		const n = (v) => (typeof v === "number" && Number.isFinite(v) ? v : undefined);
		const s = {
			title: typeof o.title === "string" ? o.title : undefined,
			width: n(o.width),
			height: n(o.height),
			x: n(o.x),
			y: n(o.y),
			minWidth: n(o.minWidth),
			minHeight: n(o.minHeight),
			maxWidth: n(o.maxWidth),
			maxHeight: n(o.maxHeight),
			transparent: o.transparent === undefined ? undefined : !!o.transparent,
			frame: o.frame === undefined ? undefined : !!o.frame,
			alwaysOnTop: o.alwaysOnTop === undefined ? undefined : !!o.alwaysOnTop,
			alwaysOnTopLevel: typeof o.alwaysOnTopLevel === "string" ? o.alwaysOnTopLevel : undefined,
			resizable: o.resizable === undefined ? undefined : !!o.resizable,
			movable: o.movable === undefined ? undefined : !!o.movable,
			visible: o.show === undefined ? undefined : !!o.show,
			focusable: o.focusable === undefined ? undefined : !!o.focusable,
			skipTaskbar: o.skipTaskbar === undefined ? undefined : !!o.skipTaskbar,
			mousePassthrough: o.mousePassthrough === undefined ? undefined : !!o.mousePassthrough,
			opacity: typeof o.opacity === "number" && Number.isFinite(o.opacity) ? Math.max(0, Math.min(1, o.opacity)) : undefined,
			backgroundColor: typeof o.backgroundColor === "string" ? o.backgroundColor : undefined,
		};
		for (const k of Object.keys(s)) if (s[k] === undefined) delete s[k];
		return s;
	};
	// What a plugin window's page or the user did (src/luna/page.rs).
	L.node.pageEvent = (arg) => {
		const win = windows.get(Number(arg.window));
		if (!win || win._destroyed || !win._live) return;
		const wc = win.webContents;
		switch (arg.kind) {
			case "ipc": {
				let args;
				try {
					args = ipcDecode(String(arg.args ?? "[]"), true);
				} catch (err) {
					L.reportError(err);
					return;
				}
				if (!Array.isArray(args)) args = [];
				const event = { sender: wc, senderFrame: { url: wc._url, routingId: 1 }, frameId: 1, processId: 1000 + win.id, ports: [], returnValue: undefined, reply: (ch, ...a) => wc.send(ch, ...a), type: "frame", preventDefault() {} };
				const channel = String(arg.channel ?? "");
				if (arg.invoke !== null && arg.invoke !== undefined) {
					const op = Number(arg.invoke);
					const answer = (ok, json) => win._call("window.reply", { op, ok, json });
					const handler = ipcMain._takeHandler(channel);
					if (!handler) {
						answer(false, JSON.stringify(`No handler registered for '${channel}'`));
						return;
					}
					Promise.resolve()
						.then(() => handler(event, ...args))
						.then(
							(v) => {
								let enc;
								try {
									enc = ipcEncode(v, true);
								} catch (err) {
									answer(false, JSON.stringify(String(err?.message ?? err)));
									return;
								}
								answer(true, JSON.stringify(enc));
							},
							(err) => answer(false, JSON.stringify(`${err?.name ?? "Error"}: ${err?.message ?? err}`)),
						);
					return;
				}
				wc.emit("ipc-message", event, channel, ...args);
				ipcMain.emit(channel, event, ...args);
				return;
			}
			case "loaded": {
				wc._loading = false;
				wc._title = String(arg.title ?? "");
				// The window takes the page's title unless a listener prevents it.
				if (wc._title) {
					let kept = false;
					win.emit("page-title-updated", { preventDefault: () => (kept = true) }, wc._title, false);
					if (!kept) win.setTitle(wc._title);
				}
				wc.emit("dom-ready");
				wc.emit("did-finish-load");
				if (!win._readyShown) {
					win._readyShown = true;
					win.emit("ready-to-show");
				}
				const done = wc._loaded;
				wc._loaded = null;
				done?.();
				return;
			}
			case "eval_done": {
				const pending = wc._evals;
				const op = Number(arg.op);
				const entry = pending?.get(op);
				if (!entry) return;
				pending.delete(op);
				if (arg.ok) {
					try {
						entry.resolve(ipcDecode(String(arg.json ?? "null"), true));
					} catch (err) {
						entry.reject(err);
					}
				} else {
					let msg = "executeJavaScript failed";
					try {
						msg = String(JSON.parse(String(arg.json ?? '""')) || msg);
					} catch {}
					entry.reject(new Error(msg));
				}
				return;
			}
			case "close":
				win.close();
				return;
			case "bounds": {
				const [x, y, width, height] = (Array.isArray(arg.data) ? arg.data : []).map((v) => Math.round(Number(v) || 0));
				const old = win._bounds;
				win._bounds = { x, y, width, height };
				if (old.x !== x || old.y !== y) {
					win.emit("move");
					win.emit("moved");
				}
				if (old.width !== width || old.height !== height) {
					win.emit("resize");
					win.emit("resized");
				}
				return;
			}
			case "focus":
			case "blur":
				win._focused = arg.kind === "focus";
				win.emit(arg.kind);
				app.emit(`browser-window-${arg.kind}`, { preventDefault() {} }, win);
				return;
		}
	};
	// What a preload script hands the page through `contextBridge`, with
	// `ipcRenderer.send/invoke` reaching `ipcMain` as from that window.
	const runPreload = (win, path) => {
		const exposed = {};
		let src;
		try {
			src = L.node.readText(path, ownerOf(win));
		} catch {
			return exposed;
		}
		const event = () => ({ sender: win.webContents, reply() {}, returnValue: undefined });
		const electron = {
			contextBridge: { exposeInMainWorld: (k, api) => void (exposed[k] = api), exposeInIsolatedWorld: (_, k, api) => void (exposed[k] = api) },
			ipcRenderer: {
				send: (ch, ...a) => void ipcMain.emit(String(ch), event(), ...a),
				invoke: async (ch, ...a) => ipcMain._takeHandler(String(ch))?.(event(), ...a),
				on() {},
				once() {},
				removeListener() {},
				removeAllListeners() {},
			},
		};
		try {
			const module = { exports: {} };
			new Function("require", "module", "exports", src)((n) => (n === "electron" ? electron : g.require?.(n)), module, module.exports);
		} catch (err) {
			console.warn(`[Luna] preload failed: ${err?.message ?? err}`);
		}
		return exposed;
	};
	// The user typed in, or closed, the editor Tidalfast shows for a window.
	L.node.editorEvent = (arg) => {
		const win = windows.get(Number(arg.window));
		const ed = win?.webContents._editor;
		if (!win || !ed) return;
		if (arg.closed) {
			ed.open = false;
			win.destroy();
			return;
		}
		win._exposed ??= win._preload ? runPreload(win, win._preload) : {};
		let fn = win._exposed;
		let self = null;
		for (const part of (ed.handler ?? "").split(".")) {
			self = fn;
			fn = fn?.[part];
		}
		if (typeof fn === "function") fn.call(self, String(arg.text ?? ""));
	};
	let nextWin = 1;
	const windows = new L.Lasting((w) => w.destroy());
	L.node.closeWindows = (plugin) => {
		for (const w of [...windows.values()]) {
			if (!w._main && !w._destroyed && ownerOf(w) === plugin) w.destroy();
		}
	};
	class BrowserWindow extends EventEmitter {
		constructor(opts = {}) {
			super();
			this.id = nextWin++;
			this._opts = opts;
			this._bounds = { x: opts.x ?? 0, y: opts.y ?? 0, width: opts.width ?? 800, height: opts.height ?? 600 };
			this._visible = opts.show !== false;
			this._top = !!opts.alwaysOnTop;
			this._topLevel = typeof opts.alwaysOnTopLevel === "string" ? opts.alwaysOnTopLevel : null;
			this._resizable = opts.resizable !== false;
			this._movable = opts.movable !== false;
			this._focusable = opts.focusable !== false;
			this._opacity = typeof opts.opacity === "number" && Number.isFinite(opts.opacity) ? Math.max(0, Math.min(1, opts.opacity)) : 1;
			this._ignoreMouse = !!opts.mousePassthrough;
			this.title = opts.title ?? "";
			this.webContents = new WebContents(this.id);
			this._destroyed = false;
			this._main = !!opts.__lunaMain;
			this._preload = opts.webPreferences?.preload ?? null;
			windows.set(this.id, this);
			// A plugin's window is a native window of its own showing its
			// page (src/luna/page.rs), as Electron opens it.
			if (!this._main) {
				setOwner(this, L.currentPlugin());
				this._spec = specOf(opts);
				try {
					callOp("window.create", { plugin: ownerOf(this), id: this.id, spec: this._spec });
					this._live = true;
				} catch (err) {
					console.warn(`[Luna] the window could not be opened: ${err?.message ?? err}`);
				}
			}
		}
		// An op on this plugin window, as its plugin.
		_call(op, extra) {
			try {
				return callOp(op, { plugin: ownerOf(this), id: this.id, ...extra });
			} catch (err) {
				console.warn(`[Luna] window ${this.id}: ${err?.message ?? err}`);
			}
		}
		// Only what changes goes out; one-shot actions (`raise`, `retop`) and
		// bounds always go so repeated z-order assertions and moves are never
		// swallowed after the first call.
		_set(spec) {
			if (!this._live || this._destroyed) return;
			const changed = {};
			for (const [k, v] of Object.entries(spec)) {
				if (k === "raise") {
					if (v) changed.raise = true;
				} else if (k === "retop") {
					if (v) changed.retop = true;
				} else if (k === "x" || k === "y" || k === "width" || k === "height" || this._spec[k] !== v) {
					changed[k] = v;
					this._spec[k] = v;
				}
			}
			if (Object.keys(changed).length) this._call("window.set", { spec: changed });
		}
		// The window's page starts over with `html` (null: not loadable).
		_load(url, html) {
			if (html === null || html === undefined) {
				console.warn(`[Luna] window ${this.id}: ${String(url).slice(0, 80)} was not loaded: plugin windows show data: and file: pages`);
				return Promise.resolve();
			}
			let preload = null;
			if (this._preload) {
				try {
					preload = L.node.readText(String(this._preload), ownerOf(this));
				} catch (err) {
					console.warn(`[Luna] window ${this.id}: its preload script could not be read: ${err?.message ?? err}`);
				}
			}
			const wc = this.webContents;
			wc._loading = true;
			wc.emit("did-start-loading");
			return new Promise((resolve) => {
				wc._loaded?.();
				wc._loaded = resolve;
				this._call("window.load", { url: String(url), html: String(html), preload, preloadFile: String(this._preload ?? "") });
			});
		}
		static getAllWindows() {
			return [...windows.values()];
		}
		static getFocusedWindow() {
			return windows.get(1) ?? null;
		}
		static fromId(id) {
			return windows.get(id) ?? null;
		}
		static fromWebContents(wc) {
			return windows.get(wc?.id) ?? null;
		}
		loadURL(u) {
			return this.webContents.loadURL(u);
		}
		loadFile(f) {
			return this.webContents.loadFile(f);
		}
		close() {
			if (this._main) return callOp("window.control", { op: "close" });
			if (this._destroyed) return;
			// A plugin window asks first, as Electron's does: a `close`
			// listener may keep it open.
			if (this._live) {
				let kept = false;
				this.emit("close", {
					preventDefault() {
						kept = true;
					},
					sender: this,
				});
				if (kept) return;
				this._closing = true;
			}
			this.destroy();
		}
		destroy() {
			if (this._destroyed) return;
			this._destroyed = true;
			windows.delete(this.id);
			if (this.webContents._editor?.open) {
				this.webContents._editor.open = false;
				callOp("editor.close", { window: this.id });
			}
			if (this._live) {
				this._call("window.close", {});
				this.webContents._loaded?.();
				this.webContents._loaded = null;
				if (this.webContents._evals?.size) {
					const err = new Error("Window was closed");
					for (const { reject } of this.webContents._evals.values()) reject(err);
					this.webContents._evals.clear();
				}
				this.webContents.emit("destroyed");
				this.emit("closed");
				return;
			}
			this.emit("close", { preventDefault() {} });
			this.emit("closed");
		}
		isDestroyed() {
			return this._destroyed;
		}
		show() {
			const was = this._visible;
			this._visible = true;
			this._set({ visible: true, raise: true });
			if (this._live && !was) this.emit("show");
		}
		showInactive() {
			const was = this._visible;
			this._visible = true;
			this._set({ visible: true });
			if (this._live && !was) this.emit("show");
		}
		hide() {
			const was = this._visible;
			this._visible = false;
			this._set({ visible: false });
			if (this._live && was) this.emit("hide");
		}
		isVisible() {
			return this._visible;
		}
		focus() {
			if (this._main) return callOp("window.control", { op: "focus" });
			this._set({ raise: true });
		}
		// Electron raises the window without focusing it; the UI re-asserts
		// window z-order (`retop`) without taking keyboard focus.
		moveTop() {
			this._set({ retop: true });
		}
		blur() {}
		isFocused() {
			return this._main ? windowState().focused : !!this._focused;
		}
		// Only TIDAL's own window (the app's) is real; plugin-made windows
		// keep their state to themselves.
		minimize() {
			if (this._main) callOp("window.control", { op: "minimize" });
		}
		maximize() {
			if (this._main) callOp("window.control", { op: "maximize" });
			this._pend("maximized", true);
		}
		unmaximize() {
			if (this._main) callOp("window.control", { op: "unmaximize" });
			this._pend("maximized", false);
		}
		restore() {
			if (this._main) callOp("window.control", { op: "restore" });
			this._pend("maximized", false);
			this._pend("minimized", false);
		}
		isMinimized() {
			return this._get("minimized");
		}
		isMaximized() {
			return this._get("maximized");
		}
		setFullScreen(v) {
			this._pend("fullscreen", !!v);
			if (this._main) callOp("window.fullscreen", { value: !!v });
		}
		isFullScreen() {
			return this._get("fullscreen");
		}
		// A change asked for shows at once, until the app's own report
		// takes over.
		_pend(key, v) {
			(this._pending ??= {})[key] = { v, at: Date.now() };
		}
		_get(key) {
			const p = this._pending?.[key];
			if (p && Date.now() - p.at < 1500) return p.v;
			return this._main ? !!windowState()[key] : !!p?.v;
		}
		getBounds() {
			return { ...this._bounds };
		}
		setBounds(b) {
			const next = {};
			for (const k of ["x", "y", "width", "height"]) if (typeof b?.[k] === "number" && Number.isFinite(b[k]) && Math.round(b[k]) !== this._bounds[k]) next[k] = Math.round(b[k]);
			Object.assign(this._bounds, next);
			if (Object.keys(next).length) this._set(next);
		}
		getContentBounds() {
			return this.getBounds();
		}
		setContentBounds(b) {
			this.setBounds(b);
		}
		getSize() {
			return [this._bounds.width, this._bounds.height];
		}
		setSize(w, h) {
			this.setBounds({ width: w, height: h });
		}
		getContentSize() {
			return this.getSize();
		}
		setContentSize(w, h) {
			this.setSize(w, h);
		}
		getPosition() {
			return [this._bounds.x, this._bounds.y];
		}
		setPosition(x, y) {
			this.setBounds({ x, y });
		}
		center() {
			const wa = electronScreen.getPrimaryDisplay().workArea;
			const x = Math.round(wa.x + (wa.width - this._bounds.width) / 2);
			const y = Math.round(wa.y + (wa.height - this._bounds.height) / 2);
			this.setBounds({ x, y });
		}
		setTitle(t) {
			this.title = String(t);
			this._set({ title: this.title });
		}
		getTitle() {
			return this.title;
		}
		setAlwaysOnTop(v, level) {
			this._top = !!v;
			const lvl = this._top && level ? String(level) : null;
			this._topLevel = lvl;
			this._set(this._top ? { alwaysOnTop: true, alwaysOnTopLevel: lvl, retop: true } : { alwaysOnTop: false, alwaysOnTopLevel: null });
		}
		isAlwaysOnTop() {
			return !!this._top;
		}
		setOpacity(v) {
			const n = Number(v);
			if (!Number.isFinite(n)) return;
			this._opacity = Math.max(0, Math.min(1, n));
			this._set({ opacity: this._opacity });
		}
		getOpacity() {
			return this._opacity ?? 1;
		}
		setResizable(v) {
			this._resizable = !!v;
			this._set({ resizable: this._resizable });
		}
		isResizable() {
			return this._resizable !== false;
		}
		setMovable(v) {
			this._movable = !!v;
			this._set({ movable: this._movable });
		}
		isMovable() {
			return this._movable !== false;
		}
		setFocusable(v) {
			this._focusable = !!v;
			this._set({ focusable: this._focusable });
		}
		isFocusable() {
			return this._focusable !== false;
		}
		// The size limits a plugin sets are remembered, as Electron's getters
		// answer them ([0, 0] is "no limit"), so a plugin that reads the old
		// limit before widening it and restores it later (SmallWindow) works.
		setMinimumSize(w, h) {
			this._min = [Math.max(0, Math.trunc(w) || 0), Math.max(0, Math.trunc(h) || 0)];
			if (this._main) callOp("window.min_size", { w: this._min[0], h: this._min[1] });
			else this._set({ minWidth: this._min[0], minHeight: this._min[1] });
		}
		getMinimumSize() {
			if (this._min) return [...this._min];
			if (!this._main) return [0, 0];
			// The main window starts with Tidalfast's own limit.
			try {
				return [...(callOp("window.min_size", null) ?? [0, 0])];
			} catch {
				return [0, 0];
			}
		}
		setMaximumSize(w, h) {
			this._max = [Math.max(0, Math.trunc(w) || 0), Math.max(0, Math.trunc(h) || 0)];
			if (!this._main) this._set({ maxWidth: this._max[0], maxHeight: this._max[1] });
		}
		getMaximumSize() {
			return [...(this._max ?? [0, 0])];
		}
		setAspectRatio() {}
		setSkipTaskbar(v) {
			this._set({ skipTaskbar: !!v });
		}
		setIgnoreMouseEvents(ignore) {
			this._ignoreMouse = !!ignore;
			this._set({ mousePassthrough: this._ignoreMouse });
		}
		setVisibleOnAllWorkspaces() {}
		setBackgroundColor(c) {
			if (typeof c === "string") this._set({ backgroundColor: c });
		}
		setMenuBarVisibility() {}
		setAutoHideMenuBar() {}
		setMenu() {}
		removeMenu() {}
		setIcon() {}
		setProgressBar() {}
		setThumbarButtons() {
			return true;
		}
		setThumbnailToolTip() {}
		flashFrame() {}
		getNativeWindowHandle() {
			return Buffer.alloc(8);
		}
	}
	const nativeImage = {
		createEmpty: () => makeImage(),
		createFromPath: () => makeImage(),
		createFromBuffer: (b) => makeImage(b),
		createFromDataURL: () => makeImage(),
		createFromBitmap: (b) => makeImage(b),
	};
	const makeImage = (buf) => ({
		isEmpty: () => !buf,
		getSize: () => ({ width: 0, height: 0 }),
		toPNG: () => Buffer.from(buf ?? []),
		toJPEG: () => Buffer.from(buf ?? []),
		toBitmap: () => Buffer.alloc(0),
		toDataURL: () => "data:,",
		resize: function () {
			return this;
		},
		crop: function () {
			return this;
		},
		setTemplateImage() {},
		isTemplateImage: () => false,
		getAspectRatio: () => 1,
		addRepresentation() {},
	});
	const electronSession = {
		webRequest: { onBeforeRequest() {}, onBeforeSendHeaders() {}, onHeadersReceived() {}, onCompleted() {}, onErrorOccurred() {}, onResponseStarted() {}, onSendHeaders() {}, onBeforeRedirect() {} },
		setPermissionRequestHandler() {},
		setPermissionCheckHandler() {},
		setDevicePermissionHandler() {},
		setUserAgent() {},
		getUserAgent: () => "Tidalfast",
		setProxy: async () => {},
		clearCache: async () => {},
		clearStorageData: async () => {},
		setPreloads() {},
		getPreloads: () => [],
		registerPreloadScript: () => "",
		cookies: Object.assign(new EventEmitter(), { get: async () => [], set: async () => {}, remove: async () => {}, flushStore: async () => {} }),
		protocol: { handle() {}, unhandle() {}, isProtocolHandled: () => false, registerFileProtocol() {}, interceptBufferProtocol() {} },
		on() {},
		once() {},
		off() {},
		fetch: (...a) => g.fetch(...a),
	};
	// TIDAL's own window (id 1): what native code sends to its webContents
	// reaches the plugin's renderer side (`ipcRenderer.on`), as in Luna.
	const tidalWindow = new BrowserWindow({ __lunaMain: true, title: "TIDAL", width: 1280, height: 800 });
	tidalWindow.webContents.send = (ch, ...a) => L.lunaIpc(String(ch), ipcEncode(a, true));
	// `webContents.executeJavaScript` on TIDAL's window runs the code in the
	// plugin renderer's realm, as in Luna (the API plugins call
	// `window.__apiInvokeAction?.(...)` this way for play, pause and next).
	// The answer is awaited, as Electron does.
	tidalWindow.webContents.executeJavaScript = async (code) => (0, eval)(String(code));
	tidalWindow.webContents._url = "https://desktop.tidal.com/";
	tidalWindow.destroy = () => {};
	let tidalWinHidden = false;
	let tidalWinMinimized = false;
	const origMin = tidalWindow.minimize.bind(tidalWindow);
	const origRestore = tidalWindow.restore.bind(tidalWindow);
	const origHide = tidalWindow.hide.bind(tidalWindow);
	const origShow = tidalWindow.show.bind(tidalWindow);
	tidalWindow.minimize = () => {
		origMin();
		if (!tidalWinMinimized) {
			tidalWinMinimized = true;
			tidalWindow.emit("minimize");
		}
	};
	tidalWindow.restore = () => {
		origRestore();
		if (tidalWinMinimized) {
			tidalWinMinimized = false;
			tidalWindow.emit("restore");
		}
	};
	tidalWindow.hide = () => {
		origHide();
		if (!tidalWinHidden) {
			tidalWinHidden = true;
			tidalWindow.emit("hide");
		}
	};
	tidalWindow.show = () => {
		origShow();
		if (tidalWinHidden) {
			tidalWinHidden = false;
			tidalWindow.emit("show");
		}
	};
	L.node.windowStateEvent = (arg) => {
		if (!arg || typeof arg !== "object") return;
		if (arg.minimized !== undefined) {
			const min = !!arg.minimized;
			if (min !== tidalWinMinimized) {
				tidalWinMinimized = min;
				tidalWindow.emit(min ? "minimize" : "restore");
			}
		}
		if (arg.hidden !== undefined) {
			const hid = !!arg.hidden;
			if (hid !== tidalWinHidden) {
				tidalWinHidden = hid;
				tidalWindow.emit(hid ? "hide" : "show");
			}
		}
	};
	L.node.tidalWindow = tidalWindow;
	const app = Object.assign(new EventEmitter(), {
		getPath: (name) => {
			switch (String(name ?? "")) {
				case "temp":
					return os.tmpdir();
				case "exe":
					return process.execPath;
				case "home":
				case "userData":
				case "appData":
				case "logs":
				case "cache":
				case "crashDumps":
				case "sessionData": {
					const home = L.node.homeOf(L.pluginFromStack());
					return home !== undefined ? home : process.cwd();
				}
				default:
					return process.cwd();
			}
		},
		getAppPath: () => process.cwd(),
		setPath() {},
		getVersion: () => g.__lunaVersions.tidal,
		getName: () => "Tidalfast",
		setName() {},
		getLocale: () => "en-US",
		getSystemLocale: () => "en-US",
		getPreferredSystemLanguages: () => ["en-US"],
		getLocaleCountryCode: () => "US",
		whenReady: async () => {},
		isReady: () => true,
		isPackaged: true,
		quit: () => electronWarn("app.quit"),
		exit: () => electronWarn("app.exit"),
		relaunch: () => electronWarn("app.relaunch"),
		focus() {
			callOp("window.control", { op: "focus" });
		},
		hide() {},
		show() {},
		requestSingleInstanceLock: () => true,
		hasSingleInstanceLock: () => true,
		releaseSingleInstanceLock() {},
		setAppUserModelId() {},
		setAsDefaultProtocolClient: () => false,
		isDefaultProtocolClient: () => false,
		removeAsDefaultProtocolClient: () => false,
		getLoginItemSettings: () => ({ openAtLogin: false }),
		setLoginItemSettings() {},
		getGPUFeatureStatus: () => ({}),
		getAppMetrics: () => {
			const m = callOp("heap.stats", null) || {};
			const workingSetSize = Math.round((Number(m.mallocSize) || 0) / 1024);
			return [
				{
					pid: process.pid,
					type: "Browser",
					creationTime: Date.now() - Math.round(performance.now()),
					cpu: { percentCPUUsage: 0, idleWakeupsPerSecond: 0 },
					memory: { workingSetSize, peakWorkingSetSize: workingSetSize, privateBytes: workingSetSize },
					sandboxed: true,
					integrityLevel: "medium",
				},
			];
		},
		setBadgeCount: () => false,
		getBadgeCount: () => 0,
		disableHardwareAcceleration() {},
		commandLine: { appendSwitch() {}, appendArgument() {}, hasSwitch: () => false, getSwitchValue: () => "", removeSwitch() {} },
	});
	const ipcMainListenerOwners = new Map();
	const ipcMain = Object.assign(new EventEmitter(), {
		_handlers: new Map(),
		_onceHandlers: new Set(),
		_handlerOwners: new Map(),
		_takeHandler(ch) {
			const key = String(ch);
			const fn = this._handlers.get(key);
			if (fn && this._onceHandlers.has(key)) {
				this._handlers.delete(key);
				this._onceHandlers.delete(key);
				this._handlerOwners.delete(key);
			}
			return fn;
		},
		handle(ch, fn) {
			const key = String(ch);
			this._handlers.set(key, fn);
			this._onceHandlers.delete(key);
			this._handlerOwners.set(key, L.pluginFromStack() ?? L.running ?? null);
		},
		handleOnce(ch, fn) {
			const key = String(ch);
			this._handlers.set(key, fn);
			this._onceHandlers.add(key);
			this._handlerOwners.set(key, L.pluginFromStack() ?? L.running ?? null);
		},
		removeHandler(ch) {
			const key = String(ch);
			this._handlers.delete(key);
			this._onceHandlers.delete(key);
			this._handlerOwners.delete(key);
		},
	});
	{
		// The class's own, which go on to each other through `this`: that is
		// the wrapped ones below.
		const base = EventEmitter.prototype;
		const trackListener = (ch, fn) => {
			const owner = L.pluginFromStack() ?? L.running ?? null;
			if (!owner || typeof fn !== "function") return;
			let set = ipcMainListenerOwners.get(owner);
			if (!set) ipcMainListenerOwners.set(owner, (set = new Set()));
			set.add([String(ch), fn]);
		};
		ipcMain.on = ipcMain.addListener = (ch, fn) => {
			trackListener(ch, fn);
			return base.on.call(ipcMain, ch, fn);
		};
		ipcMain.once = (ch, fn) => {
			trackListener(ch, fn);
			return base.once.call(ipcMain, ch, fn);
		};
		ipcMain.off = ipcMain.removeListener = (ch, fn) => {
			const key = String(ch);
			// A `once` that fired removes its wrapper.
			const own = fn?.listener ?? fn;
			for (const set of ipcMainListenerOwners.values()) {
				for (const entry of [...set]) if (entry[0] === key && entry[1] === own) set.delete(entry);
			}
			return base.removeListener.call(ipcMain, ch, fn);
		};
		ipcMain.removeAllListeners = (ch) => {
			if (ch === undefined) ipcMainListenerOwners.clear();
			else {
				const key = String(ch);
				for (const set of ipcMainListenerOwners.values()) {
					for (const entry of [...set]) if (entry[0] === key) set.delete(entry);
				}
			}
			return base.removeAllListeners.call(ipcMain, ch);
		};
	}
	const makeRendererIpcEvent = () => ({
		sender: tidalWindow.webContents,
		senderFrame: { url: tidalWindow.webContents._url, routingId: 1 },
		frameId: 1,
		processId: process.pid,
		ports: [],
		returnValue: undefined,
		reply: (ch, ...a) => tidalWindow.webContents.send(ch, ...a),
		type: "frame",
		preventDefault() {},
	});
	L.node.ipcEncode = ipcEncode;
	L.node.ipcDecode = ipcDecode;
	L.node.ipcMainInvoke = async (channel, args) => {
		const key = String(channel);
		const handler = ipcMain._takeHandler(key);
		if (!handler) return { handled: false, value: undefined };
		const decodedArgs = ipcDecode(ipcEncode(args, true), true);
		const res = await handler(makeRendererIpcEvent(), ...decodedArgs);
		return { handled: true, value: ipcDecode(ipcEncode(res, true), true) };
	};
	L.node.ipcMainSend = (channel, args) => {
		const key = String(channel);
		const decodedArgs = ipcDecode(ipcEncode(args, true), true);
		const event = makeRendererIpcEvent();
		tidalWindow.webContents.emit("ipc-message", event, key, ...decodedArgs);
		return ipcMain.emit(key, event, ...decodedArgs);
	};
	L.node.dropIpcMain = (plugin) => {
		for (const [ch, owner] of [...ipcMain._handlerOwners]) {
			if (owner !== plugin) continue;
			ipcMain.removeHandler(ch);
		}
		const entries = ipcMainListenerOwners.get(plugin);
		if (entries) {
			for (const [ch, fn] of [...entries]) ipcMain.removeListener(ch, fn);
			ipcMainListenerOwners.delete(plugin);
		}
	};
	// Shortcuts work while Tidalfast's window has focus, from the key events
	// the window delivers. Where the system has them (Windows), a plugin the
	// user allowed also holds them system-wide (asked at the first
	// register; hotkeys.rs): a press then arrives as the "shortcut" host
	// call, and the window never sees that key.
	const shortcuts = new Map();
	let globalSupport;
	const globalSupported = () => (globalSupport ??= !!callOp("shortcut.supported", null));
	const takeGlobally = (acc, plugin) => {
		if (!plugin || !globalSupported()) return;
		L.permit({ plugin, kind: "global_shortcuts", accelerator: acc })
			.then(() => {
				const s = shortcuts.get(acc);
				if (s === undefined || s.plugin !== plugin) return;
				callOp("shortcut.global", { plugin, accelerator: acc });
				s.global = true;
			})
			.catch((err) => callOp("log", { plugin, level: "warn", msg: `globalShortcut ${acc} works only while Tidalfast has focus: ${err?.message ?? err}` }));
	};
	const releaseGlobally = (acc, s) => {
		if (s?.global) callOp("shortcut.release", { plugin: s.plugin, accelerator: acc });
	};
	L.node.globalShortcutFired = ({ plugin, accelerator }) => {
		const s = shortcuts.get(accelerator);
		if (s === undefined || s.plugin !== plugin) return;
		try {
			s.cb();
		} catch (err) {
			L.reportError?.(err);
		}
	};
	// A track's TIDAL audio as a Readable (fetchMediaItemStream). Nothing is
	// opened until something consumes it, and what consumes it decides how:
	// - Every consumer throws the bytes away (it is piped only into sinks
	//   whose `write` never reads the chunk, see `discards`, or `resume()`d
	//   with nobody listening, Node's way to consume a stream without its
	//   data): the app reads the stream to its end and drops it
	//   (`source.drain`). Nothing reaches the plugin and nothing is saved,
	//   so it needs no permission; then "end", and the sinks are ended as
	//   `pipe` ends them. (A CDN warm-up after a stall reads a song this way.)
	// - Anything else gets the bytes from `source.open` (which asks for the
	//   permission first), read from the app chunk by chunk; destroying the
	//   stream closes it there. An open that fails is the stream's "error".
	class AudioStream extends Readable {
		constructor(plugin, source, opts) {
			super();
			Object.defineProperty(this, "_audio", { value: { plugin, source, opts, mode: null, handle: null, downloaded: 0 } });
		}
		_read() {
			const { mode } = this._audio;
			if (mode === "read") this._next();
			// Once the code that attached the first consumer has attached
			// the rest.
			else if (mode === null) nextTick(() => this._decide());
		}
		_decide() {
			const a = this._audio;
			if (a.mode !== null || this.destroyed) return;
			const { pipes, flowing } = this._readableState;
			const heard = this.listenerCount("data") > pipes.length || this.listenerCount("readable") > 0;
			a.mode = flowing && !heard && pipes.every(discards) ? "drain" : "read";
			if (a.mode === "read") this._next();
			else
				a.source.drain().then(
					() => this.push(null),
					(err) => this.destroy(err),
				);
		}
		async _next() {
			const a = this._audio;
			const { signal, onProgress } = a.opts ?? {};
			try {
				if (a.handle === null) {
					const { handle, mimeType, codec, extension } = await a.source.open();
					a.handle = handle;
					Object.assign(this, { mimeType, codec, extension });
				}
				if (this.destroyed) return this._shut();
				signal?.throwIfAborted();
				const chunk = await L.callOpAsync("audio.read", { plugin: a.plugin, handle: a.handle });
				if (this.destroyed) return;
				if (chunk === null || chunk === undefined) {
					a.handle = undefined;
					return void this.push(null);
				}
				const bytes = Buffer.from(L.b64dec(chunk));
				a.downloaded += bytes.length;
				try {
					onProgress?.({ total: undefined, downloaded: a.downloaded, percent: undefined });
				} catch {}
				this.push(bytes);
			} catch (err) {
				this.destroy(err);
			}
		}
		_destroy(err, cb) {
			this._shut();
			cb(err);
		}
		// What the app still holds open of it.
		_shut() {
			const a = this._audio;
			if (typeof a.handle !== "number" && typeof a.handle !== "string") return;
			const { handle } = a;
			a.handle = undefined;
			try {
				callOp("audio.close", { plugin: a.plugin, handle });
			} catch {}
		}
	}
	L.node.audioStream = (plugin, source, opts) => new AudioStream(plugin, source, opts);
	const accelKeys = { commandorcontrol: "ctrl", cmdorctrl: "ctrl", control: "ctrl", ctrl: "ctrl", command: "meta", cmd: "meta", super: "meta", meta: "meta", option: "alt", alt: "alt", altgr: "alt", shift: "shift" };
	const parseAccel = (acc) => {
		const want = { ctrl: false, meta: false, alt: false, shift: false, key: "" };
		for (const part of String(acc).split("+")) {
			const p = part.trim().toLowerCase();
			if (p === "") continue;
			if (accelKeys[p]) want[accelKeys[p]] = true;
			else want.key = p;
		}
		const names = { space: " ", plus: "+", esc: "escape", return: "enter", up: "arrowup", down: "arrowdown", left: "arrowleft", right: "arrowright", medianexttrack: "medianexttrack", mediaplaypause: "mediaplaypause", mediaprevioustrack: "mediaprevioustrack", mediastop: "mediastop", volumeup: "audiovolumeup", volumedown: "audiovolumedown", volumemute: "audiovolumemute" };
		want.key = names[want.key] ?? want.key;
		return want;
	};
	L.node.dropShortcuts = (plugin) => {
		for (const [acc, s] of [...shortcuts]) {
			if (s.plugin !== plugin) continue;
			releaseGlobally(acc, s);
			shortcuts.delete(acc);
		}
	};
	let shortcutHook = false;
	const onShortcutKey = (e) => {
		const key = String(e.key ?? "").toLowerCase();
		for (const [acc, { want, cb }] of [...shortcuts]) {
			if (want.key !== key || want.ctrl !== !!e.ctrlKey || want.alt !== !!e.altKey || want.shift !== !!e.shiftKey || want.meta !== !!e.metaKey) continue;
			try {
				cb();
			} catch (err) {
				L.reportError?.(err);
			}
		}
	};
	const hookShortcuts = () => {
		if (shortcutHook) return;
		const target = g.window ?? g.document;
		if (typeof target?.addEventListener !== "function") return;
		shortcutHook = true;
		target.addEventListener("keydown", onShortcutKey);
	};
	const globalShortcut = {
		register: (acc, cb) => {
			if (typeof acc !== "string" || typeof cb !== "function") return false;
			if (shortcuts.has(acc)) return false;
			const plugin = L.pluginFromStack() ?? L.running ?? null;
			shortcuts.set(acc, { want: parseAccel(acc), cb, plugin });
			hookShortcuts();
			takeGlobally(acc, plugin);
			return true;
		},
		registerAll: (list, cb) => {
			for (const a of list ?? []) globalShortcut.register(a, cb);
		},
		isRegistered: (acc) => shortcuts.has(acc),
		unregister: (acc) => {
			const caller = L.pluginFromStack() ?? L.running;
			const cur = shortcuts.get(acc);
			if (cur && caller && cur.plugin && cur.plugin !== caller) return;
			releaseGlobally(acc, cur);
			shortcuts.delete(acc);
		},
		unregisterAll: () => {
			const caller = L.pluginFromStack() ?? L.running;
			if (caller) {
				L.node.dropShortcuts(caller);
				return;
			}
			for (const [acc, s] of [...shortcuts]) releaseGlobally(acc, s);
			shortcuts.clear();
		},
	};
	class Menu {
		constructor() {
			this.items = [];
		}
		static buildFromTemplate(t) {
			const m = new Menu();
			m.items = (t ?? []).map((x) => new MenuItem(x));
			return m;
		}
		static setApplicationMenu() {}
		static getApplicationMenu() {
			return null;
		}
		append(i) {
			this.items.push(i);
		}
		insert(n, i) {
			this.items.splice(n, 0, i);
		}
		popup() {
			electronWarn("Menu.popup");
		}
		closePopup() {}
		getMenuItemById(id) {
			return this.items.find((i) => i.id === id) ?? null;
		}
	}
	class MenuItem {
		constructor(o = {}) {
			Object.assign(this, o);
		}
	}
	class Tray extends EventEmitter {
		constructor() {
			super();
			electronWarn("Tray");
		}
		setToolTip() {}
		setContextMenu() {}
		setImage() {}
		setTitle() {}
		destroy() {}
		isDestroyed() {
			return false;
		}
		displayBalloon() {}
	}
	// The web Notification API: shown as an in-app toast.
	if (g.Notification === undefined) {
		g.Notification = class Notification {
			static permission = "granted";
			static maxActions = 0;
			static requestPermission(cb) {
				cb?.("granted");
				return Promise.resolve("granted");
			}
			constructor(title, options = {}) {
				this.title = String(title ?? "");
				this.body = String(options.body ?? "");
				this.tag = options.tag ?? "";
				this.icon = options.icon ?? "";
				this.data = options.data;
				this.onshow = this.onclick = this.onclose = this.onerror = null;
				this._l = {};
				callOp("notify", { plugin: L.pluginFromStack(), level: "info", msg: [this.title, this.body].filter(Boolean).join(": ") });
				queueMicrotask(() => this._fire("show"));
			}
			addEventListener(t, f) {
				(this._l[t] ??= new Set()).add(f);
			}
			removeEventListener(t, f) {
				this._l[t]?.delete(f);
			}
			_fire(t) {
				const ev = { type: t, target: this };
				try {
					this[`on${t}`]?.(ev);
				} catch {}
				for (const f of [...(this._l[t] ?? [])]) {
					try {
						f(ev);
					} catch {}
				}
			}
			close() {
				this._fire("close");
			}
		};
	}
	const electron = {
		shell: { openExternal: async (u) => {
			if (!/^https?:\/\//i.test(String(u))) throw new Error(`Only http and https links can be opened (${u})`);
			callOp("open_url", { url: String(u) });
		}, openPath: async () => "Not available", showItemInFolder() {}, beep() {}, trashItem: async () => {}, writeShortcutLink: () => false },
		clipboard: { writeText: (t) => callOp("clipboard", { text: String(t) }), readText: () => callOp("clipboard.read", null) ?? "", writeHTML: (t) => callOp("clipboard", { text: String(t) }), readHTML: () => "", writeImage() {}, readImage: () => nativeImage.createEmpty(), clear() {}, availableFormats: () => [], has: () => false, write: (d) => d?.text !== undefined && callOp("clipboard", { text: String(d.text) }) },
		app,
		ipcMain,
		BrowserWindow,
		BrowserView: class BrowserView {
			constructor() {
				this.webContents = new WebContents(0);
			}
			setBounds() {}
			setAutoResize() {}
		},
		WebContentsView: class WebContentsView {
			constructor() {
				this.webContents = new WebContents(0);
				this.webContents._viewOnly = true;
			}
			setBounds() {}
			setBackgroundColor() {}
		},
		webContents: { getAllWebContents: () => [...windows.values()].map((w) => w.webContents), getFocusedWebContents: () => null, fromId: (id) => windows.get(id)?.webContents ?? null },
		dialog: { showOpenDialog: (a, b) => L.fileDialog("open", a, b), showOpenDialogSync: () => (L.noFileDialog("dialog.showOpenDialogSync"), undefined), showSaveDialog: (a, b) => L.fileDialog("save", a, b), showSaveDialogSync: () => (L.noFileDialog("dialog.showSaveDialogSync"), undefined), showMessageBox: async (a, b) => {
				const o = b !== undefined ? b : a;
				const { response } = await L.askUser({ title: o?.title, message: o?.message, detail: o?.detail, buttons: o?.buttons, defaultId: o?.defaultId, cancelId: o?.cancelId });
				return { response, checkboxChecked: false };
			}, showMessageBoxSync: () => 0, showErrorBox: (title, content) => void L.askUser({ title: String(title ?? "Error"), message: String(content ?? ""), buttons: ["OK"] }) },
		nativeTheme: Object.assign(new EventEmitter(), { shouldUseDarkColors: true, themeSource: "dark", shouldUseHighContrastColors: false, shouldUseInvertedColorScheme: false }),
		Notification: class Notification extends EventEmitter {
			constructor(o) {
				super();
				this.o = o;
			}
			static isSupported() {
				return true;
			}
			show() {
				callOp("notify", { plugin: L.pluginFromStack(), level: "info", msg: [this.o?.title, this.o?.body].filter(Boolean).join(": ") });
				queueMicrotask(() => this.emit("show"));
			}
			close() {}
		},
		session: { defaultSession: electronSession, fromPartition: () => electronSession, fromPath: () => electronSession },
		globalShortcut,
		Menu,
		MenuItem,
		Tray,
		nativeImage,
		screen: electronScreen,
		powerMonitor: Object.assign(new EventEmitter(), { getSystemIdleState: () => "active", getSystemIdleTime: () => 0, isOnBatteryPower: () => false, onBatteryPower: false }),
		powerSaveBlocker: { start: () => 0, stop() {}, isStarted: () => false },
		systemPreferences: Object.assign(new EventEmitter(), { getAccentColor: () => "000000ff", getColor: () => "#000000", isDarkMode: () => true, getMediaAccessStatus: () => "granted", askForMediaAccess: async () => true, getAnimationSettings: () => ({ shouldRenderRichAnimation: true }) }),
		protocol: { handle() {}, unhandle() {}, isProtocolHandled: () => false, registerSchemesAsPrivileged() {}, registerFileProtocol: () => true, registerBufferProtocol: () => true, registerStringProtocol: () => true, registerHttpProtocol: () => true, interceptFileProtocol: () => true, interceptBufferProtocol: () => true, interceptStringProtocol: () => true, interceptHttpProtocol: () => true, uninterceptProtocol: () => true, unregisterProtocol: () => true },
		net: { fetch: (...a) => g.fetch(...a), isOnline: () => true, online: true, request: notAvailable("electron.net.request (use fetch)") },
		safeStorage: { isEncryptionAvailable: () => false, encryptString: notAvailable("safeStorage"), decryptString: notAvailable("safeStorage") },
		crashReporter: { start() {}, addExtraParameter() {}, removeExtraParameter() {}, getParameters: () => ({}) },
		autoUpdater: Object.assign(new EventEmitter(), { setFeedURL() {}, checkForUpdates() {}, quitAndInstall() {} }),
		contentTracing: { startRecording: async () => {}, stopRecording: async () => "" },
		desktopCapturer: { getSources: async () => [] },
		inAppPurchase: {},
		pushNotifications: {},
		utilityProcess: { fork: notAvailable("utilityProcess") },
		MessageChannelMain: class MessageChannelMain {
			constructor() {
				this.port1 = new EventEmitter();
				this.port2 = new EventEmitter();
			}
		},
		ShareMenu: class ShareMenu {
			popup() {}
		},
		TouchBar: class TouchBar {},
		contextBridge: { exposeInMainWorld() {}, exposeInIsolatedWorld() {} },
		ipcRenderer: {
			invoke: (...a) => g.__ipcRenderer?.invoke(...a),
			send: (...a) => g.__ipcRenderer?.send(...a),
			on: (...a) => g.__ipcRenderer?.on(...a),
			once: (...a) => g.__ipcRenderer?.once(...a),
			off: (...a) => g.__ipcRenderer?.off?.(...a),
			removeListener: (...a) => g.__ipcRenderer?.removeListener?.(...a),
			removeAllListeners: (...a) => g.__ipcRenderer?.removeAllListeners?.(...a),
		},
		webFrame: { setZoomFactor() {}, getZoomFactor: () => 1, insertCSS: () => "", executeJavaScript: async () => undefined },
	};
	// A permissive stand-in for core modules we do not emulate, so code that
	// only touches them while loading (undici & co.) still loads.
	const stubCache = new Map();
	const stub = (name) => {
		if (stubCache.has(name)) return stubCache.get(name);
		const fn = function () {};
		const p = new Proxy(fn, {
			get: (t, k) => {
				if (k === "__esModule") return false;
				if (k === "default") return p;
				if (k === Symbol.toPrimitive) return () => `[stub ${name}]`;
				if (typeof k === "symbol") return undefined;
				if (k === "then") return undefined;
				if (k === "prototype") return fn.prototype;
				return stub(`${name}.${k}`);
			},
			apply: () => undefined,
			construct: () => ({}),
		});
		stubCache.set(name, p);
		return p;
	};
	const workerThreads = { isMainThread: true, parentPort: null, workerData: null, threadId: 0, resourceLimits: {}, markAsUntransferable() {}, markAsUncloneable() {}, isMarkedAsUntransferable: () => false, MessageChannel: class MessageChannel {
			constructor() {
				this.port1 = new EventEmitter();
				this.port2 = new EventEmitter();
			}
		}, MessagePort: class MessagePort extends EventEmitter {}, BroadcastChannel: class BroadcastChannel extends EventEmitter {}, Worker: class Worker {
			constructor() {
				throw new Error("Worker threads are not available to plugins");
			}
		}, receiveMessageOnPort: () => undefined, getEnvironmentData: () => undefined, setEnvironmentData() {} };
	// stream/consumers: a stream's (or async iterable's) chunks, read whole.
	const streamConsumers = (() => {
		const chunks = async (source) => {
			const out = [];
			if (typeof source?.getReader === "function") {
				const reader = source.getReader();
				for (;;) {
					const { done, value } = await reader.read();
					if (done) break;
					out.push(value);
				}
			} else for await (const chunk of source) out.push(chunk);
			return out;
		};
		const toBuffer = async (source) => Buffer.concat((await chunks(source)).map((c) => (typeof c === "string" ? Buffer.from(c) : Buffer.from(c.buffer ? new Uint8Array(c.buffer, c.byteOffset, c.byteLength) : c))));
		return {
			buffer: toBuffer,
			text: async (source) => (await toBuffer(source)).toString(),
			json: async (source) => JSON.parse((await toBuffer(source)).toString()),
			arrayBuffer: async (source) => {
				const b = await toBuffer(source);
				return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);
			},
			blob: async (source) => new g.Blob([await toBuffer(source)]),
		};
	})();
	// ---------------------------------------------------------------- dns
	// `lookup` is answered by the host's system resolver, after the same
	// question a connection to that name asks. The `resolve*` family and
	// `reverse` ask a DNS server through the host (plugins have no UDP of
	// their own): the servers a plugin gave `setServers` (each asked as a
	// connection to it), else the system's.
	const dnsMod = (() => {
		const fail = (code, syscall, hostname) => {
			const err = new Error(`${syscall} ${code}${hostname !== undefined ? ` ${hostname}` : ""}`);
			err.code = code;
			err.syscall = syscall;
			if (hostname !== undefined) err.hostname = hostname;
			if (code === "ENOTFOUND") err.errno = -3008;
			return err;
		};
		const badArg = (name, expected, v) => Object.assign(new TypeError(`The "${name}" argument must be ${expected}. Received ${v === null ? "null" : typeof v}`), { code: "ERR_INVALID_ARG_TYPE" });
		let order = "verbatim";
		const lookupOptions = (o) => {
			if (o === undefined || o === null) o = {};
			else if (typeof o === "number") o = { family: o };
			const family = o.family === "IPv4" ? 4 : o.family === "IPv6" ? 6 : (o.family ?? 0);
			if (family !== 0 && family !== 4 && family !== 6) throw Object.assign(new TypeError(`The property 'options.family' must be one of: 0, 4, 6. Received ${family}`), { code: "ERR_INVALID_ARG_VALUE" });
			return { family, all: o.all === true, order: o.order ?? (o.verbatim === false ? "ipv4first" : order) };
		};
		const resolveName = async (hostname, family, syscall = "getaddrinfo") => {
			if (hostname !== undefined && hostname !== null && hostname !== "" && typeof hostname !== "string") throw badArg("hostname", "of type string", hostname);
			if (!hostname) return [{ address: null, family: family === 6 ? 6 : 4 }];
			const literal = net.isIP(hostname);
			let list;
			if (literal !== 0) list = [{ address: hostname, family: literal }];
			else {
				try {
					list = await L.callOpAsync("dns", { plugin: L.pluginFromStack() ?? L.running ?? null, host: hostname });
				} catch (e) {
					const m = /^([A-Z]+): ([\s\S]*)$/.exec(String(e?.message ?? e));
					if (m && m[1] !== "ENOTFOUND") throw Object.assign(new Error(`${syscall} ${m[1]} ${hostname}: ${m[2]}`), { code: m[1], syscall, hostname });
					throw fail("ENOTFOUND", syscall, hostname);
				}
			}
			if (family !== 0) list = list.filter((a) => a.family === family);
			if (list.length === 0) throw fail("ENOTFOUND", syscall, hostname);
			return list;
		};
		const sortByOrder = (list, ord) => (ord === "ipv4first" ? [...list.filter((a) => a.family === 4), ...list.filter((a) => a.family === 6)] : ord === "ipv6first" ? [...list.filter((a) => a.family === 6), ...list.filter((a) => a.family === 4)] : list);
		const lookupP = async (hostname, options) => {
			const o = lookupOptions(options);
			const list = sortByOrder(await resolveName(hostname, o.family), o.order);
			return o.all ? list : list[0];
		};
		const lookup = (hostname, options, callback) => {
			if (typeof options === "function") [callback, options] = [options, undefined];
			if (typeof callback !== "function") throw Object.assign(new TypeError(`The "callback" argument must be of type function. Received ${typeof callback}`), { code: "ERR_INVALID_ARG_TYPE" });
			const all = lookupOptions(options).all;
			lookupP(hostname, options).then(
				(r) => (all ? callback(null, r) : callback(null, r.address, r.family)),
				(e) => callback(e),
			);
			return {};
		};
		// Each resolver (the module's own, `new Resolver()`) has its own servers.
		const makeMethods = (st) => {
			// One DNS question; the answer is the records as the host read them.
			const ask = async (hostname, type, syscall, about) => {
				if (typeof hostname !== "string") throw badArg("name", "of type string", hostname);
				try {
					return await L.callOpAsync("dns.query", { plugin: L.pluginFromStack() ?? L.running ?? null, name: hostname, host: about, type, servers: st.servers });
				} catch (e) {
					const m = /^([A-Z]+): ([\s\S]*)$/.exec(String(e?.message ?? e));
					if (m && m[1] === "EACCES") throw Object.assign(new Error(`${syscall} EACCES ${hostname}: ${m[2]}`), { code: "EACCES", syscall, hostname });
					throw fail(m ? m[1] : "ESERVFAIL", syscall, hostname);
				}
			};
			const ofType = (list, t) => list.filter((r) => r.type === t);
			const addresses = async (hostname, type, options, syscall) => {
				if (net.isIP(hostname) !== 0) return aRecords(hostname, type === "A" ? 4 : 6, options, syscall);
				return ofType(await ask(hostname, type, syscall), type).map((r) => (options?.ttl ? { address: r.data.address, ttl: r.ttl } : r.data.address));
			};
			// A literal answers as itself; a name is asked of the DNS servers.
			const aRecords = async (hostname, family, options, syscall) => {
				const list = await resolveName(hostname, family, syscall);
				return list.map((a) => (options?.ttl ? { address: a.address, ttl: 0 } : a.address));
			};
			const values = (type, syscall) => async (hostname) => ofType(await ask(hostname, type, syscall), type).map((r) => r.data.value);
			const plain = (type, syscall) => async (hostname) => ofType(await ask(hostname, type, syscall), type).map((r) => r.data);
			// `resolveAny` keeps each record's type, as Node's does.
			const anyRecord = (r) => {
				const d = r.data;
				switch (r.type) {
					case "A":
					case "AAAA":
						return { type: r.type, address: d.address, ttl: r.ttl };
					case "NS":
					case "CNAME":
					case "PTR":
						return { type: r.type, value: d.value };
					case "TXT":
						return { type: "TXT", entries: d.entries };
					default:
						return { type: r.type, ...d };
				}
			};
			const byType = {
				A: (h, o) => addresses(h, "A", o, "queryA"),
				AAAA: (h, o) => addresses(h, "AAAA", o, "queryAaaa"),
				MX: plain("MX", "queryMx"),
				TXT: async (h) => ofType(await ask(h, "TXT", "queryTxt"), "TXT").map((r) => r.data.entries),
				SRV: plain("SRV", "querySrv"),
				NS: values("NS", "queryNs"),
				CNAME: values("CNAME", "queryCname"),
				PTR: values("PTR", "queryPtr"),
				SOA: async (h) => {
					const soa = ofType(await ask(h, "SOA", "querySoa"), "SOA")[0];
					if (!soa) throw fail("ENODATA", "querySoa", h);
					return soa.data;
				},
				NAPTR: plain("NAPTR", "queryNaptr"),
				CAA: plain("CAA", "queryCaa"),
				TLSA: async (h) => ofType(await ask(h, "TLSA", "queryTlsa"), "TLSA").map((r) => ({ ...r.data, data: Uint8Array.from(r.data.data.match(/../g) ?? [], (x) => parseInt(x, 16)).buffer })),
				ANY: async (h) => (await ask(h, "ANY", "queryAny")).map(anyRecord),
			};
			const methods = {
				lookup: lookupP,
				resolve4: byType.A,
				resolve6: byType.AAAA,
				resolve: (h, type = "A", o) => (byType[type] ? byType[type](h, o) : Promise.reject(Object.assign(new TypeError(`The argument 'rrtype' is invalid. Received '${type}'`), { code: "ERR_INVALID_ARG_VALUE" }))),
				resolveAny: byType.ANY,
				resolveCname: byType.CNAME,
				resolveCaa: byType.CAA,
				resolveMx: byType.MX,
				resolveNaptr: byType.NAPTR,
				resolveNs: byType.NS,
				resolvePtr: byType.PTR,
				resolveSoa: byType.SOA,
				resolveSrv: byType.SRV,
				resolveTxt: byType.TXT,
				resolveTlsa: byType.TLSA,
				reverse: async (ip) => {
					if (net.isIP(ip) === 0) throw Object.assign(new TypeError(`The argument 'ip' is invalid. Received '${ip}'`), { code: "ERR_INVALID_ARG_VALUE" });
					try {
						return ofType(await L.callOpAsync("dns.query", { plugin: L.pluginFromStack() ?? L.running ?? null, name: ip, host: ip, reverse: true, type: "PTR", servers: st.servers }), "PTR").map((r) => r.data.value);
					} catch (e) {
						const m = /^([A-Z]+): /.exec(String(e?.message ?? e));
						throw fail(m ? m[1] : "ESERVFAIL", "getHostByAddr", ip);
					}
				},
				lookupService: async (address, port) => {
					if (net.isIP(address) === 0) throw Object.assign(new TypeError(`The argument 'address' is invalid. Received '${address}'`), { code: "ERR_INVALID_ARG_VALUE" });
					throw fail("ENOTIMP", "getnameinfo", address);
				},
			};
			return methods;
		};
		let systemServers;
		const checkServers = (list) => {
			if (!Array.isArray(list)) throw badArg("servers", "an instance of Array", list);
			return list.map((x) => {
				const text = String(x);
				const bare = text.replace(/^\[(.*)\](?::\d+)?$/, "$1").replace(/^(\d+\.\d+\.\d+\.\d+):\d+$/, "$1");
				if (net.isIP(bare) === 0) throw Object.assign(new TypeError(`Invalid IP address: ${text}`), { code: "ERR_INVALID_IP_ADDRESS" });
				return text;
			});
		};
		const makeCommon = (st) => ({
			getServers: () => (st.servers.length > 0 ? [...st.servers] : [...(systemServers ??= callOp("dns.servers", null) ?? [])]),
			setServers(list) {
				st.servers = checkServers(list);
			},
			setLocalAddress() {},
			cancel() {},
		});
		const state = { servers: [] };
		const methods = makeMethods(state);
		const common = makeCommon(state);
		const callbackStyle = (fn) => (...args) => {
			const cb = args.pop();
			if (typeof cb !== "function") throw Object.assign(new TypeError(`The "callback" argument must be of type function. Received ${typeof cb}`), { code: "ERR_INVALID_ARG_TYPE" });
			fn(...args).then((r) => cb(null, r), (e) => cb(e));
			return {};
		};
		const promises = { ...methods, ...common };
		delete promises.cancel;
		class Resolver {
			constructor() {
				const st = { servers: [] };
				const own = makeMethods(st);
				for (const k of Object.keys(own)) if (k !== "lookup" && k !== "lookupService") this[k] = callbackStyle(own[k]);
				Object.assign(this, makeCommon(st));
			}
		}
		class PromisesResolver {
			constructor() {
				const st = { servers: [] };
				const own = makeMethods(st);
				for (const k of Object.keys(own)) if (k !== "lookup" && k !== "lookupService") this[k] = own[k];
				Object.assign(this, makeCommon(st));
			}
		}
		promises.Resolver = PromisesResolver;
		const mod = {
			lookup,
			lookupService: callbackStyle(methods.lookupService),
			Resolver,
			getServers: common.getServers,
			setServers: common.setServers,
			setDefaultResultOrder(o) {
				if (o !== "verbatim" && o !== "ipv4first" && o !== "ipv6first") throw Object.assign(new TypeError(`The argument 'order' must be one of: 'verbatim', 'ipv4first', 'ipv6first'. Received '${o}'`), { code: "ERR_INVALID_ARG_VALUE" });
				order = o;
			},
			getDefaultResultOrder: () => order,
			promises,
			ADDRCONFIG: 1024,
			V4MAPPED: 2048,
			ALL: 256,
			NODATA: "ENODATA", FORMERR: "EFORMERR", SERVFAIL: "ESERVFAIL", NOTFOUND: "ENOTFOUND", NOTIMP: "ENOTIMP", REFUSED: "EREFUSED", BADQUERY: "EBADQUERY", BADNAME: "EBADNAME", BADFAMILY: "EBADFAMILY", BADRESP: "EBADRESP", CONNREFUSED: "ECONNREFUSED", TIMEOUT: "ETIMEOUT", EOF: "EOF", FILE: "EFILE", NOMEM: "ENOMEM", DESTRUCTION: "EDESTRUCTION", BADSTR: "EBADSTR", BADFLAGS: "EBADFLAGS", NONAME: "ENONAME", BADHINTS: "EBADHINTS", NOTINITIALIZED: "ENOTINITIALIZED", LOADIPHLPAPI: "ELOADIPHLPAPI", ADDRGETNETWORKPARAMS: "EADDRGETNETWORKPARAMS", CANCELLED: "ECANCELLED",
		};
		for (const k of Object.keys(methods)) if (k !== "lookup" && k !== "lookupService") mod[k] = callbackStyle(methods[k]);
		return mod;
	})();

	// ---------------------------------------------------------------- v8
	// serialize/deserialize keep what structured clone keeps (undefined, NaN,
	// BigInt, Date, RegExp, Map, Set, typed arrays, Error, shared and circular
	// references). The bytes are Tidalfast's own, not V8's wire format, so
	// they read back here and nowhere else.
	const v8Mod = (() => {
		const MAGIC = "TFv8\u0001";
		const TYPED = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array };
		const toTree = (value) => {
			const seen = new Map();
			const walk = (v) => {
				switch (typeof v) {
					case "undefined":
						return { t: "u" };
					case "bigint":
						return { t: "b", v: v.toString() };
					case "number":
						return Number.isFinite(v) && !Object.is(v, -0) ? v : { t: "n", v: Object.is(v, -0) ? "-0" : String(v) };
					case "string":
					case "boolean":
						return v;
					case "symbol":
					case "function":
						throw Object.assign(new Error(`${typeof v === "symbol" ? "Symbol()" : String(v)} could not be cloned.`), { name: "DataCloneError", code: 25 });
				}
				if (v === null) return null;
				if (seen.has(v)) return { t: "r", i: seen.get(v) };
				const id = seen.size;
				seen.set(v, id);
				if (v instanceof Date) return { t: "d", i: id, v: v.getTime() };
				if (v instanceof RegExp) return { t: "x", i: id, s: v.source, f: v.flags };
				if (v instanceof Map) return { t: "m", i: id, e: [...v].map(([k, x]) => [walk(k), walk(x)]) };
				if (v instanceof Set) return { t: "s", i: id, e: [...v].map(walk) };
				if (v instanceof Error) return { t: "e", i: id, n: v.name, m: v.message, st: v.stack, c: v.cause === undefined ? undefined : walk(v.cause) };
				if (v instanceof g.Blob) return { t: "f", i: id, v: Buffer.from(L.blobBytes(v)).toString("base64"), ty: v.type, n: v.name, lm: v.lastModified };
				if (v instanceof ArrayBuffer) return { t: "ab", i: id, v: Buffer.from(v).toString("base64") };
				if (ArrayBuffer.isView(v)) {
					const bytes = Buffer.from(v.buffer, v.byteOffset, v.byteLength);
					return { t: "tv", i: id, k: v instanceof DataView ? "DataView" : Buffer.isBuffer(v) ? "Buffer" : v.constructor.name, v: bytes.toString("base64") };
				}
				if (Array.isArray(v)) {
					const items = [];
					for (let k = 0; k < v.length; k++) items.push(k in v ? walk(v[k]) : { t: "h" });
					return { t: "a", i: id, e: items, x: Object.keys(v).filter((k) => !/^\d+$/.test(k)).map((k) => [k, walk(v[k])]) };
				}
				if (v instanceof Boolean || v instanceof Number || v instanceof String) return { t: "w", i: id, k: v.constructor.name, v: v.valueOf() };
				return { t: "o", i: id, e: Object.keys(v).map((k) => [k, walk(v[k])]) };
			};
			return walk(value);
		};
		const fromTree = (tree) => {
			const table = [];
			const walk = (n) => {
				if (n === null || typeof n !== "object") return n;
				const reg = (o) => ((table[n.i] = o), o);
				switch (n.t) {
					case "u":
						return undefined;
					case "b":
						return BigInt(n.v);
					case "n":
						return n.v === "-0" ? -0 : Number(n.v);
					case "r":
						return table[n.i];
					case "d":
						return reg(new Date(n.v));
					case "x":
						return reg(new RegExp(n.s, n.f));
					case "m": {
						const m = reg(new Map());
						for (const [k, x] of n.e) m.set(walk(k), walk(x));
						return m;
					}
					case "s": {
						const s = reg(new Set());
						for (const x of n.e) s.add(walk(x));
						return s;
					}
					case "e": {
						const E = { EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError }[n.n] ?? Error;
						const e = reg(new E(n.m));
						if (n.n !== e.name) e.name = n.n;
						if (n.st !== undefined) e.stack = n.st;
						if (n.c !== undefined) e.cause = walk(n.c);
						return e;
					}
					case "f": {
						const bytes = Buffer.from(n.v, "base64");
						return reg(n.n === undefined ? new g.Blob([bytes], { type: n.ty }) : new g.File([bytes], n.n, { type: n.ty, lastModified: n.lm }));
					}
					case "ab": {
						const b = Buffer.from(n.v, "base64");
						return reg(b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength));
					}
					case "tv": {
						const b = Buffer.from(n.v, "base64");
						const ab = b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);
						if (n.k === "Buffer") return reg(Buffer.from(ab));
						if (n.k === "DataView") return reg(new DataView(ab));
						return reg(new TYPED[n.k](ab));
					}
					case "a": {
						const a = reg(new Array(n.e.length));
						n.e.forEach((x, k) => {
							if (!(x && x.t === "h")) a[k] = walk(x);
						});
						for (const [k, x] of n.x) a[k] = walk(x);
						return a;
					}
					case "w":
						return reg(Object(n.v));
					case "o": {
						const o = reg({});
						for (const [k, x] of n.e) o[k] = walk(x);
						return o;
					}
				}
				return undefined;
			};
			return walk(tree);
		};
		const encode = (value) => Buffer.from(MAGIC + JSON.stringify(toTree(value)));
		const decode = (buf) => {
			const text = Buffer.from(buf.buffer ? new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength) : buf).toString();
			if (!text.startsWith(MAGIC)) throw new Error("Unable to deserialize cloned data due to invalid or unsupported version.");
			return fromTree(JSON.parse(text.slice(MAGIC.length)));
		};
		// The same walk keeps values in plugin stores (the IndexedDB facade).
		L.clone = { toTree, fromTree };
		const limit = Number(callOp("heap.limit", null)) || 0;
		// QuickJS's own accounting of the plugins' heap, read when asked.
		const stats = () => {
			const m = callOp("heap.stats", null) || {};
			const used = Number(m.usedSize) || 0;
			const total = Number(m.mallocSize) || used;
			return { total_heap_size: total, total_heap_size_executable: 0, total_physical_size: total, total_available_size: Math.max(0, limit - total), used_heap_size: used, heap_size_limit: limit, malloced_memory: total, peak_malloced_memory: total, does_zap_garbage: 0, number_of_native_contexts: 1, number_of_detached_contexts: 0, total_global_handles_size: 0, used_global_handles_size: 0, external_memory: 0 };
		};
		const refused = (what) => () => {
			throw new Error(`v8.${what} is not available to plugins in Tidalfast (it would hand over the whole process)`);
		};
		class Serializer {
			constructor() {
				this._v = undefined;
			}
			writeHeader() {}
			writeValue(v) {
				this._v = v;
				return true;
			}
			releaseBuffer() {
				return encode(this._v);
			}
		}
		class Deserializer {
			constructor(buffer) {
				this._b = buffer;
			}
			readHeader() {
				return true;
			}
			readValue() {
				return decode(this._b);
			}
			getWireFormatVersion() {
				return 15;
			}
		}
		return {
			serialize: encode,
			deserialize: decode,
			Serializer,
			Deserializer,
			DefaultSerializer: Serializer,
			DefaultDeserializer: Deserializer,
			getHeapStatistics: stats,
			getHeapSpaceStatistics: () => {
				const s = stats();
				return [{ space_name: "quickjs_heap", space_size: s.total_heap_size, space_used_size: s.used_heap_size, space_available_size: s.total_available_size, physical_space_size: s.total_physical_size }];
			},
			getHeapCodeStatistics: () => ({ code_and_metadata_size: 0, bytecode_and_metadata_size: Number((callOp("heap.stats", null) || {}).codeSize) || 0, external_script_source_size: 0, cpu_profiler_metadata_size: 0 }),
			cachedDataVersionTag: () => 0,
			setFlagsFromString() {},
			setHeapSnapshotNearHeapLimit() {},
			isStringOneByteRepresentation: (s) => !/[^\u0000-ÿ]/.test(String(s)),
			getHeapSnapshot: refused("getHeapSnapshot"),
			writeHeapSnapshot: refused("writeHeapSnapshot"),
			takeCoverage() {},
			stopCoverage() {},
			startupSnapshot: { isBuildingSnapshot: () => false },
			promiseHooks: { onInit: () => () => {}, onSettled: () => () => {}, onBefore: () => () => {}, onAfter: () => () => {}, createHook: () => () => {} },
		};
	})();

	const streamWeb = Object.fromEntries(["ReadableStream", "ReadableStreamDefaultReader", "ReadableStreamBYOBReader", "ReadableStreamBYOBRequest", "ReadableByteStreamController", "ReadableStreamDefaultController", "TransformStream", "TransformStreamDefaultController", "WritableStream", "WritableStreamDefaultWriter", "WritableStreamDefaultController", "ByteLengthQueuingStrategy", "CountQueuingStrategy", "TextEncoderStream", "TextDecoderStream", "CompressionStream", "DecompressionStream"].filter((k) => k in g).map((k) => [k, g[k]]));
	const core = {
		events: EventEmitter,
		buffer: N.buffer,
		util,
		"util/types": util.types,
		path,
		"path/posix": path.posix,
		"path/win32": path.win32,
		process,
		timers: N.timers,
		"timers/promises": N.timers.promises,
		stream,
		"stream/promises": stream.promises,
		"stream/web": streamWeb,
		"stream/consumers": streamConsumers,
		// Debugging the process: not offered (Luna's DevTools' native side
		// reaches it; a plugin has no process to debug here).
		inspector: { Session: class Session { constructor() { throw new Error("inspector is not available to plugins in Tidalfast"); } }, open: notAvailable("inspector.open"), close() {}, url: () => undefined, waitForDebugger: notAvailable("inspector.waitForDebugger"), console: g.console },
		net,
		os,
		crypto: N.crypto,
		url,
		string_decoder: { StringDecoder: N.StringDecoder },
		assert,
		"assert/strict": assert.strict,
		querystring: N.querystring,
		diagnostics_channel: diagnosticsChannel,
		async_hooks: asyncHooks,
		perf_hooks: { performance: g.performance, PerformanceObserver: g.PerformanceObserver, monitorEventLoopDelay: () => ({ enable() {}, disable() {}, percentile: () => 0 }), constants: {} },
		worker_threads: workerThreads,
		console: g.console,
		http,
		https: N.https,
		http2: { connect: notAvailable("http2.connect"), constants: {} },
		tls: { connect: notAvailable("tls.connect"), createSecureContext: () => ({}), DEFAULT_MIN_VERSION: "TLSv1.2", DEFAULT_MAX_VERSION: "TLSv1.3", rootCertificates: [], TLSSocket: class TLSSocket extends net.Socket {}, checkServerIdentity: () => undefined, getCiphers: () => [] },
		dns: dnsMod,
		"dns/promises": dnsMod.promises,
		zlib: N.zlib,
		dgram,
		child_process: childProcess,
		cluster: { isPrimary: true, isMaster: true },
		tty: { isatty: () => false, ReadStream: class ReadStream {}, WriteStream: class WriteStream {} },
		punycode: N.punycode,
		constants: { ...os.constants.errno, ...os.constants.priority, ...os.constants.signals },
		domain: { create: () => ({ run: (fn) => fn(), on() {} }) },
		vm: { runInNewContext: notAvailable("vm"), Script: class Script {
				constructor() {
					throw new Error("vm is not available to plugins");
				}
			}, isContext: () => false },
		v8: v8Mod,
		readline: N.readline,
		"readline/promises": N.readline.promises,
		sys: util,
		electron,
	};
	for (const k of Object.keys(core)) if (core[k] && typeof core[k] === "object" && !("default" in core[k])) Object.defineProperty(core[k], "default", { value: core[k], enumerable: false, configurable: true });
	const warned = new Set();
	const makeRequire = (plugin, nativeExports) => {
		const fsInst = makeFs(plugin);
		const mods = { ...core, fs: fsInst, "fs/promises": fsInst.promises };
		function Module(id = "") {
			Object.assign(this, { id, path: path.dirname(id), exports: {}, filename: null, loaded: false, children: [] });
		}
		Module.prototype.require = (name) => req(name);
		Object.assign(Module, { Module, createRequire: () => req, builtinModules: [...Object.keys(mods).filter((n) => n !== "electron"), "module"].sort(), isBuiltin: (n) => Object.prototype.hasOwnProperty.call(mods, String(n).replace(/^node:/, "")), globalPaths: [], _cache: {}, _load: (name) => req(name) });
		Object.defineProperty(mods, "module", { value: Module, enumerable: false });
		const req = (name) => {
			name = String(name);
			const bare = name.startsWith("node:") ? name.slice(5) : name;
			if (Object.prototype.hasOwnProperty.call(mods, bare)) return mods[bare];
			if (nativeExports && Object.prototype.hasOwnProperty.call(nativeExports, name)) return nativeExports[name];
			if (/(^|[\\/])original\.asar([\\/]|$)/.test(name)) {
				// TIDAL's own desktop code (its Electron main process): not
				// part of Tidalfast, and never read from a TIDAL install.
				const what = name.replace(/^.*original\.asar[\\/]?/, "") || "original.asar";
				throw Object.assign(new Error(`${what} is part of TIDAL's desktop app (original.asar), which Tidalfast does not include; features built on it (TIDAL Connect receiving) are not available`), { code: "MODULE_NOT_FOUND" });
			}
			if (/\.node$/i.test(name)) throw L.node.nativeAddonError(plugin, name);
			if (name.startsWith("node:")) {
				if (!warned.has(name)) {
					warned.add(name);
					console.warn(`[Luna] ${plugin}: Node module ${name} is not emulated; using a stand-in`);
				}
				return stub(name);
			}
			throw Object.assign(new Error(`Cannot find module '${name}'`), { code: "MODULE_NOT_FOUND" });
		};
		req.resolve = (n) => n;
		req.cache = {};
		req.main = undefined;
		return req;
	};
	// Some plugins ship their `.native` code as an ES module (esbuild
	// `format: "esm"`), which Luna imports in Node. The top-level
	// import/export statements esbuild emits are rewritten into CommonJS so
	// the code runs in the same wrapper; exports become getters, so bindings
	// stay live.
	const STMT = "(?<=^|[;\\n}])()(\\s*)";
	const SPEC = "(\"(?:[^\"\\\\\\n]|\\\\.)*\"|'(?:[^'\\\\\\n]|\\\\.)*')";
	const ESM_RE = new RegExp(STMT + "(import\\s*[\\w$*{\"']|export\\s*(\\{|\\*|default\\b|(async\\s+)?function\\b|class\\b|const\\b|let\\b|var\\b))");
	const unq = (s) => s.trim().replace(/^["']|["']$/g, "");
	const splitList = (list) =>
		list
			.split(",")
			.map((x) => x.trim())
			.filter(Boolean)
			.map((x) => {
				const [a, b] = x.split(/\s+as\s+/);
				return [unq(a), (b ?? a).trim()];
			});
	const esmToCjs = (code) => {
		let n = 0;
		const out = [];
		code = code.replace(new RegExp(STMT + "import\\s*([^;\"'()]*?)\\s*from\\s*" + SPEC + "\\s*;?", "g"), (_, pre, ws, clause, spec) => {
			const m = `__esm${n++}`;
			let s = `${pre}${ws}var ${m}=require(${spec});`;
			clause = clause.trim();
			const named = clause.match(/\{([^}]*)\}/);
			const rest = clause.replace(/\{[^}]*\}/, "").replace(/,/g, " ").trim();
			const ns = rest.match(/\*\s*as\s+([\w$]+)/);
			const def = rest.replace(/\*\s*as\s+[\w$]+/, "").trim();
			if (def) s += `var ${def}=__esmDefault(${m});`;
			if (ns) s += `var ${ns[1]}=${m};`;
			if (named) {
				const binds = splitList(named[1]).map(([k, v]) => `${JSON.stringify(k)}:${v}`);
				if (binds.length) s += `var {${binds.join(",")}}=__esmNamed(${m});`;
			}
			return s;
		});
		code = code.replace(new RegExp(STMT + "import\\s*" + SPEC + "\\s*;?", "g"), (_, pre, ws, spec) => `${pre}${ws}require(${spec});`);
		code = code.replace(new RegExp(STMT + "export\\s*\\{([^}]*)\\}\\s*from\\s*" + SPEC + "\\s*;?", "g"), (_, pre, ws, list, spec) => {
			const m = `__esm${n++}`;
			for (const [k, v] of splitList(list)) out.push([unq(v), `__esmNamed(${m})[${JSON.stringify(k)}]`]);
			return `${pre}${ws}var ${m}=require(${spec});`;
		});
		code = code.replace(new RegExp(STMT + "export\\s*\\*\\s*from\\s*" + SPEC + "\\s*;?", "g"), (_, pre, ws, spec) => `${pre}${ws}Object.assign(module.exports,require(${spec}));`);
		code = code.replace(new RegExp(STMT + "export\\s*\\{([^}]*)\\}\\s*;?", "g"), (_, pre, ws, list) => {
			for (const [k, v] of splitList(list)) out.push([unq(v), k]);
			return `${pre}${ws}`;
		});
		code = code.replace(new RegExp(STMT + "export\\s+default\\s+", "g"), (_, pre, ws) => `${pre}${ws}module.exports.default=`);
		code = code.replace(new RegExp(STMT + "export\\s+((?:async\\s+)?function\\*?\\s*([\\w$]+)|class\\s+([\\w$]+)|(?:const|let|var)\\s+([\\w$]+))", "g"), (_, pre, ws, decl, f, c, v) => {
			const name = f ?? c ?? v;
			out.push([name, name]);
			return `${pre}${ws}${decl}`;
		});
		code = code.replace(/\bimport\.meta\.url\b/g, "__importMetaUrl").replace(/\bimport\.meta\b/g, "({url:__importMetaUrl})");
		const getters = out.map(([k, v]) => `${JSON.stringify(k)}:{get:()=>${v},enumerable:true,configurable:true}`).join(",");
		return `Object.defineProperty(module.exports,"__esModule",{value:true});Object.defineProperties(module.exports,{${getters}});\n${code}`;
	};
	const esmDefault = (m) => (m && m.__esModule ? m.default : m && m.default !== undefined ? m.default : m);
	const esmNamed = (m) => ((m && typeof m === "object") || typeof m === "function" ? m : {});
	L.node.esm = { esmDefault, esmNamed };
	L.node.isEsm = (code) => ESM_RE.test(code);
	L.node.esmToCjs = esmToCjs;
	L.node.loadNative = (plugin, fileName, code, nativeExports) => {
		callOp("plugin.native", { plugin });
		const esm = L.node.isEsm(code);
		if (esm) code = esmToCjs(code);
		const wrapper = N.inScope(
			`${esm ? "async " : ""}function (exports, require, module, __filename, __dirname, luna, process, Buffer, global, __esmDefault, __esmNamed, __importMetaUrl) {${code}\n}`,
			`native:${encodeURIComponent(plugin)}@${fileName}`,
		);
		const module = { exports: {}, id: fileName, filename: fileName, loaded: false, children: [], paths: [] };
		const lunaNative = { modules: nativeExports, tidalWindow: L.node.tidalWindow, sendToRender: (ch, ...a) => L.lunaIpc(ch, JSON.stringify(a)), ...nativeExports["@luna/lib.native"] };
		for (const k of ["core", "lib", "ui", "native", "dev"]) {
			if (!(k in lunaNative)) Object.defineProperty(lunaNative, k, { get: () => g.luna?.[k], enumerable: true, configurable: true });
		}
		const prevGlobalLuna = g.luna;
		if (g.luna && typeof g.luna === "object" && typeof g.luna.sendToRender !== "function") {
			Object.defineProperty(g.luna, "sendToRender", { value: lunaNative.sendToRender, configurable: true, writable: true });
		}
		const ret = wrapper.call(module.exports, module.exports, makeRequire(plugin, nativeExports), module, fileName, plugin, lunaNative, process, Buffer, g, esmDefault, esmNamed, `file:///luna/${fileName}`);
		const done = () => {
			module.loaded = true;
			return module.exports;
		};
		return esm ? Promise.resolve(ret).then(done) : done();
	};
	L.node.core = core;
	L.node.makeRequire = makeRequire;
})();
