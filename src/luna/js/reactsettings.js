// A plugin's Settings as native controls. The component runs on a React root
// of its own whose nodes are never in the document; after each change the
// panel is read from them: `<input>`, `<select>`, `<button>` and the
// `@luna/ui` and MUI components become the page's own controls, everything
// else its words. What the user does to a control happens to the element it
// stands for, as the browser's own events.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const D = L.dom;
	const { document } = g;
	const { ACT, FUNC, HOST, ROOT, SUSP, TEXT, WRAP, flushSync, isWords, nameOf } = L.reactCore;
	const { SyntheticEvent, createHostRoot } = L.reactDom;
	const { choicesOf, completions, flatItems, held, hold, inner, isReadOnly, kindOf, lowerSetting, num, optionsOf, sameJson, textOf, textOnly } = L.reactLuna;
	const { createElement } = L.react.React;

	const BLOCK = new Set(["div", "p", "section", "article", "header", "footer", "main", "nav", "aside", "form", "fieldset", "ul", "ol", "li", "h1", "h2", "h3", "h4", "h5", "h6", "table", "tr", "thead", "tbody", "dl", "dt", "dd", "pre", "blockquote", "details", "summary", "legend", "figure", "figcaption", "address"]);
	const SKIP = new Set(["svg", "style", "script", "canvas", "img", "picture", "video", "audio", "iframe", "noscript", "template", "link", "meta", "title", "head", "hr", "option", "optgroup", "datalist", "map", "object", "embed", "dialog"]);
	const HEADING = /^h[1-6]$/;
	// The words of an attribute: a number (`placeholder={30}`) is one too.
	const opt = (v) => (typeof v === "string" ? v : typeof v === "number" ? String(v) : undefined);
	const isText = (n) => n?.kind === "text" && !n.id;
	const hasInteractive = (nodes) => nodes.some((n) => n && typeof n === "object" && (n.id || n.kind === "link" || (Array.isArray(n.children) && hasInteractive(n.children))));
	// The words of HTML a plugin put into an element as it is.
	const htmlWords = (n) => {
		if (n.nodeType === 3) return n.data.replace(/\s+/g, " ");
		if (n.nodeType !== 1 || SKIP.has(n.localName)) return "";
		const inner = [...n.childNodes].map(htmlWords).join("");
		return n.localName === "br" ? "\n" : BLOCK.has(n.localName) ? `\n${inner}\n` : inner;
	};
	// Whether an inline element's horizontal margin or padding leaves room
	// before and after its words: `[before, after]`.
	const sideRoom = (style) => {
		if (!style || typeof style !== "object") return [false, false];
		const len = (v) => {
			const m = /^\s*(-?[\d.]+)/.exec(String(v ?? ""));
			return m ? Number(m[1]) > 0 : false;
		};
		const sides = (v) => {
			const p = String(v ?? "").trim().split(/\s+/);
			if (!p[0]) return [false, false];
			return [len(p[p.length === 4 ? 3 : p.length > 1 ? 1 : 0]), len(p[p.length > 1 ? 1 : 0])];
		};
		const [ml, mr] = sides(style.margin);
		const [pl, pr] = sides(style.padding);
		const pick = (side, ...keys) => {
			for (const k of keys) if (style[k] !== undefined) return len(style[k]);
			return side;
		};
		return [pick(ml, "marginLeft", "marginInlineStart") || pick(pl, "paddingLeft", "paddingInlineStart"), pick(mr, "marginRight", "marginInlineEnd") || pick(pr, "paddingRight", "paddingInlineEnd")];
	};
	const backgroundOf = (props) => {
		const st = props?.style && typeof props.style === "object" ? props.style : null;
		const sx = props?.sx && typeof props.sx === "object" ? props.sx : null;
		const raw = st?.backgroundColor ?? st?.background ?? sx?.backgroundColor ?? sx?.background ?? sx?.bgcolor;
		if (typeof raw !== "string") return undefined;
		const trimmed = raw.trim();
		return !trimmed || /^(?:transparent|none|inherit|initial|unset)$/i.test(trimmed) ? undefined : trimmed;
	};
	// A field that records keys: it reacts to keydown and has no text input
	// of its own (quickExclusiveMode's keybind).
	const isCapture = (p) => typeof p.onKeyDown === "function" && (isReadOnly(p) || (typeof p.onChange !== "function" && typeof p.onInput !== "function"));

	// ---------------------------------------------------------------- the user's input
	const send = (el, type, init) => {
		D.dispatch(el, D.eventFor(type, init));
		flushSync();
	};
	const press = (el) => {
		D.clickWith(el, D.eventFor("click", { button: 0, detail: 1 }));
		flushSync();
	};
	// The field gets focus, the new value, and is left again.
	const edit = (el, value) => {
		send(el, "focus");
		send(el, "focusin");
		D.setRaw(el, "value", String(value));
		send(el, "input", { inputType: "insertText" });
		send(el, "change");
		send(el, "blur");
		send(el, "focusout");
	};
	// The user in a text field, as it goes: it gets the focus with the first
	// thing they do, hears of each edit and of Enter, and is left.
	let fields = 0;
	const inField = (el, { typed, edit: number, key, left }) => {
		if (!el._entered) {
			el._entered = true;
			el._userEdit = false;
			el._changeBase = el.value;
			send(el, "focus");
			send(el, "focusin");
		}
		if (number !== undefined) el._heard = number;
		if (typed !== undefined && typed !== el.value && !el.readOnly) {
			el._value = typed;
			el._userEdit = true;
			send(el, "input", { inputType: "insertText" });
		}
		if (key !== undefined) {
			D.keystroke(el, { key, code: key, inputType: key === "Enter" ? "insertLineBreak" : undefined });
			flushSync();
			send(el, "keyup", { key, code: key });
		}
		if (left) {
			el._entered = false;
			D.changeIfEdited(el);
			flushSync();
			send(el, "blur");
			send(el, "focusout");
		}
	};
	// The event of a component that has no field of its own: MUI hands its
	// value over as the target's.
	const eventOn = (p, over, tag = "input") => {
		const el = document.createElement(tag);
		for (const k of Object.keys(p)) if ((k === "id" || k === "name" || k === "type" || /^(data|aria)-/.test(k)) && p[k] !== undefined && p[k] !== null) el.setAttribute(k, String(p[k]));
		for (const [k, v] of Object.entries({ name: p.name, id: p.id, ...over })) if (v !== undefined) Object.defineProperty(el, k, { value: v, writable: true, enumerable: true, configurable: true });
		const e = new SyntheticEvent("onChange", "change", null, D.eventFor("change", {}), el);
		e.currentTarget = el;
		return e;
	};

	class SettingsRoot {
		constructor(name, Comp) {
			this.name = name;
			this.Comp = Comp;
			this.handlers = new Map();
			this.fields = new Map();
			this.onTree = null;
			this.dead = false;
			this.view = null;
			this.out = null;
			this.sent = "";
		}
		// Draws the panel now, and gives back its tree.
		render() {
			if (this.dead) return this.out;
			this.view ??= createHostRoot(D.panelRoot(), {
				plugin: this.name,
				run: (fn) => D.offPage(() => D.runAs(this.name, fn)),
				lower: lowerSetting,
				fallback: (f, props, error, times) => this.fallback(f, props, error, times),
				onSettled: (again) => this.read(again),
			});
			flushSync(() => this.view.render(createElement(this.Comp, {})));
			return this.out;
		}
		invalidate() {
			if (!this.dead && this.view) this.view.render(createElement(this.Comp, {}));
		}
		unmount() {
			this.dead = true;
			this.view?.unmount();
		}
		// One component that throws does not blank the panel: what it was
		// given to hold is shown, or a note. The Settings itself throwing is
		// Luna's error boundary, "Settings crashed" with a Retry button.
		fallback(f, props, error, times) {
			let top = f.parent;
			while (top !== null && top.tag === WRAP) top = top.parent;
			const text = String(error?.message ?? error);
			if (top?.tag === ROOT) return createElement(Crashed, { error: text });
			if (times === 1 && props?.children !== undefined && props.children !== null) return props.children;
			return `(${nameOf(f.type)} could not be drawn: ${text})`;
		}
		input(id, value, field) {
			if (id === "__retry") return undefined;
			if (field) {
				// None: the plugin took the field away as it was typed in.
				const el = this.fields.get(id);
				return el && D.offPage(() => inField(el, field));
			}
			const fn = this.handlers.get(id);
			if (fn === undefined) throw new Error(`No setting with id ${id}`);
			return D.offPage(() => fn(value));
		}
		handler(path, fn) {
			this.handlers.set(path, fn);
			return path;
		}

		// ---- reading the panel
		// `again`: only effects ran since, which may have changed a field.
		read(again) {
			if (this.dead) return;
			this.handlers = new Map();
			this.fields = new Map();
			this.byId = new Map();
			this.labelFor = [];
			const nodes = this.kids(this.view.root.top, "r");
			for (const lf of this.labelFor) {
				const c = this.byId.get(lf.id);
				if (c && !c.title) {
					c.title = lf.node.text;
					lf.node._drop = true;
				}
			}
			const out = { kind: "group", children: this.finish(nodes) };
			if (again) {
				if (JSON.stringify(out) === this.sent) return;
			}
			this.out = out;
			this.sent = JSON.stringify(out);
			this.onTree?.(out);
		}
		// Tidy text, drop what was consumed as a label, strip internal flags.
		finish(nodes) {
			const out = [];
			for (const n of nodes) {
				if (n._drop) continue;
				if (isText(n)) {
					const text = String(n.text).replace(/[ \t\r\f]+/g, " ").replace(/ ?\n ?/g, "\n").replace(/\n{3,}/g, "\n\n").trim();
					if (!text) continue;
					const c = { kind: "text", text };
					if (n.title) c.title = true;
					if (n.desc) c.desc = n.desc;
					if (n.severity) c.severity = n.severity;
					if (n.loading) c.loading = true;
					out.push(c);
					continue;
				}
				if (n.children) n.children = this.finish(n.children);
				for (const k of ["radio", "_b", "_lbl", "_gapL", "_gapR"]) delete n[k];
				out.push(n);
			}
			return out;
		}
		kids(f, path) {
			const out = [];
			if (f.tag === HOST && isWords(f.props.children)) out.push({ kind: "text", text: String(f.props.children) });
			if (f.tag === HOST && f.props.dangerouslySetInnerHTML) {
				const text = [...f.node.childNodes].map(htmlWords).join("").replace(/\s*\n\s*/g, "\n");
				if (text.trim()) out.push({ kind: "text", text });
			}
			// Two with the same key, or with a key like another's place, are
			// still two.
			const taken = new Set();
			for (const k of f.kids) {
				let at = `${path}.${k.key ?? k.slot}`;
				while (taken.has(at)) at += "+";
				taken.add(at);
				out.push(...this.node(k, at));
			}
			return this.tidy(out, path);
		}
		node(f, path) {
			switch (f.tag) {
				case TEXT:
					return [{ kind: "text", text: f.props }];
				case HOST:
					return this.host(f, path);
				case ACT:
					return f.props.mode === "hidden" ? [] : this.kids(f, path);
				case SUSP:
					return f.state?.suspended ? f.kids.filter((k) => k.key === "wait").flatMap((k) => this.kids(k, path)) : this.kids(f, path);
				case FUNC:
					return f.type.__luna && !f.crashed ? this.luna(f.type.__luna, f, path, f.type.displayName) : this.kids(f, path);
				default:
					return this.kids(f, path);
			}
		}
		// Merge adjacent text, hand label text to the control it names, and
		// fold radio buttons of one group into a select.
		tidy(nodes, path) {
			const merged = [];
			for (const n of nodes) {
				const last = merged.at(-1);
				if (isText(n) && isText(last) && !n.title && !last.title && !n._b && !last._b && !n._lbl && !last._lbl) {
					const gap = (last._gapR || n._gapL) && !/\s$/.test(last.text) && !/^\s/.test(n.text);
					last.text = `${last.text}${gap ? " " : ""}${n.text}`;
					last._gapR = n._gapR;
				} else merged.push(n);
			}
			for (let i = 0; i < merged.length; i++) {
				const c = merged[i];
				if (!c.id || c.title || c.kind === "button") continue;
				const prev = merged[i - 1];
				const next = merged[i + 1];
				const lab = prev?._lbl && !prev._drop ? prev : next?._lbl && !next._drop ? next : null;
				if (lab) {
					c.title = lab.text.replace(/\s+/g, " ").trim();
					lab._drop = true;
				}
			}
			const kept = merged.filter((n) => !n._drop);
			const out = [];
			for (let i = 0; i < kept.length; i++) {
				const n = kept[i];
				if (!n.radio) {
					out.push(n);
					continue;
				}
				const group = [n];
				while (kept[i + 1]?.radio && kept[i + 1].radio.name === n.radio.name) group.push(kept[++i]);
				if (group.length < 2) {
					out.push(n);
					continue;
				}
				const checked = group.find((r) => r.checked);
				// Radios without a `value` of their own are all "on" (the
				// plugin tells them apart by their handlers): their place in
				// the group is the option's value then.
				const values = group.map((r) => r.radio.value);
				const unique = values.every((v, j) => values.findIndex((w) => sameJson(w, v)) === j);
				const valueOf = (r) => (unique ? r.radio.value : group.indexOf(r));
				const id = this.handler(`${group[0].id}.group`, (v) => {
					const pick = group.find((r) => sameJson(valueOf(r), v));
					return pick ? this.handlers.get(pick.id)?.(true) : undefined;
				});
				// The chosen option's description is the select's.
				out.push({ kind: "select", id, desc: checked?.desc, disabled: group.every((r) => r.disabled) || undefined, value: checked ? valueOf(checked) : null, options: group.map((r) => ({ value: valueOf(r), label: r.title || String(r.radio.value) })) });
			}
			return out;
		}
		block(kids) {
			if (isText(kids[0])) kids[0]._b = true;
			if (isText(kids.at(-1))) kids.at(-1)._b = true;
			return kids;
		}
		named(props, node) {
			if (props.id) this.byId.set(props.id, node);
			return [node];
		}

		// ---- plain elements
		// One with `position: fixed` leaves the page for the window: a backdrop
		// (a button that closes) or a card over it (colorama-lyrics' colour
		// picker). It is marked, so the host draws it over the window and not
		// in the list.
		host(f, path) {
			const out = this.flow(f, path);
			if (out.length === 0 || f.props.style?.position !== "fixed") return out;
			if (f.type === "button" && out.length === 1 && out[0].kind === "button") {
				out[0].scrim = true;
				return out;
			}
			return [{ kind: "group", overlay: true, children: out }];
		}
		flow(f, path) {
			const { type: tag, props, node: el } = f;
			if (SKIP.has(tag) || props.hidden || props.style?.display === "none" || props["aria-hidden"] === true || props["aria-hidden"] === "true") return [];
			const aria = props["aria-label"] ?? props.title;
			const title = opt(aria);
			const disabled = props.disabled ? true : undefined;
			const clicks = typeof props.onClick === "function";
			switch (tag) {
				case "a":
					if (props.href && !(clicks && /^(#|javascript:)/i.test(String(props.href)))) return [{ kind: "link", text: this.words(f, path) || String(props.href), href: String(props.href) }];
					return clicks ? this.button(f, path) : this.kids(f, path);
				case "br":
					return [{ kind: "text", text: "\n", _b: true }];
				case "button":
					return this.button(f, path);
				case "input":
					return this.field(f, path, { title, disabled: props.disabled || props.readOnly ? true : undefined });
				case "textarea":
					if (isCapture(props)) return this.capture(f, path, { title, disabled });
					return this.named(props, { ...this.text(el, path, { title, disabled: props.disabled || props.readOnly ? true : undefined }), multiline: true, placeholder: opt(props.placeholder) });
				case "select":
					return this.named(props, this.choice(f, path, { title, disabled }));
				case "label":
					return this.label(f, path);
				case "progress":
				case "meter": {
					const v = num(props.value);
					return v === undefined ? [] : [{ kind: "text", text: `${Math.round((v / (num(props.max) ?? 1)) * 100)}%`, _b: true }];
				}
				case "details":
				case "summary":
					return this.block(this.kids(f, path));
				default:
			}
			if ((props.role === "switch" || props.role === "checkbox") && clicks && props["aria-checked"] !== undefined) {
				const id = this.handler(path, () => press(el));
				return [{ kind: "switch", id, title: opt(this.words(f, path) || aria), disabled, checked: String(props["aria-checked"]) === "true" }];
			}
			if (props.role === "button" && clicks) return this.button(f, path);
			let kids = this.kids(f, path);
			if ((tag === "div" || tag === "span") && clicks && !hasInteractive(kids) && (kids.some(isText) || aria || backgroundOf(props))) return this.button(f, path);
			if (HEADING.test(tag)) {
				const text = kids.filter(isText).map((k) => k.text).join(" ");
				return text ? [{ kind: "text", text, title: true, _b: true }, ...kids.filter((k) => !isText(k))] : kids;
			}
			if (tag === "li") {
				if (isText(kids[0])) kids[0].text = `• ${kids[0].text}`;
				else kids = [{ kind: "text", text: "•" }, ...kids];
			}
			if ((tag === "td" || tag === "th") && isText(kids.at(-1))) kids.at(-1).text += "  ";
			if (BLOCK.has(tag)) return this.block(kids);
			// An inline element's side room is a gap between its words and its
			// neighbours' on the line.
			const [before, after] = sideRoom(props.style);
			if (before && isText(kids[0])) kids[0]._gapL = true;
			if (after && isText(kids.at(-1))) kids.at(-1)._gapR = true;
			return kids;
		}
		words(f, path) {
			return this.kids(f, path).filter(isText).map((k) => k.text).join(" ").replace(/[ \t\n]+/g, " ").trim();
		}
		label(f, path) {
			const { props } = f;
			const kids = this.kids(f, path);
			// A label around one control names that control, as HTML's implicit
			// label does: its first words are the control's title, the rest its
			// description, and none of them go to a control beside the label.
			const controls = kids.filter((k) => k.id && k.kind !== "button" && !k.children);
			const words = kids.filter(isText);
			if (!props.htmlFor && controls.length === 1 && !controls[0].title && words.length) {
				controls[0].title = words[0].text.replace(/\s+/g, " ").trim();
				const rest = words.slice(1).map((k) => k.text.trim()).filter(Boolean);
				if (rest.length && !controls[0].desc) controls[0].desc = rest.join("\n");
				return kids.filter((k) => !isText(k));
			}
			for (const k of words) k._lbl = true;
			if (props.htmlFor) for (const k of words) this.labelFor.push({ id: props.htmlFor, node: k });
			return kids;
		}
		button(f, path) {
			const { props, node: el } = f;
			const kids = this.kids(f, path);
			if (kids.some((k) => !isText(k) && k.id)) return kids; // around real controls: no button of its own
			const text = kids.filter(isText).map((k) => k.text).join(" ").trim();
			// A swatch (colorama-lyrics' colour grid): no words, only a
			// background, which names it.
			const bg = backgroundOf(props);
			const title = props["aria-label"] ?? props.title;
			const waits = props.disabled || props.loading ? true : undefined;
			return [{ kind: "button", id: this.handler(path, () => press(el)), disabled: waits, loading: props.loading ? true : undefined, bg_color: !text && bg ? bg : undefined, label: text || (typeof title === "string" ? title : undefined) || bg || "Run" }];
		}
		// Named by its element, not its place: the user stays in it while
		// what they do there adds rows above it.
		text(el, path, base) {
			el._field ??= `field${++fields}`;
			this.fields.set(el._field, el);
			const id = this.handler(el._field, (v) => {
				if (!el.readOnly) edit(el, v ?? "");
			});
			return { kind: "text", id, ...base, value: el.value, heard: el._heard };
		}
		number(el, path, base, p) {
			const min = num(p.min);
			const max = num(p.max);
			const id = this.handler(path, (v) => {
				const n = Number(v);
				if (isNaN(n) || (min !== undefined && n < min) || (max !== undefined && n > max)) return;
				edit(el, n);
			});
			return { kind: "number", id, ...base, value: num(el.value) ?? min ?? 0, min, max, step: num(p.step) };
		}
		choice(f, path, base) {
			const el = f.node;
			const found = [];
			const walk = (n) => {
				if (n.tag === HOST && n.type === "option") found.push(n);
				else for (const k of n.kids) walk(k);
			};
			walk(f);
			const options = found.map((o) => {
				const label = this.words(o, path);
				const value = o.props.value ?? label;
				return { value, label: label || o.props.label || (value === "" ? "None" : String(value)), disabled: !!o.props.disabled || undefined };
			});
			const multiple = !!f.props.multiple;
			const on = found.map((o) => o.node.selected);
			const id = this.handler(path, (v) => {
				const want = multiple && Array.isArray(v) ? v : [v];
				if (multiple) found.forEach((o, i) => (o.node.selected = want.some((w) => sameJson(w, options[i].value))));
				else {
					const at = options.findIndex((o) => sameJson(o.value, v));
					if (at < 0 || options[at].disabled) return;
					D.setRaw(el, "selectedIndex", at);
				}
				send(el, "input");
				send(el, "change");
			});
			const chosen = options.filter((_, i) => on[i]).map((o) => o.value);
			return { kind: "select", id, ...base, value: multiple ? chosen : (chosen[0] ?? null), options, multiple: multiple || undefined };
		}
		field(f, path, base) {
			const { props, node: el } = f;
			const type = String(props.type ?? "text").toLowerCase();
			switch (type) {
				case "hidden":
				case "image":
					return [];
				case "file": {
					const accept = typeof props.accept === "string" && props.accept.trim() ? props.accept.trim() : undefined;
					const files = [...(el.files ?? [])].map((x) => x.name).join(", ");
					return this.named(props, { kind: "file", id: this.handler(path, () => press(el)), ...base, value: files, accept, multiple: !!props.multiple || undefined });
				}
				case "color":
					return this.named(props, { kind: "color", id: this.handler(path, (v) => edit(el, v ?? "")), ...base, value: el.value || "#000000" });
				case "checkbox":
				case "radio": {
					const id = this.handler(path, (v) => {
						if (type === "radio" ? !el.checked : !!v !== el.checked) press(el);
					});
					const node = { kind: "switch", id, ...base, checked: el.checked };
					if (type === "radio") node.radio = { name: props.name ?? "", value: props.value ?? "on" };
					return this.named(props, node);
				}
				case "number":
				case "range": {
					const node = this.number(el, path, base, props);
					node.slider = type === "range" && node.min !== undefined && node.max !== undefined ? true : undefined;
					return this.named(props, node);
				}
				case "button":
				case "submit":
				case "reset":
					return [{ kind: "button", id: this.handler(path, () => press(el)), disabled: base.disabled, label: String(props.value ?? base.title ?? (type === "submit" ? "Submit" : type === "reset" ? "Reset" : "Run")) }];
				default:
					if (isCapture(props)) return this.capture(f, path, { title: base.title, disabled: props.disabled ? true : undefined });
					return this.named(props, { ...this.text(el, path, base), secure: type === "password" || undefined, placeholder: opt(props.placeholder) });
			}
		}
		// ---- a field that records keys
		capture(f, path, base) {
			const el = f.node;
			return [{ kind: "keys", id: this.handler(path, (k) => this.keys(el, k)), ...base, value: el.value }];
		}
		// Replay a key combination the app recorded as the browser would send
		// it: focus, modifier and key downs, ups, then blur once the plugin's
		// (often debounced) handler has stored it.
		keys(el, k) {
			if (!k || typeof k.key !== "string") return;
			const mods = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
			const key = (type, name, code) => send(el, type, { key: name, code, ...mods });
			send(el, "focus");
			send(el, "focusin");
			const down = [];
			for (const [flag, name, code] of [["ctrlKey", "Control", "ControlLeft"], ["shiftKey", "Shift", "ShiftLeft"], ["altKey", "Alt", "AltLeft"], ["metaKey", "Meta", "MetaLeft"]])
				if (k[flag]) {
					mods[flag] = true;
					down.push([flag, name, code]);
					key("keydown", name, code);
				}
			key("keydown", k.key, String(k.code ?? ""));
			key("keyup", k.key, String(k.code ?? ""));
			for (const [flag, name, code] of down.reverse()) {
				mods[flag] = false;
				key("keyup", name, code);
			}
			L.internalTimeout(() => {
				if (this.dead) return;
				send(el, "blur");
				send(el, "focusout");
				this.invalidate();
			}, 400);
		}

		// ---- `@luna/ui` and MUI components
		// `name`: the component (`LunaNumberSetting`, MUI's `Button`), which
		// the page draws in that component's look.
		luna(kind, f, path, name) {
			const p = f.props;
			const el = f.kids[0]?.tag === HOST ? f.kids[0].node : null;
			const title = textOnly(p.title === undefined ? p.label : p.title);
			const d = p.desc === undefined && p.helperText === undefined ? undefined : textOf([p.desc, createElement("br"), p.helperText]);
			const base = {
				title: title || undefined,
				desc: d?.text || undefined,
				links: d?.links?.length ? d.links : undefined,
				disabled: !!p.disabled || !!p.loading || undefined,
				loading: p.loading ? true : undefined,
				mui: name || undefined,
				variant: typeof p.variant === "string" ? p.variant : undefined,
			};
			const button = (label, fn, at = path) => ({ kind: "button", id: this.handler(at, fn), ...base, label });
			switch (kind) {
				case "none":
				case "item":
				case "snackbar":
					return [];
				case "crashed":
					return [{ kind: "crashed", error: p.error }];
				case "group":
				case "setting": {
					const children = this.kids(f, path);
					if (kind === "setting" && !title && !d) return this.block(children);
					return [{ kind: "group", ...base, children }];
				}
				case "divider":
					return [{ kind: "divider" }];
				case "block":
				case "dialog":
				case "radiogroup":
				case "accordion_summary":
				case "accordion_details":
					return this.block(this.kids(f, path));
				case "subheader": {
					const text = textOnly(p.children);
					return text ? [{ kind: "text", text, title: true, _b: true }] : [];
				}
				case "alert": {
					const severity = typeof p.severity === "string" ? p.severity : "info";
					const kids = this.kids(f, path);
					if (kids.some((k) => !isText(k))) return [{ kind: "group", ...base, severity, children: kids }];
					const text = kids.map((k) => k.text).join("\n").trim();
					return text ? [{ kind: "text", text, severity, _b: true }] : [];
				}
				case "chip": {
					const label = textOnly(p.label ?? p.children);
					const clicks = typeof p.onClick === "function";
					const deletes = typeof p.onDelete === "function";
					const ev = () => eventOn(p, { value: label }, "button");
					if (deletes && !clicks) return [button(label ? `${label} ×` : "Remove", () => p.onDelete(ev()))];
					if (!clicks) return label ? [{ kind: "text", text: label }] : [];
					const out = [button(label || "Select", () => p.onClick(ev()))];
					if (deletes) out.push({ kind: "button", id: this.handler(`${path}.del`, () => p.onDelete(ev())), disabled: base.disabled, label: `Remove ${label || "item"}` });
					return out;
				}
				case "progress": {
					const v = num(p.value);
					return [{ kind: "text", text: v !== undefined ? `${Math.round(v)}%` : typeof p["aria-label"] === "string" ? p["aria-label"] : "Loading...", loading: true, _b: true }];
				}
				case "tabs":
				case "toggle_group": {
					const tabs = kind === "tabs";
					const choices = choicesOf(p.children, tabs ? "tab" : "toggle_button", !tabs && p.disabled);
					if (!choices.length) return this.kids(f, path);
					const multiple = !tabs && !p.exclusive;
					const value = held(f, p.value, multiple ? [] : tabs ? choices[0].value : (choices[0]?.value ?? null));
					const find = (v) => choices.find((c) => sameJson(c.value, v));
					const id = this.handler(path, (v) => {
						let next;
						if (multiple) next = (Array.isArray(v) ? v : [v]).filter((x) => !find(x)?.disabled).map((x) => find(x)?.value ?? x);
						else {
							const c = find(v);
							if (c?.disabled) return undefined;
							next = c ? c.value : v;
						}
						hold(f, next);
						return p.onChange?.(eventOn(p, { value: next }, "button"), next);
					});
					return [{ kind: "select", id, ...base, value, options: choices.map((c) => ({ value: c.value, label: c.label, disabled: c.disabled || undefined })), multiple: multiple || undefined }];
				}
				case "tab": {
					const label = textOnly(p.label ?? p.children) || String(p.value ?? "Tab");
					return typeof p.onClick === "function" ? [button(label, () => p.onClick(eventOn(p, { value: p.value }, "button")))] : [{ kind: "text", text: label }];
				}
				case "toggle_button":
					return [
						button(textOnly(p.children ?? p.label) || String(p.value ?? "Toggle"), () => {
							const e = eventOn(p, { value: p.value }, "button");
							p.onClick?.(e, p.value);
							p.onChange?.(e, p.value);
						}),
					];
				case "accordion": {
					const expanded = !!held(f, p.expanded, !!p.defaultExpanded);
					const summary = flatItems(p.children).filter((c) => kindOf(c) === "accordion_summary").map((c) => textOnly(c.props?.children)).filter(Boolean).join(" ");
					const id = this.handler(path, () => {
						hold(f, !expanded);
						return p.onChange?.(eventOn(p, { expanded: !expanded }, "button"), !expanded);
					});
					const header = { kind: "button", id, disabled: base.disabled, label: `${expanded ? "▾" : "▸"} ${summary || title || "Section"}` };
					return expanded ? [{ kind: "group", children: [header, ...this.kids(f, `${path}.body`)] }] : [header];
				}
				case "autocomplete": {
					const { options, find, labelOf } = completions(p);
					let asked = null;
					if (typeof p.renderInput === "function") {
						try {
							asked = p.renderInput({ id: p.id, disabled: !!p.disabled, fullWidth: true, size: p.size, InputLabelProps: {}, InputProps: {}, inputProps: {} })?.props ?? null;
						} catch {}
					}
					const multiple = !!p.multiple;
					const value = held(f, p.value, p.defaultValue ?? (multiple ? [] : null));
					const id = this.handler(path, (v) => {
						const pick = (x) => {
							const at = find(x);
							return at < 0 ? { value: x } : options[at];
						};
						let next;
						if (multiple && Array.isArray(v)) next = v.map(pick).filter((o) => !o.disabled).map((o) => o.value);
						else {
							const o = pick(v);
							if (o.disabled) return undefined;
							next = o.value;
							const said = o.label ?? labelOf(next);
							p.onInputChange?.(eventOn(p, { value: said }), said, "reset");
						}
						hold(f, next);
						return p.onChange?.(eventOn(p, { value: next }), next, "selectOption");
					});
					return [{ kind: "select", id, ...base, title: base.title ?? (asked?.label !== undefined ? textOnly(asked.label) || undefined : undefined), desc: base.desc ?? (asked?.helperText !== undefined ? textOnly(asked.helperText) || undefined : undefined), value, options, multiple: multiple || undefined }];
				}
				case "switch":
					return [{ kind: "switch", id: this.handler(path, (v) => void (!!v !== el.checked && press(el))), ...base, checked: el.checked }];
				case "radio":
					return [{ kind: "switch", id: this.handler(path, () => void (el.checked || press(el))), ...base, checked: el.checked, radio: { name: el.name, value: p.value ?? "on" } }];
				case "formlabel": {
					const label = textOnly(p.label);
					const kids = this.kids(f, path);
					const c = kids.find((k) => k.id && !k.title);
					if (c && label) c.title = label;
					else if (label) kids.push({ kind: "text", text: label });
					return kids;
				}
				case "number":
					return [this.number(el, path, { ...base, title: base.title ?? opt(p.placeholder) }, { ...inner(p), ...p })];
				case "slider": {
					base.title ??= opt(p["aria-label"]);
					const min = num(p.min) ?? 0;
					const max = num(p.max) ?? 100;
					const step = num(p.step) ?? 1;
					const range = p.value ?? p.defaultValue;
					if (!Array.isArray(range)) {
						const id = this.handler(path, (v) => {
							const n = Number(v);
							if (isNaN(n)) return;
							edit(el, n);
							p.onChangeCommitted?.(eventOn(p, { value: n }), n);
						});
						return [{ kind: "number", id, ...base, value: num(el.value) ?? min, min, max, step, slider: true }];
					}
					const now = held(f, Array.isArray(p.value) ? p.value : undefined, range);
					const values = [num(now?.[0]) ?? min, num(now?.[1]) ?? max].sort((a, b) => a - b);
					const id = this.handler(path, (v) => {
						const next = Array.isArray(v) && v.length >= 2 ? v.slice(0, 2).map(Number).sort((a, b) => a - b) : null;
						if (!next || next.some(isNaN)) return;
						hold(f, next);
						const e = eventOn(p, { value: next });
						p.onChange?.(e, next, 0);
						p.onChangeCommitted?.(e, next);
					});
					return [{ kind: "range", id, ...base, values, min, max, step }];
				}
				case "text":
				case "secure": {
					if (p.select) return this.luna("select", f, path, name);
					if (isCapture(p)) return this.capture(f.kids[0], path, base);
					const type = String(p.type ?? "text").toLowerCase();
					if (type === "number") return [this.number(el, path, { ...base, title: base.title ?? opt(p.placeholder) }, { ...inner(p), ...p })];
					if (type === "color") return [{ kind: "color", id: this.handler(path, (v) => edit(el, v ?? "")), ...base, value: el.value || "#000000" }];
					return [{ ...this.text(el, path, { ...base, disabled: base.disabled || isReadOnly(p) || undefined }), secure: kind === "secure" || type === "password" || undefined, multiline: el.localName === "textarea" || undefined, placeholder: opt(p.placeholder) }];
				}
				case "select": {
					const { options, items } = optionsOf(p.children);
					const multiple = !!p.multiple;
					const value = held(f, p.value, p.defaultValue ?? (multiple ? [] : null));
					const at = (v) => options.findIndex((o) => sameJson(o.value, v));
					const id = this.handler(path, (v) => {
						const type = multiple ? "select-multiple" : "select-one";
						if (multiple && Array.isArray(v)) {
							const next = v.filter((x) => !options[at(x)]?.disabled).map((x) => options[at(x)]?.value ?? x);
							hold(f, next);
							return p.onChange?.(eventOn(p, { value: next, type }));
						}
						const i = at(v);
						// A disabled item is never picked (MUI's and the browser's menus skip it).
						if (options[i]?.disabled) return undefined;
						const next = i >= 0 ? options[i].value : v;
						hold(f, next);
						return p.onChange?.(eventOn(p, { value: next, type }), items[i]);
					});
					return [{ kind: "select", id, ...base, value, options, multiple: multiple || undefined, displayEmpty: !!p.displayEmpty || undefined }];
				}
				case "button": {
					if (el === null) return [{ kind: "link", text: textOnly(p.children) || title || String(p.href), href: String(p.href) }];
					const text = this.words(f.kids[0], path);
					const bg = backgroundOf(p);
					return [{ ...button(text || title || (typeof p.tooltip === "string" ? p.tooltip : undefined) || p["aria-label"] || p.defaultLabel || bg || "Run", () => press(el)), bg_color: !text && bg ? bg : undefined }];
				}
				case "link":
					return [{ kind: "link", text: textOnly(p.children) || String(p.href ?? ""), href: String(p.href ?? "") }];
				case "title":
					return [{ kind: "text", text: title ?? "", title: true, desc: d?.text || undefined }];
				case "typo": {
					const v = String(p.variant ?? "body1");
					const kids = this.kids(f, path);
					if (/^h[1-6]$/.test(v) || v === "subtitle1") for (const k of kids) if (isText(k)) k.title = true;
					return this.block(kids);
				}
				case "author": {
					const who = typeof p.author === "string" ? p.author : p.author?.name;
					return who ? [{ kind: "text", text: `${p.prefix ?? "by "}${who}` }] : [];
				}
				default:
					return this.kids(f, path);
			}
		}
	}
	const Crashed = () => null;
	Crashed.__luna = "crashed";
	L.SettingsRoot = SettingsRoot;
})();
