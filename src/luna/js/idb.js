// IndexedDB over the plugin stores' files (`storage/<store>.json`: atomic
// writes, 16 MB a store). A database's stores are files of their own; the
// other way in is `ReactiveStore.idbStore`, idb-keyval's handle on the file
// that `ReactiveStore.get/set` use.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { callOp, handlers } = L;
	const { DOMException, Event, EventTarget } = g;
	const bad = (name, msg) => new DOMException(msg, name);
	const show = (C) => {
		Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
		Object.defineProperty(g, C.name, { value: C, writable: true, configurable: true });
	};
	// Only this file makes these.
	const MAKE = Symbol();
	const made = (token) => {
		if (token !== MAKE) throw new TypeError("Illegal constructor");
	};

	// ---------------------------------------------------------------- values
	// A value that is not plain JSON (undefined, null, NaN, Date, Map, Set,
	// typed arrays, circular references, ...) is kept as a clone tree.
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
	const cloned = (v) => ({ [CLONE_TAG]: L.clone.toTree(g.structuredClone(v)) });
	const storeValue = (v) => (isPlain(v) ? JSON.parse(JSON.stringify(v)) : cloned(v));
	const loadValue = (v) => (v !== null && typeof v === "object" && !Array.isArray(v) && CLONE_TAG in v && Object.keys(v).length === 1 ? L.clone.fromTree(v[CLONE_TAG]) : (v ?? undefined));

	// The same for settings, which stay JSON a person can read wherever JSON
	// gives them back: a `null` is fine in there, a property that is
	// undefined or a function is left out.
	const jsonKeeps = (v, depth = 0) => {
		if (typeof v === "number") return Number.isFinite(v);
		if (typeof v === "bigint") return false;
		if (v === null || typeof v !== "object") return true;
		if (depth > 64 || typeof v.toJSON === "function") return false;
		if (Array.isArray(v)) {
			for (const x of v) if (x === undefined || !jsonKeeps(x, depth + 1)) return false;
			return true;
		}
		if (Object.prototype.toString.call(v) !== "[object Object]") return false;
		for (const k of Object.keys(v)) if (k === CLONE_TAG || !jsonKeeps(v[k], depth + 1)) return false;
		return true;
	};
	const settingsValue = (v) => {
		if (jsonKeeps(v)) return v;
		try {
			return cloned(v);
		} catch {
			// With something in it that no store takes: what JSON makes of it.
			return v;
		}
	};

	// ---------------------------------------------------------------- keys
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
		const ra = keyRank(a);
		const rb = keyRank(b);
		if (ra !== rb) return ra < rb ? -1 : 1;
		switch (ra) {
			case 0:
			case 2:
				return a < b ? -1 : a > b ? 1 : 0;
			case 1:
				return Math.sign(a.getTime() - b.getTime());
		}
		const [x, y] = ra === 3 ? [toBytes(a), toBytes(b)] : [a, b];
		for (let i = 0; i < Math.min(x.length, y.length); i++) {
			const c = ra === 3 ? Math.sign(x[i] - y[i]) : compareKeys(x[i], y[i]);
			if (c !== 0) return c;
		}
		return Math.sign(x.length - y.length);
	};
	const checked = (k) => {
		if (!validKey(k)) throw bad("DataError", "The parameter is not a valid key.");
		return k;
	};
	// A key as the name it has in the file: strings stay as they are.
	const encodeKey = (k) => {
		checked(k);
		if (typeof k === "string") return k.startsWith("\u0000") ? `\u0000s${k}` : k;
		if (typeof k === "number") return `\u0000n${Object.is(k, -0) ? "-0" : String(k)}`;
		if (k instanceof Date) return `\u0000d${k.getTime()}`;
		if (Array.isArray(k)) return `\u0000a${JSON.stringify(k.map(encodeKey))}`;
		return `\u0000b${L.b64enc(toBytes(k))}`;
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
			default:
				return L.b64decRaw(rest);
		}
	};
	// A key range: a bare key is the range of just itself; { lower, upper,
	// lowerOpen, upperOpen } (what IDBKeyRange carries) bounds one.
	const isRange = (r) => r !== null && typeof r === "object" && ("lower" in r || "upper" in r) && !Array.isArray(r) && !(r instanceof Date) && !ArrayBuffer.isView(r) && !(r instanceof ArrayBuffer);
	const toRange = (q, needed) => {
		if (q === undefined || q === null) {
			if (needed) throw bad("DataError", "No key or key range specified.");
			return {};
		}
		return isRange(q) ? q : { lower: checked(q), upper: q, only: true };
	};
	const inRange = (range, key) => {
		const low = range.lower === undefined ? 1 : compareKeys(key, range.lower);
		const high = range.upper === undefined ? -1 : compareKeys(key, range.upper);
		return (low > 0 || (low === 0 && !range.lowerOpen)) && (high < 0 || (high === 0 && !range.upperOpen));
	};
	const BAD_PATH_PARTS = new Set(["__proto__", "constructor", "prototype"]);
	const isPath = (path) => {
		if (Array.isArray(path)) return path.length > 0 && path.every((p) => !Array.isArray(p) && isPath(p));
		if (typeof path !== "string") return false;
		if (!/^$|^[\p{L}_$][\p{L}\p{N}_$]*(\.[\p{L}_$][\p{L}\p{N}_$]*)*$/u.test(path)) return false;
		return path === "" || !path.split(".").some((seg) => BAD_PATH_PARTS.has(seg));
	};
	const atPath = (value, path) => {
		if (Array.isArray(path)) {
			const all = path.map((p) => atPath(value, p));
			return all.includes(undefined) ? undefined : all;
		}
		if (path === "") return value;
		return path.split(".").reduce((o, k) => (o === undefined || o === null || BAD_PATH_PARTS.has(k) ? undefined : o[k]), value);
	};
	const canInjectKey = (value, keyPath) => {
		if (value === null || typeof value !== "object") return false;
		const parts = keyPath.split(".");
		const last = parts.pop();
		if (BAD_PATH_PARTS.has(last) || parts.some((k) => BAD_PATH_PARTS.has(k))) return false;
		let cur = value;
		for (const seg of parts) {
			if (!Object.hasOwn(cur, seg)) return true;
			cur = cur[seg];
			if (cur === null || typeof cur !== "object") return false;
		}
		return true;
	};
	const injectKey = (target, keyPath, key, fail) => {
		const parts = keyPath.split(".");
		const last = parts.pop();
		if (BAD_PATH_PARTS.has(last) || parts.some((k) => BAD_PATH_PARTS.has(k))) {
			throw fail("A generated key could not be inserted into the value.");
		}
		let cur = target;
		for (const seg of parts) {
			if (cur === null || typeof cur !== "object") {
				throw fail("A generated key could not be inserted into the value.");
			}
			if (!Object.hasOwn(cur, seg)) {
				try {
					Object.defineProperty(cur, seg, { value: {}, writable: true, enumerable: true, configurable: true });
				} catch {
					throw fail("A generated key could not be inserted into the value.");
				}
			}
			cur = cur[seg];
		}
		if (cur === null || typeof cur !== "object") {
			throw fail("A generated key could not be inserted into the value.");
		}
		try {
			Object.defineProperty(cur, last, { value: key, writable: true, enumerable: true, configurable: true });
		} catch {
			throw fail("A generated key could not be inserted into the value.");
		}
	};

	// ---------------------------------------------------------------- tables
	// The first of the sorted `rows` ([key, primary key]) that is not before
	// (`after`: that is behind) `key`, or `key` and `primary`.
	const bound = (rows, key, primary, after) => {
		let [from, to] = [0, rows.length];
		while (from < to) {
			const mid = (from + to) >> 1;
			const c = compareKeys(rows[mid][0], key) || (primary === undefined ? 0 : compareKeys(rows[mid][1], primary));
			if (c < 0 || (after && c === 0)) from = mid + 1;
			else to = mid;
		}
		return from;
	};
	const byRow = (a, b) => compareKeys(a[0], b[0]) || compareKeys(a[1], b[1]);
	// One store's file, and its keys and indexes in their order. `version`
	// moves with each change.
	class Table {
		constructor(file, def) {
			this.file = file;
			this.def = def;
			this.version = 0;
			this.rows = null;
			this.indexRows = new Map();
		}
		raw(name) {
			return callOp("storage.get", { store: this.file, key: name }) ?? undefined;
		}
		read(key) {
			return loadValue(this.raw(encodeKey(key)));
		}
		all() {
			return (this.rows ??= (callOp("storage.keys", { store: this.file }) ?? [])
				.map(decodeKey)
				.map((k) => [k, k])
				.sort(byRow));
		}
		keysIn(index, value) {
			const k = atPath(value, index.keyPath);
			if (index.multiEntry && Array.isArray(k)) return k.filter((x, i) => validKey(x) && k.findIndex((y) => validKey(y) && compareKeys(x, y) === 0) === i);
			return k !== undefined && validKey(k) ? [k] : [];
		}
		index(name) {
			let rows = this.indexRows.get(name);
			if (rows === undefined) {
				const index = this.def.indexes[name];
				rows = this.all().flatMap(([key]) => this.keysIn(index, this.read(key)).map((k) => [k, key]));
				this.indexRows.set(name, rows.sort(byRow));
			}
			return rows;
		}
		// `raw` undefined: the record goes.
		write(name, raw, before = this.raw(name)) {
			try {
				if (raw === undefined) callOp("storage.del", { store: this.file, key: name });
				else callOp("storage.set", { store: this.file, key: name, value: raw });
			} catch (e) {
				throw /^QuotaExceededError/.test(String(e?.message)) ? bad("QuotaExceededError", String(e.message)) : e;
			}
			this.version++;
			const key = decodeKey(name);
			const change = (rows, k, add) => {
				const i = bound(rows, k, key, false);
				const there = i < rows.length && byRow(rows[i], [k, key]) === 0;
				if (add && !there) rows.splice(i, 0, [k, key]);
				else if (!add && there) rows.splice(i, 1);
			};
			if (this.rows !== null && (before === undefined) !== (raw === undefined)) change(this.rows, key, raw !== undefined);
			for (const [index, rows] of this.indexRows) {
				const def = this.def.indexes[index];
				if (before !== undefined) for (const k of this.keysIn(def, loadValue(before))) change(rows, k, false);
				if (raw !== undefined) for (const k of this.keysIn(def, loadValue(raw))) change(rows, k, true);
			}
		}
	}

	// ---------------------------------------------------------------- requests and transactions
	class IDBVersionChangeEvent extends Event {
		constructor(type, init = {}) {
			super(type, init);
			this.oldVersion = init.oldVersion ?? 0;
			this.newVersion = init.newVersion ?? null;
		}
	}
	show(IDBVersionChangeEvent);
	// Whether a listener threw: what it did in a transaction is undone.
	const threw = (ev) => L.threwIn === ev;
	// An error or an abort goes on from the request to its transaction and
	// its database.
	const fire = (ev, ...path) => {
		ev.target = path[0];
		for (const at of path) {
			at?.dispatchEvent(ev);
			if (!ev.bubbles || ev._stopProp) break;
		}
		return ev;
	};
	const listOf = (names) => Object.setPrototypeOf([...names].sort(compareKeys), DOMStringList.prototype);
	class DOMStringList extends Array {
		static get [Symbol.species]() {
			return Array;
		}
		contains(s) {
			return this.includes(String(s));
		}
		item(i) {
			return this[Number(i) >>> 0] ?? null;
		}
	}
	show(DOMStringList);
	class IDBRequest extends EventTarget {
		constructor(token, source, transaction) {
			made(token);
			super();
			Object.assign(this, { source, transaction, readyState: "pending" });
			Object.defineProperties(this, { _result: { value: undefined, writable: true }, _error: { value: null, writable: true } });
		}
		get result() {
			if (this.readyState === "pending") throw bad("InvalidStateError", "Failed to read the 'result' property from 'IDBRequest': The request has not finished.");
			return this._result;
		}
		get error() {
			if (this.readyState === "pending") throw bad("InvalidStateError", "Failed to read the 'error' property from 'IDBRequest': The request has not finished.");
			return this._error;
		}
		addEventListener(type, cb, opts) {
			this._heard = true;
			super.addEventListener(type, cb, opts);
		}
		_settle(result, error) {
			this.readyState = "done";
			this._result = result;
			this._error = error ?? null;
		}
	}
	handlers(IDBRequest, ["onsuccess", "onerror"]);
	show(IDBRequest);
	class IDBOpenDBRequest extends IDBRequest {}
	handlers(IDBOpenDBRequest, ["onupgradeneeded", "onblocked"]);
	show(IDBOpenDBRequest);

	// The transactions that are not over, oldest first: one that writes has
	// its stores to itself.
	const live = [];
	const meet = (a, b) => a._scope === b._scope && (a.mode !== "readonly" || b.mode !== "readonly") && a.objectStoreNames.some((n) => b.objectStoreNames.includes(n));
	class IDBTransaction extends EventTarget {
		constructor(token, db, names, mode, durability = "default") {
			made(token);
			super();
			Object.assign(this, { db, mode, durability, objectStoreNames: listOf(names), error: null });
			Object.defineProperties(this, {
				_scope: { value: db._scope },
				_stores: { value: new Map() },
				_queue: { value: [] },
				_undo: { value: new Map() },
				_state: { value: "active", writable: true },
				_waiting: { value: false, writable: true },
				// Told whether an upgrade held.
				_then: { value: null, writable: true },
			});
			L.setOwner(this, L.currentPlugin());
			live.push(this);
			this._schedule();
		}
		objectStore(name) {
			name = name === undefined && this.objectStoreNames.length === 1 ? this.objectStoreNames[0] : String(name);
			if (this._state === "done") throw bad("InvalidStateError", "Failed to execute 'objectStore' on 'IDBTransaction': The transaction has finished.");
			if (!this.objectStoreNames.includes(name)) throw bad("NotFoundError", "Failed to execute 'objectStore' on 'IDBTransaction': The specified object store was not found.");
			let store = this._stores.get(name);
			if (store === undefined) this._stores.set(name, (store = new IDBObjectStore(MAKE, this, name, this.db._table(name))));
			return store;
		}
		commit() {
			if (this._state !== "active") throw bad("InvalidStateError", "Failed to execute 'commit' on 'IDBTransaction': The transaction is not active.");
			this._state = "committing";
			this._schedule();
		}
		abort() {
			if (this._state !== "active") throw bad("InvalidStateError", "Failed to execute 'abort' on 'IDBTransaction': The transaction has already been committed or aborted.");
			this._fail(null);
		}
		_request(source, run) {
			const req = new IDBRequest(MAKE, source, this);
			this._enqueue(req, run);
			return req;
		}
		_enqueue(req, run) {
			req.readyState = "pending";
			this._queue.push({ req, run });
			this._schedule();
		}
		_schedule() {
			if (this._waiting) return;
			this._waiting = true;
			L.internalTimeout(() => {
				this._waiting = false;
				if (this._state === "done") return;
				// The one in the way wakes this one when it is over.
				for (const other of live) {
					if (other === this) break;
					if (meet(this, other)) return;
				}
				L.runAs(L.ownerOf(this), () => this._turn());
			}, 0);
		}
		// Runs what is queued, with its callbacks. A callback may add to it,
		// also after an `await`: the transaction ends on a later turn that
		// finds nothing.
		_turn() {
			if (this._queue.length === 0) return void this._complete();
			while (this._queue.length !== 0 && this._state !== "done") {
				const { req, run } = this._queue.shift();
				let ev;
				try {
					req._settle(run(req));
					ev = fire(new Event("success"), req);
				} catch (err) {
					req._settle(undefined, err instanceof DOMException ? err : bad("UnknownError", String(err?.message ?? err)));
					// Already there for the transaction's own `error` listener
					// (idb-keyval rejects with it).
					this.error = req.error;
					ev = fire(new Event("error", { bubbles: true, cancelable: true }), req, this, this.db);
					// An error nobody handled aborts the transaction.
					if (!ev.defaultPrevented) return void this._fail(req.error);
					this.error = null;
				}
				if (threw(ev)) return void this._fail(bad("AbortError", "Uncaught exception in event handler."));
				// What a listener's promise goes on to do comes before the next
				// request's event: it may only then listen to that one.
				if (req._heard) break;
			}
			if (this._state !== "done") this._schedule();
		}
		_over() {
			this._state = "done";
			live.splice(live.indexOf(this), 1);
			for (const other of live) other._schedule();
		}
		_complete() {
			this._over();
			this._then?.(true);
			fire(new Event("complete"), this);
		}
		_fail(error) {
			if (this._state === "done") return;
			this.error = error;
			for (const [table, records] of this._undo) for (const [name, before] of records) table.write(name, before);
			this._over();
			for (const { req } of this._queue.splice(0)) {
				req._settle(undefined, bad("AbortError", "The transaction was aborted, so the request cannot be fulfilled."));
				fire(new Event("error", { bubbles: true, cancelable: true }), req, this, this.db);
			}
			this._then?.(false);
			fire(new Event("abort", { bubbles: true }), this, this.db);
		}
		// One record's change, undone if the transaction aborts.
		_write(table, name, raw) {
			let records = this._undo.get(table);
			if (records === undefined) this._undo.set(table, (records = new Map()));
			const before = table.raw(name);
			if (!records.has(name)) records.set(name, before);
			table.write(name, raw, before);
		}
	}
	handlers(IDBTransaction, ["oncomplete", "onerror", "onabort"]);
	show(IDBTransaction);

	// ---------------------------------------------------------------- stores, indexes, cursors
	// The row a cursor goes to next: from the row it is on (none at first),
	// to the key it was told to reach, or -1.
	const DIRECTIONS = ["next", "nextunique", "prev", "prevunique"];
	const seek = (rows, range, direction, from, to) => {
		const unique = direction.endsWith("unique");
		const { lower, upper } = range;
		if (direction.startsWith("next")) {
			let i = from === null ? 0 : bound(rows, from[0], unique ? undefined : from[1], true);
			if (to) i = Math.max(i, bound(rows, to[0], to[1], false));
			if (lower !== undefined) i = Math.max(i, bound(rows, lower, undefined, !!range.lowerOpen));
			return i < rows.length && inRange(range, rows[i][0]) ? i : -1;
		}
		let i = (from === null ? rows.length : bound(rows, from[0], unique ? undefined : from[1], false)) - 1;
		if (to) i = Math.min(i, bound(rows, to[0], to[1], true) - 1);
		if (upper !== undefined) i = Math.min(i, bound(rows, upper, undefined, !range.upperOpen) - 1);
		if (i < 0 || !inRange(range, rows[i][0])) return -1;
		return unique ? bound(rows, rows[i][0], undefined, false) : i;
	};
	class IDBCursor {
		constructor(token, source, range, direction, request) {
			made(token);
			Object.assign(this, { source, direction, request });
			Object.defineProperties(this, { _range: { value: range }, _row: { value: null, writable: true }, _moving: { value: true, writable: true } });
		}
		get key() {
			return this._row?.[0];
		}
		get primaryKey() {
			return this._row?.[1];
		}
		_step(to, times = 1) {
			const rows = this.source._rows();
			for (let n = 0; n < times; n++) {
				const i = seek(rows, this._range, this.direction, this._row, n === 0 ? to : undefined);
				if (i < 0) return null;
				this._row = rows[i];
			}
			this._moving = false;
			this._load();
			return this;
		}
		_load() {}
		_go(what, to, times) {
			const store = this.source.objectStore ?? this.source;
			store._check();
			if (this._moving) throw bad("InvalidStateError", `Failed to execute '${what}' on 'IDBCursor': The cursor is being iterated or has iterated past its end.`);
			this._moving = true;
			store.transaction._enqueue(this.request, () => this._step(to, times));
		}
		continue(key) {
			if (key !== undefined && Math.sign(compareKeys(checked(key), this.key)) !== (this.direction.startsWith("next") ? 1 : -1)) throw bad("DataError", "Failed to execute 'continue' on 'IDBCursor': The parameter is not past this cursor's position.");
			this._go("continue", key === undefined ? undefined : [key]);
		}
		continuePrimaryKey(key, primaryKey) {
			this._go("continuePrimaryKey", [checked(key), checked(primaryKey)]);
		}
		advance(n) {
			if (!Number.isInteger(n) || n < 1) throw new TypeError("Failed to execute 'advance' on 'IDBCursor': A count argument with value 0 (zero) was supplied, must be greater than 0.");
			this._go("advance", undefined, n);
		}
		update(value) {
			const store = this.source.objectStore ?? this.source;
			return store.keyPath === null ? store.put(value, this.primaryKey) : store.put(value);
		}
		delete() {
			return (this.source.objectStore ?? this.source).delete(this.primaryKey);
		}
	}
	show(IDBCursor);
	class IDBCursorWithValue extends IDBCursor {
		_load() {
			this.value = (this.source.objectStore ?? this.source)._table.read(this.primaryKey);
		}
	}
	show(IDBCursorWithValue);
	// What a store and an index are both asked.
	const readers = (C, valueOf) => {
		const read = (name, needed, answer) =>
			Object.defineProperty(C.prototype, name, {
				value(query, count) {
					this._check();
					const range = toRange(query, needed);
					return this.transaction._request(this, () => answer(this, range, count));
				},
				writable: true,
				configurable: true,
			});
		const inside = function* (source, range) {
			const rows = source._rows();
			for (let i = seek(rows, range, "next", null); i >= 0 && i < rows.length && inRange(range, rows[i][0]); i++) yield rows[i];
		};
		const some = (source, range, count, of) => {
			const out = [];
			for (const row of inside(source, range)) {
				out.push(of(source, row));
				if (count && out.length >= count) break;
			}
			return out;
		};
		// A store's own key needs no list of the others.
		read("get", true, (s, range) => (range.only && C === IDBObjectStore ? s._table.read(range.lower) : some(s, range, 1, valueOf)[0]));
		read("getKey", true, (s, range) => some(s, range, 1, (_, row) => row[1])[0]);
		read("getAll", false, (s, range, count) => some(s, range, count, valueOf));
		read("getAllKeys", false, (s, range, count) => some(s, range, count, (_, row) => row[1]));
		read("count", false, (s, range) => [...inside(s, range)].length);
		for (const [name, Cursor] of [["openCursor", IDBCursorWithValue], ["openKeyCursor", IDBCursor]])
			Object.defineProperty(C.prototype, name, {
				value(query, direction = "next") {
					if (!DIRECTIONS.includes(direction)) throw new TypeError(`Failed to execute '${name}' on '${C.name}': The provided value '${direction}' is not a valid enum value of type IDBCursorDirection.`);
					this._check();
					const range = toRange(query);
					let cursor;
					return this.transaction._request(this, (req) => (cursor = new Cursor(MAKE, this, range, direction, req))._step());
				},
				writable: true,
				configurable: true,
			});
	};
	class IDBObjectStore {
		constructor(token, transaction, name, table) {
			made(token);
			Object.assign(this, { transaction, name });
			Object.defineProperties(this, { _table: { value: table }, _indexes: { value: new Map() } });
		}
		get keyPath() {
			return this._table.def.keyPath;
		}
		get autoIncrement() {
			return this._table.def.autoIncrement;
		}
		get indexNames() {
			return listOf(Object.keys(this._table.def.indexes));
		}
		_rows() {
			return this._table.all();
		}
		_check(write) {
			if (this._table.gone) throw bad("InvalidStateError", "The object store has been deleted.");
			if (this.transaction._state !== "active") throw bad("TransactionInactiveError", "The transaction has finished.");
			if (write && this.transaction.mode === "readonly") throw bad("ReadOnlyError", "The transaction is read-only.");
		}
		_put(what, value, key, add) {
			this._check(true);
			const { def } = this._table;
			const fail = (msg) => bad("DataError", `Failed to execute '${what}' on 'IDBObjectStore': ${msg}`);
			const inline = def.keyPath !== null;
			if (inline && key !== undefined) throw fail("The object store uses in-line keys and the key parameter was provided.");
			if (!inline && !def.autoIncrement && key === undefined) throw fail("The object store uses out-of-line keys and has no key generator and the key parameter was not provided.");
			if (key !== undefined) checked(key);
			let kept = value;
			if (inline) {
				key = atPath(value, def.keyPath);
				if (key !== undefined && !validKey(key)) throw fail("Evaluating the object store's key path yielded a value that is not a valid key.");
				if (key === undefined && !def.autoIncrement) throw fail("Evaluating the object store's key path did not yield a value.");
				if (key === undefined) {
					if (!canInjectKey(value, def.keyPath)) throw fail("A generated key could not be inserted into the value.");
					kept = g.structuredClone(value);
				}
			}
			const raw = key === undefined && inline ? null : storeValue(kept);
			return this.transaction._request(this, () => {
				let record = raw;
				if (key === undefined) {
					key = def.next ?? 1;
					if (inline) {
						injectKey(kept, def.keyPath, key, fail);
						record = storeValue(kept);
					}
				}
				const name = encodeKey(key);
				const taken = () => bad("ConstraintError", "A mutation operation in the transaction failed because a constraint was not satisfied. For example, an object such as an object store or index already exists and a new one was being attempted to be created.");
				if (add && this._table.raw(name) !== undefined) throw taken();
				for (const [index, { unique }] of Object.entries(def.indexes)) {
					if (!unique) continue;
					const rows = this._table.index(index);
					for (const k of this._table.keysIn(def.indexes[index], loadValue(record))) {
						const i = bound(rows, k, undefined, false);
						if (i < rows.length && compareKeys(rows[i][0], k) === 0 && compareKeys(rows[i][1], key) !== 0) throw taken();
					}
				}
				this.transaction._write(this._table, name, record);
				if (def.autoIncrement && typeof key === "number" && key >= (def.next ?? 1)) {
					def.next = Math.floor(key) + 1;
					this.transaction.db._save();
				}
				return key;
			});
		}
		put(value, key) {
			return this._put("put", value, key, false);
		}
		add(value, key) {
			return this._put("add", value, key, true);
		}
		delete(query) {
			this._check(true);
			const range = toRange(query, true);
			return this.transaction._request(this, () => {
				for (const [key] of range.only ? [[range.lower]] : this._table.all().filter((row) => inRange(range, row[0]))) this.transaction._write(this._table, encodeKey(key), undefined);
			});
		}
		clear() {
			this._check(true);
			return this.transaction._request(this, () => {
				for (const [key] of [...this._table.all()]) this.transaction._write(this._table, encodeKey(key), undefined);
			});
		}
		_upgrading(what) {
			this._check();
			if (this.transaction.mode !== "versionchange") throw bad("InvalidStateError", `Failed to execute '${what}' on 'IDBObjectStore': The database is not running a version change transaction.`);
		}
		createIndex(name, keyPath, options) {
			this._upgrading("createIndex");
			name = String(name);
			const { indexes } = this._table.def;
			if (name in indexes) throw bad("ConstraintError", "Failed to execute 'createIndex' on 'IDBObjectStore': An index with the specified name already exists.");
			keyPath = Array.isArray(keyPath) ? keyPath.map(String) : String(keyPath);
			if (!isPath(keyPath)) throw bad("SyntaxError", "Failed to execute 'createIndex' on 'IDBObjectStore': The keyPath argument contains an invalid key path.");
			indexes[name] = { keyPath, unique: !!options?.unique, multiEntry: !!options?.multiEntry };
			return this.index(name);
		}
		deleteIndex(name) {
			this._upgrading("deleteIndex");
			name = String(name);
			if (!(name in this._table.def.indexes)) throw bad("NotFoundError", "Failed to execute 'deleteIndex' on 'IDBObjectStore': The specified index was not found.");
			delete this._table.def.indexes[name];
			this._table.indexRows.delete(name);
			this._indexes.delete(name);
		}
		index(name) {
			name = String(name);
			if (!(name in this._table.def.indexes)) throw bad("NotFoundError", "Failed to execute 'index' on 'IDBObjectStore': The specified index was not found.");
			let index = this._indexes.get(name);
			if (index === undefined) this._indexes.set(name, (index = new IDBIndex(MAKE, this, name)));
			return index;
		}
	}
	readers(IDBObjectStore, (store, row) => store._table.read(row[0]));
	show(IDBObjectStore);
	class IDBIndex {
		constructor(token, objectStore, name) {
			made(token);
			Object.assign(this, { objectStore, name, ...objectStore._table.def.indexes[name] });
			Object.defineProperty(this, "transaction", { value: objectStore.transaction });
		}
		_rows() {
			return this.objectStore._table.index(this.name);
		}
		_check() {
			this.objectStore._check();
			if (!(this.name in this.objectStore._table.def.indexes)) throw bad("InvalidStateError", "The index or its object store has been deleted.");
		}
	}
	readers(IDBIndex, (index, row) => index.objectStore._table.read(row[1]));
	show(IDBIndex);

	// ---------------------------------------------------------------- databases
	// Each database's version, its stores and how they keep their keys.
	const META = "@luna/idb-meta";
	const blank = () => ({ keyPath: null, autoIncrement: false, indexes: {} });
	const metaOf = () => {
		const raw = callOp("storage.get", { store: META, key: "databases" });
		return raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
	};
	const saveMeta = (name, info) => {
		const meta = metaOf();
		if (info === undefined) delete meta[name];
		else meta[name] = info;
		callOp("storage.set", { store: META, key: "databases", value: meta });
	};
	// The tables of every open database: its connections share them.
	const bases = new Map();
	const baseOf = (name) => {
		let base = bases.get(name);
		if (base === undefined) {
			const info = metaOf()[name];
			let version = info?.version ?? 0;
			const tables = new Map((info?.stores ?? []).map((s) => [s, new Table(`idb:${name}:${s}`, { ...blank(), ...info.defs?.[s] })]));
			// Made before stores kept their key paths, and never filled: made anew.
			if (info && !info.defs && [...tables.values()].every((t) => t.all().length === 0)) {
				version = 0;
				tables.clear();
			}
			bases.set(name, (base = { name, version, tables, open: new Set() }));
		}
		return base;
	};
	const saveBase = (base) => saveMeta(base.name, base.version === 0 ? undefined : { version: base.version, stores: [...base.tables.keys()], defs: Object.fromEntries([...base.tables].map(([s, t]) => [s, t.def])) });
	const empty = (table) => {
		for (const [key] of [...table.all()]) table.write(encodeKey(key), undefined);
	};
	class IDBDatabase extends EventTarget {
		constructor(token, base) {
			made(token);
			super();
			this.name = base.name;
			this.version = base.version;
			Object.defineProperties(this, { _scope: { value: base }, _closed: { value: false, writable: true }, _upgrade: { value: null, writable: true } });
		}
		get objectStoreNames() {
			return listOf(this._scope.tables.keys());
		}
		_table(name) {
			return this._scope.tables.get(name);
		}
		_save() {
			// An upgrade is saved when it is over.
			if (!this._upgrade) saveBase(this._scope);
		}
		_upgrading(what) {
			if (!this._upgrade) throw bad("InvalidStateError", `Failed to execute '${what}' on 'IDBDatabase': The database is not running a version change transaction.`);
			if (this._upgrade._state !== "active") throw bad("TransactionInactiveError", `Failed to execute '${what}' on 'IDBDatabase': The transaction has finished.`);
		}
		createObjectStore(name, options) {
			this._upgrading("createObjectStore");
			name = String(name);
			const { tables } = this._scope;
			if (tables.has(name)) throw bad("ConstraintError", "Failed to execute 'createObjectStore' on 'IDBDatabase': An object store with the specified name already exists.");
			let keyPath = options?.keyPath ?? null;
			if (keyPath !== null) keyPath = Array.isArray(keyPath) ? keyPath.map(String) : String(keyPath);
			if (keyPath !== null && !isPath(keyPath)) throw bad("SyntaxError", "Failed to execute 'createObjectStore' on 'IDBDatabase': The keyPath option is not a valid key path.");
			const autoIncrement = !!options?.autoIncrement;
			if (autoIncrement && (keyPath === "" || Array.isArray(keyPath))) throw bad("InvalidAccessError", "Failed to execute 'createObjectStore' on 'IDBDatabase': The autoIncrement option was set but the keyPath option was empty or an array.");
			const table = new Table(`idb:${this.name}:${name}`, { ...blank(), keyPath, autoIncrement });
			// What an earlier store of this name left behind.
			empty(table);
			tables.set(name, table);
			this._upgrade.objectStoreNames = this.objectStoreNames;
			return this._upgrade.objectStore(name);
		}
		deleteObjectStore(name) {
			this._upgrading("deleteObjectStore");
			name = String(name);
			const table = this._table(name);
			if (!table) throw bad("NotFoundError", "Failed to execute 'deleteObjectStore' on 'IDBDatabase': The specified object store was not found.");
			for (const [key] of [...table.all()]) this._upgrade._write(table, encodeKey(key), undefined);
			table.gone = true;
			this._scope.tables.delete(name);
			this._upgrade._stores.delete(name);
			this._upgrade.objectStoreNames = this.objectStoreNames;
		}
		transaction(names, mode = "readonly", options) {
			if (mode !== "readonly" && mode !== "readwrite") throw new TypeError(`Failed to execute 'transaction' on 'IDBDatabase': The provided value '${mode}' is not a valid enum value of type IDBTransactionMode.`);
			if (this._closed) throw bad("InvalidStateError", "Failed to execute 'transaction' on 'IDBDatabase': The database connection is closing.");
			if (this._upgrade) throw bad("InvalidStateError", "Failed to execute 'transaction' on 'IDBDatabase': A version change transaction is running.");
			const list = [...new Set(typeof names === "string" || typeof names?.[Symbol.iterator] !== "function" ? [String(names)] : [...names].map(String))];
			if (list.length === 0) throw bad("InvalidAccessError", "Failed to execute 'transaction' on 'IDBDatabase': The storeNames parameter was empty.");
			if (!list.every((n) => this._scope.tables.has(n))) throw bad("NotFoundError", "Failed to execute 'transaction' on 'IDBDatabase': One of the specified object stores was not found.");
			return new IDBTransaction(MAKE, this, list, mode, options?.durability);
		}
		close() {
			this._closed = true;
			this._scope.open.delete(this);
		}
	}
	handlers(IDBDatabase, ["onabort", "onclose", "onerror", "onversionchange"]);
	show(IDBDatabase);

	// Opening and deleting one database go one after the other.
	const toDomError = (err) => (err instanceof DOMException ? err : /^QuotaExceededError/.test(String(err?.message)) ? bad("QuotaExceededError", String(err.message)) : bad("UnknownError", String(err?.message ?? err)));
	const turns = new Map();
	const inTurn = (name, plugin, req, run) => {
		const prev = turns.get(name) ?? Promise.resolve();
		const next = prev.then(
			() =>
				new Promise((resolve) => {
					let settled = false;
					const done = () => {
						if (settled) return;
						settled = true;
						resolve();
					};
					L.internalTimeout(() => {
						try {
							L.runAs(plugin, () => {
								try {
									run(done);
								} catch (err) {
									if (req.readyState === "pending") refuse(req, toDomError(err));
									done();
								}
							});
						} catch (err) {
							if (req.readyState === "pending") refuse(req, toDomError(err));
							done();
						}
					}, 0);
				}),
		);
		turns.set(name, next);
		next.finally(() => {
			if (turns.get(name) === next) turns.delete(name);
		});
	};
	const refuse = (req, err) => {
		req._settle(undefined, err);
		req.transaction = null;
		fire(new Event("error", { bubbles: true, cancelable: true }), req);
	};
	// The other connections hear that the database changes, and are closed.
	const displace = (base, oldVersion, newVersion) => {
		for (const other of [...base.open]) {
			fire(new IDBVersionChangeEvent("versionchange", { oldVersion, newVersion }), other);
			other.close();
		}
	};
	class IDBFactory {
		constructor(token) {
			made(token);
		}
		open(name, version) {
			name = String(name);
			if (version !== undefined) {
				version = Math.floor(Number(version));
				if (!(version >= 1 && version <= Number.MAX_SAFE_INTEGER)) throw new TypeError("Failed to execute 'open' on 'IDBFactory': The version provided must not be 0.");
			}
			const req = new IDBOpenDBRequest(MAKE, null, null);
			inTurn(name, L.currentPlugin(), req, (done) => {
				const base = baseOf(name);
				const old = base.version;
				const target = version ?? (old || 1);
				if (old > target) {
					refuse(req, bad("VersionError", `The requested version (${target}) is less than the existing version (${old}).`));
					return done();
				}
				const opened = (db) => {
					base.open.add(db);
					req._settle(db);
					req.transaction = null;
					fire(new Event("success"), req);
					done();
				};
				if (old === target) return opened(new IDBDatabase(MAKE, base));
				displace(base, old, target);
				// Undone whole, stores and indexes too, if the upgrade fails.
				const before = [...base.tables].map(([s, t]) => [s, t, JSON.stringify(t.def)]);
				base.version = target;
				const db = new IDBDatabase(MAKE, base);
				const tx = new IDBTransaction(MAKE, db, base.tables.keys(), "versionchange");
				db._upgrade = tx;
				tx._then = (ok) => {
					db._upgrade = null;
					const rollback = (err) => {
						base.version = old;
						try {
							for (const [s, t] of base.tables) if (!before.some(([n]) => n === s)) empty(t);
						} catch {
							// Best-effort cleanup on rollback.
						}
						base.tables.clear();
						for (const [s, t, def] of before) {
							Object.assign(t, { def: JSON.parse(def), gone: false, rows: null });
							t.indexRows.clear();
							base.tables.set(s, t);
						}
						if (old === 0) bases.delete(name);
						L.internalTimeout(() => {
							refuse(req, err);
							done();
						}, 0);
					};
					if (ok) {
						try {
							saveBase(base);
						} catch (err) {
							return rollback(toDomError(err));
						}
						return L.internalTimeout(() => {
							try {
								L.runAs(L.ownerOf(tx), () => opened(db));
							} catch (err) {
								if (req.readyState === "pending") refuse(req, toDomError(err));
								done();
							}
						}, 0);
					}
					rollback(bad("AbortError", "The connection was closed."));
				};
				req._settle(db);
				req.transaction = tx;
				const ev = fire(new IDBVersionChangeEvent("upgradeneeded", { oldVersion: old, newVersion: target }), req);
				if (threw(ev)) tx._fail(bad("AbortError", "Uncaught exception in event handler."));
			});
			return req;
		}
		deleteDatabase(name) {
			name = String(name);
			const req = new IDBOpenDBRequest(MAKE, null, null);
			inTurn(name, L.currentPlugin(), req, (done) => {
				const base = baseOf(name);
				displace(base, base.version, null);
				for (const table of base.tables.values()) empty(table);
				saveMeta(name, undefined);
				bases.delete(name);
				req._settle(undefined);
				fire(new IDBVersionChangeEvent("success", { oldVersion: base.version, newVersion: null }), req);
				done();
			});
			return req;
		}
		async databases() {
			return Object.entries(metaOf()).map(([name, info]) => ({ name, version: info?.version ?? 1 }));
		}
		cmp(a, b) {
			return compareKeys(checked(a), checked(b));
		}
	}
	show(IDBFactory);
	if (typeof g.indexedDB === "undefined") g.indexedDB = new IDBFactory(MAKE);

	// What `ReactiveStore#idbStore` is: idb-keyval's `UseStore` for one store.
	const storeFor = (file) => {
		const base = { name: file };
		return (mode, callback) => {
			if (mode !== "readonly" && mode !== "readwrite") return Promise.reject(new TypeError(`The provided value '${mode}' is not a valid enum value of type IDBTransactionMode.`));
			return Promise.resolve().then(() => {
				// `ReactiveStore` writes the file too, so its keys are listed anew.
				const table = new Table(file, blank());
				const db = Object.assign(new EventTarget(), { name: file, _scope: base, _table: () => table, _save() {} });
				return callback(new IDBTransaction(MAKE, db, ["_"], mode).objectStore("_"));
			});
		};
	};
	L.idb = { storeFor, loadValue, settingsValue };
	L.idbInRange = (key, range) => inRange(range, checked(key));
	L.forgetIdbStores = (stores) => {
		const gone = new Set(stores.filter((s) => typeof s === "string" && s.startsWith("idb:")));
		if (gone.size === 0) return;
		for (const [dbName, base] of [...bases]) {
			let touched = false;
			for (const [storeName, table] of [...base.tables]) {
				if (!gone.has(table.file)) continue;
				touched = true;
				table.gone = true;
				table.rows = null;
				table.indexRows.clear();
				base.tables.delete(storeName);
			}
			if (touched && base.tables.size === 0) {
				for (const conn of [...base.open]) conn.close();
				bases.delete(dbName);
			}
		}
		const meta = metaOf();
		let metaChanged = false;
		for (const [dbName, info] of Object.entries(meta)) {
			const list = Array.isArray(info?.stores) ? info.stores : [];
			const kept = list.filter((s) => !gone.has(`idb:${dbName}:${s}`));
			if (kept.length === list.length) continue;
			metaChanged = true;
			if (kept.length === 0) {
				delete meta[dbName];
			} else {
				const defs = info.defs && typeof info.defs === "object" ? { ...info.defs } : undefined;
				if (defs) {
					for (const s of list) if (gone.has(`idb:${dbName}:${s}`)) delete defs[s];
				}
				meta[dbName] = { ...info, stores: kept, ...(defs ? { defs } : {}) };
			}
		}
		if (metaChanged) {
			try {
				if (Object.keys(meta).length === 0) callOp("storage.del", { store: META, key: "databases" });
				else callOp("storage.set", { store: META, key: "databases", value: meta });
			} catch {
				// Ignore persistence errors during uninstall/reset cleanup.
			}
		}
	};
})();
