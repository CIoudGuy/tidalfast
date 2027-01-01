// Luna compatibility runtime: module blobs, dedicated-thread Web Workers,
// and the native transformers.js depth-estimation stand-in.
//
// - `import(blobUrl)` of JavaScript a plugin made runs as that plugin
//   (Rust's resolver asks `__luna_module` whose blob it is and for its
//   source).
// - `Worker` runs in a dedicated QuickJS runtime on a background OS thread
//   (src/luna/worker.rs), with structured-clone + binary-buffer messaging
//   over Rust channels so heavy DSP/WebCodecs work never blocks the main
//   Luna thread, sibling plugins, or UI animation frames.
// - transformers.js, when a plugin loads it as a module blob, is answered
//   by a stand-in whose depth-estimation pipeline runs natively
//   (src/luna/depth.rs) on the model files fetched through the plugin's own
//   `env.fetch`. Other pipelines say they are not available.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const D = g.__depth;
	const W = g.__worker;
	const inWorker = !!g.__lunaWorker;
	const workerCfg = g.__lunaWorker || null;
	const { callOpAsync } = L;

	// One value handed to a module's first line through a global that line
	// deletes: a module's source can name nothing else of the runtime.
	const handoff = (value) => {
		const key = `__lunaHandoff_${g.crypto.randomUUID().replace(/-/g, "")}`;
		Object.defineProperty(g, key, { value, configurable: true, enumerable: false, writable: false });
		return `const __luna_h = globalThis[${JSON.stringify(key)}]; delete globalThis[${JSON.stringify(key)}]; `;
	};

	// ---------------------------------------------------------------- structured clone wire codec
	// Every non-primitive value is encoded as a tagged array `[tag, ...]` so
	// user object property names can never collide with protocol tags, while
	// ArrayBuffers / TypedArrays / Blobs / ImageBitmaps pass raw bytes in a
	// side list of ArrayBuffers (zero base64 overhead).
	const VIEW_CTORS = {
		Int8Array,
		Uint8Array,
		Uint8ClampedArray,
		Int16Array,
		Uint16Array,
		Int32Array,
		Uint32Array,
		Float32Array,
		Float64Array,
		BigInt64Array,
		BigUint64Array,
		DataView,
	};
	const transferList = (t) => (Array.isArray(t) ? t : Array.isArray(t?.transfer) ? t.transfer : []);

	const packMessage = (value, transfer) => {
		const moved = new Set(transferList(transfer));
		const bufs = [];
		const seen = new Map();
		const seenBufs = new Map();
		const toCloseBitmaps = [];
		let nextRef = 0;

		const addBuf = (ab) => {
			if (seenBufs.has(ab)) return seenBufs.get(ab);
			const idx = bufs.length;
			bufs.push(ab);
			seenBufs.set(ab, idx);
			return idx;
		};

		const enc = (x) => {
			if (x === null) return null;
			const ty = typeof x;
			if (ty === "undefined") return [3];
			if (ty === "boolean" || ty === "string") return x;
			if (ty === "number") {
				if (Number.isNaN(x)) return [4, "NaN"];
				if (x === Infinity) return [4, "Inf"];
				if (x === -Infinity) return [4, "-Inf"];
				if (Object.is(x, -0)) return [4, "-0"];
				return x;
			}
			if (ty === "bigint") return [5, x.toString()];
			if (ty === "function" || ty === "symbol") {
				throw new g.DOMException("A function or symbol could not be cloned.", "DataCloneError");
			}
			if (seen.has(x)) return [2, seen.get(x)];
			if (x instanceof ArrayBuffer) {
				const id = nextRef++;
				seen.set(x, id);
				return [11, id, addBuf(x)];
			}
			if (ArrayBuffer.isView(x)) {
				const id = nextRef++;
				seen.set(x, id);
				const name = x.constructor?.name ?? "Uint8Array";
				if (!moved.has(x.buffer) && !seenBufs.has(x.buffer) && (x.byteOffset > 0 || x.byteLength * 2 < x.buffer.byteLength)) {
					const idx = bufs.length;
					bufs.push(x.buffer.slice(x.byteOffset, x.byteOffset + x.byteLength));
					return [12, id, name, idx, 0, x.byteLength];
				}
				return [12, id, name, addBuf(x.buffer), x.byteOffset, x.byteLength];
			}
			if (g.ImageBitmap && x instanceof g.ImageBitmap) {
				const id = nextRef++;
				seen.set(x, id);
				const info = L.media?.readBitmap?.(x);
				if (!info) return [14, id, 0, 0, -1];
				const idx = bufs.length;
				bufs.push(info.rgba);
				if (moved.has(x)) toCloseBitmaps.push(x);
				return [14, id, info.w, info.h, idx];
			}
			if (g.Blob && x instanceof g.Blob) {
				const id = nextRef++;
				seen.set(x, id);
				const raw = L.blobBytes(x);
				const idx = bufs.length;
				if (raw instanceof Uint8Array) {
					bufs.push(raw.byteOffset === 0 && raw.byteLength === raw.buffer.byteLength ? raw.buffer : raw.slice().buffer);
				} else {
					bufs.push(new ArrayBuffer(0));
				}
				return [13, id, String(x.type ?? ""), idx];
			}
			if (x instanceof Date) {
				const id = nextRef++;
				seen.set(x, id);
				return [6, id, x.getTime()];
			}
			if (x instanceof RegExp) {
				const id = nextRef++;
				seen.set(x, id);
				return [7, id, x.source, x.flags];
			}
			if (x instanceof Map) {
				const id = nextRef++;
				seen.set(x, id);
				const pairs = [];
				for (const [k, v] of x) pairs.push(enc(k), enc(v));
				return [8, id, pairs];
			}
			if (x instanceof Set) {
				const id = nextRef++;
				seen.set(x, id);
				const items = [];
				for (const v of x) items.push(enc(v));
				return [9, id, items];
			}
			if (x instanceof Error) {
				const id = nextRef++;
				seen.set(x, id);
				return [10, id, String(x.name ?? "Error"), String(x.message ?? ""), x.stack == null ? null : String(x.stack)];
			}
			if (Array.isArray(x)) {
				const id = nextRef++;
				seen.set(x, id);
				const items = new Array(x.length);
				for (let i = 0; i < x.length; i++) items[i] = enc(x[i]);
				return [0, id, items];
			}
			const id = nextRef++;
			seen.set(x, id);
			const pairs = [];
			for (const k of Object.keys(x)) pairs.push(k, enc(x[k]));
			return [1, id, pairs];
		};

		const tree = enc(value);
		const meta = JSON.stringify(tree);
		for (const bm of toCloseBitmaps) {
			try {
				bm.close();
			} catch {}
		}
		return { meta, bufs };
	};

	const unpackMessage = (metaJson, bufs) => {
		const tree = JSON.parse(metaJson);
		const refs = new Map();

		const dec = (node) => {
			if (!Array.isArray(node)) return node;
			const tag = node[0];
			switch (tag) {
				case 0: {
					const out = [];
					refs.set(node[1], out);
					for (const item of node[2]) out.push(dec(item));
					return out;
				}
				case 1: {
					const out = {};
					refs.set(node[1], out);
					const pairs = node[2];
					for (let i = 0; i < pairs.length; i += 2) out[pairs[i]] = dec(pairs[i + 1]);
					return out;
				}
				case 2:
					return refs.get(node[1]);
				case 3:
					return undefined;
				case 4:
					return node[1] === "NaN" ? NaN : node[1] === "Inf" ? Infinity : node[1] === "-Inf" ? -Infinity : -0;
				case 5:
					return BigInt(node[1]);
				case 6: {
					const d = new Date(node[2]);
					refs.set(node[1], d);
					return d;
				}
				case 7: {
					const r = new RegExp(node[2], node[3]);
					refs.set(node[1], r);
					return r;
				}
				case 8: {
					const m = new Map();
					refs.set(node[1], m);
					const pairs = node[2];
					for (let i = 0; i < pairs.length; i += 2) m.set(dec(pairs[i]), dec(pairs[i + 1]));
					return m;
				}
				case 9: {
					const s = new Set();
					refs.set(node[1], s);
					for (const item of node[2]) s.add(dec(item));
					return s;
				}
				case 10: {
					const e = new Error(node[3]);
					e.name = node[2];
					if (node[4] != null) e.stack = node[4];
					refs.set(node[1], e);
					return e;
				}
				case 11: {
					const ab = bufs[node[2]] ?? new ArrayBuffer(0);
					refs.set(node[1], ab);
					return ab;
				}
				case 12: {
					const Ctor = VIEW_CTORS[node[2]] ?? Uint8Array;
					const ab = bufs[node[3]] ?? new ArrayBuffer(0);
					const off = node[4] || 0;
					const len = node[5] || 0;
					const v = Ctor === DataView ? new DataView(ab, off, len) : new Ctor(ab, off, len / (Ctor.BYTES_PER_ELEMENT || 1));
					refs.set(node[1], v);
					return v;
				}
				case 13: {
					const ab = bufs[node[3]] ?? new ArrayBuffer(0);
					const b = new g.Blob([new Uint8Array(ab)], { type: node[2] });
					refs.set(node[1], b);
					return b;
				}
				case 14: {
					const ab = node[4] >= 0 ? bufs[node[4]] : null;
					const bm = L.media?.makeBitmapFromRgba?.(node[2], node[3], ab) ?? null;
					refs.set(node[1], bm);
					return bm;
				}
				default:
					return undefined;
			}
		};

		return dec(tree);
	};

	// ---------------------------------------------------------------- transformers.js
	// transformers.js's bundle, from what every build of it carries.
	const isTransformers = (src) => src.length > 100000 && src.includes("transformers.js_config") && src.includes("huggingface/transformers.js") && /\bas pipeline\b/.test(src);
	// dtype -> model file suffix, as transformers.js names them.
	const SUFFIX = { fp32: "", fp16: "_fp16", int8: "_int8", uint8: "_uint8", q8: "_quantized", q4: "_q4", q4f16: "_q4f16", bnb4: "_bnb4" };
	const UNLOADED = "depth model unloaded";
	const constrain = (val, multiple, min = 0, max = null) => {
		let x = Math.round(val / multiple) * multiple;
		if (max !== null && x > max) x = Math.floor(val / multiple) * multiple;
		if (x < min) x = Math.ceil(val / multiple) * multiple;
		return x;
	};
	const three = (v) => (Array.isArray(v) ? v.map(Number) : typeof v === "number" ? [v, v, v] : null);

	const defaultFetch = (...a) => g.fetch(...a);
	const makeTransformers = (version) => {
		const env = {
			version,
			backends: { onnx: { wasm: { numThreads: 1, proxy: false }, webgpu: {}, logLevel: "warning" } },
			allowRemoteModels: true,
			remoteHost: "https://huggingface.co/",
			remotePathTemplate: "{model}/resolve/{revision}/",
			allowLocalModels: false,
			localModelPath: "/models/",
			useFS: false,
			useBrowserCache: true,
			useFSCache: false,
			useCustomCache: false,
			customCache: null,
			useWasmCache: true,
			cacheKey: "transformers-cache",
			fetch: defaultFetch,
		};
		class Tensor {
			constructor(type, data, dims) {
				this.type = type;
				this.data = data;
				this.dims = dims;
			}
			get size() {
				return this.dims.reduce((a, b) => a * b, 1);
			}
			tolist() {
				return Array.from(this.data);
			}
		}
		class RawImage {
			constructor(data, width, height, channels) {
				this.data = data;
				this.width = width;
				this.height = height;
				this.channels = channels;
			}
			get size() {
				return [this.width, this.height];
			}
			static async fromBlob(blob) {
				const bitmap = await g.createImageBitmap(blob);
				const canvas = new g.OffscreenCanvas(bitmap.width, bitmap.height);
				const ctx = canvas.getContext("2d");
				ctx.drawImage(bitmap, 0, 0);
				bitmap.close();
				return new RawImage(ctx.getImageData(0, 0, canvas.width, canvas.height).data, canvas.width, canvas.height, 4);
			}
			static async fromURL(url) {
				const res = await env.fetch(String(url));
				if (!res.ok) throw new Error(`Unable to read image from "${url}" (${res.status} ${res.statusText})`);
				return RawImage.fromBlob(await res.blob());
			}
			static async read(input) {
				if (input instanceof RawImage) return input;
				if (input instanceof g.Blob) return RawImage.fromBlob(input);
				return RawImage.fromURL(input);
			}
		}
		const fileUrl = (model, file, revision) => env.remoteHost + env.remotePathTemplate.replaceAll("{model}", model).replaceAll("{revision}", encodeURIComponent(revision)) + file;
		// The plugin's own `env.fetch` when it set one (3d-cover's goes to its
		// cache); else a plain GET made for the plugin that asked.
		const get = async (plugin, model, file, revision) => {
			const url = fileUrl(model, file, revision);
			const res = env.fetch === defaultFetch ? await L.nativeFetchFor(plugin, url) : await env.fetch(url);
			if (!res?.ok) throw new Error(`Could not locate file: "${url}".`);
			return res;
		};
		const pipeline = async (task, model, options = {}) => {
			// The plugin asking, while its code is on the stack: the native work
			// below runs after awaits, when only the runtime's is.
			const plugin = L.pluginFromStack() ?? L.running ?? workerCfg?.plugin ?? null;
			if (task !== "depth-estimation") throw new Error(`Tidalfast runs only the "depth-estimation" pipeline of transformers.js, not "${task}"`);
			model ??= "onnx-community/depth-anything-v2-small";
			const { device, dtype, revision = "main" } = options ?? {};
			const dev = String(device ?? "wasm").toLowerCase();
			if (!["wasm", "cpu", "auto"].includes(dev)) throw new Error(`Unsupported device: "${dev}". Tidalfast runs this model on the CPU (device "wasm").`);
			const dt = String((dtype && typeof dtype === "object" ? dtype.model : dtype) ?? "q8");
			if (!(dt in SUFFIX)) throw new Error(`Invalid dtype: ${dt}. Should be one of: ${Object.keys(SUFFIX).join(", ")}`);
			const config = await (await get(plugin, model, "config.json", revision)).json();
			const pre = await (await get(plugin, model, "preprocessor_config.json", revision)).json();
			const file = `onnx/model${SUFFIX[dt]}.onnx`;
			const load = async () => {
				const res = await get(plugin, model, file, revision);
				const bytes = new Uint8Array(await res.arrayBuffer());
				const id = D.stage(bytes.buffer, bytes.byteOffset, bytes.byteLength);
				return (await callOpAsync("depth.load", { plugin, bytes: id })).model;
			};
			let handle = await load();
			const image_processor = { config: pre, size: pre.size, do_resize: pre.do_resize ?? true, keep_aspect_ratio: pre.keep_aspect_ratio, ensure_multiple_of: pre.ensure_multiple_of };
			// transformers.js's get_resize_output_image_size, read at each
			// call (3d-cover sets `processor.image_processor.size`).
			const target = (w, h) => {
				const size = image_processor.size;
				if (image_processor.do_resize === false || !size) return [w, h];
				if (size.width !== undefined && size.height !== undefined) {
					let [nw, nh] = [size.width, size.height];
					if (pre.keep_aspect_ratio && pre.ensure_multiple_of) {
						let sh = nh / h;
						let sw = nw / w;
						if (Math.abs(1 - sw) < Math.abs(1 - sh)) sh = sw;
						else sw = sh;
						nh = constrain(sh * h, pre.ensure_multiple_of);
						nw = constrain(sw * w, pre.ensure_multiple_of);
					}
					return [nw, nh];
				}
				if (size.shortest_edge !== undefined) {
					const s = size.shortest_edge / Math.min(w, h);
					return [Math.round(w * s), Math.round(h * s)];
				}
				return [w, h];
			};
			const one = async (input) => {
				const image = await RawImage.read(input);
				const { width, height, channels } = image;
				const px = image.data instanceof Uint8Array || image.data instanceof Uint8ClampedArray ? image.data : Uint8Array.from(image.data);
				const ask = () => ({
					plugin,
					model: handle,
					image: D.stage(px.buffer, px.byteOffset, px.byteLength),
					width,
					height,
					channels,
					size: target(width, height),
					rescale: pre.do_rescale === false ? null : (pre.rescale_factor ?? 1 / 255),
					mean: pre.do_normalize === false ? null : three(pre.image_mean),
					std: pre.do_normalize === false ? null : three(pre.image_std),
				});
				let r;
				try {
					r = await callOpAsync("depth.run", ask());
				} catch (err) {
					// The idle model went: load it again (from the plugin's cache).
					if (String(err?.message) !== UNLOADED) throw err;
					handle = await load();
					r = await callOpAsync("depth.run", ask());
				}
				const depth = new Uint8Array(D.take(r.depth) ?? new ArrayBuffer(0));
				const predicted = new Float32Array(D.take(r.predicted) ?? new ArrayBuffer(0));
				return { predicted_depth: new Tensor("float32", predicted, [r.height, r.width]), depth: new RawImage(depth, r.width, r.height, 1) };
			};
			const pipe = async function (images) {
				if (!Array.isArray(images)) return one(images);
				const out = [];
				for (const im of images) out.push(await one(im));
				return out;
			};
			Object.assign(pipe, {
				task,
				model: { config },
				processor: { image_processor, config: pre },
				tokenizer: null,
				dispose: async () => {
					await callOpAsync("depth.free", { plugin, model: handle }).catch(() => {});
				},
			});
			return pipe;
		};
		return { env, pipeline, RawImage, Tensor };
	};

	const transformersSource = (src) => {
		const version = /"(\d+\.\d+\.\d+(?:-[\w.]+)?)"/.exec(src.slice(0, 4000))?.[1] ?? "";
		const lib = makeTransformers(version);
		return `${handoff(lib)}${Object.keys(lib)
			.map((k) => `export const ${k} = __luna_h.${k};`)
			.join(" ")} export default __luna_h;`;
	};

	// ---------------------------------------------------------------- worker thread scope
	if (inWorker) {
		L.allowAccountWrite ??= async () => false;
		L.allowOpenApi ??= async () => false;
		g.MessageEvent ??= class MessageEvent extends g.Event {
			constructor(type, init = {}) {
				super(type, init);
				this.data = init.data ?? null;
				this.origin = init.origin ?? "";
				this.lastEventId = init.lastEventId ?? "";
				this.source = init.source ?? null;
				this.ports = init.ports ?? [];
			}
		};
		g.ErrorEvent ??= class ErrorEvent extends g.Event {
			constructor(type, init = {}) {
				super(type, init);
				this.message = init.message ?? "";
				this.filename = init.filename ?? "";
				this.lineno = init.lineno ?? 0;
				this.colno = init.colno ?? 0;
				this.error = init.error;
			}
		};

		class WorkerGlobalScope extends g.EventTarget {}
		class DedicatedWorkerGlobalScope extends WorkerGlobalScope {}
		g.WorkerGlobalScope = WorkerGlobalScope;
		g.DedicatedWorkerGlobalScope = DedicatedWorkerGlobalScope;

		try {
			delete g.window;
		} catch {}
		try {
			delete g.document;
		} catch {}

		Object.setPrototypeOf(g, DedicatedWorkerGlobalScope.prototype);
		g.self = g;
		g.name = String(workerCfg?.name ?? "");

		// Listener table directly for `globalThis` (since `EventTarget`'s `#l`
		// private field cannot be installed on the existing global object).
		const scopeListeners = new Map();
		g.addEventListener = (type, cb, opts) => {
			if (!cb) return;
			const capture = typeof opts === "boolean" ? opts : !!opts?.capture;
			const once = typeof opts === "object" && !!opts?.once;
			const signal = typeof opts === "object" ? opts?.signal : undefined;
			if (signal?.aborted) return;
			let list = scopeListeners.get(type);
			if (!list) {
				list = [];
				scopeListeners.set(type, list);
			}
			if (list.some((x) => x.cb === cb && x.capture === capture)) return;
			const entry = { cb, once, capture, signal: null, onAbort: null };
			if (signal && typeof signal.addEventListener === "function") {
				entry.signal = signal;
				entry.onAbort = () => g.removeEventListener(type, cb, capture);
				signal.addEventListener("abort", entry.onAbort, { once: true });
			}
			list.push(entry);
		};
		g.removeEventListener = (type, cb, opts) => {
			const list = scopeListeners.get(type);
			if (!list) return;
			const capture = typeof opts === "boolean" ? opts : !!opts?.capture;
			const next = [];
			for (const x of list) {
				if (x.cb === cb && x.capture === capture) {
					if (x.signal && x.onAbort) x.signal.removeEventListener("abort", x.onAbort);
					continue;
				}
				next.push(x);
			}
			if (next.length) scopeListeners.set(type, next);
			else scopeListeners.delete(type);
		};
		g.dispatchEvent = (ev) => {
			ev.target ??= g;
			ev.currentTarget = g;
			for (const x of [...(scopeListeners.get(ev.type) ?? [])]) {
				if (x.once) g.removeEventListener(ev.type, x.cb, x.capture);
				try {
					const ret = typeof x.cb === "function" ? x.cb.call(g, ev) : x.cb.handleEvent(ev);
					if (ret && typeof ret.then === "function") {
						ret.catch((err) => W.error(String(err?.message ?? err)));
					}
				} catch (err) {
					W.error(String(err?.message ?? err));
				}
				if (ev._stop) break;
			}
			return !ev.defaultPrevented;
		};

		const handlers = { onmessage: null, onerror: null, onmessageerror: null };
		for (const prop of ["onmessage", "onerror", "onmessageerror"]) {
			const evName = prop.slice(2);
			Object.defineProperty(g, prop, {
				configurable: true,
				enumerable: true,
				get() {
					return handlers[prop];
				},
				set(fn) {
					const prev = handlers[prop];
					if (prev) g.removeEventListener(evName, prev);
					handlers[prop] = typeof fn === "function" ? fn : null;
					if (handlers[prop]) g.addEventListener(evName, handlers[prop]);
				},
			});
		}

		let closed = false;
		g.postMessage = (data, transfer) => {
			if (closed) return;
			const { meta, bufs } = packMessage(data, transfer);
			W.post(meta, bufs);
		};
		g.close = () => {
			if (closed) return;
			closed = true;
			W.close();
		};
		g.importScripts = () => {
			throw new g.DOMException("importScripts is not available in Tidalfast's workers; use a module worker", "NotSupportedError");
		};

		let ready = false;
		const queued = [];
		const deliverLocal = (meta, bufs) => {
			if (closed) return;
			let data;
			try {
				data = unpackMessage(meta, bufs);
			} catch (err) {
				W.error(String(err?.message ?? err));
				return;
			}
			g.dispatchEvent(new g.MessageEvent("message", { data }));
		};
		const flushQueued = () => {
			for (const item of queued.splice(0)) {
				if (closed) break;
				deliverLocal(item.meta, item.bufs);
			}
		};

		g.__worker_start = (url, src, filename, isModule) => {
			if (isModule) {
				import(url).then(
					() => {
						ready = true;
						flushQueued();
					},
					(err) => {
						W.error(String(err?.message ?? err));
						g.close();
					},
				);
			} else {
				try {
					L.evalAs(src, filename);
					ready = true;
					flushQueued();
				} catch (err) {
					W.error(String(err?.message ?? err));
					g.close();
				}
			}
		};
		g.__worker_message = (meta, bufs) => {
			if (closed) return;
			if (!ready) {
				queued.push({ meta, bufs });
				return;
			}
			deliverLocal(meta, bufs);
		};
		g.__luna_module = (_url, rawSrc) => {
			const src = String(rawSrc ?? "");
			if (isTransformers(src)) return transformersSource(src);
			return src;
		};
		return;
	}

	// ---------------------------------------------------------------- main thread Worker proxy
	const workersByHandle = new L.Lasting((w) => w.terminate());
	L.sweepWorkers = (plugin) => {
		for (const w of [...workersByHandle.values()]) {
			if (L.ownerOf(w) === plugin) w.terminate();
		}
	};

	class Worker extends g.EventTarget {
		constructor(url, options = {}) {
			super();
			this.onmessage = null;
			this.onmessageerror = null;
			this.onerror = null;
			L.setOwner(this, L.currentPlugin());
			this._dead = false;
			this._handle = 0;
			const href = String(url instanceof g.URL ? url.href : url);
			const fail = (msg, err) => {
				if (this._dead) return;
				this._dead = true;
				const ev = new g.ErrorEvent("error", { message: msg, error: err ?? new Error(msg) });
				this.dispatchEvent(ev);
				L.callOp("log", { plugin: L.ownerOf(this), level: "warn", msg: `Worker ${href}: ${msg}` });
			};
			// Snapshot the blob source synchronously before spawning so immediate
			// `URL.revokeObjectURL(url)` right after `new Worker(url)` still loads.
			// A module has to be a blob of JavaScript, any other script may be one
			// of whatever type.
			const blob = options?.type === "module" ? undefined : L.blobUrls.get(href);
			const bytes = L.blobModules.get(href)?.bytes ?? (blob instanceof g.Blob ? L.blobBytes(blob) : undefined);
			if (!bytes) {
				L.internalTimeout(() => fail("Tidalfast runs workers from blob: URLs of JavaScript the plugin made"), 0);
				return;
			}
			try {
				const handle = W.spawn(
					JSON.stringify({
						url: href,
						name: String(options?.name ?? ""),
						isModule: options?.type === "module",
						owner: L.ownerOf(this) ?? null,
					}),
					bytes.buffer,
					bytes.byteOffset,
					bytes.byteLength,
				);
				this._handle = handle;
				workersByHandle.set(handle, this);
			} catch (err) {
				const msg = String(err?.message ?? err);
				L.internalTimeout(() => fail(msg, err), 0);
			}
		}
		postMessage(data, transfer) {
			if (this._dead || !this._handle) return;
			const { meta, bufs } = packMessage(data, transfer);
			W.send(this._handle, meta, bufs);
		}
		terminate() {
			if (this._dead) return;
			this._dead = true;
			const h = this._handle;
			this._handle = 0;
			if (h) {
				workersByHandle.delete(h);
				W.terminate(h);
			}
		}
	}
	g.Worker ??= Worker;

	g.__luna_worker = (handle, kind, meta, bufs) => {
		const w = workersByHandle.tells(handle);
		if (!w || w._dead) return;
		if (kind === "closed") {
			w._dead = true;
			w._handle = 0;
			workersByHandle.delete(handle);
			return;
		}
		const prev = L.running;
		L.running = L.ownerOf(w);
		try {
			if (kind === "message") {
				const data = unpackMessage(meta, bufs);
				w.dispatchEvent(new g.MessageEvent("message", { data }));
			} else if (kind === "error") {
				const err = new Error(meta);
				w.dispatchEvent(new g.ErrorEvent("error", { message: meta, error: err }));
				L.callOp("log", { plugin: L.ownerOf(w), level: "warn", msg: `Worker error: ${meta}` });
			}
		} catch (err) {
			L.reportError(err);
		} finally {
			L.running = prev;
		}
	};

	// Main-thread `import(blobUrl)` module resolver entry point.
	g.__luna_module = (kind, url) => {
		const blob = L.blobModules.get(String(url));
		if (kind === "owner") return blob?.owner ?? null;
		if (!blob) return null;
		const src = L.utf8dec(blob.bytes);
		if (isTransformers(src)) return transformersSource(src);
		return src;
	};
})();
