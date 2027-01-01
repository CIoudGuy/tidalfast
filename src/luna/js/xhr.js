// XMLHttpRequest and EventSource, over the shims' own `fetch`: a plugin's
// `window.fetch` wrapper sees neither, as in a browser.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { handlers } = L;
	const { DOMException, Event, EventTarget, Headers } = g;
	const show = (C) => {
		Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
		Object.defineProperty(g, C.name, { value: C, writable: true, configurable: true });
	};
	const constants = (C, list) => {
		list.forEach((name, value) => {
			for (const obj of [C, C.prototype]) Object.defineProperty(obj, name, { value, enumerable: true });
		});
	};
	const event = (name, defaults) =>
		(g[name] ??= {
			[name]: class extends Event {
				constructor(type, init = {}) {
					super(type, init);
					for (const k of Object.keys(defaults)) this[k] = init?.[k] ?? defaults[k];
				}
			},
		}[name]);
	event("ProgressEvent", { lengthComputable: false, loaded: 0, total: 0 });
	event("MessageEvent", { data: null, origin: "", lastEventId: "", source: null, ports: [] });
	// A MIME type's charset, when there is a decoder for it.
	const decoderFor = (type, fallback = "utf-8") => {
		const label = /;\s*charset\s*=\s*(?:"([^"]*)"|([^\s;]+))/i.exec(type ?? "");
		try {
			return new g.TextDecoder(label?.[1] ?? label?.[2] ?? fallback);
		} catch {
			return new g.TextDecoder(fallback);
		}
	};

	// ---------------------------------------------------------------- XMLHttpRequest
	const activeXhrs = new L.Lasting((stop) => stop());
	const activeEventSources = new L.Lasting((stop) => stop());
	const eventSourceOwners = L.notes();
	const MIN_RETRY_MS = 500;
	const invalid = (what, why) => new DOMException(`Failed to ${what} on 'XMLHttpRequest': ${why}`, "InvalidStateError");
	const XHR_EVENTS = ["onloadstart", "onprogress", "onabort", "onerror", "onload", "ontimeout", "onloadend"];
	class XMLHttpRequestEventTarget extends EventTarget {}
	handlers(XMLHttpRequestEventTarget, XHR_EVENTS);
	class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}
	const TYPES = new Set(["", "arraybuffer", "blob", "document", "json", "text"]);
	const NO_HEADER = /^(accept-charset|accept-encoding|access-control-.*|connection|content-length|cookie2?|date|dnt|expect|host|keep-alive|origin|referer|te|trailer|transfer-encoding|upgrade|via|proxy-.*|sec-.*)$/i;
	class XMLHttpRequest extends XMLHttpRequestEventTarget {
		#state = 0;
		#method = "GET";
		#url = "";
		#headers = new Headers();
		#sent = false;
		#type = "";
		#timeout = 0;
		#mime = null;
		#res = null;
		#parts = [];
		#size = 0;
		#text = "";
		#decoder = null;
		#made = undefined;
		// The request under way: what an answer to an earlier one is not.
		#run = null;
		#owner = L.currentPlugin();
		#upload = new XMLHttpRequestUpload();
		withCredentials = false;
		get readyState() {
			return this.#state;
		}
		get upload() {
			return this.#upload;
		}
		get status() {
			return this.#res?.status ?? 0;
		}
		get statusText() {
			return this.#res?.statusText ?? "";
		}
		get responseURL() {
			return this.#res?.url ?? "";
		}
		get responseType() {
			return this.#type;
		}
		set responseType(v) {
			v = String(v);
			if (!TYPES.has(v)) return;
			if (this.#state >= 3) throw invalid("set the 'responseType' property", "The response type cannot be set if the object's state is LOADING or DONE.");
			this.#type = v;
		}
		get timeout() {
			return this.#timeout;
		}
		set timeout(ms) {
			this.#timeout = Math.max(0, Math.trunc(Number(ms)) || 0);
			this.#watch();
		}
		#emit(target, type, loaded = 0, total = 0) {
			L.runAs(this.#owner, () => target.dispatchEvent(new g.ProgressEvent(type, { loaded, total, lengthComputable: total > 0 })));
		}
		#go(state) {
			this.#state = state;
			L.runAs(this.#owner, () => this.dispatchEvent(new Event("readystatechange")));
		}
		#clear() {
			this.#res = null;
			this.#parts = [];
			this.#size = 0;
			this.#text = "";
			this.#decoder = null;
			this.#made = undefined;
		}
		#stop() {
			const run = this.#run;
			this.#run = null;
			if (run !== null) activeXhrs.delete(run);
			if (run?.timer !== undefined) L.clearInternal(run.timer);
			run?.abort.abort();
		}
		#watch() {
			const run = this.#run;
			if (run === null) return;
			if (run.timer !== undefined) L.clearInternal(run.timer);
			run.timer =
				this.#timeout > 0
					? L.internalTimeout(() => {
							if (this.#run !== run) return;
							activeXhrs.tells(run);
							this.#fail("timeout");
						}, Math.max(0, run.since + this.#timeout - Date.now()))
					: undefined;
		}
		open(method, url, async = true, user = undefined, password = undefined) {
			if (arguments.length < 2) throw new TypeError(`Failed to execute 'open' on 'XMLHttpRequest': 2 arguments required, but only ${arguments.length} present.`);
			// Checked by Request, whose errors differ.
			method = String(method);
			if (!/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(method)) throw new DOMException(`Failed to execute 'open' on 'XMLHttpRequest': '${method}' is not a valid HTTP method.`, "SyntaxError");
			if (/^(connect|trace|track)$/i.test(method)) throw new DOMException(`Failed to execute 'open' on 'XMLHttpRequest': '${method}' HTTP method is unsupported.`, "SecurityError");
			let at;
			try {
				at = new g.URL(String(url), g.location?.href);
			} catch {
				throw new DOMException("Failed to execute 'open' on 'XMLHttpRequest': Invalid URL", "SyntaxError");
			}
			// Waiting for the network would stop every plugin.
			if (!async) throw new DOMException("Failed to execute 'open' on 'XMLHttpRequest': Synchronous requests are not supported.", "InvalidAccessError");
			if (user !== undefined && user !== null) at.username = user;
			if (password !== undefined && password !== null) at.password = password;
			this.#stop();
			this.#clear();
			this.#method = /^(delete|get|head|options|post|put)$/i.test(method) ? method.toUpperCase() : method;
			this.#url = at.href;
			this.#headers = new Headers();
			this.#sent = false;
			if (this.#state !== 1) this.#go(1);
		}
		setRequestHeader(name, value) {
			if (this.#state !== 1 || this.#sent) throw invalid("execute 'setRequestHeader'", "The object's state must be OPENED.");
			try {
				if (!NO_HEADER.test(String(name))) this.#headers.append(name, value);
			} catch {
				throw new DOMException(`Failed to execute 'setRequestHeader' on 'XMLHttpRequest': '${name}' is not a valid HTTP header field name.`, "SyntaxError");
			}
		}
		overrideMimeType(type) {
			if (this.#state >= 3) throw invalid("execute 'overrideMimeType'", "MimeType cannot be overridden when the state is LOADING or DONE.");
			this.#mime = String(type);
		}
		send(body = null) {
			if (this.#state !== 1 || this.#sent) throw invalid("execute 'send'", "The object's state must be OPENED.");
			if (this.#method === "GET" || this.#method === "HEAD") body = null;
			if (body !== null && body?.nodeType === 9) {
				if (!this.#headers.has("content-type")) this.#headers.set("content-type", "text/html;charset=UTF-8");
				body = new g.XMLSerializer().serializeToString(body);
			}
			const abort = new g.AbortController();
			const request = new g.Request(this.#url, { method: this.#method, headers: this.#headers, body, signal: abort.signal, credentials: this.withCredentials ? "include" : "same-origin" });
			const run = (this.#run = { abort, since: Date.now(), timer: undefined, owner: this.#owner });
			activeXhrs.set(run, () => {
				if (this.#run !== run) return;
				this.#stop();
				this.#clear();
				this.#sent = false;
			});
			this.#sent = true;
			const answer = L.nativeFetchFor(this.#owner ?? undefined, request);
			this.#emit(this, "loadstart");
			const uploads = body !== null && body !== undefined;
			if (uploads && this.#run === run) this.#emit(this.#upload, "loadstart");
			if (this.#run !== run) return;
			this.#watch();
			this.#receive(run, answer, uploads);
		}
		async #receive(run, answer, uploads) {
			try {
				const res = await answer;
				if (this.#run !== run) return;
				activeXhrs.tells(run);
				if (uploads) for (const type of ["progress", "load", "loadend"]) this.#emit(this.#upload, type, 1, 1);
				if (this.#run !== run) return;
				this.#res = res;
				this.#go(2);
				const total = res.headers.has("content-encoding") ? 0 : Number(res.headers.get("content-length")) || 0;
				const reader = this.#run === run ? res.body?.getReader() : undefined;
				let told = 0;
				for (let first = true; reader !== undefined; first = false) {
					const { done, value } = await reader.read();
					if (this.#run !== run) return;
					activeXhrs.tells(run);
					if (done) break;
					this.#take(value);
					// At most every 50 ms, as browsers say it.
					if (!first && Date.now() - told < 50) continue;
					told = Date.now();
					this.#go(3);
					if (this.#run === run) this.#emit(this, "progress", this.#size, total);
					if (this.#run !== run) return;
				}
				if (this.#run !== run) return;
				activeXhrs.tells(run);
				this.#stop();
				this.#sent = false;
				this.#go(4);
				if (this.#state !== 4 || this.#run !== null) return;
				this.#emit(this, "load", this.#size, total);
				if (this.#state === 4 && this.#run === null) this.#emit(this, "loadend", this.#size, total);
			} catch (err) {
				if (this.#run === run) {
					activeXhrs.tells(run);
					this.#fail("error", err);
				}
			}
		}
		#take(piece) {
			this.#size += piece.length;
			if (this.#type === "" || this.#type === "text") {
				this.#decoder ??= decoderFor(this.#contentType());
				this.#text += this.#decoder.decode(piece, { stream: true });
			} else this.#parts.push(piece);
		}
		#contentType() {
			return this.#mime ?? this.#res?.headers.get("content-type") ?? "";
		}
		#fail(type, err) {
			this.#stop();
			this.#clear();
			this.#sent = false;
			if (err !== undefined) L.callOp("log", { plugin: this.#owner ?? null, level: "warn", msg: `${this.#method} ${this.#url} failed: ${err?.cause?.message ?? err?.message ?? err}` });
			this.#go(4);
			if (this.#state !== 4 || this.#run !== null) return;
			this.#emit(this, type);
			if (this.#state === 4 && this.#run === null) this.#emit(this, "loadend");
		}
		abort() {
			const active = this.#run !== null && (this.#sent || this.#state === 2 || this.#state === 3);
			if (active) this.#fail("abort");
			else this.#stop();
			if (this.#state === 4) {
				this.#state = 0;
				this.#clear();
			}
		}
		getResponseHeader(name) {
			if (this.#res === null || /^set-cookie2?$/i.test(String(name))) return null;
			try {
				return this.#res.headers.get(name);
			} catch {
				return null;
			}
		}
		getAllResponseHeaders() {
			if (this.#res === null) return "";
			let out = "";
			for (const [k, v] of this.#res.headers) if (!/^set-cookie2?$/.test(k)) out += `${k}: ${v}\r\n`;
			return out;
		}
		get responseText() {
			if (this.#type !== "" && this.#type !== "text") throw invalid("read the 'responseText' property", `The value is only accessible if the object's 'responseType' is '' or 'text' (was '${this.#type}').`);
			return this.#text;
		}
		get responseXML() {
			if (this.#type !== "" && this.#type !== "document") throw invalid("read the 'responseXML' property", `The value is only accessible if the object's 'responseType' is '' or 'document' (was '${this.#type}').`);
			return this.#state === 4 && this.#res !== null ? this.#document() : null;
		}
		#bytes() {
			return L.streams.joined(this.#parts);
		}
		#document() {
			if (this.#made !== undefined) return this.#made;
			const type = this.#contentType().split(";")[0].trim().toLowerCase();
			const html = type === "text/html";
			this.#made = null;
			if (typeof g.DOMParser !== "function" || (html && this.#type === "") || !(html || type === "" || /^(text|application)\/xml$|\+xml$/.test(type))) return null;
			const text = this.#type === "" ? this.#text : decoderFor(this.#contentType()).decode(this.#bytes());
			this.#made = new g.DOMParser().parseFromString(text, html ? "text/html" : "application/xml");
			return this.#made;
		}
		get response() {
			if (this.#type === "" || this.#type === "text") return this.#text;
			if (this.#state !== 4 || this.#res === null) return null;
			if (this.#type === "document") return this.#document();
			if (this.#made !== undefined) return this.#made;
			const bytes = this.#bytes();
			this.#parts = [bytes];
			if (this.#type === "arraybuffer") this.#made = bytes.slice().buffer;
			else if (this.#type === "blob") this.#made = new g.Blob([bytes], { type: this.#contentType() });
			else {
				try {
					this.#made = JSON.parse(new g.TextDecoder().decode(bytes));
				} catch {
					this.#made = null;
				}
			}
			return this.#made;
		}
	}
	handlers(XMLHttpRequest, ["onreadystatechange"]);
	constants(XMLHttpRequest, ["UNSENT", "OPENED", "HEADERS_RECEIVED", "LOADING", "DONE"]);
	for (const C of [XMLHttpRequestEventTarget, XMLHttpRequestUpload, XMLHttpRequest]) show(C);

	// ---------------------------------------------------------------- EventSource
	class EventSource extends EventTarget {
		#url;
		#state = 0;
		#abort = null;
		#owner = L.currentPlugin();
		#wait = 3000;
		#timer = undefined;
		#lastId = "";
		#credentials;
		constructor(url, init = undefined) {
			super();
			try {
				this.#url = new g.URL(String(url), g.location?.href).href;
			} catch {
				throw new DOMException(`Failed to construct 'EventSource': Cannot open an EventSource to '${url}'. The URL is invalid.`, "SyntaxError");
			}
			this.#credentials = !!init?.withCredentials;
			eventSourceOwners.set(this, this.#owner);
			activeEventSources.set(this, () => this.#close());
			this.#connect();
		}
		get url() {
			return this.#url;
		}
		get readyState() {
			return this.#state;
		}
		get withCredentials() {
			return this.#credentials;
		}
		#close() {
			this.#state = 2;
			activeEventSources.delete(this);
			g.clearTimeout(this.#timer);
			this.#abort?.abort();
			this.#abort = null;
		}
		close() {
			this.#close();
		}
		#emit(ev) {
			L.runAs(this.#owner, () => this.dispatchEvent(ev));
		}
		async #connect() {
			const abort = (this.#abort = new g.AbortController());
			const mine = () => this.#abort === abort && this.#state !== 2;
			const headers = { accept: "text/event-stream", "cache-control": "no-cache" };
			if (this.#lastId !== "") headers["last-event-id"] = this.#lastId;
			let res;
			try {
				res = await L.nativeFetchFor(this.#owner ?? undefined, this.#url, { headers, signal: abort.signal, cache: "no-store", credentials: this.#credentials ? "include" : "same-origin" });
				if (!mine()) return;
				activeEventSources.tells(this);
				if (res.status !== 200 || !/^\s*text\/event-stream\s*(;|$)/i.test(res.headers.get("content-type") ?? "")) {
					// Not a stream of events: there is no use in asking again.
					this.#close();
					this.#emit(new Event("error"));
					return;
				}
				this.#state = 1;
				this.#emit(new Event("open"));
				if (mine()) await this.#read(res, mine);
			} catch {}
			if (!mine()) return;
			activeEventSources.tells(this);
			this.#state = 0;
			this.#emit(new Event("error"));
			// A timer of the plugin's own, which goes with the plugin.
			if (mine()) L.runAs(this.#owner, () => (this.#timer = g.setTimeout(() => this.#connect(), this.#wait)));
		}
		async #read(res, mine) {
			const reader = res.body.getReader();
			const { origin } = new g.URL(res.url || this.#url);
			const decoder = new g.TextDecoder();
			let text = "";
			let data = [];
			let type = "";
			let id = this.#lastId;
			for (;;) {
				const { done, value } = await reader.read();
				if (done || !mine()) return;
				activeEventSources.tells(this);
				text += decoder.decode(value, { stream: true });
				for (;;) {
					const end = /\r\n|\r|\n/.exec(text);
					// A \r at the very end may be half of a \r\n.
					if (end === null || (end[0] === "\r" && end.index + 1 === text.length)) break;
					const line = text.slice(0, end.index);
					text = text.slice(end.index + end[0].length);
					if (line === "") {
						this.#lastId = id;
						const [name, said] = [type || "message", data];
						data = [];
						type = "";
						if (said.length === 0) continue;
						this.#emit(new g.MessageEvent(name, { data: said.join("\n"), origin, lastEventId: id }));
						if (!mine()) return;
						continue;
					}
					const colon = line.indexOf(":");
					if (colon === 0) continue;
					const field = colon < 0 ? line : line.slice(0, colon);
					const rest = colon < 0 ? "" : line.slice(line[colon + 1] === " " ? colon + 2 : colon + 1);
					if (field === "data") data.push(rest);
					else if (field === "event") type = rest;
					else if (field === "id" && !rest.includes("\0")) id = rest;
					else if (field === "retry" && /^\d+$/.test(rest)) this.#wait = Math.max(MIN_RETRY_MS, Number(rest));
				}
			}
		}
	}
	L.sweepXhr = (plugin) => {
		for (const [run, stop] of [...activeXhrs]) {
			if (run.owner === plugin) stop();
		}
		for (const [es, stop] of [...activeEventSources]) {
			if (eventSourceOwners.of(es) === plugin) stop();
		}
	};
	handlers(EventSource, ["onopen", "onmessage", "onerror"]);
	constants(EventSource, ["CONNECTING", "OPEN", "CLOSED"]);
	show(EventSource);
})();
