// `structuredClone` and the message channels that copy by its rules.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { EventTarget, Event } = g;
	const refuse = (what) => {
		throw new g.DOMException(`Failed to execute 'structuredClone' on 'Window': ${what} could not be cloned.`, "DataCloneError");
	};
	const ERRORS = new Set(["Error", "EvalError", "RangeError", "ReferenceError", "SyntaxError", "TypeError", "URIError"]);
	const kind = (x) => Object.prototype.toString.call(x).slice(8, -1);
	// Kept by reference: nothing can change them, or they stand for something
	// outside the script.
	const SHARED = ["Blob", "FileList", "CryptoKey", "ImageBitmap", "VideoFrame", "AudioData", "SharedArrayBuffer"];
	const RECT = { DOMRect: "x y width height", DOMRectReadOnly: "x y width height", DOMPoint: "x y z w", DOMPointReadOnly: "x y z w" };
	const isA = (x, name) => typeof g[name] === "function" && x instanceof g[name];
	const structuredClone = (value, options) => {
		const transfer = [...(options?.transfer ?? [])];
		for (const t of transfer) if (!(t instanceof ArrayBuffer) && !isA(t, "MessagePort") && !isA(t, "ImageBitmap") && !isA(t, "OffscreenCanvas") && !isA(t, "ReadableStream")) refuse("A value in the transfer list");
		const seen = new Map();
		const keep = (x, copy) => {
			seen.set(x, copy);
			return copy;
		};
		const buffer = (b) => seen.get(b) ?? keep(b, transfer.includes(b) && typeof b.transfer === "function" ? b.transfer() : b.slice(0));
		const fill = (copy, x) => {
			const keys = Object.keys(x);
			for (let i = 0; i < keys.length; i++) {
				const k = keys[i];
				const v = x[k];
				const t = typeof v;
				const own = t === "string" || t === "number" || t === "boolean" ? v : clone(v);
				if (k !== "__proto__") copy[k] = own;
				else Object.defineProperty(copy, k, { value: own, writable: true, enumerable: true, configurable: true });
			}
			return copy;
		};
		const list = (x) => fill(keep(x, new Array(x.length)), x);
		const record = (x) => fill(keep(x, {}), x);
		const clone = (x) => {
			if (typeof x === "function" || typeof x === "symbol") refuse(String(x));
			if (x === null || typeof x !== "object") return x;
			const met = seen.get(x);
			if (met !== undefined) return met;
			// Nearly all of what is copied, told apart without the rest.
			if (Array.isArray(x)) return list(x);
			const proto = Object.getPrototypeOf(x);
			if (proto === Object.prototype || proto === null) return record(x);
			if (x instanceof ArrayBuffer) return buffer(x);
			if (ArrayBuffer.isView(x)) {
				const { byteOffset, byteLength, length } = x;
				const of = x.buffer instanceof ArrayBuffer ? buffer(x.buffer) : x.buffer;
				const View = x instanceof DataView ? DataView : g[x[Symbol.toStringTag]];
				return keep(x, new View(of, byteOffset, length ?? byteLength));
			}
			switch (kind(x)) {
				case "Boolean":
				case "Number":
				case "String":
				case "BigInt":
					return keep(x, Object(x.valueOf()));
				case "Symbol":
					return refuse("Object");
				case "Date":
					return keep(x, new Date(x.getTime()));
				case "RegExp":
					return keep(x, new RegExp(x.source, x.flags));
				case "Promise":
				case "WeakMap":
				case "WeakSet":
				case "WeakRef":
				case "Generator":
					return refuse(`#<${kind(x)}>`);
			}
			if (x instanceof Map) {
				const copy = keep(x, new Map());
				for (const [k, v] of [...x]) copy.set(clone(k), clone(v));
				return copy;
			}
			if (x instanceof Set) {
				const copy = keep(x, new Set());
				for (const v of [...x]) copy.add(clone(v));
				return copy;
			}
			if (transfer.includes(x) || SHARED.some((name) => isA(x, name))) return keep(x, x);
			if (x instanceof g.DOMException) return keep(x, new g.DOMException(x.message, x.name));
			if (x instanceof Error) {
				const copy = keep(x, new g[ERRORS.has(x.name) ? x.name : "Error"](String(x.message)));
				if ("cause" in x) Object.defineProperty(copy, "cause", { value: clone(x.cause), writable: true, configurable: true });
				Object.defineProperty(copy, "stack", { value: String(x.stack), writable: true, configurable: true });
				return copy;
			}
			if (isA(x, "ImageData")) return keep(x, new g.ImageData(new Uint8ClampedArray(x.data), x.width, x.height));
			for (const name of Object.keys(RECT)) if (x.constructor === g[name] && g[name]) return keep(x, new g[name](...RECT[name].split(" ").map((k) => x[k])));
			// Whatever else belongs to the page or the runtime.
			if (x instanceof EventTarget || x instanceof Event || isA(x, "Response") || isA(x, "Request") || isA(x, "Headers") || isA(x, "FormData")) refuse(`${x.constructor?.name ?? "Object"} object`);
			return record(x);
		};
		const out = clone(value);
		for (const t of transfer) if (t instanceof ArrayBuffer && !seen.has(t)) t.transfer?.();
		return out;
	};
	Object.defineProperty(g, "structuredClone", { value: structuredClone, writable: true, configurable: true });

	const message = (init) => (typeof g.MessageEvent === "function" ? new g.MessageEvent("message", init) : Object.assign(new Event("message"), init));
	class MessagePort extends EventTarget {
		constructor() {
			super();
			this._peer = null;
			this._queue = [];
			this._started = false;
			this._closed = false;
			this._scheduled = false;
		}
		start() {
			if (this._closed || this._started) return;
			this._started = true;
			this._scheduleFlush();
		}
		close() {
			if (this._closed) return;
			this._closed = true;
			this._queue.length = 0;
			const peer = this._peer;
			this._peer = null;
			if (peer && peer._peer === this) peer._peer = null;
		}
		postMessage(data, options) {
			const transfer = Array.isArray(options) ? options : (options?.transfer ?? []);
			const copy = structuredClone(data, { transfer });
			const peer = this._peer;
			if (this._closed || !peer || peer._closed) return;
			peer._queue.push({ data: copy, ports: transfer.filter((x) => x instanceof MessagePort) });
			if (peer._started) peer._scheduleFlush();
		}
		_scheduleFlush() {
			if (this._scheduled || !this._started || this._closed || this._queue.length === 0) return;
			this._scheduled = true;
			g.setTimeout(() => {
				this._scheduled = false;
				while (this._started && !this._closed && this._queue.length > 0) {
					const ev = message({ ...this._queue.shift(), origin: "", lastEventId: "", source: null });
					this.dispatchEvent(ev);
				}
			}, 0);
		}
	}
	// Setting `onmessage` also starts the port.
	L.handlers(MessagePort, ["onmessage", "onmessageerror"]);
	const onmessage = Object.getOwnPropertyDescriptor(MessagePort.prototype, "onmessage");
	Object.defineProperty(MessagePort.prototype, "onmessage", {
		...onmessage,
		set(fn) {
			onmessage.set.call(this, fn);
			if (typeof fn === "function") this.start();
		},
	});
	g.MessagePort ??= MessagePort;
	g.MessageChannel ??= class MessageChannel {
		constructor() {
			this.port1 = new MessagePort();
			this.port2 = new MessagePort();
			this.port1._peer = this.port2;
			this.port2._peer = this.port1;
		}
	};
})();
