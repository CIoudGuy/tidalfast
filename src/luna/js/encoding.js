// Text and bytes: `TextEncoder` and `TextDecoder` as the Encoding standard
// has them. UTF-8 and UTF-16 keep the start of a character that is not
// complete between two pieces of a stream here; the other encodings are
// decoded by src/luna/text.rs.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const EMPTY = new Uint8Array(0);

	class TextEncoder {
		get encoding() {
			return "utf-8";
		}
		encode(text = "") {
			return L.utf8enc(text);
		}
		encodeInto(text, into) {
			text = String(text);
			if (!(into instanceof Uint8Array)) throw new TypeError("Failed to execute 'encodeInto' on 'TextEncoder': parameter 2 is not of type 'Uint8Array'.");
			const bytes = L.utf8enc(text);
			if (bytes.length <= into.length) {
				into.set(bytes);
				return { read: text.length, written: bytes.length };
			}
			// Whole characters only.
			let written = into.length;
			while (written > 0 && (bytes[written] & 0xc0) === 0x80) written--;
			const fits = bytes.subarray(0, written);
			into.set(fits);
			return { read: L.utf8dec(fits).length, written };
		}
	}

	// A label ("latin1", "UTF8") as its encoding's name, or null.
	const names = new Map([["utf-8", "utf-8"]]);
	const nameOf = (label) => {
		label = String(label).replace(/^[\t\n\f\r ]+|[\t\n\f\r ]+$/g, "").toLowerCase();
		let name = names.get(label);
		if (name === undefined) {
			name = L.callOp("text.label", { label });
			if (names.size < 64) names.set(label, name);
		}
		return name;
	};
	// How many bytes at the end begin a character the next piece completes.
	const openUtf8 = (u) => {
		for (let n = 1; n <= 3 && n <= u.length; n++) {
			const b = u[u.length - n];
			if ((b & 0xc0) === 0x80) continue;
			const size = b >= 0xc2 && b < 0xe0 ? 2 : b >= 0xe0 && b < 0xf0 ? 3 : b >= 0xf0 && b < 0xf5 ? 4 : 1;
			if (size <= n) return 0;
			// Broken already: a second byte this first one cannot have.
			const second = n > 1 ? u[u.length - n + 1] : 0x90;
			const broken = (b === 0xe0 && second < 0xa0 && n > 1) || (b === 0xed && second > 0x9f) || (b === 0xf0 && second < 0x90) || (b === 0xf4 && n > 1 && second > 0x8f);
			return broken ? 0 : n;
		}
		return 0;
	};
	const openUtf16 = (u, big) => {
		const odd = u.length % 2;
		const last = u.length - odd - 2;
		const lead = last >= 0 && (u[last + (big ? 0 : 1)] & 0xfc) === 0xd8;
		return odd + (lead ? 2 : 0);
	};
	// The encodings whose characters may take more than one byte; every
	// other byte of the rest stands alone.
	const LONG = new Set(["big5", "euc-jp", "euc-kr", "gbk", "gb18030", "shift_jis", "iso-2022-jp"]);
	// How many bytes are done with: in the longer encodings a byte below 0x30
	// is never part of a longer character, so what ends in one is decoded for
	// good and not again. ISO-2022-JP carries its mode across any byte.
	const settled = (u, name) => {
		if (!LONG.has(name)) return u.length;
		if (name === "iso-2022-jp") return 0;
		let n = u.length;
		while (n > 0 && u[n - 1] >= 0x30) n--;
		return n;
	};
	const joined = (a, b) => {
		const out = new Uint8Array(a.length + b.length);
		out.set(a);
		out.set(b, a.length);
		return out;
	};

	class TextDecoder {
		#name;
		#fatal;
		#ignoreBOM;
		// The bytes a stream's next piece continues, and for the encodings
		// decoded from their start each time, what was given out of them.
		#held = EMPTY;
		#given = 0;
		#begun = false;
		constructor(label = "utf-8", options = undefined) {
			const name = nameOf(label);
			if (name === null) throw new RangeError(`Failed to construct 'TextDecoder': The encoding label provided ('${label}') is invalid.`);
			this.#name = name;
			this.#fatal = !!options?.fatal;
			this.#ignoreBOM = !!options?.ignoreBOM;
		}
		get encoding() {
			return this.#name;
		}
		get fatal() {
			return this.#fatal;
		}
		get ignoreBOM() {
			return this.#ignoreBOM;
		}
		#other(bytes, last) {
			const text = L.callOp("text.decode", { encoding: this.#name, data: L.b64enc(bytes), last, fatal: this.#fatal });
			if (text === null) throw new TypeError("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid.");
			return text;
		}
		decode(input = undefined, options = undefined) {
			const last = !options?.stream;
			let bytes = input === undefined ? EMPTY : L.toU8(input);
			if (this.#held.length > 0) bytes = joined(this.#held, bytes);
			const utf8 = this.#name === "utf-8";
			let text;
			try {
				if (utf8 || this.#name.startsWith("utf-16")) {
					const keep = last ? 0 : utf8 ? openUtf8(bytes) : openUtf16(bytes, this.#name === "utf-16be");
					const now = keep > 0 ? bytes.subarray(0, bytes.length - keep) : bytes;
					text = utf8 ? L.utf8dec(now) : now.length > 0 ? this.#other(now, last) : "";
					// A replacement character the bytes did not spell is an error.
					if (utf8 && this.#fatal && text.includes("\ufffd")) this.#other(now, last);
					this.#held = keep > 0 ? bytes.slice(bytes.length - keep) : EMPTY;
				} else {
					// Decoding a stream from its start at every piece would
					// take longer with each one.
					const cut = settled(bytes, this.#name);
					let done = "";
					if (cut > 0) {
						done = this.#other(bytes.subarray(0, cut), false).slice(this.#given);
						this.#given = 0;
						bytes = bytes.subarray(cut);
					}
					const all = bytes.length > 0 ? this.#other(bytes, last) : "";
					text = done + all.slice(this.#given);
					this.#given = last ? 0 : all.length;
					this.#held = last ? EMPTY : bytes.slice();
				}
			} catch (err) {
				this.#held = EMPTY;
				this.#given = 0;
				this.#begun = false;
				throw err;
			}
			if (!this.#begun && text.length > 0) {
				this.#begun = true;
				if (!this.#ignoreBOM && text.charCodeAt(0) === 0xfeff && (utf8 || this.#name.startsWith("utf-16"))) text = text.slice(1);
			}
			if (last) this.#begun = false;
			return text;
		}
	}
	for (const C of [TextEncoder, TextDecoder]) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
	g.TextEncoder = TextEncoder;
	g.TextDecoder = TextDecoder;
})();
