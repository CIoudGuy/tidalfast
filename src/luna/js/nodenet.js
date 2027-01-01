// Node's `net` for plugins' native code: sockets over the `net.*` ops
// (src/luna/net.rs), and servers that only programs on this computer reach.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const { Buffer, EventEmitter, nextTick } = N;
	const { Duplex } = N.stream;
	const { callOp } = L;
	const err = N.error;

	const { setOwner } = L;
	const ownerOf = (o) => L.ownerOf(o) ?? null;
	Object.assign(N, { setOwner, ownerOf });

	// The open sockets and servers, by the handle of the host.
	const sockets = new L.Lasting((s) => s.destroy?.());
	N.sockets = sockets;

	const SAYS = { ENOTFOUND: "" };
	// "connect ECONNREFUSED 127.0.0.1 80": what the host says of a socket.
	const problem = (text) => {
		const [syscall, code, address, port] = String(text).split(" ");
		if (!/^E[A-Z0-9]+$/.test(code ?? "")) return Object.assign(new Error(String(text)), { code: "EIO" });
		const where = address === undefined ? "" : port === undefined ? ` ${address}` : ` ${address}:${port}`;
		const e = new Error(`${syscall} ${code}${code in SAYS ? ` ${address}` : where}`);
		Object.assign(e, { errno: N.errno[code] ?? -1, code, syscall });
		if (syscall === "getaddrinfo") e.hostname = address;
		else if (address !== undefined) {
			e.address = address;
			if (port !== undefined) e.port = Number(port);
		}
		return e;
	};
	const portOf = (port) => {
		const n = typeof port === "string" && port.trim() === "" ? Number.NaN : Number(port);
		if (!Number.isInteger(n) || n < 0 || n > 65535) throw err(RangeError, "ERR_SOCKET_BAD_PORT", `options.port should be >= 0 and < 65536. Received ${N.inspect(port)}.`);
		return n;
	};
	// How much may be on its way to or from the host before it waits.
	const WINDOW = 512 * 1024;

	function Socket(opts) {
		if (!(this instanceof Socket)) return new Socket(opts);
		opts = typeof opts === "number" ? { fd: opts } : { ...opts };
		setOwner(this, L.pluginFromStack() ?? L.running ?? null);
		this.connecting = false;
		this._hadError = false;
		this._host = null;
		this.handle = undefined;
		this.timeout = 0;
		this.server = null;
		this.bytesRead = 0;
		this._sent = 0;
		this._unread = 0;
		this._unsaid = 0;
		Duplex.call(this, { allowHalfOpen: !!opts.allowHalfOpen, highWaterMark: opts.highWaterMark, readable: opts.readable, writable: opts.writable, signal: opts.signal, emitClose: false, autoDestroy: true, decodeStrings: false });
		for (const k of ["_idle", "_unread", "_unsaid", "_sent"]) Object.defineProperty(this, k, { value: this[k], writable: true, enumerable: false, configurable: true });
		this.on("end", () => {
			if (!this.allowHalfOpen) this.write = writeAfterEnd;
		});
	}
	Object.setPrototypeOf(Socket.prototype, Duplex.prototype);
	Object.setPrototypeOf(Socket, Duplex);
	function writeAfterEnd(_chunk, encoding, cb) {
		if (typeof encoding === "function") cb = encoding;
		const e = Object.assign(new Error("This socket has been ended by the other party"), { code: "EPIPE" });
		if (typeof cb === "function") nextTick(cb, e);
		this.destroy(e);
		return false;
	}
	const S = Socket.prototype;
	const open = (s) => s.handle !== undefined;
	const onto = (s, name, extra) => callOp(name, { handle: s.handle, plugin: ownerOf(s), ...extra });
	Object.assign(S, {
		connect(...args) {
			const cb = typeof args.at(-1) === "function" ? args.pop() : undefined;
			let [first, host] = args;
			if (Array.isArray(first)) [first, host] = first;
			let opts;
			if (first !== null && typeof first === "object") opts = first;
			else if (typeof first === "string" && !/^\s*\d+\s*$/.test(first)) opts = { path: first };
			else opts = { port: first, host };
			if (opts.path === undefined && opts.port === undefined) throw err(TypeError, "ERR_MISSING_ARGS", 'The "options" or "port" or "path" argument must be specified');
			if (opts.path === undefined || opts.path === null) opts = { ...opts, port: portOf(opts.port) };
			// The same socket once more, after it closed.
			if (this.destroyed) {
				this._undestroy();
				this.handle = undefined;
				delete this.write;
			}
			if (cb) this.once("connect", cb);
			this.connecting = true;
			this._alive();
			const start = () => {
				this.handle = callOp("net.connect", { plugin: ownerOf(this), path: opts.path ?? null, host: opts.host ?? null, port: opts.port ?? null });
				sockets.set(this.handle, this);
				if (opts.path) this._pipe = String(opts.path);
				else this._host = opts.host ?? "localhost";
			};
			const failed = (e) => {
				this.connecting = false;
				const code = /^(E[A-Z]+):/.exec(e?.message)?.[1];
				this.destroy(code ? Object.assign(e, { code, errno: N.errno[code] ?? -1, syscall: "connect", address: opts.path ?? opts.host ?? "localhost", ...(opts.path ? {} : { port: opts.port }) }) : e);
			};
			try {
				start();
			} catch (e) {
				// Another program's pipe or socket: the user is asked first,
				// and the connect goes ahead once they allowed it.
				if (String(e?.message ?? "").startsWith("EASK") && opts.path)
					L.permit({ plugin: ownerOf(this), kind: "pipe", path: String(opts.path) }).then(() => {
						if (this.connecting && !this.destroyed) start();
					}).catch(failed);
				else nextTick(failed, e);
			}
			return this;
		},
		// Something happened: the idle time starts anew.
		_alive() {
			if (this._idle !== undefined) L.clearInternal(this._idle);
			this._idle = undefined;
			if (this.timeout > 0 && !this.destroyed)
				this._idle = L.internalTimeout(() => {
					this._idle = undefined;
					L.runAs(ownerOf(this) ?? undefined, () => this.emit("timeout"));
				}, this.timeout);
		},
		_event(kind, data) {
			if (this.destroyed && kind !== "close") return;
			switch (kind) {
				case "connect": {
					const [ip, port, localIp, localPort] = String(data ?? "").split(" ");
					this.connecting = false;
					if (ip) this._between(ip, port, localIp, localPort);
					this._alive();
					this.emit("connect");
					this.emit("ready");
					break;
				}
				case "data": {
					const chunk = Buffer.from(L.b64dec(data));
					this.bytesRead += chunk.length;
					this._unread += chunk.length;
					this._alive();
					if (this.push(chunk)) this._more();
					break;
				}
				case "end":
					this.push(null);
					this.read(0);
					break;
				case "wrote": {
					const cb = this._wrote;
					this._wrote = undefined;
					this._alive();
					cb?.();
					break;
				}
				case "error": {
					const e = problem(data);
					if (this._pipe !== undefined && e.syscall === "connect") {
						e.address = this._pipe;
						e.message = `connect ${e.code} ${this._pipe}`;
					}
					this.destroy(e);
					break;
				}
				case "close": {
					sockets.delete(this.handle);
					this.handle = undefined;
					if (this.destroyed) break;
					// Closed from the other side, with both halves.
					if (!this._readableState.ended) {
						this.push(null);
						this.read(0);
					}
				}
			}
		},
		_between(ip, port, localIp, localPort) {
			const family = (a) => (a === undefined ? undefined : a.includes(":") ? "IPv6" : "IPv4");
			Object.assign(this, { remoteAddress: ip, remotePort: Number(port), remoteFamily: family(ip), localAddress: localIp, localPort: Number(localPort), localFamily: family(localIp) });
		},
		// What came in was taken: the host may go on reading.
		_more() {
			if (this._unread < WINDOW || !open(this)) return;
			const bytes = this._unread;
			this._unread = 0;
			onto(this, "net.more", { bytes });
		},
		_read() {
			if (this.connecting) this.once("connect", () => this._read());
			else this._more();
		},
		_write(chunk, encoding, cb) {
			if (this.connecting) {
				const go = () => {
					this.off("close", gone);
					this._write(chunk, encoding, cb);
				};
				const gone = () => {
					this.off("connect", go);
					cb(err(Error, "ERR_SOCKET_CLOSED_BEFORE_CONNECTION", "Socket closed before the connection was established"));
				};
				this.once("connect", go);
				this.once("close", gone);
				return;
			}
			if (!open(this)) return void cb(err(Error, "ERR_SOCKET_CLOSED", "Socket is closed"));
			const bytes = typeof chunk === "string" ? Buffer.from(chunk, encoding) : chunk;
			this._unsaid += bytes.length;
			// Much on its way: the next write waits until it is through.
			const wait = this._unsaid >= WINDOW;
			try {
				if (wait) {
					this._unsaid = 0;
					this._wrote = cb;
				}
				onto(this, "net.write", { data: L.b64enc(bytes), tell: wait });
				this._sent += bytes.length;
				this._alive();
				if (!wait) cb();
			} catch (e) {
				this._wrote = undefined;
				cb(Object.assign(new Error("write EPIPE"), { errno: N.errno.EPIPE, code: "EPIPE", syscall: "write", cause: e }));
			}
		},
		_final(cb) {
			if (this.connecting) return void this.once("connect", () => this._final(cb));
			// Only this side's half: the answer to what was written still
			// comes in.
			if (open(this)) onto(this, "net.end");
			cb();
		},
		_destroy(e, cb) {
			this.connecting = false;
			L.clearInternal(this._idle);
			this._idle = undefined;
			if (open(this)) {
				try {
					onto(this, "net.close");
				} catch {}
				sockets.delete(this.handle);
				this.handle = undefined;
			}
			const cbs = this._wrote;
			this._wrote = undefined;
			cbs?.(e ?? err(Error, "ERR_SOCKET_CLOSED", "Socket is closed"));
			cb(e);
			nextTick(() => {
				this._readableState.closeEmitted = this._writableState.closeEmitted = true;
				this.emit("close", !!e);
			});
		},
		end(chunk, encoding, cb) {
			Duplex.prototype.end.call(this, chunk, encoding, cb);
			return this;
		},
		// Closes both sides, after what was written.
		destroySoon() {
			if (this.writable) this.end();
			if (this.writableFinished) this.destroy();
			else this.once("finish", this.destroy);
		},
		resetAndDestroy() {
			return this.destroy();
		},
		setTimeout(ms, cb) {
			if (typeof cb === "function") {
				if (ms === 0) this.removeListener("timeout", cb);
				else this.once("timeout", cb);
			}
			this.timeout = Math.max(0, Number(ms) || 0);
			this._alive();
			return this;
		},
		address() {
			return this.localAddress === undefined ? {} : { address: this.localAddress, family: this.localFamily, port: this.localPort };
		},
	});
	for (const k of ["setNoDelay", "setKeepAlive", "setTypeOfService"])
		S[k] = function () {
			return this;
		};
	// A forked process does not stay for one that was let go of.
	const holding = (holds) =>
		function () {
			Object.defineProperty(this, "_weak", { value: !holds, writable: true, enumerable: false, configurable: true });
			return this;
		};
	S.ref = holding(true);
	S.unref = holding(false);
	for (const k of ["connect", "_alive", "_event", "_between", "_more", "address", "setTimeout", "destroySoon", "resetAndDestroy", "end", "_read", "_write", "_final", "_destroy", "setNoDelay", "setKeepAlive", "setTypeOfService", "ref", "unref"]) Object.defineProperty(S, k, { enumerable: false });
	const getter = (proto, name, get) => Object.defineProperty(proto, name, { get, configurable: true, enumerable: true });
	getter(S, "pending", function () {
		return !open(this) || this.connecting;
	});
	getter(S, "readyState", function () {
		if (this.connecting) return "opening";
		if (this.destroyed || !open(this)) return "closed";
		return this.readable && this.writable ? "open" : this.readable ? "readOnly" : this.writable ? "writeOnly" : "closed";
	});
	getter(S, "bytesWritten", function () {
		return this._sent + this._writableState.length;
	});
	getter(S, "bufferSize", function () {
		return this._writableState.length;
	});
	getter(S, "plugin", function () {
		return ownerOf(this);
	});
	// A connection the host has already: what a server took, or what an
	// http request became.
	N.adoptSocket = (handle, plugin, opts) => {
		const s = new Socket(opts);
		setOwner(s, plugin);
		s.handle = handle;
		sockets.set(handle, s);
		return s;
	};

	// TCP servers listen on 127.0.0.1 only (whatever host is asked for), so
	// only apps on this computer can reach a plugin's server.
	class Server extends EventEmitter {
		constructor(opts, onConnection) {
			if (typeof opts === "function") [onConnection, opts] = [opts, {}];
			super();
			if (typeof onConnection === "function") this.on("connection", onConnection);
			setOwner(this, L.currentPlugin());
			this.allowHalfOpen = !!opts?.allowHalfOpen;
			this.pauseOnConnect = !!opts?.pauseOnConnect;
			this.maxConnections = undefined;
			for (const [k, v] of [["handle", undefined], ["_address", null], ["_conns", new Set()], ["_closing", false], ["_stopping", 0], ["_port", 0], ["_failed", undefined]]) Object.defineProperty(this, k, { value: v, writable: true, enumerable: false, configurable: true });
		}
		get plugin() {
			return ownerOf(this);
		}
		get listening() {
			return this._address !== null;
		}
		listen(...args) {
			const cb = typeof args.at(-1) === "function" ? args.pop() : undefined;
			const [first] = args;
			const opts = first !== null && typeof first === "object" ? first : typeof first === "string" && !/^\s*\d*\s*$/.test(first) ? { path: first } : { port: first };
			if (this.handle !== undefined) throw err(Error, "ERR_SERVER_ALREADY_LISTEN", "Listen method has been called more than once without closing.");
			const path = opts.path;
			const port = path || opts.port === undefined || opts.port === null ? 0 : portOf(opts.port);
			this._closing = false;
			if (cb) this.once("listening", cb);
			const failed = (code, note) => {
				const at = path ?? `127.0.0.1:${port}`;
				this.emit("error", Object.assign(new Error(`listen ${code}: ${N.saysOf(code) ?? "not possible"} ${at}${note ? ` (${note})` : ""}`), { code, errno: N.errno[code] ?? -1, syscall: "listen", address: path ?? "127.0.0.1", ...(path ? {} : { port }) }));
			};
			this._failed = failed;
			// Another program's pipe or socket name is not the plugin's to take.
			if (path) return nextTick(failed, "EACCES", "only ports of this computer"), this;
			try {
				this.handle = callOp("net.listen", { plugin: ownerOf(this), port });
				sockets.set(this.handle, this);
			} catch (e) {
				const [, code = "EACCES", why] = /^(E[A-Z]+): ([^]*)$/.exec(e.message) ?? [];
				nextTick(failed, code, why);
			}
			const { signal } = opts;
			if (signal) N.onAbort(signal, () => this.close());
			return this;
		}
		_event(kind, data) {
			switch (kind) {
				case "listening":
					this._port = Number(data);
					this._address = { address: "127.0.0.1", family: "IPv4", port: this._port };
					this.emit("listening");
					break;
				case "connection": {
					const [h, ip, port] = String(data).split(" ");
					const s = N.adoptSocket(Number(h), ownerOf(this), { allowHalfOpen: this.allowHalfOpen });
					s._between(ip, port, "127.0.0.1", this._port);
					s.server = s._server = this;
					if (this.maxConnections !== undefined && this._conns.size >= this.maxConnections) return void s.destroy();
					this._conns.add(s);
					s.once("close", () => {
						this._conns.delete(s);
						this._maybeClosed();
					});
					if (this.pauseOnConnect) s.pause();
					this.emit("connection", s);
					break;
				}
				case "error": {
					const [, code = "EIO"] = /^(E[A-Z]+):/.exec(data) ?? [];
					sockets.delete(this.handle);
					this.handle = undefined;
					this._failed(code, /\((Windows reserves [^]*)\)$/.exec(data)?.[1]);
					break;
				}
			}
		}
		// Closed once it takes no connections and has none.
		_maybeClosed() {
			if (this._closing && this.handle === undefined && this._stopping === 0 && this._conns.size === 0) nextTick(() => this.emit("close"));
		}
		close(cb) {
			const { handle } = this;
			// As in Node: closing a server that is not running errors the callback.
			if (typeof cb === "function") this.once("close", () => (handle !== undefined ? cb() : cb(err(Error, "ERR_SERVER_NOT_RUNNING", "Server is not running."))));
			this._closing = true;
			this._address = null;
			if (handle === undefined) return this._maybeClosed(), this;
			// The port is free once the host says so.
			this.handle = undefined;
			this._stopping++;
			sockets.set(handle, {
				_event: (kind) => {
					if (kind !== "close") return;
					sockets.delete(handle);
					this._stopping--;
					this._maybeClosed();
				},
			});
			callOp("net.close", { handle, plugin: ownerOf(this) });
			return this;
		}
		address() {
			return this._address;
		}
		getConnections(cb) {
			if (typeof cb === "function") nextTick(cb, null, this._conns.size);
			return this;
		}
		// Everything at once (the plugin was turned off).
		destroy() {
			for (const s of this._conns) s.destroy();
			return this.close();
		}
		[Symbol.asyncDispose ?? "asyncDispose"]() {
			return this.handle === undefined ? Promise.resolve() : new Promise((r) => this.close(r));
		}
	}
	Object.defineProperties(Server.prototype, { ref: { value: holding(true), writable: true, configurable: true }, unref: { value: holding(false), writable: true, configurable: true } });
	const V4 = /^(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?:\.(?!$)|$)){4}$/;
	const isIPv4 = (s) => V4.test(String(s));
	const isIPv6 = (s) => {
		s = String(s).replace(/%[0-9a-z\-.:]+$/i, "");
		if (!/^[0-9a-f:.]+$/i.test(s) || !s.includes(":")) return false;
		const tail = /(?:^|:)((?:\d+\.){3}\d+)$/.exec(s);
		if (tail) {
			if (!isIPv4(tail[1])) return false;
			s = `${s.slice(0, -tail[1].length)}0:0`;
		}
		const halves = s.split("::");
		if (halves.length > 2) return false;
		const groups = halves.flatMap((h) => (h === "" ? [] : h.split(":")));
		return groups.every((x) => /^[0-9a-f]{1,4}$/i.test(x)) && (halves.length === 2 ? groups.length < 8 : groups.length === 8);
	};
	const connect = (...a) => {
		const opts = a[0] !== null && typeof a[0] === "object" ? a[0] : {};
		const s = new Socket(opts);
		if (opts.timeout) s.setTimeout(opts.timeout);
		return s.connect(...a);
	};
	N.net = {
		Socket,
		Stream: Socket,
		Server,
		createConnection: connect,
		connect,
		createServer: (o, l) => new Server(o, l),
		isIP: (s) => (isIPv4(s) ? 4 : isIPv6(s) ? 6 : 0),
		isIPv4,
		isIPv6,
		BlockList: class BlockList {
			addAddress() {}
			check() {
				return false;
			}
		},
		SocketAddress: class SocketAddress {},
		getDefaultAutoSelectFamily: () => true,
		setDefaultAutoSelectFamily: () => {},
		getDefaultAutoSelectFamilyAttemptTimeout: () => 250,
		setDefaultAutoSelectFamilyAttemptTimeout: () => {},
	};
})();
