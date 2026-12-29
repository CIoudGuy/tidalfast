// @luna/core: module registry, plugin loading, storage, tracing, the
// emulated redux store, and the IPC bridge to `.native` modules.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { callOp, callOpAsync } = L;
	const PLATFORM = callOp("platform", null);
	g.__platform = PLATFORM;

	// ---------------------------------------------------------------- unloads
	const unloadSet = async (unloads) => {
		if (unloads === undefined || unloads === null || unloads.size === 0) return;
		const list = [...unloads];
		await Promise.all(
			list.map(async (unload) => {
				try {
					let timer;
					await Promise.race([
						Promise.resolve().then(() => unload()),
						new Promise((_, rej) => (timer = L.internalTimeout(() => rej(new Error("Unload took longer than 5s to run...")), 5000))),
					]).finally(() => clearTimeout(timer));
				} catch (err) {
					L.reportError(err);
				}
			}),
		);
		unloads.clear();
	};

	// ---------------------------------------------------------------- tracing
	// Luna's sanitizeData: objects as JSON, errors as their message.
	const sanitizeOne = (arg) => {
		if (arg === undefined) return;
		if (arg instanceof Error) return arg.message;
		if (typeof arg === "object") {
			try {
				return JSON.stringify(arg);
			} catch {}
		}
		return String(arg);
	};
	const sanitize = (...data) => (data.length === 1 ? sanitizeOne(data[0]) : data.map(sanitizeOne).join(" ")) ?? "";
	// As Luna: Messager dispatches `message/MESSAGE_*` through the store, so
	// other plugins' interceptors see (and can cancel) it; the host's reducer
	// turns what is left into the toast.
	let messageDepth = 0;
	const sendMessage = (type, severity, data) => {
		const action = buildActions[type]({ message: sanitize(...data), category: "OTHER", severity });
		// Every interceptor is offered the message, the sender's own too. One
		// that sends a message of its own from inside would loop for ever.
		if (messageDepth >= 3) return;
		messageDepth++;
		try {
			L.reduxStore.dispatch(action, true);
		} catch (err) {
			L.reportError(err);
		} finally {
			messageDepth--;
		}
	};
	class Messager {
		static async dispatch(action) {
			return L.reduxStore.dispatch(action);
		}
		static Info(...d) {
			sendMessage("message/MESSAGE_INFO", "INFO", d);
		}
		static Warn(...d) {
			sendMessage("message/MESSAGE_WARN", "WARN", d);
		}
		static Error(...d) {
			sendMessage("message/MESSAGE_ERROR", "ERROR", d);
		}
	}
	// @inrixia/helpers Signal, as Luna's: `value` and `_observers` are its
	// own; setting the same value again tells nobody; an observer hears
	// (next, previous) and is called with the current value as it
	// subscribes (so `onSet` runs once at construction).
	class Signal {
		value;
		_observers = new Set();
		constructor(value, onSet) {
			this.value = value;
			if (onSet) this.onValue(onSet);
		}
		get _() {
			return this.value;
		}
		set _(next) {
			if (next === this.value) return;
			const prev = this.value;
			this.value = next;
			for (const observer of this._observers) observer(next, prev);
		}
		onValue(cb) {
			cb(this.value, this.value);
			this._observers.add(cb);
			return () => {
				this._observers.delete(cb);
			};
		}
	}
	const createLogger = (source, consumer) => {
		const logger = (...data) => consumer(source, ...data);
		logger.withContext = (...context) => {
			const withCtx = (...data) => consumer(source, ...context, ...data);
			withCtx.throw = (...data) => {
				withCtx(...data);
				if (data?.[0] instanceof Error) {
					data[0].cause = sanitize(source, ...context);
					throw data[0];
				}
				throw new Error(sanitize(source, ...context, ...data), { cause: source });
			};
			return withCtx;
		};
		logger.throw = (...data) => {
			logger(...data);
			if (data?.[0] instanceof Error) throw data[0];
			throw new Error(sanitize(source, ...data), { cause: source });
		};
		return logger;
	};
	const Tracer = (source, errSignal = new Signal(undefined)) => {
		const errConsumer =
			errSignal !== undefined && errSignal !== null
				? (src, ...args) => {
						console.error(src, ...args);
						errSignal._ = args.map((a) => (a instanceof Error ? a.message : typeof a === "object" ? "" : String(a))).join(" ");
					}
				: console.error;
		return {
			trace: {
				withSource: (s) => Tracer(source + s, errSignal),
				log: createLogger(source, console.log),
				warn: createLogger(source, console.warn),
				err: createLogger(source, errConsumer),
				debug: createLogger(source, console.debug),
				msg: {
					log: createLogger(source, (...d) => (Messager.Info(...d), console.log(...d))),
					warn: createLogger(source, (...d) => (Messager.Warn(...d), console.warn(...d))),
					err: createLogger(source, (...d) => (Messager.Error(...d), errConsumer(...d))),
				},
			},
			errSignal,
		};
	};
	const coreTrace = Tracer("[@luna/core]", null).trace;

	// ---------------------------------------------------------------- storage
	// ReactiveStore: idb-keyval + oby in Luna; here JSON files written by Rust.
	const proxies = new WeakMap();
	// oby's store listeners (`oby.store.on`, `oby.effect`): reads made while
	// one tracks are its dependencies; a write to one of them, or anywhere
	// under a store it watches whole, calls it once, after the writes of
	// that turn, as oby batches.
	const storeParents = new WeakMap();
	const proxyRaws = new WeakMap();
	let storeTracking = null;
	const storeWatchers = new Set();
	let storeQueued = null;
	const storeChanged = (t, k) => {
		const roots = new Set();
		const stack = [t];
		while (stack.length) {
			const o = stack.pop();
			if (roots.has(o)) continue;
			roots.add(o);
			for (const p of storeParents.get(o) ?? []) stack.push(p);
		}
		for (const w of storeWatchers) {
			if (w.deps.get(t)?.has(k) || w.roots.some((r) => roots.has(r))) {
				// oby's computations hear it at once (a memo is read fresh;
				// an effect schedules itself).
				if (w.sync) {
					w.run();
					continue;
				}
				if (!storeQueued) {
					storeQueued = new Set();
					queueMicrotask(() => {
						const due = storeQueued;
						storeQueued = null;
						for (const x of due) if (storeWatchers.has(x)) x.run();
					});
				}
				storeQueued.add(w);
			}
		}
	};
	const reactive = (target, save) => {
		if (target === null || typeof target !== "object") return target;
		if (proxies.has(target)) return proxies.get(target);
		const p = new Proxy(target, {
			get(t, k, r) {
				const v = Reflect.get(t, k, r);
				if (typeof k === "symbol") return v;
				if (storeTracking) {
					let keys = storeTracking.get(t);
					if (!keys) storeTracking.set(t, (keys = new Set()));
					keys.add(k);
				}
				if (v !== null && typeof v === "object") {
					let ps = storeParents.get(v);
					if (!ps) storeParents.set(v, (ps = new Set()));
					ps.add(t);
				}
				return reactive(v, save);
			},
			set(t, k, v) {
				const raw = unwrap(v);
				const same = Object.is(t[k], raw) && k in t;
				const ok = Reflect.set(t, k, raw);
				save();
				if (!same) storeChanged(t, k);
				return ok;
			},
			deleteProperty(t, k) {
				const had = k in t;
				const ok = Reflect.deleteProperty(t, k);
				save();
				if (had) storeChanged(t, k);
				return ok;
			},
		});
		Object.defineProperty(target, "__lunaRaw", { value: target, enumerable: false, configurable: true });
		proxies.set(target, p);
		proxyRaws.set(p, target);
		return p;
	};
	// A store's plain object (what its proxy wraps).
	const unwrap = (v) => (v !== null && typeof v === "object" ? (proxyRaws.get(v) ?? v) : v);

	// ---------------------------------------------------------------- IndexedDB facade
	// `ReactiveStore.idbStore` is idb-keyval's `UseStore`: `store(mode, (objectStore)
	// => ...)`, which is what `get(key, rs.idbStore)`, `set`, `update`, `keys`,
	// `entries`, `getMany`, `setMany`, `del` and `clear` call. The object store
	// here is a facade over the same files `ReactiveStore.get/set` use
	// (`storage/<store>.json`: atomic writes, 16 MB a store), so both see the same
	// data. Values that are not plain JSON (undefined, null, NaN, Date, Map, Set,
	// typed arrays, circular references, ...) are kept as structured-clone trees;
	// keys that are not strings (numbers, dates, arrays, binary) are kept
	// under an encoded name and come back as they went in, in IndexedDB's order.
	const CLONE_TAG = "__lunaClone";
	const isPlain = (v, depth = 0) => {
		if (depth > 64) return false;
		switch (typeof v) {
			case "string":
			case "boolean":
				return true;
			case "number":
				return Number.isFinite(v) && !Object.is(v, -0);
		}
		if (v === null || typeof v !== "object") return false;
		if (Array.isArray(v)) {
			if (Object.keys(v).length !== v.length) return false;
			for (let i = 0; i < v.length; i++) if (!isPlain(v[i], depth + 1)) return false;
			return true;
		}
		const proto = Object.getPrototypeOf(v);
		if (proto !== Object.prototype && proto !== null) return false;
		if (Object.getOwnPropertySymbols(v).length !== 0 || v === g) return false;
		for (const k of Object.keys(v)) if (k === CLONE_TAG || !isPlain(v[k], depth + 1)) return false;
		return true;
	};
	const storeValue = (v) => (isPlain(v) ? JSON.parse(JSON.stringify(v)) : { [CLONE_TAG]: L.clone.toTree(v) });
	const loadValue = (v) => (v !== null && typeof v === "object" && !Array.isArray(v) && CLONE_TAG in v && Object.keys(v).length === 1 ? L.clone.fromTree(v[CLONE_TAG]) : (v ?? undefined));
	const dataError = (msg, name = "DataError") => new DOMException(msg, name);
	// 0 number, 1 date, 2 string, 3 binary, 4 array: IndexedDB's order of key types.
	const keyRank = (k) => (typeof k === "number" ? 0 : k instanceof Date ? 1 : typeof k === "string" ? 2 : Array.isArray(k) ? 4 : 3);
	const toBytes = (k) => (k instanceof ArrayBuffer ? new Uint8Array(k) : new Uint8Array(k.buffer, k.byteOffset, k.byteLength));
	const validKey = (k, depth = 0) => {
		if (typeof k === "string") return true;
		if (typeof k === "number") return !Number.isNaN(k);
		if (k instanceof Date) return !Number.isNaN(k.getTime());
		if (k instanceof ArrayBuffer || ArrayBuffer.isView(k)) return true;
		return Array.isArray(k) && depth < 16 && k.every((x) => validKey(x, depth + 1));
	};
	const compareKeys = (a, b) => {
		const ra = keyRank(a), rb = keyRank(b);
		if (ra !== rb) return ra < rb ? -1 : 1;
		switch (ra) {
			case 0:
				return a < b ? -1 : a > b ? 1 : 0;
			case 1:
				return a.getTime() - b.getTime();
			case 2:
				return a < b ? -1 : a > b ? 1 : 0;
			case 3: {
				const x = toBytes(a), y = toBytes(b);
				for (let i = 0; i < Math.min(x.length, y.length); i++) if (x[i] !== y[i]) return x[i] < y[i] ? -1 : 1;
				return x.length - y.length;
			}
			default:
				for (let i = 0; i < Math.min(a.length, b.length); i++) {
					const c = compareKeys(a[i], b[i]);
					if (c !== 0) return c;
				}
				return a.length - b.length;
		}
	};
	// A key as the name it has in the file: strings stay as they are.
	const encodeKey = (k) => {
		if (!validKey(k)) throw dataError("The parameter is not a valid key.");
		if (typeof k === "string") return k.startsWith("\u0000") ? `\u0000s${k}` : k;
		if (typeof k === "number") return `\u0000n${Object.is(k, -0) ? "-0" : String(k)}`;
		if (k instanceof Date) return `\u0000d${k.getTime()}`;
		if (Array.isArray(k)) return `\u0000a${JSON.stringify(k.map(encodeKey))}`;
		return `\u0000b${Buffer.from(toBytes(k)).toString("base64")}`;
	};
	const decodeKey = (s) => {
		if (!s.startsWith("\u0000")) return s;
		const rest = s.slice(2);
		switch (s[1]) {
			case "s":
				return rest;
			case "n":
				return rest === "-0" ? -0 : Number(rest);
			case "d":
				return new Date(Number(rest));
			case "a":
				return JSON.parse(rest).map(decodeKey);
			default: {
				const b = Buffer.from(rest, "base64");
				return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);
			}
		}
	};
	// A key range: a bare key is the range of just itself; { lower, upper,
	// lowerOpen, upperOpen } (what IDBKeyRange carries) bounds one.
	const isRange = (r) => r !== null && typeof r === "object" && ("lower" in r || "upper" in r) && !Array.isArray(r) && !(r instanceof Date) && !ArrayBuffer.isView(r) && !(r instanceof ArrayBuffer);
	const inRange = (range, key) => {
		if (range === undefined || range === null) return true;
		if (isRange(range)) {
			if (range.lower !== undefined) {
				const c = compareKeys(key, range.lower);
				if (c < 0 || (c === 0 && range.lowerOpen)) return false;
			}
			if (range.upper !== undefined) {
				const c = compareKeys(key, range.upper);
				if (c > 0 || (c === 0 && range.upperOpen)) return false;
			}
			return true;
		}
		return compareKeys(key, range) === 0;
	};
	const idbEvent = (type, target) => ({ type, target, currentTarget: target, bubbles: false, defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, stopPropagation() {} });
	class IdbRequest {
		constructor(source, transaction) {
			this.source = source;
			this.transaction = transaction;
			this.readyState = "pending";
			this.result = undefined;
			this.error = null;
			this.onsuccess = null;
			this.onerror = null;
			this._l = { success: new Set(), error: new Set() };
		}
		addEventListener(type, fn) {
			this._l[type]?.add(fn);
		}
		removeEventListener(type, fn) {
			this._l[type]?.delete(fn);
		}
		_fire(type) {
			const ev = idbEvent(type, this);
			const handler = type === "success" ? this.onsuccess : this.onerror;
			if (typeof handler === "function") handler.call(this, ev);
			for (const fn of [...this._l[type]]) fn.call(this, ev);
			return ev;
		}
	}
	class IdbTransaction {
		constructor(db, mode) {
			this.db = db;
			this.mode = mode;
			this.error = null;
			this.durability = "default";
			this.objectStoreNames = ["_"];
			this.oncomplete = this.onerror = this.onabort = null;
			this._l = { complete: new Set(), error: new Set(), abort: new Set() };
			this._queue = [];
			this._undo = new Map();
			this._scheduled = false;
			this._done = false;
		}
		addEventListener(type, fn) {
			this._l[type]?.add(fn);
		}
		removeEventListener(type, fn) {
			this._l[type]?.delete(fn);
		}
		objectStore() {
			return this.db._objectStore(this);
		}
		commit() {}
		_emit(type) {
			const ev = idbEvent(type, this);
			const handler = this[`on${type}`];
			if (typeof handler === "function") handler.call(this, ev);
			for (const fn of [...this._l[type]]) fn.call(this, ev);
			return ev;
		}
		// Queue one operation; it runs, with its callbacks, on a timer, in order.
		_request(source, run, write) {
			if (this._done) throw new DOMException("The transaction has finished.", "TransactionInactiveError");
			if (write && this.mode === "readonly") throw new DOMException("The transaction is read-only.", "ReadOnlyError");
			const req = new IdbRequest(source, this);
			this._enqueue(req, run);
			return req;
		}
		_enqueue(req, run) {
			req.readyState = "pending";
			this._queue.push({ req, run });
			this._schedule();
		}
		_schedule() {
			if (this._scheduled) return;
			this._scheduled = true;
			L.internalTimeout(() => {
				this._scheduled = false;
				this._drain();
			}, 0);
		}
		_drain() {
			while (this._queue.length !== 0 && !this._done) {
				const { req, run } = this._queue.shift();
				let ev;
				try {
					req.result = run(req);
					req.readyState = "done";
					ev = req._fire("success");
				} catch (err) {
					req.readyState = "done";
					req.error = err instanceof Error && err.name !== "Error" ? err : new DOMException(String(err?.message ?? err), "UnknownError");
					req.result = undefined;
					try {
						ev = req._fire("error");
					} catch (e) {
						L.reportError(e);
					}
					// An error nobody handled aborts the transaction.
					if (!ev?.defaultPrevented) return void this._abort(req.error);
				}
			}
			if (this._queue.length === 0 && !this._done) {
				// A callback may still add a request; complete on the next turn if it did not.
				L.internalTimeout(() => {
					if (this._queue.length === 0 && !this._done) {
						this._done = true;
						this._emit("complete");
					} else this._schedule();
				}, 0);
			}
		}
		_abort(error) {
			if (this._done) return;
			this._done = true;
			this.error = error ?? null;
			for (const [store, keys] of this._undo) for (const [key, before] of keys) before === undefined ? callOp("storage.del", { store, key }) : callOp("storage.set", { store, key, value: before });
			for (const { req } of this._queue.splice(0)) {
				req.readyState = "done";
				req.error = new DOMException("The transaction was aborted.", "AbortError");
				try {
					req._fire("error");
				} catch (e) {
					L.reportError(e);
				}
			}
			if (error) this._emit("error");
			this._emit("abort");
		}
		abort() {
			this._abort(null);
		}
	}
	class IdbObjectStore {
		constructor(db, transaction) {
			this._db = db;
			this.transaction = transaction;
			this.name = "_";
			this.keyPath = null;
			this.autoIncrement = false;
			this.indexNames = [];
		}
		get _name() {
			return this._db.idbName;
		}
		_keys() {
			return (callOp("storage.keys", { store: this._name }) ?? []).map(decodeKey).sort(compareKeys);
		}
		_read(key) {
			return loadValue(callOp("storage.get", { store: this._name, key: encodeKey(key) }));
		}
		_remember(name) {
			const undo = this.transaction._undo;
			if (!undo.has(this._name)) undo.set(this._name, new Map());
			const m = undo.get(this._name);
			if (!m.has(name)) m.set(name, callOp("storage.get", { store: this._name, key: name }) ?? undefined);
		}
		_write(key, value) {
			const name = encodeKey(key);
			this._remember(name);
			try {
				callOp("storage.set", { store: this._name, key: name, value: storeValue(value) });
			} catch (e) {
				const m = /^QuotaExceededError/.exec(String(e?.message));
				throw m ? new DOMException(String(e.message), "QuotaExceededError") : e;
			}
		}
		_put(value, key, add) {
			if (key === undefined && typeof this.keyPath === "string" && value && typeof value === "object") {
				key = this.keyPath.split(".").reduce((o, k) => (o == null ? undefined : o[k]), value);
			}
			if (key === undefined) throw dataError("Evaluating the object store's key path did not yield a value.");
			return this.transaction._request(this, () => {
				if (add && (callOp("storage.keys", { store: this._name }) ?? []).includes(encodeKey(key))) throw new DOMException("A mutation operation in the transaction failed because a key constraint was not satisfied.", "ConstraintError");
				this._write(key, value);
				return key;
			}, true);
		}
		put(value, key) {
			return this._put(value, key, false);
		}
		add(value, key) {
			return this._put(value, key, true);
		}
		delete(range) {
			if (range === undefined) throw dataError("The parameter is not a valid key.");
			return this.transaction._request(this, () => {
				for (const k of isRange(range) ? this._keys().filter((x) => inRange(range, x)) : [range]) {
					const name = encodeKey(k);
					this._remember(name);
					callOp("storage.del", { store: this._name, key: name });
				}
			}, true);
		}
		clear() {
			return this.transaction._request(this, () => {
				for (const k of this._keys()) {
					const name = encodeKey(k);
					this._remember(name);
					callOp("storage.del", { store: this._name, key: name });
				}
			}, true);
		}
		get(range) {
			if (range === undefined) throw dataError("The parameter is not a valid key.");
			return this.transaction._request(this, () => {
				if (!isRange(range)) return this._read(range);
				const k = this._keys().find((x) => inRange(range, x));
				return k === undefined ? undefined : this._read(k);
			});
		}
		getKey(range) {
			return this.transaction._request(this, () => this._keys().find((k) => inRange(range, k)));
		}
		getAll(range, count) {
			return this.transaction._request(this, () => this._keys().filter((k) => inRange(range, k)).slice(0, count ?? undefined).map((k) => this._read(k)));
		}
		getAllKeys(range, count) {
			return this.transaction._request(this, () => this._keys().filter((k) => inRange(range, k)).slice(0, count ?? undefined));
		}
		count(range) {
			return this.transaction._request(this, () => this._keys().filter((k) => inRange(range, k)).length);
		}
		_cursor(range, direction, withValue) {
			let keys = this._keys().filter((k) => inRange(range, k));
			if (direction === "prev" || direction === "prevunique") keys = keys.reverse();
			let at = -1;
			const store = this;
			const req = this.transaction._request(this, (r) => step(r));
			const step = (r) => {
				at++;
				if (at >= keys.length) return null;
				const key = keys[at];
				const cursor = {
					source: store,
					direction: direction ?? "next",
					request: r,
					key,
					primaryKey: key,
					...(withValue ? { value: store._read(key) } : {}),
					continue() {
						store.transaction._enqueue(r, () => step(r));
					},
					advance(n) {
						at += n - 1;
						cursor.continue();
					},
					delete() {
						return store.delete(key);
					},
					update(v) {
						return store.put(v, key);
					},
				};
				return cursor;
			};
			return req;
		}
		openCursor(range, direction) {
			return this._cursor(range, direction, true);
		}
		openKeyCursor(range, direction) {
			return this._cursor(range, direction, false);
		}
		createIndex() {
			throw new DOMException("Indexes are not available in Tidalfast's plugin stores.", "InvalidStateError");
		}
		index() {
			throw new DOMException("Indexes are not available in Tidalfast's plugin stores.", "NotFoundError");
		}
	}
	// What `ReactiveStore#idbStore` is: idb-keyval's `UseStore` for one store.
	const makeIdbStore = (rs) => {
		const db = { idbName: rs.idbName, _objectStore: (tx) => new IdbObjectStore(db, tx) };
		return (mode, callback) => {
			if (mode !== "readonly" && mode !== "readwrite") return Promise.reject(new TypeError(`The provided value '${mode}' is not a valid enum value of type IDBTransactionMode.`));
			return Promise.resolve().then(() => callback(new IdbTransaction(db, mode).objectStore()));
		};
	};
	// Expose standard globalThis.indexedDB backed by the same persistent store engine.
	L.idbInRange = (key, range) => inRange(key, range);
	if (typeof g.indexedDB === "undefined") {
		const IDB_META_STORE = "@luna/idb-meta";
		const idbMeta = () => {
			const raw = callOp("storage.get", { store: IDB_META_STORE, key: "databases" });
			return raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
		};
		const saveIdbMeta = (meta) => {
			try {
				callOp("storage.set", { store: IDB_META_STORE, key: "databases", value: meta });
			} catch {}
		};
		const makeStoreNameList = (names) => {
			const arr = [...names];
			arr.contains = (n) => arr.includes(n);
			arr.item = (i) => arr[i] ?? null;
			return arr;
		};
		const makeIdbDb = (name, version, stores) => {
			const storeSet = new Set(stores);
			const db = {
				name,
				version,
				get objectStoreNames() {
					return makeStoreNameList(storeSet);
				},
				onabort: null,
				onclose: null,
				onerror: null,
				onversionchange: null,
				createObjectStore(storeName, opts = {}) {
					const sn = String(storeName);
					storeSet.add(sn);
					const meta = idbMeta();
					meta[name] = { version: db.version, stores: [...storeSet] };
					saveIdbMeta(meta);
					const storeDb = { idbName: `idb:${name}:${sn}`, _objectStore: (tx) => new IdbObjectStore(storeDb, tx) };
					const tx = new IdbTransaction(storeDb, "readwrite");
					const os = tx.objectStore();
					os.keyPath = opts?.keyPath ?? null;
					os.autoIncrement = !!opts?.autoIncrement;
					return os;
				},
				deleteObjectStore(storeName) {
					const sn = String(storeName);
					storeSet.delete(sn);
					const backing = `idb:${name}:${sn}`;
					for (const k of callOp("storage.keys", { store: backing }) ?? []) {
						callOp("storage.del", { store: backing, key: k });
					}
					const meta = idbMeta();
					meta[name] = { version: db.version, stores: [...storeSet] };
					saveIdbMeta(meta);
				},
				transaction(storeNames, mode = "readonly") {
					const list = Array.isArray(storeNames) ? storeNames.map(String) : [String(storeNames)];
					const first = list[0];
					if (first && !storeSet.has(first)) {
						throw new DOMException(`No objectStore named ${first} in this database.`, "NotFoundError");
					}
					const makeStoreDb = (sn) => {
						const sdb = { idbName: `idb:${name}:${sn}`, _objectStore: (t) => new IdbObjectStore(sdb, t) };
						return sdb;
					};
					const primary = makeStoreDb(first ?? "default");
					const tx = new IdbTransaction(primary, mode === "versionchange" ? "readwrite" : mode);
					tx.db = db;
					tx.objectStoreNames = makeStoreNameList(list);
					tx.objectStore = (sn) => {
						const targetName = sn ? String(sn) : first;
						if (!targetName || !storeSet.has(targetName)) throw new DOMException(`No objectStore named ${targetName} in this database.`, "NotFoundError");
						return new IdbObjectStore(makeStoreDb(targetName), tx);
					};
					return tx;
				},
				close() {},
				addEventListener() {},
				removeEventListener() {},
			};
			return db;
		};
		const okReq = (req, val) => {
			req.result = val;
			req.error = null;
			req.readyState = "done";
			req._fire("success");
		};
		const failReq = (req, err) => {
			req.error = err;
			req.readyState = "done";
			req._fire("error");
		};
		g.indexedDB = {
			open(name, version) {
				const dbName = String(name);
				const req = new IdbRequest(null, null);
				req.onupgradeneeded = null;
				req.onblocked = null;
				req._l.upgradeneeded = new Set();
				req._l.blocked = new Set();
				Promise.resolve().then(() => {
					const meta = idbMeta();
					const existing = meta[dbName];
					const oldVersion = existing?.version ?? 0;
					const targetVersion = version === undefined ? Math.max(1, oldVersion) : Number(version);
					if (!Number.isInteger(targetVersion) || targetVersion < 1) {
						failReq(req, new TypeError("IDBFactory.open: version must be a positive integer"));
						return;
					}
					if (oldVersion > targetVersion) {
						failReq(req, new DOMException("The requested version is less than the existing version.", "VersionError"));
						return;
					}
					const db = makeIdbDb(dbName, targetVersion, existing?.stores ?? []);
					if (targetVersion > oldVersion) {
						meta[dbName] = { version: targetVersion, stores: [...db.objectStoreNames] };
						saveIdbMeta(meta);
						req.result = db;
						req.readyState = "done";
						const ev = Object.assign(idbEvent("upgradeneeded", req), { oldVersion, newVersion: targetVersion });
						req.onupgradeneeded?.(ev);
						for (const fn of [...(req._l.upgradeneeded ?? [])]) fn.call(req, ev);
					}
					okReq(req, db);
				});
				return req;
			},
			deleteDatabase(name) {
				const dbName = String(name);
				const req = new IdbRequest(null, null);
				Promise.resolve().then(() => {
					const meta = idbMeta();
					const existing = meta[dbName];
					for (const sn of existing?.stores ?? []) {
						const backing = `idb:${dbName}:${sn}`;
						for (const k of callOp("storage.keys", { store: backing }) ?? []) {
							callOp("storage.del", { store: backing, key: k });
						}
					}
					delete meta[dbName];
					saveIdbMeta(meta);
					okReq(req, undefined);
				});
				return req;
			},
			async databases() {
				const meta = idbMeta();
				return Object.entries(meta).map(([name, info]) => ({ name, version: info?.version ?? 1 }));
			},
			cmp(a, b) {
				return compareKeys(a, b);
			},
		};
	}
	class ReactiveStore {
		static Storages = {};
		static async getPluginStorage(pluginName, defaultValue) {
			const storage = await this.getStore("@luna/pluginStorage").getReactive(pluginName);
			if (defaultValue !== undefined) for (const k of Object.keys(defaultValue)) storage[k] ??= defaultValue[k];
			return storage;
		}
		static getStore(name) {
			return (this.Storages[name] ??= new this(name));
		}
		constructor(name) {
			this.idbName = name;
			// idb-keyval's store handle upstream; here the same call shape over the
			// store's file (see the IndexedDB facade above).
			this.idbStore = makeIdbStore(this);
			this.trace = coreTrace.withSource(`.ReactiveStore[${name}]`).trace;
			this.reactiveCache = {};
			this.saveTimers = {};
		}
		async getReactive(key, defaultValue = {}) {
			if (key in this.reactiveCache) return this.reactiveCache[key];
			const stored = callOp("storage.get", { store: this.idbName, key });
			const raw = stored ?? structuredClone(defaultValue);
			const save = () => {
				if (this.saveTimers[key]) return;
				this.saveTimers[key] = L.internalTimeout(() => {
					delete this.saveTimers[key];
					callOp("storage.set", { store: this.idbName, key, value: raw });
				}, 0);
			};
			if (stored === null || stored === undefined) save();
			return (this.reactiveCache[key] = reactive(raw, save));
		}
		async ensure(key, defaultValue, awaitSet = false) {
			const value = await this.get(key);
			if (value === undefined) {
				const v = typeof defaultValue === "function" ? await defaultValue() : defaultValue;
				await this.set(key, v);
				return v;
			}
			return value;
		}
		async get(key) {
			if (key in this.reactiveCache) return structuredClone(unwrap(this.reactiveCache[key]));
			return loadValue(callOp("storage.get", { store: this.idbName, key }));
		}
		async set(key, value) {
			callOp("storage.set", { store: this.idbName, key, value: unwrap(value) });
			if (key in this.reactiveCache) {
				const raw = unwrap(this.reactiveCache[key]);
				if (raw && typeof raw === "object" && value && typeof value === "object") {
					for (const k of Object.keys(raw)) if (!(k in value)) delete raw[k];
					Object.assign(raw, structuredClone(unwrap(value)));
				} else delete this.reactiveCache[key];
			}
			return value;
		}
		async del(key) {
			if (this.saveTimers[key]) {
				clearTimeout(this.saveTimers[key]);
				delete this.saveTimers[key];
			}
			delete this.reactiveCache[key];
			callOp("storage.del", { store: this.idbName, key });
		}
		async keys() {
			return callOp("storage.keys", { store: this.idbName }) ?? [];
		}
		async dump() {
			const out = {};
			for (const k of await this.keys()) out[k] = await this.get(k);
			return out;
		}
		async clear() {
			for (const k of await this.keys()) await this.del(k);
		}
	}

	// ---------------------------------------------------------------- tidal "modules"
	// Luna searches TIDAL's webpack modules. Tidalfast offers a small set of
	// properties the host chooses to share (e.g. the Last.fm API key).
	const smoothPlaybackTime = (pc) => {
		const base = +pc?.latestCurrentTime || 0;
		if (pc?.playbackState !== "PLAYING") return base;
		const sync = +pc.latestCurrentTimeSyncTimestamp;
		if (!Number.isFinite(sync) || sync <= 0) return base;
		const dt = Math.max(0, Math.min(2, (Date.now() - sync) / 1000));
		const t = base + dt;
		const dur = +pc.playbackContext?.actualDuration;
		return Number.isFinite(dur) && dur > 0 ? Math.min(t, dur) : t;
	};
	L.playbackTime = smoothPlaybackTime;
	const hostProps = callOp("module_props", null) ?? {};
	const tidalModules = {
		tidalfast: {
			...hostProps,
			activePlayer: {
				get currentTime() {
					return smoothPlaybackTime(L.reduxStore?.getState().playbackControls);
				},
			},
		},
	};
	function* recursiveSearch(obj, selector, seen = new Set(), path = []) {
		if (obj === g || obj === null || typeof obj !== "object" || seen.has(obj)) return;
		seen.add(obj);
		// An object with no own keys is searched through its prototype's
		// (a class instance whose members are methods).
		const own = Object.keys(obj);
		for (const key of own.length !== 0 ? own : Reflect.ownKeys(Object.getPrototypeOf(obj) ?? obj)) {
			try {
				const prop = obj[key];
				const cur = [...path, key];
				if (typeof prop === "object" && prop !== null) yield* recursiveSearch(prop, selector, seen, cur);
				if (selector(key, prop)) yield { value: prop, path: cur };
			} catch {}
		}
	}
	// Luna's memoize: the same arguments get the first answer until clear().
	const memoizeArgs = (fn) => {
		const cache = new Map();
		const keyOf = (args) => (args.length === 1 && (typeof args[0] !== "object" || args[0] === null) ? args[0] : args.map((a) => (typeof a === "function" ? a : JSON.stringify(a))).join("\u0000"));
		const memo = (...args) => {
			const key = keyOf(args);
			if (cache.has(key)) return cache.get(key);
			const v = fn(...args);
			cache.set(key, v);
			if (v instanceof Promise) v.catch(() => cache.delete(key));
			return v;
		};
		memo.clear = (...args) => (args.length === 0 ? cache.clear() : cache.delete(keyOf(args)));
		return memo;
	};
	const missedSelectors = new Set();
	const findModulePropertyOnce = (selector) => {
		const found = recursiveSearch(tidalModules, selector).next().value;
		// TIDAL's own web modules do not exist here: say so (once per selector)
		// instead of handing back undefined without a word.
		if (found === undefined && !missedSelectors.has(String(selector))) {
			missedSelectors.add(String(selector));
			coreTrace.warn("findModuleProperty", "No module matches selector (Tidalfast has no TIDAL web bundle), returning undefined:", String(selector));
		}
		return found;
	};
	const findModuleProperty = memoizeArgs(findModulePropertyOnce);
	const findModuleByProperty = memoizeArgs((selector) => {
		const found = recursiveSearch(tidalModules, selector).next().value;
		if (found === undefined) return void coreTrace.warn("findModuleByProperty", "Unable to find module using selector:", String(selector));
		let m = tidalModules;
		found.path.pop();
		for (const k of found.path) m = m[k];
		return m;
	});

	// ---------------------------------------------------------------- redux
	const interceptorsRaw = {};
	let interceptorsSynced = "";
	const syncInterceptors = () => {
		const active = Object.keys(interceptorsRaw)
			.filter((k) => interceptorsRaw[k]?.size > 0)
			.sort();
		const key = active.join("\0");
		if (key === interceptorsSynced) return;
		try {
			callOp("redux.interceptors", { types: active });
			interceptorsSynced = key;
		} catch {}
	};
	const wrapInterceptorSet = (set) => {
		if (!set || set._lunaTracked) return set;
		const origAdd = set.add.bind(set);
		const origDel = set.delete.bind(set);
		const origClear = set.clear.bind(set);
		set.add = (v) => {
			const was = set.size;
			const r = origAdd(v);
			if (was === 0 && set.size > 0) syncInterceptors();
			return r;
		};
		set.delete = (v) => {
			const r = origDel(v);
			if (r && set.size === 0) syncInterceptors();
			return r;
		};
		set.clear = () => {
			const was = set.size;
			origClear();
			if (was > 0) syncInterceptors();
		};
		Object.defineProperty(set, "_lunaTracked", { value: true });
		return set;
	};
	const interceptors = new Proxy(interceptorsRaw, {
		set(target, prop, value) {
			if (typeof prop === "string" && value instanceof Set) wrapInterceptorSet(value);
			target[prop] = value;
			if (typeof prop === "string") syncInterceptors();
			return true;
		},
		deleteProperty(target, prop) {
			const had = prop in target;
			delete target[prop];
			if (had && typeof prop === "string") syncInterceptors();
			return true;
		},
	});
	const subscribers = new Set();
	// subscriber -> the plugin that subscribed it.
	const subscriberOwners = new Map();
	const content = { mediaItems: {}, albums: {}, artists: {}, playlists: {}, mixes: {}, videos: {} };
	// The maps of TIDAL's `content` slice (`Content` in @luna/lib's types).
	const CONTENT_MAPS = ["albumCredits", "albumLists", "albumReviews", "articleLists", "articles", "artistBios", "artistContributions", "artistLists", "artistRoleCategories", "dateAddedMaps", "dynamicPages", "folders", "lyrics", "mediaItemProxies", "mixLists", "mixedTypesLists", "playlistLists", "trackContributors", "trackLists", "videoContributors"];
	let cached = null;
	let cachedAt = 0;
	let lastState = null;
	const invalidate = () => (cached = null);
	// The store's large parts (the queue's rows, the songs, the favourites,
	// the loaded lists) come from the host only when they changed: each
	// answer tags them, a read names the tags it holds, and the answer
	// leaves those parts out. A 2,000-song queue made every read about 4 MB
	// of JSON to parse and compare.
	const held = { tags: {}, queue: undefined, songs: undefined, favorites: undefined, lists: undefined };
	// What the content loop merged last, by map: a map the host left as it
	// was is not walked again.
	const contentIn = {};
	const readState = () => {
		const s = callOp("state", { have: held.tags }) ?? {};
		const tags = s.tidalfastParts;
		delete s.tidalfastParts;
		const curItem = s.tidalfastCurrentMediaItem;
		delete s.tidalfastCurrentMediaItem;
		if (!tags) return s;
		const q = (s.playQueue ??= {});
		const c = (s.content ??= {});
		if ("elements" in q) held.queue = q.elements;
		else q.elements = held.queue;
		if ("mediaItems" in c) held.songs = c.mediaItems;
		else c.mediaItems = held.songs;
		if ("trackLists" in c) held.lists = c.trackLists;
		else c.trackLists = held.lists;
		if ("favorites" in s) held.favorites = s.favorites;
		else s.favorites = held.favorites;
		if (curItem && curItem.id) s._tidalfastCurItem = curItem;
		held.tags = tags;
		return s;
	};
	let sigOf = null;
	let sigWas = "";
	// TIDAL UI state Tidalfast does not own (device mode, app settings,
	// feature flags, router, search, ...). Plugins read it, and the UI actions
	// they dispatch update it here, so code that "corrects" a setting on a
	// timer sees its change take effect instead of dispatching forever.
	// Every slice of TIDAL's store state (`TidalStoreState` in @luna/lib's
	// redux types) is here with its fields, so a plugin reading
	// `state.network.hasNetworkConnection` gets a value, not a TypeError.
	const systemDevice = { id: "default", name: "System default", type: "default", controllableVolume: true, nativeDeviceId: "default", webDeviceId: "default" };
	const local = {
		accumulatedPlaybackTime: { lastPlayingTimestamp: 0, playbackState: "NOT_PLAYING", productId: "", storedTimes: {} },
		activePlayer: { activePlayer: "PLAYER_SDK", currentStreamingSessionId: null },
		artistPicker: { alreadyFetchedArtists: null, categories: [], isLoading: false, searchAsideShowing: false, searchPhrase: "", searchResults: [], selected: [] },
		auth: { verificationUri: "" },
		cloudQueue: { currentItemId: "", etag: "", headPosition: 0, historyMediaItemIds: [], itemsEtag: "", properties: null, queueId: "", repeatMode: 0, shuffled: false, tailItemId: "", tailPosition: 0 },
		etag: {},
		experimentationPlatform: { activeExperiments: {}, anonymousExperiments: {}, authenticatedExperiments: {}, experimentKeys: {} },
		feed: { hasNewFeedItems: false, status: "", updates: [] },
		network: { failedStartup: false, hasNetworkConnection: true },
		selections: { indices: [], isDragging: false, items: [], loadedFolders: [], openFolders: [] },
		userProfiles: {},
		speech: { command: null, recognitionActive: false, recognitionSupported: false },
		player: { activeDeviceId: "default", activeDeviceMode: "shared", activeDeviceType: "default", desiredDeviceMode: {}, forceVolume: {}, hasPreloadedNextProduct: false, devices: [systemDevice], availableDevices: [systemDevice], preloadedItem: null, isConnected: true },
		settings: {
			// The now-playing view's tab TIDAL opens on (`lyrics`, `credits`,
			// `similar`; null: none), as the app last showed it.
			nowPlayingActiveView: null,
			autoPlay: true,
			audioNormalization: "ALBUM",
			audioSpectrumEnabled: false,
			explicitContentEnabled: true,
			streamingQuality: "HI_RES_LOSSLESS",
			quality: { streaming: "HI_RES_LOSSLESS" },
			downloadQuality: "HI_RES_LOSSLESS",
			videoQuality: "HIGH",
			language: "en",
			crossfade: 0,
			startMinimized: false,
			closeToTray: false,
			desktop: { autoStartMode: 0, closeToTray: false },
			openLinksInDesktopApp: false,
			updateAvailable: false,
			urls: { accessibility: "https://tidal.com/accessibility", betaParticipationAgreement: "https://tidal.com/beta-participation-agreement", earlyAccess: "https://tidal.com/early-access", privacy: "https://tidal.com/privacy", support: "https://support.tidal.com", terms: "https://tidal.com/terms" },
		},
		featureFlags: {
			ready: true,
			flags: {
				"player-market-ui": { name: "player-market-ui", value: true },
			},
			userOverrides: {},
		},
		router: { currentPath: "/", currentParams: {}, currentSearch: "", search: "", previousPath: null, history: ["/"] },
		search: {
			searchPhrase: "",
			results: null,
			didYouMeanByQueryMap: {},
			genres: null,
			isLoading: false,
			queryId: "",
			recentSearches: [],
			searchResultFilterOrder: ["TRACKS", "VIDEOS", "ARTISTS", "ALBUMS", "PLAYLISTS", "UPLOADS", "USERPROFILES"],
			searchSession: { lastUpdated: 0, triggerNewSession: false, uuid: "" },
			suggestionUuid: "",
			topHit: null,
		},
		entities: { lyrics: { entities: {}, ids: [] } },
		locale: { ready: true, currentLocale: "en_US", locale: "en_US", bundles: {}, currentBundleName: "en-us" },
		view: {
			appReady: true,
			isDragging: false,
			isFeedSidebarShowing: false,
			isFullscreen: false,
			isNativeFullscreen: false,
			isNowPlaying: false,
			isNowPlayingVisible: false,
			isPortal: false,
			isSearchPopoverShowing: false,
			modules: {},
			showNowPlaying: false,
			showPlayQueueAside: false,
			triggerSearchFocus: 0,
			fullscreenAllowed: true,
		},
		modal: { activeModal: null },
		notifications: { items: [], notifications: [] },
		remotePlayback: { connectedDevice: null, deviceToConnectTo: null, devices: { chromeCast: [], cloudConnect: [], tidalConnect: [] }, isConnected: false, remotePlaybackReceiverState: 0, session: null, sessionStatus: "nosession", type: null },
		user: {
			clients: [],
			isLoaded: true,
			isLoading: false,
			meta: {},
			onboarding: { error: null, loaded: true, stepsShown: [] },
			subscription: { status: "ACTIVE", subscription: { type: "PREMIUM", offlineGracePeriod: 30 }, highestSoundQuality: "HI_RES_LOSSLESS", premiumAccess: true, canGetTrial: false, paymentType: "", paymentOverdue: false, startDate: "", validUntil: "" },
			temporaryDisableArtistPicker: false,
		},
		session: { clientId: "", clientUniqueKey: "", facebookAccessToken: null, isInitialized: true, isLoading: false, isPolling: false, migrated: true, utmParameters: { banner: "", campaign: "", content: "", medium: "", source: "" } },
	};
	// The rest of TIDAL 2.47's state (the slices and fields the app has no
	// part in), with TIDAL's values where they are fixed and empty ones
	// where they are TIDAL's own data: filled in where missing.
	const fillMissing = (into, from) => {
		for (const [k, v] of Object.entries(from)) {
			if (!(k in into)) into[k] = v;
			else if (v && typeof v === "object" && !Array.isArray(v) && into[k] && typeof into[k] === "object" && !Array.isArray(into[k])) fillMissing(into[k], v);
		}
	};
	fillMissing(local, {"blocks": {"artists": [], "artistsPersistent": {"isLoading": false, "items": [], "offset": 0, "totalNumberOfItems": 0}, "etag": "", "itemToBlock": null, "tracks": [], "tracksPersistent": {"isLoading": false, "items": [], "offset": 0, "totalNumberOfItems": 0}, "videos": [], "videosPersistent": {"isLoading": false, "items": [], "offset": 0, "totalNumberOfItems": 0}}, "contextMenu": {}, "dialog": {"currentDialogs": []}, "page": {}, "homepage": {"hasHydratedTrackedItems": false, "previousArtistId": "", "trackedHomePageItems": {}, "trackedItemIds": []}, "lastFm": {"accumulatedPlayingTime": 0, "isConnected": false, "lastPlayingDatetime": 0}, "marketplace": {"purchases": {"albums": []}, "purchasesLoading": false}, "musicAssistant": {"conversationId": null, "error": null, "isLoading": false, "lastResponse": null, "suggestedPrompts": []}, "navigationTrace": {"byLocationKey": {}, "byQueueItemUid": {}, "current": {"chainSize": 0, "origin": "", "path": "", "uuid": ""}}, "onboarding": {"welcomeDialogSuppressed": false}, "playlistGenerationProgress": {}, "profileAppearance": {"artists": {}, "order": 0, "previewSavedAt": {}, "previews": {}, "requests": {}}, "selection": {"indices": [], "isDragging": false, "items": [], "loadedFolders": [], "openFolders": []}, "sessionApi": {"config": {"online": true, "focused": true, "middlewareRegistered": true, "refetchOnFocus": false, "refetchOnReconnect": false, "refetchOnMountOrArgChange": false, "keepUnusedDataFor": 60, "reducerPath": "sessionApi", "invalidationBehavior": "delayed"}, "mutations": {}, "provided": {"keys": {}, "tags": {}}, "queries": {}, "subscriptions": {}}, "stripe": {"errorMessage": null, "linkingResult": null}, "tidalApi": {"config": {"online": true, "focused": true, "middlewareRegistered": true, "refetchOnFocus": false, "refetchOnReconnect": false, "refetchOnMountOrArgChange": false, "keepUnusedDataFor": 60, "reducerPath": "tidalApi", "invalidationBehavior": "delayed"}, "mutations": {}, "provided": {"keys": {}, "tags": {}}, "queries": {}, "subscriptions": {}}, "tidalOpenPlatformApi": {"config": {"online": true, "focused": true, "middlewareRegistered": true, "refetchOnFocus": false, "refetchOnReconnect": false, "refetchOnMountOrArgChange": false, "keepUnusedDataFor": 60, "reducerPath": "tidalOpenPlatformApi", "invalidationBehavior": "delayed"}, "mutations": {}, "provided": {"keys": {}, "tags": {}}, "queries": {}, "subscriptions": {}}, "upload": {"pendingArtwork": {}, "pendingTracks": {"entities": {}, "ids": []}}, "chromeCast": {"available": false, "castState": null, "sessionState": null}, "cloudQueueV2": {"currentItemId": null, "error": null, "futureCursor": null, "initialCheckComplete": false, "isLoading": false, "isLoadingFuture": false, "isLoadingPast": false, "itemIdMap": {}, "lastSyncedAt": null, "pastCursor": null, "queueId": null}, "artists": {"artists": {}, "folders": {}, "lists": {"artist_root": {"currentDirection": "", "currentOrder": "", "sorted": {"DATE_DESC": {}, "defaultSort": {}}, "totalNumberOfItems": 0}, "favorite_artist": {"currentDirection": "", "currentOrder": "", "sorted": {"DATE_DESC": {}, "defaultSort": {}}, "totalNumberOfItems": 0}}}, "folders": [], "settings": {"adaptiveAudioStreamingEnabled": false, "aiContentEnabled": false, "compactModeEnabled": false, "compactPlayerSize": 184, "crossfadeEnabled": false, "crossfadeInMs": 0, "djMetadata": false, "djMetadataKeyCamelot": false, "forceUpdateIfOlderThan": "2026.08.03", "hasBeenPromptedForDesktopApp": false, "hasDismissedHeadlinersAnnouncement": false, "hasDismissedOnboardingBanner": false, "hasDismissedOnboardingTasteCard": false, "hasDismissedPrivacyDisclaimer": false, "hasSeenUpsell": false, "hasSeenUpsellPaywall": false, "hideUploadTab": false, "isPlayQueueOpen": false, "isSidebarCollapsed": false, "pinCollectionToSidebar": false, "playerBackgroundStyle": "blur", "showSearchQualityBadges": false, "sidebarAlbumsSort": "-addedAt", "sidebarContentMode": "playlists", "sidebarPlaylistsSort": "-lastModifiedAt", "sidebarPlaylistsView": "ALL_WITH_FOLDERS", "urls": {"accessibility": "https://tidal.com/accessibility", "betaParticipationAgreement": "https://tidal.com/beta-participation-agreement", "download": "https://tidal.com/download", "earlyAccess": "https://tidal.com/early-access", "help": "https://tidal.com/help", "privacy": "https://tidal.com/privacy", "support": "https://support.tidal.com", "terms": "https://tidal.com/terms"}}, "view": {"fullscreenControlsVisible": false, "isCompactMode": false, "isDesktopRedirectOverlayVisible": false, "isMusicAssistantSidebarShowing": false, "nowPlayingHasSimilar": null}, "modal": {"canClose": true, "currentModal": null}, "search": {"merch": {}, "queryIdByQueryMap": {}}, "session": {"experimentationVisitorId": "", "oAuthAccessToken": null, "oAuthExpirationDate": null, "oAuthRefreshToken": null, "restoreUnavailable": false, "username": null}, "feed": {"unseenFeedItemsCount": 0}, "locale": {"bundles": {"en-us": {}}}, "entities": {"albums": {"entities": {}, "ids": []}, "artists": {"entities": {}, "ids": []}, "playlists": {"entities": {}, "ids": []}, "folders": {"entities": {}, "ids": []}, "videos": {"entities": {}, "ids": []}, "credits": {"entities": {}, "ids": []}, "albumStatistics": {"entities": {}, "ids": []}, "artistBiographies": {"entities": {}, "ids": []}, "artworks": {"entities": {}, "ids": []}, "priceConfigurations": {"entities": {}, "ids": []}, "reactions": {"entities": {}, "ids": []}, "shares": {"entities": {}, "ids": []}, "trackSourceFiles": {"entities": {}, "ids": []}, "trackStatistics": {"entities": {}, "ids": []}, "usageRules": {"entities": {}, "ids": []}, "userCollectionFolders": {"entities": {}, "ids": []}}, "remotePlayback": {"devices": {"sonos": []}}, "user": {"onboarding": {"optimisticStepsShown": []}}});
	local.cloudQueue.repeatMode = "off";
	if (local.search.genres === null) local.search.genres = {};
	// Which songs TIDAL has lyrics for, as the app announced them (the
	// playing song's lyrics load when it starts); kept for the last few.
	const lyricsKnown = new Map();
	// Real host-fetched track ids in `content.mediaItems` (never overwritten by
	// plugin-injected `LAZY_LOAD_MEDIA_ITEMS_SUCCESS` entries) and virtual tracks
	// registered by active plugins (cleaned up when that plugin unloads).
	const hostMediaItems = new Set();
	const pluginMediaItems = new Map();
	const localReducer = (type, p, who) => {
		const set = (slice, patch) => (local[slice] = { ...local[slice], ...patch });
		switch (type) {
			case "content/LAZY_LOAD_MEDIA_ITEMS_SUCCESS": {
				const rawList = Array.isArray(p)
					? p
					: Array.isArray(p?.mediaItems)
						? p.mediaItems
						: p?.mediaItems && typeof p.mediaItems === "object"
							? Object.values(p.mediaItems)
							: Array.isArray(p?.items)
								? p.items
								: [];
				for (const raw of rawList) {
					if (!raw || typeof raw !== "object") continue;
					const inner = raw.item && typeof raw.item === "object" ? raw.item : raw;
					const id = inner.id !== undefined && inner.id !== null ? String(inner.id) : "";
					if (!id || hostMediaItems.has(id)) continue;
					const entry = raw.item && typeof raw.item === "object" ? { type: raw.type ?? "track", ...raw, item: inner } : { type: "track", item: inner };
					content.mediaItems[id] = entry;
					if (who) pluginMediaItems.set(id, { plugin: who, entry });
				}
				return;
			}
			case "content/LOAD_ITEM_LYRICS":
			case "content/LOAD_ITEM_LYRICS_SUCCESS":
			case "content/LOAD_ITEM_LYRICS_FAIL": {
				const id = String(p?.trackId ?? "");
				if (id === "") return;
				lyricsKnown.delete(id);
				// The words come along: TidalLyricsTranslate reads the playing
				// song's lyrics from `entities.lyrics`.
				if (type.endsWith("SUCCESS")) lyricsKnown.set(id, { text: String(p?.lyrics ?? ""), lrcText: String(p?.subtitles ?? ""), direction: p?.isRightToLeft ? "rtl" : "ltr" });
				for (const old of [...lyricsKnown.keys()].slice(0, Math.max(0, lyricsKnown.size - 20))) lyricsKnown.delete(old);
				return;
			}
			case "settings/SET_NOW_PLAYING_ACTIVE_VIEW":
				return set("settings", { nowPlayingActiveView: typeof p === "string" ? p : null });
			case "settings/TOGGLE_AUTOPLAY":
				return set("settings", { autoPlay: !local.settings.autoPlay });
			case "settings/SET_AUTOPLAY":
				return set("settings", { autoPlay: !!(p?.autoPlay ?? p) });
			case "settings/TOGGLE_NORMALIZATION":
				return set("settings", { audioNormalization: local.settings.audioNormalization === "NONE" ? "ALBUM" : "NONE" });
			case "settings/SET_AUDIO_NORMALIZATION":
				return set("settings", { audioNormalization: String(p?.audioNormalization ?? p ?? "NONE") });
			case "settings/SET_EXPLICIT_CONTENT_TOGGLE":
				return set("settings", { explicitContentEnabled: !!(p?.isEnabled ?? p) });
			case "settings/SET_STREAMING_QUALITY":
				return set("settings", { streamingQuality: p?.quality ?? p, quality: { ...local.settings.quality, streaming: p?.quality ?? p } });
			case "player/SET_DEVICE_MODE":
				return set("player", { activeDeviceMode: String(p?.mode ?? p) });
			case "player/SET_FORCE_VOLUME":
				return set("player", { forceVolume: { ...local.player.forceVolume, [p?.deviceId ?? local.player.activeDeviceId]: !!p?.on } });
			case "player/SET_ACTIVE_DEVICE":
				return set("player", { activeDeviceId: p?.id ?? p?.deviceId ?? p });
			case "featureFlags/READY":
				return set("featureFlags", { ready: true });
			case "featureFlags/TOGGLE_USER_OVERRIDE":
			case "featureFlags/SET_USER_OVERRIDE":
				if (p?.name !== undefined) set("featureFlags", { userOverrides: { ...local.featureFlags.userOverrides, [p.name]: p.value ?? !local.featureFlags.userOverrides[p.name] } });
				return;
			case "featureFlags/SET_USER_OVERRIDES": {
				const next = { ...local.featureFlags.userOverrides };
				const src = p?.userOverrides ?? p?.overrides ?? p;
				if (Array.isArray(src)) {
					for (const item of src) if (item?.name !== undefined) next[item.name] = item.value;
				} else if (src && typeof src === "object") {
					for (const [k, v] of Object.entries(src)) next[k] = v;
				}
				set("featureFlags", { userOverrides: next });
				return;
			}
			case "router/PUSH":
			case "router/REPLACE":
			case "router/NAVIGATED": {
				const path = typeof p === "string" ? p : (p?.pathname ?? p?.path ?? p?.location?.pathname);
				// TIDAL's reducer updates currentParams with the active route's parameters.
				// Populate them from `p.params` when given, or parse standard route segments
				// immediately on PUSH/REPLACE so plugins reading `router.currentParams` see
				// the new id without waiting for a host round-trip.
				const parseParams = (raw) => {
					const clean = String(raw).split(/[?#]/)[0];
					const parts = clean.split("/").filter(Boolean);
					const map = { album: "albumId", artist: "artistId", playlist: "playlistId", mix: "mixId", track: "trackId", video: "videoId", folder: "folderId", user: "userId", profile: "userId" };
					const out = {};
					for (let i = 0; i + 1 < parts.length; i++) {
						const k = map[parts[i]];
						if (k && !(k in out)) out[k] = parts[i + 1];
					}
					return out;
				};
				const params =
					type === "router/NAVIGATED" && p?.params && typeof p.params === "object"
						? { currentParams: { ...p.params } }
						: typeof path === "string"
							? { currentParams: parseParams(path) }
							: {};
				if (typeof path === "string") set("router", { previousPath: local.router.currentPath, currentPath: path, currentSearch: p?.search ?? "", search: p?.search ?? "", history: [...local.router.history.slice(-49), path], ...params });
				return;
			}
			case "search/SET_SEARCH_PHRASE":
				return set("search", { searchPhrase: String(p?.searchPhrase ?? p ?? "") });
			case "view/REQUEST_FULLSCREEN":
				return set("view", { isFullscreen: true });
			case "view/EXIT_FULLSCREEN":
				return set("view", { isFullscreen: false });
			case "view/ENTERED_NOWPLAYING":
				return set("view", { isNowPlayingVisible: true, isNowPlaying: true, showNowPlaying: true });
			case "view/EXIT_NOWPLAYING":
				return set("view", { isNowPlayingVisible: false, isNowPlaying: false, showNowPlaying: false });
			case "view/FULLSCREEN_ALLOWED":
				return set("view", { fullscreenAllowed: p !== false });
		}
	};
	L.localState = local;
	// Queue edits a plugin made that the app has not applied yet. A plugin
	// that removes a row and reads the queue back must see the row gone, so
	// the edit shows until the real queue changes (or a moment passes).
	let queueOverlay = null;
	let sourcePropsOverlay = null;
	let realQueueSig = "";
	let realSourceSig = "";
	const sourceSig = (q) => `${q?.sourceEntityId ?? ""}|${q?.sourceEntityType ?? ""}|${q?.sourceName ?? ""}|${q?.sourceUrl ?? ""}`;
	const queueSig = (q) => {
		const els = q?.elements ?? [];
		if (els !== sigOf) {
			sigOf = els;
			sigWas = els.map((e) => e.uid).join(",");
		}
		return `${q?.currentIndex}|${sigWas}`;
	};
	const editQueue = (type, p) => {
		const q = getState().playQueue;
		if (!q || !Array.isArray(q.elements)) return;
		let els = q.elements;
		let ci = q.currentIndex;
		// Only what the app takes out: a plugin sees nothing removed that
		// would be back a moment later, when its edit expires. Clear keeps
		// the playlist or album (the songs the user queued go).
		const room = typeof q.tidalfastRemovableRows === "number" ? q.tidalfastRemovableRows : els.length;
		const clearRoom = typeof q.tidalfastClearableRows === "number" ? q.tidalfastClearableRows : els.length;
		if (type === "playQueue/REMOVE_ELEMENT" || type === "playQueue/REMOVE_AT_INDEX") {
			const i = type === "playQueue/REMOVE_ELEMENT" ? els.findIndex((e) => e.uid === p?.uid) : Number(p?.index ?? p);
			if (!(i >= 0 && i < els.length) || i === ci) return;
			if (i > ci && i > ci + room) return;
			els = els.filter((_, j) => j !== i);
			if (i < ci) ci--;
		} else if (type === "playQueue/CLEAR_ACTIVE_ITEMS" || type === "playQueue/CLEAR_QUEUE") {
			els = [...els.slice(0, ci + 1), ...els.slice(ci + 1 + clearRoom)];
		} else if (type === "playQueue/RESET") {
			sourcePropsOverlay = null;
			return;
		} else if (type === "playQueue/SET_SOURCE_PROPERTIES" && p && typeof p === "object") {
			const patch = {};
			if ("name" in p) patch.sourceName = p.name;
			if ("trackListName" in p) patch.sourceTrackListName = p.trackListName;
			if ("entityId" in p) patch.sourceEntityId = p.entityId;
			if ("entityType" in p) patch.sourceEntityType = p.entityType;
			if ("url" in p) patch.sourceUrl = p.url;
			if ("sourceName" in p) patch.sourceName = p.sourceName;
			if ("sourceTrackListName" in p) patch.sourceTrackListName = p.sourceTrackListName;
			if ("sourceEntityId" in p) patch.sourceEntityId = p.sourceEntityId;
			if ("sourceEntityType" in p) patch.sourceEntityType = p.sourceEntityType;
			if ("sourceUrl" in p) patch.sourceUrl = p.sourceUrl;
			sourcePropsOverlay = { sourceSig: realSourceSig, patch: { ...(sourcePropsOverlay?.patch ?? {}), ...patch } };
			return;
		} else return;
		queueOverlay = { at: Date.now(), sig: realQueueSig, patch: { elements: els, currentIndex: ci } };
	};
	// `fresh`, or the object `old` already is when the two are equal all the
	// way down (children are kept one by one, too).
	const stabilize = (old, fresh) => {
		if (old === fresh) return old;
		if (old === null || fresh === null || typeof old !== "object" || typeof fresh !== "object") return fresh;
		if (Array.isArray(old) !== Array.isArray(fresh)) return fresh;
		let same;
		let out;
		if (Array.isArray(fresh)) {
			same = old.length === fresh.length;
			out = new Array(fresh.length);
			for (let i = 0; i < fresh.length; i++) {
				out[i] = stabilize(old[i], fresh[i]);
				if (out[i] !== old[i]) same = false;
			}
		} else {
			const keys = Object.keys(fresh);
			same = Object.keys(old).length === keys.length;
			out = {};
			for (const k of keys) {
				out[k] = stabilize(old[k], fresh[k]);
				if (out[k] !== old[k] || !(k in old)) same = false;
			}
		}
		return same ? old : out;
	};
	const getState = () => {
		const now = Date.now();
		if (cached === null || now - cachedAt > 50) {
			const s = readState();
			realQueueSig = queueSig(s.playQueue);
			realSourceSig = sourceSig(s.playQueue);
			if (queueOverlay && (queueOverlay.sig !== realQueueSig || now - queueOverlay.at > 2500)) queueOverlay = null;
			if (sourcePropsOverlay && sourcePropsOverlay.sourceSig !== realSourceSig) sourcePropsOverlay = null;
			if (sourcePropsOverlay && s.playQueue) s.playQueue = { ...s.playQueue, ...sourcePropsOverlay.patch };
			if (queueOverlay && s.playQueue) s.playQueue = { ...s.playQueue, ...queueOverlay.patch };
			const c = s.content ?? {};
			// Redux keeps one object until it changes, and plugins key their
			// caches on it (a WeakMap per stored track): the host hands over
			// a fresh copy on every read, so what did not change keeps the
			// object the plugin saw before.
			for (const k of Object.keys(c)) {
				if (c[k] === contentIn[k] && content[k] !== undefined) continue;
				contentIn[k] = c[k];
				const old = content[k] ?? {};
				let merged = null;
				for (const id of Object.keys(c[k] ?? {})) {
					if (k === "mediaItems") hostMediaItems.add(id);
					const kept = stabilize(old[id], c[k][id]);
					if (kept !== old[id]) (merged ??= { ...old })[id] = kept;
				}
				content[k] = merged ?? old;
			}
			const curItem = s._tidalfastCurItem;
			delete s._tidalfastCurItem;
			if (curItem && curItem.id) {
				hostMediaItems.add(curItem.id);
				const old = content.mediaItems ?? {};
				const kept = stabilize(old[curItem.id], curItem.entry);
				if (kept !== old[curItem.id]) content.mediaItems = { ...old, [curItem.id]: kept };
			}
			for (const [id, rec] of pluginMediaItems) {
				if (!hostMediaItems.has(id) && !(id in content.mediaItems)) {
					content.mediaItems[id] = rec.entry;
				}
			}
			for (const k of CONTENT_MAPS) content[k] ??= {};
			s.content = content;
			for (const [k, v] of Object.entries(local)) s[k] = s[k] && typeof s[k] === "object" && !Array.isArray(s[k]) ? { ...v, ...s[k] } : (s[k] ?? v);
			// TIDAL's `entities.tracks` holds the song being played, with a
			// `lyrics` relationship when it has lyrics (radiant-lyrics reads
			// it to decide whether to register its own).
			const playing = s.playbackControls?.mediaProduct?.productId;
			if (playing !== undefined && playing !== null && playing !== "") {
				const id = String(playing);
				const words = lyricsKnown.get(id);
				const lyrics = words ? [{ id, type: "lyrics" }] : [];
				s.entities = { ...s.entities, tracks: { ids: [id], entities: { [id]: { id, type: "tracks", attributes: {}, relationships: { lyrics: { data: lyrics } } } } } };
				if (words) s.entities.lyrics = { ids: [id], entities: { [id]: { id, type: "lyrics", attributes: words } } };
			}
			cached = lastState = stabilize(lastState, s);
			cachedAt = now;
		}
		return cached;
	};
	const runInterceptors = (type, payload, skipPlugin, onlyPlugin) => {
		let dispatch = true;
		const set = interceptors[type];
		if (set && set.size > 0) {
			const fromHost = L.pluginFromStack() === undefined;
			let prevPlugin = Symbol();
			for (const cb of [...set]) {
				// A plugin's own dispatch is not offered back to it: a plugin
				// that cancels an action and dispatches its replacement
				// would otherwise cancel that again, forever.
				if (skipPlugin && cb.__lunaPlugin === skipPlugin) continue;
				if (onlyPlugin !== undefined && cb.__lunaPlugin !== onlyPlugin && !cb.__lunaDeliverable) continue;
				if (fromHost && cb.__lunaPlugin !== prevPlugin) {
					prevPlugin = cb.__lunaPlugin;
					try {
						callOp("watchdog.reset", null);
					} catch {}
				}
				try {
					const r = onlyPlugin !== undefined ? cb(payload, type, onlyPlugin) : cb(payload, type);
					if (r === true) dispatch = false;
					else if (r instanceof Promise) r.catch((err) => (L.listenerError ? L.listenerError(`redux.intercept(${type})`, L.reportError)(err) : L.reportError(err)));
				} catch (err) {
					if (L.listenerError) L.listenerError(`redux.intercept(${type})`, L.reportError)(err);
					else L.reportError(err);
				}
			}
		}
		return dispatch;
	};
	const notifySubscribers = () => {
		for (const s of [...subscribers]) {
			try {
				s();
			} catch (err) {
				if (L.listenerError) L.listenerError("redux.subscribe", L.reportError)(err);
				else L.reportError(err);
			}
		}
	};
	// Plugin -> host: run interceptors, then let Rust translate the action.
	// @luna/dev's logging (Settings > Luna core plugins); null/false when off.
	const devLog = { redux: null, native: false, render: false };
	const devText = (v) => {
		let t;
		try {
			t = v === undefined ? "" : JSON.stringify(v);
		} catch {
			t = String(v);
		}
		return t && t.length > 400 ? `${t.slice(0, 400)}…` : (t ?? "");
	};
	const logRedux = (type, payload) => {
		if (devLog.redux !== null && devLog.redux.test(type)) callOp("log", { plugin: null, level: "info", msg: `(Redux) ${type} ${devText(payload)}` });
	};
	const dispatch = (action, offerBack = false) => {
		if (!action || typeof action.type !== "string") return action;
		if (devLog.redux !== null) logRedux(action.type, action.payload);
		const who = L.pluginFromStack();
		if (!runInterceptors(action.type, action.payload, offerBack ? undefined : who)) return { type: "NOOP" };
		try {
			editQueue(action.type, action.payload);
		} catch {}
		try {
			localReducer(action.type, action.payload, who);
		} catch {}
		try {
			let wirePayload = action.payload === undefined ? null : action.payload;
			if (wirePayload === null) {
				if (action.type === "settings/TOGGLE_AUTOPLAY") wirePayload = !!local.settings.autoPlay;
				else if (action.type === "settings/TOGGLE_NORMALIZATION") wirePayload = local.settings.audioNormalization !== "NONE";
			}
			const reply = callOp("redux.dispatch", { type: action.type, payload: wirePayload, plugin: who });
			// The host refused a store write the reducer made (an exclusive
			// output the platform lacks): put the slice's value back.
			if (reply && reply.patch) for (const [slice, patch] of Object.entries(reply.patch)) local[slice] = { ...local[slice], ...patch };
			// Account-write gated Redux action (playlist removal): ask via the
			// existing account-write prompt and re-dispatch if approved.
			if (reply && reply.askAccountWrite && who) {
				const pl = String(action.payload?.playlistUUID ?? action.payload?.playlistId ?? "");
				const url = `https://desktop.tidal.com/v1/playlists/${encodeURIComponent(pl)}/items`;
				L.allowAccountWrite(who, "DELETE", url)
					.then((allowed) => {
						if (!allowed) return;
						callOp("redux.dispatch", { type: action.type, payload: action.payload === undefined ? null : action.payload, plugin: who });
						invalidate();
						notifySubscribers();
					})
					.catch(L.reportError);
			}
		} catch (err) {
			L.reportError(err);
		}
		invalidate();
		notifySubscribers();
		return action;
	};
	// Host -> plugins: something happened in Tidalfast. Returns false when an
	// interceptor cancelled it.
	// Answers whose payload a plugin may edit in place and the host shows.
	const editableAnswer = (type) => type === "search/SEARCH_RESULT_SUCCESS" && interceptors[type]?.size > 0;
	// TIDAL's reducer keeps the payload object the interceptors saw, so an
	// edit made to it (Hunminjeongeum retitles a song when its MusicBrainz
	// answer arrives, seconds on, and in place at once for a cached one)
	// changes what is shown: the edited payload goes back to the host when
	// it differs, now and for a while after. Only while a plugin intercepts.
	let watched = null;
	const sendEdited = (w) => {
		const now = JSON.stringify(w.payload);
		if (now === w.json) return;
		w.json = now;
		try {
			callOp("redux.dispatch", { type: w.type, payload: w.payload, plugin: null });
		} catch (err) {
			L.reportError(err);
		}
	};
	const watchEdits = (w) => {
		watched = w;
		const again = () => {
			if (watched !== w) return;
			sendEdited(w);
			if (--w.left > 0) setTimeout(again, 700);
			else watched = null;
		};
		setTimeout(again, 700);
	};
	g.__luna_dispatch = (type, json) => {
		invalidate();
		const payload = json === undefined || json === "" ? undefined : JSON.parse(json);
		if (devLog.redux !== null) logRedux(type, payload);
		const watch = editableAnswer(type) && payload !== undefined ? { type, payload, json: JSON.stringify(payload), left: 120 } : null;
		const go = runInterceptors(type, payload);
		if (go) {
			if (type === "playQueue/RESET") sourcePropsOverlay = null;
			try {
				localReducer(type, payload);
			} catch {}
		}
		// An interceptor that read the store saw it before the action: what
		// it reads next has the action in it.
		invalidate();
		if (go && watch !== null) {
			sendEdited(watch);
			watchEdits(watch);
		}
		notifySubscribers();
		return go;
	};
	const buildActions = new Proxy(
		{},
		{
			get: (_, type) => (typeof type === "string" ? (payload) => ({ type, payload }) : undefined),
			has: (_, type) => typeof type === "string",
		},
	);
	// TIDAL's page draws from its store as `getState` answers: a plugin
	// that wraps `getState` to give the playing song lyrics TIDAL has none
	// for (a lyrics entity and the song's relationship to it, as
	// radiant-lyrics does) gets a Lyrics tab with its words in TIDAL. While
	// a plugin's `getState` stands in for the store's, the app is told the
	// words it gives the playing song, and that it gives none once it stops.
	let stateFn = getState;
	// The store's own `getState` and the bound copies made of it, and of
	// those: a plugin keeps `store.getState.bind(store)` to call from its
	// wrapper and puts that copy back as it unloads, which leaves the store
	// its own; loaded again, it binds the copy it put back.
	const ownState = new WeakSet();
	const markOwn = (fn) => {
		ownState.add(fn);
		Object.defineProperty(fn, "bind", {
			configurable: true,
			writable: true,
			value(...args) {
				const copy = Function.prototype.bind.apply(this, args);
				if (ownState.has(this)) markOwn(copy);
				return copy;
			},
		});
	};
	markOwn(getState);
	const wrapped = () => !ownState.has(stateFn);
	let storeLyricsTold = "";
	let storeLyricsTimer = false;
	const storeLyrics = () => {
		let said = null;
		if (wrapped())
			try {
				const s = stateFn.call(reduxStore);
				const id = String(s?.playbackControls?.mediaProduct?.productId ?? "");
				const ref = id ? s?.entities?.tracks?.entities?.[id]?.relationships?.lyrics?.data?.[0]?.id : undefined;
				const a = ref === undefined || ref === null ? undefined : s?.entities?.lyrics?.entities?.[ref]?.attributes;
				// Lyrics the app gave the song are its own, not a plugin's.
				if (a && !lyricsKnown.has(id) && (a.text || a.lrcText)) said = { trackId: id, lyrics: String(a.text ?? ""), subtitles: String(a.lrcText ?? ""), isRightToLeft: a.direction === "rtl" };
			} catch (err) {
				L.reportError(err);
			}
		const key = said === null ? "" : JSON.stringify(said);
		if (key !== storeLyricsTold) {
			storeLyricsTold = key;
			callOp("lyrics.store", said ?? { trackId: null });
		}
		storeLyricsTimer = wrapped();
		if (storeLyricsTimer) L.internalTimeout(storeLyrics, 1000);
	};
	const reduxStore = {
		dispatch,
		subscribe(fn) {
			subscribers.add(fn);
			const plugin = L.currentPlugin();
			if (plugin !== undefined) subscriberOwners.set(fn, plugin);
			return () => {
				subscriberOwners.delete(fn);
				return subscribers.delete(fn);
			};
		},
		// TIDAL's reducers are the app's: a plugin cannot replace them.
		replaceReducer(nextReducer) {
			if (typeof nextReducer !== "function") throw new Error("Expected the nextReducer to be a function.");
			throw new Error("replaceReducer is not supported: TIDAL's state belongs to the app");
		},
		[Symbol.observable ?? "@@observable"]() {
			return { subscribe: (o) => ({ unsubscribe: reduxStore.subscribe(() => o.next?.(getState())) }) };
		},
	};
	Object.defineProperty(reduxStore, "getState", {
		configurable: true,
		enumerable: true,
		get: () => stateFn,
		set: (fn) => {
			stateFn = typeof fn === "function" ? fn : getState;
			if (!storeLyricsTimer) {
				storeLyricsTimer = true;
				L.internalTimeout(storeLyrics, 0);
			}
		},
	});
	L.reduxStore = reduxStore;
	L.content = content;
	L.interceptors = interceptors;
	L.invalidateState = invalidate;

	// ---------------------------------------------------------------- oby (minimal)
	const obyStore = (o) => o;
	obyStore.unwrap = unwrap;
	// A watcher: `track` runs what it reads under tracking (a selector, an
	// effect), `roots` are stores watched whole; `run` answers a change.
	const watch = (track, roots, onChange) => {
		const w = { deps: new Map(), roots, run: null };
		const retrack = () => {
			if (!track) return;
			const outer = storeTracking;
			storeTracking = w.deps = new Map();
			try {
				track();
			} catch (err) {
				L.reportError(err);
			} finally {
				storeTracking = outer;
			}
		};
		w.run = () => {
			retrack();
			try {
				onChange();
			} catch (err) {
				L.reportError(err);
			}
		};
		retrack();
		storeWatchers.add(w);
		return () => storeWatchers.delete(w);
	};
	// oby's `store.on(target, listener)`: target a store, a function reading
	// stores, or an array of those.
	obyStore.on = (target, listener) => {
		if (typeof listener !== "function") return () => {};
		const list = Array.isArray(target) ? target : [target];
		const fns = list.filter((x) => typeof x === "function");
		const roots = list.filter((x) => x !== null && typeof x === "object").map((x) => proxyRaws.get(x) ?? x);
		return watch(fns.length ? () => fns.forEach((f) => f()) : null, roots, listener);
	};
	obyStore.reconcile = (a, b) => Object.assign(a, b);

	// oby itself (the reactive core TidaLuna's stores are built on):
	// observables and computations (effects, memos) under owners (roots,
	// contexts), with reads of stores tracked as the observables' are.
	// Effects run on a later turn, as oby schedules them; memos are lazy.
	const OBY_SYMBOLS = {};
	for (const k of ["OBSERVABLE", "OBSERVABLE_BOOLEAN", "OBSERVABLE_FROZEN", "OBSERVABLE_READABLE", "OBSERVABLE_WRITABLE", "STORE", "STORE_KEYS", "STORE_OBSERVABLE", "STORE_TARGET", "STORE_VALUES", "UNCACHED", "UNTRACKED", "UNTRACKED_UNWRAPPED"]) OBY_SYMBOLS[`SYMBOL_${k}`] = Symbol(k[0] + k.slice(1).toLowerCase());
	class ObyOwner {
		constructor(parent, kind) {
			this.isSuperRoot = kind === "super";
			this.isRoot = kind === "root";
			this.isSuspense = kind === "suspense";
			this.isComputation = kind === "computation";
			Object.defineProperties(this, {
				parent: { value: parent, writable: true },
				contexts: { value: parent?.contexts ?? {}, writable: true },
				cleanups: { value: [], writable: true },
				children: { value: new Set() },
				gone: { value: false, writable: true },
				goneObs: { value: undefined, writable: true },
			});
			parent?.children.add(this);
		}
		// Runs and forgets the children's and its own cleanups.
		reset() {
			for (const c of [...this.children]) c.dispose();
			this.children.clear();
			const list = this.cleanups;
			this.cleanups = [];
			for (let i = list.length - 1; i >= 0; i--) {
				try {
					list[i]();
				} catch (err) {
					L.reportError(err);
				}
			}
		}
		dispose() {
			if (this.gone) return;
			this.gone = true;
			this.reset();
			this.parent?.children.delete(this);
			this.goneObs?.set(true);
		}
	}
	const superRoot = new ObyOwner(null, "super");
	let obyOwner = superRoot;
	// The computation reads are recorded for.
	let obyTracking = null;
	let obyBatching = 0;
	const obyDue = new Set();
	let obyFlushQueued = false;
	const obyFlush = () => {
		obyFlushQueued = false;
		for (let round = 0; obyDue.size && round < 100; round++) {
			const due = [...obyDue];
			obyDue.clear();
			for (const c of due) if (!c.gone) c.run();
		}
	};
	const obySchedule = (c) => {
		obyDue.add(c);
		if (obyFlushQueued || obyBatching) return;
		obyFlushQueued = true;
		L.internalTimeout(obyFlush, 0);
	};
	const withOwner = (owner, tracking, fn, ...args) => {
		const [o, t, st] = [obyOwner, obyTracking, storeTracking];
		obyOwner = owner;
		obyTracking = tracking;
		if (!tracking) storeTracking = null;
		try {
			return fn(...args);
		} finally {
			obyOwner = o;
			obyTracking = t;
			storeTracking = st;
		}
	};
	class ObyObservable {
		constructor(value, equals) {
			this.value = value;
			this.equals = equals === false ? () => false : typeof equals === "function" ? equals : Object.is;
			this.observers = new Set();
		}
		read() {
			if (obyTracking) {
				this.observers.add(obyTracking);
				obyTracking.sources.add(this);
			}
			return this.value;
		}
		set(next) {
			if (this.equals(next, this.value)) return this.value;
			this.value = next;
			for (const c of [...this.observers]) c.stale();
			return next;
		}
	}
	const observableFn = (obs, writable) => {
		const f = function (...a) {
			if (!a.length) return obs.read();
			if (!writable) throw new Error("A readonly Observable can not be updated");
			return obs.set(typeof a[0] === "function" ? a[0](obs.value) : a[0]);
		};
		f[OBY_SYMBOLS.SYMBOL_OBSERVABLE] = true;
		f[writable ? OBY_SYMBOLS.SYMBOL_OBSERVABLE_WRITABLE : OBY_SYMBOLS.SYMBOL_OBSERVABLE_READABLE] = obs;
		return f;
	};
	// An effect or a memo: what it read (observables, store keys) calls it
	// again; its children and cleanups go before each run.
	class ObyComputation extends ObyOwner {
		constructor(fn, kind, equals) {
			super(obyOwner, "computation");
			Object.defineProperties(this, {
				fn: { value: fn },
				kind: { value: kind },
				sources: { value: new Set() },
				watcher: { value: undefined, writable: true },
				dirty: { value: true, writable: true },
				obs: { value: kind === "memo" ? new ObyObservable(undefined, equals) : undefined },
			});
		}
		untrackAll() {
			for (const s of this.sources) s.observers.delete(this);
			this.sources.clear();
			if (this.watcher) storeWatchers.delete(this.watcher);
			this.watcher = undefined;
		}
		run() {
			if (this.gone) return;
			this.reset();
			this.untrackAll();
			const deps = new Map();
			let result;
			try {
				result = withOwner(this, this, () => {
					storeTracking = deps;
					return this.fn();
				});
			} catch (err) {
				L.reportError(err);
			}
			if (deps.size) storeWatchers.add((this.watcher = { deps, roots: [], sync: true, run: () => this.stale() }));
			this.dirty = false;
			if (this.kind === "effect") {
				if (typeof result === "function") this.cleanups.push(result);
			} else this.obs.set(result);
		}
		stale() {
			if (this.gone) return;
			if (this.kind === "effect") return obySchedule(this);
			if (this.dirty) return;
			this.dirty = true;
			// Who read the memo reads it again.
			for (const c of [...this.obs.observers]) c.stale();
		}
		dispose() {
			this.untrackAll();
			obyDue.delete(this);
			super.dispose();
		}
	}
	const isObservable = (v) => typeof v === "function" && v[OBY_SYMBOLS.SYMBOL_OBSERVABLE] === true;
	const isStore = (v) => v !== null && typeof v === "object" && proxyRaws.has(v);
	const $ = (value, options) => observableFn(new ObyObservable(value, options?.equals), true);
	const effect = (fn, options) => {
		if (typeof fn !== "function") return () => {};
		const c = new ObyComputation(fn, "effect");
		if (options?.sync) c.run();
		else obySchedule(c);
		return () => c.dispose();
	};
	const memo = (fn, options) => {
		if (typeof fn !== "function") return fn;
		const c = new ObyComputation(fn, "memo", options?.equals);
		const f = function () {
			if (c.dirty && !c.gone) c.run();
			return c.obs.read();
		};
		f[OBY_SYMBOLS.SYMBOL_OBSERVABLE] = true;
		f[OBY_SYMBOLS.SYMBOL_OBSERVABLE_READABLE] = c.obs;
		return f;
	};
	const get = (v) => (typeof v === "function" ? v() : v);
	const untrack = (fn) => (typeof fn === "function" ? withOwner(obyOwner, null, fn) : fn);
	const resolve = (v) => {
		if (typeof v === "function") return isObservable(v) ? v : memo(() => resolve(v()));
		if (Array.isArray(v)) return v.map(resolve);
		return v;
	};
	const batchDone = () => {
		if (--obyBatching === 0 && obyDue.size && !obyFlushQueued) {
			obyFlushQueued = true;
			L.internalTimeout(obyFlush, 0);
		}
	};
	const obyFns = {
		$,
		observable: $,
		effect,
		memo,
		get,
		untrack,
		untracked: (fn) =>
			function (...a) {
				return untrack(() => fn.apply(this, a));
			},
		// Effects wait until the batch (and a promise it returns) is done.
		batch: async (fn) => {
			obyBatching++;
			let r;
			try {
				r = typeof fn === "function" ? fn() : fn;
			} catch (err) {
				batchDone();
				throw err;
			}
			if (r && typeof r.then === "function") return await Promise.resolve(r).finally(batchDone);
			batchDone();
			return r;
		},
		isBatching: () => obyBatching > 0,
		root: (fn) => {
			const owner = new ObyOwner(obyOwner, "root");
			return withOwner(owner, null, fn, () => owner.dispose());
		},
		cleanup: (fn) => {
			if (typeof fn === "function" && obyOwner !== superRoot) obyOwner.cleanups.push(fn);
		},
		context: (a, fn) => {
			if (a !== null && typeof a === "object") {
				const owner = new ObyOwner(obyOwner, "context");
				owner.contexts = { ...obyOwner.contexts, ...a };
				for (const k of Object.getOwnPropertySymbols(a)) owner.contexts[k] = a[k];
				return withOwner(owner, obyTracking, fn);
			}
			return obyOwner.contexts[a];
		},
		owner: () => obyOwner,
		disposed: () => {
			const owner = obyOwner;
			if (!owner.goneObs) owner.goneObs = new ObyObservable(owner.gone);
			return observableFn(owner.goneObs, false);
		},
		// No suspense boundary ever suspends here.
		suspended: () => observableFn(new ObyObservable(false), false),
		suspense: (when, fn) => withOwner(new ObyOwner(obyOwner, "suspense"), obyTracking, fn),
		with: () => {
			const owner = obyOwner;
			return (fn) => withOwner(owner, null, fn);
		},
		tick: () => {
			obyFlush();
		},
		readonly: (obs) => {
			if (!isObservable(obs)) return obs;
			const inner = obs[OBY_SYMBOLS.SYMBOL_OBSERVABLE_WRITABLE] ?? obs[OBY_SYMBOLS.SYMBOL_OBSERVABLE_READABLE];
			return inner ? observableFn(inner, false) : memo(() => obs());
		},
		isObservable,
		isStore,
		resolve,
		boolean: (v) => memo(() => !!get(v)),
		if: (when, valueTrue, valueFalse) => memo(() => resolve(get(get(when) ? valueTrue : valueFalse))),
		ternary: (when, valueTrue, valueFalse) => memo(() => resolve(get(get(when) ? valueTrue : valueFalse))),
		switch: (when, cases, fallback) =>
			memo(() => {
				const v = get(when);
				for (const c of cases ?? []) if (c.length === 1 || Object.is(c[0], v)) return resolve(get(c.length === 1 ? c[0] : c[1]));
				return resolve(get(fallback));
			}),
		for: (values, fn, fallback = [], _options) =>
			memo(() => {
				const list = get(values) ?? [];
				return list.length ? list.map((x, i) => resolve(fn(x, i))) : resolve(get(fallback));
			}),
		selector: (source) => {
			const current = memo(() => get(source));
			return (value) => memo(() => Object.is(current(), value));
		},
		tryCatch: (value, catchFn) =>
			memo(() => {
				try {
					return resolve(get(value));
				} catch (error) {
					return resolve(catchFn({ error: error instanceof Error ? error : new Error(String(error)), reset: () => {} }));
				}
			}),
		...OBY_SYMBOLS,
	};
	// `store(value)`: a reactive proxy over it (its reads are tracked as an
	// observable's are); a store is its own store.
	const store = function (value, _options) {
		if (value === null || typeof value !== "object" || isStore(value)) return value;
		return reactive(value, () => {});
	};
	Object.assign(store, obyStore, {
		untrack: (v) => unwrap(v),
		_onRoots: (target, listener) => obyStore.on(target, listener),
	});
	obyFns.store = store;
	// oby's default export is `$`, the observable, which carries oby's other
	// functions too (`$.store.on`, `$.effect`).
	const oby = { ...obyFns, default: $ };
	for (const [k, v] of Object.entries(obyFns)) if (k !== "$") $[k] = v;

	// ---------------------------------------------------------------- ipc / native modules
	const ipcListeners = new Map();
	// listener -> [channel, plugin], for the plugins' own listeners.
	const ipcOwners = new Map();
	const ipcOn = (channel, listener, once) => {
		const wrapped = once
			? (...a) => {
					unload();
					return listener(...a);
				}
			: listener;
		if (once) wrapped._raw = listener;
		if (!ipcListeners.has(channel)) ipcListeners.set(channel, new Set());
		ipcListeners.get(channel).add(wrapped);
		// A listener for the player's signals hears where the song is now,
		// as TIDAL's next signal would tell it (media.js).
		if (channel === "client.playback.playersignal") queueMicrotask(() => L.media?.playerSignalNow?.());
		const plugin = L.currentPlugin();
		if (plugin !== undefined) ipcOwners.set(wrapped, [channel, plugin]);
		const unload = () => {
			ipcOwners.delete(wrapped);
			return ipcListeners.get(channel)?.delete(wrapped);
		};
		return unload;
	};
	const ipcOff = (channel, listener) => {
		const set = ipcListeners.get(channel);
		if (!set) return;
		for (const fn of [...set]) {
			if (fn === listener || fn._raw === listener) {
				ipcOwners.delete(fn);
				set.delete(fn);
			}
		}
	};
	const ipcRemoveAll = (channel) => {
		const caller = L.currentPlugin();
		const channels = channel === undefined ? [...ipcListeners.keys()] : [channel];
		for (const ch of channels) {
			const set = ipcListeners.get(ch);
			if (!set) continue;
			for (const fn of [...set]) {
				const own = ipcOwners.get(fn)?.[1];
				if (caller && own && own !== caller) continue;
				ipcOwners.delete(fn);
				set.delete(fn);
			}
			if (set.size === 0) ipcListeners.delete(ch);
		}
	};
	// A subscription the library itself makes when a plugin first needs it
	// (shared by every plugin from then on) belongs to no plugin.
	L.disownSubscriber = (fn) => void subscriberOwners.delete(fn);
	// A stopped plugin's store subscriptions and IPC listeners go with it.
	const dropListenersOf = (plugin) => {
		for (const [fn, p] of [...subscriberOwners])
			if (p === plugin) {
				subscriberOwners.delete(fn);
				subscribers.delete(fn);
			}
		for (const [fn, [channel, p]] of [...ipcOwners])
			if (p === plugin) {
				ipcOwners.delete(fn);
				ipcListeners.get(channel)?.delete(fn);
			}
	};
	const ipcEmit = (channel, ...args) => {
		if (devLog.native) callOp("log", { plugin: null, level: "info", msg: `(IPC Native > Render) ${channel} ${devText(args)}` });
		for (const l of [...(ipcListeners.get(channel) ?? [])]) {
			try {
				l(...args);
			} catch (err) {
				L.reportError(err);
			}
		}
	};
	g.__luna_ipc = (channel, json) => {
		const decoded = json ? (L.node?.ipcDecode ? L.node.ipcDecode(json, true) : JSON.parse(json)) : [];
		return ipcEmit(channel, ...(Array.isArray(decoded) ? decoded : [decoded]));
	};
	// Whether anything listens on a channel, so signals nobody hears cost nothing.
	L.ipcListening = (channel) => (ipcListeners.get(channel)?.size ?? 0) > 0;
	// The shims' own handles on these entry points (Rust removes the globals).
	L.lunaIpc = g.__luna_ipc;
	L.hostDispatch = g.__luna_dispatch;
	// Message boxes (`confirm`, `showMessageBox`): the app shows them over
	// everything and answers with the button clicked (null: Esc), which the
	// `dialog` host call hands to the waiting promise.
	const dialogWaiters = new Map();
	// A permission the user gives (the TIDAL sign-in, TIDAL's official API
	// as the account, system-wide shortcuts, another program's pipe, saving TIDAL audio): resolves once
	// allowed (at once when it already is), rejects with EACCES when
	// denied. The question is asked by the app (permits.rs); `plugin` is
	// taken by the caller before any await, and Rust checks it.
	L.permit = (access) => callOpAsync("permit", { ...access, plugin: access?.plugin ?? null });
	L.askUser = ({ title = "", message = "", detail = "", buttons, defaultId = 0, cancelId }) =>
		new Promise((resolve) => {
			const list = Array.isArray(buttons) && buttons.length ? buttons.map(String) : ["OK"];
			// Esc: the button asked for, else the first one called "cancel" or "no", else the first.
			const named = list.findIndex((b) => /^(cancel|no)$/i.test(b.trim()));
			const cancel = Number.isInteger(cancelId) ? cancelId : named === -1 ? 0 : named;
			const id = callOp("dialog.ask", { title: String(title), message: String(message), detail: String(detail), buttons: list, defaultId });
			// Too many dialogs open: this one is answered as cancelled.
			if (id === null || id === undefined) return resolve({ response: cancel, escaped: true });
			dialogWaiters.set(id, (button) => resolve({ response: button ?? cancel, escaped: button === null || button === undefined }));
		});
	// Asked before a plugin's account write (see writes.rs): "ask" opens a
	// dialog (one at a time for a plugin; the writes that follow wait for the
	// answer) and the answer is kept for a minute, or for good.
	const writeAsks = new Map();
	const describeWrite = (method, url) => {
		const p = new URL(url).pathname.replace(/^\/v1\//, "").split("/");
		if (p[0] === "playlists") {
			if (p[2] === "items") return method === "DELETE" ? "remove songs from a playlist" : "add songs to a playlist";
			return method === "DELETE" ? "delete a playlist" : "change a playlist";
		}
		if (p[0] === "users" && p[2] === "favorites") return method === "DELETE" ? "remove songs, albums or artists from your favourites" : "add to your favourites";
		if (p[0] === "users" && p[2] === "playlists") return "create or change a playlist";
		return "change your account";
	};
	L.allowAccountWrite = (plugin, method, url) => {
		if (!plugin) return Promise.resolve(false);
		const state = callOp("account_write.state", { plugin });
		if (state === "allowed") return Promise.resolve(true);
		if (state === "denied") return Promise.resolve(false);
		let ask = writeAsks.get(plugin);
		if (!ask) {
			ask = L.askUser({
				title: "Change your TIDAL account?",
				message: `${plugin} wants to ${describeWrite(method, url)}.`,
				detail: "Allow for a minute covers what it does next, Always allow is kept until you take it back on the Plugins page.",
				buttons: ["Deny", "Allow for a minute", "Always allow"],
				defaultId: 0,
				cancelId: 0,
			}).then(({ response }) => {
				writeAsks.delete(plugin);
				callOp("account_write.answer", { plugin, allow: response > 0, always: response === 2 });
				return response > 0;
			});
			writeAsks.set(plugin, ask);
		}
		return ask;
	};
	// Asked before a plugin's first call to TIDAL's official API as the
	// account (Allow once, Always allow or Deny, like the sign-in).
	L.allowOpenApi = (plugin) => (plugin ? L.permit({ plugin, kind: "open_api" }).then(() => true, () => false) : Promise.resolve(false));
	L.dialogAnswer = ({ id, button }) => {
		const waiter = dialogWaiters.get(id);
		dialogWaiters.delete(id);
		waiter?.(button);
	};
	// Tidalfast has no system file dialog: the plugin is told so once, and the
	// dialog counts as cancelled.
	const fileDialogWarned = new Set();
	const noFileDialog = (name) => {
		const plugin = L.pluginFromStack() ?? "";
		if (fileDialogWarned.has(plugin)) return;
		fileDialogWarned.add(plugin);
		coreTrace.warn(name, "file dialogs are not available in Tidalfast; the dialog is reported as cancelled");
	};
	L.noFileDialog = noFileDialog;
	// Electron's dialog.showOpenDialog([window,] options) / showSaveDialog:
	// the host's native dialog; the plugin's `fs` can then reach the pick.
	L.fileDialog = async (kind, a, b) => {
		const o = (b !== undefined ? b : a) ?? {};
		const r = await callOpAsync("file_dialog", { kind, title: o.title, defaultPath: o.defaultPath, filters: o.filters, properties: o.properties, content: typeof o.__content === "string" ? o.__content : undefined, readFiles: o.__readFiles === true ? true : undefined });
		return r ?? (kind === "save" ? { canceled: true, filePath: "" } : { canceled: true, filePaths: [] });
	};
	const nativeExports = {};
	const pluginNativeExports = new Map();
	const lookupNative = (fileName, caller) => {
		if (caller) {
			const own = pluginNativeExports.get(caller);
			if (own?.has(fileName)) return own.get(fileName);
		}
		if (Object.prototype.hasOwnProperty.call(nativeExports, fileName)) {
			return nativeExports[fileName];
		}
		let match;
		let count = 0;
		for (const map of pluginNativeExports.values()) {
			if (map.has(fileName)) {
				match = map.get(fileName);
				count++;
				if (count > 1) return undefined;
			}
		}
		return count === 1 ? match : undefined;
	};
	const nativeViewFor = (plugin) =>
		new Proxy(nativeExports, {
			get(target, prop, receiver) {
				if (typeof prop === "string") {
					const found = lookupNative(prop, plugin);
					if (found !== undefined) return found;
				}
				return Reflect.get(target, prop, receiver);
			},
			has(target, prop) {
				if (typeof prop === "string" && lookupNative(prop, plugin) !== undefined) return true;
				return Reflect.has(target, prop);
			},
			getOwnPropertyDescriptor(target, prop) {
				if (typeof prop === "string") {
					const found = lookupNative(prop, plugin);
					if (found !== undefined) return { configurable: true, enumerable: true, writable: false, value: found };
				}
				return Reflect.getOwnPropertyDescriptor(target, prop);
			},
			ownKeys(target) {
				const keys = new Set(Reflect.ownKeys(target));
				const own = pluginNativeExports.get(plugin);
				if (own) for (const k of own.keys()) keys.add(k);
				return [...keys];
			},
		});
	const libNative = {
		pkg: async () => ({ name: "luna", version: g.__lunaVersions.luna }),
		// TidaLuna's native FetchProgress is a class: called over IPC it
		// fails as a class called without `new` does.
		FetchProgress: async () => {
			throw new TypeError("Class constructor FetchProgress cannot be invoked without 'new'");
		},
		update: async () => {},
		relaunch: async () => {},
		needsElevation: async () => false,
		runElevatedInstall: async () => {},
		sendToRender: async (...a) => ipcEmit(...a),
		showOpenDialog: async (...a) => L.fileDialog("open", ...a),
		showSaveDialog: async (...a) => L.fileDialog("save", ...a),
		// Electron's dialog.showMessageBox([window,] options): a dialog over the app.
		showMessageBox: async (...args) => {
			const [a, b] = args;
			const o = b !== undefined ? b : a;
			const { response } = await L.askUser({ title: o?.title, message: o?.message, detail: o?.detail, buttons: o?.buttons, defaultId: o?.defaultId, cancelId: o?.cancelId });
			return { response, checkboxChecked: false };
		},
		// Electron's dialog.showErrorBox(title, content): a modal with one OK
		// button, over the app; it returns nothing and the plugin goes on.
		showErrorBox: async (...args) => {
			const [title, content] = args;
			return void L.askUser({ title: String(title ?? "Error"), message: String(content ?? ""), buttons: ["OK"] });
		},
		clipboardWriteText: async (...args) => {
			const [text] = args;
			return callOp("clipboard", { text: String(text) });
		},
		openExternal: async (...args) => {
			const [url] = args;
			return callOp("open_url", { url: String(url) });
		},
		// A track's TIDAL audio as a Node Readable. Its bytes go only to a
		// plugin the user allowed to save TIDAL audio (asked when it first
		// reads them); a stream consumed only by sinks that drop every chunk
		// is read to its end by the app instead, and asks nothing (see
		// `AudioStream` in node.js). Only an unencrypted stream; the plugin
		// never sees a stream URL.
		fetchMediaItemStream: async (...args) => {
			const [playbackInfo, opts] = args;
			const plugin = L.pluginFromStack() ?? L.running ?? null;
			const id = playbackInfo?.trackId ?? playbackInfo?.id ?? playbackInfo?.mediaItemId;
			if (id === undefined || id === null) throw new Error("fetchMediaItemStream needs a track's playback info");
			const track = { plugin, id: String(id), quality: playbackInfo?.audioQuality ?? null };
			const source = {
				open: async () => {
					await L.permit({ plugin, kind: "save_audio" });
					return await callOpAsync("audio.open", track);
				},
				drain: () => callOpAsync("audio.void", track),
			};
			return L.node.audioStream(plugin, source, opts);
		},
		// TidaLuna 1.25.0-beta native audio & offline cache APIs. Tidalfast's
		// native Rust engine streams and caches audio/API data directly; these
		// expose the full @luna/lib.native surface and settings cleanly.
		...(() => {
			let audioUserLimit;
			let offlineUserLimit;
			const audioDefaultLimit = 128 * 1024 ** 3;
			const offlineDefaultLimit = 1024 ** 3;
			const cacheBase = () => {
				try {
					return L.node?.userDataDir?.() ?? "";
				} catch {
					return "";
				}
			};
			return {
				audioCacheUrl: async () => undefined,
				audioCacheWindow: async () => {},
				audioCacheHover: async () => {},
				audioCacheWaitFilled: async () => undefined,
				audioCachePersist: async () => {},
				audioCacheStatus: async () => ({ size: undefined, held: 0, complete: false }),
				audioCacheStats: async () => ({
					path: cacheBase(),
					usage: 0,
					limit: audioUserLimit ?? audioDefaultLimit,
					userLimit: audioUserLimit,
					files: 0,
					servedBytes: 0,
					fetchedBytes: 0,
					fetching: [],
				}),
				audioCacheSetLimit: async (...args) => {
					const [bytes] = args;
					audioUserLimit = typeof bytes === "number" && bytes > 0 ? bytes : undefined;
				},
				audioCacheOpenFolder: async () => {
					const dir = cacheBase();
					if (dir) callOp("open_url", { url: dir });
					return "";
				},
				offlineCacheStats: async () => ({
					path: cacheBase(),
					usage: 0,
					limit: offlineUserLimit ?? offlineDefaultLimit,
					userLimit: offlineUserLimit,
					files: 0,
				}),
				offlineCacheSetLimit: async (...args) => {
					const [bytes] = args;
					offlineUserLimit = typeof bytes === "number" && bytes > 0 ? bytes : undefined;
				},
				offlineCacheOpenFolder: async () => {
					const dir = cacheBase();
					if (dir) callOp("open_url", { url: dir });
					return "";
				},
			};
		})(),
	};
	nativeExports["@luna/lib.native"] = libNative;
	// The native file name is the plugin's source path, which is not always
	// its package name ("@scope/name/x.native.ts", "plugins/Utils/..."); the
	// owner is the plugin asking to register it, read from the live frames
	// (or the plugin whose timer is running). Never the file name: code
	// would run, files and all, as whichever plugin the name says.
	const nativeOwner = () => {
		const caller = L.pluginFromStack() ?? L.running;
		if (caller) return caller;
		throw new Error("Native code can only be registered by a plugin's own code");
	};
	const registerNative = async (fileName, code) => {
		const plugin = nativeOwner();
		const exports = await L.node.loadNative(plugin, fileName, code, nativeViewFor(plugin));
		let own = pluginNativeExports.get(plugin);
		if (!own) pluginNativeExports.set(plugin, (own = new Map()));
		own.set(fileName, exports);
		const channel = `__LunaNative.${fileName}`;
		return channel;
	};
	g.__ipcRenderer = {
		async invoke(channel, ...args) {
			if (devLog.render) callOp("log", { plugin: null, level: "info", msg: `(IPC Render > Native) ${channel} ${channel === "__Luna.registerNative" ? String(args[0]) : devText(args)}` });
			if (channel === "__Luna.registerNative") return registerNative(args[0], args[1]);
			if (typeof channel === "string" && channel.startsWith("__LunaNative.")) {
				const fileName = channel.slice("__LunaNative.".length);
				const caller = L.pluginFromStack() ?? L.running;
				const [exportName, ...rest] = args;
				const exp = lookupNative(fileName, caller);
				if (exp === undefined) throw new Error(`Native module ${fileName} is not registered`);
				const fn = exp[exportName];
				if (typeof fn !== "function") throw new Error(`[Luna.native] (${fileName}).${exportName} is not a function`);
				return await fn(...rest);
			}
			if (L.node?.ipcMainInvoke) {
				const res = await L.node.ipcMainInvoke(channel, args);
				if (res.handled) return res.value;
			}
			coreTrace.warn("ipcRenderer.invoke", `Unsupported channel ${channel}`);
			return undefined;
		},
		send(channel, ...args) {
			if (devLog.render) callOp("log", { plugin: null, level: "info", msg: `(IPC Render > Native) ${channel} ${devText(args)}` });
			if (channel === "player.message") {
				const who = L.pluginFromStack() ?? L.running ?? null;
				const first = args[0];
				const cmd = typeof first === "string" ? first : first?.command ?? first?.type ?? first?.action;
				const rawVol =
					cmd === "media.volume"
						? typeof first === "string"
							? args[1]
							: (first?.volume ?? first?.level ?? first?.value ?? first?.payload?.volume ?? first?.payload)
						: first?.media?.volume;
				if (typeof rawVol === "number" && Number.isFinite(rawVol)) {
					if (rawVol <= 0) {
						L.setPluginHostMute?.(who ?? "__ipc__", true);
					} else {
						L.setPluginHostMute?.(who ?? "__ipc__", false);
						const pct = rawVol <= 1 ? Math.round(rawVol * 100) : Math.round(Math.min(100, rawVol));
						try {
							callOp("redux.dispatch", { type: "playbackControls/SET_VOLUME", payload: { volume: pct }, plugin: who });
						} catch {}
					}
					return;
				}
			}
			const heard = L.node?.ipcMainSend?.(channel, args);
			if (!heard) coreTrace.debug("ipcRenderer.send", channel);
		},
		on: (channel, listener) => ipcOn(channel, listener, false),
		once: (channel, listener) => ipcOn(channel, listener, true),
		off: (channel, listener) => ipcOff(channel, listener),
		removeListener: (channel, listener) => ipcOff(channel, listener),
		removeAllListeners: (channel) => ipcRemoveAll(channel),
	};

	// ---------------------------------------------------------------- unknown APIs
	// A plugin built against a newer @luna/* may read an export this shim does
	// not have yet. Instead of `undefined` (a TypeError at the first call), it
	// gets an inert stand-in and the plugin's log says what is missing, once.
	// `in` checks, Object.keys and the shim's own lookups are unchanged.
	const passThrough = new Set(["then", "default", "__esModule", "toJSON", "constructor", "prototype", "$$typeof", "displayName", "name", "length", "nodeType", "inspect", "asymmetricMatch"]);
	const warned = new Set();
	const warnMissing = (plugin, path) => {
		const key = `${plugin}|${path}`;
		if (warned.has(key)) return;
		warned.add(key);
		callOp("log", { plugin, level: "warn", msg: `${path} is not available in Tidalfast's Luna (API ${g.__lunaVersions.luna}); it does nothing here` });
	};
	const standIn = (plugin, path) =>
		new Proxy(function () {}, {
			get: (_t, k) => (typeof k !== "string" || passThrough.has(k) ? undefined : standIn(plugin, `${path}.${k}`)),
			apply: () => void warnMissing(plugin, `${path}()`),
			construct: () => (warnMissing(plugin, `new ${path}()`), {}),
		});
	L.guardModule = (name, obj) =>
		new Proxy(obj, {
			get(t, k, r) {
				if (typeof k !== "string" || k in t || passThrough.has(k)) return Reflect.get(t, k, r);
				const plugin = L.pluginFromStack();
				if (plugin === undefined) return undefined;
				warnMissing(plugin, `${name}.${k}`);
				return standIn(plugin, `${name}.${k}`);
			},
		});
	L.missingApis = () => [...warned];

	// ---------------------------------------------------------------- plugins
	const modules = {};
	const makeMuiStylesModule = () => {
		const theme = () => L.ui?.MuiTheme?.current ?? L.ui?.lunaMuiTheme;
		const createTheme = (opts = {}, ...rest) => {
			const base = theme();
			const merge = (a, b) => {
				if (!b || typeof b !== "object" || Array.isArray(b)) return b === undefined ? a : b;
				const out = a && typeof a === "object" && !Array.isArray(a) ? { ...a } : {};
				for (const [k, v] of Object.entries(b)) if (v !== undefined) out[k] = v && typeof v === "object" && !Array.isArray(v) ? merge(out[k], v) : v;
				return out;
			};
			return [opts, ...rest].reduce((acc, patch) => merge(acc, patch), base);
		};
		const styled = (Component) => () => Component;
		const useTheme = () => theme();
		const alpha = (c, v) => theme().alpha(c, v);
		const lighten = (c, k) => theme().lighten(c, k);
		const darken = (c, k) => theme().darken(c, k);
		const responsiveFontSizes = (t) => t;
		const unstable_createBreakpoints = (bp) => ({ ...theme().breakpoints, ...(bp ?? {}) });
		const createTransitions = (tr) => ({ ...theme().transitions, ...(tr ?? {}) });
		return {
			createTheme,
			createMuiTheme: createTheme,
			styled,
			useTheme,
			ThemeProvider: L.mui.ThemeProvider,
			StyledEngineProvider: L.mui.StyledEngineProvider,
			alpha,
			lighten,
			darken,
			responsiveFontSizes,
			unstable_createBreakpoints,
			createTransitions,
			default: { createTheme, styled, useTheme, ThemeProvider: L.mui.ThemeProvider, alpha, lighten, darken },
		};
	};
	const makeIconMark = (iconName) => {
		const { React } = L.react;
		const C = (props) => React.createElement(C, props);
		Object.defineProperty(C, "name", { value: iconName });
		C.__luna = "none";
		C.displayName = iconName;
		return C;
	};
	const muiIcons = {};
	const muiIconsModule = new Proxy(muiIcons, {
		get(target, key) {
			if (key in target || typeof key !== "string" || !/^[A-Z]/.test(key)) return target[key];
			return (target[key] = makeIconMark(key));
		},
	});
	const ensureShim = (spec) => {
		if (Object.prototype.hasOwnProperty.call(modules, spec)) return modules[spec];
		if (spec === "@mui/material/styles") return (modules[spec] = makeMuiStylesModule());
		if (spec.startsWith("@mui/material/")) {
			const sub = spec.slice("@mui/material/".length).split("/")[0];
			const comp = L.mui[sub];
			const mod = comp !== undefined ? { default: comp, [sub]: comp } : { default: L.mui };
			return (modules[spec] = mod);
		}
		if (spec === "@mui/icons-material") return (modules[spec] = muiIconsModule);
		if (spec.startsWith("@mui/icons-material/")) {
			const icon = spec.slice("@mui/icons-material/".length).split("/")[0];
			const comp = muiIconsModule[icon] ?? makeIconMark(icon);
			return (modules[spec] = { default: comp, [icon]: comp });
		}
		if (spec === "@luna/linux") return (modules[spec] = L.guardModule("@luna/linux", { default: {} }));
		return undefined;
	};
	g.require = (name) => {
		ensureShim(name);
		if (Object.prototype.hasOwnProperty.call(modules, name)) return modules[name];
		throw new Error(`Dynamic require called for '${name}' does not exist in core.modules!`);
	};
	g.require.cache = modules;
	g.require.main = undefined;
	class LunaPlugin {
		static plugins = {};
		static corePlugins = new Set(["@luna/lib", "@luna/lib.native", "@luna/ui", "@luna/dev", "@luna/linux"]);
		static trace = coreTrace.withSource(".LunaPlugin").trace;
		// Prefers the installed copy of a name (a store build and a dev
		// build can both be listed).
		static getByName(name) {
			const all = this.getAllByName(name);
			return all.find((p) => p.installed) ?? all[0];
		}
		static getAllByName(name) {
			return Object.values(this.plugins).filter((p) => p.name === name);
		}
		// Luna's plugin storage. Tidalfast keeps its plugin records itself;
		// this store is the plugin-visible one, as a ReactiveStore.
		static get pluginStorage() {
			return ReactiveStore.getStore("@luna/plugins");
		}
		static fetchPackage(url) {
			return fetch(`${url}.json`).then((r) => {
				if (!r.ok) throw new Error(`Failed to fetch package.json for ${url}: ${r.status} ${r.statusText}`);
				return r.json();
			});
		}
		static fetchCode(url) {
			return fetch(`${url}.mjs`).then((r) => {
				if (!r.ok) throw new Error(`Failed to fetch code for ${url}: ${r.status} ${r.statusText}`);
				return r.text();
			});
		}
		static normalizeStoreUrl(url) {
			const s = String(url ?? "");
			return s.endsWith("/store.json") ? s.slice(0, -11) : s;
		}
		static storePluginUrl(storeUrl, entry) {
			const base = String(storeUrl ?? "");
			const item = String(entry ?? "");
			return `${base}/${base === "http://127.0.0.1:3000" ? item : item.replaceAll(" ", ".")}`;
		}
		static fromStack(stack) {
			if (typeof stack !== "string") return undefined;
			const plugins = Object.values(LunaPlugin.plugins).filter((p) => !LunaPlugin.corePlugins.has(p.name) && (p.url?.length > 0 || p.name?.length > 0));
			for (const frame of stack.split("\n")) {
				const byUrl = plugins.find((p) => p.url && frame.includes(`${p.url}.mjs`));
				if (byUrl !== undefined) return byUrl;
				const m = /plugin:([^@\s:()]+)@\d+/.exec(frame);
				if (m) {
					const byName = plugins.find((p) => p.name === m[1]);
					if (byName !== undefined) return byName;
				}
			}
			return undefined;
		}
		static async reloadAll() {
			const plugins = Object.values(LunaPlugin.plugins).filter((p) => p.installed && p.enabled && !LunaPlugin.corePlugins.has(p.name));
			const failed = [];
			const dependants = [];
			for (const plugin of plugins) {
				if (plugins.some((other) => other !== plugin && other.dependants.has(plugin))) {
					dependants.push(plugin);
					continue;
				}
				try {
					await plugin.reload();
				} catch {
					failed.push(plugin);
				}
			}
			for (const plugin of failed) {
				for (const dep of dependants) {
					if (plugin.dependants.has(dep) && !failed.includes(dep)) failed.push(dep);
				}
			}
			return failed;
		}
		static async fromName(name) {
			return this.getByName(name);
		}
		// An installed plugin for that URL, or one shown but not installed
		// (installing goes through Tidalfast's Plugin Store, where the user
		// sees the plugin's permissions first).
		static async fromStorage(init) {
			const url = String(init?.url ?? "").replace(/(\.mjs|\.json|\.mjs\.map)$/, "");
			if (this.plugins[url]) return this.plugins[url];
			const pkg = init.package ?? (await this.fetchPackage(url));
			const plugin = new this(pkg.name, { enabled: false, url, package: pkg, liveReload: false, installed: false });
			return (this.plugins[url] = plugin);
		}
		// TidaLuna's Plugin Store moves plugins installed from a store that
		// moved (1.20.2-beta). Here the app does that itself, for the stores
		// TidaLuna moves, keeping each plugin's settings by name; a plugin
		// cannot point other plugins at another address, so this moves nothing.
		static async migrateBaseUrl(fromBaseUrl, toBaseUrl) {
			this.trace.warn(`migrateBaseUrl(${fromBaseUrl}, ${toBaseUrl}): plugins move to a moved store's new address in Tidalfast's Plugin Store, not by a plugin; nothing moved`);
		}
		static async loadStoredPlugins() {
			return Object.values(this.plugins).filter((p) => p.installed);
		}
		static async dumpStorage(stripCode = true) {
			const out = {};
			for (const p of Object.values(this.plugins)) {
				if (!p.installed) continue;
				const store = structuredClone({ ...p.store, package: p.store.package ?? undefined });
				if (stripCode) delete store.package?.code;
				out[p.name] = store;
			}
			return out;
		}
		constructor(name, store) {
			this.name = name;
			this.store = store;
			this.trace = LunaPlugin.trace.withSource(`[${name}]`).trace;
			this._reloadTimeout = undefined;
			this.loading = new Signal(false);
			this.fetching = new Signal(false);
			this.loadError = new Signal(undefined);
			this.pendingUpdate = new Signal(undefined);
			this._liveReload = new Signal(store.liveReload, (on) => {
				(this.store.liveReload = on) ? this.startReloadLoop() : this.stopReloadLoop();
			});
			this.onSetLiveReload = this._liveReload.onValue.bind(this._liveReload);
			this._enabled = new Signal(store.enabled, (on) => {
				if (this.loadError._ === undefined) this.store.enabled = on;
			});
			this.onSetEnabled = this._enabled.onValue.bind(this._enabled);
			this.dependants = new Set();
			this._unloads = new Set();
			this.loadSemaphore = new Semaphore(1);
		}
		// Live reload is the app's (the Plugins page's switch): the published
		// build is checked about once a second and reinstalled when it changed.
		startReloadLoop() {
			if (this._reloadTimeout || !this.installed) return;
			this._reloadTimeout = L.internalTimeout(() => {}, 0);
			callOp("plugin.control", { name: this.name, action: "live_reload", on: true });
		}
		stopReloadLoop() {
			if (!this._reloadTimeout) return;
			clearTimeout(this._reloadTimeout);
			this._reloadTimeout = undefined;
			if (this.installed) callOp("plugin.control", { name: this.name, action: "live_reload", on: false });
		}
		get code() {
			return this.store.package?.code;
		}
		get isDev() {
			return /^(file:|https?:\/\/(127\.0\.0\.1|localhost|\[::1\])([:/]|$))/.test(this.url ?? "") || !/^https?:/.test(this.url ?? "");
		}
		get liveReload() {
			return this._liveReload._;
		}
		set liveReload(v) {
			this._liveReload._ = v;
		}
		// Enable, disable, reload and uninstall go to Tidalfast's plugin
		// manager, as the Plugins page's switches do. A plugin may uninstall
		// only itself.
		control(action) {
			if (!this.installed) throw new Error(`${this.name} is not installed`);
			// Who asks is read by Rust from the live frames.
			callOp("plugin.control", { name: this.name, action });
		}
		async load() {
			return this;
		}
		async enable() {
			this._enabled._ = true;
			this.store.enabled = true;
			this.control("enable");
		}
		async disable() {
			this.stopReloadLoop();
			this._enabled._ = false;
			this.store.enabled = false;
			this.loadError._ = undefined;
			this.control("disable");
		}
		async reload() {
			this.control("reload");
		}
		setLoadError(message) {
			this.loadError._ = message;
			if (this.installed && modules[this.name] !== undefined) status(this.name, "message", { error: message === undefined ? null : String(message) });
		}
		async acceptUpdate(update = this.pendingUpdate._, beforeLoad) {
			if (update?.code === undefined) return;
			this.trace.msg.log(`Updating ${this.name} ${this.package?.version ?? ""} -> ${update.version ?? ""}`);
			const release = await this.loadSemaphore.obtain();
			try {
				if (typeof beforeLoad === "function") await beforeLoad();
				this.package = update;
				if (this.pendingUpdate._?.hash === update.hash) this.pendingUpdate._ = undefined;
				if (this.enabled && this.installed) this.control("reload");
			} finally {
				release();
			}
		}
		// Asks the user (a dialog over the app that names the plugin that
		// asks, the plugin and its address); the app installs it itself when
		// they agree. Resolves once the plugin is installed and loading.
		async install() {
			if (this.installed) return this;
			const id = callOp("plugin.install", { url: this.url, name: this.name });
			if (id === null || id === undefined) return this;
			const answer = await new Promise((resolve) => dialogWaiters.set(id, resolve));
			if (answer !== 0) throw new Error(`Installing ${this.name} was not allowed`);
			if (this.installed) return this;
			await new Promise((resolve, reject) => {
				const timer = setTimeout(() => {
					this._installWait = undefined;
					reject(new Error(`${this.name} did not finish installing; see the Plugins page`));
				}, 120000);
				this._installWait = () => {
					clearTimeout(timer);
					this._installWait = undefined;
					resolve();
				};
			});
			return this;
		}
		async uninstall() {
			this.control("uninstall");
		}
		// As Luna's: runs the plugin's unloads (its dependants' first) and
		// drops its exports; it stays enabled.
		async unload() {
			await unloadPlugin({ name: this.name });
		}
		// Fetches `<url>.json` (and the code when the hash changed); true when
		// it changed.
		async fetchPackage() {
			try {
				this.fetching._ = true;
				const pkg = await LunaPlugin.fetchPackage(this.url);
				delete pkg.code;
				const changed = this.package?.hash !== pkg.hash;
				if (!changed) pkg.code = this.package?.code;
				this.package = pkg;
				this.package.code ??= `${await LunaPlugin.fetchCode(this.url)}
//# sourceURL=${this.url}.mjs`;
				return changed;
			} catch {
			} finally {
				this.fetching._ = false;
			}
			return false;
		}
		// The app loads plugins: a changed build (or `force`) is reinstalled
		// by it, as the Plugins page's reload does.
		async loadExports(force) {
			const release = await this.loadSemaphore.obtain();
			try {
				const changed = await this.fetchPackage();
				if (!force && !changed && this.exports !== undefined) return;
				this.control("reload");
			} finally {
				release();
			}
		}
		get url() {
			return this.store.url;
		}
		get package() {
			return this.store.package;
		}
		set package(pkg) {
			this.store.package = pkg;
		}
		get installed() {
			return this.store.installed !== false;
		}
		get enabled() {
			return this._enabled._;
		}
		get exports() {
			return modules[this.name];
		}
		set exports(ns) {
			if (this._unloads.size !== 0 && ns?.unloads !== undefined) {
				for (const u of this._unloads) ns.unloads.add(u);
				this._unloads.clear();
			}
			modules[this.name] = ns;
		}
		get unloads() {
			return this.exports?.unloads ?? this._unloads;
		}
		addDependant(plugin) {
			if (!(plugin instanceof LunaPlugin)) throw new Error("Cannot add dependancy to non plugin!");
			this.dependants.add(plugin);
		}
	}
	// @inrixia/helpers Semaphore (LunaPlugin's loadSemaphore).
	class Semaphore {
		avalibleSlots;
		_queue = [];
		constructor(slots) {
			this.avalibleSlots = slots;
		}
		async obtain() {
			let released = false;
			const release = () => {
				if (released) return;
				released = true;
				this.avalibleSlots++;
				this._queue.shift()?.();
			};
			if (this.avalibleSlots > 0) {
				this.avalibleSlots--;
				return release;
			}
			return new Promise((resolve) =>
				this._queue.push(() => {
					this.avalibleSlots--;
					resolve(release);
				}),
			);
		}
		async obtainFirst() {
			let released = false;
			const release = () => {
				if (released) return;
				released = true;
				this.avalibleSlots++;
				this._queue.shift()?.();
			};
			if (this.avalibleSlots > 0) {
				this.avalibleSlots--;
				return release;
			}
			return new Promise((resolve) =>
				this._queue.unshift(() => {
					this.avalibleSlots--;
					resolve(release);
				}),
			);
		}
		async with(f) {
			const release = await this.obtain();
			try {
				return await f();
			} finally {
				release();
			}
		}
		async withFirst(f) {
			const release = await this.obtainFirst();
			try {
				return await f();
			} finally {
				release();
			}
		}
	}
	// Luna's settings export format (`ExportData`, version 1): the plugin
	// settings, the plugin records and Luna's own storage.
	class SettingsTransfer {
		static get exportableStores() {
			return [ReactiveStore.getStore("@luna/pluginStorage"), LunaPlugin.pluginStorage, ReactiveStore.getStore("@luna/storage")];
		}
		static async dump(stripCode = true, featureFlags = null) {
			const stores = {};
			for (const store of this.exportableStores) stores[store.idbName] = store === LunaPlugin.pluginStorage ? await LunaPlugin.dumpStorage(stripCode) : await store.dump();
			return { version: 1, timestamp: new Date().toISOString(), stores, featureFlags };
		}
		static async restore(data) {
			for (const store of this.exportableStores) {
				const storeData = data.stores[store.idbName];
				if (!storeData) continue;
				// Plugins are installed from Tidalfast's Plugin Store and
				// Settings Transfer, where their permissions are shown.
				if (store === LunaPlugin.pluginStorage) {
					coreTrace.warn("SettingsTransfer.restore", "Plugin records are restored from Settings > Settings Transfer, not by a plugin; skipped");
					continue;
				}
				await store.clear();
				for (const [key, value] of Object.entries(storeData)) await store.set(key, value);
			}
		}
		static validate(data) {
			if (typeof data !== "object" || data === null) return false;
			if (data.version !== 1) return false;
			if (typeof data.stores !== "object" || data.stores === null) return false;
			return true;
		}
	}
	const status = (name, state, extra = {}) => callOp("plugin.status", { ...extra, name, state, plugin: name });
	const settingsRoots = {};
	// Which plugins' Settings are on screen, as TidaLuna mounts them: its
	// Plugins tab renders each enabled plugin's Settings unless they are
	// hidden (LunaPluginSettings), and leaving the tab unmounts them. So a
	// plugin's Settings component runs only while its card is shown, never
	// at load; the app says when the Plugins tab opens and closes.
	const settingsView = { open: false, hidden: new Set() };
	const settingsShown = (name) => settingsView.open && !settingsView.hidden.has(name);
	const newSettingsRoot = (name, Comp) => {
		const root = new L.SettingsRoot(name, Comp);
		root.onTree = (tree) => callOp("plugin.settings", { name, plugin: name, tree });
		return root;
	};
	// Mounts or unmounts each plugin's Settings to match the view. An
	// unmounted component's state goes with it (React's unmount): the next
	// mount starts afresh.
	const syncSettings = () => {
		for (const name of Object.keys(settingsRoots)) {
			const root = settingsRoots[name];
			if (settingsShown(name)) {
				if (!root.mounted) {
					root.mounted = true;
					renderSettings(name);
				}
			} else if (root.mounted) {
				root.unmount();
				settingsRoots[name] = newSettingsRoot(name, root.Comp);
			}
		}
	};
	const renderSettings = (name) => {
		const root = settingsRoots[name];
		if (!root?.mounted) return;
		try {
			root.render();
		} catch (err) {
			callOp("plugin.settings", { name, plugin: name, tree: { kind: "group", children: [{ kind: "text", text: `Settings failed to render: ${err?.message ?? err}` }] } });
		}
	};
	// The load each plugin is on: its module specifier ("plugin:<name>@<gen>").
	// A newer load (reload, update) replaces it; disabling or uninstalling
	// deletes it. A load that finds it changed once its import settles is
	// stale, and that instance must not run.
	let loadSeq = 0;
	const loadTokens = {};
	const pendingDiscards = {};
	const importing = {};
	// Plugin names currently checking for or downloading a batch update in Rust.
	const updatingPlugins = new Set();
	// A stale instance: its own unloads run; when nothing else owns or is
	// currently importing the plugin (`modules[name] === undefined && !importing[name]`),
	// what it left behind goes too.
	const discardStale = async (name, ns) => {
		const p = (async () => {
			const unloads = ns?.unloads instanceof Set ? ns.unloads : new Set();
			if (typeof ns?.onUnload === "function") unloads.add(ns.onUnload);
			await unloadSet(unloads).catch(L.reportError);
			if (modules[name] === undefined && !importing[name]) sweepPlugin(name);
		})();
		const prev = pendingDiscards[name];
		const chained = prev ? prev.then(() => p, () => p) : p;
		pendingDiscards[name] = chained;
		try {
			await chained;
		} finally {
			if (pendingDiscards[name] === chained) delete pendingDiscards[name];
		}
	};
	const loadPlugin = async ({ name, spec, url, pkg }) => {
		const token = ++loadSeq;
		loadTokens[name] = token;
		const current = () => loadTokens[name] === token;
		const plugin = (LunaPlugin.plugins[url] ??= new LunaPlugin(name, { enabled: true, url, package: pkg, liveReload: false, installed: true, hideSettings: false }));
		plugin.store.package = pkg;
		plugin.store.installed = true;
		plugin._enabled._ = true;
		plugin.store.enabled = true;
		plugin._installWait?.();
		plugin.loadError._ = undefined;
		try {
			await unloadPlugin({ name, quiet: true, reloading: true });
			while (pendingDiscards[name]) await pendingDiscards[name];
			if (!current()) return;
			importing[name] = token;
			let ns;
			try {
				ns = await import(spec);
			} finally {
				if (importing[name] === token) delete importing[name];
			}
			if (!current()) return void (await discardStale(name, ns));
			modules[name] = ns;
			// Luna's `unloads`: the plugin's exported set, else the plugin's own.
			const unloads = ns.unloads instanceof Set ? ns.unloads : plugin._unloads;
			if (typeof ns.onUnload === "function") unloads.add(ns.onUnload);
			if (ns.errSignal && typeof ns.errSignal.onValue === "function") {
				// Luna's Signal calls back at once with its value; a plugin
				// with no error yet says nothing.
				let first = true;
				unloads.add(
					ns.errSignal.onValue((next) => {
						plugin.loadError._ = next;
						if (first && ((first = false), next === undefined)) return;
						status(name, "message", { error: next === undefined ? null : String(next) });
					}),
				);
			}
			if (typeof ns.Settings === "function" || (ns.Settings && typeof ns.Settings === "object")) settingsRoots[name] = newSettingsRoot(name, ns.Settings);
			status(name, "loaded", { hasSettings: !!settingsRoots[name] });
			updatingPlugins.delete(name);
			// Rendered now only when its card is on screen (a reload or an
			// enable from the Plugins tab).
			syncSettings();
			loadDependants(plugin);
		} catch (err) {
			// A stale load's failure (its code was replaced meanwhile) is no
			// failure of the plugin.
			if (!current()) return;
			const msg = err?.message ?? String(err);
			plugin.loadError._ = msg;
			updatingPlugins.delete(name);
			await unloadPlugin({ name, quiet: true });
			status(name, "error", { error: msg, stack: err?.stack ?? null });
		}
	};
	// TidaLuna's `pendingDependencyOf` (1.20.7-beta): another enabled plugin
	// `dependant` uses that has not loaded yet, or is still mid-update in the
	// same batch update pass.
	const pendingDependencyOf = (plugin, dependant) => {
		for (const other of Object.values(LunaPlugin.plugins)) {
			if (other === plugin || other === dependant || !other.dependants.has(dependant)) continue;
			if (other._enabled._ && other.store.installed !== false && (modules[other.name] === undefined || updatingPlugins.has(other.name))) return other;
		}
		return undefined;
	};
	// As TidaLuna's `loadExports` once a plugin loaded: its enabled
	// dependants that are not loaded (its reload or update unloaded them)
	// load again. One that also uses another plugin still loading is left
	// to that plugin, which loads it when it is done; loading it now would
	// fail with "Cannot find module ... in luna.core.modules". A dependant
	// that is loaded stays in the set, so the next reload unloads it.
	const loadDependants = (plugin) => {
		for (const dependant of [...plugin.dependants]) {
			if (dependant === plugin || modules[dependant.name] !== undefined) continue;
			if (pendingDependencyOf(plugin, dependant) !== undefined) continue;
			plugin.dependants.delete(dependant);
			if (!dependant._enabled._ || dependant.store.installed === false) continue;
			try {
				callOp("plugin.control", { name: dependant.name, action: "reload" });
			} catch (err) {
				L.reportError(err);
			}
		}
	};
	// After a plugin exits the batch-update set without reloading (no update
	// available or fetch failed), unblock any dependant that was waiting on it.
	const flushPendingDependants = () => {
		for (const plugin of Object.values(LunaPlugin.plugins)) {
			if (modules[plugin.name] !== undefined && !updatingPlugins.has(plugin.name) && plugin.dependants.size > 0) {
				loadDependants(plugin);
			}
		}
	};
	const unloadPlugin = async ({ name, quiet, reloading }) => {
		const plugin = LunaPlugin.getByName(name);
		const ns = modules[name];
		settingsRoots[name]?.unmount();
		delete settingsRoots[name];
		for (const dep of plugin?.dependants ?? []) if (dep.name !== name && modules[dep.name]) await unloadPlugin({ name: dep.name });
		const unloads = ns?.unloads instanceof Set ? ns.unloads : plugin?._unloads;
		await unloadSet(unloads);
		unloads?.clear();
		sweepPlugin(name);
		delete modules[name];
		if (reloading) status(name, "reloading");
		else if (!quiet) status(name, "unloaded");
	};
	// Safety net: anything the plugin left behind.
	const sweepPlugin = (name) => {
		for (const type of Object.keys(interceptors)) {
			for (const cb of [...interceptors[type]]) if (cb.__lunaPlugin === name) interceptors[type].delete(cb);
			if (interceptors[type].size === 0) delete interceptors[type];
		}
		L.clearTimersOf(name);
		dropListenersOf(name);
		L.contextMenuDrop?.(name);
		L.node?.closeAll?.(name);
		L.wsCloseAll?.(name);
		L.node?.dropShortcuts?.(name);
		L.node?.dropIpcMain?.(name);
		pluginNativeExports.delete(name);
		L.media?.sweepPlugin?.(name);
		L.sweepWorkers?.(name);
		L.sweepBlobs?.(name);
		L.sweepObserve?.(name);
		L.sweepImageOverrides?.(name);
		L.clearTidalFetches?.(name);
		L.domFlagReset(name);
		L.dom?.flushNow?.();
		let droppedTracks = false;
		for (const [id, rec] of [...pluginMediaItems.entries()]) {
			if (rec.plugin !== name) continue;
			pluginMediaItems.delete(id);
			if (!hostMediaItems.has(id)) {
				delete content.mediaItems[id];
				droppedTracks = true;
			}
		}
		if (droppedTracks) invalidate();
	};
	const themeTags = {};
	g.__luna_host = (kind, json) => {
		const arg = json ? JSON.parse(json) : {};
		switch (kind) {
			case "load":
				return void loadPlugin(arg);
			case "updating_plugins": {
				const next = new Set(Array.isArray(arg?.names) ? arg.names : []);
				let released = false;
				for (const prev of updatingPlugins) {
					if (!next.has(prev)) released = true;
				}
				updatingPlugins.clear();
				for (const n of next) updatingPlugins.add(n);
				if (released) flushPendingDependants();
				return;
			}
			case "deliver_to_plugin": {
				const target = arg?.plugin;
				if (!target || modules[target] === undefined) return;
				invalidate();
				for (const act of arg?.actions ?? []) {
					if (act && typeof act.type === "string") {
						runInterceptors(act.type, act.payload, undefined, target);
					}
				}
				return;
			}
			case "clear_tidal_fetches":
				return void L.clearTidalFetches?.(arg.plugin);
			case "resolve_local_playback": {
				const reqId = Number(arg?.id);
				const trackId = String(arg?.trackId ?? "");
				const done = (ok, data) => callOp("local_playback.reply", { id: reqId, ok, data });
				if (!trackId || g.fetch === L.nativeFetch) {
					done(false, "no plugin intercepted playbackinfo for this track");
					return;
				}
				const probeUrl = `https://desktop.tidal.com/v1/tracks/${encodeURIComponent(trackId)}/playbackinfo?audioquality=HIGH&playbackmode=STREAM&assetpresentation=FULL`;
				const probes = (L.localPlaybackProbes ??= new Set());
				probes.add(probeUrl);
				Promise.resolve()
					.then(() => g.fetch(probeUrl, { headers: { "x-tidal-streamingsessionid": "tidalfast-local" } }))
					.then(async (res) => {
						if (!res || !res.ok) throw new Error(`HTTP ${res?.status ?? 0}`);
						const body = await res.json();
						done(true, body);
					})
					.catch((err) => done(false, String(err?.message ?? err)))
					.finally(() => probes.delete(probeUrl));
				return;
			}
			case "unload":
				// A load still in flight is cancelled with it.
				delete loadTokens[arg.name];
				// The app unloads a plugin it disabled or uninstalled.
				for (const p of LunaPlugin.getAllByName(arg.name)) {
					p._enabled._ = false;
					p.store.enabled = false;
				}
				return void unloadPlugin(arg).catch(L.reportError);
			case "forget_storage": {
				// A removed plugin's settings and stores are deleted on disk:
				// the objects opened from them (and a save waiting to run)
				// must not bring them back.
				for (const [name, keys] of [["@luna/pluginStorage", arg.settings ?? []], ...(arg.stores ?? []).map((s) => [s, null])]) {
					const store = ReactiveStore.Storages[name];
					if (!store) continue;
					for (const key of keys ?? Object.keys(store.reactiveCache)) {
						delete store.reactiveCache[key];
						if (store.saveTimers[key]) {
							clearTimeout(store.saveTimers[key]);
							delete store.saveTimers[key];
						}
					}
				}
				if (Array.isArray(arg.local) && arg.local.length) L.forgetLocalStorage?.(arg.local);
				return;
			}
			case "render_settings":
				return void renderSettings(arg.name);
			case "settings_view":
				settingsView.open = !!arg.open;
				settingsView.hidden = new Set(arg.hidden ?? []);
				return void syncSettings();
			case "settings_input": {
				const root = settingsRoots[arg.name];
				if (!root) {
					if (L.customTabInput?.(arg.name, arg.id, arg.value)) return;
					throw new Error(`${arg.name} has no settings`);
				}
				// The card closed before the input arrived.
				if (!root.mounted) return;
				const r = root.input(arg.id, arg.value);
				if (r instanceof Promise) r.catch(L.reportError).finally(() => root.invalidate());
				root.invalidate();
				return;
			}
			case "theme": {
				// Luna's ThemesTab: one <style> per theme in the document.
				if (arg.clear_all) {
					for (const el of [...document.querySelectorAll("style[data-luna-theme]")]) el.remove();
					for (const k of Object.keys(themeTags)) {
						themeTags[k]?.remove?.();
						delete themeTags[k];
					}
					L.dom?.bumpDomGen?.();
					L.dom?.cssChanged?.();
					L.dom?.flushNow?.();
					return;
				}
				let el = themeTags[arg.url];
				if (arg.css === null || arg.css === undefined || String(arg.css).trim() === "") {
					el?.remove();
					delete themeTags[arg.url];
					for (const tag of [...document.querySelectorAll("style[data-luna-theme]")]) {
						if (tag.getAttribute("data-luna-theme") === String(arg.url ?? "")) tag.remove();
					}
					L.dom?.bumpDomGen?.();
					L.dom?.cssChanged?.();
					L.dom?.flushNow?.();
					return;
				}
				if (!el) {
					el = themeTags[arg.url] = document.createElement("style");
					el.setAttribute("data-luna-theme", String(arg.url));
				}
				el.innerHTML = String(arg.css);
				if (!el.isConnected) document.head.appendChild(el);
				return;
			}
			case "dev_log": {
				devLog.native = !!arg.native;
				devLog.render = !!arg.render;
				devLog.redux = null;
				if (typeof arg.redux === "string")
					try {
						devLog.redux = new RegExp(arg.redux || ".*");
					} catch (err) {
						callOp("log", { plugin: null, level: "error", msg: `Failed to start redux event logging: ${err?.message ?? err}` });
					}
				return;
			}
			case "visibility":
				L.node?.windowStateEvent?.(arg);
				return void L.dom.setHidden(arg.hidden);
			case "editor":
				return void L.node.editorEvent(arg);
			case "page":
				return void L.node.pageEvent(arg);
			case "screen":
				return void L.node.screenChanged?.();
			case "focus":
				L.node?.windowStateEvent?.(arg);
				L.setTimersFocused(arg.focused);
				return void L.dom.setFocused(arg.focused);
			case "context_menu":
				return void L.contextMenuOpen(arg);
			case "context_click":
				return void L.contextMenuClick(arg);
			case "dialog":
				return void L.dialogAnswer(arg);
			case "shortcut":
				return void L.node.globalShortcutFired(arg);
			default:
				throw new Error(`Unknown host call ${kind}`);
		}
	};

	// ---------------------------------------------------------------- cspReports & requestCache (TidaLuna 1.25.0-beta)
	const cspTrace = coreTrace.withSource(".CSP").trace;
	const cspReports = new Map();
	const cspReportsDropped = { count: 0 };
	const MAX_CSP_REPORTS = 500;
	const cspOriginOf = (uri) => {
		try {
			const u = new URL(uri);
			return u.origin !== "null" ? u.origin : u.protocol.slice(0, -1);
		} catch {
			return uri || "unknown";
		}
	};
	L.onCspViolation = (event) => {
		if (event?.disposition !== "report") return;
		const blocked = cspOriginOf(event.blockedURI);
		const sourceFile = cspOriginOf(event.sourceFile);
		const key = `${event.effectiveDirective} ${blocked} ${sourceFile}`;
		const existing = cspReports.get(key);
		if (existing !== undefined) {
			existing.count++;
			return;
		}
		if (cspReports.size >= MAX_CSP_REPORTS) {
			if (cspReportsDropped.count++ === 0) cspTrace.warn(`CSP report-only: over ${MAX_CSP_REPORTS} distinct reports, not logging more`);
			return;
		}
		cspReports.set(key, { directive: event.effectiveDirective, blocked, sourceFile, count: 1 });
		cspTrace.log(`CSP report-only: ${event.effectiveDirective} ${blocked} (from ${sourceFile})`);
	};

	const rcApiHosts = new Set(["api.tidal.com", "desktop.tidal.com"]);
	const rcPathOf = (url) => `${rcApiHosts.has(url.hostname) && /^\/v[12]\//.test(url.pathname) ? "tidal-v1" : url.host}${url.pathname}`;
	const rcKeyOf = (url) => {
		const search = new URLSearchParams(url.search);
		search.sort();
		return `${rcPathOf(url)}?${search}`;
	};
	// Permission-gated endpoints (OpenAPI, stream/playbackinfo, or explicit
	// Authorization headers) isolate cache entries per plugin so one plugin can
	// never read an answer gated on another plugin's permission.
	const rcScopedKey = (url, owner, headers) => {
		const base = rcKeyOf(url);
		const gated =
			url.hostname === "openapi.tidal.com" ||
			/(?:playbackinfo|urlpostpaywall|streamurl|offlineurl)/i.test(url.pathname) ||
			(headers && (typeof headers.has === "function" ? headers.has("authorization") : Object.keys(headers).some((k) => k.toLowerCase() === "authorization")));
		return gated && owner ? `${owner}\0${base}` : base;
	};
	const rcRules = new Set();
	const rcEntries = new Map();
	const rcPending = new Map();
	const rcChangeListeners = new Set();
	const rcFetching = new Set();
	const RC_REVALIDATE_MS = 60_000;
	const RC_MAX_ENTRIES = 10_000;
	const rcStats = { served: 0, fetched: 0 };
	const rcMaxAgeOf = (href) => {
		let maxAge = Infinity;
		for (const rule of rcRules) if (rule.maxAgeMs !== undefined && rule.pattern.test(href)) maxAge = Math.min(maxAge, rule.maxAgeMs);
		return maxAge;
	};
	const rcParse = (raw) => {
		if (raw.status >= 200 && raw.status < 300) return JSON.parse(raw.body);
		if (!raw.headers.has("x-luna-offline-miss") && (raw.status === 403 || raw.status === 404)) return undefined;
		throw new Error(`${raw.status} ${raw.statusText}`);
	};
	const rcDrop = (key, entry) => rcEntries.get(key) === entry && rcEntries.delete(key);
	const rcValueOf = (key, entry) => {
		if (entry.value === undefined) {
			entry.value = entry.raw.then(rcParse);
			entry.value.catch(() => rcDrop(key, entry));
		}
		return entry.value;
	};
	const rcStore = (url, key, value, raw, owner) => {
		const entry = { value, raw, time: Date.now() };
		(raw ?? value).catch(() => rcDrop(key, entry));
		rcEntries.delete(key);
		rcEntries.set(key, entry);
		if (rcEntries.size > RC_MAX_ENTRIES) rcEntries.delete(rcEntries.keys().next().value);
		const aliasRules = [];
		for (const rule of rcRules) if (rule.extraUrls !== undefined && rule.pattern.test(url.href)) aliasRules.push(rule);
		if (aliasRules.length === 0) return entry;
		const resolving = rcValueOf(key, entry);
		rcPending.set(resolving, rcPathOf(url));
		resolving
			.then(
				(resolved) => {
					for (const rule of aliasRules) {
						for (const extra of rule.extraUrls(url, resolved)) {
							const extraUrl = new URL(extra);
							const extraKey = rcScopedKey(extraUrl, owner);
							if (!rcEntries.has(extraKey)) rcEntries.set(extraKey, entry);
						}
					}
				},
				() => {},
			)
			.finally(() => rcPending.delete(resolving));
		return entry;
	};
	const rcReadRaw = async (res) => {
		const clone = res.clone();
		return { status: res.status, statusText: res.statusText, headers: res.headers, etag: res.headers.get("etag"), body: await clone.text() };
	};
	const rcSortedKeys = (_, v) => {
		if (v === null || typeof v !== "object" || Array.isArray(v)) return v;
		const out = {};
		for (const k of Object.keys(v).sort()) out[k] = v[k];
		return out;
	};
	const rcSameJson = (a, b) => {
		try {
			return JSON.stringify(JSON.parse(a), rcSortedKeys) === JSON.stringify(JSON.parse(b), rcSortedKeys);
		} catch {
			return false;
		}
	};
	const rcSameResponse = (a, b) => a.status === b.status && ((a.etag !== null && a.etag === b.etag) || a.body === b.body || rcSameJson(a.body, b.body));
	const rcIdLike = /^(?=.*\d)[\w-]{3,}$/;
	const rcInvalidate = (url) => {
		const ids = [];
		for (const part of url.pathname.split("/")) if (rcIdLike.test(part)) ids.push(part);
		for (const value of url.searchParams.values()) for (const part of value.split(",")) if (rcIdLike.test(part)) ids.push(part);
		if (ids.length === 0) return;
		for (const key of [...rcEntries.keys()]) {
			for (const id of ids) {
				if (!key.includes(id)) continue;
				rcEntries.delete(key);
				break;
			}
		}
	};
	const requestCache = {
		register(unloads, rule) {
			rcRules.add(rule);
			unloads?.add(() => rcRules.delete(rule));
		},
		onChange(unloads, listener) {
			rcChangeListeners.add(listener);
			unloads?.add(() => rcChangeListeners.delete(listener));
		},
		clear() {
			rcEntries.clear();
		},
		stats() {
			return { entries: rcEntries.size, ...rcStats };
		},
		get(url, fetcher) {
			const owner = L.pluginFromStack() ?? L.running ?? null;
			const parsed = new URL(url);
			const key = rcScopedKey(parsed, owner);
			const entry = rcEntries.get(key);
			if (entry !== undefined && Date.now() - entry.time <= rcMaxAgeOf(parsed.href)) {
				return rcValueOf(key, entry).catch(() => requestCache.get(url, fetcher));
			}
			const path = rcPathOf(parsed);
			const samePath = [];
			rcPending.forEach((pendingPath, val) => pendingPath === path && samePath.push(val));
			if (samePath.length !== 0) return Promise.allSettled(samePath).then(() => requestCache.get(url, fetcher));
			const value = Promise.resolve()
				.then(() => (rcFetching.add(key), fetcher()))
				.finally(() => rcFetching.delete(key));
			return rcStore(parsed, key, value, undefined, owner).value;
		},
	};
	L.setFetchHook?.((explicitOwner, input, init, rawFetch) => {
		if (rcRules.size === 0) return rawFetch(input, init);
		try {
			const url = new URL(input instanceof Request ? input.url : String(input), g.location?.href ?? "https://desktop.tidal.com/");
			const method = String(init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
			if (method !== "GET") {
				if (url.hostname !== "tidal.com" && !url.hostname.endsWith(".tidal.com")) return rawFetch(input, init);
				rcInvalidate(url);
				const res = rawFetch(input, init);
				res.finally(() => rcInvalidate(url)).catch(() => {});
				return res;
			}
			const href = url.href;
			let matched = false;
			let swr = false;
			let responder;
			for (const rule of rcRules) {
				if (!rule.pattern.test(href)) continue;
				matched = true;
				if (rule.swr) swr = true;
				if (rule.respond !== undefined) responder = rule;
			}
			if (!matched) return rawFetch(input, init);
			const owner = explicitOwner ?? L.pluginFromStack() ?? L.running ?? null;
			const reqHeaders = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
			const key = rcScopedKey(url, owner, reqHeaders);
			const fill = () => {
				rcStats.fetched++;
				const res = rawFetch(input, init);
				try {
					rcStore(url, key, undefined, res.then(rcReadRaw), owner);
				} catch {}
				return res;
			};
			if (responder !== undefined && !rcFetching.has(key)) {
				const entry = rcEntries.get(key);
				if (entry === undefined || Date.now() - entry.time > rcMaxAgeOf(href)) return fill();
				return rcValueOf(key, entry).then(
					(value) => {
						if (value === undefined) return fill();
						rcStats.served++;
						const res = new Response(JSON.stringify(responder.respond(value, reqHeaders)), { headers: { "content-type": "application/json" } });
						Object.defineProperty(res, "url", { value: href });
						return res;
					},
					() => fill(),
				);
			}
			if (swr) {
				const cacheMode = init?.cache ?? (input instanceof Request ? input.cache : "default");
				if (cacheMode !== "no-store" && cacheMode !== "no-cache" && cacheMode !== "reload") {
					const entry = rcEntries.get(key);
					if (entry?.raw !== undefined && Date.now() - entry.time <= rcMaxAgeOf(href)) {
						if (Date.now() - entry.time > RC_REVALIDATE_MS && !entry.revalidating) {
							entry.revalidating = true;
							const req = new Request(input, { ...init, signal: null });
							rawFetch(req)
								.then(rcReadRaw)
								.then(async (raw) => {
									if (rcEntries.get(key) !== entry || raw.headers.has("x-luna-offline-miss")) return;
									const old = await entry.raw;
									if (raw.status === 304 || rcSameResponse(old, raw)) return void (entry.time = Date.now());
									if (raw.status !== 200) return void rcEntries.delete(key);
									rcStore(url, key, undefined, Promise.resolve(raw), owner);
									for (const listener of rcChangeListeners) listener(href);
								})
								.catch(() => rcDrop(key, entry))
								.finally(() => delete entry.revalidating);
						}
						rcEntries.delete(key);
						rcEntries.set(key, entry);
						return entry.raw.then((raw) => {
							if (raw.status !== 200) return fill();
							rcStats.served++;
							const res = new Response(raw.body, { status: raw.status, statusText: raw.statusText, headers: raw.headers });
							Object.defineProperty(res, "url", { value: href });
							return res;
						}, fill);
					}
				}
				return fill();
			}
			return rcEntries.has(key) ? rawFetch(input, init) : fill();
		} catch {
			return rawFetch(input, init);
		}
	});

	const core = {
		modules,
		LunaPlugin,
		ReactiveStore,
		Tracer,
		Messager,
		Signal,
		cspReports,
		cspReportsDropped,
		requestCache,
		ftch: {
			json: (...a) =>
				fetch(...a).then((r) => {
					if (!r.ok) throw new Error(`Status code is ${r.status}`);
					return r.json();
				}),
			text: (...a) =>
				fetch(...a).then((r) => {
					if (!r.ok) throw new Error(`Status code is ${r.status}`);
					return r.text();
				}),
		},
		unloadSet,
		findModuleByProperty,
		findModuleProperty,
		recursiveSearch,
		reduxStore,
		buildActions,
		interceptors,
		tidalModules,
		SettingsTransfer,
	};
	core.__ensureShim = ensureShim;
	core.default = core;
	modules["@luna/core"] = L.guardModule("@luna/core", core);
	// @luna/dev, TidaLuna's developer tools: the IPC and redux logs (the
	// same switches as the Plugins page's developer options, written to the
	// plugin log). Native debugging needs Electron's inspector, which there
	// is none of: it fails as a missing IPC handler does.
	const devTrace = Tracer("[@luna/dev]");
	const devStorage = {
		get logIPCFromNative() {
			return devLog.native;
		},
		set logIPCFromNative(v) {
			devLog.native = !!v;
		},
		get logIPCFromRender() {
			return devLog.render;
		},
		set logIPCFromRender(v) {
			devLog.render = !!v;
		},
		get logReduxEvents() {
			return devLog.redux !== null;
		},
		set logReduxEvents(v) {
			devLog.redux = v ? new RegExp(devLogRegex || ".*") : null;
		},
		get logInterceptsRegex() {
			return devLogRegex;
		},
		set logInterceptsRegex(v) {
			devLogRegex = String(v ?? "");
			if (devLog.redux !== null) devLog.redux = new RegExp(devLogRegex || ".*");
		},
	};
	let devLogRegex = ".*";
	const devModule = {
		Settings: () => {
			const { createElement: h, useState } = L.react.React;
			const [, redraw] = useState(0);
			const ui = modules["@luna/ui"];
			const sw = (title, key) => h(ui.LunaSwitchSetting, { title, checked: devStorage[key], onChange: (_, checked) => ((devStorage[key] = checked), redraw((n) => n + 1)) });
			return h(ui.LunaSettings, null, sw("Log IPC from native", "logIPCFromNative"), sw("Log IPC from render", "logIPCFromRender"), sw("Log redux events", "logReduxEvents"), h(ui.LunaTextSetting, { title: "Redux events to log (regex)", value: devStorage.logInterceptsRegex, onChange: (e) => ((devStorage.logInterceptsRegex = e.target.value), redraw((n) => n + 1)) }));
		},
		errSignal: devTrace.errSignal,
		trace: devTrace.trace,
		storage: devStorage,
		unloads: new Set(),
		getNativeIPCEvents: async () => Object.fromEntries([...ipcListeners.keys()].map((ch) => [ch, ch])),
		getRenderIPCEvents: async () => Object.fromEntries([...ipcListeners.keys()].map((ch) => [ch, ch])),
		startNativeDebugging: async () => {
			throw new Error("Error invoking remote method 'startNativeDebugging': no native inspector in Tidalfast");
		},
		startNativeIPCLog: async () => void (devLog.native = true),
		stopNativeIPCLog: () => void (devLog.native = false),
		startRenderIpcLog: async () => void (devLog.render = true),
		stopRenderIpcLog: async () => void (devLog.render = false),
	};
	modules["@luna/dev"] = L.guardModule("@luna/dev", devModule);

	L.core = core;
	L.Signal = Signal;
	L.Tracer = Tracer;
	L.unloadSet = unloadSet;
	L.Semaphore = Semaphore;
	L.initUi?.();
	modules["oby"] = oby;
	modules["react"] = L.react.React;
	modules["react/jsx-runtime"] = L.react.jsxRuntime;
	modules["react/jsx-dev-runtime"] = L.react.jsxRuntime;
	modules["react-dom"] = L.react.reactDom;
	modules["react-dom/client"] = L.react.reactDomClient;
	modules["@luna/ui"] = L.guardModule("@luna/ui", L.ui);
	modules["@mui/material"] = L.mui;
	modules["@mui/material/styles"] = makeMuiStylesModule();
	modules["@mui/icons-material"] = muiIconsModule;
	modules["@luna/linux"] = L.guardModule("@luna/linux", { default: {} });
	modules["@luna/lib.native"] = L.guardModule("@luna/lib.native", libNative);
	g.luna = { core, modules };
	// What `.native` code finds on `globalThis.luna` in Luna's main process.
	Object.defineProperty(g.luna, "tidalWindow", { get: () => L.node?.tidalWindow, enumerable: false });
	for (const k of ["lib", "ui", "native", "dev"]) {
		const name = k === "native" ? "@luna/lib.native" : `@luna/${k}`;
		Object.defineProperty(g.luna, k, { get: () => modules[name], enumerable: true });
	}
})();
