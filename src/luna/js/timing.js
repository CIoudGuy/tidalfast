// `performance`: the clock and user timing (marks and measures).
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { DOMException, EventTarget } = g;
	const show = (C) => {
		Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
		Object.defineProperty(g, C.name, { value: C, writable: true, configurable: true });
	};

	const { now, timeOrigin } = g.performance;
	class PerformanceEntry {
		constructor(name, entryType, startTime, duration) {
			Object.assign(this, { name, entryType, startTime, duration });
		}
		toJSON() {
			return { ...this };
		}
	}
	class PerformanceMark extends PerformanceEntry {
		constructor(name, options = {}) {
			super(String(name), "mark", options?.startTime ?? now(), 0);
			this.detail = options?.detail === undefined ? null : g.structuredClone(options.detail);
		}
	}
	class PerformanceMeasure extends PerformanceEntry {}
	const timed = [];
	const observers = new Map();
	const record = (entry) => {
		// A page's buffer is its author's to clear; this one keeps the latest.
		if (timed.length >= 1000) timed.shift();
		timed.push(entry);
		for (const o of [...observers.values()]) o.see(entry);
		return entry;
	};
	const byStart = (list) => list.sort((a, b) => a.startTime - b.startTime);
	const markTime = (v, or) => {
		if (v === undefined || v === null) return or;
		if (typeof v === "number") return v;
		const mark = timed.findLast((e) => e.entryType === "mark" && e.name === String(v));
		if (mark === undefined) throw new DOMException(`Failed to execute 'measure' on 'Performance': The mark '${v}' does not exist.`, "SyntaxError");
		return mark.startTime;
	};
	class Performance extends EventTarget {
		now = now;
		timeOrigin = timeOrigin;
		mark(name, options) {
			return record(new PerformanceMark(name, options));
		}
		measure(name, start = undefined, end = undefined) {
			let from = start;
			let detail = null;
			if (start !== null && typeof start === "object") {
				from = start.start;
				end = start.end ?? (start.duration !== undefined ? markTime(start.start, 0) + start.duration : undefined);
				if (start.duration !== undefined && start.start === undefined) from = markTime(end, now()) - start.duration;
				detail = start.detail === undefined ? null : g.structuredClone(start.detail);
			}
			const at = markTime(from, 0);
			const entry = new PerformanceMeasure(String(name), "measure", at, markTime(end, now()) - at);
			entry.detail = detail;
			return record(entry);
		}
		#clear(type, name) {
			for (let i = timed.length - 1; i >= 0; i--) if (timed[i].entryType === type && (name === undefined || timed[i].name === String(name))) timed.splice(i, 1);
		}
		clearMarks(name) {
			this.#clear("mark", name);
		}
		clearMeasures(name) {
			this.#clear("measure", name);
		}
		clearResourceTimings() {}
		setResourceTimingBufferSize() {}
		getEntries() {
			return byStart(timed.slice());
		}
		getEntriesByType(type) {
			return byStart(timed.filter((e) => e.entryType === String(type)));
		}
		getEntriesByName(name, type) {
			return byStart(timed.filter((e) => e.name === String(name) && (type === undefined || e.entryType === String(type))));
		}
		toJSON() {
			return { timeOrigin: this.timeOrigin };
		}
	}
	class PerformanceObserverEntryList {
		constructor(list) {
			Object.defineProperty(this, "_list", { value: list });
		}
		getEntries() {
			return byStart(this._list.slice());
		}
		getEntriesByType(type) {
			return this.getEntries().filter((e) => e.entryType === type);
		}
		getEntriesByName(name, type) {
			return this.getEntries().filter((e) => e.name === name && (type === undefined || e.entryType === type));
		}
	}
	class PerformanceObserver {
		static supportedEntryTypes = Object.freeze(["mark", "measure"]);
		#call;
		#types = new Set();
		#list = [];
		#queued = false;
		#owner = L.currentPlugin();
		#entry;
		constructor(call) {
			if (typeof call !== "function") throw new TypeError("Failed to construct 'PerformanceObserver': parameter 1 is not of type 'Function'.");
			this.#call = call;
			this.#entry = {
				owner: this.#owner,
				see: (entry) => this.#see(entry),
				disconnect: () => this.#disconnect(),
			};
		}
		observe(options) {
			const types = options?.entryTypes ?? (options?.type !== undefined ? [options.type] : null);
			if (types === null) throw new TypeError("Failed to execute 'observe' on 'PerformanceObserver': An observe() call must not include neither entryTypes nor type arguments.");
			if (options.entryTypes !== undefined) this.#types.clear();
			for (const t of types) this.#types.add(t);
			observers.set(this, this.#entry);
			if (options.buffered && options.type !== undefined) for (const e of timed) this.#see(e);
		}
		#see(entry) {
			if (!this.#types.has(entry.entryType)) return;
			this.#list.push(entry);
			if (this.#queued) return;
			this.#queued = true;
			L.internalTimeout(() => {
				this.#queued = false;
				const list = this.#list.splice(0);
				if (list.length > 0 && observers.has(this)) L.runAs(this.#owner, () => this.#call.call(this, new PerformanceObserverEntryList(list), this));
			}, 0);
		}
		#disconnect() {
			observers.delete(this);
			this.#list.length = 0;
		}
		takeRecords() {
			return this.#list.splice(0);
		}
		disconnect() {
			this.#disconnect();
		}
	}
	L.dropPerformanceObservers = (plugin) => {
		for (const entry of [...observers.values()]) if (entry.owner === plugin) entry.disconnect();
	};
	for (const C of [PerformanceEntry, PerformanceMark, PerformanceMeasure, PerformanceObserverEntryList, PerformanceObserver, Performance]) show(C);
	g.performance = new Performance();
})();
