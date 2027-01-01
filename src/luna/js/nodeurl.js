// Node's `url` (its older `parse`/`format`/`resolve` beside URL),
// `querystring` and `punycode` for plugins' native code.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const WINDOWS = L.callOp("platform", null) === "win32";

	// ---- querystring
	const unescapeBuffer = (s) => {
		const out = [];
		s = String(s);
		for (let i = 0; i < s.length; i++) {
			const m = s[i] === "%" ? /^[0-9a-f]{2}/i.exec(s.slice(i + 1, i + 3)) : null;
			if (m) {
				out.push(Number.parseInt(m[0], 16));
				i += 2;
			} else out.push(...L.utf8enc(s[i]));
		}
		return N.Buffer.from(out);
	};
	const querystring = {
		escape: (s) => encodeURIComponent(typeof s === "string" ? s : typeof s === "object" ? String(s) : `${s}`),
		unescape: (s) => {
			try {
				return decodeURIComponent(s);
			} catch {
				return unescapeBuffer(s).toString();
			}
		},
		unescapeBuffer,
		parse(s, sep, eq, opts) {
			const out = Object.create(null);
			if (typeof s !== "string" || s === "") return out;
			sep = sep ? String(sep) : "&";
			eq = eq ? String(eq) : "=";
			const read = opts?.decodeURIComponent ?? querystring.unescape;
			const text = (t) => read(t.replace(/\+/g, " "));
			let parts = s.split(sep);
			const most = typeof opts?.maxKeys === "number" ? opts.maxKeys : 1000;
			if (most > 0) parts = parts.slice(0, most);
			for (const part of parts) {
				if (part === "") continue;
				const i = part.indexOf(eq);
				const k = text(i < 0 ? part : part.slice(0, i));
				const v = i < 0 ? "" : text(part.slice(i + eq.length));
				if (out[k] === undefined) out[k] = v;
				else if (Array.isArray(out[k])) out[k].push(v);
				else out[k] = [out[k], v];
			}
			return out;
		},
		stringify(o, sep, eq, opts) {
			if (o === null || typeof o !== "object") return "";
			const write = opts?.encodeURIComponent ?? querystring.escape;
			const text = (v) => (typeof v === "string" ? write(v) : (typeof v === "number" && Number.isFinite(v)) || typeof v === "bigint" || typeof v === "boolean" ? write(`${v}`) : "");
			return Object.keys(o)
				.flatMap((k) => (Array.isArray(o[k]) ? o[k] : [o[k]]).map((v) => `${text(k)}${eq || "="}${text(v)}`))
				.join(sep || "&");
		},
	};
	querystring.decode = querystring.parse;
	querystring.encode = querystring.stringify;
	N.querystring = querystring;

	// ---- punycode (RFC 3492)
	const adapt = (delta, count, first) => {
		let k = 0;
		delta = first ? Math.floor(delta / 700) : delta >> 1;
		for (delta += Math.floor(delta / count); delta > 455; k += 36) delta = Math.floor(delta / 35);
		return k + Math.floor((36 * delta) / (delta + 38));
	};
	const threshold = (k, bias) => (k <= bias ? 1 : k >= bias + 26 ? 26 : k - bias);
	const punycode = {
		version: "2.1.0",
		ucs2: { decode: (s) => Array.from(s, (c) => c.codePointAt(0)), encode: (list) => String.fromCodePoint(...list) },
		decode(s) {
			const cut = Math.max(0, s.lastIndexOf("-"));
			const out = Array.from(s.slice(0, cut), (c) => c.charCodeAt(0));
			let n = 128;
			let i = 0;
			let bias = 72;
			for (let at = cut > 0 ? cut + 1 : 0; at < s.length; ) {
				const was = i;
				for (let w = 1, k = 36; ; k += 36) {
					const c = s.charCodeAt(at++);
					const d = c >= 48 && c < 58 ? c - 22 : c >= 65 && c < 91 ? c - 65 : c >= 97 && c < 123 ? c - 97 : 36;
					if (Number.isNaN(c) || d >= 36) throw new RangeError("Invalid input");
					i += d * w;
					const t = threshold(k, bias);
					if (d < t) break;
					w *= 36 - t;
				}
				const len = out.length + 1;
				bias = adapt(i - was, len, was === 0);
				n += Math.floor(i / len);
				i %= len;
				out.splice(i++, 0, n);
			}
			return String.fromCodePoint(...out);
		},
		encode(s) {
			const input = punycode.ucs2.decode(s);
			const basic = input.filter((c) => c < 128);
			let out = String.fromCharCode(...basic);
			let done = basic.length;
			if (done) out += "-";
			let n = 128;
			let delta = 0;
			let bias = 72;
			const digit = (d) => String.fromCharCode(d < 26 ? d + 97 : d + 22);
			while (done < input.length) {
				const m = Math.min(...input.filter((c) => c >= n));
				delta += (m - n) * (done + 1);
				n = m;
				for (const c of input) {
					if (c < n) delta++;
					if (c !== n) continue;
					let q = delta;
					for (let k = 36; ; k += 36) {
						const t = threshold(k, bias);
						if (q < t) break;
						out += digit(t + ((q - t) % (36 - t)));
						q = Math.floor((q - t) / (36 - t));
					}
					out += digit(q);
					bias = adapt(delta, done + 1, done === basic.length);
					delta = 0;
					done++;
				}
				delta++;
				n++;
			}
			return out;
		},
		toUnicode: (d) => d.replace(/(^|\.|@)xn--([^.@]+)/gi, (_, at, name) => at + punycode.decode(name.toLowerCase())),
		toASCII: (d) => {
			const at = d.indexOf("@") + 1;
			return d.slice(0, at) + d.slice(at).split(/[.\u3002\uff0e\uff61]/).map((l) => (/[^\0-\x7f]/.test(l) ? `xn--${punycode.encode(l)}` : l)).join(".");
		},
	};
	N.punycode = punycode;

	// ---- url
	const SLASHED = new Set(["http:", "https:", "ftp:", "gopher:", "file:", "ws:", "wss:"]);
	const ascii = (host) => {
		try {
			return new URL(`http://${host}`).hostname;
		} catch {
			return "";
		}
	};
	function Url() {
		for (const k of ["protocol", "slashes", "auth", "host", "port", "hostname", "hash", "search", "query", "pathname", "path", "href"]) this[k] = null;
	}
	Url.prototype.parse = function parse(text, withQuery, slashesMeanHost) {
		if (typeof text !== "string") throw N.argType("url", "of type string", text);
		let rest = text.trim();
		const q = rest.search(/[?#]/);
		rest = (q < 0 ? rest : rest.slice(0, q)).replace(/\\/g, "/") + (q < 0 ? "" : rest.slice(q));
		// A path alone (what a server is asked for) stays as it is.
		const plain = slashesMeanHost || /[#@]/.test(rest) ? null : /^(\/\/?(?!\/)[^?\s]*)(\?[^\s]*)?$/.exec(rest);
		if (plain) {
			this.path = this.href = rest;
			this.pathname = plain[1];
			this.search = plain[2] ?? null;
			if (plain[2] !== undefined) this.query = withQuery ? querystring.parse(plain[2].slice(1)) : plain[2].slice(1);
			else if (withQuery) this.query = Object.create(null);
			return this;
		}
		const proto = /^[a-z0-9.+-]+:/i.exec(rest)?.[0];
		const lower = proto?.toLowerCase();
		if (proto) {
			this.protocol = lower;
			rest = rest.slice(proto.length);
		}
		const hostless = lower === "javascript:";
		let slashes = false;
		if (slashesMeanHost || proto || /^\/\/[^@/]+@[^@/]+/.test(rest)) {
			slashes = rest.startsWith("//");
			if (slashes && !hostless) {
				rest = rest.slice(2);
				this.slashes = true;
			}
		}
		if (!hostless && (slashes || (proto && !SLASHED.has(lower)))) {
			const end = rest.search(/[/?#]/);
			const authority = end < 0 ? rest : rest.slice(0, end);
			const at = authority.lastIndexOf("@");
			if (at >= 0) this.auth = querystring.unescape(authority.slice(0, at));
			let host = authority.slice(at + 1);
			const stop = host.search(/[\t\n\r "%;<>\\^`{|}']/);
			if (stop >= 0) host = host.slice(0, stop);
			rest = rest.slice(at + 1 + host.length);
			const port = /:([0-9]*)$/.exec(host);
			if (port) {
				if (port[1]) this.port = port[1];
				host = host.slice(0, -port[0].length);
			}
			const v6 = /^\[.*\]$/.test(host);
			host = host.length > 255 ? "" : host.toLowerCase();
			if (!v6 && /[^\0-\x7f]/.test(host)) host = ascii(host);
			this.host = host + (this.port ? `:${this.port}` : "");
			this.hostname = v6 ? host.slice(1, -1) : host;
		}
		if (!hostless) rest = rest.replace(/[\t\n\r "'<>\\^`{|}]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, "0")}`);
		const hash = rest.indexOf("#");
		if (hash >= 0) {
			this.hash = rest.slice(hash);
			rest = rest.slice(0, hash);
		}
		const mark = rest.indexOf("?");
		if (mark >= 0) {
			this.search = rest.slice(mark);
			this.query = rest.slice(mark + 1);
			if (withQuery) this.query = querystring.parse(this.query);
			rest = rest.slice(0, mark);
		} else if (withQuery) this.query = Object.create(null);
		if (rest) this.pathname = rest;
		if (SLASHED.has(lower) && this.hostname && !this.pathname) this.pathname = "/";
		if (this.pathname || this.search) this.path = (this.pathname ?? "") + (this.search ?? "");
		this.href = this.format();
		return this;
	};
	Url.prototype.format = function format() {
		const auth = this.auth ? `${encodeURIComponent(this.auth).replace(/%3A/gi, ":")}@` : "";
		let protocol = this.protocol ?? "";
		let pathname = this.pathname ?? "";
		let hash = this.hash ?? "";
		let host = "";
		if (this.host) host = auth + this.host;
		else if (this.hostname) host = auth + (this.hostname.includes(":") && !/^\[.*\]$/.test(this.hostname) ? `[${this.hostname}]` : this.hostname) + (this.port ? `:${this.port}` : "");
		const query = this.query !== null && typeof this.query === "object" ? querystring.stringify(this.query) : "";
		let search = this.search || (query && `?${query}`) || "";
		if (protocol && !protocol.endsWith(":")) protocol += ":";
		pathname = pathname.replace(/[?#]/g, encodeURIComponent);
		if (this.slashes || SLASHED.has(protocol)) {
			if (this.slashes || host) {
				if (pathname && pathname[0] !== "/") pathname = `/${pathname}`;
				host = `//${host}`;
			} else if (protocol === "file:") host = "//";
		}
		if (hash && hash[0] !== "#") hash = `#${hash}`;
		if (search && search[0] !== "?") search = `?${search}`;
		return protocol + host + pathname + search.replace(/#/g, "%23") + hash;
	};
	Url.prototype.resolve = function resolve(to) {
		return url.resolve(this.href, to);
	};
	Url.prototype.resolveObject = function resolveObject(to) {
		return url.parse(url.resolve(this.href, typeof to === "string" ? to : url.format(to)), false, true);
	};
	const escapedPath = (p, windows = WINDOWS) => p.replace(/%/g, "%25").replace(/\\/g, windows ? "/" : "%5C").replace(/\n/g, "%0A").replace(/\r/g, "%0D").replace(/\t/g, "%09").replace(/\?/g, "%3F").replace(/#/g, "%23");
	const url = {
		Url,
		URL: g.URL,
		URLSearchParams: g.URLSearchParams,
		parse: (text, withQuery, slashesMeanHost) => (text instanceof Url ? text : new Url().parse(text, withQuery, slashesMeanHost)),
		format(u, opts) {
			if (typeof u === "string") return url.parse(u).format();
			if (u === null || typeof u !== "object") throw N.argType("urlObject", "of type object or string", u);
			if (!(u instanceof URL)) return Url.prototype.format.call(u);
			const auth = opts?.auth !== false && u.username ? `${u.username}${u.password ? `:${u.password}` : ""}@` : "";
			return `${u.protocol}${u.host || u.protocol === "file:" ? "//" : ""}${auth}${opts?.unicode ? url.domainToUnicode(u.hostname) + (u.port ? `:${u.port}` : "") : u.host}${u.pathname}${opts?.search === false ? "" : u.search}${opts?.fragment === false ? "" : u.hash}`;
		},
		resolve(from, to) {
			const base = new URL(String(from), "resolve://x");
			const u = new URL(String(to), base);
			if (u.protocol !== "resolve:") return u.href;
			const path = u.pathname + u.search + u.hash;
			// Relative to relative stays so.
			return u.host !== "x" ? `//${u.host}${path}` : String(from).startsWith("/") || String(to).startsWith("/") ? path : path.replace(/^\//, "");
		},
		resolveObject: (from, to) => url.parse(from, false, true).resolveObject(to),
		fileURLToPath(u, opts) {
			if (typeof u === "string") u = new URL(u);
			else if (!u || typeof u.href !== "string") throw N.argType("path", "of type string or an instance of URL", u);
			if (u.protocol !== "file:") throw N.error(TypeError, "ERR_INVALID_URL_SCHEME", "The URL must be of scheme file");
			const windows = opts?.windows ?? WINDOWS;
			if (windows ? /%2f|%5c/i.test(u.pathname) : /%2f/i.test(u.pathname)) throw N.error(TypeError, "ERR_INVALID_FILE_URL_PATH", `File URL path must not include encoded ${windows ? "\\ or " : ""}/ characters`);
			const p = decodeURIComponent(u.pathname);
			if (!windows) {
				if (u.hostname !== "") throw N.error(TypeError, "ERR_INVALID_FILE_URL_HOST", `File URL host must be "localhost" or empty on ${L.callOp("platform", null)}`);
				return p;
			}
			const local = p.replace(/\//g, "\\");
			if (u.hostname !== "") return `\\\\${url.domainToUnicode(u.hostname)}${local}`;
			if (!/^\\[a-zA-Z]:/.test(local)) throw N.error(TypeError, "ERR_INVALID_FILE_URL_PATH", "File URL path must be absolute");
			return local.slice(1);
		},
		pathToFileURL(p, opts) {
			p = String(p);
			const windows = opts?.windows ?? WINDOWS;
			if (windows && p.startsWith("\\\\")) {
				const [, , host, ...rest] = p.split("\\");
				return new URL(`file://${host}/${escapedPath(rest.join("\\"), true)}`);
			}
			const pathApi = windows ? N.path.win32 : N.path.posix;
			let full = pathApi.resolve(p);
			const sep = windows ? "\\" : "/";
			if ((windows ? /[\\/]$/ : /\/$/).test(p) && !full.endsWith(sep)) full += sep;
			return new URL(`file://${windows ? "/" : ""}${escapedPath(full, windows)}`);
		},
		urlToHttpOptions(u) {
			const out = { __proto__: null, protocol: u.protocol, hostname: u.hostname.replace(/^\[(.*)\]$/, "$1"), hash: u.hash, search: u.search, pathname: u.pathname, path: `${u.pathname}${u.search}`, href: u.href };
			if (u.port !== "") out.port = Number(u.port);
			if (u.username || u.password) out.auth = `${decodeURIComponent(u.username)}:${decodeURIComponent(u.password)}`;
			return out;
		},
		domainToASCII: ascii,
		domainToUnicode: (d) => {
			try {
				return punycode.toUnicode(ascii(d));
			} catch {
				return "";
			}
		},
	};
	N.url = url;
})();
