// Node's `crypto` for plugins' native code: hashes and random numbers.
// Ciphers are not offered (see "Ciphers are not available to plugins").
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const { Buffer, nextTick } = N;
	const { Transform } = N.stream;
	const { callOp } = L;
	const err = N.error;
	const HASHES = ["md5", "sha1", "sha224", "sha256", "sha384", "sha512"];
	const nameOf = (a) => String(a).toLowerCase().replace(/^rsa-/, "").replace(/-/g, "");
	const bytesOf = (data, encoding, name = "data") => {
		if (typeof data === "string") return Buffer.from(data, encoding && encoding !== "buffer" ? encoding : "utf8");
		if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
		if (data instanceof ArrayBuffer) return new Uint8Array(data);
		throw N.argType(name, "of type string or an instance of Buffer, TypedArray, or DataView", data);
	};
	const kState = Symbol("kState");
	const run = (alg, parts, key) => {
		const data = L.b64enc(Buffer.concat(parts));
		return Buffer.from(L.b64dec(key === undefined ? callOp("crypto.hash", { alg, data }) : callOp("crypto.hmac", { alg, key: L.b64enc(key), data })));
	};
	const known = (alg, what) => {
		const name = nameOf(alg);
		if (!HASHES.includes(name)) throw what === "hmac" ? err(Error, "ERR_CRYPTO_INVALID_DIGEST", `Invalid digest: ${alg}`) : new Error("Digest method not supported");
		return name;
	};
	function Hash(alg, opts, key) {
		if (!(this instanceof Hash)) return new Hash(alg, opts, key);
		if (typeof alg !== "string") throw N.argType("algorithm", "of type string", alg);
		Object.defineProperty(this, kState, { value: { alg: known(alg, key === undefined ? "hash" : "hmac"), parts: [], key, done: false, out: null } });
		Transform.call(this, opts);
	}
	Object.setPrototypeOf(Hash.prototype, Transform.prototype);
	Object.setPrototypeOf(Hash, Transform);
	const over = (s) => {
		s.out ??= run(s.alg, s.parts.splice(0), s.key);
		return Buffer.from(s.out);
	};
	const finalized = () => err(Error, "ERR_CRYPTO_HASH_FINALIZED", "Digest already called");
	Object.assign(Hash.prototype, {
		update(data, encoding) {
			const s = this[kState];
			if (s.done) throw finalized();
			// A copy: the caller may use its buffer again.
			s.parts.push(typeof data === "string" ? bytesOf(data, encoding) : new Uint8Array(bytesOf(data)));
			return this;
		},
		digest(encoding) {
			const s = this[kState];
			if (s.done) {
				// An hmac asked twice answers with nothing.
				if (s.key !== undefined) return encoding && encoding !== "buffer" ? "" : Buffer.alloc(0);
				throw finalized();
			}
			s.done = true;
			const out = over(s);
			return encoding && encoding !== "buffer" ? out.toString(encoding) : out;
		},
		copy(opts) {
			const s = this[kState];
			if (s.done) throw finalized();
			const h = new Hash(s.alg, opts, s.key);
			h[kState].parts = [...s.parts];
			return h;
		},
		_transform(chunk, encoding, cb) {
			this.update(chunk, encoding);
			cb();
		},
		_flush(cb) {
			// (As a stream it may still be asked for its digest.)
			this.push(over(this[kState]));
			cb();
		},
	});
	const keyOf = (key) => new Uint8Array(bytesOf(key, undefined, "key"));
	const later = (fn) => (...a) => {
		const cb = typeof a.at(-1) === "function" ? a.pop() : undefined;
		if (!cb) return fn(...a);
		let out;
		let e = null;
		try {
			out = fn(...a);
		} catch (e2) {
			e = e2;
		}
		nextTick(cb, e, out);
	};
	const randomBytes = later((n) => {
		if (typeof n !== "number") throw N.argType("size", "of type number", n);
		if (!Number.isInteger(n) || n < 0 || n > 2 ** 31 - 1) throw err(RangeError, "ERR_OUT_OF_RANGE", `The value of "size" is out of range. It must be >= 0 && <= 2147483647. Received ${n}`);
		const parts = [];
		for (let left = n; left > 0; left -= 1 << 20) parts.push(Buffer.from(L.randomBytes(Math.min(left, 1 << 20))));
		return parts.length === 1 ? parts[0] : Buffer.concat(parts);
	});
	const randomFillSync = (b, offset = 0, size) => {
		const view = bytesOf(b, undefined, "buf");
		size ??= view.byteLength - offset;
		view.set(randomBytes(size), offset);
		return b;
	};
	const randomInt = later((min, max) => {
		if (max === undefined) [min, max] = [0, min];
		if (!Number.isSafeInteger(min)) throw N.argType("min", "a safe integer", min);
		if (!Number.isSafeInteger(max)) throw N.argType("max", "a safe integer", max);
		const range = max - min;
		if (!(range > 0 && range <= 2 ** 48 - 1)) throw err(RangeError, "ERR_OUT_OF_RANGE", `The value of "max" is out of range. It must be greater than the value of "min" (${min}). Received ${max}`);
		// Every number as likely as the others.
		const limit = 2 ** 48 - (2 ** 48 % range);
		for (;;) {
			const x = randomBytes(6).readUIntBE(0, 6);
			if (x < limit) return (x % range) + min;
		}
	});
	const noCiphers = () => {
		throw new Error("Ciphers are not available to plugins");
	};
	// As in Node: a count that is no number gives an error, not a key made
	// in a single round.
	const count = (name, v, least) => {
		if (typeof v !== "number") throw N.argType(name, "of type number", v);
		if (!Number.isInteger(v) || v < least || v > 2 ** 31 - 1) throw err(RangeError, "ERR_OUT_OF_RANGE", `The value of "${name}" is out of range. It must be ${Number.isInteger(v) ? `>= ${least} && <= 2147483647` : "an integer"}. Received ${v}`);
	};
	// PBKDF2 (RFC 8018) and HKDF (RFC 5869) are made of hmacs.
	const pbkdf2Sync = (password, salt, iterations, length, digest) => {
		const alg = known(digest, "hmac");
		const key = keyOf(password);
		const s = keyOf(salt);
		count("iterations", iterations, 1);
		count("keylen", length, 0);
		const parts = [];
		let have = 0;
		for (let block = 1; have < length; block++) {
			const n = Buffer.alloc(4);
			n.writeUInt32BE(block);
			let u = run(alg, [s, n], key);
			const t = Buffer.from(u);
			for (let i = 1; i < iterations; i++) {
				u = run(alg, [u], key);
				for (let j = 0; j < t.length; j++) t[j] ^= u[j];
			}
			parts.push(t);
			have += t.length;
		}
		return Buffer.concat(parts).subarray(0, length);
	};
	const hkdfSync = (digest, ikm, salt, info, length) => {
		const alg = known(digest, "hmac");
		const prk = run(alg, [keyOf(ikm)], keyOf(salt));
		const parts = [];
		let t = Buffer.alloc(0);
		for (let i = 1, have = 0; have < length; i++, have += t.length) {
			t = run(alg, [t, keyOf(info), Uint8Array.of(i)], prk);
			parts.push(t);
		}
		return new Uint8Array(Buffer.concat(parts).subarray(0, length)).buffer;
	};
	const crypto = {
		Hash,
		Hmac: Hash,
		createHash: (alg, opts) => new Hash(alg, opts),
		createHmac: (alg, key, opts) => {
			if (key === undefined || key === null) throw N.argType("key", "of type string or an instance of ArrayBuffer, Buffer, TypedArray, DataView, KeyObject, or CryptoKey", key);
			return new Hash(alg, opts, keyOf(key));
		},
		hash: (alg, data, encoding = "hex") => {
			const out = run(known(alg), [bytesOf(data)]);
			return encoding === "buffer" ? out : out.toString(encoding);
		},
		randomBytes,
		pseudoRandomBytes: randomBytes,
		randomFillSync,
		randomFill: (b, ...a) => {
			const cb = a.pop();
			randomFillSync(b, ...a);
			nextTick(cb, null, b);
		},
		randomInt,
		randomUUID: () => g.crypto.randomUUID(),
		getRandomValues: (a) => g.crypto.getRandomValues(a),
		timingSafeEqual: (a, b) => {
			const x = bytesOf(a, undefined, "buf1");
			const y = bytesOf(b, undefined, "buf2");
			if (x.byteLength !== y.byteLength) throw err(RangeError, "ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH", "Input buffers must have the same byte length");
			let d = 0;
			for (let i = 0; i < x.byteLength; i++) d |= x[i] ^ y[i];
			return d === 0;
		},
		pbkdf2Sync,
		pbkdf2: later(pbkdf2Sync),
		hkdfSync,
		hkdf: later(hkdfSync),
		getHashes: () => HASHES.flatMap((h) => [`RSA-${h.toUpperCase()}`, h]).sort(),
		getCiphers: () => [],
		webcrypto: g.crypto,
		subtle: g.crypto.subtle,
		constants: {},
		createCipheriv: noCiphers,
		createDecipheriv: noCiphers,
	};
	crypto.default = crypto;
	N.crypto = crypto;
})();
