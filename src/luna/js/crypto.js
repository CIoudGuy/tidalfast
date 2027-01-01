// `crypto`: random values, digests and HMAC keys, as Web Cryptography has
// them.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { DOMException } = g;
	const show = (C) => {
		Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
		Object.defineProperty(g, C.name, { value: C, writable: true, configurable: true });
	};

	const HASHES = { "sha-1": ["SHA-1", 512], "sha-256": ["SHA-256", 512], "sha-384": ["SHA-384", 1024], "sha-512": ["SHA-512", 1024] };
	const hashOf = (alg) => {
		const known = HASHES[String(alg?.name ?? alg).toLowerCase()];
		if (known === undefined) throw new DOMException("Algorithm: Unrecognized name", "NotSupportedError");
		return known;
	};
	const secret = Symbol("key");
	class CryptoKey {
		constructor(from, bytes, algorithm, extractable, usages) {
			if (from !== secret) throw new TypeError("Illegal constructor");
			Object.defineProperty(this, secret, { value: bytes });
			this.type = "secret";
			this.extractable = !!extractable;
			this.algorithm = algorithm;
			this.usages = [...new Set(usages)];
		}
	}
	const hmacKey = (bytes, algorithm, extractable, usages) => {
		const [hash] = hashOf(algorithm.hash);
		if (!Array.from(usages).every((u) => u === "sign" || u === "verify")) throw new DOMException("Cannot create a key using the specified key usages.", "SyntaxError");
		if (usages.length === 0) throw new DOMException("Usages cannot be empty when creating a key.", "SyntaxError");
		return new CryptoKey(secret, bytes, { name: "HMAC", hash: { name: hash }, length: bytes.length * 8 }, extractable, usages);
	};
	const only = (algorithm, name) => {
		if (String(algorithm?.name ?? algorithm).toUpperCase() !== name) throw new DOMException("Algorithm: Unrecognized name", "NotSupportedError");
	};
	const usable = (key, usage) => {
		if (!key.usages.includes(usage)) throw new DOMException("key.usages does not permit this operation", "InvalidAccessError");
	};
	const url64 = (bytes) => L.b64enc(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
	const hmac = (key, data) => L.b64dec(L.callOp("crypto.hmac", { alg: key.algorithm.hash.name.toLowerCase().replace("-", ""), key: L.b64enc(key[secret]), data: L.b64enc(data) }));
	// Digests and HMAC. Ciphers are not available to plugins (node.js says
	// the same), and the rest of the interface answers as a browser does for
	// an algorithm it does not have.
	class SubtleCrypto {
		async digest(algorithm, data) {
			const [name] = hashOf(algorithm);
			return L.b64dec(L.callOp("crypto.hash", { alg: name.toLowerCase().replace("-", ""), data: L.b64enc(data) })).buffer;
		}
		async importKey(format, data, algorithm, extractable, usages) {
			only(algorithm, "HMAC");
			if (format === "raw") return hmacKey(L.toU8(data).slice(), algorithm, extractable, usages);
			if (format === "jwk" && data?.kty === "oct") return hmacKey(L.b64dec(String(data.k).replace(/-/g, "+").replace(/_/g, "/") + "===".slice((String(data.k).length + 3) % 4)), algorithm, extractable, usages);
			throw new DOMException("Unsupported import key format for algorithm", "NotSupportedError");
		}
		async generateKey(algorithm, extractable, usages) {
			only(algorithm, "HMAC");
			const [, block] = hashOf(algorithm.hash);
			return hmacKey(L.randomBytes(Math.ceil((algorithm.length ?? block) / 8)), algorithm, extractable, usages);
		}
		async exportKey(format, key) {
			if (!key.extractable) throw new DOMException("key is not extractable", "InvalidAccessError");
			if (format === "raw") return key[secret].slice().buffer;
			if (format === "jwk") return { alg: `HS${key.algorithm.hash.name.slice(4)}`, ext: true, k: url64(key[secret]), key_ops: [...key.usages], kty: "oct" };
			throw new DOMException("Unsupported export key format for algorithm", "NotSupportedError");
		}
		async sign(algorithm, key, data) {
			only(algorithm, "HMAC");
			usable(key, "sign");
			return hmac(key, data).buffer;
		}
		async verify(algorithm, key, signature, data) {
			only(algorithm, "HMAC");
			usable(key, "verify");
			const [a, b] = [hmac(key, data), L.toU8(signature)];
			let differs = a.length ^ b.length;
			for (let i = 0; i < a.length; i++) differs |= a[i] ^ b[i % Math.max(b.length, 1)];
			return differs === 0;
		}
		async encrypt() {
			throw new DOMException("Ciphers are not available to plugins", "NotSupportedError");
		}
		async decrypt() {
			throw new DOMException("Ciphers are not available to plugins", "NotSupportedError");
		}
		async deriveBits() {
			throw new DOMException("Algorithm: Unrecognized name", "NotSupportedError");
		}
		async deriveKey() {
			throw new DOMException("Algorithm: Unrecognized name", "NotSupportedError");
		}
		async wrapKey() {
			throw new DOMException("Algorithm: Unrecognized name", "NotSupportedError");
		}
		async unwrapKey() {
			throw new DOMException("Algorithm: Unrecognized name", "NotSupportedError");
		}
	}
	class Crypto {
		getRandomValues(into) {
			if (!ArrayBuffer.isView(into) || into instanceof DataView || into instanceof Float32Array || into instanceof Float64Array) throw new DOMException("Failed to execute 'getRandomValues' on 'Crypto': The provided ArrayBufferView is not an integer array type", "TypeMismatchError");
			if (into.byteLength > 65536) throw new DOMException(`Failed to execute 'getRandomValues' on 'Crypto': The ArrayBufferView's byte length (${into.byteLength}) exceeds the number of bytes of entropy available via this API (65536).`, "QuotaExceededError");
			new Uint8Array(into.buffer, into.byteOffset, into.byteLength).set(L.randomBytes(into.byteLength));
			return into;
		}
		randomUUID() {
			const b = L.randomBytes(16);
			b[6] = (b[6] & 0x0f) | 0x40;
			b[8] = (b[8] & 0x3f) | 0x80;
			const h = Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
			return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
		}
		subtle = new SubtleCrypto();
	}
	for (const C of [CryptoKey, SubtleCrypto, Crypto]) show(C);
	g.crypto = new Crypto();
})();
