// NodeList and HTMLCollection: the lists the DOM hands out.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const illegal = () => {
		throw new TypeError("Illegal constructor");
	};
	const show = (C) => {
		Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
		Object.defineProperty(g, C.name, { value: C, writable: true, configurable: true });
	};
	// `querySelectorAll`: a list made once. It is an array too, whose methods
	// make arrays.
	class NodeList extends Array {
		constructor() {
			illegal();
		}
		static get [Symbol.species]() {
			return Array;
		}
		item(i) {
			return this[Number(i) >>> 0] ?? null;
		}
	}
	// `children`, `getElementsBy…`: a script may keep one and find in it what
	// was added since.
	class HTMLCollection {
		constructor() {
			illegal();
		}
		item(i) {
			return this[Number(i) >>> 0] ?? null;
		}
		namedItem(name) {
			name = String(name);
			if (name === "") return null;
			for (const e of this) if (e.id === name || e.getAttribute("name") === name) return e;
			return null;
		}
		*[Symbol.iterator]() {
			for (let i = 0; i < this.length; i++) yield this[i];
		}
	}
	// A form's fields: several of one name come as a list, whose value is the
	// picked radio button's.
	class RadioNodeList extends NodeList {
		get value() {
			return this.find((e) => e.type === "radio" && e.checked)?.value ?? "";
		}
		set value(v) {
			const hit = this.find((e) => e.type === "radio" && e.value === String(v));
			if (hit) hit.checked = true;
		}
	}
	class HTMLFormControlsCollection extends HTMLCollection {
		namedItem(name) {
			name = String(name);
			const all = name === "" ? [] : [...this].filter((e) => e.id === name || e.getAttribute("name") === name);
			return all.length > 1 ? Object.setPrototypeOf(all, RadioNodeList.prototype) : (all[0] ?? null);
		}
	}
	class HTMLOptionsCollection extends HTMLCollection {
		get length() {
			return this._select.length;
		}
		set length(n) {
			this._select.length = n;
		}
		get selectedIndex() {
			return this._select.selectedIndex;
		}
		set selectedIndex(i) {
			this._select.selectedIndex = i;
		}
		add(option, before) {
			this._select.add(option, before);
		}
		remove(i) {
			this._select.remove(i);
		}
		// `options[i] = option`, or null to take one out.
		_put(i, option) {
			const select = this._select;
			if (option === null || option === undefined) return void select.remove(i);
			const old = select.item(i);
			if (old) return void old.replaceWith(option);
			select.length = i;
			select.appendChild(option);
		}
	}
	for (const C of [NodeList, HTMLCollection, RadioNodeList, HTMLFormControlsCollection, HTMLOptionsCollection]) show(C);
	const INDEX = /^(0|[1-9]\d*)$/;
	// `read` lists the elements; asked again once `version` has moved.
	const live = (read, version, target = Object.create(HTMLCollection.prototype)) => {
		let at;
		let list;
		const now = () => {
			const v = version();
			if (v !== at) {
				list = read();
				at = v;
			}
			return list;
		};
		return new Proxy(target, {
			get(t, k, self) {
				if (typeof k !== "string") return Reflect.get(t, k, self);
				if (k === "length") return now().length;
				if (INDEX.test(k)) return now()[k];
				return k in t ? Reflect.get(t, k, self) : (self.namedItem(k) ?? undefined);
			},
			has: (t, k) => k === "length" || (typeof k === "string" && INDEX.test(k) ? Number(k) < now().length : k in t),
			ownKeys: (t) => [...now().keys()].map(String).concat(Reflect.ownKeys(t)),
			getOwnPropertyDescriptor: (t, k) => (typeof k === "string" && INDEX.test(k) && Number(k) < now().length ? { value: now()[k], writable: false, enumerable: true, configurable: true } : Reflect.getOwnPropertyDescriptor(t, k)),
			set: (t, k, v) => (typeof k === "string" && INDEX.test(k) ? (t._put?.(Number(k), v), true) : Reflect.set(t, k, v)),
		});
	};
	L.lists = {
		nodes: (list) => Object.setPrototypeOf(list, NodeList.prototype),
		live,
		controls: () => Object.create(HTMLFormControlsCollection.prototype),
		options: (select) => Object.create(HTMLOptionsCollection.prototype, { _select: { value: select } }),
	};
})();
