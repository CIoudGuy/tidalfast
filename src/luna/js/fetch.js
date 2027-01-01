// Blobs, headers, the bodies of requests and responses, form data and
// `fetch`, as the File API, Fetch and XMLHttpRequest standards have them.
// Loaded after streams.js, for plugin code, forked processes, workers and
// plugin windows alike. The requests themselves are src/luna/fetch.rs.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { callOp, callOpAsync, toU8, utf8enc } = L;
	const { AbortController, DOMException, URL, URLSearchParams } = g;
	const EMPTY = new Uint8Array(0);
	const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
	const own = (obj, key, value) => Object.defineProperty(obj, key, { value });
	// Getters on the prototype that read an object's own state.
	const reads = (C, key, names) => {
		for (const name of names)
			Object.defineProperty(C.prototype, name, {
				get() {
					return this[key][name];
				},
				enumerable: true,
				configurable: true,
			});
	};
	// Bytes as text: a mark at the start is not part of it.
	const words = (bytes) => L.utf8dec(bytes.length >= 3 && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? bytes.subarray(3) : bytes);

	// ---------------------------------------------------------------- Blob
	let bytesOf;
	class Blob {
		#bytes;
		#type;
		static {
			bytesOf = (blob) => blob.#bytes;
		}
		constructor(parts, opts) {
			if (parts !== undefined && typeof parts?.[Symbol.iterator] !== "function") throw new TypeError(`Failed to construct '${new.target.name}': The provided value cannot be converted to a sequence.`);
			if (typeof parts === "string") throw new TypeError(`Failed to construct '${new.target.name}': The provided value cannot be converted to a sequence.`);
			const list = [];
			for (const p of parts ?? []) list.push(p instanceof Blob ? p.#bytes : p instanceof ArrayBuffer || ArrayBuffer.isView(p) ? toU8(p) : utf8enc(String(p)));
			this.#bytes = new Uint8Array(list.reduce((n, p) => n + p.length, 0));
			let at = 0;
			for (const p of list) {
				this.#bytes.set(p, at);
				at += p.length;
			}
			const type = String(opts?.type ?? "");
			this.#type = /^[\x20-\x7e]*$/.test(type) ? type.toLowerCase() : "";
		}
		get size() {
			return this.#bytes.length;
		}
		get type() {
			return this.#type;
		}
		stream() {
			return streamOver(this.#bytes);
		}
		async text() {
			return words(this.#bytes);
		}
		async arrayBuffer() {
			return this.#bytes.slice().buffer;
		}
		async bytes() {
			return this.#bytes.slice();
		}
		slice(start, end, type) {
			return new Blob([this.#bytes.subarray(...range(start ?? 0, end ?? this.size, this.size))], { type });
		}
	}
	const range = (start, end, size) => {
		const at = (n) => (n < 0 ? Math.max(size + n, 0) : Math.min(n, size));
		const [a, b] = [at(Math.trunc(Number(start)) || 0), at(Math.trunc(Number(end)) || 0)];
		return [a, Math.max(a, b)];
	};
	const streamOver = (bytes) => {
		let left = bytes.length > 0;
		return new g.ReadableStream(
			{
				type: "bytes",
				pull(c) {
					if (left) {
						left = false;
						c.enqueue(bytes.slice());
					} else {
						c.close();
						c.byobRequest?.respond(0);
					}
				},
			},
			{ highWaterMark: 0 },
		);
	};
	class File extends Blob {
		#name;
		#modified;
		constructor(parts, name, opts) {
			if (arguments.length < 2) throw new TypeError(`Failed to construct 'File': 2 arguments required, but only ${arguments.length} present.`);
			super(parts, opts);
			this.#name = String(name);
			this.#modified = opts?.lastModified === undefined ? Date.now() : Math.trunc(Number(opts.lastModified)) || 0;
		}
		get name() {
			return this.#name;
		}
		get lastModified() {
			return this.#modified;
		}
		get lastModifiedDate() {
			return new Date(this.#modified);
		}
		get webkitRelativePath() {
			return "";
		}
	}
	tag(Blob, "Blob");
	tag(File, "File");
	g.Blob = Blob;
	g.File = File;
	L.blobBytes = bytesOf;

	// ---------------------------------------------------------------- Headers
	class Headers {
		#h = new Map();
		#cookies = [];
		constructor(init) {
			if (init === undefined) return;
			if (init === null || typeof init !== "object") throw new TypeError("Failed to construct 'Headers': The provided value is not of type '(record<ByteString, ByteString> or sequence<sequence<ByteString>>)'.");
			if (typeof init[Symbol.iterator] === "function") {
				for (const pair of init) {
					const [k, v, ...more] = pair;
					if (v === undefined || more.length) throw new TypeError("Failed to construct 'Headers': Invalid value");
					this.append(k, v);
				}
			} else for (const k of Object.keys(init)) this.append(k, init[k]);
		}
		static #name(k, what) {
			k = String(k);
			if (!/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(k)) throw new TypeError(`Failed to execute '${what}' on 'Headers': Invalid name`);
			return k.toLowerCase();
		}
		static #value(v) {
			return String(v).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
		}
		append(k, v) {
			k = Headers.#name(k, "append");
			v = Headers.#value(v);
			if (k === "set-cookie") this.#cookies.push(v);
			const old = this.#h.get(k);
			this.#h.set(k, old === undefined ? v : `${old}, ${v}`);
		}
		set(k, v) {
			k = Headers.#name(k, "set");
			v = Headers.#value(v);
			if (k === "set-cookie") this.#cookies = [v];
			this.#h.set(k, v);
		}
		get(k) {
			return this.#h.get(Headers.#name(k, "get")) ?? null;
		}
		has(k) {
			return this.#h.has(Headers.#name(k, "has"));
		}
		delete(k) {
			k = Headers.#name(k, "delete");
			if (k === "set-cookie") this.#cookies = [];
			this.#h.delete(k);
		}
		// Sorted by name, each Set-Cookie on its own, as the Fetch standard
		// iterates them.
		#list() {
			const out = [];
			for (const k of [...this.#h.keys()].sort()) {
				if (k === "set-cookie") for (const c of this.#cookies) out.push([k, c]);
				else out.push([k, this.#h.get(k)]);
			}
			return out;
		}
		forEach(cb, t) {
			for (const [k, v] of this.#list()) cb.call(t, v, k, this);
		}
		*keys() {
			for (const e of this.#list()) yield e[0];
		}
		*values() {
			for (const e of this.#list()) yield e[1];
		}
		*entries() {
			yield* this.#list();
		}
		getSetCookie() {
			return this.#cookies.slice();
		}
		[Symbol.iterator]() {
			return this.entries();
		}
	}
	tag(Headers, "Headers");
	g.Headers = Headers;

	// ---------------------------------------------------------------- FormData
	// An entry's value is a string or a File (a Blob becomes a File named
	// "blob"), as the standard's form data has them.
	const formValue = (v, name) => {
		if (v instanceof Blob) return v instanceof File && name === undefined ? v : new File([v], name ?? (v instanceof File ? v.name : "blob"), { type: v.type, lastModified: v.lastModified });
		return String(v);
	};
	const E = Symbol("entries");
	class FormData {
		constructor(form, submitter) {
			Object.defineProperty(this, E, { value: [], writable: true });
			if (form === undefined || form === null) return;
			if (form.localName !== "form") throw new TypeError("Failed to construct 'FormData': parameter 1 is not of type 'HTMLFormElement'.");
			for (const el of form.elements ?? form.querySelectorAll("input, select, textarea, button")) {
				const name = el.getAttribute?.("name");
				if (!name || el.disabled || el.closest?.("datalist")) continue;
				const type = el.localName === "input" ? el.type : el.localName;
				if (["button", "reset", "image"].includes(type) || ((type === "submit" || el.localName === "button") && el !== submitter)) continue;
				if ((type === "checkbox" || type === "radio") && !el.checked) continue;
				if (el.localName === "select") {
					for (const o of el.querySelectorAll("option")) if (o.selected && !o.disabled) this.append(name, o.value);
					continue;
				}
				if (type === "file") {
					const files = el.files ?? [];
					if (!files.length) this.append(name, new File([], "", { type: "application/octet-stream" }));
					for (const f of files) this.append(name, f);
					continue;
				}
				this.append(name, el.value);
			}
		}
		append(k, v, filename) {
			if (filename !== undefined && !(v instanceof Blob)) throw new TypeError("Failed to execute 'append' on 'FormData': parameter 2 is not of type 'Blob'.");
			this[E].push([String(k), formValue(v, filename)]);
		}
		set(k, v, filename) {
			k = String(k);
			const i = this[E].findIndex((e) => e[0] === k);
			const entry = [k, formValue(v, filename)];
			if (i < 0) this[E].push(entry);
			else this[E] = this[E].filter((e, j) => j === i || e[0] !== k).map((e, j) => (j === i ? entry : e));
		}
		get(k) {
			return this[E].find((e) => e[0] === String(k))?.[1] ?? null;
		}
		getAll(k) {
			return this[E].filter((e) => e[0] === String(k)).map((e) => e[1]);
		}
		has(k) {
			return this[E].some((e) => e[0] === String(k));
		}
		delete(k) {
			this[E] = this[E].filter((e) => e[0] !== String(k));
		}
		forEach(cb, t) {
			for (const [k, v] of this[E].slice()) cb.call(t, v, k, this);
		}
		*keys() {
			for (const e of this[E].slice()) yield e[0];
		}
		*values() {
			for (const e of this[E].slice()) yield e[1];
		}
		*entries() {
			for (const e of this[E].slice()) yield e.slice();
		}
		[Symbol.iterator]() {
			return this.entries();
		}
	}
	tag(FormData, "FormData");
	g.FormData = FormData;
	const LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
	// Form data as `multipart/form-data` bytes, as Chromium writes it.
	const multipart = (form) => {
		const boundary = `----WebKitFormBoundary${Array.from(L.randomBytes(16), (b) => LETTERS[b % LETTERS.length]).join("")}`;
		const lines = (s) => s.replace(/\r\n|\r|\n/g, "\r\n");
		const quote = (s) => s.replace(/\r/g, "%0D").replace(/\n/g, "%0A").replace(/"/g, "%22");
		const parts = [];
		for (const [k, v] of form[E]) {
			const head = `--${boundary}\r\nContent-Disposition: form-data; name="${quote(lines(k))}"`;
			if (typeof v === "string") parts.push(`${head}\r\n\r\n${lines(v)}\r\n`);
			else parts.push(`${head}; filename="${quote(v.name)}"\r\nContent-Type: ${v.type || "application/octet-stream"}\r\n\r\n`, v, "\r\n");
		}
		parts.push(`--${boundary}--\r\n`);
		return { bytes: bytesOf(new Blob(parts)), type: `multipart/form-data; boundary=${boundary}` };
	};
	const indexOf = (bytes, what, from) => {
		for (let i = bytes.indexOf(what[0], from); i >= 0 && i + what.length <= bytes.length; i = bytes.indexOf(what[0], i + 1)) {
			let n = 1;
			while (n < what.length && bytes[i + n] === what[n]) n++;
			if (n === what.length) return i;
		}
		return -1;
	};
	const parseMultipart = (bytes, boundary) => {
		const form = new FormData();
		const mark = utf8enc(`--${boundary}`);
		const next = utf8enc(`\r\n--${boundary}`);
		const gap = utf8enc("\r\n\r\n");
		let at = indexOf(bytes, mark, 0);
		if (at < 0) return null;
		at += mark.length;
		while (!(bytes[at] === 45 && bytes[at + 1] === 45)) {
			const start = indexOf(bytes, gap, at);
			const end = start < 0 ? -1 : indexOf(bytes, next, start + 2);
			if (end < 0) return null;
			const head = L.utf8dec(bytes.subarray(at, start));
			const about = /^content-disposition:\s*form-data\s*;(.*)$/im.exec(head)?.[1] ?? "";
			const said = (k) => new RegExp(`(?:^|;)\\s*${k}="([^"]*)"`, "i").exec(about)?.[1].replace(/%22/g, '"').replace(/%0D/g, "\r").replace(/%0A/g, "\n");
			const name = said("name");
			if (name === undefined) return null;
			const file = said("filename");
			const value = bytes.subarray(Math.min(start + 4, end), end);
			if (file === undefined) form.append(name, L.utf8dec(value));
			else form.append(name, new File([value], file, { type: /^content-type:\s*(.*?)\s*$/im.exec(head)?.[1] ?? "text/plain" }));
			at = end + next.length;
		}
		return form;
	};

	// ---------------------------------------------------------------- bodies
	// A fetched body nobody reads goes with its response, as Chromium drops
	// an unread body with its response. The registry holds an unregister
	// token strongly, so the token is an object of its own.
	const unread = typeof g.FinalizationRegistry === "function" ? new g.FinalizationRegistry((token) => L.fetchDrop?.(token)) : null;
	// The network's own errors come with a code ("ECONNREFUSED: ..."): a
	// page hears only that it failed. A refusal by the app says why.
	const failure = (err, text = "Failed to fetch") => {
		const m = /^(E[A-Z]+): /.exec(String(err?.message ?? err));
		if (m === null) return new TypeError(String(err?.message ?? err));
		const cause = Object.assign(new Error(err.message), { code: m[1] });
		return new TypeError(text, { cause });
	};
	// What a request or response carries: nothing, bytes, a body still
	// arriving (`live`, its token in src/luna/fetch.rs), or a stream.
	class Body {
		isNull = false;
		bytes = null;
		live = undefined;
		stream = null;
		used = false;
		#key = undefined;
		#signal = undefined;
		#stopped = null;
		#controller = null;
		static none() {
			const b = new Body();
			b.isNull = true;
			return b;
		}
		static of(bytes) {
			const b = new Body();
			b.bytes = bytes;
			return b;
		}
		static over(stream) {
			const b = new Body();
			b.stream = stream;
			return b;
		}
		static arriving(token) {
			const b = new Body();
			b.live = token;
			b.#key = {};
			unread?.register(b, token, b.#key);
			return b;
		}
		// Aborting the fetch cuts its answer's body off too, here or not.
		until(signal) {
			const ref = typeof g.WeakRef === "function" ? new g.WeakRef(this) : { deref: () => this };
			const onAbort = () => ref.deref()?.#abort(signal.reason);
			signal.addEventListener("abort", onAbort, { once: true });
			this.#signal = () => signal.removeEventListener("abort", onAbort);
			return this;
		}
		#abort(reason) {
			if (this.#stopped !== null) return;
			this.#stopped = { reason };
			this.#controller?.error(reason);
			this.drop();
		}
		// Takes the token out: its body is somebody's or nobody's now.
		#release() {
			const token = this.live;
			this.live = undefined;
			if (this.#key !== undefined) unread?.unregister(this.#key);
			this.#key = undefined;
			return token;
		}
		#done() {
			this.#signal?.();
			this.#signal = undefined;
		}
		drop() {
			this.#done();
			if (this.live !== undefined) L.fetchDrop?.(this.#release());
		}
		get isUsed() {
			return !this.isNull && (this.stream !== null ? L.streams.isDisturbed(this.stream) : this.used);
		}
		get isLocked() {
			return this.stream !== null && this.stream.locked;
		}
		// All of it, once: `mine` when nobody else holds the buffer.
		async all() {
			this.used = true;
			if (this.stream !== null) return { bytes: await L.streams.bytes(this.stream), mine: false };
			if (this.#signal !== undefined) await null;
			if (this.#stopped !== null) throw this.#stopped.reason;
			if (this.live === undefined) {
				this.#done();
				return { bytes: this.bytes ?? EMPTY, mine: false };
			}
			let out;
			// The token stays until the rest is here, so an abort can end it.
			const token = this.live;
			try {
				out = await callOpAsync("fetch.rest", { token });
			} catch (err) {
				throw this.#stopped !== null ? this.#stopped.reason : failure(err);
			} finally {
				this.#release();
				this.#done();
			}
			if (typeof out.file !== "string") return { bytes: L.b64dec(out.body), mine: true };
			if (this.#stopped !== null) {
				L.fetchDrop?.(out.file);
				throw this.#stopped.reason;
			}
			return { bytes: new Uint8Array(L.fetchTake(out.file)), mine: true };
		}
		open() {
			if (this.isNull || this.stream !== null) return this.stream;
			if (this.used) {
				// Read already: a stream that is over and says so.
				this.stream = streamOver(EMPTY);
				this.stream.cancel();
				return this.stream;
			}
			if (this.live === undefined && this.#stopped === null) return (this.stream = streamOver(this.bytes));
			this.stream = new g.ReadableStream(
				{
					type: "bytes",
					start: (c) => {
						this.#controller = c;
						if (this.#stopped !== null) c.error(this.#stopped.reason);
					},
					pull: async (c) => {
						let more;
						try {
							more = this.live !== undefined && (await callOpAsync("fetch.more", { token: this.live }));
						} catch (err) {
							this.#release();
							this.#done();
							throw this.#stopped !== null ? this.#stopped.reason : failure(err, "network error");
						}
						if (this.#stopped !== null) return;
						if (more) c.enqueue(new Uint8Array(L.fetchTake(this.live)));
						else {
							this.#release();
							this.#done();
							c.close();
							c.byobRequest?.respond(0);
						}
					},
					cancel: () => this.drop(),
				},
				{ highWaterMark: 0 },
			);
			return this.stream;
		}
		// Another one with the same content.
		twin() {
			if (this.isNull) return Body.none();
			if (this.stream === null && this.live === undefined) return Body.of(this.bytes);
			const [a, b] = this.open().tee();
			this.stream = a;
			return Body.over(b);
		}
	}
	// A body as a plugin gives it, and the content type it brings along.
	const bodyOf = (v, what) => {
		if (v === undefined || v === null) return [Body.none(), null];
		if (v instanceof Blob) return [Body.of(bytesOf(v)), v.type || null];
		if (v instanceof URLSearchParams) return [Body.of(utf8enc(v.toString())), "application/x-www-form-urlencoded;charset=UTF-8"];
		if (v instanceof FormData) {
			const { bytes, type } = multipart(v);
			return [Body.of(bytes), type];
		}
		if (L.streams.isStream(v)) {
			if (v.locked || L.streams.isDisturbed(v)) throw new TypeError(`Failed to construct '${what}': ${what} body object should not be disturbed or locked`);
			return [Body.over(v), null];
		}
		if (v instanceof ArrayBuffer || ArrayBuffer.isView(v)) return [Body.of(new Uint8Array(toU8(v))), null];
		return [Body.of(utf8enc(String(v))), "text/plain;charset=UTF-8"];
	};
	const typeOf = (headers) => headers.get("content-type") ?? "";
	const readers = {
		async arrayBuffer({ bytes, mine }) {
			return mine && bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength ? bytes.buffer : bytes.slice().buffer;
		},
		async blob({ bytes }, headers) {
			// The type as a MIME type is written.
			const m = /^\s*([^\s/;]+\/[^\s;]+)\s*(;.*)?$/.exec(typeOf(headers));
			return new Blob([bytes], { type: m ? m[1] + (m[2] ?? "").replace(/\s*;\s*/g, ";").trim() : "" });
		},
		async bytes({ bytes }) {
			return new Uint8Array(bytes);
		},
		async formData({ bytes }, headers) {
			const type = typeOf(headers);
			if (/^\s*multipart\/form-data\b/i.test(type)) {
				const form = parseMultipart(bytes, /;\s*boundary=(?:"([^"]*)"|([^\s;]+))/i.exec(type)?.slice(1).find((v) => v !== undefined) ?? "");
				if (form !== null) return form;
			} else if (/^\s*application\/x-www-form-urlencoded\b/i.test(type)) {
				const form = new FormData();
				for (const [k, v] of new URLSearchParams(L.utf8dec(bytes))) form.append(k, v);
				return form;
			}
			throw new TypeError("Failed to fetch");
		},
		async json({ bytes }) {
			return JSON.parse(words(bytes));
		},
		async text({ bytes }) {
			return words(bytes);
		},
	};
	// The members Request and Response share; `key` is where their state is.
	const carriesBody = (C, key) => {
		const what = C.name;
		for (const [name, read] of Object.entries(readers)) {
			const member = {
				async [name]() {
					const { body, headers } = this[key];
					if (body.isUsed) throw new TypeError(`Failed to execute '${name}' on '${what}': body stream already read`);
					if (body.isLocked) throw new TypeError(`Failed to execute '${name}' on '${what}': body stream is locked`);
					return read(await body.all(), headers);
				},
			};
			Object.defineProperty(C.prototype, name, { value: member[name], writable: true, enumerable: true, configurable: true });
		}
		Object.defineProperty(C.prototype, "body", {
			get() {
				return this[key].body.open();
			},
			enumerable: true,
			configurable: true,
		});
		Object.defineProperty(C.prototype, "bodyUsed", {
			get() {
				return this[key].body.isUsed;
			},
			enumerable: true,
			configurable: true,
		});
	};
	const twinOf = (body, what) => {
		if (body.isUsed || body.isLocked) throw new TypeError(`Failed to execute 'clone' on '${what}': ${what} body is already used`);
		return body.twin();
	};

	// ---------------------------------------------------------------- Response
	const NO_BODY = new Set([101, 103, 204, 205, 304]);
	const P = Symbol("response");
	const respond = (state) => own(Object.create(Response.prototype), P, { type: "default", url: "", redirected: false, status: 200, statusText: "", headers: new Headers(), body: Body.none(), ...state });
	class Response {
		constructor(body, init) {
			const status = init?.status === undefined ? 200 : Math.trunc(Number(init.status)) || 0;
			if (status < 200 || status > 599) throw new RangeError(`Failed to construct 'Response': The status provided (${status}) is outside the range [200, 599].`);
			const headers = new Headers(init?.headers ?? undefined);
			const [content, type] = bodyOf(body, "Response");
			if (!content.isNull && NO_BODY.has(status)) throw new TypeError("Failed to construct 'Response': Response with null body status cannot have body");
			if (type !== null && !headers.has("content-type")) headers.set("content-type", type);
			own(this, P, { type: "default", url: "", redirected: false, status, statusText: String(init?.statusText ?? ""), headers, body: content });
		}
		get ok() {
			return this[P].status >= 200 && this[P].status < 300;
		}
		clone() {
			const s = this[P];
			return respond({ ...s, headers: new Headers(s.headers), body: twinOf(s.body, "Response") });
		}
		static json(data, init) {
			const text = JSON.stringify(data);
			if (text === undefined) throw new TypeError("Failed to execute 'json' on 'Response': The data is not JSON serializable");
			const headers = new Headers(init?.headers ?? undefined);
			if (!headers.has("content-type")) headers.set("content-type", "application/json");
			return new Response(text, { status: init?.status, statusText: init?.statusText, headers });
		}
		static error() {
			return respond({ type: "error", status: 0 });
		}
		static redirect(url, status = 302) {
			const { href } = new URL(url, g.location?.href);
			if (![301, 302, 303, 307, 308].includes(status)) throw new RangeError("Failed to execute 'redirect' on 'Response': Invalid status code");
			return respond({ status, headers: new Headers({ location: href }) });
		}
	}
	reads(Response, P, ["type", "url", "redirected", "status", "statusText", "headers"]);
	carriesBody(Response, P);
	tag(Response, "Response");
	g.Response = Response;

	// ---------------------------------------------------------------- Request
	const Q = Symbol("request");
	const PLAIN = { mode: "cors", credentials: "same-origin", cache: "default", redirect: "follow", referrer: "about:client", referrerPolicy: "", integrity: "", keepalive: false };
	class Request {
		constructor(input, init) {
			if (arguments.length === 0) throw new TypeError("Failed to construct 'Request': 1 argument required, but only 0 present.");
			init ??= {};
			const from = input instanceof Request ? input[Q] : null;
			let url;
			if (from) url = from.url;
			else {
				try {
					url = new URL(String(input), g.location?.href).href;
				} catch {
					throw new TypeError(`Failed to construct 'Request': Failed to parse URL from ${String(input)}`);
				}
			}
			const m = String(init.method ?? from?.method ?? "GET");
			if (/^(connect|trace|track)$/i.test(m) || !/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(m)) throw new TypeError(`Failed to construct 'Request': '${m}' ${/^\w+$/.test(m) ? "HTTP method is unsupported" : "is not a valid HTTP method"}.`);
			const method = /^(delete|get|head|options|post|put)$/i.test(m) ? m.toUpperCase() : /^patch$/i.test(m) ? "PATCH" : m;
			const headers = new Headers(init.headers ?? from?.headers);
			const given = init.body !== undefined && init.body !== null;
			if ((given || (from !== null && !from.body.isNull)) && (method === "GET" || method === "HEAD")) throw new TypeError("Failed to construct 'Request': Request with GET/HEAD method cannot have body.");
			let body = Body.none();
			if (given) {
				let type;
				[body, type] = bodyOf(init.body, "Request");
				if (type !== null && !headers.has("content-type")) headers.set("content-type", type);
			} else if (from !== null && !from.body.isNull) {
				// The body moves to the new request.
				if (from.body.isUsed || from.body.isLocked) throw new TypeError("Failed to construct 'Request': Cannot construct a Request with a Request object that has already been used.");
				body = from.body;
				from.body = Body.of(EMPTY);
				from.body.used = true;
			}
			const signal = (init.signal !== undefined ? init.signal : from?.signal) ?? new AbortController().signal;
			const state = { url, method, headers, body, signal, destination: "", duplex: "half", isHistoryNavigation: false, isReloadNavigation: false, priority: init.priority ?? "auto" };
			for (const k of Object.keys(PLAIN)) state[k] = init[k] ?? from?.[k] ?? PLAIN[k];
			state.keepalive = !!state.keepalive;
			own(this, Q, state);
		}
		clone() {
			const s = this[Q];
			return own(Object.create(Request.prototype), Q, { ...s, headers: new Headers(s.headers), body: twinOf(s.body, "Request") });
		}
	}
	reads(Request, Q, ["url", "method", "headers", "signal", "destination", "duplex", "isHistoryNavigation", "isReloadNavigation", ...Object.keys(PLAIN)]);
	carriesBody(Request, Q);
	tag(Request, "Request");
	g.Request = Request;

	// ---------------------------------------------------------------- fetch
	// The requests that change the signed-in account: not a read, to TIDAL's
	// API, as the account (`TidalApi.getAuthHeaders()`).
	L.isAccountWrite = (method, url, headers) => {
		if (/^(GET|HEAD|OPTIONS)$/.test(method)) return false;
		let u;
		try {
			u = new URL(url);
		} catch {
			return false;
		}
		// v1, and v2's playlist folders (`/v2/my-collection/...`).
		if (u.protocol !== "https:" || !/^(desktop|api|listen)\.tidal\.com$/.test(u.hostname) || !(u.pathname.startsWith("/v1/") || u.pathname.startsWith("/v2/my-collection/"))) return false;
		return Object.entries(headers).some(([k, v]) => k.toLowerCase() === "authorization" && v === "Bearer tidalfast-account");
	};
	// A call to TIDAL's official API as the signed-in account: the app makes
	// it with its own session, once the user allowed that plugin (permits.rs).
	L.isOpenApiCall = (url, headers) => {
		let u;
		try {
			u = new URL(url);
		} catch {
			return false;
		}
		// Home's feed and home page view-all sections are on TIDAL's own API, behind the same permission.
		const homeFeed =
			u.protocol === "https:" &&
			/^(desktop|api|listen)\.tidal\.com$/.test(u.hostname) &&
			(/^\/v2\/home\/feed\/[^/]+$/.test(u.pathname) ||
				(/^\/v2\/home\/pages\/[^/]+\/view-all$/.test(u.pathname) && !/(?:\.\.|%2e|%2f|%5c|;)/i.test(u.pathname)));
		if (!homeFeed && (u.protocol !== "https:" || u.host !== "openapi.tidal.com" || !u.pathname.startsWith("/v2/"))) return false;
		return Object.entries(headers).some(([k, v]) => k.toLowerCase() === "authorization" && v === "Bearer tidalfast-account");
	};
	// Headers a page cannot set: the connection's own.
	const NOT_SENT = new Set(["accept-encoding", "connection", "content-length", "expect", "host", "keep-alive", "te", "trailer", "transfer-encoding", "upgrade"]);
	let calls = 0;
	let context;
	// Nobody wants an answer's body, or the connection it was upgraded to.
	const forget = (res) => {
		const token = res.live ?? res.upgraded;
		if (token !== undefined) L.fetchDrop?.(token);
	};
	L.forgetAnswer = forget;
	// One request as the network answers it, a body still arriving as
	// `live`: what `fetch` and Node's `http` and `https` (node.js) are built
	// on. `owner`: the plugin a library call fetches for, taken as that call
	// began (`TidalApi.fetch` awaits the account's headers first, and after
	// an await only the library's own code is on the stack).
	const request = async (owner, { url, method, headers, body, redirect, signal, upgrade }) => {
		// L.resolveLocalStream asking a plugin's proxy what it fetches.
		if (L.captureFetch) {
			L.captureFetch.push({ url, method });
			throw new DOMException("The operation was aborted.", "AbortError");
		}
		// Local playback probes must never fall through to the real network or
		// TIDAL API unintercepted: abort immediately if native fetch is reached.
		if (L.localPlaybackProbes?.has(url) || Object.entries(headers).some(([k, v]) => k.toLowerCase() === "x-tidal-streamingsessionid" && v === "tidalfast-local")) {
			throw new DOMException("Unintercepted local playback probe aborted", "AbortError");
		}
		// If a plugin's `fetch` or `L.fetchAs` call was routed through another
		// plugin's `window.fetch` wrapper that forwarded the same `(url, method)`
		// (synchronously or after `await`s), consume the single-use handoff and
		// unwind the wrapper's stack frame so the runtime attributes prompts and
		// requests to the original caller instead of the wrapper.
		const delegatedOwner = owner === undefined ? takeFetchHandoff(url, method, isAccountAuthValue(headers)) : null;
		const plugin = delegatedOwner ?? L.pluginFromStack() ?? owner ?? L.running ?? null;
		// Unwind any passive `window.fetch` wrapper frame before permission
		// checks run so `who.acting()` attributes the prompt to `plugin`.
		if (delegatedOwner) await Promise.resolve();
		if (signal?.aborted) throw signal.reason;
		// A write to the signed-in account (playlist-tools removing
		// duplicates) goes ahead only after the user said yes to that plugin;
		// the runtime checks the answer again before the host carries it out.
		if (L.isAccountWrite(method, url, headers) && !(await L.allowAccountWrite(plugin, method, url))) {
			throw new TypeError("fetch failed: you did not allow this plugin to change your TIDAL account");
		}
		if (L.isOpenApiCall(url, headers) && !(await L.allowOpenApi(plugin))) {
			throw new TypeError("fetch failed: you did not allow this plugin to use TIDAL's official API as your account");
		}
		let bytes = null;
		if (body && !body.isNull) bytes = body.stream === null && body.live === undefined ? body.bytes : (await body.all()).bytes;
		if (signal?.aborted) throw signal.reason;
		context ??= Array.from(L.randomBytes(8), (b) => b.toString(16).padStart(2, "0")).join("");
		const call = `${context}-${++calls}`;
		const work = callOpAsync("fetch", { plugin, own: plugin !== null && L.turnNow() === plugin, call, url, method, headers, body: bytes === null ? null : L.b64enc(bytes), redirect, upgrade });
		if (!signal) return work;
		if (signal.aborted) {
			callOp("fetch.abort", { call });
			work.then(forget, () => {});
			throw signal.reason;
		}
		return new Promise((resolve, reject) => {
			const onAbort = () => {
				callOp("fetch.abort", { call });
				// It may have been answered just now: nobody gets its body.
				work.then(forget, () => {});
				reject(signal.reason);
			};
			const settle = (fn) => (v) => {
				signal.removeEventListener("abort", onAbort);
				fn(v);
			};
			signal.addEventListener("abort", onAbort, { once: true });
			work.then(settle(resolve), settle(reject));
		});
	};
	L.request = request;
	// A `data:` address's type and bytes, or null.
	L.dataUrl = (url) => {
		// Cut by hand: a pattern that walks the whole address keeps a step back
		// for every character, which a large one has no memory for.
		url = String(url);
		const comma = url.indexOf(",");
		if (comma < 0 || !/^data:/i.test(url)) return null;
		const hash = url.indexOf("#", comma);
		const head = url.slice(5, comma);
		const data = url.slice(comma + 1, hash < 0 ? url.length : hash);
		const packed = /;\s*base64\s*$/i.test(head);
		let type = head.replace(/;\s*base64\s*$/i, "").trim();
		if (type.startsWith(";")) type = `text/plain${type}`;
		if (!/^[^\s/;]+\/[^\s;]+/.test(type)) type = "text/plain;charset=US-ASCII";
		// A picture's address runs to megabytes, so nothing here is kept per
		// byte: escapes are undone in place, and base64 without any is read as
		// it is written.
		const escaped = data.includes("%");
		let bytes = packed && !escaped ? null : utf8enc(data);
		if (escaped) {
			const hex = (c) => (c >= 48 && c <= 57 ? c - 48 : (c | 32) >= 97 && (c | 32) <= 102 ? (c | 32) - 87 : -1);
			let n = 0;
			for (let i = 0; i < bytes.length; i++, n++) {
				const high = bytes[i] === 37 ? hex(bytes[i + 1]) : -1;
				const low = high < 0 ? -1 : hex(bytes[i + 2]);
				if (low >= 0) {
					bytes[n] = high * 16 + low;
					i += 2;
				} else bytes[n] = bytes[i];
			}
			bytes = bytes.subarray(0, n);
		}
		if (packed) {
			const plain = (bytes === null ? data : L.utf8dec(bytes)).replace(/[\t\n\f\r ]/g, "").replace(/=+$/, "");
			if (/[^A-Za-z0-9+/]/.test(plain) || plain.length % 4 === 1) return null;
			bytes = L.b64dec(plain + "===".slice((plain.length + 3) % 4));
		}
		return { type, bytes };
	};
	// What an address with no server behind it answers.
	const localAnswer = (url, method, signal) => {
		if (url.startsWith("data:")) {
			const data = L.dataUrl(url);
			if (data === null) return null;
			return respond({ type: "basic", url, statusText: "OK", headers: new Headers({ "content-type": data.type }), body: method === "HEAD" ? Body.none() : Body.of(data.bytes).until(signal) });
		}
		if (!url.startsWith("blob:") || method !== "GET") return null;
		const blob = L.blobUrls.get(url.replace(/#.*$/, ""));
		if (!(blob instanceof Blob)) return null;
		return respond({ type: "basic", url, statusText: "OK", headers: new Headers({ "content-length": String(blob.size), "content-type": blob.type }), body: Body.of(bytesOf(blob)).until(signal) });
	};
	const fetchFor = async (owner, input, init) => {
		const { url, method, headers: given, body, redirect, signal } = new Request(input, init ?? undefined)[Q];
		if (signal.aborted) throw signal.reason;
		const headers = {};
		for (const [k, v] of given) if (!NOT_SENT.has(k)) headers[k] = v;
		if (!/^https?:/.test(url) && !L.captureFetch) {
			const res = localAnswer(url, method, signal);
			if (res === null) throw new TypeError("Failed to fetch");
			return res;
		}
		let res;
		try {
			res = await request(owner, { url, method, headers, body, redirect, signal });
		} catch (err) {
			throw signal.aborted || err instanceof TypeError || err instanceof DOMException ? err : failure(err);
		}
		if (res.opaque) return respond({ type: "opaqueredirect", url: res.url.replace(/#.*$/, ""), status: 0 });
		const none = method === "HEAD" || NO_BODY.has(res.status);
		if (none && res.live !== undefined) L.fetchDrop?.(res.live);
		return respond({
			type: "basic",
			url: res.url.replace(/#.*$/, ""),
			redirected: !!res.redirected,
			status: res.status,
			statusText: res.statusText,
			headers: new Headers(res.headers),
			body: none ? Body.none() : (res.live !== undefined ? Body.arriving(res.live) : Body.of(L.b64dec(res.body))).until(signal),
		});
	};
	let fetchHook = null;
	const FETCH_HANDOFF_TTL_MS = 10000;
	const fetchHandoffs = new Map();
	const fetchTrampolines = new WeakSet();
	const fetchWrapperPlugins = new Set();
	let activeFetchOwner = null;
	const isAccountAuthValue = (headersLike) => {
		if (!headersLike) return false;
		if (headersLike instanceof Headers) return headersLike.get("authorization") === "Bearer tidalfast-account";
		if (Array.isArray(headersLike)) return headersLike.some(([k, v]) => String(k).toLowerCase() === "authorization" && String(v) === "Bearer tidalfast-account");
		if (typeof headersLike === "object") return Object.entries(headersLike).some(([k, v]) => k.toLowerCase() === "authorization" && String(v) === "Bearer tidalfast-account");
		return false;
	};
	const extractFetchMeta = (input, init) => {
		try {
			const isReq = input instanceof Request;
			const rawUrl = isReq ? input.url : String(input);
			const url = new URL(rawUrl, g.location?.href).href;
			const m = String(init?.method ?? (isReq ? input.method : "GET"));
			const method = /^(delete|get|head|options|post|put|patch)$/i.test(m) ? m.toUpperCase() : m;
			const hdrs = init?.headers !== undefined ? init.headers : isReq ? input.headers : undefined;
			return { key: `${method}\u0000${url}`, accountAuth: isAccountAuthValue(hdrs) };
		} catch {
			return null;
		}
	};
	const pruneFetchHandoffs = (now) => {
		for (const [k, list] of fetchHandoffs) {
			let write = 0;
			for (let i = 0; i < list.length; i++) {
				const t = list[i];
				if (!t.consumed && t.expiresAt > now) list[write++] = t;
			}
			if (write === 0) fetchHandoffs.delete(k);
			else list.length = write;
		}
	};
	const peekFetchHandoff = (key) => {
		const now = Date.now();
		const list = fetchHandoffs.get(key);
		if (!list) return undefined;
		for (let i = 0; i < list.length; i++) {
			const t = list[i];
			if (!t.consumed && t.expiresAt > now) return t;
		}
		return undefined;
	};
	const pushFetchHandoff = (owner, meta) => {
		if (!owner || !meta) return null;
		const now = Date.now();
		if (fetchHandoffs.size > 64) pruneFetchHandoffs(now);
		const ticket = { key: meta.key, owner, accountAuth: meta.accountAuth, expiresAt: now + FETCH_HANDOFF_TTL_MS, consumed: false };
		let list = fetchHandoffs.get(meta.key);
		if (!list) fetchHandoffs.set(meta.key, (list = []));
		list.push(ticket);
		return ticket;
	};
	const expireFetchHandoff = (ticket) => {
		if (!ticket || ticket.consumed) return;
		ticket.consumed = true;
		const list = fetchHandoffs.get(ticket.key);
		if (!list) return;
		const idx = list.indexOf(ticket);
		if (idx >= 0) list.splice(idx, 1);
		if (list.length === 0) fetchHandoffs.delete(ticket.key);
	};
	const takeFetchHandoff = (url, method, reqHasAccountAuth) => {
		const key = `${method}\u0000${url}`;
		const list = fetchHandoffs.get(key);
		if (!list || list.length === 0) return null;
		const now = Date.now();
		for (let i = 0; i < list.length; i++) {
			const t = list[i];
			if (t.consumed || t.expiresAt <= now) {
				list.splice(i--, 1);
				continue;
			}
			// Never allow a wrapper to escalate an unauthenticated request into
			// an account-authenticated request under the original caller's name.
			if (!t.accountAuth && reqHasAccountAuth) continue;
			t.consumed = true;
			list.splice(i, 1);
			if (list.length === 0) fetchHandoffs.delete(key);
			return t.owner;
		}
		if (list.length === 0) fetchHandoffs.delete(key);
		return null;
	};
	const baseFetch = (owner, input, init) => (fetchHook ? fetchHook(owner, input, init, (i, o) => fetchFor(owner, i, o)) : fetchFor(owner, input, init));
	const shimFetch = (input, ...rest) => baseFetch(undefined, input, rest[0]);
	const makeFetchTrampoline = (fn) => {
		const trampoline = function (input, ...rest) {
			const init = rest[0];
			const caller = activeFetchOwner ?? L.pluginFromStack() ?? L.running ?? null;
			const meta = caller ? extractFetchMeta(input, init) : null;
			const forwarding = !!(caller && meta && fetchWrapperPlugins.has(caller) && peekFetchHandoff(meta.key));
			const ticket = caller && meta && !forwarding ? pushFetchHandoff(caller, meta) : null;
			const prevOwner = activeFetchOwner;
			activeFetchOwner = null;
			let res;
			try {
				res = Reflect.apply(fn, this, [input, ...rest]);
			} catch (err) {
				expireFetchHandoff(ticket);
				throw err;
			} finally {
				activeFetchOwner = prevOwner;
			}
			if (ticket) {
				if (res && typeof res.then === "function") {
					const done = () => expireFetchHandoff(ticket);
					res.then(done, done);
				} else {
					expireFetchHandoff(ticket);
				}
			}
			return res;
		};
		fetchTrampolines.add(trampoline);
		return trampoline;
	};
	let currentFetch = shimFetch;
	Object.defineProperty(g, "fetch", {
		configurable: true,
		enumerable: true,
		get() {
			return currentFetch;
		},
		set(fn) {
			if (fn === shimFetch || typeof fn !== "function" || fetchTrampolines.has(fn)) {
				currentFetch = fn;
				return;
			}
			const installer = L.pluginFromStack() ?? L.running ?? null;
			if (installer) fetchWrapperPlugins.add(installer);
			currentFetch = makeFetchTrampoline(fn);
		},
	});
	L.nativeFetch = shimFetch;
	L.nativeFetchFor = (owner, input, init) => fetchFor(owner, input, init);
	L.setFetchHook = (fn) => {
		fetchHook = fn;
	};
	// The library's fetch for `owner`, through a `fetch` a plugin put in
	// place of the global one if there is one (as TidaLuna's library calls
	// the global), while preserving `owner` across sync and async wrappers.
	L.fetchAs = (owner, input, init) => {
		if (currentFetch === shimFetch) return baseFetch(owner, input, init);
		if (!owner) return currentFetch(input, init);
		const prevOwner = activeFetchOwner;
		activeFetchOwner = owner;
		const needsDirectTicket = !fetchTrampolines.has(currentFetch);
		const ticket = needsDirectTicket ? pushFetchHandoff(owner, extractFetchMeta(input, init)) : null;
		let res;
		try {
			res = currentFetch(input, init);
		} catch (err) {
			expireFetchHandoff(ticket);
			throw err;
		} finally {
			activeFetchOwner = prevOwner;
		}
		if (ticket) {
			if (res && typeof res.then === "function") {
				const done = () => expireFetchHandoff(ticket);
				res.then(done, done);
			} else {
				expireFetchHandoff(ticket);
			}
		}
		return res;
	};
})();
