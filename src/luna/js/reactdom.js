// react-dom for plugins: makes and changes the nodes the reconciler
// (react.js) asks for, and gives components their events as React 19 does.
// Each root and portal container has one set of listeners, handlers run along
// the component tree, `onChange` runs on every edit, and a controlled field
// goes back to its value when nothing took the edit.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const D = L.dom;
	const { document } = g;
	const { HOST, PORT, ROOT, PORTAL, VERSION, batch, createTree, currentFiber, flushSync, isWords, runTransition, schedule } = L.reactCore;
	const { React } = L.react;
	const words = (s) => s.split(" ");
	const isNode = (c) => !!c && typeof c === "object" && typeof c.appendChild === "function";
	const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);

	// ---------------------------------------------------------------- attributes
	const HTML_NS = "http://www.w3.org/1999/xhtml";
	const SVG_NS = "http://www.w3.org/2000/svg";
	const MATH_NS = "http://www.w3.org/1998/Math/MathML";
	const kebab = (k) => k.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`);
	// Style properties whose bare numbers are no lengths.
	const UNITLESS = new Set(
		words(
			"animationIterationCount aspectRatio borderImageOutset borderImageSlice borderImageWidth boxFlex boxFlexGroup boxOrdinalGroup columnCount columns flex flexGrow flexPositive flexShrink flexNegative flexOrder gridArea gridRow gridRowEnd gridRowSpan gridRowStart gridColumn gridColumnEnd gridColumnSpan gridColumnStart fontWeight lineClamp lineHeight opacity order orphans scale tabSize widows zIndex zoom fillOpacity floodOpacity stopOpacity strokeDasharray strokeDashoffset strokeMiterlimit strokeOpacity strokeWidth MozAnimationIterationCount MozBoxFlex MozBoxFlexGroup MozLineClamp msAnimationIterationCount msFlex msZoom msFlexGrow msFlexNegative msFlexOrder msFlexPositive msFlexShrink msGridColumn msGridColumnSpan msGridRow msGridRowSpan WebkitAnimationIterationCount WebkitBoxFlex WebKitBoxFlexGroup WebkitBoxOrdinalGroup WebkitColumnCount WebkitColumns WebkitFlex WebkitFlexGrow WebkitFlexPositive WebkitFlexShrink WebkitLineClamp",
		),
	);
	// The attributes a prop's name is not simply the name of.
	const ALIAS = new Map([
		["className", "class"],
		["htmlFor", "for"],
		["acceptCharset", "accept-charset"],
		["httpEquiv", "http-equiv"],
		["xmlnsXlink", "xmlns:xlink"],
		...words("Actuate Arcrole Href Role Show Title Type").map((k) => [`xlink${k}`, `xlink:${k.toLowerCase()}`]),
		...words("Base Lang Space").map((k) => [`xml${k}`, `xml:${k.toLowerCase()}`]),
		...words(
			"accentHeight alignmentBaseline arabicForm baselineShift capHeight clipPath clipRule colorInterpolation colorInterpolationFilters colorProfile colorRendering dominantBaseline enableBackground fillOpacity fillRule floodColor floodOpacity fontFamily fontSize fontSizeAdjust fontStretch fontStyle fontVariant fontWeight glyphName glyphOrientationHorizontal glyphOrientationVertical horizAdvX horizOriginX imageRendering letterSpacing lightingColor markerEnd markerMid markerStart overlinePosition overlineThickness paintOrder pointerEvents renderingIntent shapeRendering stopColor stopOpacity strikethroughPosition strikethroughThickness strokeDasharray strokeDashoffset strokeLinecap strokeLinejoin strokeMiterlimit strokeOpacity strokeWidth textAnchor textDecoration textRendering transformOrigin underlinePosition underlineThickness unicodeBidi unicodeRange unitsPerEm vAlphabetic vHanging vIdeographic vMathematical vectorEffect vertAdvY vertOriginX vertOriginY wordSpacing writingMode xHeight",
		).map((k) => [k, kebab(k)]),
	]);
	// `true` and `false` are written out.
	const ENUMERATED = new Set(words("contentEditable spellCheck draggable value autoReverse externalResourcesRequired focusable preserveAlpha"));
	// There or not there.
	const BOOLEAN = new Set(words("inert allowFullScreen async autoPlay controls default defer disabled disablePictureInPicture disableRemotePlayback formNoValidate hidden loop noModule noValidate open playsInline readOnly required reversed scoped seamless itemScope"));
	const POSITIVE = new Set(words("cols rows size span"));
	const NOTHING = new Set(words("children key ref suppressContentEditableWarning suppressHydrationWarning defaultValue defaultChecked innerHTML innerText textContent autoFocus"));
	const isUnset = (v) => v === null || v === undefined || typeof v === "function" || typeof v === "symbol";
	const isHandler = (k) => k.length > 2 && k[0] === "o" && k[1] === "n" && k[2] >= "A" && k[2] <= "Z";
	const isCustom = (tag) => tag.includes("-") && !/^(annotation-xml|color-profile|font-face(-(src|uri|format|name))?|missing-glyph)$/.test(tag);
	const setStyle = (el, next, prev) => {
		if (next !== null && next !== undefined && typeof next !== "object") throw new Error("The `style` prop expects a mapping from style properties to values, not a string. For example, style={{marginRight: spacing + 'em'}} when using JSX.");
		const { style } = el;
		const nameOf = (k) => (k.startsWith("--") ? k : k === "float" || k === "cssFloat" ? "float" : k.startsWith("ms") ? `-${kebab(k)}` : kebab(k));
		if (prev) for (const k of Object.keys(prev)) if (!next || !has(next, k)) style.removeProperty(nameOf(k));
		if (!next) return;
		for (const k of Object.keys(next)) {
			const v = next[k];
			if (prev && v === prev[k]) continue;
			if (v === null || v === undefined || typeof v === "boolean" || v === "") style.removeProperty(nameOf(k));
			else style.setProperty(nameOf(k), typeof v === "number" && v !== 0 && !k.startsWith("--") && !UNITLESS.has(k) ? `${v}px` : String(v).trim());
		}
	};
	const setText = (el, text) => {
		const only = el.childNodes.length === 1 ? el.firstChild : null;
		if (only !== null && only.nodeType === 3) {
			if (only.data !== text) only.data = text;
		} else el.textContent = text;
	};
	const setHtml = (el, v, prev) => {
		if (v === null || v === undefined) return;
		if (typeof v !== "object" || !("__html" in v)) throw new Error("`props.dangerouslySetInnerHTML` must be in the form `{__html: ...}`. Please visit https://react.dev/link/dangerously-set-inner-html for more information.");
		if (v.__html !== null && v.__html !== undefined && (!prev || prev.__html !== v.__html)) el.innerHTML = String(v.__html);
	};
	const setProp = (el, tag, k, v, prev) => {
		if (NOTHING.has(k)) return;
		if (k === "style") return setStyle(el, v, prev);
		if (k === "dangerouslySetInnerHTML") return setHtml(el, v, prev);
		if (isHandler(k)) return;
		if (k === "className" || k === "tabIndex" || k === "dir" || k === "role" || k === "viewBox" || k === "width" || k === "height") {
			const name = k === "className" ? "class" : k === "tabIndex" ? "tabindex" : k;
			if (isUnset(v) || typeof v === "boolean") el.removeAttribute(name);
			else el.setAttribute(name, String(v));
			return;
		}
		if (k === "src" || k === "href") {
			if (isUnset(v) || typeof v === "boolean" || (v === "" && !(tag === "a" && k === "href"))) el.removeAttribute(k);
			else el.setAttribute(k, String(v));
			return;
		}
		// A function here runs when the form is sent (`formAction` below).
		if ((k === "action" || k === "formAction") && typeof v === "function") return;
		if (k === "multiple") return void (el.multiple = !isUnset(v) && !!v);
		if (k === "muted") return void (el.muted = !isUnset(v) && !!v);
		if (k === "selected" && tag === "option") return void (el.selected = !isUnset(v) && !!v);
		if (k === "is") return;
		if (ENUMERATED.has(k)) {
			if (isUnset(v)) el.removeAttribute(k);
			else el.setAttribute(k, String(v));
			return;
		}
		if (BOOLEAN.has(k)) {
			if (v && !isUnset(v)) el.setAttribute(k, "");
			else el.removeAttribute(k);
			return;
		}
		if (k === "capture" || k === "download") {
			if (v === true) el.setAttribute(k, "");
			else if (v === false || isUnset(v)) el.removeAttribute(k);
			else el.setAttribute(k, String(v));
			return;
		}
		if (POSITIVE.has(k) || k === "rowSpan" || k === "start") {
			if (isUnset(v) || Number.isNaN(Number(v)) || (POSITIVE.has(k) && Number(v) < 1)) el.removeAttribute(k);
			else el.setAttribute(k, String(v));
			return;
		}
		const name = ALIAS.get(k) ?? k;
		if (isUnset(v) || (typeof v === "boolean" && !/^(data|aria)-/i.test(name))) el.removeAttribute(name);
		else el.setAttribute(name, String(v));
	};
	// A custom element takes a prop as its own property where it has one.
	const setCustomProp = (el, k, v, prev) => {
		if (NOTHING.has(k)) return;
		if (k === "style") return setStyle(el, v, prev);
		if (k === "dangerouslySetInnerHTML") return setHtml(el, v, prev);
		if (listened(baseName(k)).length) return;
		if (k[0] === "o" && k[1] === "n") {
			const capture = k.endsWith("Capture");
			const type = k.slice(2, capture ? -7 : undefined);
			if (typeof prev === "function") el.removeEventListener(type, prev, capture);
			if (typeof v === "function") return void el.addEventListener(type, v, capture);
		}
		const name = ALIAS.get(k) ?? k;
		if (k in el && k !== "className") el[k] = v;
		else if (v === true) el.setAttribute(name, "");
		else if (isUnset(v) || v === false) el.removeAttribute(name);
		else el.setAttribute(name, String(v));
	};

	// ---------------------------------------------------------------- form fields
	const textValue = (v) => (typeof v === "function" || typeof v === "symbol" || v === null || v === undefined ? "" : String(v));
	const isChecked = (v) => !!v && typeof v !== "function" && typeof v !== "symbol";
	const isBox = (el) => el.localName === "input" && (el.type === "checkbox" || el.type === "radio");
	// The value last seen: an edit by the user differs from it, a value a
	// script sets does not (React's own trick, libraries rely on it).
	const track = (el) => {
		if (el._track) return;
		const key = isBox(el) ? "checked" : "value";
		let d;
		for (let p = Object.getPrototypeOf(el); p && !d; p = Object.getPrototypeOf(p)) d = Object.getOwnPropertyDescriptor(p, key);
		if (!d?.get || !d.set) return;
		let last = String(el[key]);
		Object.defineProperty(el, key, {
			get() {
				return d.get.call(this);
			},
			set(v) {
				last = String(v);
				d.set.call(this, v);
			},
			enumerable: d.enumerable,
			configurable: true,
		});
		Object.defineProperty(el, "_track", { value: { get: () => last, set: (v) => (last = v) }, configurable: true });
	};
	const edited = (el) => {
		if (!el._track) return true;
		const now = isBox(el) ? String(el.checked) : el.value;
		if (now === el._track.get()) return false;
		el._track.set(now);
		return true;
	};
	const setDefault = (el, type, v) => {
		if (type === "number" && document.activeElement === el) return;
		if (el.defaultValue !== v) el.defaultValue = v;
	};
	const startInput = (el, p) => {
		if (!isUnset(p.type) && typeof p.type !== "boolean") el.setAttribute("type", String(p.type));
		const given = p.value !== undefined && p.value !== null;
		if (given || (p.defaultValue !== undefined && p.defaultValue !== null)) {
			if (given || (p.type !== "submit" && p.type !== "reset")) {
				const first = given ? textValue(p.value) : textValue(p.defaultValue);
				if (el.value !== first) el.value = first;
				el.defaultValue = first;
			}
		}
		const on = isChecked(p.checked ?? p.defaultChecked);
		el.checked = on;
		el.defaultChecked = on;
		if (!isUnset(p.name) && typeof p.name !== "boolean") el.setAttribute("name", String(p.name));
		track(el);
	};
	const updateInput = (el, p, lastDefault) => {
		const { type } = p;
		if (!isUnset(type) && typeof type !== "boolean") {
			if (el.getAttribute("type") !== String(type)) el.setAttribute("type", String(type));
		} else el.removeAttribute("type");
		if (p.value !== undefined && p.value !== null) {
			const v = textValue(p.value);
			// `1.` is still being typed: it is the number 1 all the same.
			if (type === "number" ? (p.value === 0 && el.value === "") || el.value != p.value : el.value !== v) el.value = v;
			setDefault(el, type, v);
		} else if (type === "submit" || type === "reset") el.removeAttribute("value");
		else if (p.defaultValue !== undefined && p.defaultValue !== null) setDefault(el, type, textValue(p.defaultValue));
		else if (lastDefault !== undefined && lastDefault !== null) el.removeAttribute("value");
		if ((p.checked === undefined || p.checked === null) && p.defaultChecked !== undefined && p.defaultChecked !== null) el.defaultChecked = !!p.defaultChecked;
		if (p.checked !== undefined && p.checked !== null) {
			const on = isChecked(p.checked);
			if (el.checked !== on) el.checked = on;
		}
		if (!isUnset(p.name) && typeof p.name !== "boolean") {
			if (el.getAttribute("name") !== String(p.name)) el.setAttribute("name", String(p.name));
		} else el.removeAttribute("name");
	};
	const startTextarea = (el, p) => {
		const first = p.value ?? p.defaultValue ?? (Array.isArray(p.children) ? p.children[0] : p.children) ?? "";
		const v = textValue(first);
		el.defaultValue = v;
		if (el.value !== v) el.value = v;
		track(el);
	};
	const updateTextarea = (el, p) => {
		if (p.value !== undefined && p.value !== null) {
			const v = textValue(p.value);
			if (el.value !== v) el.value = v;
			if (p.defaultValue === undefined || p.defaultValue === null) {
				if (el.defaultValue !== v) el.defaultValue = v;
				return;
			}
		}
		const d = textValue(p.defaultValue);
		if (el.defaultValue !== d) el.defaultValue = d;
	};
	const pickOptions = (el, multiple, value, asDefault) => {
		const options = [...el.querySelectorAll("option")];
		if (multiple) {
			const want = new Set((Array.isArray(value) ? value : []).map(textValue));
			for (const o of options) {
				const on = want.has(o.value);
				if (o.selected !== on) o.selected = on;
				if (on && asDefault) o.defaultSelected = true;
			}
			return;
		}
		const want = textValue(value);
		const o = options.find((x) => x.value === want) ?? options.find((x) => !x.disabled);
		if (!o) return;
		if (!o.selected) o.selected = true;
		if (asDefault && o.value === want) o.defaultSelected = true;
	};
	const FIELD_PROPS = {
		input: new Set(words("type name checked defaultChecked value defaultValue")),
		textarea: new Set(words("value defaultValue children")),
		select: new Set(words("value defaultValue")),
	};

	// ---------------------------------------------------------------- nodes
	// One prop a node does not take leaves the rest of it.
	const attempt = (fn, ...args) => {
		try {
			fn(...args);
		} catch (err) {
			L.reportError(err);
		}
	};
	const childNs = (f) => {
		if (f.ns !== undefined) return f.ns;
		let ns;
		if (f.tag === ROOT) ns = f.root.container.namespaceURI ?? HTML_NS;
		else if (f.tag === PORT) ns = f.type.namespaceURI ?? HTML_NS;
		else if (f.tag === HOST && f.type === "svg") ns = SVG_NS;
		else if (f.tag === HOST && f.type === "math") ns = MATH_NS;
		else if (f.tag === HOST && f.type === "foreignObject") ns = HTML_NS;
		else ns = childNs(f.parent);
		return (f.ns = ns);
	};
	// Events that do not bubble, heard at the element itself.
	const MEDIA = words("abort canplay canplaythrough durationchange emptied encrypted ended error loadeddata loadedmetadata loadstart pause play playing progress ratechange resize seeked seeking stalled suspend timeupdate volumechange waiting");
	const AT_ELEMENT = new Set([...words("beforetoggle cancel close invalid load scroll scrollend toggle"), ...MEDIA]);
	const HAS_OWN = {
		img: ["error", "load"],
		image: ["error", "load"],
		link: ["error", "load"],
		script: ["error", "load"],
		style: ["error", "load"],
		iframe: ["load"],
		object: ["load"],
		embed: ["error", "load"],
		source: ["error"],
		video: MEDIA,
		audio: MEDIA,
		details: ["toggle"],
		dialog: ["beforetoggle", "toggle", "cancel", "close"],
		input: ["invalid"],
		select: ["invalid"],
		textarea: ["invalid"],
	};
	const noop = () => {};
	// The page waits only for events someone listens for, and at an element
	// that is one of its handlers: a listener that does nothing says so.
	const mark = (f, props) => {
		const el = f.node;
		let want = null;
		for (const k of Object.keys(props))
			if (isHandler(k) && typeof props[k] === "function") {
				want ??= new Set();
				for (const t of typesMarked(baseName(k), f.type, props)) want.add(t);
				hear(f.root, baseName(k));
			}
		if ((f.type === "input" || f.type === "textarea" || f.type === "select") && (props.value !== undefined || props.checked !== undefined)) {
			hear(f.root, "onChange");
			if (props.type === "number") hear(f.root, "onBlur");
		}
		if (typeof props.action === "function" || typeof props.formAction === "function") hear(f.root, "onSubmit");
		const old = el._marks;
		if (old) for (const t of old) if (!want?.has(t)) el.removeEventListener(t, noop);
		if (want)
			for (const t of want)
				if (!old?.has(t)) {
					el.addEventListener(t, noop);
					if (t === "scroll" || t === "scrollend") D.listenQuietly(el, t, atElement, false, L.ownerOf(f.root));
				}
		if (want || old) el._marks = want;
	};
	const typesMarked = (name, tag, props) => {
		if (name === "onChange") {
			if (tag === "select" || props.type === "file") return ["change", "input"];
			return props.type === "checkbox" || props.type === "radio" ? ["change", "click", "input"] : ["change", "input"];
		}
		if (name === "onFocus") return ["focus", "focusin"];
		if (name === "onBlur") return ["blur", "focusout"];
		if (name === "onMouseEnter" || name === "onMouseLeave" || name === "onPointerEnter" || name === "onPointerLeave") return [name.slice(2).toLowerCase()];
		const t = NATIVE.get(name);
		return t ? [t] : [];
	};
	const place = {
		// What belongs in <head> goes there, wherever it is drawn: React
		// keeps styles with a `precedence` for good, once per `href`.
		away(f, props) {
			if (childNs(f.parent) !== HTML_NS || props.itemProp !== undefined) return null;
			switch (f.type) {
				case "title":
				case "meta":
					return "with";
				case "style":
					return typeof props.precedence === "string" && typeof props.href === "string" && props.href !== "" ? "stays" : null;
				case "link":
					if (typeof props.rel !== "string" || typeof props.href !== "string" || props.href === "" || props.onLoad || props.onError) return null;
					if (props.rel === "stylesheet") return typeof props.precedence === "string" && props.disabled === undefined ? "stays" : null;
					return "with";
				case "script":
					return props.async && typeof props.src === "string" && props.src !== "" && !props.onLoad && !props.onError ? "stays" : null;
				default:
					return null;
			}
		},
		known(f, props) {
			const key = f.type === "script" ? "src" : f.type === "style" ? "data-href" : "href";
			const want = props[f.type === "script" ? "src" : "href"];
			return [...document.head.querySelectorAll(f.type)].find((e) => e.getAttribute(key) === want) ?? null;
		},
	};
	// The component a node was drawn for. Kept off the node, as the place of
	// an instance is (react.js).
	const { of: fiberOf, set: setFiber } = L.notes();
	// All trees use this one, and a plugin reaches it from its own.
	const host = Object.freeze({
		create(f, props) {
			const ns = f.type === "svg" ? SVG_NS : f.type === "math" ? MATH_NS : childNs(f.parent);
			const where = f.type.length < 7 ? place.away(f, props) : null;
			if (where !== null) {
				f.away = true;
				f.stays = where === "stays";
				const there = f.stays ? place.known(f, props) : null;
				if (there !== null) {
					f.found = true;
					return there;
				}
			}
			const el = ns === HTML_NS ? document.createElement(f.type) : document.createElementNS(ns, f.type);
			setFiber(el, f);
			return el;
		},
		text: (s) => document.createTextNode(s),
		// Its children are in it by now, as a select's value needs.
		created(f, props) {
			if (f.found) return;
			const el = f.node;
			const tag = f.type;
			for (const t of HAS_OWN[tag] ?? []) D.listenQuietly(el, t, atElement, false, L.ownerOf(f.root));
			if (isCustom(tag)) {
				for (const k of Object.keys(props)) if (props[k] !== undefined) attempt(setCustomProp, el, k, props[k], undefined);
			} else {
				const field = FIELD_PROPS[tag];
				if (tag === "select" && props.multiple) el.multiple = true;
				for (const k of Object.keys(props)) if (!field?.has(k) && props[k] !== undefined && props[k] !== null) attempt(setProp, el, tag, k, props[k], undefined);
			}
			if (f.stays && tag !== "script") {
				if (tag === "style") {
					el.removeAttribute("href");
					el.setAttribute("data-href", props.href);
				}
				el.removeAttribute("precedence");
				el.setAttribute("data-precedence", props.precedence);
			}
			if (tag === "textarea") startTextarea(el, props);
			else if (isWords(props.children)) setText(el, String(props.children));
			if (tag === "input") startInput(el, props);
			else if (tag === "select") {
				if (props.value !== undefined && props.value !== null) pickOptions(el, !!props.multiple, props.value, false);
				else if (props.defaultValue !== undefined && props.defaultValue !== null) pickOptions(el, !!props.multiple, props.defaultValue, true);
			}
			mark(f, props);
		},
		mounted(f) {
			// Another component may have brought the same one meanwhile.
			const there = f.stays && !f.found ? place.known(f, f.props) : null;
			if (there !== null) {
				f.found = true;
				f.node = there;
			}
			if (f.away && !f.found) {
				const { head } = document;
				const same = f.type === "style" || (f.type === "link" && f.stays) ? [...head.querySelectorAll("[data-precedence]")].filter((e) => e.getAttribute("data-precedence") === f.props.precedence).at(-1) : null;
				if (same) head.insertBefore(f.node, same.nextSibling);
				else head.appendChild(f.node);
			}
			if (f.props.autoFocus && (f.type === "button" || f.type === "input" || f.type === "select" || f.type === "textarea")) f.node.focus();
		},
		// Text it held gives way to elements.
		emptied(f, prev, next) {
			const held = (p) => f.type !== "textarea" && (isWords(p.children) || (p.dangerouslySetInnerHTML?.__html ?? null) !== null);
			if (held(prev) && !held(next)) f.node.textContent = "";
		},
		update(f, prev, next) {
			if (f.found || prev === next) return;
			const el = f.node;
			const tag = f.type;
			if (isCustom(tag)) {
				for (const k of Object.keys(prev)) if (!has(next, k) && prev[k] !== undefined) attempt(setCustomProp, el, k, undefined, prev[k]);
				for (const k of Object.keys(next)) if (next[k] !== prev[k]) attempt(setCustomProp, el, k, next[k], prev[k]);
				if (isWords(next.children) && next.children !== prev.children) setText(el, String(next.children));
				mark(f, next);
				return;
			}
			const field = FIELD_PROPS[tag];
			let handlers = false;
			for (const k of Object.keys(prev)) {
				if (has(next, k) || prev[k] === undefined || prev[k] === null) continue;
				if (isHandler(k)) handlers = true;
				else if (!field?.has(k)) attempt(setProp, el, tag, k, null, prev[k]);
			}
			for (const k of Object.keys(next)) {
				const v = next[k];
				const p = prev[k];
				if (v === p) continue;
				if (isHandler(k) || k === "action" || k === "formAction") handlers ||= typeof v !== typeof p;
				if (isHandler(k)) continue;
				if (!field?.has(k) && !((v === undefined || v === null) && (p === undefined || p === null))) attempt(setProp, el, tag, k, v, p);
			}
			if (tag !== "textarea" && isWords(next.children) && next.children !== prev.children) setText(el, String(next.children));
			if (tag === "input") updateInput(el, next, prev.defaultValue);
			else if (tag === "textarea") updateTextarea(el, next);
			else if (tag === "select") {
				if (next.value !== undefined && next.value !== null) pickOptions(el, !!next.multiple, next.value, false);
				else if (!!next.multiple !== !!prev.multiple) pickOptions(el, !!next.multiple, next.defaultValue ?? (next.multiple ? [] : ""), next.defaultValue !== undefined);
			}
			if (handlers || (field && next.type !== prev.type)) mark(f, next);
		},
		hide(n, on, props) {
			if (n.nodeType === 3) n.data = on ? "" : props;
			else if (on) n.style.setProperty("display", "none", "important");
			else {
				const v = props.style?.display;
				if (v === undefined || v === null || typeof v === "boolean" || v === "") n.style.removeProperty("display");
				else n.style.setProperty("display", String(v).trim());
			}
		},
		portal(f) {
			listenTo(f.root, f.type);
		},
		portalGone(f) {
			leave(f.root, f.type);
		},
		clear(container) {
			if (container.firstChild) container.textContent = "";
		},
	});

	// ---------------------------------------------------------------- events
	// The prop each event runs, and back.
	const NAMES = new Map([
		["dblclick", "onDoubleClick"],
		["focusin", "onFocus"],
		["focusout", "onBlur"],
	]);
	for (const k of words(
		"abort animationEnd animationIteration animationStart auxClick beforeInput beforeToggle cancel canPlay canPlayThrough click close compositionEnd compositionStart compositionUpdate contextMenu copy cut drag dragEnd dragEnter dragExit dragLeave dragOver dragStart drop durationChange emptied encrypted ended error gotPointerCapture input invalid keyDown keyPress keyUp load loadedData loadedMetadata loadStart lostPointerCapture mouseDown mouseMove mouseOut mouseOver mouseUp paste pause play playing pointerCancel pointerDown pointerMove pointerOut pointerOver pointerUp progress rateChange reset resize scroll scrollEnd seeked seeking select stalled submit suspend timeUpdate toggle touchCancel touchEnd touchMove touchStart transitionCancel transitionEnd transitionRun transitionStart volumeChange waiting wheel",
	))
		NAMES.set(k.toLowerCase(), `on${k[0].toUpperCase()}${k.slice(1)}`);
	const NATIVE = new Map([...NAMES].map(([t, n]) => [n, t]));
	const baseName = (k) => (k.endsWith("Capture") && !NATIVE.has(k) ? k.slice(0, -7) : k);
	const DISCRETE = new Set(
		words(
			"beforetoggle cancel click close contextmenu copy cut auxclick dblclick dragend dragstart drop focusin focusout input invalid keydown keypress keyup mousedown mouseup paste pause play pointercancel pointerdown pointerup ratechange reset resize seeked submit toggle touchcancel touchend touchstart volumechange change selectionchange compositionstart compositionend compositionupdate beforeinput select",
		),
	);
	const listened = (name) => {
		if (name === "onChange") return ["change", "click", "input"];
		if (name === "onMouseEnter" || name === "onMouseLeave") return ["mouseover", "mouseout"];
		if (name === "onPointerEnter" || name === "onPointerLeave") return ["pointerover", "pointerout"];
		const t = NATIVE.get(name);
		return t ? [t] : [];
	};
	const listenAt = (root, container, type) => {
		const on = (capture) => {
			const fn = (ev) => atRoot(root, container, ev, capture);
			D.listenQuietly(container, type, fn, capture, L.ownerOf(root));
			root.containers.get(container).stops.push(() => container.removeEventListener(type, fn, capture));
		};
		on(true);
		if (!AT_ELEMENT.has(type)) on(false);
	};
	// A container (its own, a portal's) hears what any handler so far needs.
	const listenTo = (root, container) => {
		const there = root.containers.get(container);
		if (there) return void there.used++;
		root.containers.set(container, { used: 1, stops: [] });
		for (const t of root.types) listenAt(root, container, t);
	};
	// Nobody draws into it any more: nothing of it is kept.
	const leave = (root, container) => {
		const there = root.containers.get(container);
		if (!there || --there.used > 0) return;
		root.containers.delete(container);
		for (const stop of there.stops) stop();
	};
	const hear = (root, name) => {
		if (root.heard.has(name)) return;
		root.heard.add(name);
		for (const t of listened(name))
			if (!root.types.has(t)) {
				root.types.add(t);
				for (const c of root.containers.keys()) listenAt(root, c, t);
			}
	};
	const nearest = (node) => {
		for (let n = node; n; n = n.parentNode ?? n.host) if (fiberOf(n)?.gone === false) return fiberOf(n);
		return null;
	};
	const containerOf = (f) => (f.tag === ROOT ? f.root.container : f.tag === PORT ? f.type : null);
	// The part of the tree `container` hears an event on `f` for. A portal's
	// events reach the components around it at the portal's own container,
	// and a root inside another's nodes is a place in that one.
	const heardAt = (f, container) => {
		let from = f;
		let n = f;
		climb: while (n !== null) {
			let c = containerOf(n);
			if (c === null) {
				n = n.parent;
				continue;
			}
			if (c === container) return from;
			if (n.tag === PORT) for (let up = n.parent; up !== null; up = up.parent) if (containerOf(up) === container) return null;
			for (; c; c = c.parentNode ?? c.host) {
				const outer = nearest(c);
				if (outer === null) return null;
				if (outer.root !== n.root || n.tag === PORT) {
					n = from = outer;
					continue climb;
				}
			}
			return null;
		}
		return null;
	};
	const atRoot = (root, container, ev, capture) => {
		const target = ev.target?.nodeType === 3 ? ev.target.parentNode : ev.target;
		const f = heardAt(nearest(target), container);
		if (f !== null && f.root === root) run(root, ev, f, target, capture, !capture);
	};
	const atElement = (ev) => {
		const f = nearest(ev.target);
		if (f !== null) run(f.root, ev, f, ev.target, false, false);
	};

	const yes = () => true;
	const no = () => false;
	const UI = ["view", "detail"];
	const KEYS = ["ctrlKey", "shiftKey", "altKey", "metaKey", "getModifierState"];
	const MOUSE = [...UI, ...KEYS, ...words("screenX screenY clientX clientY pageX pageY button buttons relatedTarget movementX movementY")];
	const POINTER = [...MOUSE, ...words("pointerId width height pressure tangentialPressure tiltX tiltY twist pointerType isPrimary")];
	const KEYBOARD = [...UI, ...KEYS, ...words("key code location repeat locale charCode keyCode which")];
	const FIELDS = [
		[/^(click|dblclick|auxclick|contextmenu|mouse)/, MOUSE],
		[/^(pointer|gotpointer|lostpointer)/, POINTER],
		[/^key/, KEYBOARD],
		[/^(drag|drop)/, [...MOUSE, "dataTransfer"]],
		[/^wheel$/, [...MOUSE, "deltaX", "deltaY", "deltaZ", "deltaMode"]],
		[/^(focus|blur)/, [...UI, "relatedTarget"]],
		[/^touch/, [...UI, ...KEYS, "touches", "targetTouches", "changedTouches"]],
		[/^animation/, ["animationName", "elapsedTime", "pseudoElement"]],
		[/^transition/, ["propertyName", "elapsedTime", "pseudoElement"]],
		[/^(copy|cut|paste)$/, ["clipboardData"]],
		[/^(composition|beforeinput)/, ["data"]],
		[/^(before)?toggle$/, ["newState", "oldState"]],
		[/^scroll/, UI],
	];
	const fieldsOf = new Map();
	const fieldsFor = (type) => {
		let list = fieldsOf.get(type);
		if (!list) fieldsOf.set(type, (list = FIELDS.find(([re]) => re.test(type))?.[1] ?? []));
		return list;
	};
	class SyntheticEvent {
		constructor(name, type, inst, native, target) {
			this._reactName = name;
			this._targetInst = inst;
			this.type = type;
			this.nativeEvent = native;
			this.target = target;
			this.currentTarget = null;
			this.eventPhase = native.eventPhase;
			this.bubbles = native.bubbles;
			this.cancelable = native.cancelable;
			this.timeStamp = native.timeStamp || Date.now();
			this.defaultPrevented = native.defaultPrevented;
			this.isTrusted = native.isTrusted;
			for (const k of fieldsFor(type)) {
				const v = native[k];
				this[k] = typeof v === "function" ? v.bind(native) : v;
			}
			this.isDefaultPrevented = native.defaultPrevented ? yes : no;
			this.isPropagationStopped = no;
		}
		preventDefault() {
			this.defaultPrevented = true;
			this.nativeEvent?.preventDefault?.();
			this.isDefaultPrevented = yes;
		}
		stopPropagation() {
			this.nativeEvent?.stopPropagation?.();
			this.isPropagationStopped = yes;
		}
		persist() {}
		isPersistent() {
			return true;
		}
	}
	const PRESSED = /^on(Click|DoubleClick|MouseDown|MouseMove|MouseUp|MouseEnter)(Capture)?$/;
	const handlerOf = (f, name) => {
		const fn = f.props?.[name];
		if (typeof fn !== "function") return null;
		return f.props.disabled && PRESSED.test(name) && /^(button|input|select|textarea)$/.test(f.type) ? null : fn;
	};
	// The handlers from `f` up, up to (not with) `until`.
	const handlersUp = (f, name, onlyHere, until) => {
		const out = [];
		for (let n = f; n !== null && n !== until; n = n.parent) {
			if (n.tag !== HOST) continue;
			const fn = handlerOf(n, name);
			if (fn) out.push([n, fn, n.node]);
			if (onlyHere) break;
		}
		return out;
	};
	// Capturing handlers from the top, then the others from the bottom.
	const bothWays = (f, name) => [...handlersUp(f, `${name}Capture`).reverse(), ...handlersUp(f, name)];
	const play = (event, list) => {
		let last = null;
		for (const [f, fn, node] of list) {
			if (f !== last && event.isPropagationStopped()) return;
			last = f;
			event.currentTarget = node;
			try {
				fn(event);
			} catch (err) {
				L.reportError(err);
			}
			event.currentTarget = null;
		}
	};
	const above = (f) => {
		let n = f.parent;
		while (n !== null && n.tag !== HOST) n = n.parent;
		return n;
	};
	const common = (a, b) => {
		const seen = new Set();
		for (let n = a; n !== null; n = above(n)) seen.add(n);
		for (let n = b; n !== null; n = above(n)) if (seen.has(n)) return n;
		return null;
	};
	const TEXT_TYPES = /^(color|date|datetime|datetime-local|email|month|number|password|range|search|tel|text|time|url|week)$/;
	// The element whose value `type` says changed, for `onChange`.
	const changed = (el, f, type) => {
		if (f === null || f.tag !== HOST) return false;
		const tag = el?.localName;
		if (tag === "select" || (tag === "input" && el.type === "file")) return type === "change";
		if (tag === "textarea" || (tag === "input" && TEXT_TYPES.test(el.type))) return (type === "input" || type === "change") && edited(el);
		if (tag === "input" && isBox(el)) return type === "click" && edited(el);
		return isCustom(f.type) && type === "change";
	};
	let restore = [];
	// An event a handler sets off belongs to the one it handles: fields
	// are put back at the end of that.
	let inside = false;
	const run = (root, ev, f, target, capture, rest) => {
		const { type } = ev;
		const outer = !inside;
		const queue = [];
		const name = NAMES.get(type);
		if (name && !(type === "click" && ev.button === 2) && !(type === "keypress" && ev.charCode === 0 && ev.keyCode !== 13)) {
			const list = handlersUp(f, capture ? `${name}Capture` : name, !capture && (type === "scroll" || type === "scrollend"));
			if (list.length) queue.push([new SyntheticEvent(name, type === "focusin" ? "focus" : type === "focusout" ? "blur" : type, f, ev, target), capture ? list.reverse() : list]);
		}
		if (rest) {
			if (/^(mouse|pointer)(over|out)$/.test(type)) {
				const out = type.endsWith("out");
				const other = ev.relatedTarget ? nearest(ev.relatedTarget) : null;
				if (out || other === null) {
					const from = out ? f : null;
					const to = out ? (other?.tag === HOST ? other : null) : f;
					if (from !== to) {
						const stem = type.startsWith("mouse") ? "Mouse" : "Pointer";
						const top = from && to ? common(from, to) : null;
						const add = (at, word, node, related) => {
							if (at === null) return;
							const list = handlersUp(at, `on${stem}${word}`, false, top);
							if (!list.length) return;
							const e = new SyntheticEvent(`on${stem}${word}`, `${stem}${word}`.toLowerCase(), at, ev, node);
							e.relatedTarget = related;
							queue.push([e, word === "Enter" ? list.reverse() : list]);
						};
						add(from, "Leave", from?.node ?? null, to?.node ?? null);
						add(to, "Enter", to?.node ?? null, from?.node ?? null);
					}
				}
			}
			if (type === "change" || type === "input" || type === "click") {
				const el = f.node;
				if (changed(el, f, type)) {
					restore.push(el);
					const list = bothWays(f, "onChange");
					if (list.length) queue.push([new SyntheticEvent("onChange", "change", null, ev, target), list]);
				}
			}
			// A number's attribute waits until its field is left.
			if (type === "focusout" && f.type === "input" && f.node.type === "number" && (f.props.value ?? null) !== null) setDefault(f.node, null, f.node.value);
			if (type === "submit" && f.type === "form") {
				const by = ev.submitter;
				const act = fiberOf(by)?.props?.formAction ?? f.props.action;
				if (typeof act === "function") queue.push([new SyntheticEvent("action", "action", null, ev, target), [[f, (e) => send(f, act, by, e), target]]]);
			}
		}
		if (queue.length) {
			const go = () => {
				for (const [e, list] of queue) play(e, list);
			};
			inside = true;
			if (DISCRETE.has(type)) batch(go);
			else go();
			inside = !outer;
		}
		if (restore.length && outer) {
			const list = restore;
			restore = [];
			flushSync();
			for (const el of list) putBack(el);
		}
	};
	// A controlled field shows its prop again unless a handler took the edit.
	const putBack = (el) => {
		const f = fiberOf(el);
		if (!f || f.gone) return;
		const p = f.props;
		if (f.type === "input") {
			updateInput(el, p, p.defaultValue);
			if (p.type === "radio" && p.name !== undefined && p.name !== null) {
				let top = el;
				while (top.parentNode) top = top.parentNode;
				const others = [...top.querySelectorAll('input[type="radio"]')].filter((o) => o !== el && o.name === String(p.name) && fiberOf(o)?.gone === false);
				for (const o of others) updateInput(o, fiberOf(o).props, fiberOf(o).props.defaultValue);
				for (const o of others) edited(o);
			}
		} else if (f.type === "textarea") {
			if (p.value !== undefined && p.value !== null) updateTextarea(el, p);
		} else if (f.type === "select" && p.value !== undefined && p.value !== null) pickOptions(el, !!p.multiple, p.value, false);
	};

	// `<form action={fn}>`: the function gets the form's data, and the form
	// its first values back once it is done.
	const IDLE = Object.freeze({ pending: false, data: null, method: null, action: null });
	const send = (f, act, by, e) => {
		if (e.nativeEvent.defaultPrevented) return;
		e.preventDefault();
		const form = f.node;
		const data = new g.FormData(form, by ?? undefined);
		const status = (s) => {
			f.status = s;
			for (const x of f.asking ?? []) schedule(x);
		};
		runTransition(
			(on) => {
				status(on ? { pending: true, data, method: form.method, action: act } : IDLE);
				if (!on && !f.gone) form.reset?.();
			},
			() => act(data),
			f,
		);
	};
	const useFormStatus = () => {
		const me = currentFiber();
		if (me === null) throw new Error("Invalid hook call. Hooks can only be called inside of the body of a function component.");
		me.w.changed = true;
		for (let n = me.parent; n !== null; n = n.parent)
			if (n.tag === HOST && n.type === "form") {
				(n.asking ??= new Set()).add(me);
				return n.status ?? IDLE;
			}
		return IDLE;
	};

	// ---------------------------------------------------------------- roots
	const createHostRoot = (container, options) => {
		const tree = createTree(container, { host, ...options });
		const { root } = tree;
		Object.assign(root, { containers: new Map(), types: new Set(), heard: new Set() });
		listenTo(root, container);
		return {
			...tree,
			unmount() {
				tree.unmount();
				leave(root, container);
			},
		};
	};
	const createRoot = (container, options) => {
		// Nothing to draw into (an anchor this app does not have): the plugin
		// goes on without this part.
		if (!isNode(container)) return { render() {}, unmount() {} };
		const { root, render, unmount } = createHostRoot(container, {
			lower: (kind, props, name, f) => L.reactLuna.lower(kind, props, name, f),
			// A component that threw shows what it was given to hold, or says so.
			fallback: (f, props, error, times) => (times === 1 && props?.children !== undefined ? props.children : React.createElement("span", { "data-luna-error": L.reactCore.nameOf(f.type) }, `(${L.reactCore.nameOf(f.type)} error)`)),
			onCaught: options?.onCaughtError,
			onUncaught: options?.onUncaughtError,
			prefix: options?.identifierPrefix,
		});
		return { _internalRoot: root, render: (element) => render(element), unmount: () => unmount() };
	};
	const reactDomClient = {
		createRoot,
		hydrateRoot(container, element, options) {
			const root = createRoot(container, options);
			root.render(element);
			return root;
		},
		version: VERSION,
	};
	reactDomClient.default = reactDomClient;
	const addToHead = (tag, attrs) => {
		const key = tag === "script" ? "src" : "href";
		if ([...document.head.querySelectorAll(tag)].some((e) => e.getAttribute(key) === attrs[key] && e.getAttribute("rel") === (attrs.rel ?? null))) return;
		const el = document.createElement(tag);
		for (const [k, v] of Object.entries(attrs)) if (v !== undefined && v !== null) el.setAttribute(k, v === true ? "" : String(v));
		document.head.appendChild(el);
	};
	const legacy = new WeakMap();
	const reactDom = {
		createPortal(children, container, key = null) {
			if (!isNode(container)) return null;
			return { $$typeof: PORTAL, key: key === null || key === undefined ? null : String(key), children, containerInfo: container, implementation: null };
		},
		flushSync,
		preconnect(href) {
			if (typeof href === "string" && href) addToHead("link", { rel: "preconnect", href });
		},
		prefetchDNS(href) {
			if (typeof href === "string" && href) addToHead("link", { rel: "dns-prefetch", href });
		},
		preinit(href, options) {
			if (typeof href !== "string" || !href) return;
			if (options?.as === "style") addToHead("link", { rel: "stylesheet", href, "data-precedence": options.precedence ?? "default" });
			else if (options?.as === "script") addToHead("script", { src: href, async: true });
		},
		preinitModule(href) {
			if (typeof href === "string" && href) addToHead("script", { src: href, async: true, type: "module" });
		},
		preload(href, options) {
			if (typeof href === "string" && href && typeof options?.as === "string") addToHead("link", { rel: "preload", href, as: options.as });
		},
		preloadModule(href) {
			if (typeof href === "string" && href) addToHead("link", { rel: "modulepreload", href });
		},
		requestFormReset: (form) => void form?.reset?.(),
		unstable_batchedUpdates: (fn, a) => fn(a),
		useFormState: React.useActionState,
		useFormStatus,
		version: VERSION,
		// Gone from React 19; code built for an older one still calls them.
		render(element, container, callback) {
			if (!isNode(container)) return;
			let root = legacy.get(container);
			if (!root) legacy.set(container, (root = createRoot(container)));
			flushSync(() => root.render(element));
			callback?.();
		},
		unmountComponentAtNode(container) {
			legacy.get(container)?.unmount();
			return legacy.delete(container);
		},
		createRoot,
		hydrateRoot: reactDomClient.hydrateRoot,
	};
	reactDom.default = reactDom;
	Object.assign(L.react, { reactDom, reactDomClient });
	L.reactDom = { SyntheticEvent, createHostRoot, isNode };
})();
