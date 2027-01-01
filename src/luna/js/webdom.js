// The rest of Chromium's DOM surface that dom.js does not define: interface
// constants, reflected content attributes, the legacy and newer members of
// TIDAL's Chromium, form-control state and the document's collections.
// Each member does what Chromium's does on a page like TIDAL's. A feature
// Tidalfast cannot have (picture-in-picture, pointer lock, the
// privacy sandbox, XPath, Typed OM, device APIs) stays absent, as in a
// browser without it, so feature detection says no; a method of a feature
// that is here but cannot do one thing (DRM keys, navigating the page)
// fails with NotSupportedError.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const D = L.dom;
	const has = Object.prototype.hasOwnProperty;
	const domErr = (msg, name) => new g.DOMException(msg, name);
	// Adds a member where no level of the prototype chain has it.
	const add = (proto, name, desc) => {
		if (!proto || name in proto) return;
		Object.defineProperty(proto, name, { configurable: true, enumerable: true, ...desc });
	};
	const addFn = (proto, name, fn) => add(proto, name, { value: fn, writable: true, enumerable: false });
	// Defines a member on this prototype over a generic one dom.js keeps
	// lower in the chain (an input's `type`, a button's `tabIndex`).
	const put = (proto, name, desc) => {
		if (!proto) return;
		Object.defineProperty(proto, name, { configurable: true, enumerable: true, ...desc });
	};
	const P = (n) => g[n]?.prototype;

	// ------------------------------------------------------------ constants
	const consts = (targets, map) => {
		for (const t of targets)
			if (t)
				for (const [k, v] of Object.entries(map)) if (!has.call(t, k)) Object.defineProperty(t, k, { value: v, enumerable: true });
	};
	consts([g.Node, P("Node")], { ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, ENTITY_REFERENCE_NODE: 5, ENTITY_NODE: 6, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11, NOTATION_NODE: 12, DOCUMENT_POSITION_DISCONNECTED: 1, DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8, DOCUMENT_POSITION_CONTAINED_BY: 16, DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC: 32 });
	consts([g.Event, P("Event")], { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
	consts([g.KeyboardEvent, P("KeyboardEvent")], { DOM_KEY_LOCATION_STANDARD: 0, DOM_KEY_LOCATION_LEFT: 1, DOM_KEY_LOCATION_RIGHT: 2, DOM_KEY_LOCATION_NUMPAD: 3 });
	consts([g.WheelEvent, P("WheelEvent")], { DOM_DELTA_PIXEL: 0, DOM_DELTA_LINE: 1, DOM_DELTA_PAGE: 2 });
	consts([g.Range, P("Range")], { START_TO_START: 0, START_TO_END: 1, END_TO_END: 2, END_TO_START: 3 });
	consts([g.CSSRule, P("CSSRule")], { STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, MARGIN_RULE: 9, NAMESPACE_RULE: 10, COUNTER_STYLE_RULE: 11, SUPPORTS_RULE: 12, FONT_FEATURE_VALUES_RULE: 14 });
	consts([g.HTMLMediaElement, P("HTMLMediaElement")], { NETWORK_EMPTY: 0, NETWORK_IDLE: 1, NETWORK_LOADING: 2, NETWORK_NO_SOURCE: 3, HAVE_NOTHING: 0, HAVE_METADATA: 1, HAVE_CURRENT_DATA: 2, HAVE_FUTURE_DATA: 3, HAVE_ENOUGH_DATA: 4 });
	consts([g.SVGSVGElement, P("SVGSVGElement")], { SVG_ZOOMANDPAN_UNKNOWN: 0, SVG_ZOOMANDPAN_DISABLE: 1, SVG_ZOOMANDPAN_MAGNIFY: 2 });

	// ------------------------------------------------------------ reflection
	const str = (attr) => ({
		get() {
			return this.getAttribute(attr) ?? "";
		},
		set(v) {
			this.setAttribute(attr, v);
		},
	});
	// ARIA and other nullable strings: null while the attribute is absent.
	const nstr = (attr) => ({
		get() {
			return this.getAttribute(attr);
		},
		set(v) {
			if (v === null) this.removeAttribute(attr);
			else this.setAttribute(attr, v);
		},
	});
	const bool = (attr) => ({
		get() {
			return this.hasAttribute(attr);
		},
		set(v) {
			this.toggleAttribute(attr, !!v);
		},
	});
	const parseIntAttr = (s) => {
		const m = /^\s*([+-]?\d+)/.exec(s ?? "");
		return m ? parseInt(m[1], 10) : NaN;
	};
	// A `long` attribute; `min` is the least value read back (a negative
	// `maxLength` reads as -1) and a setter below it throws IndexSizeError.
	const long = (attr, dflt, min) => ({
		get() {
			const n = parseIntAttr(this.getAttribute(attr));
			return Number.isNaN(n) || (min !== undefined && n < min) ? dflt : n;
		},
		set(v) {
			const n = Math.trunc(Number(v)) || 0;
			if (min !== undefined && n < min) throw domErr(`The value provided (${n}) is negative.`, "IndexSizeError");
			this.setAttribute(attr, String(n));
		},
	});
	const enm = (attr, values, missing, invalid = missing) => ({
		get() {
			const v = this.getAttribute(attr);
			if (v === null) return missing;
			const l = v.toLowerCase();
			return values.includes(l) ? l : invalid;
		},
		set(v) {
			if (v === null && missing === null) this.removeAttribute(attr);
			else this.setAttribute(attr, v);
		},
	});
	const url = (attr) => ({
		get() {
			const v = this.getAttribute(attr);
			if (v === null) return "";
			try {
				return new URL(v, g.location?.href ?? "https://desktop.tidal.com/").href;
			} catch {
				return v;
			}
		},
		set(v) {
			this.setAttribute(attr, v);
		},
	});
	// A DOMTokenList over any attribute (`rel`, `part`, `sandbox`, ...).
	const tokens = (attr, key) => ({
		get() {
			return (this[key] ??= new g.DOMTokenList(this, attr));
		},
		set(v) {
			this.setAttribute(attr, v);
		},
	});
	const reflectAll = (proto, map) => {
		for (const [prop, desc] of Object.entries(map)) add(proto, prop, desc);
	};

	const ARIA = "Atomic AutoComplete Busy BrailleLabel BrailleRoleDescription Checked ColCount ColIndex ColIndexText ColSpan Current Description Disabled Expanded HasPopup Invalid KeyShortcuts Level Live Modal MultiLine MultiSelectable Orientation Placeholder PosInSet ReadOnly Relevant Required RoleDescription RowCount RowIndex RowIndexText RowSpan Selected SetSize Sort ValueMax ValueMin ValueNow ValueText".split(" ");
	const E = P("Element");
	for (const a of ARIA) add(E, `aria${a}`, nstr(`aria-${a.toLowerCase()}`));
	// The element-reference ARIA members: elements whose ids the attribute names.
	for (const [prop, attr, many] of [["ariaActiveDescendantElement", "aria-activedescendant", false], ["ariaControlsElements", "aria-controls", true], ["ariaDescribedByElements", "aria-describedby", true], ["ariaDetailsElements", "aria-details", true], ["ariaErrorMessageElements", "aria-errormessage", true], ["ariaFlowToElements", "aria-flowto", true], ["ariaLabelledByElements", "aria-labelledby", true]])
		add(E, prop, {
			get() {
				const v = this.getAttribute(attr);
				if (v === null) return null;
				const root = this.getRootNode();
				const find = (id) => (root.getElementById ? root.getElementById(id) : g.document.getElementById(id));
				const els = v.split(/\s+/).filter(Boolean).map(find).filter(Boolean);
				return many ? els : (els[0] ?? null);
			},
			set(v) {
				if (v === null || v === undefined) return this.removeAttribute(attr);
				const list = many ? [...v] : [v];
				this.setAttribute(attr, list.map((e) => e.id).filter(Boolean).join(" "));
			},
		});
	// dom.js read these three as "" when absent; Chromium's are null.
	for (const a of ["Label", "Hidden", "Pressed"]) put(E, `aria${a}`, nstr(`aria-${a.toLowerCase()}`));
	reflectAll(E, { part: tokens("part", "_partList"), elementTiming: str("elementtiming") });
	add(E, "currentCSSZoom", {
		get() {
			return 1;
		},
	});
	addFn(E, "webkitRequestFullScreen", function () {
		return this.requestFullscreen?.();
	});
	addFn(E, "setHTMLUnsafe", function (html) {
		this.innerHTML = html;
	});
	addFn(E, "getHTML", function (opts) {
		const inner = this.innerHTML;
		if (!opts?.serializableShadowRoots && !opts?.shadowRoots?.length) return inner;
		const sr = this.shadowRoot;
		const take = sr && (sr.serializable || opts.shadowRoots?.includes(sr));
		return take ? `<template shadowrootmode="${sr.mode}">${sr.innerHTML}</template>${inner}` : inner;
	});

	const HE = P("HTMLElement");
	reflectAll(HE, {
		accessKey: str("accesskey"),
		autocapitalize: str("autocapitalize"),
		autofocus: bool("autofocus"),
		enterKeyHint: enm("enterkeyhint", ["enter", "done", "go", "next", "previous", "search", "send"], ""),
		inert: bool("inert"),
		inputMode: enm("inputmode", ["none", "text", "tel", "url", "email", "numeric", "decimal", "search"], ""),
		nonce: str("nonce"),
		popover: {
			get() {
				const v = this.getAttribute("popover");
				if (v === null) return null;
				const l = v.toLowerCase();
				return l === "" || l === "auto" ? "auto" : l === "hint" ? "hint" : "manual";
			},
			set(v) {
				if (v === null) this.removeAttribute("popover");
				else this.setAttribute("popover", String(v));
			},
		},
		translate: {
			get() {
				for (let n = this; n && n.getAttribute; n = n.parentElement) {
					const v = n.getAttribute("translate");
					if (v !== null) return v.toLowerCase() !== "no";
				}
				return true;
			},
			set(v) {
				this.setAttribute("translate", v ? "yes" : "no");
			},
		},
		spellcheck: {
			get() {
				for (let n = this; n && n.getAttribute; n = n.parentElement) {
					const v = n.getAttribute("spellcheck");
					if (v !== null) return v.toLowerCase() !== "false";
				}
				return true;
			},
			set(v) {
				this.setAttribute("spellcheck", v ? "true" : "false");
			},
		},
		writingSuggestions: {
			get() {
				return this.getAttribute("writingsuggestions")?.toLowerCase() === "false" ? "false" : "true";
			},
			set(v) {
				this.setAttribute("writingsuggestions", v);
			},
		},
		contentEditable: {
			get() {
				const v = this.getAttribute("contenteditable");
				if (v === null) return "inherit";
				const l = v.toLowerCase();
				return l === "" || l === "true" ? "true" : l === "false" ? "false" : l === "plaintext-only" ? "plaintext-only" : "inherit";
			},
			set(v) {
				const l = String(v).toLowerCase();
				if (l === "inherit") this.removeAttribute("contenteditable");
				else if (["true", "false", "plaintext-only"].includes(l)) this.setAttribute("contenteditable", l);
				else throw domErr(`Failed to set the 'contentEditable' property on 'HTMLElement': The value provided ('${v}') is not one of 'true', 'false', 'plaintext-only', or 'inherit'.`, "SyntaxError");
			},
		},
	});

	// Focusable elements are in the tab order by default, others not.
	const FOCUSABLE = (el) => (["button", "input", "select", "textarea", "iframe", "summary"].includes(el.localName) || ((el.localName === "a" || el.localName === "area") && el.hasAttribute("href")) || el.isContentEditable ? 0 : -1);
	put(HE, "tabIndex", {
		get() {
			const n = parseIntAttr(this.getAttribute("tabindex"));
			return Number.isNaN(n) ? FOCUSABLE(this) : n;
		},
		set(v) {
			this.setAttribute("tabindex", String(Math.trunc(Number(v)) || 0));
		},
	});
	put(HE, "isContentEditable", {
		get() {
			for (let n = this; n && n.getAttribute; n = n.parentElement) {
				const v = n.getAttribute("contenteditable");
				if (v === null || v.toLowerCase() === "inherit") continue;
				return v.toLowerCase() !== "false";
			}
			return false;
		},
	});
	// HTML Popover API (`popover` attribute, `showPopover`/`hidePopover`/`togglePopover`).
	const openPopovers = D.openPopovers ?? new Set();
	const openModals = D.openModals ?? new Set();
	const popoverState = (el) => {
		if (!el.hasAttribute("popover")) {
			throw domErr("Not supported on elements that are not popovers.", "NotSupportedError");
		}
		return el.popover;
	};
	addFn(HE, "showPopover", function () {
		const mode = popoverState(this);
		if (!this.isConnected) throw domErr("Invalid on disconnected popover elements.", "InvalidStateError");
		if (this._popoverOpen) return;
		const before = new g.ToggleEvent("beforetoggle", { oldState: "closed", newState: "open", cancelable: true });
		if (!this.dispatchEvent(before) || !this.isConnected || !this.hasAttribute("popover")) return;
		if (mode === "auto") {
			for (const other of [...openPopovers]) {
				if (other !== this && other.popover === "auto" && !other.contains?.(this)) {
					try {
						other.hidePopover();
					} catch {}
				}
			}
		}
		this._popoverOpen = true;
		openPopovers.add(this);
		L.dom?.markDirty?.();
		setTimeout(() => this.dispatchEvent(new g.ToggleEvent("toggle", { oldState: "closed", newState: "open" })), 0);
	});
	addFn(HE, "hidePopover", function () {
		popoverState(this);
		if (!this._popoverOpen) return;
		this.dispatchEvent(new g.ToggleEvent("beforetoggle", { oldState: "open", newState: "closed" }));
		this._popoverOpen = false;
		openPopovers.delete(this);
		L.dom?.markDirty?.();
		setTimeout(() => this.dispatchEvent(new g.ToggleEvent("toggle", { oldState: "open", newState: "closed" })), 0);
	});
	addFn(HE, "togglePopover", function (force) {
		popoverState(this);
		const want =
			force === undefined
				? !this._popoverOpen
				: typeof force === "object" && force !== null
					? force.force === undefined
						? !this._popoverOpen
						: !!force.force
					: !!force;
		if (want) this.showPopover();
		else this.hidePopover();
		return !!this._popoverOpen;
	});

	// ------------------------------------------------------------ form controls
	const FORM_LISTED = "button, fieldset, input, object, output, select, textarea";
	const formOf = (el) => {
		const id = el.getAttribute("form");
		if (id !== null) {
			const f = g.document.getElementById(id);
			return f && f.localName === "form" ? f : null;
		}
		return el.closest?.("form") ?? null;
	};
	const labelsOf = (el) => {
		const root = el.getRootNode();
		const all = root.querySelectorAll ? [...root.querySelectorAll("label")] : [];
		return all.filter((l) => l.control === el);
	};
	// The constraint checks Chromium makes without a layout: missing values,
	// lengths, patterns, number ranges, types and custom messages.
	class ValidityState {
		constructor(el) {
			this._el = el;
		}
		get valueMissing() {
			const el = this._el;
			if (!el.required || el.disabled || el.readOnly) return false;
			if (el.localName === "input" && (el.type === "checkbox" || el.type === "radio")) return !el.checked;
			if (el.localName === "select") return el.selectedIndex < 0 || el.value === "";
			return el.value === "";
		}
		get typeMismatch() {
			const el = this._el;
			if (el.localName !== "input" || el.value === "") return false;
			if (el.type === "email") return !el.value.split(el.multiple ? "," : "\u0000").every((v) => /^[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$/.test(v.trim()));
			if (el.type === "url") return !g.URL.canParse?.(el.value);
			return false;
		}
		get patternMismatch() {
			const el = this._el;
			const p = el.getAttribute?.("pattern");
			if (p === null || p === undefined || el.value === "") return false;
			try {
				return !new RegExp(`^(?:${p})$`, "v").test(el.value);
			} catch {
				return false;
			}
		}
		get tooLong() {
			return false;
		}
		get tooShort() {
			return false;
		}
		get rangeUnderflow() {
			const el = this._el;
			if (el.localName !== "input" || !["number", "range"].includes(el.type) || el.value === "") return false;
			const min = parseFloat(el.getAttribute("min"));
			return !Number.isNaN(min) && Number(el.value) < min;
		}
		get rangeOverflow() {
			const el = this._el;
			if (el.localName !== "input" || !["number", "range"].includes(el.type) || el.value === "") return false;
			const max = parseFloat(el.getAttribute("max"));
			return !Number.isNaN(max) && Number(el.value) > max;
		}
		get stepMismatch() {
			return false;
		}
		get badInput() {
			return false;
		}
		get customError() {
			return (this._el._customValidity ?? "") !== "";
		}
		get valid() {
			return !(this.valueMissing || this.typeMismatch || this.patternMismatch || this.tooLong || this.tooShort || this.rangeUnderflow || this.rangeOverflow || this.stepMismatch || this.badInput || this.customError);
		}
	}
	g.ValidityState = ValidityState;
	const willValidate = (el) => {
		if (el.disabled || el.closest?.("datalist")) return false;
		if (el.localName === "input") return !["hidden", "reset", "button"].includes(el.type) && !el.readOnly;
		if (el.localName === "button") return el.type === "submit";
		if (el.localName === "textarea") return !el.readOnly;
		return ["select", "output"].includes(el.localName) ? el.localName === "select" : false;
	};
	const MESSAGES = { valueMissing: "Please fill out this field.", typeMismatch: "Please enter a valid value.", patternMismatch: "Please match the requested format.", rangeUnderflow: "Value is too low.", rangeOverflow: "Value is too high." };
	const controlMembers = {
		form: {
			get() {
				return formOf(this);
			},
		},
		labels: {
			get() {
				return labelsOf(this);
			},
		},
		validity: {
			get() {
				return (this._validity ??= new ValidityState(this));
			},
		},
		willValidate: {
			get() {
				return willValidate(this);
			},
		},
		validationMessage: {
			get() {
				if (!willValidate(this)) return "";
				if (this._customValidity) return this._customValidity;
				const v = this.validity;
				for (const k of Object.keys(MESSAGES)) if (v[k]) return MESSAGES[k];
				return "";
			},
		},
	};
	const controlMethods = {
		checkValidity() {
			if (!willValidate(this) || this.validity.valid) return true;
			this.dispatchEvent(new g.Event("invalid", { cancelable: true }));
			return false;
		},
		reportValidity() {
			return this.checkValidity();
		},
		setCustomValidity(msg) {
			this._customValidity = String(msg ?? "");
		},
	};
	const formAttrs = { formAction: url("formaction"), formEnctype: enm("formenctype", ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"], "", "application/x-www-form-urlencoded"), formMethod: enm("formmethod", ["get", "post", "dialog"], "", "get"), formNoValidate: bool("formnovalidate"), formTarget: str("formtarget") };
	for (const n of ["HTMLInputElement", "HTMLButtonElement", "HTMLSelectElement", "HTMLTextAreaElement"]) {
		reflectAll(P(n), controlMembers);
		for (const [k, f] of Object.entries(controlMethods)) addFn(P(n), k, f);
	}
	for (const n of ["HTMLInputElement", "HTMLButtonElement"]) reflectAll(P(n), formAttrs);
	const INPUT_TYPES = ["hidden", "text", "search", "tel", "url", "email", "password", "date", "month", "week", "time", "datetime-local", "number", "range", "color", "checkbox", "radio", "file", "submit", "image", "reset", "button"];
	put(P("HTMLInputElement"), "type", enm("type", INPUT_TYPES, "text", "text"));
	put(P("HTMLButtonElement"), "type", enm("type", ["submit", "reset", "button"], "submit", "submit"));
	// A slider holds a number between its ends, on one of its steps.
	const inRange = (el, v) => {
		const attr = (k, other) => {
			const n = parseFloat(el.getAttribute(k) ?? "");
			return Number.isFinite(n) ? n : other;
		};
		const [min, max] = [attr("min", 0), attr("max", 100)];
		let n = v === "" ? NaN : Number(v);
		if (!Number.isFinite(n)) n = max < min ? min : min + (max - min) / 2;
		n = Math.max(min, Math.min(n, max));
		const step = el.getAttribute("step") === "any" ? 0 : attr("step", 1) > 0 ? attr("step", 1) : 1;
		// Without what binary fractions add or lose: 0.1 + 29 * 0.1 is over 3,
		// and a slider from 0.1 to 3 could not be set to its end.
		const exact = (x) => Number(x.toFixed(10));
		if (step) {
			const steps = Math.round(exact((n - min) / step));
			n = min + (steps > 0 && exact(min + steps * step) > max ? steps - 1 : steps) * step;
		}
		return String(exact(n));
	};
	// A checkbox's or radio's value is "on" without the attribute.
	const inputValue = Object.getOwnPropertyDescriptor(E, "value") ?? Object.getOwnPropertyDescriptor(HE, "value");
	if (inputValue)
		put(P("HTMLInputElement"), "value", {
			get() {
				if ((this.type === "checkbox" || this.type === "radio") && this._value === undefined && this._hostValue === undefined) return this.getAttribute("value") ?? "on";
				const v = inputValue.get.call(this);
				// Value sanitization: a number field holds a valid number or nothing.
				if (this.type === "number" && v !== "" && !/^-?(\d+|\d*\.\d+)([eE][+-]?\d+)?$/.test(v)) return "";
				return this.type === "range" ? inRange(this, v) : v;
			},
			set(v) {
				if (this.type === "file" && String(v ?? "") === "") this._files = null;
				inputValue.set.call(this, v);
			},
		});
	reflectAll(P("HTMLInputElement"), {
		accept: str("accept"),
		autocomplete: str("autocomplete"),
		defaultChecked: bool("checked"),
		defaultValue: str("value"),
		dirName: str("dirname"),
		maxLength: long("maxlength", -1, 0),
		minLength: long("minlength", -1, 0),
		multiple: bool("multiple"),
		pattern: str("pattern"),
		readOnly: bool("readonly"),
		required: bool("required"),
		size: long("size", 20, 1),
		align: str("align"),
		useMap: str("usemap"),
		webkitdirectory: bool("webkitdirectory"),
		incremental: bool("incremental"),
		indeterminate: {
			get() {
				return !!this._indeterminate;
			},
			set(v) {
				this._indeterminate = !!v;
			},
		},
		files: {
			get() {
				return this.type === "file" ? (this._files ?? Object.assign([], { item(i) { return this[i] ?? null; } })) : null;
			},
			set(v) {
				if (this.type === "file" && v) this._files = v;
			},
		},
		list: {
			get() {
				const id = this.getAttribute("list");
				const el = id ? g.document.getElementById(id) : null;
				return el && el.localName === "datalist" ? el : null;
			},
		},
		valueAsDate: {
			get() {
				if (!["date", "month", "week", "time", "datetime-local"].includes(this.type) || this.value === "") return null;
				const d = new Date(this.type === "time" ? `1970-01-01T${this.value}Z` : `${this.value}${this.value.length <= 10 ? "T00:00:00Z" : "Z"}`);
				return Number.isNaN(d.getTime()) ? null : d;
			},
			set(d) {
				if (d === null) return void (this.value = "");
				if (!(d instanceof Date)) throw new TypeError("Failed to set the 'valueAsDate' property on 'HTMLInputElement': The provided value is not a Date.");
				const iso = d.toISOString();
				this.value = this.type === "time" ? iso.slice(11, 16) : this.type === "month" ? iso.slice(0, 7) : this.type === "datetime-local" ? iso.slice(0, 16) : iso.slice(0, 10);
			},
		},
	});
	// The text selection of an input or textarea: kept per control (the
	// caret itself is the app's while a host field has focus).
	const TEXT_TYPES = ["text", "search", "url", "tel", "password"];
	const selectable = (el) => el.localName === "textarea" || TEXT_TYPES.includes(el.type);
	for (const n of ["HTMLInputElement", "HTMLTextAreaElement"]) {
		const proto = P(n);
		const sel = (el) => (el._sel ??= { start: el.value.length, end: el.value.length, dir: "none" });
		const guard = (el, what) => {
			if (!selectable(el)) throw domErr(`Failed to read the '${what}' property from '${n}': The input element's type ('${el.type}') does not support selection.`, "InvalidStateError");
		};
		for (const [k, f] of [["selectionStart", "start"], ["selectionEnd", "end"]])
			add(proto, k, {
				get() {
					if (!selectable(this)) return null;
					const s = sel(this);
					return Math.min(s[f], this.value.length);
				},
				set(v) {
					guard(this, k);
					const s = sel(this);
					s[f] = Math.max(0, Math.min(Number(v) || 0, this.value.length));
					if (s.start > s.end) f === "start" ? (s.end = s.start) : (s.start = s.end);
				},
			});
		add(proto, "selectionDirection", {
			get() {
				return selectable(this) ? sel(this).dir : null;
			},
			set(v) {
				guard(this, "selectionDirection");
				sel(this).dir = ["forward", "backward"].includes(v) ? v : "none";
			},
		});
		// dom.js's setSelectionRange/setRangeText did nothing.
		Object.defineProperty(proto, "setSelectionRange", {
			value(start, end, dir = "none") {
				guard(this, "setSelectionRange");
				const len = this.value.length;
				const s = sel(this);
				s.end = Math.max(0, Math.min(Number(end) || 0, len));
				s.start = Math.min(Math.max(0, Number(start) || 0), s.end);
				s.dir = ["forward", "backward"].includes(dir) ? dir : "none";
			},
			writable: true,
			configurable: true,
		});
		Object.defineProperty(proto, "setRangeText", {
			value(text, start, end, mode = "preserve") {
				guard(this, "setRangeText");
				const s = sel(this);
				const v = this.value;
				start = start === undefined ? s.start : Math.min(Number(start) || 0, v.length);
				end = end === undefined ? s.end : Math.min(Number(end) || 0, v.length);
				if (start > end) throw domErr("The provided start value is larger than the provided end value.", "IndexSizeError");
				text = String(text);
				this.value = v.slice(0, start) + text + v.slice(end);
				const newEnd = start + text.length;
				if (mode === "select") Object.assign(s, { start, end: newEnd });
				else if (mode === "start") Object.assign(s, { start, end: start });
				else if (mode === "end") Object.assign(s, { start: newEnd, end: newEnd });
				else {
					const delta = text.length - (end - start);
					const fix = (p) => (p > end ? p + delta : p > start ? start : p);
					Object.assign(s, { start: fix(s.start), end: fix(s.end) });
				}
			},
			writable: true,
			configurable: true,
		});
		const { select } = proto;
		put(proto, "select", {
			value() {
				select?.call(this);
				if (selectable(this)) Object.assign(sel(this), { start: 0, end: this.value.length, dir: "none" });
			},
			writable: true,
			enumerable: false,
		});
	}
	// Number inputs step as Chromium's do.
	const stepBy = (el, n, dir) => {
		if (!["number", "range", "date", "time", "month", "week", "datetime-local"].includes(el.type)) throw domErr("This form element is not steppable.", "InvalidStateError");
		const step = el.getAttribute("step") === "any" ? NaN : parseFloat(el.getAttribute("step") ?? "1") || 1;
		if (Number.isNaN(step)) throw domErr("This form element does not have an allowed value step.", "InvalidStateError");
		let v = Number(el.value || 0) + dir * step * (n === undefined ? 1 : Math.trunc(n));
		const min = parseFloat(el.getAttribute("min")), max = parseFloat(el.getAttribute("max"));
		if (!Number.isNaN(min) && v < min) v = min;
		if (!Number.isNaN(max) && v > max) v = max;
		el.value = String(v);
	};
	addFn(P("HTMLInputElement"), "stepUp", function (n) {
		stepBy(this, n, 1);
	});
	addFn(P("HTMLInputElement"), "stepDown", function (n) {
		stepBy(this, n, -1);
	});
	// `<input type="file">.click()` / `showPicker()`: open the host's native
	// file dialog, populate `files` with real `File` objects, and dispatch
	// `input` + `change` (or `cancel` when dismissed).
	const parseAcceptFilters = (accept) => {
		if (!accept || typeof accept !== "string") return [];
		const exts = [];
		const push = (...xs) => {
			for (const x of xs) if (!exts.includes(x)) exts.push(x);
		};
		for (const raw of accept.split(",")) {
			const tok = raw.trim().toLowerCase();
			if (!tok) continue;
			if (tok === "image/*") push("png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "avif", "ico");
			else if (tok === "audio/*") push("mp3", "flac", "wav", "ogg", "m4a", "aac", "opus");
			else if (tok === "video/*") push("mp4", "webm", "mkv", "mov");
			else if (tok.startsWith(".")) push(tok.slice(1));
			else if (tok === "image/jpeg") push("jpg", "jpeg");
			else if (tok === "image/png") push("png");
			else if (tok === "image/webp") push("webp");
			else if (tok === "image/gif") push("gif");
			else if (tok === "image/svg+xml") push("svg");
			else if (tok === "image/avif") push("avif");
			else if (tok === "application/json") push("json");
			else if (tok === "text/css") push("css");
			else if (tok === "text/plain") push("txt");
			else if (tok.includes("/")) {
				const sub = tok.split("/")[1]?.replace(/^\w+\+/, "");
				if (sub && sub !== "*") push(sub);
			}
		}
		return exts.length > 0 ? [{ name: "Accepted files", extensions: exts }] : [];
	};
	const openFilePicker = (input) => {
		if (typeof L.fileDialog !== "function") return;
		const filters = parseAcceptFilters(input.getAttribute("accept") ?? "");
		const properties = input.multiple ? ["openFile", "multiSelections"] : ["openFile"];
		L.fileDialog("open", { filters, properties, __readFiles: true })
			.then((res) => {
				if (!res || res.canceled || !Array.isArray(res.files) || res.files.length === 0) {
					input.dispatchEvent(new g.Event("cancel", { bubbles: false }));
					return;
				}
				const picked = res.files.map((f) => new g.File([L.b64dec(f.data)], f.name, { type: f.type, lastModified: f.lastModified }));
				input._files = new g.FileList(MAKE, picked);
				input._value = `C:\\fakepath\\${picked[0].name}`;
				input.dispatchEvent(new g.Event("input", { bubbles: true }));
				input.dispatchEvent(new g.Event("change", { bubbles: true }));
			})
			.catch((err) => L.reportError?.(err));
	};
	const baseInputClick = P("Element")?.click;
	if (baseInputClick) {
		put(P("HTMLInputElement"), "click", {
			value: function click() {
				if (this.type === "file" && this._hostKey === undefined) {
					if (this.disabled) return;
					const ev = new g.MouseEvent("click", { bubbles: true, cancelable: true });
					if (this.dispatchEvent(ev)) openFilePicker(this);
					return;
				}
				baseInputClick.call(this);
			},
			writable: true,
			enumerable: false,
		});
	}
	addFn(P("HTMLInputElement"), "showPicker", function showPicker() {
		if (this.disabled || this.readOnly) {
			throw domErr("Failed to execute 'showPicker' on 'HTMLInputElement': The control is disabled or read-only.", "InvalidStateError");
		}
		if (this.type === "file" && this._hostKey === undefined) {
			openFilePicker(this);
		}
	});
	if (inputValue) put(P("HTMLTextAreaElement"), "value", inputValue);
	put(P("HTMLTextAreaElement"), "type", {
		get() {
			return "textarea";
		},
	});
	reflectAll(P("HTMLTextAreaElement"), {
		autocomplete: str("autocomplete"),
		cols: long("cols", 20, 1),
		rows: long("rows", 2, 1),
		wrap: str("wrap"),
		dirName: str("dirname"),
		maxLength: long("maxlength", -1, 0),
		minLength: long("minlength", -1, 0),
		readOnly: bool("readonly"),
		required: bool("required"),
		defaultValue: {
			get() {
				return this.textContent;
			},
			set(v) {
				this.textContent = v;
			},
		},
		textLength: {
			get() {
				return this.value.length;
			},
		},
	});

	// select and option: an option's selectedness is its own state (the
	// `selected` attribute is its default), as in a browser.
	const optionsOf = (s) => [...s.querySelectorAll("option")];
	const selectedness = (o) => (o._selected !== undefined ? o._selected : o.hasAttribute("selected"));
	const selectOf = (o) => o.closest?.("select") ?? null;
	const SelP = P("HTMLSelectElement");
	const selIndex = (s) => {
		const opts = optionsOf(s);
		const i = s.multiple ? opts.findIndex(selectedness) : opts.findLastIndex(selectedness);
		if (i >= 0 || s.multiple || (Number(s.getAttribute("size")) || 0) > 1) return i;
		// A script's pick of none holds until the options change; otherwise a
		// single-line select shows its first option.
		if (s._picked && s._picked.length === opts.length && s._picked.every((o, k) => o === opts[k])) return i;
		return opts.findIndex((o) => !o.disabled);
	};
	const pick = (s, i) => {
		const opts = optionsOf(s);
		opts.forEach((o, k) => (o._selected = k === i));
		s._picked = opts;
		s._value = undefined;
		s._hostValue = undefined;
		(D.markFormState ?? D.markDirty)?.(s);
	};
	Object.defineProperty(SelP, "selectedIndex", {
		get() {
			if (this._hostValue !== undefined) return optionsOf(this).findIndex((o) => o.value === this._hostValue);
			return selIndex(this);
		},
		set(i) {
			pick(this, Number(i));
		},
		configurable: true,
	});
	Object.defineProperty(SelP, "value", {
		get() {
			if (this._hostValue !== undefined) return this._hostValue;
			const o = optionsOf(this)[selIndex(this)];
			return o ? o.value : "";
		},
		set(v) {
			v = String(v ?? "");
			pick(this, optionsOf(this).findIndex((o) => o.value === v));
		},
		configurable: true,
	});
	reflectAll(SelP, {
		autocomplete: str("autocomplete"),
		multiple: bool("multiple"),
		required: bool("required"),
		size: long("size", 0, 0),
		length: {
			get() {
				return optionsOf(this).length;
			},
			set(n) {
				const opts = optionsOf(this);
				for (let i = opts.length; i < n; i++) this.appendChild(g.document.createElement("option"));
				for (let i = opts.length - 1; i >= n; i--) opts[i].remove();
			},
		},
		options: {
			get() {
				return (this._optionList ??= D.liveList(() => optionsOf(this), L.lists.options(this)));
			},
		},
		selectedOptions: {
			get() {
				const all = optionsOf(this);
				return L.lists.live(() => (this.multiple ? all.filter(selectedness) : [all[this.selectedIndex]].filter(Boolean)), () => 0);
			},
		},
	});
	put(SelP, "remove", {
		value(i) {
			if (arguments.length === 0) return void g.Element.prototype.remove.call(this);
			optionsOf(this)[Number(i)]?.remove();
		},
		writable: true,
	});
	put(SelP, "type", {
		get() {
			return this.multiple ? "select-multiple" : "select-one";
		},
	});
	addFn(SelP, "item", function (i) {
		return optionsOf(this)[i] ?? null;
	});
	addFn(SelP, "namedItem", function (n) {
		return optionsOf(this).find((o) => o.id === n || o.getAttribute("name") === n) ?? null;
	});
	addFn(SelP, "add", function (el, before) {
		const ref = typeof before === "number" ? optionsOf(this)[before] : before;
		if (ref && ref.parentNode) ref.parentNode.insertBefore(el, ref);
		else this.appendChild(el);
	});
	const OptP = P("HTMLOptionElement");
	const collapse = (s) => s.replace(/[\t\n\f\r ]+/g, " ").trim();
	reflectAll(OptP, {
		defaultSelected: bool("selected"),
		label: {
			get() {
				return this.getAttribute("label") ?? this.text;
			},
			set(v) {
				this.setAttribute("label", v);
			},
		},
		text: {
			get() {
				return collapse(this.textContent);
			},
			set(v) {
				this.textContent = v;
			},
		},
		index: {
			get() {
				const s = selectOf(this);
				return s ? optionsOf(s).indexOf(this) : 0;
			},
		},
		selected: {
			get() {
				const s = selectOf(this);
				return s && !s.multiple ? optionsOf(s)[s.selectedIndex] === this : selectedness(this);
			},
			set(v) {
				const s = selectOf(this);
				if (v && s && !s.multiple) pick(s, optionsOf(s).indexOf(this));
				else this._selected = !!v;
			},
		},
		form: {
			get() {
				const s = selectOf(this);
				return s ? formOf(s) : null;
			},
		},
	});
	// An option's value is its text when it has no value attribute.
	Object.defineProperty(OptP, "value", {
		get() {
			return this.getAttribute("value") ?? collapse(this.textContent);
		},
		set(v) {
			this.setAttribute("value", v);
		},
		configurable: true,
	});
	reflectAll(P("HTMLButtonElement"), { command: str("command") });
	reflectAll(P("HTMLLabelElement"), {
		form: {
			get() {
				const c = this.control;
				return c ? c.form : null;
			},
		},
		control: {
			get() {
				const id = this.getAttribute("for");
				if (id !== null) {
					const el = this.getRootNode().getElementById?.(id) ?? g.document.getElementById(id);
					return el && ["button", "input", "meter", "output", "progress", "select", "textarea"].includes(el.localName) && !(el.localName === "input" && el.type === "hidden") ? el : null;
				}
				return this.querySelector("button, input:not([type=hidden]), meter, output, progress, select, textarea");
			},
		},
	});
	const FormP = P("HTMLFormElement");
	const listed = (f) => {
		const inside = [...f.querySelectorAll(FORM_LISTED)].filter((e) => e.getAttribute("form") === null || formOf(e) === f);
		const outside = f.id ? [...g.document.querySelectorAll(`[form="${CSS.escape(f.id)}"]`)].filter((e) => !f.contains(e)) : [];
		return inside.concat(outside).filter((e) => !(e.localName === "input" && e.type === "image"));
	};
	reflectAll(FormP, {
		acceptCharset: str("accept-charset"),
		action: url("action"),
		autocomplete: enm("autocomplete", ["on", "off"], "on"),
		enctype: enm("enctype", ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"], "application/x-www-form-urlencoded"),
		encoding: enm("enctype", ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"], "application/x-www-form-urlencoded"),
		method: enm("method", ["get", "post", "dialog"], "get"),
		noValidate: bool("novalidate"),
		relList: tokens("rel", "_relList"),
		elements: {
			get() {
				return (this._elementList ??= D.liveList(() => listed(this), L.lists.controls()));
			},
		},
		length: {
			get() {
				return listed(this).length;
			},
		},
	});
	// `form.city`: the field of that name, where a form has no member of it.
	Object.setPrototypeOf(
		FormP,
		new Proxy(Object.create(Object.getPrototypeOf(FormP)), {
			get(t, k, form) {
				if (typeof k !== "string" || k in t || k.startsWith("_") || !(form instanceof g.HTMLFormElement)) return Reflect.get(t, k, form);
				return form.elements.namedItem(k) ?? undefined;
			},
		}),
	);
	// action reads the document's address when the attribute is absent.
	Object.defineProperty(FormP, "action", { ...url("action"), get() {
		return this.getAttribute("action") === null ? (g.location?.href ?? "") : url("action").get.call(this);
	}, configurable: true });
	addFn(FormP, "checkValidity", function () {
		let ok = true;
		for (const e of listed(this)) if (e.checkValidity && !e.checkValidity()) ok = false;
		return ok;
	});
	addFn(FormP, "reportValidity", function () {
		return this.checkValidity();
	});
	addFn(FormP, "reset", function () {
		if (!this.dispatchEvent(new g.Event("reset", { bubbles: true, cancelable: true }))) return;
		for (const e of listed(this)) {
			e._value = undefined;
			e._checked = undefined;
			if (e.localName === "select") {
				e._picked = null;
				for (const o of optionsOf(e)) o._selected = undefined;
			}
		}
		(D.markFormState ?? D.markDirty)?.(this);
	});
	// Submitting navigates the page in a browser; Tidalfast's page is the
	// app and cannot be navigated. A plugin hears `submit` (requestSubmit)
	// and handles it, as TIDAL's own forms do.
	addFn(FormP, "requestSubmit", function (submitter) {
		if (submitter !== undefined && submitter !== null && (submitter.form !== this || !["submit", "image"].includes(submitter.type))) throw new TypeError("Failed to execute 'requestSubmit' on 'HTMLFormElement': The specified element is not a submit button.");
		if (!this.noValidate && !submitter?.formNoValidate && !this.checkValidity()) return;
		const ev = new (g.SubmitEvent ?? g.Event)("submit", { bubbles: true, cancelable: true, submitter: submitter ?? null });
		if (!this.dispatchEvent(ev)) return;
		// One in a dialog closes it with the button's value.
		if ((submitter?.hasAttribute("formmethod") ? submitter.formMethod : this.method) === "dialog") return void this.closest("dialog")?.close(submitter?.value);
		L.warn?.("a form was submitted with nothing to receive it (Tidalfast's page cannot navigate)");
	});
	// Enter in a one-line field: the form's first submit button is clicked,
	// or a form without one sent when it has no other such field.
	const BLOCKS_SUBMIT = /^(text|search|tel|url|email|password|date|month|week|time|datetime-local|number)$/;
	D.submitByEnter = (el) => {
		const form = el.form;
		if (!form) return;
		const fields = listed(form);
		const button = fields.find((e) => (e.localName === "button" || e.localName === "input") && e.type === "submit");
		if (button) button.click();
		else if (fields.filter((e) => e.localName === "input" && BLOCKS_SUBMIT.test(e.type)).length < 2) form.requestSubmit();
	};
	addFn(FormP, "submit", function () {
		throw domErr("Failed to execute 'submit' on 'HTMLFormElement': Tidalfast's page cannot be navigated.", "NotSupportedError");
	});
	g.SubmitEvent ??= class SubmitEvent extends g.Event {
		constructor(t, i = {}) {
			super(t, i);
			this.submitter = i.submitter ?? null;
		}
	};
	g.FormDataEvent ??= class FormDataEvent extends g.Event {
		constructor(t, i) {
			if (!i || !(i.formData instanceof g.FormData)) throw new TypeError("Failed to construct 'FormDataEvent': required member formData is undefined.");
			super(t, i);
			this.formData = i.formData;
		}
	};

	// dialog: open is the attribute; show/close fire as Chromium's do.
	const DlgP = P("HTMLDialogElement");
	reflectAll(DlgP, {
		open: bool("open"),
		returnValue: {
			get() {
				return this._returnValue ?? "";
			},
			set(v) {
				this._returnValue = String(v);
			},
		},
		closedBy: enm("closedby", ["any", "closerequest", "none"], "auto", "auto"),
	});
	addFn(DlgP, "show", function () {
		if (this.hasAttribute("open")) {
			if (this._modal) throw domErr("The dialog is already open as a modal dialog.", "InvalidStateError");
			return;
		}
		this.setAttribute("open", "");
	});
	addFn(DlgP, "showModal", function () {
		if (this.hasAttribute("open")) {
			if (this._modal) return;
			throw domErr("Failed to execute 'showModal' on 'HTMLDialogElement': The element already has an 'open' attribute, and therefore cannot be opened modally.", "InvalidStateError");
		}
		if (!this.isConnected) throw domErr("Failed to execute 'showModal' on 'HTMLDialogElement': The element is not in a Document.", "InvalidStateError");
		this._modal = true;
		openModals.add(this);
		this.setAttribute("open", "");
	});
	addFn(DlgP, "close", function (rv) {
		if (!this.hasAttribute("open")) return;
		this.removeAttribute("open");
		this._modal = false;
		openModals.delete(this);
		if (rv !== undefined) this._returnValue = String(rv);
		setTimeout(() => this.dispatchEvent(new g.Event("close")), 0);
	});
	addFn(DlgP, "requestClose", function (rv) {
		if (!this.hasAttribute("open")) return;
		if (this.dispatchEvent(new g.Event("cancel", { cancelable: true }))) this.close(rv);
	});

	// ------------------------------------------------------------ other elements
	const urlPart = (part) => ({
		get() {
			const v = this.getAttribute("href");
			if (v === null) return "";
			try {
				return new URL(v, g.location?.href ?? "https://desktop.tidal.com/")[part];
			} catch {
				return part === "href" ? v : "";
			}
		},
		set(nv) {
			const v = this.getAttribute("href");
			try {
				const u = new URL(v ?? "", g.location?.href ?? "https://desktop.tidal.com/");
				u[part] = nv;
				this.setAttribute("href", u.href);
			} catch {}
		},
	});
	const AP = P("HTMLAnchorElement");
	reflectAll(AP, { download: str("download"), ping: str("ping"), hreflang: str("hreflang"), referrerPolicy: str("referrerpolicy"), coords: str("coords"), charset: str("charset"), rev: str("rev"), shape: str("shape"), relList: tokens("rel", "_relList") });
	// A link as text is where it goes.
	Object.defineProperty(AP, "toString", {
		configurable: true,
		writable: true,
		value() {
			return this.href;
		},
	});
	put(AP, "text", {
		get() {
			return this.textContent;
		},
		set(v) {
			this.textContent = v;
		},
	});
	for (const part of ["protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"]) add(AP, part, urlPart(part));
	add(AP, "origin", {
		get() {
			return urlPart("origin").get.call(this);
		},
	});
	const crossOrigin = enm("crossorigin", ["anonymous", "use-credentials"], null, "anonymous");
	const fetchPriority = enm("fetchpriority", ["high", "low", "auto"], "auto", "auto");
	const ImgP = P("HTMLImageElement");
	reflectAll(ImgP, { crossOrigin, useMap: str("usemap"), isMap: bool("ismap"), referrerPolicy: str("referrerpolicy"), decoding: enm("decoding", ["sync", "async", "auto"], "auto", "auto"), fetchPriority, lowsrc: url("lowsrc"), align: str("align"), hspace: long("hspace", 0, 0), vspace: long("vspace", 0, 0), longDesc: url("longdesc"), border: str("border") });
	for (const k of ["x", "y"])
		add(ImgP, k, {
			get() {
				const r = this._laidRect();
				return Math.round(k === "x" ? r.left + (g.scrollX ?? 0) : r.top + (g.scrollY ?? 0));
			},
		});
	const LinkP = P("HTMLLinkElement");
	reflectAll(LinkP, { crossOrigin, relList: tokens("rel", "_relList"), media: str("media"), hreflang: str("hreflang"), as: str("as"), referrerPolicy: str("referrerpolicy"), sizes: tokens("sizes", "_sizesList"), fetchPriority, imageSrcset: str("imagesrcset"), imageSizes: str("imagesizes"), charset: str("charset"), rev: str("rev"), integrity: str("integrity"), blocking: tokens("blocking", "_blockingList") });
	add(LinkP, "sheet", {
		get() {
			return L.css?.sheetOf?.(this) ?? null;
		},
	});
	reflectAll(P("HTMLStyleElement"), { media: str("media"), blocking: tokens("blocking", "_blockingList") });
	const ScrP = P("HTMLScriptElement");
	reflectAll(ScrP, { noModule: bool("nomodule"), charset: str("charset"), async: bool("async"), defer: bool("defer"), crossOrigin, referrerPolicy: str("referrerpolicy"), fetchPriority, event: str("event"), integrity: str("integrity"), blocking: tokens("blocking", "_blockingList"), attributionSrc: str("attributionsrc") });
	put(ScrP, "text", {
		get() {
			return this.childNodes.filter((n) => n.nodeType === 3).map((n) => n.data).join("");
		},
		set(v) {
			this.textContent = v;
		},
	});
	if (g.HTMLScriptElement && !has.call(g.HTMLScriptElement, "supports")) g.HTMLScriptElement.supports = (t) => ["classic", "module", "importmap", "speculationrules"].includes(String(t));
	const IfrP = P("HTMLIFrameElement");
	reflectAll(IfrP, { srcdoc: str("srcdoc"), sandbox: tokens("sandbox", "_sandboxList"), allowFullscreen: bool("allowfullscreen"), referrerPolicy: str("referrerpolicy"), allow: str("allow"), loading: enm("loading", ["lazy", "eager"], "eager", "eager"), align: str("align"), scrolling: str("scrolling"), frameBorder: str("frameborder"), longDesc: url("longdesc"), marginHeight: str("marginheight"), marginWidth: str("marginwidth"), credentialless: bool("credentialless") });
	// A frame's page is not drawn here (no web engine): an iframe has no
	// document or window, as one that has not loaded.
	add(IfrP, "contentDocument", { get: () => null });
	add(IfrP, "contentWindow", { get: () => null });
	addFn(IfrP, "getSVGDocument", () => null);
	reflectAll(P("HTMLTemplateElement"), { shadowRootMode: enm("shadowrootmode", ["open", "closed"], "", ""), shadowRootDelegatesFocus: bool("shadowrootdelegatesfocus"), shadowRootClonable: bool("shadowrootclonable"), shadowRootSerializable: bool("shadowrootserializable") });
	for (const n of ["HTMLDivElement", "HTMLParagraphElement", "HTMLHeadingElement"]) add(P(n), "align", str("align"));
	add(P("HTMLUListElement"), "compact", bool("compact"));
	add(P("HTMLHtmlElement"), "version", str("version"));
	reflectAll(P("HTMLBodyElement"), { text: str("text"), link: str("link"), vLink: str("vlink"), aLink: str("alink"), bgColor: str("bgcolor"), background: str("background") });
	// The body's window handlers are the window's.
	for (const t of ["afterprint", "beforeprint", "beforeunload", "hashchange", "languagechange", "message", "messageerror", "offline", "online", "pagehide", "pageshow", "popstate", "rejectionhandled", "storage", "unhandledrejection", "unload", "gamepadconnected", "gamepaddisconnected"])
		Object.defineProperty(P("HTMLBodyElement"), `on${t}`, {
			get() {
				return g[`on${t}`] ?? null;
			},
			set(v) {
				g[`on${t}`] = v;
			},
			configurable: true,
		});

	// media elements: the attributes, and TimeRanges of what is known.
	class TimeRanges {
		constructor(r = []) {
			this._r = r;
		}
		get length() {
			return this._r.length;
		}
		start(i) {
			if (i >= this._r.length) throw domErr(`The index provided (${i}) is greater than or equal to the maximum bound (${this._r.length}).`, "IndexSizeError");
			return this._r[i][0];
		}
		end(i) {
			if (i >= this._r.length) throw domErr(`The index provided (${i}) is greater than or equal to the maximum bound (${this._r.length}).`, "IndexSizeError");
			return this._r[i][1];
		}
	}
	g.TimeRanges ??= TimeRanges;
	const MP = P("HTMLMediaElement");
	reflectAll(MP, {
		crossOrigin,
		preload: enm("preload", ["none", "metadata", "auto"], "metadata", "auto"),
		autoplay: bool("autoplay"),
		loop: bool("loop"),
		controls: bool("controls"),
		defaultMuted: bool("muted"),
		disableRemotePlayback: bool("disableremoteplayback"),
		controlsList: tokens("controlslist", "_controlsList"),
		preservesPitch: {
			get() {
				return this._preservesPitch ?? true;
			},
			set(v) {
				this._preservesPitch = !!v;
			},
		},
		defaultPlaybackRate: {
			get() {
				return this._defaultRate ?? 1;
			},
			set(v) {
				this._defaultRate = Number(v);
			},
		},
		networkState: {
			get() {
				return !this.getAttribute("src") && !this.querySelector?.("source") ? 0 : this.readyState >= 4 ? 1 : 2;
			},
		},
		seeking: {
			get() {
				return !!this._seeking;
			},
		},
		buffered: {
			get() {
				const d = this.duration;
				return new TimeRanges(this.readyState >= 1 && Number.isFinite(d) ? [[0, d]] : []);
			},
		},
		seekable: {
			get() {
				const d = this.duration;
				return new TimeRanges(this.readyState >= 1 && Number.isFinite(d) ? [[0, d]] : []);
			},
		},
		played: {
			get() {
				return new TimeRanges(this.currentTime > 0 ? [[0, this.currentTime]] : []);
			},
		},
		srcObject: {
			get() {
				return this._srcObject ?? null;
			},
			set(v) {
				if (v !== null && v !== undefined) throw new TypeError("Failed to set the 'srcObject' property on 'HTMLMediaElement': media streams are not available.");
				this._srcObject = null;
			},
		},
		sinkId: {
			get() {
				return "";
			},
		},
		mediaKeys: {
			get() {
				return null;
			},
		},
		textTracks: {
			get() {
				return (this._textTracks ??= Object.assign([], { getTrackById: () => null, onaddtrack: null, onremovetrack: null, onchange: null }));
			},
		},
	});
	// Output goes to the app's device; another one cannot be picked.
	addFn(MP, "setSinkId", function (id) {
		return id === "" || id === "default" ? Promise.resolve() : Promise.reject(domErr("Requested device not found", "NotFoundError"));
	});
	// Never DRM (project rule): no key system is available.
	addFn(MP, "setMediaKeys", function (k) {
		return k === null ? Promise.resolve() : Promise.reject(domErr("No key system is available.", "NotSupportedError"));
	});
	reflectAll(P("HTMLVideoElement"), { poster: url("poster"), disablePictureInPicture: bool("disablepictureinpicture") });

	// tables: rows, sections and cells as the HTML table model has them.
	const TabP = P("HTMLTableElement");
	const kids = (el, names) => el.childNodes.filter((n) => n.nodeType === 1 && names.includes(n.localName));
	reflectAll(TabP, {
		align: str("align"),
		border: str("border"),
		frame: str("frame"),
		rules: str("rules"),
		summary: str("summary"),
		bgColor: str("bgcolor"),
		cellPadding: str("cellpadding"),
		cellSpacing: str("cellspacing"),
		caption: {
			get() {
				return kids(this, ["caption"])[0] ?? null;
			},
			set(c) {
				this.deleteCaption();
				if (c) this.insertBefore(c, this.firstChild);
			},
		},
		tHead: {
			get() {
				return kids(this, ["thead"])[0] ?? null;
			},
			set(h) {
				this.deleteTHead();
				if (h) this.insertBefore(h, kids(this, ["tbody", "tfoot", "tr"])[0] ?? null);
			},
		},
		tFoot: {
			get() {
				return kids(this, ["tfoot"])[0] ?? null;
			},
			set(f) {
				this.deleteTFoot();
				if (f) this.appendChild(f);
			},
		},
		tBodies: {
			get() {
				return kids(this, ["tbody"]);
			},
		},
		rows: {
			get() {
				const out = [];
				for (const s of [...kids(this, ["thead"]), ...this.childNodes.filter((n) => n.nodeType === 1 && ["tbody", "tr"].includes(n.localName)), ...kids(this, ["tfoot"])]) out.push(...(s.localName === "tr" ? [s] : kids(s, ["tr"])));
				return out;
			},
		},
	});
	const make = (tag) => g.document.createElement(tag);
	addFn(TabP, "createCaption", function () {
		return this.caption ?? this.insertBefore(make("caption"), this.firstChild);
	});
	addFn(TabP, "deleteCaption", function () {
		this.caption?.remove();
	});
	addFn(TabP, "createTHead", function () {
		return this.tHead ?? this.insertBefore(make("thead"), kids(this, ["tbody", "tfoot", "tr"])[0] ?? null);
	});
	addFn(TabP, "deleteTHead", function () {
		this.tHead?.remove();
	});
	addFn(TabP, "createTFoot", function () {
		return this.tFoot ?? this.appendChild(make("tfoot"));
	});
	addFn(TabP, "deleteTFoot", function () {
		this.tFoot?.remove();
	});
	addFn(TabP, "createTBody", function () {
		const last = kids(this, ["tbody"]).at(-1);
		return this.insertBefore(make("tbody"), last ? last.nextSibling : null);
	});
	addFn(TabP, "insertRow", function (i = -1) {
		const rows = this.rows;
		if (i < -1 || i > rows.length) throw domErr(`The index provided (${i}) is outside the range [-1, ${rows.length}].`, "IndexSizeError");
		const tr = make("tr");
		if (rows.length === 0 && kids(this, ["tbody"]).length === 0) return this.appendChild(make("tbody")).appendChild(tr);
		if (rows.length === 0) return kids(this, ["tbody"]).at(-1).appendChild(tr);
		if (i === -1 || i === rows.length) return rows.at(-1).parentNode.appendChild(tr);
		return rows[i].parentNode.insertBefore(tr, rows[i]);
	});
	addFn(TabP, "deleteRow", function (i) {
		const rows = this.rows;
		if (i === -1) return void rows.at(-1)?.remove();
		if (i < 0 || i >= rows.length) throw domErr(`The index provided (${i}) is outside the range [-1, ${rows.length}).`, "IndexSizeError");
		rows[i].remove();
	});
	const SecP = P("HTMLTableSectionElement");
	if (SecP) {
		add(SecP, "rows", {
			get() {
				return kids(this, ["tr"]);
			},
		});
		addFn(SecP, "insertRow", function (i = -1) {
			const rows = kids(this, ["tr"]);
			if (i < -1 || i > rows.length) throw domErr(`The provided index (${i} is outside the range [-1, ${rows.length}].`, "IndexSizeError");
			return this.insertBefore(make("tr"), i === -1 ? null : (rows[i] ?? null));
		});
		addFn(SecP, "deleteRow", function (i) {
			const rows = kids(this, ["tr"]);
			(i === -1 ? rows.at(-1) : rows[i])?.remove();
		});
	}
	const RowP = P("HTMLTableRowElement");
	if (RowP) {
		reflectAll(RowP, {
			cells: {
				get() {
					return kids(this, ["td", "th"]);
				},
			},
			rowIndex: {
				get() {
					const t = this.closest("table");
					return t ? t.rows.indexOf(this) : -1;
				},
			},
			sectionRowIndex: {
				get() {
					return this.parentNode ? kids(this.parentNode, ["tr"]).indexOf(this) : -1;
				},
			},
		});
		addFn(RowP, "insertCell", function (i = -1) {
			const cells = this.cells;
			if (i < -1 || i > cells.length) throw domErr(`The value provided (${i}) is outside the range [-1, ${cells.length}].`, "IndexSizeError");
			return this.insertBefore(make("td"), i === -1 ? null : (cells[i] ?? null));
		});
		addFn(RowP, "deleteCell", function (i) {
			const cells = this.cells;
			(i === -1 ? cells.at(-1) : cells[i])?.remove();
		});
	}
	const CellP = P("HTMLTableCellElement");
	if (CellP)
		reflectAll(CellP, {
			colSpan: long("colspan", 1, 1),
			rowSpan: long("rowspan", 1, 0),
			headers: str("headers"),
			scope: str("scope"),
			abbr: str("abbr"),
			cellIndex: {
				get() {
					return this.parentNode && this.parentNode.localName === "tr" ? this.parentNode.cells.indexOf(this) : -1;
				},
			},
		});

	// ------------------------------------------------------------ nodes
	const NP = P("Node");
	add(NP, "baseURI", {
		get() {
			return g.document?.baseURI ?? g.location?.href ?? "https://desktop.tidal.com/";
		},
	});
	addFn(NP, "isDefaultNamespace", function (ns) {
		return (ns === "" ? null : ns) === this.lookupNamespaceURI(null);
	});
	addFn(NP, "lookupPrefix", function (ns) {
		if (!ns) return null;
		for (let n = this.nodeType === 1 ? this : this.parentElement; n; n = n.parentElement) {
			if (n.namespaceURI === ns && n.prefix) return n.prefix;
			for (const [k, v] of n._attrs ?? []) if (k.startsWith("xmlns:") && v === ns) return k.slice(6);
		}
		return null;
	});
	const CDP = P("CharacterData");
	if (CDP) {
		const range = (t, off, what) => {
			if (off > t.length) throw domErr(`Failed to execute '${what}' on 'CharacterData': The offset ${off} is greater than the node's length (${t.length}).`, "IndexSizeError");
		};
		addFn(CDP, "insertData", function (off, s) {
			range(this, off, "insertData");
			this.data = this.data.slice(0, off) + s + this.data.slice(off);
		});
		addFn(CDP, "deleteData", function (off, n) {
			range(this, off, "deleteData");
			this.data = this.data.slice(0, off) + this.data.slice(off + n);
		});
		addFn(CDP, "replaceData", function (off, n, s) {
			range(this, off, "replaceData");
			this.data = this.data.slice(0, off) + s + this.data.slice(off + n);
		});
		const sib = (n, step) => {
			const s = n.parentNode?.childNodes;
			if (!s) return null;
			for (let i = s.indexOf(n) + step; i >= 0 && i < s.length; i += step) if (s[i].nodeType === 1) return s[i];
			return null;
		};
		add(CDP, "nextElementSibling", {
			get() {
				return sib(this, 1);
			},
		});
		add(CDP, "previousElementSibling", {
			get() {
				return sib(this, -1);
			},
		});
		add(CDP, "assignedSlot", { get: () => null });
	}
	// ParentNode members of documents and fragments.
	for (const proto of [P("Document"), P("DocumentFragment")]) {
		add(proto, "childElementCount", {
			get() {
				return this.childNodes.filter((n) => n.nodeType === 1).length;
			},
		});
		add(proto, "lastElementChild", {
			get() {
				return this.childNodes.findLast((n) => n.nodeType === 1) ?? null;
			},
		});
	}
	// moveBefore keeps a node's state while moving it: in this DOM a moved
	// node keeps all of its state anyway.
	for (const proto of [E, P("Document"), P("DocumentFragment")])
		addFn(proto, "moveBefore", function (node, child) {
			if (!node || node.nodeType !== 1 && node.nodeType !== 3 && node.nodeType !== 8) throw new TypeError("Failed to execute 'moveBefore': parameter 1 is not of type 'Element' or 'CharacterData'.");
			return void this.insertBefore(node, child);
		});
	addFn(E, "getElementsByTagNameNS", function (ns, local) {
		return [...this.querySelectorAll("*")].filter((e) => (ns === "*" || e.namespaceURI === (ns || null)) && (local === "*" || e.localName === local));
	});
	addFn(P("Document"), "getElementsByTagNameNS", function (ns, local) {
		return this.documentElement ? [this.documentElement, ...this.documentElement.getElementsByTagNameNS(ns, local)].filter((e) => (ns === "*" || e.namespaceURI === (ns || null)) && (local === "*" || e.localName === local)) : [];
	});

	// Attr nodes and NamedNodeMap over an element's attributes.
	class Attr extends g.Node {
		constructor(name, value, owner, ns = null) {
			super();
			this._name = name;
			this._value = value;
			this._owner = owner;
			this._ns = ns;
		}
		get nodeType() {
			return 2;
		}
		get nodeName() {
			return this._name;
		}
		get name() {
			return this._name;
		}
		get localName() {
			const i = this._name.indexOf(":");
			return i < 0 ? this._name : this._name.slice(i + 1);
		}
		get prefix() {
			const i = this._name.indexOf(":");
			return i < 0 || this._ns === null ? null : this._name.slice(0, i);
		}
		get namespaceURI() {
			return this._ns;
		}
		get specified() {
			return true;
		}
		get ownerElement() {
			return this._owner && this._owner.getAttribute(this._name) !== null ? this._owner : null;
		}
		get value() {
			return this._owner ? (this._owner.getAttribute(this._name) ?? this._value) : this._value;
		}
		set value(v) {
			this._value = String(v);
			if (this.ownerElement) this._owner.setAttribute(this._name, this._value);
		}
		get nodeValue() {
			return this.value;
		}
		set nodeValue(v) {
			this.value = v;
		}
		get textContent() {
			return this.value;
		}
		set textContent(v) {
			this.value = v;
		}
		_cloneSelf() {
			return new Attr(this._name, this.value, null, this._ns);
		}
	}
	g.Attr = Attr;
	const attrNode = (el, name) => {
		el._attrNodes ??= new Map();
		let a = el._attrNodes.get(name);
		if (!a) el._attrNodes.set(name, (a = new Attr(name, el.getAttribute(name), el)));
		return a;
	};
	addFn(E, "getAttributeNode", function (n) {
		n = this._name ? this._name(n) : String(n);
		return this.hasAttribute(n) ? attrNode(this, n) : null;
	});
	addFn(E, "getAttributeNodeNS", function (_ns, n) {
		return this.getAttributeNode(n);
	});
	addFn(E, "setAttributeNode", function (a) {
		if (!(a instanceof Attr)) throw new TypeError("Failed to execute 'setAttributeNode' on 'Element': parameter 1 is not of type 'Attr'.");
		if (a.ownerElement && a.ownerElement !== this) throw domErr("Failed to execute 'setAttributeNode' on 'Element': The node provided is an attribute node that is already an attribute of another Element; attribute nodes must be explicitly cloned.", "InUseAttributeError");
		const old = this.hasAttribute(a.name) ? attrNode(this, a.name) : null;
		const oldValue = old?.value;
		this.setAttribute(a.name, a._value ?? "");
		a._owner = this;
		(this._attrNodes ??= new Map()).set(a.name, a);
		if (old && old !== a) {
			old._owner = null;
			old._value = oldValue;
			return old;
		}
		return null;
	});
	addFn(E, "setAttributeNodeNS", function (a) {
		return this.setAttributeNode(a);
	});
	addFn(E, "removeAttributeNode", function (a) {
		if (!(a instanceof Attr) || a.ownerElement !== this) throw domErr("Failed to execute 'removeAttributeNode' on 'Element': The node provided is owned by another element.", "NotFoundError");
		a._value = a.value;
		this.removeAttribute(a.name);
		a._owner = null;
		this._attrNodes?.delete(a.name);
		return a;
	});
	class NamedNodeMap extends Array {
		static get [Symbol.species]() {
			return Array;
		}
		item(i) {
			return this[Number(i) >>> 0] ?? null;
		}
		getNamedItem(n) {
			return this._of.getAttributeNode(n);
		}
		getNamedItemNS(_ns, n) {
			return this._of.getAttributeNode(n);
		}
		setNamedItem(a) {
			return this._of.setAttributeNode(a);
		}
		setNamedItemNS(a) {
			return this._of.setAttributeNode(a);
		}
		removeNamedItem(n) {
			const a = this._of.getAttributeNode(n);
			if (!a) throw domErr(`Failed to execute 'removeNamedItem' on 'NamedNodeMap': No item with name '${n}' was found.`, "NotFoundError");
			return this._of.removeAttributeNode(a);
		}
		removeNamedItemNS(_ns, n) {
			return this.removeNamedItem(n);
		}
	}
	g.NamedNodeMap = NamedNodeMap;
	// `attributes` lists Attr nodes.
	Object.defineProperty(E, "attributes", {
		get() {
			const el = this;
			const list = [...el._attrs.keys()].map((n) => attrNode(el, n));
			for (const a of list) a._value = el.getAttribute(a.name);
			Object.defineProperty(list, "_of", { value: el });
			return Object.setPrototypeOf(list, NamedNodeMap.prototype);
		},
		configurable: true,
	});

	// ------------------------------------------------------------ the document
	const DocP = P("Document");
	class DocumentType extends g.Node {
		constructor(name, publicId = "", systemId = "") {
			super();
			this.name = name;
			this.publicId = publicId;
			this.systemId = systemId;
		}
		get nodeType() {
			return 10;
		}
		get nodeName() {
			return this.name;
		}
		_cloneSelf() {
			return new DocumentType(this.name, this.publicId, this.systemId);
		}
	}
	g.DocumentType = DocumentType;
	class ProcessingInstruction extends g.CharacterData {
		constructor(target, data) {
			super(data);
			this.target = target;
		}
		get nodeType() {
			return 7;
		}
		get nodeName() {
			return this.target;
		}
		_cloneSelf() {
			return new ProcessingInstruction(this.target, this.data);
		}
	}
	g.ProcessingInstruction = ProcessingInstruction;
	g.CDATASection ??= class CDATASection extends g.Text {};
	const html5Doctype = new DocumentType("html");
	add(DocP, "doctype", {
		get() {
			return this === g.document ? html5Doctype : null;
		},
	});
	const coll = (sel, filter) => ({
		get() {
			const els = [...this.querySelectorAll(sel)].filter(filter ?? (() => true));
			return Object.assign(els, { item: (i) => els[i] ?? null, namedItem: (n) => els.find((e) => e.id === n || e.getAttribute("name") === n) ?? null });
		},
	});
	reflectAll(DocP, {
		anchors: coll("a[name]"),
		applets: { get: () => Object.assign([], { item: () => null, namedItem: () => null }) },
		embeds: coll("embed"),
		plugins: coll("embed"),
		forms: coll("form"),
		images: coll("img"),
		links: coll("a[href], area[href]"),
		scripts: coll("script"),
		charset: {
			get() {
				return this.characterSet ?? "UTF-8";
			},
		},
		inputEncoding: {
			get() {
				return this.characterSet ?? "UTF-8";
			},
		},
		currentScript: { get: () => null },
		dir: {
			get() {
				return this.documentElement?.dir ?? "";
			},
			set(v) {
				if (this.documentElement) this.documentElement.dir = v;
			},
		},
		domain: {
			get() {
				return g.location?.hostname ?? "";
			},
			set(v) {
				const host = g.location?.hostname ?? "";
				if (String(v) !== host && !host.endsWith(`.${v}`)) throw domErr(`Failed to set the 'domain' property on 'Document': '${v}' is not a suffix of '${host}'.`, "SecurityError");
			},
		},
		lastModified: {
			get() {
				const d = new Date();
				const p = (n) => String(n).padStart(2, "0");
				return `${p(d.getMonth() + 1)}/${p(d.getDate())}/${d.getFullYear()} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
			},
		},
		referrer: { get: () => "" },
		rootElement: { get: () => null },
		prerendering: { get: () => false },
		wasDiscarded: { get: () => false },
		xmlEncoding: { get: () => null },
		xmlStandalone: { get: () => false, set() {} },
		xmlVersion: { get: () => null, set() {} },
		webkitHidden: {
			get() {
				return this.hidden;
			},
		},
		webkitVisibilityState: {
			get() {
				return this.visibilityState;
			},
		},
		webkitCurrentFullScreenElement: {
			get() {
				return this.fullscreenElement ?? null;
			},
		},
		webkitFullscreenEnabled: {
			get() {
				return this.fullscreenEnabled ?? false;
			},
		},
	});
	for (const [k, attr] of [["alinkColor", "alink"], ["bgColor", "bgcolor"], ["fgColor", "text"], ["linkColor", "link"], ["vlinkColor", "vlink"]])
		add(DocP, k, {
			get() {
				return this.body?.getAttribute(attr) ?? "";
			},
			set(v) {
				this.body?.setAttribute(attr, v);
			},
		});
	addFn(DocP, "webkitCancelFullScreen", function () {
		return this.exitFullscreen?.();
	});
	// Legacy members the HTML standard makes do nothing.
	addFn(DocP, "captureEvents", () => {});
	addFn(DocP, "releaseEvents", () => {});
	addFn(DocP, "clear", () => {});
	addFn(DocP, "createAttribute", function (n) {
		n = String(n);
		if (!/^[^\s"'>/=\u0000-\u001f]+$/.test(n)) throw domErr(`Failed to execute 'createAttribute' on 'Document': The localName provided ('${n}') contains an invalid character.`, "InvalidCharacterError");
		return new Attr(n.toLowerCase(), "", null);
	});
	addFn(DocP, "createAttributeNS", function (ns, n) {
		return new Attr(String(n), "", null, ns || null);
	});
	addFn(DocP, "createCDATASection", function () {
		throw domErr("Failed to execute 'createCDATASection' on 'Document': This operation is not supported for HTML documents.", "NotSupportedError");
	});
	addFn(DocP, "createProcessingInstruction", function (target, data) {
		if (String(data).includes("?>")) throw domErr(`Failed to execute 'createProcessingInstruction' on 'Document': The data provided ('${data}') contains '?>'.`, "InvalidCharacterError");
		return new ProcessingInstruction(String(target), String(data));
	});
	add(DocP, "implementation", {
		get() {
			return (this._impl ??= {
				createHTMLDocument(title) {
					const d = new g.DOMParser().parseFromString("", "text/html");
					if (title !== undefined) {
						const t = d.createElement ? d.createElement("title") : g.document.createElement("title");
						t.textContent = String(title);
						d.documentElement.firstChild.appendChild(t);
					}
					return d;
				},
				createDocument(ns, qname) {
					const d = new g.DOMParser().parseFromString(qname ? `<${qname}${ns ? ` xmlns="${ns}"` : ""}/>` : "", "application/xml");
					return d;
				},
				createDocumentType(name, publicId, systemId) {
					return new DocumentType(String(name), String(publicId), String(systemId));
				},
				hasFeature() {
					return true;
				},
			});
		},
	});
	add(DocP, "timeline", {
		get() {
			return (this._timeline ??= {
				get currentTime() {
					return g.performance.now();
				},
				get duration() {
					return null;
				},
			});
		},
	});
	// queryCommand* answer for the one command this DOM carries out (copy).
	addFn(DocP, "queryCommandSupported", (c) => String(c).toLowerCase() === "copy");
	addFn(DocP, "queryCommandEnabled", (c) => String(c).toLowerCase() === "copy" && String(g.getSelection?.() ?? "") !== "");
	addFn(DocP, "queryCommandState", () => false);
	addFn(DocP, "queryCommandIndeterm", () => false);
	addFn(DocP, "queryCommandValue", () => "");

	// ------------------------------------------------------------ events
	const EvP = P("Event");
	// A constructor that assigns the member makes it the event's own.
	const ownOnSet = (name) =>
		function (v) {
			Object.defineProperty(this, name, { value: v, writable: true, enumerable: true, configurable: true });
		};
	add(EvP, "composed", {
		get() {
			return false;
		},
		set: ownOnSet("composed"),
	});
	add(EvP, "eventPhase", {
		get() {
			return this._phase ?? 0;
		},
		set(v) {
			this._phase = v;
		},
	});
	const UIP = P("UIEvent");
	add(UIP, "which", {
		get() {
			return this.keyCode ?? (this.button !== undefined ? this.button + 1 : 0);
		},
		set: ownOnSet("which"),
	});
	add(UIP, "sourceCapabilities", { get: () => null });
	addFn(UIP, "initUIEvent", function (type, bubbles, cancelable, view, detail) {
		this.type = type;
		this.bubbles = !!bubbles;
		this.cancelable = !!cancelable;
		this.view = view ?? null;
		this.detail = detail ?? 0;
	});
	const MEP = P("MouseEvent");
	add(MEP, "fromElement", {
		get() {
			return this.type === "mouseover" || this.type === "mouseenter" ? this.relatedTarget : this.target;
		},
	});
	add(MEP, "toElement", {
		get() {
			return this.type === "mouseout" || this.type === "mouseleave" ? this.relatedTarget : this.target;
		},
	});
	for (const k of ["layerX", "layerY"])
		add(MEP, k, {
			get() {
				return k === "layerX" ? this.offsetX : this.offsetY;
			},
		});
	addFn(MEP, "initMouseEvent", function (type, bubbles, cancelable, view, detail, sx, sy, cx, cy, ctrl, alt, shift, meta, button, related) {
		Object.assign(this, { type, bubbles: !!bubbles, cancelable: !!cancelable, view: view ?? null, detail: detail ?? 0, screenX: sx ?? 0, screenY: sy ?? 0, clientX: cx ?? 0, clientY: cy ?? 0, ctrlKey: !!ctrl, altKey: !!alt, shiftKey: !!shift, metaKey: !!meta, button: button ?? 0, relatedTarget: related ?? null });
	});
	addFn(P("KeyboardEvent"), "initKeyboardEvent", function (type, bubbles, cancelable, view, key, location, ctrl, alt, shift, meta) {
		Object.assign(this, { type, bubbles: !!bubbles, cancelable: !!cancelable, view: view ?? null, key: key ?? "", location: location ?? 0, ctrlKey: !!ctrl, altKey: !!alt, shiftKey: !!shift, metaKey: !!meta });
	});
	addFn(P("CustomEvent"), "initCustomEvent", function (type, bubbles, cancelable, detail) {
		Object.assign(this, { type, bubbles: !!bubbles, cancelable: !!cancelable, detail: detail ?? null });
	});
	const PEP = P("PointerEvent");
	for (const [k, d] of [["tiltX", 0], ["tiltY", 0], ["azimuthAngle", Math.PI / 2], ["altitudeAngle", Math.PI / 2], ["tangentialPressure", 0], ["twist", 0], ["persistentDeviceId", 0]])
		add(PEP, k, {
			get() {
				return this[`_${k}`] ?? d;
			},
		});
	addFn(PEP, "getCoalescedEvents", function () {
		return [this];
	});
	addFn(PEP, "getPredictedEvents", function () {
		return [];
	});
	add(P("WheelEvent"), "wheelDeltaX", {
		get() {
			return -this.deltaX;
		},
	});
	const IEP = P("InputEvent");
	add(IEP, "dataTransfer", {
		get() {
			return this._dataTransfer ?? null;
		},
	});
	addFn(IEP, "getTargetRanges", () => []);
	// Event classes with their init dictionaries, as Chromium makes them.
	const evClass = (name, fields, base = g.Event) => {
		const C = class extends base {
			constructor(t, i = {}) {
				super(t, i);
				for (const [k, d] of Object.entries(fields)) this[k] = i?.[k] ?? (typeof d === "function" ? d() : d);
			}
		};
		Object.defineProperty(C, "name", { value: name });
		return C;
	};
	const replaceIfLoose = (name, fields, base) => {
		// dom.js made these as bags of whatever the init held: give them
		// Chromium's fields and defaults (an empty init too).
		const C = evClass(name, fields, base);
		g[name] = C;
	};
	replaceIfLoose("MessageEvent", { data: null, origin: "", lastEventId: "", source: null, ports: () => [] });
	addFn(P("MessageEvent"), "initMessageEvent", function (type, bubbles, cancelable, data, origin, lastEventId, source, ports) {
		Object.assign(this, { type, bubbles: !!bubbles, cancelable: !!cancelable, data: data ?? null, origin: origin ?? "", lastEventId: lastEventId ?? "", source: source ?? null, ports: ports ?? [] });
	});
	replaceIfLoose("ErrorEvent", { message: "", filename: "", lineno: 0, colno: 0, error: undefined });
	replaceIfLoose("ProgressEvent", { lengthComputable: false, loaded: 0, total: 0 });
	replaceIfLoose("AnimationEvent", { animationName: "", elapsedTime: 0, pseudoElement: "" });
	replaceIfLoose("TransitionEvent", { propertyName: "", elapsedTime: 0, pseudoElement: "" });
	replaceIfLoose("ClipboardEvent", { clipboardData: null });
	replaceIfLoose("PopStateEvent", { state: null, hasUAVisualTransition: false });
	replaceIfLoose("StorageEvent", { key: null, oldValue: null, newValue: null, url: "", storageArea: null });
	g.HashChangeEvent ??= evClass("HashChangeEvent", { oldURL: "", newURL: "" });
	g.PageTransitionEvent ??= evClass("PageTransitionEvent", { persisted: false });
	g.ToggleEvent ??= evClass("ToggleEvent", { oldState: "", newState: "" });
	g.CompositionEvent ??= evClass("CompositionEvent", { data: "" }, g.UIEvent);
	g.CloseEvent ??= evClass("CloseEvent", { wasClean: false, code: 0, reason: "" });
	g.MediaQueryListEvent ??= evClass("MediaQueryListEvent", { media: "", matches: false });
	g.BeforeUnloadEvent ??= class BeforeUnloadEvent extends g.Event {
		constructor() {
			throw new TypeError("Illegal constructor");
		}
	};
	// A `<style>`'s `disabled` is its sheet's (no attribute), as in Chromium.
	put(P("HTMLStyleElement"), "disabled", {
		get() {
			return this.sheet?.disabled ?? false;
		},
		set(v) {
			const sh = this.sheet;
			if (sh) sh.disabled = !!v;
		},
	});
	// DataTransfer, as Chromium's (the clipboard data of a `paste`, `cut` or
	// `copy`, an InputEvent's `dataTransfer`): string items keyed by their
	// lower-cased type ("text" is "text/plain", "url" is "text/uri-list"),
	// files after them, `types` a frozen list in insertion order.
	const ILLEGAL = (n) => new TypeError(`Failed to construct '${n}': Illegal constructor`);
	const MAKE = Symbol("make");
	const fmt = (f) => {
		const t = String(f).toLowerCase();
		return t === "text" ? "text/plain" : t === "url" ? "text/uri-list" : t;
	};
	if (!g.FileList) {
		g.FileList = class FileList {
			constructor(key, files) {
				if (key !== MAKE) throw ILLEGAL("FileList");
				Object.defineProperty(this, "_files", { value: files });
				for (let i = 0; i < files.length; i++) Object.defineProperty(this, i, { value: files[i], enumerable: true });
			}
			get length() {
				return this._files.length;
			}
			item(i) {
				return this._files[i >>> 0] ?? null;
			}
			*[Symbol.iterator]() {
				yield* this._files;
			}
		};
		Object.defineProperty(g.FileList.prototype, Symbol.toStringTag, { value: "FileList", configurable: true });
	}
	if (!g.DataTransfer) {
		class DataTransferItem {
			constructor(key, owner, kind, type, value) {
				if (key !== MAKE) throw ILLEGAL("DataTransferItem");
				Object.defineProperties(this, { _owner: { value: owner }, _kind: { value: kind }, _type: { value: type }, _v: { value: value } });
			}
			get kind() {
				return this._kind;
			}
			get type() {
				return this._type;
			}
			getAsString(cb) {
				if (this._kind === "string" && typeof cb === "function") setTimeout(() => cb(this._v), 0);
			}
			getAsFile() {
				return this._kind === "file" ? this._v : null;
			}
			getAsFileSystemHandle() {
				return Promise.resolve(null);
			}
			webkitGetAsEntry() {
				return null;
			}
		}
		class DataTransferItemList {
			constructor(key, owner) {
				if (key !== MAKE) throw ILLEGAL("DataTransferItemList");
				Object.defineProperty(this, "_owner", { value: owner });
			}
			get length() {
				return this._owner._items.length;
			}
			add(data, type) {
				const o = this._owner;
				if (data instanceof g.File) {
					o._items.push(new DataTransferItem(MAKE, o, "file", data.type ?? "", data));
				} else {
					if (type === undefined) throw new TypeError("Failed to execute 'add' on 'DataTransferItemList': parameter 2 is not of type 'DOMString'.");
					const t = fmt(type);
					if (o._items.some((i) => i._kind === "string" && i._type === t)) throw new DOMException(`Failed to execute 'add' on 'DataTransferItemList': An item already exists for type '${t}'.`, "NotSupportedError");
					o._items.push(new DataTransferItem(MAKE, o, "string", t, String(data)));
				}
				o._sync();
				return o._items[o._items.length - 1];
			}
			remove(i) {
				this._owner._items.splice(i >>> 0, 1);
				this._owner._sync();
			}
			clear() {
				this._owner._items.length = 0;
				this._owner._sync();
			}
		}
		class DataTransfer {
			constructor() {
				Object.defineProperties(this, { _items: { value: [] }, _list: { value: null, writable: true }, _types: { value: Object.freeze([]), writable: true }, _drop: { value: "none", writable: true }, _allowed: { value: "none", writable: true } });
				this._list = new DataTransferItemList(MAKE, this);
			}
			_sync() {
				const l = this._list;
				for (let i = 0; i in l; i++) delete l[i];
				this._items.forEach((it, i) => Object.defineProperty(l, i, { value: it, enumerable: true, configurable: true }));
				const types = this._items.filter((i) => i._kind === "string").map((i) => i._type);
				if (this._items.some((i) => i._kind === "file")) types.push("Files");
				this._types = Object.freeze(types);
			}
			get types() {
				return this._types;
			}
			get items() {
				return this._list;
			}
			get files() {
				return new g.FileList(MAKE, this._items.filter((i) => i._kind === "file").map((i) => i._v));
			}
			get dropEffect() {
				return this._drop;
			}
			set dropEffect(v) {
				if (["none", "copy", "link", "move"].includes(v)) this._drop = v;
			}
			get effectAllowed() {
				return this._allowed;
			}
			set effectAllowed(v) {
				if (["none", "copy", "copyLink", "copyMove", "link", "linkMove", "move", "all", "uninitialized"].includes(v)) this._allowed = v;
			}
			getData(f) {
				const t = fmt(f);
				return this._items.find((i) => i._kind === "string" && i._type === t)?._v ?? "";
			}
			setData(f, v) {
				const t = fmt(f);
				const at = this._items.findIndex((i) => i._kind === "string" && i._type === t);
				const it = new DataTransferItem(MAKE, this, "string", t, String(v));
				if (at >= 0) this._items.splice(at, 1);
				this._items.push(it);
				this._sync();
			}
			clearData(f) {
				const t = f === undefined ? null : fmt(f);
				for (let i = this._items.length - 1; i >= 0; i--) if (this._items[i]._kind === "string" && (t === null || this._items[i]._type === t)) this._items.splice(i, 1);
				this._sync();
			}
			setDragImage() {}
		}
		Object.assign(g, { DataTransfer, DataTransferItemList, DataTransferItem });
	}
	// TextEvent: `textInput` before typed text lands, as Chromium sends it;
	// scripts cannot construct one.
	if (!g.TextEvent) {
		const TextEvent = class TextEvent extends g.UIEvent {
			constructor(...a) {
				if (a[2] !== MAKE) throw ILLEGAL("TextEvent");
				super(a[0], a[1]);
				Object.defineProperty(this, "_data", { value: a[1]?.data ?? "", writable: true });
			}
			get data() {
				return this._data;
			}
			initTextEvent(type, bubbles, cancelable, view, data) {
				Object.assign(this, { type: String(type), bubbles: !!bubbles, cancelable: !!cancelable, view: view ?? null });
				this._data = data === undefined ? "undefined" : String(data);
			}
		};
		D.textEvent = (data) => {
			const ev = new TextEvent("textInput", { bubbles: true, cancelable: true, composed: true, view: g, data }, MAKE);
			Object.defineProperty(ev, "isTrusted", { value: true });
			return ev;
		};
		g.TextEvent = TextEvent;
	}
	g.PromiseRejectionEvent ??= class PromiseRejectionEvent extends g.Event {
		constructor(t, i) {
			if (!i || !("promise" in i)) throw new TypeError("Failed to construct 'PromiseRejectionEvent': required member promise is undefined.");
			super(t, i);
			this.promise = i.promise;
			this.reason = i.reason;
		}
	};
	if (!g.MediaSession) {
		const VALID_STATES = new Set(["none", "paused", "playing"]);
		class MediaSession {
			constructor() {
				throw new TypeError("Illegal constructor");
			}
			get metadata() {
				return this._metadata ?? null;
			}
			set metadata(v) {
				this._metadata = v ?? null;
			}
			get playbackState() {
				return this._playbackState ?? "none";
			}
			set playbackState(v) {
				const s = String(v);
				if (VALID_STATES.has(s)) this._playbackState = s;
			}
			setActionHandler(action, handler) {
				this._handlers ??= new Map();
				if (typeof handler === "function") this._handlers.set(String(action), handler);
				else this._handlers.delete(String(action));
			}
			setPositionState(state) {
				this._positionState = state ? { ...state } : null;
			}
		}
		const ms = g.navigator?.mediaSession;
		if (ms && typeof ms === "object") {
			const meta = ms.metadata ?? null;
			const state = ms.playbackState ?? "none";
			delete ms.metadata;
			delete ms.playbackState;
			delete ms.setActionHandler;
			delete ms.setPositionState;
			Object.setPrototypeOf(ms, MediaSession.prototype);
			ms._metadata = meta;
			ms._playbackState = state;
			ms._handlers = new Map();
			ms._positionState = null;
		}
		g.MediaSession = MediaSession;
	}
	g.MediaMetadata ??= class MediaMetadata {
		constructor(init = {}) {
			this.title = String(init?.title ?? "");
			this.artist = String(init?.artist ?? "");
			this.album = String(init?.album ?? "");
			this.artwork = Array.isArray(init?.artwork) ? init.artwork.map((a) => ({ ...a })) : [];
		}
	};
	// Sync navigator.mediaSession immediately from the initial Redux snapshot
	// so plugins reading it synchronously at load see the active track and state.
	try {
		const ms = g.navigator?.mediaSession;
		const st = L.reduxStore?.getState?.();
		const pc = st?.playbackControls;
		if (ms && pc) {
			const track = pc.mediaProduct?.productId ?? null;
			const playing = pc.playbackState === "PLAYING";
			ms.playbackState = track ? (playing ? "playing" : "paused") : "none";
			const item = track ? st.content?.mediaItems?.[track]?.item : null;
			if (track && item) {
				const artist =
					Array.isArray(item.artists) && item.artists.length
						? item.artists.map((a) => a?.name).filter(Boolean).join(", ")
						: String(item.artist?.name ?? "");
				const cover = item.album?.cover;
				const artworkUrl = cover
					? `https://resources.tidal.com/images/${String(cover).replace(/-/g, "/")}/640x640.jpg`
					: (item.album?._coverUrl ?? null);
				ms.metadata = new g.MediaMetadata({
					title: item.title ?? "",
					artist,
					album: item.album?.title ?? "",
					artwork: artworkUrl ? [{ src: artworkUrl, sizes: "640x640", type: "image/jpeg" }] : [],
				});
			}
		}
	} catch {}

	// Standard browser WebSocket client backed by Rust (`src/luna/ws.rs`).
	const wsMap = new L.Lasting((ws) => ws.close());
	const wsProtoToken = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
	const wsCall = (op, ws, extra) => L.callOp(op, { plugin: L.ownerOf(ws), ...extra });
	class WebSocket extends g.EventTarget {
		constructor(url, protocols = []) {
			super();
			if (arguments.length < 1) throw new TypeError("Failed to construct 'WebSocket': 1 argument required, but only 0 present.");
			let parsed;
			try {
				parsed = new g.URL(String(url), g.location?.href ?? "https://desktop.tidal.com/");
			} catch {
				throw domErr(`Failed to construct 'WebSocket': The URL '${url}' is invalid.`, "SyntaxError");
			}
			if (parsed.hash) {
				throw domErr(`Failed to construct 'WebSocket': The URL contains a fragment identifier ('${parsed.hash}').`, "SyntaxError");
			}
			if (parsed.protocol === "http:") parsed.protocol = "ws:";
			else if (parsed.protocol === "https:") parsed.protocol = "wss:";
			if (parsed.protocol !== "ws:" && parsed.protocol !== "wss:") {
				throw domErr(`Failed to construct 'WebSocket': The URL's scheme must be either 'ws' or 'wss'. '${parsed.protocol}' is not allowed.`, "SyntaxError");
			}
			const list = typeof protocols === "string" ? [protocols] : Array.from(protocols ?? [], String);
			const seen = new Set();
			for (const p of list) {
				if (!wsProtoToken.test(p) || seen.has(p)) {
					throw domErr(`Failed to construct 'WebSocket': The subprotocol '${p}' is invalid.`, "SyntaxError");
				}
				seen.add(p);
			}
			this._url = parsed.href;
			this._origin = parsed.origin === "null" ? `${parsed.protocol}//${parsed.host}` : parsed.origin;
			this._readyState = 0;
			this._protocol = "";
			this._extensions = "";
			this._bufferedAmount = 0;
			this._binaryType = "blob";
			L.setOwner(this, L.currentPlugin());
			this._handle = 0;
			this._on = { open: null, message: null, error: null, close: null };
			try {
				const h = wsCall("ws.open", this, { url: this._url, protocols: list });
				this._handle = h;
				wsMap.set(h, this);
			} catch {
				// Policy denials and socket caps fail asynchronously with error + close(1006),
				// matching browser WebSocket failure behavior.
				g.setTimeout(() => {
					if (this._readyState === 3) return;
					this._fire("error", new g.Event("error"));
					this._finishClose(1006, "", false);
				}, 0);
			}
		}
		get url() { return this._url; }
		get readyState() { return this._readyState; }
		get protocol() { return this._protocol; }
		get extensions() { return this._extensions; }
		get bufferedAmount() { return this._bufferedAmount; }
		get binaryType() { return this._binaryType; }
		set binaryType(v) {
			if (v === "blob" || v === "arraybuffer") this._binaryType = v;
		}
		get onopen() { return this._on.open; }
		set onopen(fn) { this._on.open = typeof fn === "function" ? fn : null; }
		get onmessage() { return this._on.message; }
		set onmessage(fn) { this._on.message = typeof fn === "function" ? fn : null; }
		get onerror() { return this._on.error; }
		set onerror(fn) { this._on.error = typeof fn === "function" ? fn : null; }
		get onclose() { return this._on.close; }
		set onclose(fn) { this._on.close = typeof fn === "function" ? fn : null; }
		send(data) {
			if (this._readyState === 0) throw domErr("Failed to execute 'send' on 'WebSocket': Still in CONNECTING state.", "InvalidStateError");
			if (this._readyState >= 2 || !this._handle) return;
			if (typeof data === "string") {
				wsCall("ws.send", this, { handle: this._handle, text: data });
				return;
			}
			if (data instanceof g.Blob) {
				const handle = this._handle;
				data.arrayBuffer().then((buf) => {
					if (this._readyState !== 1 || this._handle !== handle) return;
					wsCall("ws.send", this, { handle, binary: L.b64enc(new Uint8Array(buf)) });
				}).catch(L.reportError);
				return;
			}
			if (data instanceof ArrayBuffer || ArrayBuffer.isView(data)) {
				const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
				wsCall("ws.send", this, { handle: this._handle, binary: L.b64enc(bytes) });
				return;
			}
			wsCall("ws.send", this, { handle: this._handle, text: String(data) });
		}
		close(code, reason) {
			let c;
			if (code !== undefined) {
				c = Number(code);
				if (!Number.isInteger(c) || (c !== 1000 && (c < 3000 || c > 4999))) {
					throw domErr("Failed to execute 'close' on 'WebSocket': The close code must be either 1000, or between 3000 and 4999.", "InvalidAccessError");
				}
			}
			let r = "";
			if (reason !== undefined) {
				r = String(reason);
				if (L.utf8enc(r).byteLength > 123) {
					throw domErr("Failed to execute 'close' on 'WebSocket': The close reason must not be greater than 123 UTF-8 bytes.", "SyntaxError");
				}
			}
			if (this._readyState >= 2) return;
			this._readyState = 2;
			if (this._handle) {
				try {
					wsCall("ws.close", this, { handle: this._handle, ...(c !== undefined ? { code: c } : {}), reason: r });
				} catch {
					this._finishClose(1006, "", false);
				}
			}
		}
		_fire(type, ev) {
			const prev = L.running;
			L.running = L.ownerOf(this) ?? prev;
			try {
				ev.target ??= this;
				ev.currentTarget = this;
				const h = this._on[type];
				if (typeof h === "function") {
					try {
						h.call(this, ev);
					} catch (err) {
						L.reportError(err);
					}
				}
				this.dispatchEvent(ev);
			} finally {
				L.running = prev;
			}
		}
		_finishClose(code, reason, wasClean) {
			if (this._handle) {
				wsMap.delete(this._handle);
				this._handle = 0;
			}
			if (this._readyState === 3) return;
			this._readyState = 3;
			this._fire("close", new g.CloseEvent("close", { code, reason, wasClean: !!wasClean }));
		}
		_event(kind, data, code, wasClean) {
			switch (kind) {
				case "open":
					if (this._readyState !== 0) return;
					this._readyState = 1;
					this._protocol = data || "";
					this._fire("open", new g.Event("open"));
					break;
				case "text":
					if (this._readyState !== 1) return;
					this._fire("message", new g.MessageEvent("message", { data, origin: this._origin }));
					break;
				case "binary": {
					if (this._readyState !== 1) return;
					const bytes = L.b64dec(data);
					const payload = this._binaryType === "arraybuffer" ? bytes.buffer : new g.Blob([bytes]);
					this._fire("message", new g.MessageEvent("message", { data: payload, origin: this._origin }));
					break;
				}
				case "error":
					if (this._readyState === 3) return;
					this._fire("error", new g.Event("error"));
					break;
				case "close":
					this._finishClose(code, data || "", wasClean);
					break;
			}
		}
	}
	consts([WebSocket, WebSocket.prototype], { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
	g.WebSocket = WebSocket;
	if (g.window && g.window !== g) g.window.WebSocket = WebSocket;
	g.__luna_ws = (handle, kind, data, code, wasClean) => wsMap.tells(handle)?._event(kind, data, code, wasClean);
	L.wsCloseAll = (plugin) => {
		for (const ws of [...wsMap.values()]) {
			if (L.ownerOf(ws) === plugin) {
				try {
					ws.close(1000);
				} catch {}
			}
		}
	};
})();
