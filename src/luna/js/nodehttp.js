// Node's `http` and `https` for plugins' native code. Requests go through
// the one `fetch` is built on too (src/luna/fetch.rs): the app's rules, what
// the user allowed and the proxy hold for both. Servers speak HTTP/1.1 over
// the sockets of nodenet.js.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const { Buffer, EventEmitter, nextTick, setOwner, ownerOf } = N;
	const { Readable, Writable } = N.stream;
	const { callOp, callOpAsync } = L;
	const err = N.error;
	// Of a header sent twice only the first counts; the others are joined.
	const FIRST = new Set("age,authorization,content-length,content-type,etag,expires,from,host,if-modified-since,if-unmodified-since,last-modified,location,max-forwards,proxy-authorization,referer,retry-after,server,user-agent".split(","));
	// The connection's own headers: the app's client writes them.
	const NOT_SENT = new Set(["connection", "content-length", "expect", "keep-alive", "te", "trailer", "transfer-encoding", "upgrade"]);
	const reset = (message) => Object.assign(new Error(message), { code: "ECONNRESET" });
	const STATUS_CODES = {
		100: "Continue", 101: "Switching Protocols", 102: "Processing", 103: "Early Hints",
		200: "OK", 201: "Created", 202: "Accepted", 203: "Non-Authoritative Information", 204: "No Content", 205: "Reset Content", 206: "Partial Content", 207: "Multi-Status", 208: "Already Reported", 226: "IM Used",
		300: "Multiple Choices", 301: "Moved Permanently", 302: "Found", 303: "See Other", 304: "Not Modified", 305: "Use Proxy", 307: "Temporary Redirect", 308: "Permanent Redirect",
		400: "Bad Request", 401: "Unauthorized", 402: "Payment Required", 403: "Forbidden", 404: "Not Found", 405: "Method Not Allowed", 406: "Not Acceptable", 407: "Proxy Authentication Required", 408: "Request Timeout", 409: "Conflict", 410: "Gone", 411: "Length Required", 412: "Precondition Failed", 413: "Payload Too Large", 414: "URI Too Long", 415: "Unsupported Media Type", 416: "Range Not Satisfiable", 417: "Expectation Failed", 418: "I'm a Teapot", 421: "Misdirected Request", 422: "Unprocessable Entity", 423: "Locked", 424: "Failed Dependency", 425: "Too Early", 426: "Upgrade Required", 428: "Precondition Required", 429: "Too Many Requests", 431: "Request Header Fields Too Large", 451: "Unavailable For Legal Reasons",
		500: "Internal Server Error", 501: "Not Implemented", 502: "Bad Gateway", 503: "Service Unavailable", 504: "Gateway Timeout", 505: "HTTP Version Not Supported", 506: "Variant Also Negotiates", 507: "Insufficient Storage", 508: "Loop Detected", 509: "Bandwidth Limit Exceeded", 510: "Not Extended", 511: "Network Authentication Required",
	};
	const TOKEN = /^[\^_`a-zA-Z\-0-9!#$%&'*+.|~]+$/;
	const validateHeaderName = (name, label) => {
		if (typeof name !== "string" || !TOKEN.test(name)) throw err(TypeError, "ERR_INVALID_HTTP_TOKEN", `${label ?? "Header name"} must be a valid HTTP token ["${name}"]`);
	};
	const validateHeaderValue = (name, value) => {
		if (value === undefined) throw err(TypeError, "ERR_HTTP_INVALID_HEADER_VALUE", `Invalid value "${value}" for header "${name}"`);
		if (/[^\t\x20-\x7e\x80-\xff]/.test(String(value))) throw err(TypeError, "ERR_INVALID_CHAR", `Invalid character in header content ["${name}"]`);
	};

	// ---- a message that came in
	function IncomingMessage(socket) {
		if (!(this instanceof IncomingMessage)) return new IncomingMessage(socket);
		Readable.call(this, { highWaterMark: socket?.readableHighWaterMark });
		Object.assign(this, { httpVersionMajor: 1, httpVersionMinor: 1, httpVersion: "1.1", complete: false, rawHeaders: [], rawTrailers: [], headers: {}, trailers: {}, joinDuplicateHeaders: false, aborted: false, upgrade: false, url: "", method: null, statusCode: null, statusMessage: null });
		this.socket = this.connection = socket;
	}
	Object.setPrototypeOf(IncomingMessage.prototype, Readable.prototype);
	Object.setPrototypeOf(IncomingMessage, Readable);
	const isThere = (s) => !!s && !s.destroyed;
	Object.assign(IncomingMessage.prototype, {
		_read() {
			this._more?.();
		},
		_destroy(e, cb) {
			if (!this.readableEnded || !this.complete) {
				this.aborted = true;
				this.emit("aborted");
			}
			// An answer that was cut off takes its connection with it.
			if (this.aborted && isThere(this.socket)) this.socket.destroy(e);
			if (!e && this.aborted && this.req && !this.complete) e = reset("aborted");
			// Said only where somebody listens for it, as in Node.
			nextTick(() => cb(this.listenerCount("error") === 0 ? null : e));
		},
		setTimeout(ms, cb) {
			if (cb) this.on("timeout", cb);
			this.socket?.setTimeout?.(ms);
			return this;
		},
		_headersFrom(pairs) {
			for (const [name, value] of pairs) {
				const key = String(name).toLowerCase();
				this.rawHeaders.push(name, value);
				if (key === "set-cookie") (this.headers[key] ??= []).push(value);
				else if (this.headers[key] === undefined) this.headers[key] = value;
				else if (!FIRST.has(key)) this.headers[key] += `${key === "cookie" ? "; " : ", "}${value}`;
			}
		},
		// The body nobody read.
		_dump() {
			if (this._dumped) return;
			this._dumped = true;
			this.resume();
		},
	});
	for (const k of ["_read", "_destroy", "_headersFrom", "_dump", "setTimeout"]) Object.defineProperty(IncomingMessage.prototype, k, { enumerable: false });

	// ---- a message that goes out: its headers
	const kHeaders = Symbol("kOutHeaders");
	class OutgoingMessage extends Writable {
		constructor(opts) {
			super({ autoDestroy: false, emitClose: false, decodeStrings: true, ...opts });
			this[kHeaders] = new Map();
			this.finished = false;
			this.sendDate = false;
			this.shouldKeepAlive = true;
			this.chunkedEncoding = false;
			this._head = null;
		}
		get headersSent() {
			return this._head !== null;
		}
		_unsent(what) {
			if (this._head !== null) throw err(Error, "ERR_HTTP_HEADERS_SENT", `Cannot ${what} headers after they are sent to the client`);
		}
		setHeader(name, value) {
			this._unsent("set");
			validateHeaderName(name);
			for (const v of Array.isArray(value) ? value : [value]) validateHeaderValue(name, v);
			this[kHeaders].set(name.toLowerCase(), [name, value]);
			return this;
		}
		appendHeader(name, value) {
			const had = this.getHeader(name);
			return this.setHeader(name, had === undefined ? value : [had, value].flat());
		}
		setHeaders(headers) {
			this._unsent("set");
			if (typeof headers?.entries !== "function") throw N.argType("headers", "an instance of Headers or Map", headers);
			const cookies = [];
			for (const [k, v] of headers) k === "set-cookie" ? cookies.push(...[v].flat()) : this.setHeader(k, v);
			if (cookies.length) this.setHeader("set-cookie", cookies);
			return this;
		}
		getHeader(name) {
			return this[kHeaders].get(String(name).toLowerCase())?.[1];
		}
		getHeaders() {
			const out = Object.create(null);
			for (const [k, [, v]] of this[kHeaders]) out[k] = v;
			return out;
		}
		getHeaderNames() {
			return [...this[kHeaders].keys()];
		}
		getRawHeaderNames() {
			return [...this[kHeaders].values()].map(([k]) => k);
		}
		hasHeader(name) {
			return this[kHeaders].has(String(name).toLowerCase());
		}
		removeHeader(name) {
			this._unsent("remove");
			this[kHeaders].delete(String(name).toLowerCase());
		}
		addTrailers(headers) {
			this._trailers = Object.entries(headers);
		}
		setTimeout(ms, cb) {
			if (cb) this.on("timeout", cb);
			this.socket?.setTimeout?.(ms);
			return this;
		}
		// Written after its end: an error, but what came before still
		// finishes (Node's message is no stream that breaks on it).
		_late(cb) {
			const e = err(Error, "ERR_STREAM_WRITE_AFTER_END", "write after end");
			const gone = this.destroyed;
			nextTick(() => {
				if (typeof cb === "function") cb(e);
				if (!gone) this.emit("error", e);
			});
		}
		write(chunk, encoding, cb) {
			if (!this.finished) return super.write(chunk, encoding, cb);
			this._late(typeof encoding === "function" ? encoding : cb);
			return false;
		}
		end(chunk, encoding, cb) {
			if (typeof chunk === "function") [cb, chunk, encoding] = [chunk, undefined, undefined];
			else if (typeof encoding === "function") [cb, encoding] = [encoding, undefined];
			if (this.finished && chunk !== undefined && chunk !== null) {
				this._late(cb);
				return this;
			}
			// All of it in one go: its length can be said.
			if (!this.finished && this._head === null) this._whole = chunk === undefined || chunk === null ? 0 : typeof chunk === "string" ? Buffer.byteLength(chunk, encoding) : chunk.byteLength;
			this.finished = true;
			super.end(chunk, encoding, cb);
			return this;
		}
	}

	// ---- the client
	const SAYS = { ECONNREFUSED: "connect", ETIMEDOUT: "connect", EHOSTUNREACH: "connect", ENETUNREACH: "connect", ENOTFOUND: "getaddrinfo" };
	// The network's error as Node names it.
	const failure = (e, url) => {
		const code = /^(E[A-Z]+): /.exec(String(e?.message ?? e))?.[1];
		if (code === undefined) return e?.code ? e : Object.assign(e instanceof Error ? e : new Error(String(e)), { code: "ECONNRESET" });
		const port = Number(url.port) || (url.protocol === "https:" ? 443 : 80);
		const syscall = SAYS[code];
		if (syscall === undefined) return code === "ECONNRESET" ? reset("socket hang up") : Object.assign(e instanceof Error ? e : new Error(String(e)), { code });
		const host = url.hostname.replace(/^\[(.*)\]$/, "$1");
		const out = Object.assign(new Error(`${syscall} ${code} ${syscall === "connect" ? `${host}:${port}` : host}`), { errno: N.errno[code] ?? -1, code, syscall });
		// What only this app says (a rule of its own, not the network).
		const why = String(e.message).replace(/^E[A-Z]+: /, "");
		if (why) out.cause = new Error(why);
		return Object.assign(out, syscall === "connect" ? { address: host, port } : { hostname: host });
	};
	// The connection as far as a request shows it: who it is to, and how
	// long nothing may happen on it.
	class ClientSocket extends EventEmitter {
		constructor(url, owner) {
			super();
			const secure = url.protocol === "https:";
			Object.assign(this, { remoteAddress: url.hostname.replace(/^\[(.*)\]$/, "$1"), remotePort: Number(url.port) || (secure ? 443 : 80), connecting: true, destroyed: false, timeout: 0, bytesRead: 0, bytesWritten: 0, ...(secure ? { encrypted: true, authorized: true } : {}) });
			for (const k of ["_idle", "_request"]) Object.defineProperty(this, k, { value: undefined, writable: true, enumerable: false, configurable: true });
			setOwner(this, owner);
		}
		setTimeout(ms, cb) {
			this.timeout = Math.max(0, Number(ms) || 0);
			if (typeof cb === "function") this.once("timeout", cb);
			this._alive();
			return this;
		}
		_alive() {
			if (this._idle !== undefined) L.clearInternal(this._idle);
			this._idle = undefined;
			if (this.timeout > 0 && !this.destroyed) this._idle = L.internalTimeout(() => L.runAs(ownerOf(this) ?? undefined, () => this.emit("timeout")), this.timeout);
		}
		destroy(e) {
			if (this.destroyed) return this;
			this.destroyed = true;
			this._alive();
			this._request?.destroy(e);
			nextTick(() => this.emit("close", !!e));
			return this;
		}
		end() {
			return this;
		}
		address() {
			return {};
		}
		getPeerCertificate() {
			return {};
		}
	}
	for (const k of ["setNoDelay", "setKeepAlive", "ref", "unref", "cork", "uncork", "pause", "resume"])
		ClientSocket.prototype[k] = function () {
			return this;
		};
	class ClientRequest extends OutgoingMessage {
		constructor(url, opts, cb) {
			super();
			const owner = L.currentPlugin() ?? null;
			setOwner(this, owner);
			Object.defineProperty(this, "_url", { value: url });
			this.method = String(opts.method ?? "GET").toUpperCase();
			if (!TOKEN.test(this.method)) throw err(TypeError, "ERR_INVALID_HTTP_TOKEN", `Method must be a valid HTTP token ["${opts.method}"]`);
			this.path = url.pathname + url.search;
			this.host = url.hostname;
			this.protocol = url.protocol;
			this.agent = opts.agent;
			this.aborted = false;
			this.reusedSocket = false;
			this.maxHeadersCount = null;
			this.res = null;
			const { headers } = opts;
			const given = Array.isArray(headers) ? headers.flatMap((v, i) => (Array.isArray(v) ? [v] : i % 2 ? [] : [[v, headers[i + 1]]])) : typeof headers?.entries === "function" ? [...headers.entries()] : Object.entries(headers ?? {});
			for (const [k, v] of given) if (v !== undefined) this.setHeader(k, v);
			if (opts.auth && !this.hasHeader("authorization")) this.setHeader("Authorization", `Basic ${Buffer.from(opts.auth).toString("base64")}`);
			if (!this.hasHeader("host") && opts.setHost !== false) this.setHeader("Host", url.host);
			Object.defineProperty(this, "_chunks", { value: [] });
			this.socket = this.connection = new ClientSocket(url, owner);
			this.socket._request = this;
			this.socket.on("timeout", () => this.emit("timeout"));
			if (cb) this.once("response", cb);
			const timeout = opts.timeout ?? opts.agent?.options?.timeout;
			if (timeout) this.setTimeout(timeout);
			const { signal } = opts;
			if (signal) {
				const stop = N.onAbort(signal, () => this.destroy(N.abortError(signal.reason)));
				this.once("close", stop);
			}
			// The app's client sends the headers with the body, so a request
			// that waits to be told to send one is told at once.
			const waits = /100-continue/i.test(String(this.getHeader("expect") ?? ""));
			nextTick(() => {
				if (this.destroyed) return;
				this.emit("socket", this.socket);
				if (waits && !this.destroyed) this.emit("continue");
			});
		}
		_write(chunk, _encoding, cb) {
			this._chunks.push(chunk);
			cb();
		}
		_final(cb) {
			if (!this.destroyed) this._send();
			cb();
		}
		async _send() {
			const headers = {};
			const said = (k) => this.getHeader(k);
			for (const [k, [, v]] of this[kHeaders]) if (!NOT_SENT.has(k) && !(k === "host" && v === this._url.host)) headers[k] = Array.isArray(v) ? v.join(k === "cookie" ? "; " : ", ") : String(v);
			// As it is, unless the plugin unpacks it itself: Node's client
			// asks for nothing packed.
			headers["accept-encoding"] ??= "identity";
			// "Turn this connection into a WebSocket" and the like.
			const upgrade = said("upgrade") !== undefined && /(?:^|,)\s*upgrade\s*(?:,|$)/i.test(String(said("connection") ?? ""));
			if (upgrade) Object.assign(headers, { connection: "Upgrade", upgrade: String(said("upgrade")) });
			this._head = "";
			const bytes = this._chunks.length ? Buffer.concat(this._chunks.splice(0)) : null;
			this._stop = new AbortController();
			this.socket.bytesWritten = bytes?.length ?? 0;
			this.socket._alive();
			let res;
			try {
				res = await L.request(ownerOf(this) ?? undefined, { url: this._url.href, method: this.method, headers, body: bytes && { isNull: false, stream: null, live: undefined, bytes }, redirect: "none", signal: this._stop.signal, upgrade });
			} catch (e) {
				if (!this.destroyed) this.destroy(failure(e, this._url));
				return;
			}
			const drop = () => L.forgetAnswer(res);
			if (this.destroyed) return drop();
			this.socket.connecting = false;
			this.socket._alive();
			const m = new IncomingMessage(this.socket);
			m.statusCode = res.status;
			m.statusMessage = res.statusText;
			m.req = this;
			m._headersFrom(res.headers);
			this.res = m;
			if (res.upgraded !== undefined) return this._upgraded(m, res.upgraded);
			m.once("close", () => this._over());
			m.once("aborted", () => {
				this._stop.abort();
				drop();
			});
			const none = this.method === "HEAD";
			if (none) drop();
			// The rest as it arrives, and no faster than it is read.
			const { live } = res;
			let asking = false;
			const more = async () => {
				if (asking || m.complete || m.destroyed) return;
				asking = true;
				try {
					const any = await callOpAsync("fetch.more", { token: live });
					if (m.destroyed) return;
					this.socket._alive();
					if (any) {
						const chunk = Buffer.from(L.fetchTake(live));
						this.socket.bytesRead += chunk.length;
						asking = false;
						m.push(chunk);
					} else {
						m.complete = true;
						m.push(null);
					}
				} catch {
					m.destroy(reset("aborted"));
				}
			};
			if (!none && live !== undefined) Object.defineProperty(m, "_more", { value: more });
			// Nobody asked for the answer: its body goes.
			if (!this.emit("response", m)) m._dump();
			if (!none && live !== undefined) return;
			const body = none ? null : Buffer.from(L.b64dec(res.body ?? ""));
			m.complete = true;
			if (body?.length) m.push(body);
			m.push(null);
		}
		// The connection is the plugin's now, for the protocol it asked for.
		_upgraded(m, token) {
			const { remoteAddress, remotePort, encrypted } = this.socket;
			let socket;
			try {
				socket = N.adoptSocket(callOp("net.adopt", { plugin: ownerOf(this), token }), ownerOf(this));
			} catch (e) {
				return void this.destroy(e);
			}
			Object.assign(socket, { remoteAddress, remotePort, ...(encrypted ? { encrypted, authorized: true } : {}) });
			// Its idle time was the request's.
			this.socket.setTimeout(0);
			m.socket = m.connection = socket;
			m.upgrade = m.complete = true;
			m.push(null);
			if (!this.emit("upgrade", m, socket, Buffer.alloc(0))) socket.destroy();
			this._over();
		}
		_over() {
			if (this._closed) return;
			this._closed = this._writableState.closed = true;
			this.socket.setTimeout(0);
			this.socket.destroyed = this._writableState.destroyed = true;
			this.emit("close");
		}
		abort() {
			if (this.aborted) return;
			this.aborted = true;
			nextTick(() => this.emit("abort"));
			this.destroy();
		}
		destroy(e) {
			if (this.destroyed) return this;
			this._writableState.destroyed = true;
			this._stop?.abort();
			this.socket.destroy(e);
			// Before it was answered, that is an error either way.
			if (this.res) this.res.destroy(e);
			else
				nextTick(() => {
					e ??= reset("socket hang up");
					this._writableState.errored = e;
					this.emit("error", e);
					this._over();
				});
			return this;
		}
		setTimeout(ms, cb) {
			if (typeof cb === "function") this.once("timeout", cb);
			this.socket.setTimeout(ms);
			return this;
		}
		onSocket() {}
		setNoDelay() {}
		setSocketKeepAlive() {}
		flushHeaders() {}
	}
	const requestOf = (scheme) => {
		const at = (o) => {
			const host = String(o.hostname ?? (o.host ?? "localhost").replace(/:\d+$/, ""));
			const port = o.port ?? /:(\d+)$/.exec(o.host ?? "")?.[1] ?? o.defaultPort;
			return `${o.protocol ?? `${scheme}:`}//${host.includes(":") && !host.startsWith("[") ? `[${host}]` : host}${port ? `:${port}` : ""}`;
		};
		return function request(a, b, c) {
			let url;
			let opts;
			let cb;
			if (typeof a === "string" || a instanceof URL) {
				url = new URL(String(a));
				if (typeof b === "function") cb = b;
				else [opts, cb] = [b, c];
			} else [opts, cb] = [a, b];
			opts ??= {};
			if (opts.path !== undefined && opts.path !== null && /[^\x21-\xff]/.test(String(opts.path))) throw err(TypeError, "ERR_UNESCAPED_CHARACTERS", "Request path contains unescaped characters");
			if (!url) url = new URL(at(opts) + (opts.path ?? "/"));
			else {
				// Options said beside an address win over it.
				if (opts.hostname ?? opts.host ?? opts.port ?? opts.protocol) url = new URL(at({ protocol: url.protocol, hostname: url.hostname, port: url.port || undefined, ...opts }) + url.pathname + url.search);
				if (opts.path) url = new URL(opts.path, url);
			}
			if (url.protocol !== `${scheme}:` && !opts.agent) throw err(TypeError, "ERR_INVALID_PROTOCOL", `Protocol "${url.protocol}" not supported. Expected "${scheme}:"`);
			if (url.username && !opts.auth) opts = { ...opts, auth: `${decodeURIComponent(url.username)}:${decodeURIComponent(url.password)}` };
			url.username = url.password = "";
			return new ClientRequest(url, opts, cb);
		};
	};
	const getOf = (start) =>
		function get(...a) {
			const r = start(...a);
			r.end();
			return r;
		};

	// ---- the server
	class ServerResponse extends OutgoingMessage {
		constructor(req, _opts) {
			super({ highWaterMark: undefined });
			this.req = req;
			this.statusCode = 200;
			this.statusMessage = undefined;
			this.sendDate = true;
			this.socket = this.connection = null;
			const conn = String(req.headers?.connection ?? "").toLowerCase();
			this.shouldKeepAlive = req.httpVersion === "1.0" ? conn.includes("keep-alive") : !conn.includes("close");
		}
		assignSocket(socket) {
			this.socket = this.connection = socket;
			this.emit("socket", socket);
		}
		detachSocket() {
			this.socket = this.connection = null;
		}
		writeHead(code, message, headers) {
			if (message !== null && typeof message === "object") [headers, message] = [message, undefined];
			this._unsent("write");
			const n = Number(code) | 0;
			if (n < 100 || n > 999) throw err(RangeError, "ERR_HTTP_INVALID_STATUS_CODE", `Invalid status code: ${code}`);
			this.statusCode = n;
			if (typeof message === "string") this.statusMessage = message;
			if (Array.isArray(headers)) {
				const flat = headers.flat(Array.isArray(headers[0]) ? 1 : 0);
				for (let i = 0; i + 1 < flat.length; i += 2) this.setHeader(flat[i], flat[i + 1]);
			} else if (headers) for (const [k, v] of typeof headers.entries === "function" ? headers.entries() : Object.entries(headers)) if (v !== undefined) this.setHeader(k, v);
			this._makeHead();
			return this;
		}
		_bodyless() {
			return this.req.method === "HEAD" || this.statusCode === 204 || this.statusCode === 304 || (this.statusCode >= 100 && this.statusCode < 200);
		}
		_makeHead(length) {
			this.statusMessage ??= STATUS_CODES[this.statusCode] ?? "unknown";
			const lines = [`HTTP/1.1 ${this.statusCode} ${this.statusMessage}`];
			for (const [, [k, v]] of this[kHeaders]) for (const x of Array.isArray(v) && k.toLowerCase() !== "cookie" ? v : [v]) lines.push(`${k}: ${x}`);
			if (this.sendDate && !this.hasHeader("date")) lines.push(`Date: ${new Date().toUTCString()}`);
			const conn = String(this.getHeader("connection") ?? "").toLowerCase();
			if (conn.includes("close")) this.shouldKeepAlive = false;
			const none = this._bodyless();
			const coded = /chunked/i.test(String(this.getHeader("transfer-encoding") ?? ""));
			const framed = none || coded || this.hasHeader("content-length");
			let frame;
			if (!framed) {
				if (length !== undefined) frame = `Content-Length: ${length}`;
				else if (this.req.httpVersion === "1.0") this.shouldKeepAlive = false;
				else {
					this.chunkedEncoding = true;
					frame = "Transfer-Encoding: chunked";
				}
			} else this.chunkedEncoding = coded && !none;
			if (!conn) lines.push(`Connection: ${this.shouldKeepAlive ? "keep-alive" : "close"}`);
			if (!conn && this.shouldKeepAlive && this._keepAlive) lines.push(`Keep-Alive: timeout=${this._keepAlive}`);
			if (frame) lines.push(frame);
			this._head = `${lines.join("\r\n")}\r\n\r\n`;
		}
		// Bytes for the connection, the head before the first of them.
		_out(bytes, cb) {
			if (this._headGone) {
				if (!bytes) return void cb?.();
			} else {
				this._headGone = true;
				const head = Buffer.from(this._head, "latin1");
				bytes = bytes ? Buffer.concat([head, bytes]) : head;
			}
			const { socket } = this;
			// Gone: what is written goes nowhere, as in Node.
			if (!socket || socket.destroyed || socket.writable === false) return void cb?.();
			socket.write(bytes, undefined, () => cb?.());
		}
		flushHeaders() {
			if (this._head === null) this._makeHead();
			this._out(null);
		}
		_write(chunk, _encoding, cb) {
			if (this._head === null) this._makeHead(this._whole);
			if (this._bodyless()) return void this._out(null, cb);
			this._out(this.chunkedEncoding ? Buffer.concat([Buffer.from(`${chunk.length.toString(16)}\r\n`), chunk, Buffer.from("\r\n")]) : chunk, cb);
		}
		_final(cb) {
			if (this._head === null) this._makeHead(this._whole);
			const last = this.chunkedEncoding ? Buffer.from(`0\r\n${(this._trailers ?? []).map(([k, v]) => `${k}: ${v}\r\n`).join("")}\r\n`) : null;
			this._out(last, cb);
		}
		// Written, or its connection gone.
		_over() {
			if (this._closed) return;
			this._closed = this._writableState.closed = this._writableState.destroyed = true;
			this.emit("close");
		}
		destroy(e) {
			if (this.destroyed) return this;
			this._writableState.destroyed = true;
			this._writableState.errored = e ?? null;
			if (this.socket) this.socket.destroy(e);
			else nextTick(() => this._over());
			return this;
		}
		writeContinue(cb) {
			this.socket?.write(Buffer.from("HTTP/1.1 100 Continue\r\n\r\n"), undefined, cb);
			this._sent100 = true;
		}
		writeProcessing(cb) {
			this.socket?.write(Buffer.from("HTTP/1.1 102 Processing\r\n\r\n"), undefined, cb);
		}
		writeEarlyHints(hints, cb) {
			const lines = Object.entries(hints).map(([k, v]) => `${k}: ${[v].flat().join(", ")}\r\n`);
			this.socket?.write(Buffer.from(`HTTP/1.1 103 Early Hints\r\n${lines.join("")}\r\n`), undefined, cb);
		}
	}
	const CRLF = "\r\n";
	const HEAD_MAX = 16384;
	const BODY_AHEAD = 256 * 1024;
	// One connection's requests, one after the other.
	const serve = (server, sock) => {
		let buf = Buffer.alloc(0);
		let req = null;
		let res = null;
		// What is still to come of the request's body: a number of bytes,
		// or its chunks.
		let left = 0;
		let chunked = false;
		let inChunk = false;
		let off = false;
		const bad = (code, message, status) => {
			off = true;
			const e = Object.assign(new Error(message), { code, bytesParsed: 0, rawPacket: buf });
			if (server.emit("clientError", e, sock)) return;
			if (sock.writable) sock.write(Buffer.from(`HTTP/1.1 ${status} ${STATUS_CODES[status]}\r\nConnection: close\r\n\r\n`));
			sock.destroySoon();
		};
		const cut = (n) => {
			const out = buf.subarray(0, n);
			buf = buf.subarray(n);
			return out;
		};
		const bodyDone = () => {
			left = 0;
			chunked = inChunk = false;
			req.complete = true;
			req.push(null);
		};
		// As much of the body as is here.
		const body = () => {
			for (;;) {
				if (chunked && !inChunk) {
					const e = buf.indexOf(CRLF);
					if (e < 0) {
						if (buf.length > HEAD_MAX) return bad("HPE_INVALID_CHUNK_SIZE", "Parse Error: Invalid character in chunk size", 400);
						return;
					}
					const line = buf.subarray(0, e).toString("latin1");
					if (!/^[0-9a-f]+(?:;.*)?$/i.test(line)) return bad("HPE_INVALID_CHUNK_SIZE", "Parse Error: Invalid character in chunk size", 400);
					const n = Number.parseInt(line, 16);
					if (!Number.isSafeInteger(n)) return bad("HPE_INVALID_CHUNK_SIZE", "Parse Error: Invalid character in chunk size", 400);
					if (n === 0) {
						// Trailers, then an empty line.
						const end = buf.indexOf("\r\n\r\n", e);
						if (end < 0) {
							if (buf.length - e > HEAD_MAX) return bad("HPE_HEADER_OVERFLOW", "Parse Error: Header overflow", 431);
							return;
						}
						if (end - e > HEAD_MAX) return bad("HPE_HEADER_OVERFLOW", "Parse Error: Header overflow", 431);
						for (const l of cut(end + 4).subarray(e + 2, end).toString("latin1").split(CRLF)) {
							const c = l.indexOf(":");
							if (c > 0) {
								req.rawTrailers.push(l.slice(0, c), l.slice(c + 1).trim());
								req.trailers[l.slice(0, c).toLowerCase()] = l.slice(c + 1).trim();
							}
						}
						return bodyDone();
					}
					cut(e + 2);
					left = n;
					inChunk = true;
				}
				if (left > 0) {
					if (buf.length === 0) return;
					const piece = cut(Math.min(left, buf.length));
					left -= piece.length;
					if (!req.destroyed && !req.push(piece) && req.readableLength > BODY_AHEAD) sock.pause();
				}
				if (left > 0) return;
				if (!chunked) return bodyDone();
				if (buf.length < 2) return;
				cut(2);
				inChunk = false;
			}
		};
		const pump = () => {
			while (!off) {
				if (req && !req.complete) {
					body();
					if (off || !req.complete) return;
				}
				// The next one waits for this one's answer.
				if (res) {
					if (buf.length > BODY_AHEAD) sock.pause();
					return;
				}
				while (buf.length >= 2 && buf[0] === 13 && buf[1] === 10) cut(2);
				if (buf.length === 0) return;
				const end = buf.indexOf("\r\n\r\n");
				if (end < 0) {
					if (buf.length > HEAD_MAX) bad("HPE_HEADER_OVERFLOW", "Parse Error: Header overflow", 431);
					return;
				}
				const lines = cut(end + 4).subarray(0, end).toString("latin1").split(CRLF);
				const m = /^([!-~]+) ([^ ]+) HTTP\/(\d)\.(\d)$/.exec(lines[0]);
				if (!m) return bad("HPE_INVALID_METHOD", "Parse Error: Invalid method encountered", 400);
				req = new IncomingMessage(sock);
				req.method = m[1];
				req.url = m[2];
				req.httpVersion = `${m[3]}.${m[4]}`;
				req.httpVersionMajor = Number(m[3]);
				req.httpVersionMinor = Number(m[4]);
				const pairs = [];
				for (const l of lines.slice(1)) {
					const c = l.indexOf(":");
					if (c <= 0) return bad("HPE_INVALID_HEADER_TOKEN", "Parse Error: Invalid header token", 400);
					pairs.push([l.slice(0, c), l.slice(c + 1).trim()]);
				}
				req._headersFrom(pairs);
				const { headers } = req;
				const over = (name) => {
					off = true;
					for (const [n, f] of heard) sock.removeListener(n, f);
					req.upgrade = req.complete = true;
					req.push(null);
					sock.setTimeout(0);
					const head = Buffer.from(buf);
					buf = Buffer.alloc(0);
					server.emit(name, req, sock, head);
				};
				if (req.method === "CONNECT") return server.listenerCount("connect") > 0 ? over("connect") : sock.destroy();
				if (headers.upgrade !== undefined && /upgrade/i.test(headers.connection ?? "") && server.listenerCount("upgrade") > 0) return over("upgrade");
				chunked = /chunked/i.test(headers["transfer-encoding"] ?? "");
				left = chunked ? 0 : Number(headers["content-length"] ?? 0);
				if (!Number.isInteger(left) || left < 0) return bad("HPE_INVALID_CONTENT_LENGTH", "Parse Error: Invalid character in Content-Length", 400);
				answer();
			}
		};
		const answer = () => {
			const mine = req;
			const out = (res = new ServerResponse(mine));
			out._keepAlive = Math.floor(server.keepAliveTimeout / 1000);
			out.assignSocket(sock);
			sock.setTimeout(server.timeout);
			Object.defineProperty(mine, "_more", { value: () => sock.isPaused() && sock.resume() });
			out.on("finish", () => {
				// What it did not read of the request goes.
				mine._dump();
				out.detachSocket();
				nextTick(() => out._over());
				res = null;
				if (!out.shouldKeepAlive || server._closing) return void sock.destroySoon();
				idle();
				if (sock.isPaused()) sock.resume();
				nextTick(pump);
			});
			const expects = mine.headers.expect;
			if (left === 0 && !chunked) {
				mine.complete = true;
				mine.push(null);
			}
			if (expects !== undefined && /100-continue/i.test(expects)) {
				if (server.listenerCount("checkContinue") > 0) return void server.emit("checkContinue", mine, out);
				out.writeContinue();
			}
			server.emit("request", mine, out);
		};
		// Between two requests a connection is kept for a while.
		const idle = () => {
			sock.setTimeout(0);
			L.clearInternal(sock._kept);
			sock._kept = L.internalTimeout(() => {
				if (!res && !sock.destroyed) sock.destroySoon();
			}, Math.max(0, server.keepAliveTimeout) + 1000);
		};
		Object.defineProperty(sock, "_kept", { value: undefined, writable: true });
		Object.defineProperty(sock, "_isIdle", { value: () => !res && !off && (req === null || req.complete) });
		const heard = [
			["data", (chunk) => {
				L.clearInternal(sock._kept);
				buf = buf.length ? Buffer.concat([buf, chunk]) : chunk;
				pump();
			}],
			// The other side is done sending: a request cut short is over.
			["end", () => {
				if (req && !req.complete && !req.destroyed) req.destroy(reset("aborted"));
				if (sock.writable) sock.end();
			}],
			["error", (e) => {
				if (!server.emit("clientError", e, sock)) sock.destroy(e);
			}],
			["timeout", () => {
				const taken = [req && !req.complete && req.emit("timeout", sock), res?.emit("timeout", sock), server.emit("timeout", sock)].some(Boolean);
				if (!taken) sock.destroy();
			}],
			["close", () => {
				L.clearInternal(sock._kept);
				if (req && !req.complete && !req.destroyed) req.destroy(reset("aborted"));
				if (!res) return;
				const out = res;
				res = null;
				if (!req.destroyed) req.destroy(reset("aborted"));
				out._over();
			}],
		];
		for (const [n, f] of heard) sock.on(n, f);
	};
	// Plugins' HTTP servers by port, for following a plugin's loopback
	// stream proxy to what it proxies (L.resolveLocalStream).
	const httpServers = new Map();
	class HttpServer extends N.net.Server {
		constructor(opts, handler) {
			if (typeof opts === "function") [handler, opts] = [opts, {}];
			super({ ...opts, allowHalfOpen: true });
			if (handler) this.on("request", handler);
			this.on("listening", () => httpServers.set(this._port, this));
			this.on("close", () => {
				for (const [port, srv] of httpServers) if (srv === this) httpServers.delete(port);
			});
			Object.assign(this, { timeout: opts?.timeout ?? 0, keepAliveTimeout: opts?.keepAliveTimeout ?? 5000, headersTimeout: opts?.headersTimeout ?? 60000, requestTimeout: opts?.requestTimeout ?? 300000, maxHeadersCount: null, maxRequestsPerSocket: 0 });
			this.on("connection", (s) => serve(this, s));
		}
		close(cb) {
			super.close(cb);
			this.closeIdleConnections();
			return this;
		}
		closeAllConnections() {
			for (const s of [...this._conns]) s.destroy();
		}
		closeIdleConnections() {
			for (const s of [...this._conns]) if (s._isIdle?.()) s.destroySoon();
		}
		setTimeout(ms, cb) {
			this.timeout = ms;
			if (cb) this.on("timeout", cb);
			return this;
		}
	}
	// The address a plugin's own loopback proxy serves `src` from. AltPlay
	// plays the listener's server through a node:http proxy on 127.0.0.1
	// (Chromium stalls on its server); Tidalfast's engine fetches the
	// stream itself, so the proxy is asked, with a request that goes
	// nowhere, which address it would fetch: the one fetch its handler
	// makes at once. Null when `src` is not such a proxy or it does not
	// answer that way.
	L.resolveLocalStream = (src) => {
		let u;
		try {
			u = new URL(String(src));
		} catch {
			return null;
		}
		if (u.protocol !== "http:" || !["localhost", "127.0.0.1", "[::1]"].includes(u.hostname)) return null;
		const srv = httpServers.get(Number(u.port || 80));
		if (!srv || srv.listenerCount("request") === 0) return null;
		const sock = new EventEmitter();
		Object.assign(sock, { write: (_bytes, _encoding, done) => (done?.(), true), end() {}, destroy() {}, setTimeout() {}, setNoDelay() {}, setKeepAlive() {}, remoteAddress: "127.0.0.1", remotePort: 0, localAddress: "127.0.0.1", localPort: Number(u.port || 80), writable: true });
		const req = new IncomingMessage(sock);
		Object.assign(req, { method: "GET", url: u.pathname + u.search });
		req.headers = { host: u.host };
		req.rawHeaders = ["Host", u.host];
		const res = new ServerResponse(req);
		res.assignSocket(sock);
		const seen = [];
		const prev = L.captureFetch;
		L.captureFetch = seen;
		try {
			srv.emit("request", req, res);
		} catch {
		} finally {
			L.captureFetch = prev;
		}
		req.complete = true;
		req.push(null);
		nextTick(() => res._over());
		const [only] = seen;
		return seen.length === 1 && only.method === "GET" && /^https?:\/\//i.test(only.url) ? only.url : null;
	};
	class Agent extends EventEmitter {
		constructor(options) {
			super();
			this.options = { __proto__: null, noDelay: true, path: null, ...options };
			Object.assign(this, { requests: {}, sockets: {}, freeSockets: {}, keepAliveMsecs: options?.keepAliveMsecs ?? 1000, keepAlive: options?.keepAlive ?? false, maxSockets: options?.maxSockets ?? Infinity, maxFreeSockets: options?.maxFreeSockets ?? 256, scheduling: options?.scheduling ?? "lifo", maxTotalSockets: options?.maxTotalSockets ?? Infinity, totalSocketCount: 0 });
		}
		getName(o = {}) {
			return `${o.host ?? "localhost"}:${o.port ?? ""}:${o.localAddress ?? ""}`;
		}
		destroy() {}
	}
	class HttpAgent extends Agent {
		constructor(o) {
			super(o);
			this.defaultPort = 80;
			this.protocol = "http:";
		}
	}
	class HttpsAgent extends Agent {
		constructor(o) {
			super(o);
			this.defaultPort = 443;
			this.protocol = "https:";
			this.maxCachedSessions = this.options.maxCachedSessions ?? 100;
		}
	}
	Object.defineProperty(HttpAgent, "name", { value: "Agent" });
	Object.defineProperty(HttpsAgent, "name", { value: "Agent" });
	const kept = { keepAlive: true, scheduling: "lifo", timeout: 0 };
	const request = requestOf("http");
	N.http = {
		_connectionListener: undefined,
		METHODS: ["ACL", "BIND", "CHECKOUT", "CONNECT", "COPY", "DELETE", "GET", "HEAD", "LINK", "LOCK", "M-SEARCH", "MERGE", "MKACTIVITY", "MKCALENDAR", "MKCOL", "MOVE", "NOTIFY", "OPTIONS", "PATCH", "POST", "PROPFIND", "PROPPATCH", "PURGE", "PUT", "QUERY", "REBIND", "REPORT", "SEARCH", "SOURCE", "SUBSCRIBE", "TRACE", "UNBIND", "UNLINK", "UNLOCK", "UNSUBSCRIBE"],
		STATUS_CODES,
		Agent: HttpAgent,
		ClientRequest,
		IncomingMessage,
		OutgoingMessage,
		Server: HttpServer,
		ServerResponse,
		createServer: (o, h) => new HttpServer(o, h),
		validateHeaderName,
		validateHeaderValue,
		get: getOf(request),
		request,
		setMaxIdleHTTPParsers() {},
		maxHeaderSize: HEAD_MAX,
		globalAgent: new HttpAgent(kept),
	};
	delete N.http._connectionListener;
	const secure = requestOf("https");
	const noTls = () => {
		throw new Error("https.createServer (TLS servers) is not available to plugins in Tidalfast");
	};
	N.https = { Agent: HttpsAgent, globalAgent: new HttpsAgent(kept), Server: undefined, createServer: noTls, get: getOf(secure), request: secure };
})();
