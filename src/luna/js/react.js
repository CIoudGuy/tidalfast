// A tiny React for plugin settings. Plugins export `Settings`, a React
// component built from @luna/ui setting components. There is no DOM here:
// the tree is rendered (hooks and effects included) into a plain JSON tree of
// setting nodes that Rust turns into `SettingsNode`s for the native Plugins
// page. Input from that page calls the component's own callbacks, then the
// tree is rendered again.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;

	const ELEMENT = Symbol.for("react.element");
	const TRANSITIONAL = Symbol.for("react.transitional.element");
	const PORTAL = Symbol.for("react.portal");
	const FRAGMENT = Symbol.for("react.fragment");
	const MEMO = Symbol.for("react.memo");
	const FORWARD = Symbol.for("react.forward_ref");
	const PROVIDER = Symbol.for("react.provider");
	const CONTEXT = Symbol.for("react.context");
	const STRICT = Symbol.for("react.strict_mode");
	const SUSPENSE = Symbol.for("react.suspense");
	const PROFILER = Symbol.for("react.profiler");
	const LAZY = Symbol.for("react.lazy");
	const ACTIVITY = Symbol.for("react.activity");
	const MEMO_SENTINEL = Symbol.for("react.memo_cache_sentinel");

	const mkElement = (type, key, ref, props) => ({ $$typeof: ELEMENT, type, key: key == null ? null : String(key), ref: ref ?? null, props });
	const withDefaults = (type, props) => {
		if (!type || !type.defaultProps) return props;
		const out = { ...props };
		for (const k of Object.keys(type.defaultProps)) if (out[k] === undefined) out[k] = type.defaultProps[k];
		return out;
	};
	// React's (type, config, children): further arguments are more children.
	function createElement(type, config, children) {
		children = Array.prototype.slice.call(arguments, 2);
		const props = {};
		let key = null;
		let ref = null;
		if (config != null) {
			for (const k of Object.keys(config)) {
				if (k === "key") key = config.key;
				else if (k === "ref") ref = config.ref;
				else props[k] = config[k];
			}
		}
		if (children.length === 1) props.children = children[0];
		else if (children.length > 1) props.children = children;
		if (type && type.defaultProps) for (const k of Object.keys(type.defaultProps)) if (props[k] === undefined) props[k] = type.defaultProps[k];
		return mkElement(type, key, ref, props);
	}
	const jsx = (type, config, maybeKey) => {
		const props = {};
		let ref = null;
		let key = maybeKey ?? null;
		if (config != null)
			for (const k of Object.keys(config)) {
				if (k === "key") key = config.key;
				else if (k === "ref") ref = config.ref;
				else props[k] = config[k];
			}
		if (type && type.defaultProps) for (const k of Object.keys(type.defaultProps)) if (props[k] === undefined) props[k] = type.defaultProps[k];
		return mkElement(type, key, ref, props);
	};
	const isValidElement = (o) => typeof o === "object" && o !== null && (o.$$typeof === ELEMENT || o.$$typeof === TRANSITIONAL);
	const cloneElement = function (el, config, children) {
		children = Array.prototype.slice.call(arguments, 2);
		const props = { ...el.props };
		let key = el.key;
		let ref = el.ref;
		if (config) for (const k of Object.keys(config)) k === "key" ? (key = config.key) : k === "ref" ? (ref = config.ref) : (props[k] = config[k]);
		if (children.length === 1) props.children = children[0];
		else if (children.length > 1) props.children = children;
		return mkElement(el.type, key, ref, props);
	};
	const flat = (children) => {
		const out = [];
		const walk = (c) => {
			if (Array.isArray(c)) c.forEach(walk);
			else if (c !== undefined && c !== null && typeof c !== "boolean") out.push(c);
		};
		walk(children);
		return out;
	};
	const Children = {
		map: (c, fn, t) => flat(c).map((x, i) => fn.call(t, x, i)),
		forEach: (c, fn, t) => flat(c).forEach((x, i) => fn.call(t, x, i)),
		count: (c) => flat(c).length,
		toArray: (c) => flat(c),
		only: (c) => {
			const f = flat(c);
			if (f.length !== 1) throw new Error("React.Children.only expected to receive a single React element child.");
			return f[0];
		},
	};
	class Component {
		constructor(props, context, updater) {
			this.props = props;
			this.context = context;
			this.refs = {};
			this.updater = updater;
			this.state = {};
		}
		setState(partial, cb) {
			const next = typeof partial === "function" ? partial(this.state, this.props) : partial;
			this.state = { ...this.state, ...next };
			this.__root?.invalidate();
			cb?.();
		}
		forceUpdate(callback) {
			this.__root?.invalidate();
			callback?.();
		}
	}
	Component.prototype.isReactComponent = {};
	class PureComponent extends Component {
		constructor(props, context, updater) {
			super(props, context, updater);
		}
	}
	PureComponent.prototype.isPureReactComponent = true;
	const memo = (type, compare) => ({ $$typeof: MEMO, type, compare: compare === undefined ? null : compare });
	// A memo's element renders its inner component with the inner one's defaults.
	const unmemo = (node, props) => mkElement(node.type.type, node.key, node.ref, withDefaults(node.type.type, props));
	const forwardRef = (render) => ({ $$typeof: FORWARD, render });
	const createContext = (defaultValue) => {
		const ctx = { $$typeof: CONTEXT, _currentValue: defaultValue, _default: defaultValue };
		ctx.Provider = { $$typeof: PROVIDER, _context: ctx };
		ctx.Consumer = { $$typeof: CONTEXT, _consumer: ctx };
		return ctx;
	};
	const lazy = (load) => ({ $$typeof: LAZY, load });
	const createRef = () => ({ current: null });

	// ---------------------------------------------------------------- hooks
	let frame = null; // { root, path, hooks, index }
	const hookSlot = (init) => {
		if (frame === null) throw new Error("Hooks can only be called inside the body of a function component (Luna settings shim)");
		const i = frame.index++;
		if (frame.hooks.length <= i) frame.hooks.push(init());
		return frame.hooks[i];
	};
	const depsChanged = (a, b) => a === undefined || b === undefined || a.length !== b.length || a.some((x, i) => !Object.is(x, b[i]));
	const useReducer = (reducer, initArg, init) => {
		const root = frame.root;
		const slot = hookSlot(() => {
			const s = { value: init ? init(initArg) : initArg };
			s.dispatch = (action) => {
				const next = reducer(s.value, action);
				if (!Object.is(next, s.value)) {
					s.value = next;
					root.invalidate();
				}
			};
			return s;
		});
		return [slot.value, slot.dispatch];
	};
	const useState = (initial) => useReducer((s, a) => (typeof a === "function" ? a(s) : a), initial, (x) => (typeof x === "function" ? x() : x));
	const useEffect = (fn, deps) => {
		const root = frame.root;
		const slot = hookSlot(() => ({ deps: undefined, cleanup: undefined, effect: true }));
		if (slot.first === undefined || depsChanged(slot.deps, deps)) {
			slot.first = false;
			slot.deps = deps;
			root.pendingEffects.push(() => {
				if (typeof slot.cleanup === "function") slot.cleanup();
				const c = fn();
				slot.cleanup = typeof c === "function" ? c : undefined;
			});
		}
	};
	const useMemo = (fn, deps) => {
		const slot = hookSlot(() => ({ deps: undefined, value: undefined, init: false }));
		if (!slot.init || depsChanged(slot.deps, deps)) {
			slot.value = fn();
			slot.deps = deps;
			slot.init = true;
		}
		return slot.value;
	};
	const useCallback = (fn, deps) => useMemo(() => fn, deps);
	const useRef = (v) => hookSlot(() => ({ current: v }));
	const useContext = (ctx) => (ctx?._consumer ?? ctx)?._currentValue;
	let idSeq = 0;
	const useId = () => hookSlot(() => ({ id: `:l${idSeq++}:` })).id;
	const useSyncExternalStore = (subscribe, getSnapshot, getServerSnapshot) => {
		const root = frame.root;
		const slot = hookSlot(() => ({ unsub: undefined }));
		if (slot.unsub === undefined) {
			try {
				slot.unsub = subscribe(() => root.invalidate()) ?? (() => {});
			} catch {
				slot.unsub = () => {};
			}
			slot.effect = true;
			slot.cleanup = () => slot.unsub?.();
		}
		return getSnapshot();
	};
	const useTransition = () => [false, (fn) => fn()];
	const useDeferredValue = (value, initialValue) => value;
	// The ref gets what `create` returns once the component is drawn (a
	// callback ref is called with it), and null when it goes.
	const useImperativeHandle = (ref, create, deps) =>
		useEffect(
			() => {
				if (ref === null || ref === undefined) return;
				const handle = create();
				if (typeof ref === "function") {
					ref(handle);
					return () => ref(null);
				}
				ref.current = handle;
				return () => (ref.current = null);
			},
			deps === undefined || deps === null ? undefined : [...deps, ref],
		);
	const useDebugValue = () => {};
	// The value shown until the passed-through value changes; `add` shows
	// `reducer(shown, action)` (or the action itself) at once.
	const useOptimistic = (passthrough, reducer) => {
		const root = frame.root;
		const slot = hookSlot(() => ({ base: passthrough, shown: passthrough }));
		if (!Object.is(slot.base, passthrough)) slot.base = slot.shown = passthrough;
		slot.add ??= (action) => {
			slot.shown = typeof reducer === "function" ? reducer(slot.shown, action) : action;
			root.invalidate();
		};
		return [slot.shown, slot.add];
	};
	// [state, dispatch, isPending]: dispatch(payload) runs
	// action(previousState, payload), awaited in order, and keeps its result.
	const useActionState = (action, initialState, permalink) => {
		const root = frame.root;
		const slot = hookSlot(() => ({ state: initialState, pending: 0, chain: Promise.resolve() }));
		slot.action = action;
		slot.dispatch ??= (payload) => {
			slot.pending++;
			root.invalidate();
			slot.chain = slot.chain
				.then(() => slot.action(slot.state, payload))
				.then(
					(next) => {
						slot.state = next;
					},
					(err) => L.reportError?.(err),
				)
				.finally(() => {
					slot.pending--;
					root.invalidate();
				});
		};
		return [slot.state, slot.dispatch, slot.pending > 0];
	};
	// React Compiler's memo cache: one array per component, kept across
	// renders, its slots empty (the sentinel) at first.
	const useMemoCache = (size) => hookSlot(() => new Array(size).fill(MEMO_SENTINEL));
	// Outside server components React's `cache` memoises nothing.
	const cache = (fn) =>
		function () {
			return fn.apply(this, arguments);
		};
	const useEffectEvent = (fn) => fn;
	const use = (v) => (v && v.$$typeof === CONTEXT ? useContext(v) : v);

	// ---------------------------------------------------------------- renderer
	// Luna UI components carry `__luna` (their node kind). See ui.js.
	const TEXT_BLOCK = new Set(["p", "div", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "blockquote", "pre", "header", "footer"]);
	const textOf = (node) => {
		const parts = [];
		const links = [];
		const pushNl = () => {
			if (parts.length && !parts[parts.length - 1].endsWith("\n")) parts.push("\n");
		};
		const walk = (n) => {
			if (n === null || n === undefined || typeof n === "boolean") return;
			if (typeof n === "string" || typeof n === "number") return void parts.push(String(n));
			if (Array.isArray(n)) return void n.forEach(walk);
			if (!isValidElement(n)) return;
			const t = n.type;
			if (t === "br") return void parts.push("\n");
			if (t === "li") {
				pushNl();
				parts.push("• ");
				walk(n.props?.children);
				pushNl();
				return;
			}
			const isBlock = typeof t === "string" && TEXT_BLOCK.has(t);
			if (isBlock) pushNl();
			const href = n.props?.href;
			if (href) links.push({ text: textOnly(n.props.children), href: String(href) });
			if (t?.__luna === "title" || t?.type?.__luna === "title") {
				if (n.props?.title !== undefined) walk(n.props.title);
				if (n.props?.desc !== undefined) {
					pushNl();
					walk(n.props.desc);
				}
				if (n.props?.children !== undefined) {
					pushNl();
					walk(n.props.children);
				}
				return;
			}
			if (typeof t === "function" && !t.__luna && !(t.prototype && t.prototype.isReactComponent)) {
				try {
					return void walk(t(n.props ?? {}));
				} catch {
					return;
				}
			}
			if (t && t.$$typeof === MEMO && typeof t.type === "function" && !t.type.__luna) {
				try {
					return void walk(t.type(n.props ?? {}));
				} catch {
					return;
				}
			}
			walk(n.props?.children ?? (t?.__luna === "link" ? n.props?.href : undefined));
			if (isBlock) pushNl();
		};
		walk(node);
		return {
			text: parts.join("").replace(/[ \t]+/g, " ").replace(/ *\n */g, "\n").replace(/\n{3,}/g, "\n\n").trim(),
			links,
		};
	};
	L.textOf = textOf;
	const textOnly = (n) => textOf(n).text;
	const opt = (v) => (v === undefined || v === null ? undefined : v);
	const num = (v) => (v === undefined || v === null || v === "" || isNaN(Number(v)) ? undefined : Number(v));

	// ---- settings from plain elements -------------------------------------
	// Plugins build their Settings from @luna/ui components, from MUI that
	// they bundle, or from plain `<input>`/`<button>`/`<select>` elements.
	// Whatever draws, these tags are what ends up in the tree, so they map to
	// native controls; anything unknown degrades to its children's text.
	const BLOCK = new Set(["div", "p", "section", "article", "header", "footer", "main", "nav", "aside", "form", "fieldset", "ul", "ol", "li", "h1", "h2", "h3", "h4", "h5", "h6", "table", "tr", "thead", "tbody", "dl", "dt", "dd", "pre", "blockquote", "details", "summary", "legend", "figure", "figcaption", "address"]);
	const SKIP = new Set(["svg", "style", "script", "canvas", "img", "picture", "video", "audio", "iframe", "noscript", "template", "link", "meta", "head", "hr", "option", "optgroup", "datalist", "map", "object", "embed", "dialog"]);
	const HEADING = /^h[1-6]$/;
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
	const TEXTUAL = new Set(["", "text", "search", "email", "url", "tel", "password", "date", "time", "datetime-local", "month", "week", "color"]);
	const mkEvent = (target, extra) => {
		const ev = {
			type: "change",
			target,
			currentTarget: target,
			nativeEvent: { defaultPrevented: false },
			defaultPrevented: false,
			bubbles: true,
			isTrusted: true,
			preventDefault() {
				this.defaultPrevented = true;
			},
			stopPropagation() {},
			persist() {},
			isDefaultPrevented() {
				return this.defaultPrevented;
			},
			isPropagationStopped() {
				return false;
			},
			...extra,
		};
		return ev;
	};
	// `flat` that also looks through fragments, so select items wrapped in
	// one still count.
	const flatItems = (children) => {
		const out = [];
		const walk = (c) => {
			if (Array.isArray(c)) c.forEach(walk);
			else if (isValidElement(c) && (c.type === FRAGMENT || c.type === STRICT)) walk(c.props.children);
			else if (c !== undefined && c !== null && typeof c !== "boolean") out.push(c);
		};
		walk(children);
		return out;
	};
	const optionOf = (it) => {
		const ip = it.props ?? {};
		if (it.type === "optgroup") return null;
		const value = ip.value === undefined && typeof it.type === "string" ? textOnly(ip.children) : ip.value;
		if (value === undefined) return null;
		return { value, label: textOnly(ip.children) || (value === "" ? "None" : String(value)), disabled: !!ip.disabled || undefined };
	};
	const optionsOf = (children) => {
		const options = [];
		const items = [];
		const walk = (list) => {
			for (const it of flatItems(list)) {
				if (!isValidElement(it)) continue;
				if (it.type === "optgroup") {
					walk(it.props.children);
					continue;
				}
				const o = optionOf(it);
				if (o) {
					options.push(o);
					items.push(it);
				}
			}
		};
		walk(children);
		return { options, items };
	};
	const sameJson = (a, b) => JSON.stringify(a) === JSON.stringify(b);

	const isText = (n) => n?.kind === "text" && !n.id;
	const hasInteractive = (nodes) => {
		for (const n of nodes) {
			if (!n || typeof n !== "object") continue;
			if (n.id || n.kind === "link") return true;
			if (Array.isArray(n.children) && hasInteractive(n.children)) return true;
		}
		return false;
	};
	const extractBgColor = (props) => {
		const st = props?.style && typeof props.style === "object" ? props.style : null;
		const sx = props?.sx && typeof props.sx === "object" ? props.sx : null;
		const raw = st?.backgroundColor ?? st?.background ?? sx?.backgroundColor ?? sx?.background ?? sx?.bgcolor;
		if (typeof raw !== "string") return undefined;
		const trimmed = raw.trim();
		if (!trimmed || /^(?:transparent|none|inherit|initial|unset)$/i.test(trimmed)) return undefined;
		return trimmed;
	};
	const bindRef = (ref, value) => {
		if (typeof ref === "function") {
			try {
				ref(value);
			} catch {}
		} else if (ref && typeof ref === "object") {
			ref.current = value;
		}
	};
	const lunaKindOf = (el) => {
		if (!isValidElement(el)) return undefined;
		const t = el.type;
		if (t?.__luna) return t.__luna;
		if (t?.$$typeof === MEMO && t.type?.__luna) return t.type.__luna;
		return undefined;
	};
	class Root {
		constructor(name, Comp) {
			this.name = name;
			this.Comp = Comp;
			this.hooks = new Map();
			this.instances = new Map();
			this.handlers = new Map();
			this.local = new Map();
			this.snackbarSeen = new Map();
			this.pendingEffects = [];
			this.radioGroup = null;
			this.scheduled = false;
			this.rendering = false;
			this.dirty = false;
			this.onTree = null;
			this.dead = false;
		}
		invalidate() {
			if (this.dead) return;
			if (this.rendering) {
				this.dirty = true;
				return;
			}
			if (this.scheduled) return;
			this.scheduled = true;
			L.internalTimeout(() => {
				this.scheduled = false;
				if (!this.dead) this.render();
			}, 0);
		}
		render() {
			let tree;
			for (let pass = 0; pass < 20; pass++) {
				this.dirty = false;
				this.rendering = true;
				this.handlers = new Map();
				this.capProps = new Map();
				this.seen = new Set();
				this.byId = new Map();
				this.labelFor = [];
				try {
					tree = this.renderNode(createElement(this.Comp, {}), "r");
				} finally {
					this.rendering = false;
				}
				if (!this.dirty) break;
			}
			for (const [path, hooks] of this.hooks)
				if (!this.seen.has(path)) {
					for (const h of hooks) if (typeof h?.cleanup === "function") h.cleanup();
					this.hooks.delete(path);
				}
			for (const [path, inst] of this.instances)
				if (!this.seen.has(path)) {
					try {
						inst.componentWillUnmount?.();
					} catch {}
					this.instances.delete(path);
				}
			for (const lf of this.labelFor) {
				const c = this.byId.get(lf.id);
				if (c && !c.title) {
					c.title = lf.node.text;
					lf.node._drop = true;
				}
			}
			const effects = this.pendingEffects;
			this.pendingEffects = [];
			for (const e of effects) {
				try {
					e();
				} catch (err) {
					L.reportError(err);
				}
			}
			const out = { kind: "group", children: this.finish(tree) };
			this.onTree?.(out);
			return out;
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
				delete n.radio;
				delete n._b;
				delete n._lbl;
				delete n._gapL;
				delete n._gapR;
				out.push(n);
			}
			return out;
		}
		unmount() {
			this.dead = true;
			for (const hooks of this.hooks.values()) for (const h of hooks) if (typeof h?.cleanup === "function") {
				try {
					h.cleanup();
				} catch {}
			}
			this.hooks.clear();
			for (const inst of this.instances.values()) {
				try {
					inst.componentWillUnmount?.();
				} catch {}
			}
			this.instances.clear();
		}
		handler(path, fn) {
			if (typeof fn === "function") this.handlers.set(path, fn);
			return path;
		}
		input(id, value) {
			if (id === "__retry") return;
			const fn = this.handlers.get(id);
			if (fn === undefined) throw new Error(`No setting with id ${id}`);
			return fn(value);
		}
		// A value the plugin controls (`prop` defined) or, like an
		// uncontrolled React input, one the user's last input decides.
		ctl(path, prop, initial) {
			if (prop !== undefined) return prop;
			if (!this.local.has(path)) this.local.set(path, initial);
			return this.local.get(path);
		}
		callComponent(fn, props, path, ref) {
			this.seen.add(path);
			const prev = frame;
			frame = { root: this, path, hooks: this.hooks.get(path) ?? [], index: 0 };
			this.hooks.set(path, frame.hooks);
			try {
				return ref === undefined ? fn(props) : fn(props, ref);
			} finally {
				frame = prev;
			}
		}
		// One component that throws must not blank the panel: show what it
		// was given as children, or a note.
		guard(type, props, path, fn) {
			try {
				return fn();
			} catch (err) {
				if (this.inBoundary) throw err;
				try {
					L.reportError(err);
				} catch {}
				const name = type?.displayName ?? type?.name ?? "component";
				// The plugin's Settings itself threw: Luna's error boundary
				// shows "Settings crashed" with a Retry button.
				if (path === "r") return [{ kind: "crashed", error: String(err?.message ?? err) }];
				let kids = [];
				try {
					kids = this.renderChildren(props?.children, `${path}.err`);
				} catch {}
				if (kids.length) return kids;
				return [{ kind: "text", text: `(${name} could not be drawn: ${err?.message ?? err})` }];
			}
		}
		renderChildren(children, path) {
			const out = [];
			const list = Array.isArray(children) ? children : [children];
			list.forEach((c, i) => out.push(...this.renderNode(c, `${path}.${c?.key ?? i}`)));
			return this.tidy(out, path);
		}
		// Merge adjacent text, hand label text to the control it names,
		// and fold radio buttons of one group into a select.
		tidy(nodes, path) {
			const merged = [];
			for (const n of nodes) {
				const last = merged.at(-1);
				if (isText(n) && isText(last) && !n.title && !last.title && !n._b && !last._b && !n._lbl && !last._lbl) {
					const gap = (last._gapR || n._gapL) && !/\s$/.test(last.text) && !/^\s/.test(n.text);
					last.text = `${last.text}${gap ? " " : ""}${n.text}`;
					last._gapR = n._gapR;
				}
				else merged.push(n);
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
			merged.length = 0;
			merged.push(...kept);
			const out = [];
			for (let i = 0; i < merged.length; i++) {
				const n = merged[i];
				if (!n.radio) {
					out.push(n);
					continue;
				}
				const group = [n];
				while (merged[i + 1]?.radio && merged[i + 1].radio.name === n.radio.name) group.push(merged[++i]);
				if (group.length < 2) {
					out.push(n);
					continue;
				}
				const checked = group.find((g) => g.checked);
				// Radios without a `value` of their own are all "on" (the
				// plugin tells them apart by their handlers): their place
				// in the group is the option's value then.
				const values = group.map((g) => g.radio.value);
				const unique = values.every((v, j) => values.findIndex((w) => sameJson(w, v)) === j);
				const valueOf = (g) => (unique ? g.radio.value : group.indexOf(g));
				const id = this.handler(`${group[0].id}.group`, (v) => {
					const pick = group.find((g) => sameJson(valueOf(g), v));
					return pick ? this.handlers.get(pick.id)?.(true) : undefined;
				});
				// The chosen option's description is the select's.
				out.push({ kind: "select", id, desc: checked?.desc, disabled: group.every((g) => g.disabled) || undefined, value: checked ? valueOf(checked) : null, options: group.map((g) => ({ value: valueOf(g), label: g.title || String(g.radio.value) })) });
			}
			return out;
		}
		block(kids) {
			if (isText(kids[0])) kids[0]._b = true;
			if (isText(kids.at(-1))) kids.at(-1)._b = true;
			return kids;
		}
		renderNode(node, path) {
			if (node === null || node === undefined || typeof node === "boolean") return [];
			if (typeof node === "string" || typeof node === "number") return [{ kind: "text", text: String(node) }];
			if (Array.isArray(node)) return this.renderChildren(node, path);
			if (typeof node?.then === "function") return [];
			if (node && typeof node === "object" && node.$$typeof === PORTAL) return this.renderChildren(node.children, `${path}.p`);
			if (!isValidElement(node)) return [];
			const { type, props } = node;
			if (type === FRAGMENT || type === STRICT || type === SUSPENSE || type === PROFILER) return this.renderChildren(props.children, path);
			// <Activity mode="hidden"> draws nothing of its children.
			if (type === ACTIVITY) return props.mode === "hidden" ? [] : this.renderChildren(props.children, path);
			if (typeof type === "string") return this.renderHost(type, props ?? {}, path, node.ref);
			if (type && type.__luna) return this.guard(type, props, path, () => this.renderLuna(type.__luna, props ?? {}, path, type.displayName));
			if (type && type.$$typeof === PROVIDER) {
				const ctx = type._context;
				const prev = ctx._currentValue;
				ctx._currentValue = props.value;
				try {
					return this.renderChildren(props.children, path);
				} finally {
					ctx._currentValue = prev;
				}
			}
			if (type && type.$$typeof === CONTEXT && type._consumer) return this.renderNode(props.children?.(type._consumer._currentValue), `${path}.c`);
			if (type && type.$$typeof === MEMO) return this.renderNode(unmemo(node, props), path);
			if (type && type.$$typeof === FORWARD) return this.guard(type, props, path, () => this.renderNode(this.callComponent(type.render, props, path, node.ref), `${path}.0`));
			if (type && type.$$typeof === LAZY) {
				if (type._resolved) return this.renderNode(mkElement(type._resolved, node.key, node.ref, props), path);
				if (!type._loading) {
					type._loading = true;
					Promise.resolve()
						.then(() => type.load?.() ?? type._payload?._result)
						.then(
							(m) => {
								type._resolved = m?.default ?? m ?? (() => null);
								this.invalidate();
							},
							() => (type._resolved = () => null),
						);
				}
				return [];
			}
			if (typeof type === "function") {
				if (type.prototype && type.prototype.isReactComponent) {
					return this.guard(type, props, path, () => {
						this.seen.add(path);
						let inst = this.instances.get(path);
						if (!inst) {
							inst = new type(props);
							inst.__root = this;
							this.instances.set(path, inst);
							inst.componentDidMount && this.pendingEffects.push(() => inst.componentDidMount());
						}
						const prevProps = inst.props;
						inst.props = props;
						if (typeof type.getDerivedStateFromProps === "function") inst.state = { ...inst.state, ...(type.getDerivedStateFromProps(props, inst.state) ?? {}) };
						if (prevProps !== props && inst.componentDidUpdate) this.pendingEffects.push(() => inst.componentDidUpdate(prevProps, inst.state));
						const isBoundary = typeof type.getDerivedStateFromError === "function" || typeof inst.componentDidCatch === "function";
						if (!isBoundary) return this.renderNode(inst.render(), `${path}.0`);
						const prevBoundary = this.inBoundary;
						this.inBoundary = true;
						try {
							return this.renderNode(inst.render(), `${path}.0`);
						} catch (err) {
							if (typeof type.getDerivedStateFromError === "function") {
								const patch = type.getDerivedStateFromError(err);
								if (patch && typeof patch === "object") inst.state = { ...(inst.state ?? {}), ...patch };
							}
							if (typeof inst.componentDidCatch === "function") {
								this.pendingEffects.push(() => inst.componentDidCatch(err, { componentStack: "" }));
							}
							this.inBoundary = prevBoundary;
							return this.renderNode(inst.render(), `${path}.0`);
						} finally {
							this.inBoundary = prevBoundary;
						}
					});
				}
				return this.guard(type, props, path, () => this.renderNode(this.callComponent(type, props, path), `${path}.0`));
			}
			// Anything else (a foreign wrapper object, a render-object): use
			// its render/type, or fall back to the children it was given.
			if (type && typeof type.render === "function") return this.guard(type, props, path, () => this.renderNode(this.callComponent(type.render, props, path, node.ref), `${path}.0`));
			if (type && type.type) return this.renderNode(unmemo(node, props), path);
			return this.renderChildren(props?.children, path);
		}
		// ---- plain elements
		// An element with `position: fixed` leaves the page for the window: a
		// backdrop (a button that closes) or a card over it (colorama-lyrics'
		// colour picker). It is marked, so the host draws it over the window
		// and not in the list.
		renderHost(tag, props, path, ref) {
			const out = this.renderHostFlow(tag, props, path, ref);
			if (out.length === 0 || props.style?.position !== "fixed") return out;
			if (tag === "button" && out.length === 1 && out[0].kind === "button") {
				out[0].scrim = true;
				return out;
			}
			return [{ kind: "group", overlay: true, children: out }];
		}
		makeFilePicker(props, path) {
			const accept = typeof props.accept === "string" && props.accept.trim() ? props.accept.trim() : undefined;
			const multiple = !!props.multiple || undefined;
			return () => {
				if (typeof L.fileDialog !== "function") return;
				const exts = [];
				const push = (...xs) => {
					for (const x of xs) if (!exts.includes(x)) exts.push(x);
				};
				if (accept) {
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
				}
				const filters = exts.length ? [{ name: "Accepted files", extensions: exts }] : [];
				const properties = multiple ? ["openFile", "multiSelections"] : ["openFile"];
				L.fileDialog("open", { filters, properties, __readFiles: true })
					.then((res) => {
						if (!res || res.canceled || !Array.isArray(res.files) || res.files.length === 0) return;
						const picked = res.files.map((f) => new g.File([L.b64dec(f.data)], f.name, { type: f.type, lastModified: f.lastModified }));
						const names = picked.map((f) => f.name).join(", ");
						this.local.set(path, names);
						const ev = mkEvent({ value: `C:\\fakepath\\${picked[0].name}`, files: picked, name: props.name, id: props.id, type: "file" });
						props.onChange?.(ev);
						props.onInput?.(ev);
						if (!this.dead) this.invalidate();
					})
					.catch((err) => L.reportError?.(err));
			};
		}
		renderHostFlow(tag, props, path, ref) {
			if (tag === "input" && String(props.type ?? "").toLowerCase() === "file" && ref) {
				const openPicker = this.makeFilePicker(props, path);
				bindRef(ref, { type: "file", value: String(this.local.get(path) ?? ""), files: [], click: openPicker, focus() {}, blur() {} });
			}
			if (SKIP.has(tag) || props.hidden === true || props.style?.display === "none" || props["aria-hidden"] === true || props["aria-hidden"] === "true") return [];
			const disabled = props.disabled ? true : undefined;
			const aria = props["aria-label"] ?? props.title;
			switch (tag) {
				case "a": {
					if (props.href) return [{ kind: "link", text: textOnly(props.children) || String(props.href), href: String(props.href) }];
					if (typeof props.onClick === "function") return this.buttonNode(props, path);
					return this.renderChildren(props.children, path);
				}
				case "br":
					return [{ kind: "text", text: "\n", _b: true }];
				case "button":
					return this.buttonNode(props, path);
				case "input":
					return this.inputNode(props, path);
				case "textarea":
					return this.textNode(props, path, { multiline: true });
				case "select": {
					const { options, items } = optionsOf(props.children);
					const multiple = !!props.multiple;
					const value = this.ctl(path, props.value, props.defaultValue ?? (multiple ? [] : (options[0]?.value ?? null)));
					const id = this.handler(path, (v) => {
						if (multiple && Array.isArray(v)) {
							const next = v.map((item) => {
								const idx = options.findIndex((o) => sameJson(o.value, item));
								return idx >= 0 ? options[idx].value : item;
							});
							this.local.set(path, next);
							const selectedOptions = next.map((x) => ({ value: String(x ?? "") }));
							const ev = mkEvent({ value: next[0] ?? "", selectedOptions, name: props.name, id: props.id, type: "select-multiple" });
							props.onChange?.(ev);
							props.onInput?.(ev);
							return;
						}
						this.local.set(path, v);
						const ev = mkEvent({ value: v, name: props.name, id: props.id, type: "select-one" });
						const i = options.findIndex((o) => sameJson(o.value, v));
						props.onChange?.(ev, items[i]);
						props.onInput?.(ev);
					});
					const node = { kind: "select", id, title: opt(aria), disabled, value, options, multiple: multiple || undefined };
					if (props.id) this.byId.set(props.id, node);
					return [node];
				}
				case "label": {
					const kids = this.renderChildren(props.children, path);
					// A label around one control names that control, as
					// HTML's implicit label does: its first words are the
					// control's title, the rest its description, and none
					// of them go to a control beside the label.
					const inner = kids.filter((k) => k.id && k.kind !== "button" && !k.children);
					const words = kids.filter(isText);
					if (!props.htmlFor && inner.length === 1 && !inner[0].title && words.length) {
						inner[0].title = words[0].text.replace(/\s+/g, " ").trim();
						const rest = words.slice(1).map((k) => k.text.trim()).filter(Boolean);
						if (rest.length && !inner[0].desc) inner[0].desc = rest.join("\n");
						return kids.filter((k) => !isText(k));
					}
					for (const k of kids) if (isText(k)) k._lbl = true;
					if (props.htmlFor) for (const k of kids) if (isText(k)) this.labelFor.push({ id: props.htmlFor, node: k });
					return kids;
				}
				case "progress":
				case "meter": {
					const v = num(props.value);
					const max = num(props.max) ?? 1;
					return v === undefined ? [] : [{ kind: "text", text: `${Math.round((v / max) * 100)}%`, _b: true }];
				}
				case "details":
				case "summary":
					return this.block(this.renderChildren(props.children, path));
				default:
			}
			const role = props.role;
			if ((role === "switch" || role === "checkbox") && typeof props.onClick === "function" && props["aria-checked"] !== undefined) {
				const checked = props["aria-checked"] === true || props["aria-checked"] === "true";
				const id = this.handler(path, () => props.onClick(mkEvent({ checked: !checked })));
				const label = textOnly(props.children) || aria;
				return [{ kind: "switch", id, title: opt(label), disabled, checked }];
			}
			if (role === "button" && typeof props.onClick === "function") return this.buttonNode(props, path);
			let kids = this.renderChildren(props.children, path);
			if ((tag === "div" || tag === "span") && typeof props.onClick === "function" && !hasInteractive(kids) && (kids.some(isText) || aria || extractBgColor(props))) {
				return this.buttonNode(props, path);
			}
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
			// An inline element's side room is a gap between its words and
			// its neighbours' on the line.
			const [before, after] = sideRoom(props.style);
			if (before && isText(kids[0])) kids[0]._gapL = true;
			if (after && isText(kids.at(-1))) kids.at(-1)._gapR = true;
			return kids;
		}
		buttonNode(props, path, label0) {
			const kids = this.renderChildren(props.children, path);
			const text = kids.filter(isText).map((k) => k.text).join(" ").trim();
			const rest = kids.filter((k) => !isText(k));
			if (rest.some((k) => k.id)) return kids; // wraps real controls; not a button of its own
			const id = this.handler(path, () => props.onClick?.(mkEvent({ value: props.value, name: props.name, id: props.id })));
			const title = props["aria-label"] ?? props.title;
			// A swatch (colorama-lyrics' colour grid): no words, only a
			// background, which names it.
			const bg = extractBgColor(props);
			const node = {
				kind: "button",
				id,
				disabled: props.disabled || props.loading ? true : undefined,
				loading: props.loading ? true : undefined,
				bg_color: !text && bg ? bg : undefined,
				label: text || (typeof title === "string" ? title : undefined) || label0 || bg || "Run",
			};
			return [node];
		}
		// A field that records keys: it reacts to keydown and has no text
		// input of its own (quickExclusiveMode's keybind).
		isCapture(p) {
			if (typeof p.onKeyDown !== "function") return false;
			const html = p.slotProps?.htmlInput ?? p.inputProps ?? {};
			return !!(p.readOnly || html.readOnly || (typeof p.onChange !== "function" && typeof p.onInput !== "function"));
		}
		captureNode(p, path, base) {
			this.capProps.set(path, p);
			const id = this.handler(path, (k) => this.captureKeys(path, k));
			return [{ kind: "keys", id, ...base, value: String(p.value ?? p.defaultValue ?? "") }];
		}
		// Replay a key combination the app recorded as the browser would
		// send it: focus, modifier and key downs, ups, then blur once the
		// plugin's (often debounced) handler has stored it.
		captureKeys(path, k) {
			if (!k || typeof k.key !== "string") return;
			const target = { value: String(this.capProps.get(path)?.value ?? "") };
			const fire = (name, ev) => {
				const fn = this.capProps.get(path)?.[name];
				if (typeof fn === "function")
					try {
						fn(ev);
					} catch (err) {
						L.reportError(err);
					}
				if (!this.dead) this.render();
			};
			const state = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
			const kev = (type, key, code) => {
				const m = { ...state };
				return Object.assign(mkEvent(target), { type, key, code, ...m, repeat: false, location: 0, getModifierState: (n) => ({ Control: m.ctrlKey, Shift: m.shiftKey, Alt: m.altKey, Meta: m.metaKey })[n] ?? false });
			};
			fire("onFocus", Object.assign(mkEvent(target), { type: "focus" }));
			const held = [];
			for (const [flag, key, code] of [["ctrlKey", "Control", "ControlLeft"], ["shiftKey", "Shift", "ShiftLeft"], ["altKey", "Alt", "AltLeft"], ["metaKey", "Meta", "MetaLeft"]])
				if (k[flag]) {
					state[flag] = true;
					held.push([flag, key, code]);
					fire("onKeyDown", kev("keydown", key, code));
				}
			fire("onKeyDown", kev("keydown", k.key, String(k.code ?? "")));
			fire("onKeyUp", kev("keyup", k.key, String(k.code ?? "")));
			for (const [flag, key, code] of held.reverse()) {
				state[flag] = false;
				fire("onKeyUp", kev("keyup", key, code));
			}
			L.internalTimeout(() => {
				if (this.dead) return;
				fire("onBlur", Object.assign(mkEvent(target), { type: "blur" }));
				this.invalidate();
			}, 400);
		}
		textNode(props, path, extra = {}) {
			if (this.isCapture(props)) return this.captureNode(props, path, { title: opt(props["aria-label"] ?? props.title), disabled: props.disabled ? true : undefined });
			const type = String(props.type ?? "text").toLowerCase();
			const value = String(this.ctl(path, props.value, props.defaultValue ?? "") ?? "");
			const id = this.handler(path, (v) => {
				const s = String(v ?? "");
				this.local.set(path, s);
				const ev = mkEvent({ value: s, name: props.name, id: props.id, type: props.type ?? "text" });
				props.onChange?.(ev);
				props.onInput?.(ev);
				props.onBlur?.(ev);
			});
			const node = { kind: "text", id, title: opt(props["aria-label"] ?? props.title), disabled: props.disabled || props.readOnly ? true : undefined, value, secure: type === "password" || undefined, multiline: extra.multiline || undefined, placeholder: opt(props.placeholder) };
			if (props.id) this.byId.set(props.id, node);
			return [node];
		}
		inputNode(props, path) {
			const type = String(props.type ?? "text").toLowerCase();
			const disabled = props.disabled || props.readOnly ? true : undefined;
			const title = opt(props["aria-label"] ?? props.title);
			if (type === "hidden" || type === "image") return [];
			if (type === "file") {
				const accept = typeof props.accept === "string" && props.accept.trim() ? props.accept.trim() : undefined;
				const multiple = !!props.multiple || undefined;
				const value = String(this.local.get(path) ?? "");
				const id = this.handler(path, this.makeFilePicker(props, path));
				const node = { kind: "file", id, title, disabled, value, accept, multiple };
				if (props.id) this.byId.set(props.id, node);
				return [node];
			}
			if (type === "color") {
				const value = String(this.ctl(path, props.value, props.defaultValue ?? "#000000") ?? "#000000");
				const id = this.handler(path, (v) => {
					const s = String(v ?? "");
					this.local.set(path, s);
					const ev = mkEvent({ value: s, name: props.name, id: props.id, type: "color" });
					props.onChange?.(ev);
					props.onInput?.(ev);
				});
				const node = { kind: "color", id, title, disabled, value };
				if (props.id) this.byId.set(props.id, node);
				return [node];
			}
			if (type === "checkbox" || type === "radio") {
				const checked = !!this.ctl(path, props.checked, !!props.defaultChecked);
				const id = this.handler(path, (v) => {
					const c = type === "radio" ? true : !!v;
					this.local.set(path, c);
					const ev = mkEvent({ checked: c, value: props.value ?? "on", name: props.name, id: props.id, type });
					props.onChange?.(ev, c);
					props.onClick?.(ev);
				});
				const node = { kind: "switch", id, title, disabled, checked };
				if (type === "radio") node.radio = { name: props.name ?? "", value: props.value ?? "on" };
				if (props.id) this.byId.set(props.id, node);
				return [node];
			}
			if (type === "number" || type === "range") {
				const value = num(this.ctl(path, num(props.value), num(props.defaultValue))) ?? num(props.min) ?? 0;
				const min = num(props.min);
				const max = num(props.max);
				const id = this.handler(path, (v) => {
					const n = Number(v);
					if (isNaN(n) || (min !== undefined && n < min) || (max !== undefined && n > max)) return;
					this.local.set(path, n);
					const ev = mkEvent({ value: String(n), valueAsNumber: n, name: props.name, id: props.id, type });
					props.onChange?.(ev);
					props.onInput?.(ev);
				});
				const node = { kind: "number", id, title, disabled, value, min, max, step: num(props.step), slider: type === "range" && min !== undefined && max !== undefined ? true : undefined };
				if (props.id) this.byId.set(props.id, node);
				return [node];
			}
			if (type === "button" || type === "submit" || type === "reset") {
				const id = this.handler(path, () => props.onClick?.(mkEvent({ value: props.value, name: props.name, id: props.id })));
				return [{ kind: "button", id, disabled, label: String(props.value ?? title ?? (type === "submit" ? "Submit" : type === "reset" ? "Reset" : "Run")) }];
			}
			return this.textNode(props, path);
		}
		// `name`: the component (`LunaNumberSetting`, MUI's `Button`), which
		// the page draws in that component's look.
		renderLuna(kind, p, path, name) {
			const title = p.title === undefined ? (typeof p.label === "string" ? p.label : undefined) : textOnly(p.title);
			const d = p.desc === undefined && p.helperText === undefined ? undefined : textOf(p.desc ?? p.helperText);
			const base = {
				title: title || undefined,
				desc: d?.text || undefined,
				links: d?.links?.length ? d.links : undefined,
				disabled: !!p.disabled || !!p.loading || undefined,
				loading: p.loading ? true : undefined,
				mui: name || undefined,
				variant: typeof p.variant === "string" ? p.variant : undefined,
			};
			switch (kind) {
				case "group":
				case "setting": {
					const children = this.renderChildren(p.children, path);
					if (kind === "setting" && !title && !d) return this.block(children);
					return [{ kind: "group", ...base, children }];
				}
				case "pass":
					return this.renderChildren(p.children, path);
				case "block":
					return this.block(this.renderChildren(p.children, path));
				case "none":
					return [];
				case "divider":
					return [{ kind: "divider" }];
				case "dialog":
					return p.open ? this.block(this.renderChildren(p.children, path)) : [];
				case "subheader": {
					const text = textOnly(p.children);
					return text ? [{ kind: "text", text, title: true, _b: true }] : [];
				}
				case "alert": {
					const severity = typeof p.severity === "string" ? p.severity : "info";
					const kids = this.renderChildren(p.children, path);
					if (!kids.some((k) => !isText(k))) {
						const text = kids.map((k) => k.text).join("\n").trim();
						return text ? [{ kind: "text", text, severity, _b: true }] : [];
					}
					return [{ kind: "group", ...base, severity, children: kids }];
				}
				case "chip": {
					const label = textOnly(p.label ?? p.children);
					if (!label && typeof p.onClick !== "function" && typeof p.onDelete !== "function") return [];
					const out = [];
					if (typeof p.onClick === "function") {
						const id = this.handler(path, () => p.onClick(mkEvent({ value: label })));
						out.push({ kind: "button", id, ...base, label: label || "Select" });
					} else if (typeof p.onDelete === "function") {
						const id = this.handler(path, () => p.onDelete(mkEvent({ value: label })));
						return [{ kind: "button", id, ...base, label: label ? `${label} ×` : "Remove" }];
					} else if (label) {
						out.push({ kind: "text", text: label });
					}
					if (typeof p.onDelete === "function") {
						const delId = this.handler(`${path}.del`, () => p.onDelete(mkEvent({ value: label })));
						out.push({ kind: "button", id: delId, disabled: base.disabled, label: `Remove ${label || "item"}` });
					}
					return out;
				}
				case "progress": {
					const v = num(p.value);
					const text = v !== undefined ? `${Math.round(v)}%` : (typeof p["aria-label"] === "string" ? p["aria-label"] : "Loading...");
					return [{ kind: "text", text, loading: true, _b: true }];
				}
				case "tabs": {
					const items = flatItems(p.children).filter((c) => lunaKindOf(c) === "tab");
					if (items.length === 0) return this.renderChildren(p.children, path);
					const options = items.map((it, i) => {
						const tp = it.props ?? {};
						const val = tp.value !== undefined ? tp.value : i;
						return { value: val, label: textOnly(tp.label ?? tp.children) || String(val), disabled: !!tp.disabled || undefined };
					});
					const value = this.ctl(path, p.value, options[0]?.value ?? 0);
					const id = this.handler(path, (v) => {
						const found = options.findIndex((o) => sameJson(o.value, v));
						if (found >= 0 && options[found].disabled) return;
						const val = found >= 0 ? options[found].value : v;
						this.local.set(path, val);
						return p.onChange?.(mkEvent({ value: val }), val);
					});
					return [{ kind: "select", id, ...base, value, options }];
				}
				case "tab": {
					const label = textOnly(p.label ?? p.children) || String(p.value ?? "Tab");
					if (typeof p.onClick === "function") {
						const id = this.handler(path, () => p.onClick(mkEvent({ value: p.value })));
						return [{ kind: "button", id, ...base, label }];
					}
					return [{ kind: "text", text: label }];
				}
				case "accordion": {
					const expanded = !!this.ctl(path, p.expanded, !!p.defaultExpanded);
					const kids = flatItems(p.children);
					let summary = "";
					const body = [];
					for (const child of kids) {
						if (lunaKindOf(child) === "accordion_summary") {
							const s = textOnly(child.props?.children);
							if (s) summary = summary ? `${summary} ${s}` : s;
						} else {
							body.push(child);
						}
					}
					const id = this.handler(path, () => {
						const next = !expanded;
						this.local.set(path, next);
						return p.onChange?.(mkEvent({ expanded: next }), next);
					});
					const header = { kind: "button", id, disabled: base.disabled, label: `${expanded ? "▾" : "▸"} ${summary || title || "Section"}` };
					if (!expanded) return [header];
					return [{ kind: "group", children: [header, ...this.renderChildren(body, `${path}.body`)] }];
				}
				case "accordion_summary":
				case "accordion_details":
					return this.block(this.renderChildren(p.children, path));
				case "radiogroup": {
					const value = this.ctl(path, p.value, p.defaultValue);
					const prev = this.radioGroup;
					this.radioGroup = {
						name: p.name ?? path,
						value,
						onChange: (ev, v) => {
							this.local.set(path, v);
							p.onChange?.(ev, v);
						},
					};
					try {
						return this.block(this.renderChildren(p.children, path));
					} finally {
						this.radioGroup = prev;
					}
				}
				case "radio": {
					const rg = this.radioGroup;
					const val = p.value ?? "on";
					const checked = p.checked !== undefined ? !!p.checked : rg ? sameJson(rg.value, val) : !!this.ctl(path, undefined, !!p.defaultChecked);
					const id = this.handler(path, () => {
						this.local.set(path, true);
						const ev = mkEvent({ checked: true, value: val, name: p.name ?? rg?.name, id: p.id, type: "radio" });
						p.onChange?.(ev, true);
						rg?.onChange?.(ev, val);
					});
					return [{ kind: "switch", id, ...base, checked, radio: { name: p.name ?? rg?.name ?? "", value: val } }];
				}
				case "toggle_group": {
					const items = flatItems(p.children).filter((c) => lunaKindOf(c) === "toggle_button");
					if (items.length === 0) return this.renderChildren(p.children, path);
					const exclusive = !!p.exclusive;
					const options = items.map((it, i) => {
						const tp = it.props ?? {};
						const val = tp.value !== undefined ? tp.value : i;
						return { value: val, label: textOnly(tp.children ?? tp.label) || String(val), disabled: !!(p.disabled || tp.disabled) || undefined };
					});
					const value = this.ctl(path, p.value, exclusive ? (options[0]?.value ?? null) : []);
					const id = this.handler(path, (v) => {
						if (!exclusive) {
							const arr = Array.isArray(v) ? v : [v];
							const next = [];
							for (const item of arr) {
								const found = options.findIndex((o) => sameJson(o.value, item));
								if (found >= 0 && options[found].disabled) continue;
								next.push(found >= 0 ? options[found].value : item);
							}
							this.local.set(path, next);
							return p.onChange?.(mkEvent({ value: next }), next);
						}
						const found = options.findIndex((o) => sameJson(o.value, v));
						if (found >= 0 && options[found].disabled) return;
						const val = found >= 0 ? options[found].value : v;
						this.local.set(path, val);
						return p.onChange?.(mkEvent({ value: val }), val);
					});
					return [{ kind: "select", id, ...base, value, options, multiple: !exclusive || undefined }];
				}
				case "toggle_button": {
					const label = textOnly(p.children ?? p.label) || String(p.value ?? "Toggle");
					const id = this.handler(path, () => {
						const ev = mkEvent({ value: p.value, name: p.name, id: p.id });
						p.onClick?.(ev, p.value);
						p.onChange?.(ev, p.value);
					});
					return [{ kind: "button", id, ...base, label }];
				}
				case "autocomplete": {
					const rawOpts = Array.isArray(p.options) ? p.options : [];
					const labelOf = (opt) => {
						if (typeof p.getOptionLabel === "function") {
							try {
								const s = p.getOptionLabel(opt);
								if (s !== undefined && s !== null) return String(s);
							} catch {}
						}
						if (typeof opt === "string" || typeof opt === "number") return String(opt);
						if (opt && typeof opt === "object") return String(opt.label ?? opt.title ?? opt.name ?? opt.value ?? "");
						return "";
					};
					const disabledOf = (opt) => {
						if (typeof p.getOptionDisabled === "function") {
							try {
								return !!p.getOptionDisabled(opt);
							} catch {}
						}
						return !!(opt && typeof opt === "object" && opt.disabled);
					};
					const eqOpt = (a, b) => {
						if (typeof p.isOptionEqualToValue === "function") {
							try {
								return !!p.isOptionEqualToValue(a, b);
							} catch {}
						}
						return sameJson(a, b);
					};
					let inputTitle = base.title;
					let inputDesc = base.desc;
					if (typeof p.renderInput === "function") {
						try {
							const rendered = p.renderInput({ id: p.id, disabled: !!p.disabled, fullWidth: true, size: p.size, InputLabelProps: {}, InputProps: {}, inputProps: {} });
							if (isValidElement(rendered)) {
								const rp = rendered.props ?? {};
								if (!inputTitle && rp.label !== undefined) inputTitle = textOnly(rp.label) || undefined;
								if (!inputDesc && rp.helperText !== undefined) inputDesc = textOnly(rp.helperText) || undefined;
							}
						} catch {}
					}
					const options = rawOpts.map((opt) => ({ value: opt, label: labelOf(opt) || String(opt), disabled: disabledOf(opt) || undefined }));
					const multiple = !!p.multiple;
					const value = this.ctl(path, p.value, p.defaultValue ?? (multiple ? [] : null));
					const id = this.handler(path, (v) => {
						if (multiple && Array.isArray(v)) {
							const next = [];
							for (const item of v) {
								const found = options.findIndex((o) => eqOpt(o.value, item));
								if (found >= 0 && options[found].disabled) continue;
								next.push(found >= 0 ? options[found].value : item);
							}
							this.local.set(path, next);
							return p.onChange?.(mkEvent({ value: next }), next, "selectOption");
						}
						const found = options.findIndex((o) => eqOpt(o.value, v));
						if (found >= 0 && options[found].disabled) return;
						const next = found >= 0 ? options[found].value : v;
						this.local.set(path, next);
						const lbl = found >= 0 ? options[found].label : labelOf(next);
						p.onInputChange?.(mkEvent({ value: lbl }), lbl, "reset");
						return p.onChange?.(mkEvent({ value: next }), next, "selectOption");
					});
					return [{ kind: "select", id, ...base, title: inputTitle, desc: inputDesc, value, options, multiple: multiple || undefined }];
				}
				case "snackbar": {
					if (!p.open) {
						this.snackbarSeen.delete(path);
						return [];
					}
					let severity = typeof p.severity === "string" ? p.severity : "info";
					for (const c of flatItems(p.children)) {
						if (lunaKindOf(c) === "alert" && typeof c.props?.severity === "string") {
							severity = c.props.severity;
							break;
						}
					}
					const msg = textOnly(p.message) || textOnly(p.children);
					const sig = `${severity}:${msg}`;
					if (msg && this.snackbarSeen.get(path) !== sig) {
						this.snackbarSeen.set(path, sig);
						this.pendingEffects.push(() => L.notify?.(msg, severity));
					}
					return [];
				}
				case "switch": {
					const hasHandler = typeof p.onChange === "function" || typeof p.onClick === "function";
					const controlled = p.checked !== undefined ? p.checked : typeof p.value === "boolean" && hasHandler ? p.value : undefined;
					const initial = typeof p.value === "boolean" && !hasHandler ? p.value : (p.defaultChecked ?? false);
					const checked = !!this.ctl(path, controlled, initial);
					const id = this.handler(path, (v) => {
						const c = !!v;
						this.local.set(path, c);
						const ev = mkEvent({ checked: c, value: c, name: p.name, id: p.id, type: "checkbox" });
						if (p.onChange) return p.onChange(ev, c);
						if (p.onClick) return p.onClick(ev);
					});
					return [{ kind: "switch", id, ...base, checked }];
				}
				case "formlabel": {
					const label = textOnly(p.label);
					let control = p.control;
					if (p.value !== undefined && isValidElement(control) && control.props?.value === undefined) {
						control = cloneElement(control, { value: p.value });
					}
					const kids = control ? this.renderNode(control, `${path}.ctl`) : this.renderChildren(p.children, path);
					const c = kids.find((k) => k.id && !k.title);
					if (c && label) c.title = label;
					else if (label) kids.push({ kind: "text", text: label });
					return kids;
				}
				case "number": {
					const ip = p.inputProps ?? p.slotProps?.htmlInput ?? {};
					const min = num(p.min ?? ip.min);
					const max = num(p.max ?? ip.max);
					const value = num(this.ctl(path, num(p.value), num(p.defaultValue))) ?? 0;
					const id = this.handler(path, (v) => {
						const n = Number(v);
						if (isNaN(n) || (min !== undefined && n < min) || (max !== undefined && n > max)) return;
						this.local.set(path, n);
						if (p.onNumber) return p.onNumber(n);
						if (p.onChange) return p.onChange(mkEvent({ value: String(n), valueAsNumber: n, name: p.name, id: p.id, type: "number" }));
					});
					return [{ kind: "number", id, ...base, title: base.title ?? opt(p.placeholder), value, min, max, step: num(p.step ?? ip.step) }];
				}
				case "slider": {
					const min = num(p.min) ?? 0;
					const max = num(p.max) ?? 100;
					const rawRange = p.value ?? p.defaultValue;
					if (Array.isArray(rawRange)) {
						const cur = this.ctl(path, Array.isArray(p.value) ? p.value : undefined, rawRange);
						const lo = num(cur?.[0]) ?? min;
						const hi = num(cur?.[1]) ?? max;
						const values = lo <= hi ? [lo, hi] : [hi, lo];
						const id = this.handler(path, (v) => {
							if (!Array.isArray(v) || v.length < 2) return;
							const a = Number(v[0]);
							const b = Number(v[1]);
							if (isNaN(a) || isNaN(b)) return;
							const next = a <= b ? [a, b] : [b, a];
							this.local.set(path, next);
							const ev = mkEvent({ value: next, name: p.name });
							p.onChange?.(ev, next, 0);
							p.onChangeCommitted?.(ev, next);
						});
						return [{ kind: "range", id, ...base, title: base.title ?? opt(p["aria-label"]), values, min, max, step: num(p.step) ?? 1 }];
					}
					const value = num(this.ctl(path, num(p.value), num(p.defaultValue))) ?? min;
					const id = this.handler(path, (v) => {
						const n = Number(v);
						if (isNaN(n)) return;
						this.local.set(path, n);
						const ev = mkEvent({ value: n, name: p.name });
						p.onChange?.(ev, n, 0);
						p.onChangeCommitted?.(ev, n);
					});
					return [{ kind: "number", id, ...base, title: base.title ?? opt(p["aria-label"]), value, min, max, step: num(p.step) ?? 1, slider: true }];
				}
				case "text":
				case "secure": {
					if (p.select) return this.renderLuna("select", { ...p, children: p.children }, path, name);
					if (this.isCapture(p)) return this.captureNode(p, path, base);
					const type = String(p.type ?? "text").toLowerCase();
					if (type === "number") return this.renderLuna("number", { ...p, onChange: p.onChange, inputProps: p.inputProps ?? p.slotProps?.htmlInput, value: p.value === undefined || p.value === "" ? undefined : Number(p.value) }, path, name);
					if (type === "color") {
						const value = String(this.ctl(path, p.value, p.defaultValue ?? "#000000") ?? "#000000");
						const id = this.handler(path, (v) => {
							const s = String(v ?? "");
							this.local.set(path, s);
							const ev = mkEvent({ value: s, name: p.name, id: p.id, type: "color" });
							p.onChange?.(ev);
							p.onBlur?.(ev);
						});
						return [{ kind: "color", id, ...base, value }];
					}
					const readOnly = !!(p.readOnly || p.InputProps?.readOnly || p.inputProps?.readOnly || p.slotProps?.input?.readOnly || p.slotProps?.htmlInput?.readOnly);
					const value = String(this.ctl(path, p.value, p.defaultValue ?? "") ?? "");
					const id = this.handler(path, (v) => {
						if (readOnly) return;
						const s = String(v ?? "");
						this.local.set(path, s);
						const ev = mkEvent({ value: s, name: p.name, id: p.id, type });
						p.onChange?.(ev);
						p.onBlur?.(ev);
					});
					return [{ kind: "text", id, ...base, disabled: base.disabled || readOnly || undefined, value, secure: kind === "secure" || type === "password" || undefined, multiline: p.multiline || p.rows > 1 || p.minRows > 1 || undefined, placeholder: opt(p.placeholder) }];
				}
				case "select": {
					const { options, items } = optionsOf(p.children);
					const multiple = !!p.multiple;
					const value = this.ctl(path, p.value, p.defaultValue ?? (multiple ? [] : null));
					const id = this.handler(path, (v) => {
						if (multiple && Array.isArray(v)) {
							const next = [];
							for (const item of v) {
								const found = options.findIndex((o) => sameJson(o.value, item));
								if (found >= 0 && options[found].disabled) continue;
								next.push(found >= 0 ? options[found].value : item);
							}
							this.local.set(path, next);
							return p.onChange?.(mkEvent({ value: next, name: p.name, id: p.id, type: "select-multiple" }));
						}
						const found = options.findIndex((o) => sameJson(o.value, v));
						// A disabled item is never picked (MUI's and the browser's menus skip it).
						if (found >= 0 && options[found].disabled) return;
						const val = found >= 0 ? options[found].value : v;
						this.local.set(path, val);
						return p.onChange?.(mkEvent({ value: val, name: p.name, id: p.id, type: "select-one" }), items[found]);
					});
					return [{ kind: "select", id, ...base, value, options, multiple: multiple || undefined, displayEmpty: !!p.displayEmpty || undefined }];
				}
				case "button": {
					if (!p.onClick && p.href) return [{ kind: "link", text: textOnly(p.children) || title || String(p.href), href: String(p.href) }];
					const id = this.handler(path, () => p.onClick?.(mkEvent({ value: p.value, name: p.name, id: p.id })));
					const text = textOnly(p.children);
					const bg = extractBgColor(p);
					const label = text || title || (typeof p.tooltip === "string" ? p.tooltip : undefined) || p["aria-label"] || p.defaultLabel || bg || "Run";
					return [{ kind: "button", id, ...base, bg_color: !text && bg ? bg : undefined, label }];
				}
				case "link":
					return [{ kind: "link", text: textOnly(p.children) || String(p.href ?? ""), href: String(p.href ?? "") }];
				case "title":
					return [{ kind: "text", text: title ?? "", title: true, desc: d?.text || undefined }];
				case "typo": {
					const v = String(p.variant ?? "body1");
					const kids = this.renderChildren(p.children, path);
					if (/^h[1-6]$/.test(v) || v === "subtitle1") for (const k of kids) if (isText(k)) k.title = true;
					return this.block(kids);
				}
				case "author": {
					const a = p.author;
					const name = typeof a === "string" ? a : a?.name;
					return name ? [{ kind: "text", text: `${p.prefix ?? "by "}${name}` }] : [];
				}
				case "item":
					return [];
				default:
					return this.renderChildren(p.children, path);
			}
		}
	}
	L.SettingsRoot = Root;

	// ---------------------------------------------------------------- DOM renderer
	// `createRoot(el).render(<X/>)`: the element tree becomes nodes of the
	// virtual `document` (host elements with props, style, class and on*
	// handlers; function, class, memo and forwardRef components with hooks,
	// fragments, context, text). Nodes are kept by tree path between renders,
	// so state, focus and listeners survive.
	const SVG_NS = "http://www.w3.org/2000/svg";
	const UNITLESS = new Set(["opacity", "zIndex", "flex", "flexGrow", "flexShrink", "fontWeight", "lineHeight", "order", "zoom", "aspectRatio", "scale"]);
	const SVG_KEEP = new Set(["viewBox", "preserveAspectRatio", "gradientUnits", "gradientTransform", "patternUnits", "clipPathUnits", "maskUnits", "markerWidth", "markerHeight", "refX", "refY", "textLength", "baseFrequency", "stdDeviation", "tableValues", "pathLength", "filterUnits", "primitiveUnits", "spreadMethod", "startOffset", "viewTarget"]);
	const kebab = (k) => k.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`);
	const eventName = (prop, tag) => {
		let n = prop.slice(2);
		if (n.endsWith("Capture")) n = n.slice(0, -7);
		n = n.toLowerCase();
		if (n === "doubleclick") return "dblclick";
		if (n === "change" && (tag === "input" || tag === "textarea")) return "input";
		return n;
	};
	const toStyle = (el, style, prev) => {
		style = style && typeof style === "object" ? style : {};
		for (const k of Object.keys(prev)) if (!(k in style)) el.style.removeProperty(k.startsWith("--") ? k : kebab(k));
		for (const [k, v] of Object.entries(style)) {
			if (v === prev[k]) continue;
			const name = k.startsWith("--") ? k : kebab(k);
			if (v === null || v === undefined || v === false || v === "") el.style.removeProperty(name);
			else el.style.setProperty(name, typeof v === "number" && v !== 0 && !UNITLESS.has(k) && !k.startsWith("--") ? `${v}px` : String(v));
		}
		return { ...style };
	};
	const handlerKey = (prop, tag) => `${eventName(prop, tag)}:${prop.endsWith("Capture") ? 1 : 0}`;
	class DomRoot extends Root {
		constructor(container) {
			super("dom", null);
			this.container = container;
			this.element = null;
			this.cache = new Map();
			this.portalNodes = new Map();
			this.nextPortals = null;
			this.refs = [];
		}
		setElement(el) {
			this.element = el;
			this.render();
		}
		render() {
			if (this.dead) return null;
			this.rendering = true;
			this.seen = new Set();
			this.used = new Set();
			this.refs = [];
			this.nextPortals = new Map();
			let nodes = [];
			try {
				nodes = this.build(this.element, "r", false);
			} catch (err) {
				L.reportError(err);
			} finally {
				this.rendering = false;
			}
			this.sync(this.container, nodes);
			this.syncPortals(this.nextPortals);
			this.nextPortals = null;
			for (const k of [...this.cache.keys()]) if (!this.used.has(k)) this.cache.delete(k);
			for (const [path, hooks] of this.hooks)
				if (!this.seen.has(path)) {
					for (const h of hooks) if (typeof h?.cleanup === "function") h.cleanup();
					this.hooks.delete(path);
				}
			for (const [path, inst] of this.instances)
				if (!this.seen.has(path)) {
					try {
						inst.componentWillUnmount?.();
					} catch {}
					this.instances.delete(path);
				}
			for (const [ref, el] of this.refs) {
				if (typeof ref === "function") ref(el);
				else if (ref && typeof ref === "object") ref.current = el;
			}
			const effects = this.pendingEffects;
			this.pendingEffects = [];
			for (const e of effects) {
				try {
					e();
				} catch (err) {
					L.reportError(err);
				}
			}
			return null;
		}
		unmount() {
			super.unmount();
			this.sync(this.container, []);
			this.syncPortals(new Map());
			this.cache.clear();
		}
		syncPortals(nextMap) {
			for (const [container, prevList] of this.portalNodes) {
				const keep = new Set(nextMap.get(container) ?? []);
				for (const n of prevList) if (!keep.has(n) && n.parentNode === container) container.removeChild(n);
			}
			for (const [container, nextList] of nextMap) {
				for (let i = nextList.length - 1; i >= 0; i--) {
					const n = nextList[i];
					if (i === nextList.length - 1) {
						if (n.parentNode !== container) container.appendChild(n);
					} else {
						const after = nextList[i + 1];
						if (n.parentNode !== container || n.nextSibling !== after) container.insertBefore(n, after);
					}
				}
			}
			this.portalNodes = nextMap;
		}
		sync(parent, nodes) {
			nodes.forEach((n, i) => {
				if (parent.childNodes[i] !== n) parent.insertBefore(n, parent.childNodes[i] ?? null);
			});
			while (parent.childNodes.length > nodes.length) parent.removeChild(parent.lastChild);
		}
		guardDom(type, props, path, svg, fn) {
			try {
				return fn();
			} catch (err) {
				if (this.inBoundary) throw err;
				try {
					L.reportError(err);
				} catch {}
				let kids = [];
				try {
					if (props?.children !== undefined) kids = this.build(props.children, `${path}.err`, svg);
				} catch {}
				if (kids.length) return kids;
				const name = type?.displayName ?? type?.name ?? "component";
				return this.build(createElement("span", { "data-luna-error": name }, `(${name} error)`), `${path}.fallback`, svg);
			}
		}
		build(node, path, svg) {
			if (node === null || node === undefined || typeof node === "boolean") return [];
			if (typeof node === "string" || typeof node === "number") {
				this.used.add(path);
				let t = this.cache.get(path);
				if (!t || t.nodeType !== 3) {
					t = document.createTextNode("");
					this.cache.set(path, t);
				}
				if (t.data !== String(node)) t.data = String(node);
				return [t];
			}
			if (Array.isArray(node)) {
				const out = [];
				node.forEach((c, i) => out.push(...this.build(c, `${path}.${c?.key ?? i}`, svg)));
				return out;
			}
			if (typeof node?.then === "function") return [];
			if (node && typeof node === "object" && node.$$typeof === PORTAL) {
				const target = node.container ?? node.containerInfo;
				if (isNode(target)) {
					const built = this.build(node.children, `${path}.p${node.key ?? ""}`, target.namespaceURI === SVG_NS);
					if (this.nextPortals) {
						let list = this.nextPortals.get(target);
						if (!list) this.nextPortals.set(target, (list = []));
						for (const n of built) list.push(n);
					}
				}
				return [];
			}
			if (!isValidElement(node)) return [];
			const { type, props } = node;
			if (type === FRAGMENT || type === STRICT || type === SUSPENSE || type === PROFILER) return this.build(props.children, path, svg);
			if (type === ACTIVITY) return props.mode === "hidden" ? [] : this.build(props.children, path, svg);
			if (typeof type === "string") return [this.host(node, path, svg)];
			if (type && type.__luna) return this.guardDom(type, props, path, svg, () => this.buildLuna(type.__luna, props ?? {}, path, svg, type.displayName));
			if (type && type.$$typeof === PROVIDER) {
				const ctx = type._context;
				const prev = ctx._currentValue;
				ctx._currentValue = props.value;
				try {
					return this.build(props.children, path, svg);
				} finally {
					ctx._currentValue = prev;
				}
			}
			if (type && type.$$typeof === CONTEXT && type._consumer) return this.build(props.children?.(type._consumer._currentValue), `${path}.c`, svg);
			if (type && type.$$typeof === MEMO) return this.build(unmemo(node, props), path, svg);
			if (type && type.$$typeof === FORWARD) return this.guardDom(type, props, path, svg, () => this.build(this.callComponent(type.render, props, path, node.ref), `${path}.0`, svg));
			if (type && type.$$typeof === LAZY) {
				if (type._resolved) return this.build(mkElement(type._resolved, node.key, node.ref, props), path, svg);
				if (!type._loading) {
					type._loading = true;
					Promise.resolve()
						.then(() => type.load?.() ?? type._payload?._result)
						.then(
							(m) => {
								type._resolved = m?.default ?? m ?? (() => null);
								this.invalidate();
							},
							() => (type._resolved = () => null),
						);
				}
				return [];
			}
			if (typeof type === "function") {
				if (type.prototype && type.prototype.isReactComponent) {
					return this.guardDom(type, props, path, svg, () => {
						this.seen.add(path);
						let inst = this.instances.get(path);
						if (!inst) {
							inst = new type(props);
							inst.__root = this;
							this.instances.set(path, inst);
							inst.componentDidMount && this.pendingEffects.push(() => inst.componentDidMount());
						}
						const prevProps = inst.props;
						inst.props = props;
						if (typeof type.getDerivedStateFromProps === "function") inst.state = { ...inst.state, ...(type.getDerivedStateFromProps(props, inst.state) ?? {}) };
						if (prevProps !== props && inst.componentDidUpdate) this.pendingEffects.push(() => inst.componentDidUpdate(prevProps, inst.state));
						const isBoundary = typeof type.getDerivedStateFromError === "function" || typeof inst.componentDidCatch === "function";
						if (!isBoundary) return this.build(inst.render(), `${path}.0`, svg);
						const prevBoundary = this.inBoundary;
						this.inBoundary = true;
						try {
							return this.build(inst.render(), `${path}.0`, svg);
						} catch (err) {
							if (typeof type.getDerivedStateFromError === "function") {
								const patch = type.getDerivedStateFromError(err);
								if (patch && typeof patch === "object") inst.state = { ...(inst.state ?? {}), ...patch };
							}
							if (typeof inst.componentDidCatch === "function") {
								this.pendingEffects.push(() => inst.componentDidCatch(err, { componentStack: "" }));
							}
							this.inBoundary = prevBoundary;
							return this.build(inst.render(), `${path}.0`, svg);
						} finally {
							this.inBoundary = prevBoundary;
						}
					});
				}
				return this.guardDom(type, props, path, svg, () => this.build(this.callComponent(type, props, path), `${path}.0`, svg));
			}
			if (type && typeof type.render === "function") return this.guardDom(type, props, path, svg, () => this.build(this.callComponent(type.render, props, path, node.ref), `${path}.0`, svg));
			if (type && type.type) return this.build(unmemo(node, props), path, svg);
			return [];
		}
		// Lower @luna/ui and @mui/material marker components to semantic HTML
		// inside DomRoot so Page.register() and createRoot().render() never
		// recurse through mark()'s self-referential wrapper.
		buildLuna(kind, p, path, svg, name) {
			const sx = p.sx && typeof p.sx === "object" && !Array.isArray(p.sx) ? p.sx : null;
			const style = sx ? { ...sx, ...(p.style && typeof p.style === "object" ? p.style : {}) } : p.style;
			const common = {};
			if (p.id !== undefined) common.id = p.id;
			if (p.className !== undefined) common.className = p.className;
			if (style !== undefined) common.style = style;
			if (p.title !== undefined && typeof p.title === "string") common.title = p.title;
			if (p["aria-label"] !== undefined) common["aria-label"] = p["aria-label"];
			if (p.role !== undefined) common.role = p.role;
			for (const k of Object.keys(p)) {
				if (k.startsWith("data-") || /^on[A-Z]/.test(k)) common[k] = p[k];
			}
			const wrap = (tag, extra, children) => this.build(createElement(tag, { ...common, ...extra }, children), `${path}.l`, svg);
			switch (kind) {
				case "none":
					return [];
				case "pass":
					return this.build(p.children, `${path}.l`, svg);
				case "divider":
					return wrap("hr", {});
				case "dialog":
					return p.open ? wrap("div", { role: "dialog", "aria-modal": "true" }, p.children) : [];
				case "button":
				case "tab": {
					if (!p.onClick && p.href) return wrap("a", { href: p.href }, p.children ?? p.label ?? p.title ?? p.href);
					return wrap("button", { type: p.type ?? "button", disabled: !!(p.disabled || p.loading) }, p.children ?? p.label ?? p.title ?? p.defaultLabel ?? "");
				}
				case "link":
					return wrap("a", { href: p.href }, p.children ?? p.href ?? "");
				case "switch": {
					const checked = p.checked !== undefined ? !!p.checked : typeof p.value === "boolean" ? p.value : !!p.defaultChecked;
					const input = createElement("input", {
						type: "checkbox",
						checked,
						disabled: !!(p.disabled || p.loading),
						onChange: (e) => {
							p.onChange?.(e, !!e?.target?.checked);
							p.onClick?.(e);
						},
					});
					return p.title ? wrap("label", {}, [input, p.title]) : this.build(input, `${path}.l`, svg);
				}
				case "tabs": {
					const items = flatItems(p.children).filter((c) => lunaKindOf(c) === "tab");
					if (items.length === 0) return wrap("div", { role: "tablist" }, p.children);
					const cur = this.ctl(path, p.value, items[0]?.props?.value ?? 0);
					const tabs = items.map((it, i) => {
						const tp = it.props ?? {};
						const val = tp.value !== undefined ? tp.value : i;
						const selected = sameJson(cur, val);
						return createElement(
							"button",
							{
								key: it.key ?? i,
								type: "button",
								role: "tab",
								"aria-selected": selected ? "true" : "false",
								disabled: !!tp.disabled,
								onClick: (e) => {
									if (tp.disabled) return;
									this.local.set(path, val);
									tp.onClick?.(e);
									p.onChange?.(e, val);
								},
							},
							tp.label ?? tp.children ?? String(val),
						);
					});
					return wrap("div", { role: "tablist", "data-mui": "Tabs" }, tabs);
				}
				case "accordion": {
					const expanded = !!this.ctl(path, p.expanded, !!p.defaultExpanded);
					const kids = flatItems(p.children);
					const summaries = [];
					const body = [];
					for (const child of kids) {
						if (lunaKindOf(child) === "accordion_summary") summaries.push(child);
						else body.push(child);
					}
					const header = createElement(
						"button",
						{
							type: "button",
							"aria-expanded": expanded ? "true" : "false",
							disabled: !!p.disabled,
							onClick: (e) => {
								const next = !expanded;
								this.local.set(path, next);
								p.onChange?.(e, next);
							},
						},
						summaries.length ? summaries : "Section",
					);
					return wrap("div", { "data-mui": "Accordion", "data-expanded": expanded ? "true" : "false" }, expanded ? [header, ...body] : [header]);
				}
				case "accordion_summary":
					return wrap("span", { "data-mui": "AccordionSummary" }, p.children);
				case "accordion_details":
					return wrap("div", { "data-mui": "AccordionDetails" }, p.children);
				case "radiogroup": {
					const value = this.ctl(path, p.value, p.defaultValue);
					const prev = this.radioGroup;
					this.radioGroup = {
						name: p.name ?? path,
						value,
						onChange: (ev, v) => {
							this.local.set(path, v);
							p.onChange?.(ev, v);
						},
					};
					try {
						return wrap("div", { role: "radiogroup", "data-mui": "RadioGroup" }, p.children);
					} finally {
						this.radioGroup = prev;
					}
				}
				case "radio": {
					const rg = this.radioGroup;
					const val = p.value ?? "on";
					const checked = p.checked !== undefined ? !!p.checked : rg ? sameJson(rg.value, val) : !!p.defaultChecked;
					const input = createElement("input", {
						type: "radio",
						name: p.name ?? rg?.name,
						value: val,
						checked,
						disabled: !!p.disabled,
						onChange: (e) => {
							p.onChange?.(e, true);
							rg?.onChange?.(e, val);
						},
					});
					return this.build(input, `${path}.l`, svg);
				}
				case "toggle_group": {
					const items = flatItems(p.children).filter((c) => lunaKindOf(c) === "toggle_button");
					if (items.length === 0) return wrap("div", { role: "group", "data-mui": "ToggleButtonGroup" }, p.children);
					const exclusive = !!p.exclusive;
					const cur = this.ctl(path, p.value, exclusive ? null : []);
					const btns = items.map((it, i) => {
						const tp = it.props ?? {};
						const val = tp.value !== undefined ? tp.value : i;
						const active = exclusive ? sameJson(cur, val) : Array.isArray(cur) && cur.some((x) => sameJson(x, val));
						return createElement(
							"button",
							{
								key: it.key ?? i,
								type: "button",
								"aria-pressed": active ? "true" : "false",
								disabled: !!(p.disabled || tp.disabled),
								onClick: (e) => {
									if (p.disabled || tp.disabled) return;
									let next;
									if (exclusive) {
										next = active ? null : val;
									} else {
										const list = Array.isArray(cur) ? [...cur] : [];
										const idx = list.findIndex((x) => sameJson(x, val));
										if (idx >= 0) list.splice(idx, 1);
										else list.push(val);
										next = list;
									}
									this.local.set(path, next);
									tp.onClick?.(e, val);
									p.onChange?.(e, next);
								},
							},
							tp.children ?? tp.label ?? String(val),
						);
					});
					return wrap("div", { role: "group", "data-mui": "ToggleButtonGroup" }, btns);
				}
				case "toggle_button":
					return wrap(
						"button",
						{
							type: "button",
							"aria-pressed": p.selected ? "true" : "false",
							disabled: !!p.disabled,
							onClick: (e) => {
								p.onClick?.(e, p.value);
								p.onChange?.(e, p.value);
							},
						},
						p.children ?? p.label ?? String(p.value ?? ""),
					);
				case "autocomplete": {
					const rawOpts = Array.isArray(p.options) ? p.options : [];
					const labelOf = (opt) => {
						if (typeof p.getOptionLabel === "function") {
							try {
								const s = p.getOptionLabel(opt);
								if (s !== undefined && s !== null) return String(s);
							} catch {}
						}
						if (typeof opt === "string" || typeof opt === "number") return String(opt);
						return String(opt?.label ?? opt?.title ?? opt?.name ?? opt?.value ?? "");
					};
					const cur = this.ctl(path, p.value, p.defaultValue ?? null);
					const curIdx = rawOpts.findIndex((o) => (typeof p.isOptionEqualToValue === "function" ? p.isOptionEqualToValue(o, cur) : sameJson(o, cur)));
					const opts = rawOpts.map((opt, i) => createElement("option", { key: i, value: String(i) }, labelOf(opt)));
					return wrap(
						"select",
						{
							"data-mui": "Autocomplete",
							value: curIdx >= 0 ? String(curIdx) : "",
							disabled: !!p.disabled,
							onChange: (e) => {
								const idx = Number(e?.target?.value);
								const picked = Number.isInteger(idx) && idx >= 0 && idx < rawOpts.length ? rawOpts[idx] : null;
								this.local.set(path, picked);
								p.onChange?.(e, picked, "selectOption");
							},
						},
						opts,
					);
				}
				case "snackbar": {
					if (!p.open) {
						this.snackbarSeen.delete(path);
						return [];
					}
					let severity = typeof p.severity === "string" ? p.severity : "info";
					for (const c of flatItems(p.children)) {
						if (lunaKindOf(c) === "alert" && typeof c.props?.severity === "string") {
							severity = c.props.severity;
							break;
						}
					}
					const msg = textOnly(p.message) || textOnly(p.children);
					const sig = `${severity}:${msg}`;
					if (msg && this.snackbarSeen.get(path) !== sig) {
						this.snackbarSeen.set(path, sig);
						this.pendingEffects.push(() => L.notify?.(msg, severity));
					}
					return p.children ? wrap("div", { role: "status", "data-mui": "Snackbar" }, p.children) : [];
				}
				case "text":
				case "secure": {
					const readOnly = !!(p.readOnly || p.InputProps?.readOnly || p.inputProps?.readOnly || p.slotProps?.input?.readOnly);
					const tag = p.multiline ? "textarea" : "input";
					const extra = {
						type: tag === "input" ? (kind === "secure" ? "password" : (p.type ?? "text")) : undefined,
						value: p.value,
						defaultValue: p.defaultValue,
						placeholder: p.placeholder,
						disabled: !!p.disabled,
						readOnly,
						onChange: p.onChange,
					};
					return wrap(tag, extra);
				}
				case "number":
					return wrap("input", {
						type: "number",
						value: p.value,
						defaultValue: p.defaultValue,
						min: p.min,
						max: p.max,
						step: p.step,
						disabled: !!p.disabled,
						onChange: (e) => {
							p.onChange?.(e);
							const n = Number(e?.target?.value);
							if (!isNaN(n)) p.onNumber?.(n);
						},
					});
				case "slider":
					return wrap("input", {
						type: "range",
						value: Array.isArray(p.value) ? p.value[0] : p.value,
						min: p.min ?? 0,
						max: p.max ?? 100,
						step: p.step ?? 1,
						disabled: !!p.disabled,
						onChange: (e) => p.onChange?.(e, Number(e?.target?.value), 0),
					});
				case "select":
					return wrap("select", { value: p.value, defaultValue: p.defaultValue, multiple: !!p.multiple, disabled: !!p.disabled, onChange: p.onChange }, p.children);
				case "item":
					return wrap("option", { value: p.value, disabled: !!p.disabled }, p.children);
				case "title":
					return wrap("div", {}, [
						p.title !== undefined ? createElement("h3", null, p.title) : null,
						p.desc !== undefined ? createElement("p", null, p.desc) : null,
						p.children ?? null,
					]);
				case "typo":
				case "subheader": {
					const v = String(p.variant ?? "");
					const tag = /^h[1-6]$/.test(v) ? v : typeof p.component === "string" ? p.component : kind === "subheader" ? "h4" : "span";
					return wrap(tag, {}, p.children);
				}
				case "alert":
					return wrap("div", { role: "alert", "data-severity": p.severity ?? "info" }, p.children);
				case "chip": {
					const kids = [p.label ?? p.children ?? ""];
					if (typeof p.onDelete === "function") kids.push(createElement("button", { type: "button", onClick: p.onDelete }, "×"));
					return wrap(typeof p.onClick === "function" ? "button" : "span", { type: typeof p.onClick === "function" ? "button" : undefined }, kids);
				}
				case "progress":
					return wrap("progress", { value: num(p.value), max: 100 });
				case "formlabel": {
					let control = p.control;
					if (p.value !== undefined && isValidElement(control) && control.props?.value === undefined) {
						control = cloneElement(control, { value: p.value });
					}
					return wrap("label", {}, [control ?? null, p.label ?? p.children ?? null]);
				}
				case "author": {
					const a = p.author;
					const nm = typeof a === "string" ? a : a?.name;
					return nm ? wrap("span", {}, `${p.prefix ?? "by "}${nm}`) : [];
				}
				default: {
					const tag = typeof p.component === "string" ? p.component : "div";
					return wrap(tag, name ? { "data-mui": name } : {}, p.children);
				}
			}
		}
		host(node, path, svgParent) {
			const { type, props } = node;
			const svg = svgParent || type === "svg";
			this.used.add(path);
			let el = this.cache.get(path);
			const isNew = !el || el._lt !== type;
			if (isNew) {
				el = svg ? document.createElementNS(SVG_NS, type) : document.createElement(type);
				el._lt = type;
				el._lp = {};
				el._lh = {};
				el._lst = {};
				this.cache.set(path, el);
			}
			const prev = el._lp;
			for (const k of Object.keys(prev)) if (!(k in props) && k !== "children") this.unset(el, k);
			for (const [k, v] of Object.entries(props)) {
				if (k === "children" || k === "key" || k === "ref") continue;
				if (prev[k] === v && k !== "style" && k !== "value" && k !== "checked") continue;
				this.set(el, k, v, svg, type, isNew, props);
			}
			el._lp = { ...props };
			if (props.dangerouslySetInnerHTML) {
				const html = String(props.dangerouslySetInnerHTML.__html ?? "");
				if (el._html !== html) {
					el._html = html;
					el.innerHTML = html;
				}
			} else {
				// A single child is its own node, not the element's: the same
				// tree path would hand back the parent from the cache (a `div`
				// whose only child is a `div` threw HierarchyRequestError).
				const kids = Array.isArray(props.children) ? props.children : [props.children];
				this.sync(el, this.build(kids, path, svg && type !== "foreignObject"));
			}
			if (type === "select") {
				if ("value" in props) {
					const want = props.value === null || props.value === undefined ? "" : String(props.value);
					if (el.value !== want) el.value = want;
				} else if (isNew && "defaultValue" in props) {
					el.value = props.defaultValue === null || props.defaultValue === undefined ? "" : String(props.defaultValue);
				}
			}
			if (node.ref) this.refs.push([node.ref, el]);
			return el;
		}
		unset(el, k) {
			if (k === "style") el._lst = toStyle(el, null, el._lst);
			else if (/^on[A-Z]/.test(k)) delete el._lh[handlerKey(k, el._lt)];
			else if (k === "className") el.removeAttribute("class");
			else if (k === "value") el.value = "";
			else if (k === "checked") el.checked = false;
			else if (k === "defaultValue" || k === "defaultChecked") return;
			else el.removeAttribute(k === "htmlFor" ? "for" : k);
		}
		set(el, k, v, svg, tag, isNew, props) {
			if (k === "style") {
				el._lst = toStyle(el, v, el._lst);
				return;
			}
			if (/^on[A-Z]/.test(k)) {
				const name = eventName(k, tag);
				const capture = k.endsWith("Capture");
				const hk = `${name}:${capture ? 1 : 0}`;
				if (typeof v === "function") {
					if (!(hk in el._lh)) el.addEventListener(name, (e) => el._lh[hk]?.(e), capture);
					el._lh[hk] = v;
				} else delete el._lh[hk];
				return;
			}
			if (k === "className" || k === "class") {
				if (v === null || v === undefined || v === false) el.removeAttribute("class");
				else el.setAttribute("class", String(v));
				return;
			}
			if (k === "value") {
				const want = v === null || v === undefined ? "" : String(v);
				if (el.value !== want) el.value = want;
				return;
			}
			if (k === "defaultValue") {
				if (isNew && !("value" in props)) el.value = v === null || v === undefined ? "" : String(v);
				return;
			}
			if (k === "checked") {
				const want = !!v;
				if (el.checked !== want) el.checked = want;
				if (want) el.setAttribute("checked", "");
				else el.removeAttribute("checked");
				return;
			}
			if (k === "defaultChecked") {
				if (isNew && !("checked" in props)) {
					const want = !!v;
					el.checked = want;
					if (want) el.setAttribute("checked", "");
					else el.removeAttribute("checked");
				}
				return;
			}
			if (k === "disabled" || k === "selected") {
				el[k] = !!v;
				if (v) el.setAttribute(k, "");
				else el.removeAttribute(k);
				return;
			}
			if (k === "dangerouslySetInnerHTML" || k === "suppressContentEditableWarning" || k === "suppressHydrationWarning") return;
			if (v === null || v === undefined || v === false) return void el.removeAttribute(k === "htmlFor" ? "for" : k);
			let name = k === "htmlFor" ? "for" : k;
			if (svg) {
				if (name === "xlinkHref") name = "xlink:href";
				else if (!SVG_KEEP.has(name)) name = kebab(name);
			} else if (name === "tabIndex") name = "tabindex";
			else if (name === "readOnly") name = "readonly";
			else if (name === "contentEditable") name = "contenteditable";
			el.setAttribute(name, v === true ? "" : String(v));
		}
	}
	L.DomRoot = DomRoot;

	const React = {
		createElement,
		cloneElement,
		isValidElement,
		Children,
		Component,
		PureComponent,
		Fragment: FRAGMENT,
		StrictMode: STRICT,
		Suspense: SUSPENSE,
		Profiler: PROFILER,
		memo,
		forwardRef,
		createContext,
		createRef,
		lazy,
		useState,
		useReducer,
		useEffect,
		useLayoutEffect: useEffect,
		useInsertionEffect: useEffect,
		useMemo,
		useCallback,
		useRef,
		useContext,
		useId,
		useSyncExternalStore,
		useTransition,
		useDeferredValue,
		useImperativeHandle,
		useDebugValue,
		useOptimistic,
		useActionState,
		useEffectEvent,
		use,
		startTransition: (fn) => fn(),
		Activity: ACTIVITY,
		cache,
		cacheSignal: () => null,
		unstable_useCacheRefresh: () => useCallback(() => {}, []),
		__COMPILER_RUNTIME: { c: (size) => useMemoCache(size) },
		version: "19.0.0-luna",
	};
	// React's shared internals, read by libraries bundled with their own
	// React pieces: `H` the hooks (they throw outside a component's body).
	React.__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE = {
		H: { readContext: (ctx) => useContext(ctx), use: (v) => use(v), useActionState, useCacheRefresh: () => () => {}, useCallback, useContext, useDebugValue, useDeferredValue, useEffect, useEffectEvent, useFormState: useActionState, useHostTransitionStatus: () => null, useId, useImperativeHandle, useInsertionEffect: useEffect, useLayoutEffect: useEffect, useMemo, useMemoCache, useOptimistic, useReducer, useRef, useState, useSyncExternalStore, useTransition },
		A: null,
		T: null,
		S: (transition, returnValue) => void [transition, returnValue],
	};
	React.default = React;
	const jsxRuntime = { jsx, jsxs: jsx, jsxDEV: jsx, Fragment: FRAGMENT };
	jsxRuntime.default = jsxRuntime;
	const isNode = (c) => !!c && typeof c === "object" && typeof c.appendChild === "function";
	const createRoot = (container, options) => {
		// Without a DOM container (settings pages) there is nothing to draw.
		if (!isNode(container)) return { render() {}, unmount() {} };
		const root = new DomRoot(container);
		return {
			render: (element) => root.setElement(element),
			unmount: () => root.unmount(),
		};
	};
	const reactDomClient = {
		createRoot,
		hydrateRoot: (container, element) => {
			const root = createRoot(container);
			root.render(element);
			return root;
		},
	};
	reactDomClient.default = reactDomClient;
	const legacy = new WeakMap();
	const reactDom = {
		createPortal: (children, container, key = null) => ({
			$$typeof: PORTAL,
			key: key == null ? null : String(key),
			children,
			container,
		}),
		flushSync: (fn) => fn?.(),
		render(element, container) {
			if (!isNode(container)) return;
			let root = legacy.get(container);
			if (!root) legacy.set(container, (root = createRoot(container)));
			root.render(element);
		},
		unmountComponentAtNode(container) {
			legacy.get(container)?.unmount();
			return legacy.delete(container);
		},
		...reactDomClient,
	};
	reactDom.default = reactDom;
	L.react = { React, jsxRuntime, reactDomClient, reactDom };
})();
