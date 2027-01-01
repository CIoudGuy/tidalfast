// Node's `buffer` for plugins' native code: Buffer is a Uint8Array with
// Node's methods, its ranges checked and its errors named as Node's are.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const ENCODINGS = { utf8: "utf8", "utf-8": "utf8", hex: "hex", base64: "base64", base64url: "base64url", latin1: "latin1", binary: "latin1", ascii: "ascii", utf16le: "utf16le", "utf-16le": "utf16le", ucs2: "utf16le", "ucs-2": "utf16le" };
	const encodingOf = (e) => (e === undefined || e === null || e === "" ? "utf8" : ENCODINGS[String(e).toLowerCase()]);
	const known = (e) => {
		const enc = encodingOf(e);
		if (enc === undefined) throw N.error(TypeError, "ERR_UNKNOWN_ENCODING", `Unknown encoding: ${e}`);
		return enc;
	};
	N.encodingOf = encodingOf;
	const HEX = Array.from({ length: 256 }, (_, i) => i.toString(16).padStart(2, "0"));
	// `String.fromCharCode` in pieces short enough for one call.
	const chars = (u) => {
		let s = "";
		for (let i = 0; i < u.length; i += 4096) s += String.fromCharCode.apply(null, u.subarray(i, i + 4096));
		return s;
	};
	const digit = (c) => (c >= 48 && c <= 57 ? c - 48 : c >= 97 && c <= 102 ? c - 87 : c >= 65 && c <= 70 ? c - 55 : -1);
	const encode = (s, e) => {
		switch (known(e)) {
			case "hex": {
				const u = new Uint8Array(s.length >> 1);
				for (let i = 0; i < u.length; i++) {
					const a = digit(s.charCodeAt(i * 2));
					const b = digit(s.charCodeAt(i * 2 + 1));
					if (a < 0 || b < 0) return u.subarray(0, i);
					u[i] = (a << 4) | b;
				}
				return u;
			}
			case "base64":
			case "base64url":
				return L.b64dec(s.replace(/-/g, "+").replace(/_/g, "/").replace(/=[^]*$/, "").replace(/[^A-Za-z0-9+/]/g, ""));
			case "latin1":
			case "ascii": {
				const u = new Uint8Array(s.length);
				for (let i = 0; i < s.length; i++) u[i] = s.charCodeAt(i);
				return u;
			}
			case "utf16le": {
				const u = new Uint8Array(s.length * 2);
				for (let i = 0; i < s.length; i++) {
					const c = s.charCodeAt(i);
					u[i * 2] = c;
					u[i * 2 + 1] = c >> 8;
				}
				return u;
			}
			default:
				return L.utf8enc(s);
		}
	};
	const decode = (u, e) => {
		switch (known(e)) {
			case "hex": {
				let s = "";
				for (let i = 0; i < u.length; i++) s += HEX[u[i]];
				return s;
			}
			case "base64":
				return L.b64enc(u);
			case "base64url":
				return L.b64enc(u).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
			case "latin1":
				return chars(u);
			case "ascii":
				return chars(Uint8Array.from(u, (b) => b & 0x7f));
			case "utf16le": {
				const n = u.length >> 1;
				const c = new Uint16Array(n);
				for (let i = 0; i < n; i++) c[i] = u[i * 2] | (u[i * 2 + 1] << 8);
				return chars(c);
			}
			default:
				return L.utf8dec(u);
		}
	};
	const view8 = (v) => (v instanceof Uint8Array ? v : ArrayBuffer.isView(v) ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength) : new Uint8Array(v));
	const isBufferLike = (v) => v instanceof ArrayBuffer || (typeof SharedArrayBuffer !== "undefined" && v instanceof SharedArrayBuffer);
	const outOfRange = (name, range, got) => N.error(RangeError, "ERR_OUT_OF_RANGE", `The value of "${name}" is out of range. It must be ${range}. Received ${typeof got === "bigint" ? `${got}n` : got}`);
	const bytesArg = (name, v) => {
		if (!(v instanceof Uint8Array)) throw N.argType(name, "an instance of Buffer or Uint8Array", v);
	};
	// A whole number from 0 to `max`.
	const whole = (name, v, max = Number.MAX_SAFE_INTEGER) => {
		if (typeof v !== "number") throw N.argType(name, "of type number", v);
		if (!Number.isInteger(v)) throw outOfRange(name, "an integer", v);
		if (v < 0 || v > max) throw outOfRange(name, `>= 0 && <= ${max}`, v);
		return v;
	};
	const clamp = (v, def, max) => {
		if (v === undefined || v === null) return def;
		v = Math.trunc(Number(v)) || 0;
		return v < 0 ? 0 : v > max ? max : v;
	};

	const FirstBuffer = class Buffer extends Uint8Array {
		static from(v, encOrOffset, length) {
			if (typeof v === "string") return Buffer.copyOf(encode(v, encOrOffset));
			if (typeof v === "object" && v !== null) {
				if (isBufferLike(v)) {
					const offset = Number(encOrOffset) || 0;
					if (offset > v.byteLength) throw N.error(RangeError, "ERR_BUFFER_OUT_OF_BOUNDS", '"offset" is outside of buffer bounds');
					const left = v.byteLength - offset;
					if (length !== undefined && Number(length) > left) throw N.error(RangeError, "ERR_BUFFER_OUT_OF_BOUNDS", '"length" is outside of buffer bounds');
					return new FirstBuffer(v, offset, length === undefined ? left : Math.max(0, Number(length) || 0));
				}
				const inner = v.valueOf?.();
				if (inner !== undefined && inner !== null && inner !== v && (typeof inner === "string" || typeof inner === "object")) return Buffer.from(inner, encOrOffset, length);
				if (v.length !== undefined || isBufferLike(v.buffer)) return typeof v.length === "number" ? Buffer.copyOf(v) : new FirstBuffer(0);
				if (v.type === "Buffer" && Array.isArray(v.data)) return Buffer.copyOf(v.data);
				const text = v[Symbol.toPrimitive]?.("string");
				if (typeof text === "string") return Buffer.from(text, encOrOffset);
			}
			throw N.argType("first argument", "of type string or an instance of Buffer, ArrayBuffer, or Array or an Array-like Object", v);
		}
		static copyOf(list) {
			const b = new FirstBuffer(list.length);
			if (list instanceof Uint8Array) b.set(list);
			else for (let i = 0; i < list.length; i++) b[i] = list[i];
			return b;
		}
		static of(...items) {
			return Buffer.copyOf(items);
		}
		static alloc(n, fill, enc) {
			const b = Buffer.allocUnsafe(n);
			return fill !== undefined && fill !== 0 && n > 0 ? b.fill(fill, enc) : b;
		}
		static allocUnsafe(n) {
			if (typeof n !== "number") throw N.argType("size", "of type number", n);
			if (!(n >= 0 && n <= N.maxLength)) throw outOfRange("size", `>= 0 && <= ${N.maxLength}`, n);
			return new FirstBuffer(n);
		}
		static allocUnsafeSlow(n) {
			return Buffer.allocUnsafe(n);
		}
		static isBuffer(b) {
			return b instanceof FirstBuffer;
		}
		static isEncoding(e) {
			return typeof e === "string" && e !== "" && encodingOf(e) !== undefined;
		}
		static byteLength(v, enc) {
			if (typeof v !== "string") {
				if (ArrayBuffer.isView(v) || isBufferLike(v)) return v.byteLength;
				throw N.argType("string", "of type string or an instance of Buffer or ArrayBuffer", v);
			}
			switch (encodingOf(enc) ?? "utf8") {
				case "latin1":
				case "ascii":
					return v.length;
				case "utf16le":
					return v.length * 2;
				case "hex":
					return v.length >>> 1;
				case "base64":
				case "base64url":
					return ((v.replace(/=+$/, "").length * 3) / 4) >>> 0;
				default:
					return L.utf8enc(v).length;
			}
		}
		static concat(list, total) {
			if (!Array.isArray(list)) throw N.argType("list", "an instance of Array", list);
			list.forEach((b, i) => bytesArg(`list[${i}]`, b));
			total = total === undefined ? list.reduce((n, b) => n + b.length, 0) : whole("length", total);
			const out = Buffer.alloc(total);
			let at = 0;
			for (const b of list) {
				if (at >= total) break;
				const part = b.length > total - at ? b.subarray(0, total - at) : b;
				out.set(part, at);
				at += part.length;
			}
			return out;
		}
		static compare(a, b) {
			bytesArg("buf1", a);
			bytesArg("buf2", b);
			return Buffer.prototype.compare.call(a, b);
		}
		static copyBytesFrom(v, offset = 0, length = v.length - offset) {
			return Buffer.copyOf(view8(v.subarray(offset, offset + length)));
		}
		get parent() {
			return this instanceof FirstBuffer ? this.buffer : undefined;
		}
		get offset() {
			return this instanceof FirstBuffer ? this.byteOffset : undefined;
		}
		toString(enc, start, end) {
			start = clamp(start, 0, this.length);
			end = clamp(end, this.length, this.length);
			if (end <= start) return "";
			return decode(start === 0 && end === this.length ? this : new Uint8Array(this.buffer, this.byteOffset + start, end - start), enc);
		}
		toLocaleString(...a) {
			return this.toString(...a);
		}
		toJSON() {
			return { type: "Buffer", data: Array.from(this) };
		}
		equals(o) {
			bytesArg("otherBuffer", o);
			if (this === o) return true;
			if (this.length !== o.length) return false;
			for (let i = 0; i < this.length; i++) if (this[i] !== o[i]) return false;
			return true;
		}
		compare(o, tStart = 0, tEnd = o?.length, sStart = 0, sEnd = this.length) {
			bytesArg("target", o);
			whole("targetStart", tStart);
			whole("targetEnd", tEnd, o.length);
			whole("sourceStart", sStart);
			whole("sourceEnd", sEnd, this.length);
			if (sStart >= sEnd) return tStart >= tEnd ? 0 : -1;
			if (tStart >= tEnd) return 1;
			const a = sStart === 0 && sEnd === this.length ? this : this.subarray(sStart, sEnd);
			const b = tStart === 0 && tEnd === o.length ? o : o.subarray(tStart, tEnd);
			const n = Math.min(a.length, b.length);
			for (let i = 0; i < n; i++) if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
			return a.length === b.length ? 0 : a.length < b.length ? -1 : 1;
		}
		copy(target, tStart = 0, sStart = 0, sEnd = this.length) {
			bytesArg("target", target);
			tStart = Math.trunc(Number(tStart)) || 0;
			sStart = Math.trunc(Number(sStart)) || 0;
			if (tStart < 0) throw outOfRange("targetStart", ">= 0", tStart);
			if (sStart < 0 || sStart > this.length) throw outOfRange("sourceStart", `>= 0 && <= ${this.length}`, sStart);
			if (tStart >= target.length || sStart >= sEnd) return 0;
			const part = this.subarray(sStart, Math.min(clamp(sEnd, this.length, this.length), sStart + target.length - tStart));
			target.set(part, tStart);
			return part.length;
		}
		slice(s, e) {
			return this.subarray(s, e);
		}
		subarray(s, e) {
			const at = (v, def) => {
				v = v === undefined ? def : Math.trunc(Number(v)) || 0;
				return v < 0 ? Math.max(0, v + this.length) : Math.min(v, this.length);
			};
			const from = at(s, 0);
			return new FirstBuffer(this.buffer, this.byteOffset + from, Math.max(0, at(e, this.length) - from));
		}
		write(str, offset, length, enc) {
			if (typeof str !== "string") throw N.argType("argument", "of type string", str);
			if (typeof offset === "string") [enc, offset, length] = [offset, undefined, undefined];
			else if (typeof length === "string") [enc, length] = [length, undefined];
			if (offset === undefined) offset = 0;
			else whole("offset", offset, this.length);
			const room = length === undefined ? this.length - offset : Math.min(whole("length", length), this.length - offset);
			const u = encode(str, enc);
			let n = Math.min(u.length, room);
			// Never part of a character.
			if (n < u.length && known(enc) === "utf8") while (n > 0 && (u[n] & 0xc0) === 0x80) n--;
			else if (known(enc) === "utf16le") n &= ~1;
			this.set(n === u.length ? u : u.subarray(0, n), offset);
			return n;
		}
		fill(v, start, end, enc) {
			if (typeof start === "string") [enc, start, end] = [start, undefined, undefined];
			else if (typeof end === "string") [enc, end] = [end, undefined];
			if (start === undefined) start = 0;
			else whole("offset", start);
			if (end === undefined) end = this.length;
			else whole("end", end, this.length);
			if (start >= end) return this;
			if (typeof v === "string" || v instanceof Uint8Array) {
				const u = typeof v === "string" ? encode(v, enc) : v;
				if (u.length === 0) {
					if (typeof v === "string" && v !== "") throw N.error(TypeError, "ERR_INVALID_ARG_VALUE", `The argument 'value' is invalid. Received '${v}'`);
					Uint8Array.prototype.fill.call(this, 0, start, end);
				} else if (u.length === 1) Uint8Array.prototype.fill.call(this, u[0], start, end);
				else for (let i = start, j = 0; i < end; i++, j = j + 1 === u.length ? 0 : j + 1) this[i] = u[j];
				return this;
			}
			Uint8Array.prototype.fill.call(this, Number(v) & 0xff, start, end);
			return this;
		}
		_find(v, from, enc, last) {
			if (typeof from === "string") [enc, from] = [from, undefined];
			from = from === undefined || from === null || Number.isNaN(Number(from)) ? (last ? this.length : 0) : Math.trunc(Number(from));
			if (from < 0) from = Math.max(last ? -1 : 0, from + this.length);
			if (from < 0) return -1;
			if (typeof v === "number") return last ? Uint8Array.prototype.lastIndexOf.call(this, v & 0xff, Math.min(from, this.length - 1)) : Uint8Array.prototype.indexOf.call(this, v & 0xff, from);
			if (typeof v !== "string" && !(v instanceof Uint8Array)) throw N.argType("value", "one of type number or string or an instance of Buffer or Uint8Array", v);
			const n = typeof v === "string" ? encode(v, enc) : v;
			const step = typeof v === "string" && encodingOf(enc) === "utf16le" ? 2 : 1;
			const end = this.length - n.length;
			if (n.length === 0) return last ? Math.min(from, this.length) : Math.min(from, this.length);
			if (end < 0) return -1;
			if (last) {
				next: for (let i = Math.min(from, end); i >= 0; i -= step) {
					for (let j = 0; j < n.length; j++) if (this[i + j] !== n[j]) continue next;
					return i;
				}
				return -1;
			}
			for (let i = Uint8Array.prototype.indexOf.call(this, n[0], from); i >= 0 && i <= end; i = Uint8Array.prototype.indexOf.call(this, n[0], i + 1)) {
				let j = 1;
				while (j < n.length && this[i + j] === n[j]) j++;
				if (j === n.length && (step === 1 || (i - from) % 2 === 0)) return i;
			}
			return -1;
		}
		indexOf(v, from, enc) {
			return this._find(v, from, enc, false);
		}
		lastIndexOf(v, from, enc) {
			return this._find(v, from, enc, true);
		}
		includes(v, from, enc) {
			return this.indexOf(v, from, enc) !== -1;
		}
		_swap(n) {
			if (this.length % n) throw N.error(RangeError, "ERR_INVALID_BUFFER_SIZE", `Buffer size must be a multiple of ${n * 8}-bits`);
			for (let i = 0; i < this.length; i += n) this.subarray(i, i + n).reverse();
			return this;
		}
		swap16() {
			return this._swap(2);
		}
		swap32() {
			return this._swap(4);
		}
		swap64() {
			return this._swap(8);
		}
		[Symbol.for("nodejs.util.inspect.custom")]() {
			const shown = Array.from(new Uint8Array(this.buffer, this.byteOffset, Math.min(50, this.length)), (b) => HEX[b]).join(" ");
			const more = this.length - 50;
			return `<${this.constructor?.name ?? "Buffer"}${shown && ` ${shown}`}${more > 0 ? ` ... ${more} more byte${more > 1 ? "s" : ""}` : ""}>`;
		}
	};
	const at = (buf, offset, size) => {
		if (offset === undefined) offset = 0;
		if (typeof offset !== "number") throw N.argType("offset", "of type number", offset);
		if (offset >= 0 && offset + size <= buf.length && Number.isInteger(offset)) return offset;
		if (!Number.isInteger(offset)) throw outOfRange("offset", "an integer", offset);
		if (buf.length < size) throw N.error(RangeError, "ERR_BUFFER_OUT_OF_BOUNDS", "Attempt to access memory outside buffer bounds");
		throw outOfRange("offset", `>= 0 and <= ${buf.length - size}`, offset);
	};
	const sized = (n) => {
		if (typeof n !== "number") throw N.argType("byteLength", "of type number", n);
		if (!(Number.isInteger(n) && n >= 1 && n <= 6)) throw outOfRange("byteLength", ">= 1 and <= 6", n);
	};
	const readUInt = (buf, offset, size, le) => {
		const o = at(buf, offset, size);
		let v = 0;
		if (le) for (let i = size - 1; i >= 0; i--) v = v * 256 + buf[o + i];
		else for (let i = 0; i < size; i++) v = v * 256 + buf[o + i];
		return v;
	};
	const readInt = (buf, offset, size, le) => {
		const v = readUInt(buf, offset, size, le);
		const top = 2 ** (8 * size - 1);
		return v >= top ? v - top * 2 : v;
	};
	const writeInt = (buf, v, offset, size, le, signed) => {
		v = Number(v);
		const top = 2 ** (8 * size - (signed ? 1 : 0));
		if (v > top - 1 || v < (signed ? -top : 0)) {
			const range = size > 2 ? (signed ? `>= -(2 ** ${8 * size - 1}) and < 2 ** ${8 * size - 1}` : `>= 0 and < 2 ** ${8 * size}`) : `>= ${signed ? -top : 0} and <= ${top - 1}`;
			throw outOfRange("value", range, size > 2 ? String(v).replace(/\B(?=(\d{3})+(?!\d))/g, "_") : v);
		}
		const o = at(buf, offset, size);
		v = Math.trunc(v) || 0;
		if (v < 0) v += 2 ** (8 * size);
		for (let i = 0; i < size; i++) {
			buf[le ? o + i : o + size - 1 - i] = v % 256;
			v = Math.floor(v / 256);
		}
		return o + size;
	};
	const P = FirstBuffer.prototype;
	const method = (name, fn, ...more) => {
		for (const n of [name, ...more]) Object.defineProperty(P, n, { value: fn, writable: true, enumerable: true, configurable: true });
	};
	for (const [end, le] of [["LE", true], ["BE", false]]) {
		for (const size of [2, 4]) {
			const bits = size * 8;
			method(`readUInt${bits}${end}`, function (o) { return readUInt(this, o, size, le); }, `readUint${bits}${end}`);
			method(`readInt${bits}${end}`, function (o) { return readInt(this, o, size, le); });
			method(`writeUInt${bits}${end}`, function (v, o) { return writeInt(this, v, o, size, le, false); }, `writeUint${bits}${end}`);
			method(`writeInt${bits}${end}`, function (v, o) { return writeInt(this, v, o, size, le, true); });
		}
		method(`readUInt${end}`, function (o, n) { sized(n); return readUInt(this, o, n, le); }, `readUint${end}`);
		method(`readInt${end}`, function (o, n) { sized(n); return readInt(this, o, n, le); });
		method(`writeUInt${end}`, function (v, o, n) { sized(n); return writeInt(this, v, o, n, le, false); }, `writeUint${end}`);
		method(`writeInt${end}`, function (v, o, n) { sized(n); return writeInt(this, v, o, n, le, true); });
		for (const [name, size, kind] of [["Float", 4, "Float32"], ["Double", 8, "Float64"], ["BigInt64", 8, "BigInt64"], ["BigUInt64", 8, "BigUint64"]]) {
			const other = name === "BigUInt64" ? [`BigUint64${end}`] : [];
			method(`read${name}${end}`, function (o) { o = at(this, o, size); return new DataView(this.buffer, this.byteOffset)[`get${kind}`](o, le); }, ...other.map((n) => `read${n}`));
			method(`write${name}${end}`, function (v, o) {
				if (kind.startsWith("Big")) {
					if (typeof v !== "bigint") throw N.argType("value", "of type bigint", v);
					const [lo, hi] = kind === "BigInt64" ? [-(2n ** 63n), 2n ** 63n - 1n] : [0n, 2n ** 64n - 1n];
					if (v < lo || v > hi) throw outOfRange("value", kind === "BigInt64" ? ">= -(2n ** 63n) and < 2n ** 63n" : ">= 0n and < 2n ** 64n", v);
				}
				o = at(this, o, size);
				new DataView(this.buffer, this.byteOffset)[`set${kind}`](o, v, le);
				return o + size;
			}, ...other.map((n) => `write${n}`));
		}
	}
	method("readUInt8", function (o) { return this[at(this, o, 1)]; }, "readUint8");
	method("readInt8", function (o) { return readInt(this, o, 1, true); });
	method("writeUInt8", function (v, o) { return writeInt(this, v, o, 1, true, false); }, "writeUint8");
	method("writeInt8", function (v, o) { return writeInt(this, v, o, 1, true, true); });
	for (const enc of ["ascii", "base64", "base64url", "latin1", "hex", "ucs2", "utf8"]) {
		method(`${enc}Slice`, function (s, e) { return this.toString(enc, s, e); });
		method(`${enc}Write`, function (str, o, n) { return this.write(str, o, n, enc); });
	}
	// Node's `Buffer` is callable without `new` too (deprecated, still used:
	// `Buffer(n)`, `Buffer(string, enc)`, `Buffer(array)`), and `new
	// Buffer(string)` copies the string as `Buffer.from` does.
	function Buffer(v, encOrOffset, length) {
		const target = new.target ?? Buffer;
		if (typeof v === "number") return Reflect.construct(FirstBuffer, [v], target);
		if (isBufferLike(v)) {
			const offset = encOrOffset ?? 0;
			return Reflect.construct(FirstBuffer, [v, offset, length ?? v.byteLength - offset], target);
		}
		return FirstBuffer.from(v, encOrOffset, length);
	}
	Buffer.prototype = P;
	Object.defineProperty(P, "constructor", { value: Buffer, writable: true, configurable: true });
	Object.setPrototypeOf(Buffer, FirstBuffer);
	for (const k of ["copyOf"]) Object.defineProperty(FirstBuffer, k, { enumerable: false });
	Buffer.poolSize = 65536;
	N.maxLength = 2 ** 31 - 1;
	N.Buffer = Buffer;

	const utf8Ok = (u) => {
		const s = L.utf8dec(u);
		return !s.includes("\ufffd") || L.utf8enc(s).every((b, i) => b === u[i]);
	};
	N.buffer = {
		Buffer,
		kMaxLength: N.maxLength,
		kStringMaxLength: 2 ** 29 - 24,
		constants: { MAX_LENGTH: N.maxLength, MAX_STRING_LENGTH: 2 ** 29 - 24 },
		INSPECT_MAX_BYTES: 50,
		Blob: g.Blob,
		File: g.File,
		atob: g.atob,
		btoa: g.btoa,
		SlowBuffer: Buffer,
		isUtf8: (v) => utf8Ok(view8(v)),
		isAscii: (v) => view8(v).every((b) => b < 0x80),
		transcode: (v, from, to) => Buffer.from(decode(view8(v), from), to),
	};

	// The bytes of a character that came in pieces wait for the rest.
	class StringDecoder {
		constructor(enc) {
			if (enc !== undefined && enc !== null && encodingOf(enc) === undefined) throw N.error(TypeError, "ERR_UNKNOWN_ENCODING", `Unknown encoding: ${enc}`);
			this.encoding = encodingOf(enc);
			this._rest = Buffer.alloc(0);
		}
		get lastNeed() {
			return this._rest.length ? 1 : 0;
		}
		write(b) {
			if (typeof b === "string") return b;
			if (!ArrayBuffer.isView(b)) throw N.argType("buf", "an instance of Buffer, TypedArray, or DataView", b);
			let u = Buffer.from(view8(b));
			if (this._rest.length) u = Buffer.concat([this._rest, u]);
			let cut = u.length;
			if (this.encoding === "utf8") {
				for (let i = 1; i <= Math.min(3, u.length); i++) {
					const c = u[u.length - i];
					if ((c & 0xc0) === 0x80) continue;
					if ((c >= 0xf0 ? 4 : c >= 0xe0 ? 3 : c >= 0xc0 ? 2 : 1) > i) cut -= i;
					break;
				}
			} else if (this.encoding === "utf16le") {
				cut &= ~1;
				// Half of a surrogate pair waits for the other.
				if (cut >= 2 && (u[cut - 1] & 0xfc) === 0xd8) cut -= 2;
			} else if (this.encoding === "base64" || this.encoding === "base64url") cut -= cut % 3;
			this._rest = u.subarray(cut);
			return u.toString(this.encoding, 0, cut);
		}
		end(b) {
			const s = b === undefined ? "" : this.write(b);
			const rest = this._rest;
			this._rest = Buffer.alloc(0);
			// What is left of a UTF-8 character is one that cannot be read.
			return s + (rest.length ? (this.encoding === "utf8" ? "\ufffd" : rest.toString(this.encoding)) : "");
		}
		text(b, i) {
			this._rest = Buffer.alloc(0);
			return this.write(b.subarray(i));
		}
	}
	N.StringDecoder = StringDecoder;
})();
