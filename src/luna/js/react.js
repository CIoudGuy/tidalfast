// React for plugins: elements, hooks, and the reconciler that keeps a
// component tree alive between renders, in the behaviour of React 19 (TIDAL's
// web client ships 19.2, and TidaLuna hands plugins that copy).
//
// A render has two halves. The first calls the components and works the new
// tree out beside the old one; nothing outside changes, so a component that
// throws or suspends leaves what was there. The second commits it: cleanups,
// node changes, refs and layout effects, then the passive effects in a task of
// their own, in React's order. reactdom.js makes and changes the nodes;
// reactsettings.js reads the settings page's native controls from them.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;

	const sym = (name) => Symbol.for(`react.${name}`);
	const ELEMENT = sym("transitional.element");
	const LEGACY_ELEMENT = sym("element");
	const PORTAL = sym("portal");
	const FRAGMENT = sym("fragment");
	const MEMO = sym("memo");
	const FORWARD = sym("forward_ref");
	const PROVIDER = sym("provider");
	const CONTEXT = sym("context");
	const CONSUMER = sym("consumer");
	const STRICT = sym("strict_mode");
	const SUSPENSE = sym("suspense");
	const SUSPENSE_LIST = sym("suspense_list");
	const PROFILER = sym("profiler");
	const LAZY = sym("lazy");
	const ACTIVITY = sym("activity");
	const MEMO_SENTINEL = sym("memo_cache_sentinel");
	const VERSION = "19.2.7";

	const has = Object.prototype.hasOwnProperty;
	const isThenable = (v) => v !== null && typeof v === "object" && typeof v.then === "function";
	const sameObject = (a, b) => {
		if (Object.is(a, b)) return true;
		if (typeof a !== "object" || a === null || typeof b !== "object" || b === null) return false;
		const keys = Object.keys(a);
		if (keys.length !== Object.keys(b).length) return false;
		for (const k of keys) if (!has.call(b, k) || !Object.is(a[k], b[k])) return false;
		return true;
	};

	// ---------------------------------------------------------------- elements
	const mkElement = (type, key, props) => ({ $$typeof: ELEMENT, type, key, ref: props.ref !== undefined ? props.ref : null, props });
	const isValidElement = (o) => typeof o === "object" && o !== null && (o.$$typeof === ELEMENT || o.$$typeof === LEGACY_ELEMENT);
	const withDefaults = (type, props) => {
		const d = type?.defaultProps;
		if (d) for (const k of Object.keys(d)) if (props[k] === undefined) props[k] = d[k];
		return props;
	};
	const takeProps = (props, config) => {
		for (const k of Object.keys(config)) if (k !== "key" && k !== "__self" && k !== "__source") props[k] = config[k];
	};
	// Further arguments are more children.
	function createElement(type, config, children) {
		const props = {};
		let key = null;
		if (config !== null && config !== undefined) {
			if (config.key !== undefined) key = String(config.key);
			takeProps(props, config);
		}
		const n = arguments.length - 2;
		if (n === 1) props.children = children;
		else if (n > 1) props.children = Array.prototype.slice.call(arguments, 2);
		return mkElement(type, key, withDefaults(type, props));
	}
	const jsx = (type, config, maybeKey) => {
		const props = {};
		let key = maybeKey === undefined ? null : String(maybeKey);
		if (config !== null && config !== undefined) {
			if (config.key !== undefined) key = String(config.key);
			takeProps(props, config);
		}
		return mkElement(type, key, withDefaults(type, props));
	};
	const cloneElement = function (el, config, children) {
		if (el === null || el === undefined) throw new Error(`The argument must be a React element, but you passed ${el}.`);
		const props = { ...el.props };
		let key = el.key;
		if (config !== null && config !== undefined) {
			if (config.key !== undefined) key = String(config.key);
			for (const k of Object.keys(config)) if (k !== "key" && k !== "__self" && k !== "__source" && !(k === "ref" && config.ref === undefined)) props[k] = config[k];
		}
		const n = arguments.length - 2;
		if (n === 1) props.children = children;
		else if (n > 1) props.children = Array.prototype.slice.call(arguments, 2);
		return mkElement(el.type, key, props);
	};

	// React.Children: every child it calls back for, in order, holes as null;
	// what comes back is a flat list whose elements carry the keys React gives.
	const childKey = (el, i) => (typeof el === "object" && el !== null && el.key !== null && el.key !== undefined ? `$${String(el.key).replace(/[=:]/g, (m) => (m === "=" ? "=0" : "=2"))}` : i.toString(36));
	const slashes = (s) => s.replace(/\/+/g, "$&/");
	const eachChild = (children, out, prefix, name, fn) => {
		const t = typeof children;
		if (t === "undefined" || t === "boolean") children = null;
		if (children === null || t === "string" || t === "number" || t === "bigint" || isValidElement(children) || children.$$typeof === PORTAL) {
			let mapped = fn(children);
			const key = name === "" ? `.${childKey(children, 0)}` : name;
			if (Array.isArray(mapped)) eachChild(mapped, out, `${slashes(key)}/`, "", (c) => c);
			else if (mapped !== null && mapped !== undefined) {
				if (isValidElement(mapped)) mapped = mkElement(mapped.type, prefix + (mapped.key === null || mapped.key === undefined || (children && children.key === mapped.key) ? "" : `${slashes(String(mapped.key))}/`) + key, mapped.props);
				out.push(mapped);
			}
			return;
		}
		if (children.$$typeof === LAZY) return eachChild(children._init(children._payload), out, prefix, name, fn);
		const list = Array.isArray(children) ? children : typeof children[Symbol.iterator] === "function" ? [...children] : null;
		if (list === null) throw new Error(notAChild(children));
		const next = name === "" ? "." : `${name}:`;
		list.forEach((c, i) => eachChild(c, out, prefix, next + childKey(c, i), fn));
	};
	const notAChild = (o) => `Objects are not valid as a React child (found: ${String(o) === "[object Object]" ? `object with keys {${Object.keys(o).join(", ")}}` : String(o)}). If you meant to render a collection of children, use an array instead.`;
	const Children = {
		map(children, fn, self) {
			if (children === null || children === undefined) return children;
			const out = [];
			let n = 0;
			eachChild(children, out, "", "", (c) => fn.call(self, c, n++));
			return out;
		},
		forEach(children, fn, self) {
			Children.map(children, function () {
				fn.apply(this, arguments);
			}, self);
		},
		count(children) {
			let n = 0;
			Children.map(children, () => void n++);
			return n;
		},
		toArray: (children) => Children.map(children, (c) => c) ?? [],
		only(children) {
			if (!isValidElement(children)) throw new Error("React.Children.only expected to receive a single React element child.");
			return children;
		},
	};

	// Plain functions, not classes: code compiled for older browsers calls
	// `React.Component.call(this, props)`.
	const NO_REFS = Object.freeze({});
	const idle = { enqueueSetState() {}, enqueueForceUpdate() {} };
	function Component(props, context, updater) {
		this.props = props;
		this.context = context;
		this.refs = NO_REFS;
		this.updater = updater || idle;
	}
	Component.prototype.isReactComponent = {};
	Component.prototype.setState = function (partial, callback) {
		if (typeof partial !== "object" && typeof partial !== "function" && partial !== null && partial !== undefined) throw new Error("takes an object of state variables to update or a function which returns an object of state variables.");
		this.updater.enqueueSetState(this, partial, callback, "setState");
	};
	Component.prototype.forceUpdate = function (callback) {
		this.updater.enqueueForceUpdate(this, callback, "forceUpdate");
	};
	function PureComponent(props, context, updater) {
		this.props = props;
		this.context = context;
		this.refs = NO_REFS;
		this.updater = updater || idle;
	}
	PureComponent.prototype = Object.create(Component.prototype, { constructor: { value: PureComponent, writable: true, configurable: true } });
	PureComponent.prototype.isPureReactComponent = true;

	const memo = (type, compare) => ({ $$typeof: MEMO, type, compare: compare === undefined ? null : compare });
	const forwardRef = (render) => ({ $$typeof: FORWARD, render });
	const createContext = (defaultValue) => {
		const ctx = { $$typeof: CONTEXT, _currentValue: defaultValue, _currentValue2: defaultValue, _threadCount: 0, Provider: null, Consumer: null };
		ctx.Provider = ctx;
		ctx.Consumer = { $$typeof: CONSUMER, _context: ctx };
		return ctx;
	};
	const contextOf = (type) => type._context ?? type;
	const lazyInit = (payload) => {
		if (payload._status === -1) {
			const load = payload._result();
			load.then(
				(m) => {
					if (payload._status === 0 || payload._status === -1) {
						payload._status = 1;
						payload._result = m;
					}
				},
				(e) => {
					if (payload._status === 0 || payload._status === -1) {
						payload._status = 2;
						payload._result = e;
					}
				},
			);
			if (payload._status === -1) {
				payload._status = 0;
				payload._result = load;
			}
		}
		if (payload._status === 1) return payload._result.default;
		throw payload._result;
	};
	const lazy = (load) => ({ $$typeof: LAZY, _payload: { _status: -1, _result: load }, _init: lazyInit });
	const createRef = () => ({ current: null });

	// ---------------------------------------------------------------- hooks
	// The component being called, its hooks as last committed (null on its
	// first render) and the ones this call fills in.
	let cur = null;
	let reader = null;
	let was = null;
	let now = null;
	let at = 0;
	let again = false;
	const PASSIVE = 1;
	const LAYOUT = 2;
	const INSERTION = 3;
	const before = () => {
		if (cur === null) throw new Error("Invalid hook call. Hooks can only be called inside of the body of a function component.");
		if (was === null) return undefined;
		const h = was[at];
		if (h === undefined) throw new Error("Rendered more hooks than during the previous render.");
		return h;
	};
	const put = (h) => (now[at++] = h);
	const sameDeps = (a, b) => {
		for (let i = 0; i < a.length && i < b.length; i++) if (!Object.is(a[i], b[i])) return false;
		return true;
	};
	const readContext = (type) => {
		const ctx = contextOf(type);
		const v = ctx._currentValue;
		if (reader !== null) (reader.w.deps ??= new Map()).set(ctx, v);
		return v;
	};

	// Updates wait in the hook's own queue until the render that used them is
	// committed: one that is thrown away finds them again.
	const dispatchTo = (q, action) => {
		const f = q.fiber;
		if (f === cur) {
			q.list.push({ action });
			again = true;
			return;
		}
		if (f.gone) return;
		if (held !== null) {
			(q.later ??= []).push(action);
			held.add(q);
			return;
		}
		// What a transition still holds back for this state came first.
		release(q);
		const u = { action, value: undefined, done: false };
		if (q.eager && f.mounted && f.dirty === 0 && q.list.length === 0) {
			try {
				u.value = q.reducer(q.value, action);
				u.done = true;
			} catch {}
			if (u.done && Object.is(u.value, q.value)) return;
		}
		q.list.push(u);
		schedule(f);
	};
	const release = (q) => {
		const list = q.later;
		q.later = null;
		for (const action of list ?? NONE) dispatchTo(q, action);
	};
	const stateHook = (reducer, init, eager) => {
		const prev = before();
		let h;
		if (prev === undefined) {
			const q = { list: [], later: null, value: undefined, reducer, fiber: cur, eager, dispatch: null };
			q.dispatch = (action) => dispatchTo(q, action);
			h = { q, value: init(), taken: 0 };
			q.value = h.value;
		} else {
			const { q } = prev;
			let { value } = prev;
			for (let i = prev.taken; i < q.list.length; i++) {
				const u = q.list[i];
				value = u.done && q.reducer === reducer ? u.value : reducer(value, u.action);
			}
			if (!Object.is(value, prev.value)) cur.w.changed = true;
			h = { q, value, taken: q.list.length };
		}
		h.q.reducer = reducer;
		put(h);
		return [h.value, h.q.dispatch];
	};
	const basic = (s, a) => (typeof a === "function" ? a(s) : a);
	const useState = (initial) => stateHook(basic, () => (typeof initial === "function" ? initial() : initial), true);
	const useReducer = (reducer, arg, init) => stateHook(reducer, () => (init !== undefined ? init(arg) : arg), false);
	const effectHook = (phase, create, deps) => {
		const prev = before();
		const list = deps === undefined ? null : deps;
		const same = prev !== undefined && list !== null && prev.deps !== null && sameDeps(list, prev.deps);
		put({ phase, create, deps: list, run: !same || prev.run, inst: prev?.inst ?? { cleanup: undefined } });
	};
	const useEffect = (create, deps) => effectHook(PASSIVE, create, deps);
	const useLayoutEffect = (create, deps) => effectHook(LAYOUT, create, deps);
	const useInsertionEffect = (create, deps) => effectHook(INSERTION, create, deps);
	const useMemo = (create, deps) => {
		const prev = before();
		const list = deps === undefined ? null : deps;
		if (prev !== undefined && list !== null && prev.deps !== null && sameDeps(list, prev.deps)) return put(prev).value;
		return put({ value: create(), deps: list }).value;
	};
	const useCallback = (fn, deps) => useMemo(() => fn, deps);
	const useRef = (value) => (put(before() ?? { ref: { current: value } }).ref);
	const useContext = (ctx) => {
		if (cur === null) throw new Error("Invalid hook call. Hooks can only be called inside of the body of a function component.");
		return readContext(ctx);
	};
	let idSeq = 0;
	const useId = () => put(before() ?? { id: `_${cur.root.prefix}r_${(idSeq++).toString(32)}_` }).id;
	const storeMoved = (inst) => {
		try {
			return !Object.is(inst.value, inst.get());
		} catch {
			return true;
		}
	};
	// The server's snapshot has no use here; React's takes three arguments.
	const useSyncExternalStore = (subscribe, getSnapshot, getServerSnapshot) => {
		const prev = before();
		const f = cur;
		const value = getSnapshot();
		if (prev !== undefined && !Object.is(prev.value, value)) f.w.changed = true;
		const store = prev?.store ?? { value, get: getSnapshot };
		put({ store, value, get: getSnapshot });
		effectHook(
			PASSIVE,
			() => {
				const check = () => {
					if (storeMoved(store) && !f.gone) schedule(f);
				};
				const stop = subscribe(check);
				check();
				return stop;
			},
			[subscribe],
		);
		return value;
	};
	// A transition shows `isPending` first and its updates with the end of it.
	let held = null;
	let action = null;
	// Set while the updates of a transition go out: what is on screen may
	// stay until their render has all it waits for.
	let calm = false;
	const calmly = (fn) => {
		const prev = calm;
		calm = true;
		try {
			fn();
		} finally {
			calm = prev;
		}
	};
	// The actions whose promise has not settled, the newest last.
	const underWay = [];
	const isOver = (mine) => {
		if (underWay.includes(mine)) underWay.splice(underWay.indexOf(mine), 1);
		for (const f of mine.done) f();
	};
	// A component's action that fails is an error of the component.
	const failed = (f, err) => {
		if (!f || f.gone) L.reportError(err);
		else
			guard(f, () => {
				throw err;
			});
	};
	const runTransition = (setPending, fn, f) => {
		const mine = { done: [] };
		const [prevHeld, prevAction] = [held, action];
		setPending?.(true);
		held = new Set();
		action = mine;
		let result;
		let threw = null;
		try {
			result = fn();
		} catch (err) {
			threw = { err };
		}
		const queues = held;
		held = prevHeld;
		action = prevAction;
		if (isThenable(result)) underWay.push(mine);
		const end = () =>
			calmly(() => {
				setPending?.(false);
				isOver(mine);
			});
		// An async one's end draws after what it set on its way there.
		const endLater = () => L.internalTimeout(end, 0);
		L.internalTimeout(() => {
			calmly(() => {
				for (const q of queues) release(q);
			});
			if (threw !== null) failed(f, threw.err);
			if (isThenable(result))
				result.then(endLater, (err) => {
					failed(f, err);
					endLater();
				});
			else end();
		}, 0);
	};
	const startTransition = (fn) => runTransition(null, fn);
	const useTransition = () => {
		const f = cur;
		const [pending, setPending] = useState(false);
		const start = useRef(null);
		start.current ??= (fn) => runTransition(setPending, fn, f);
		return [pending, start.current];
	};
	// The value from before until the render that showed it is on screen.
	const useDeferredValue = (value, initialValue) => {
		const prev = before();
		const shown = prev === undefined ? (initialValue !== undefined ? initialValue : value) : cur.late && cur.root.patient ? value : prev.shown;
		if (prev !== undefined && (cur.late || !Object.is(prev.shown, shown))) cur.w.changed = true;
		put({ shown, late: !Object.is(shown, value) });
		return shown;
	};
	// The ref gets what `create` returns once the component is on screen.
	const useImperativeHandle = (ref, create, deps) =>
		effectHook(
			LAYOUT,
			() => {
				if (typeof ref === "function") {
					const stop = ref(create());
					return () => (typeof stop === "function" ? stop() : ref(null));
				}
				if (ref !== null && ref !== undefined) {
					ref.current = create();
					return () => {
						ref.current = null;
					};
				}
			},
			deps === undefined || deps === null ? undefined : [...deps, ref],
		);
	const useDebugValue = () => {};
	// What the action in progress shows meanwhile: gone when it ends.
	const useOptimistic = (passthrough, reducer) => {
		const f = cur;
		const h = put(before() ?? { list: [], base: passthrough, add: null });
		if (!Object.is(h.base, passthrough)) {
			h.base = passthrough;
			h.list = h.list.filter((u) => u.action !== null);
		}
		h.add ??= (a) => {
			// After an `await` it belongs to the action still under way, and
			// without one it shows for a moment only.
			const mine = action ?? underWay.at(-1) ?? null;
			const u = { a, action: mine };
			h.list.push(u);
			const undo = () => {
				h.list = h.list.filter((x) => x !== u);
				schedule(f);
			};
			if (mine !== null) mine.done.push(undo);
			else L.internalTimeout(undo, 0);
			schedule(f);
		};
		f.w.changed = true;
		return [h.list.reduce((s, u) => (typeof reducer === "function" ? reducer(s, u.a) : typeof u.a === "function" ? u.a(s) : u.a), passthrough), h.add];
	};
	// [state, dispatch, isPending]: dispatch(payload) runs
	// action(previousState, payload), one after another, and keeps its result.
	const useActionState = (fn, initialState, permalink) => {
		const f = cur;
		const [shown, set] = useState({ state: initialState, pending: false });
		const h = useRef(null);
		h.current ??= { state: initialState, queue: [], busy: false, fn: null, dispatch: null };
		const node = h.current;
		node.fn = fn;
		node.dispatch ??= (payload) => {
			// Its state is its own: a transition around the call holds none
			// of it back.
			const show = (v) => {
				const prev = held;
				held = null;
				set(v);
				held = prev;
			};
			const next = () => {
				const p = node.queue[0];
				const settle = (state) => {
					node.state = state;
					node.queue.shift();
					if (node.queue.length) {
						show({ state, pending: true });
						return next();
					}
					node.busy = false;
					show({ state, pending: false });
				};
				const mine = { done: [] };
				const prevAction = action;
				action = mine;
				let result;
				try {
					result = node.fn(node.state, p);
				} catch (err) {
					action = prevAction;
					failed(f, err);
					return settle(node.state);
				}
				action = prevAction;
				const end = (state) => {
					settle(state);
					isOver(mine);
				};
				if (isThenable(result)) {
					underWay.push(mine);
					result.then(end, (err) => {
						failed(f, err);
						end(node.state);
					});
				} else end(result);
			};
			node.queue.push(payload);
			if (node.busy) return;
			node.busy = true;
			show({ state: node.state, pending: true });
			next();
		};
		return [shown.state, node.dispatch, shown.pending];
	};
	// React Compiler's memo cache: one array per component, kept across
	// renders, its slots empty (the sentinel) at first.
	const useMemoCache = (size) => {
		const prev = before();
		return put({ cache: prev === undefined ? new Array(size).fill(MEMO_SENTINEL) : prev.cache.slice() }).cache;
	};
	// Always calls the function of the render on screen.
	const useEffectEvent = (fn) => {
		const h = put({ event: before()?.event ?? { fn }, next: fn });
		return (...args) => h.event.fn(...args);
	};
	// Outside server components React's `cache` memoises nothing.
	const cache = (fn) =>
		function () {
			return fn.apply(null, arguments);
		};
	class Suspended {
		constructor(thenable) {
			this.thenable = thenable;
		}
	}
	const awaited = (t) => {
		if (t.status === "fulfilled") return t.value;
		if (t.status === "rejected") throw t.reason;
		if (typeof t.status !== "string") {
			t.status = "pending";
			t.then(
				(v) => {
					if (t.status === "pending") {
						t.status = "fulfilled";
						t.value = v;
					}
				},
				(e) => {
					if (t.status === "pending") {
						t.status = "rejected";
						t.reason = e;
					}
				},
			);
		}
		throw new Suspended(t);
	};
	// `f` waits for `t`. A component that makes a new promise each time it is
	// drawn would never be done: drawn again for the last one alone, with
	// nothing else changed, it gets that one.
	const waitFor = (f, t) => {
		const list = (f.w.waits ??= []);
		if (t.status !== "fulfilled" && t.status !== "rejected") t = f.root.waits.get(spotOf(f))?.[list.length] ?? t;
		list.push(t);
		return awaited(t);
	};
	const spotOf = (f) => {
		let s = "";
		for (let p = f; p.parent !== null; p = p.parent) s += `/${p.w?.index ?? p.index}`;
		return s;
	};
	const use = (v) => {
		if (v !== null && typeof v === "object") {
			if (typeof v.then === "function") return cur === null ? awaited(v) : waitFor(cur, v);
			if (v.$$typeof === CONTEXT || v.$$typeof === CONSUMER || v.$$typeof === PROVIDER) return readContext(v);
		}
		throw new Error(`An unsupported type was passed to use(): ${String(v)}`);
	};

	// ---------------------------------------------------------------- the tree
	const ROOT = 0;
	const FUNC = 1;
	const CLASS = 2;
	const HOST = 3;
	const TEXT = 4;
	const FRAG = 5;
	const CTX = 6;
	const READ = 7;
	const PORT = 8;
	const SUSP = 9;
	const ACT = 10;
	const WRAP = 11;
	const BAD = 12;
	const NONE = Object.freeze([]);
	const kindOf = (type) => {
		if (typeof type === "string") return HOST;
		if (typeof type === "function") return type.prototype?.isReactComponent ? CLASS : FUNC;
		if (type === FRAGMENT || type === STRICT || type === PROFILER || type === SUSPENSE_LIST) return FRAG;
		if (type === SUSPENSE) return SUSP;
		if (type === ACTIVITY) return ACT;
		if (typeof type === "object" && type !== null) {
			switch (type.$$typeof) {
				case CONTEXT:
				case PROVIDER:
					return CTX;
				case CONSUMER:
					return READ;
				case FORWARD:
					return FUNC;
				case MEMO:
				case LAZY:
					return WRAP;
				default:
			}
			if (typeof type.render === "function") return FUNC;
			if (type.type) return WRAP;
		}
		return BAD;
	};
	// One place in the tree, from its mount to its unmount. `w` is the render
	// in progress there; the rest is what is on screen.
	class Fiber {
		constructor(tag, type, key, parent) {
			this.tag = tag;
			this.type = type;
			this.key = key;
			this.parent = parent;
			this.root = parent === null ? null : parent.root;
			this.slot = 0;
			this.index = 0;
			this.props = null;
			this.state = null;
			this.kids = NONE;
			this.node = null;
			this.deps = null;
			this.queue = null;
			this.local = null;
			this.caught = null;
			this.stopRef = undefined;
			this.mounted = false;
			this.crashed = false;
			this.gone = false;
			// Out of sight it has no refs and layout effects, and off no
			// effects at all.
			this.unseen = false;
			this.off = false;
			this.twin = undefined;
			this.late = false;
			// The newest update waiting here, and the newest below.
			this.dirty = 0;
			this.kidDirty = 0;
			this.w = null;
		}
	}
	class Work {
		constructor(props, slot, index) {
			this.props = props;
			this.slot = slot;
			this.index = index;
			this.kids = NONE;
			this.state = null;
			this.deps = null;
			this.dels = null;
			this.placed = false;
			this.changed = false;
			this.bail = false;
			this.skip = false;
			this.fresh = false;
			this.crashed = 0;
			this.error = null;
			this.failed = null;
			this.suspended = false;
			this.taken = 0;
			this.waits = null;
			this.calls = null;
			this.did = false;
			this.snap = undefined;
			this.old = null;
			this.atDone = 0;
			this.atBegun = 0;
			this.atCtx = 0;
		}
	}
	const nameOf = (type) => {
		if (typeof type === "string") return type;
		if (typeof type === "function") return type.displayName || type.name || "Anonymous";
		return type?.displayName || (type?.render ?? type?.type ? nameOf(type.render ?? type.type) : "Anonymous");
	};
	const stackOf = (f) => {
		let s = "";
		for (let p = f; p !== null; p = p.parent) if (p.tag === FUNC || p.tag === CLASS || p.tag === HOST) s += `\n    at ${nameOf(p.type)}`;
		return s;
	};

	// ---- the first half: work the new tree out
	let done = [];
	let begun = [];
	let ctxStack = [];
	const pushContext = (ctx, value) => {
		ctxStack.push(ctx, ctx._currentValue);
		ctx._currentValue = value;
	};
	const popContexts = (to) => {
		while (ctxStack.length > to) {
			const value = ctxStack.pop();
			ctxStack.pop()._currentValue = value;
		}
	};
	const contextMoved = (f) => {
		if (f.deps !== null) for (const [ctx, v] of f.deps) if (!Object.is(ctx._currentValue, v)) return true;
		return false;
	};
	// A provider's new value reaches readers below components that need no
	// render themselves: the way down to each reader is marked.
	const markReaders = (f, ctx, stamp) => {
		const todo = [...f.kids];
		while (todo.length) {
			const k = todo.pop();
			if (k.deps !== null && k.deps.has(ctx)) for (let p = k.parent; p !== null; p = p.parent) {
				p.kidDirty = Math.max(p.kidDirty, stamp);
				if (p === f) break;
			}
			if (k.tag === CTX && contextOf(k.type) === ctx) continue;
			for (const c of k.kids) todo.push(c);
		}
	};
	const addKid = (f, w, kids, k, props, slot, reused) => {
		const kw = (k.w = new Work(props, slot, kids.length));
		if (!reused) {
			k.off = f.off || (f.tag === ACT && (w.props.mode === "hidden" || (f.mounted && f.props.mode === "hidden")));
			k.unseen = f.unseen || k.off;
			// A portal's nodes go into a container that is there already.
			kw.placed = f.mounted || f.tag === PORT;
		}
		kids.push(k);
		return kw;
	};
	// Matches the new children with the old ones: by key, or by place among
	// their siblings, and by type. The rest go.
	const reconcile = (f, children, fresh) => {
		const w = f.w;
		if (isValidElement(children) && children.type === FRAGMENT && children.key === null && children.ref === null) children = children.props.children;
		const list = Array.isArray(children) ? children : iterable(children) ? [...children] : [children];
		// Of several with the same key the first is found first, and leads to
		// the next.
		const old = new Map();
		for (let i = f.kids.length - 1; i >= 0; i--) {
			const k = f.kids[i];
			const id = k.key ?? k.slot;
			k.twin = old.get(id);
			old.set(id, k);
		}
		if (fresh) w.fresh = true;
		// A child on its own goes on from the first one without a key,
		// wherever that was.
		const alone = list.length === 1 && list[0] === children ? f.kids.find((k) => k.key === null) : undefined;
		const kids = [];
		let last = 0;
		for (let i = 0; i < list.length; i++) {
			let c = list[i];
			while (c !== null && typeof c === "object" && !Array.isArray(c)) {
				if (c.$$typeof === LAZY) c = c._init(c._payload);
				else if (typeof c.then === "function") c = waitFor(f, c);
				else if (c.$$typeof === CONTEXT) c = c._currentValue;
				else break;
			}
			const t = typeof c;
			let tag;
			let type = null;
			let key = null;
			let props = c;
			if (t === "string" || t === "number" || t === "bigint") {
				if (c === "") continue;
				tag = TEXT;
				props = String(c);
			} else if (c === null || t !== "object") continue;
			else if (isValidElement(c)) {
				tag = kindOf(c.type);
				({ type, key, props } = c);
				// No different from an array of its children.
				if (type === FRAGMENT) [type, props] = [null, props.children];
			} else if (c.$$typeof === PORTAL) {
				tag = PORT;
				type = c.containerInfo;
				key = c.key;
				props = c.children;
			} else if (Array.isArray(c) || iterable(c)) tag = FRAG;
			else continue;
			const id = key ?? alone?.slot ?? i;
			let k = fresh ? undefined : old.get(id);
			const reused = k !== undefined && k.tag === tag && k.type === type;
			if (!reused) k = new Fiber(tag, type, key, f);
			else if (k.twin === undefined) old.delete(id);
			else old.set(id, k.twin);
			const kw = addKid(f, w, kids, k, props, i, reused);
			if (reused) {
				if (k.index < last) kw.placed = true;
				else last = k.index;
			}
		}
		w.kids = kids;
		w.dels = null;
		if (old.size) {
			w.dels = [];
			for (let k of old.values()) for (; k !== undefined; k = k.twin) w.dels.push(k);
			w.dels.sort((a, b) => a.index - b.index);
		}
		return kids.length > 0;
	};
	const iterable = (c) => c !== null && typeof c === "object" && !isValidElement(c) && c.$$typeof === undefined && typeof c[Symbol.iterator] === "function";
	// Nothing to do here. What is below is visited only for an update there.
	const bail = (f) => {
		const w = f.w;
		w.bail = true;
		w.kids = f.kids;
		w.state = f.state;
		w.deps = f.deps;
		if (f.kidDirty === 0) return false;
		if (f.tag === CTX) pushContext(contextOf(f.type), w.props.value);
		for (const k of f.kids) k.w = new Work(k.props, k.slot, k.index);
		return f.kids.length > 0;
	};
	const callFunction = (f, fn, props, ref) => {
		const saved = [cur, reader, was, now, at, again];
		cur = reader = f;
		was = f.mounted && !f.crashed ? f.state : null;
		try {
			for (let i = 0; ; i++) {
				now = [];
				at = 0;
				again = false;
				f.w.waits = null;
				const out = fn(props, ref);
				if (was !== null && at < was.length) throw new Error("Rendered fewer hooks than expected. This may be caused by an accidental early return statement.");
				if (!again) {
					f.w.state = now;
					return out;
				}
				if (i >= 25) throw new Error("Too many re-renders. React limits the number of renders to prevent an infinite loop.");
				was = now;
			}
		} finally {
			[cur, reader, was, now, at, again] = saved;
		}
	};
	const withoutRef = (props) => {
		if (!("ref" in props)) return props;
		const { ref, ...rest } = props;
		return rest;
	};
	const beginFunction = (f) => {
		const w = f.w;
		const { type } = f;
		const same = f.mounted && !f.crashed && w.props === f.props && !contextMoved(f);
		let out;
		if (typeof type !== "function") out = callFunction(f, type.render, withoutRef(w.props), w.props.ref ?? null);
		else if (type.__luna) {
			reader = f;
			try {
				out = f.root.lower(type.__luna, w.props, type.displayName, f);
			} finally {
				reader = null;
			}
			w.changed = true;
		} else out = callFunction(f, type, w.props, undefined);
		// It ran for an update that came to nothing: what it had drawn stays.
		if (same && !w.changed) {
			for (const h of w.state ?? NONE) if (h.taken) h.q.list.splice(0, h.taken);
			return bail(f);
		}
		return reconcile(f, out);
	};
	const updater = {
		enqueueSetState(inst, partial, callback) {
			enqueue(inst, { partial, callback, force: false });
		},
		enqueueReplaceState(inst, partial, callback) {
			enqueue(inst, { partial, callback, force: false, replace: true });
		},
		enqueueForceUpdate(inst, callback) {
			enqueue(inst, { partial: null, callback, force: true });
		},
	};
	// The place in the tree an instance has. Kept off the instance: its place
	// leads to the whole tree, which runs as the plugin that drew it.
	const placeOf = L.notes();
	const enqueue = (inst, u) => {
		const f = placeOf.of(inst);
		if (!f || f.gone) return;
		(f.queue ??= []).push(u);
		schedule(f);
	};
	const takeQueue = (f, inst, state, props) => {
		const w = f.w;
		const list = f.queue ?? NONE;
		let force = false;
		for (let i = w.taken; i < list.length; i++) {
			const u = list[i];
			if (u.force) force = true;
			else {
				const patch = typeof u.partial === "function" ? u.partial.call(inst, state, props) : u.partial;
				if (u.replace) state = patch;
				else if (patch !== null && patch !== undefined) state = Object.assign({}, state, patch);
			}
			if (typeof u.callback === "function") (w.calls ??= []).push(u.callback);
		}
		w.taken = list.length;
		return [state, force];
	};
	const classProps = (C, given) => {
		const props = withoutRef(given);
		return C.defaultProps ? withDefaults(C, props === given ? { ...given } : props) : props;
	};
	const beginClass = (f) => {
		const w = f.w;
		const C = f.type;
		const props = f.mounted && w.props === f.props && f.node?.__props !== undefined ? f.node.__props : classProps(C, w.props);
		reader = f;
		let context;
		try {
			context = typeof C.contextType === "object" && C.contextType !== null ? readContext(C.contextType) : NO_REFS;
		} finally {
			reader = null;
		}
		let inst = f.node;
		const derive = (state) => {
			if (typeof C.getDerivedStateFromProps !== "function") return state;
			const patch = C.getDerivedStateFromProps(props, state);
			return patch === null || patch === undefined ? state : Object.assign({}, state, patch);
		};
		const modern = typeof C.getDerivedStateFromProps === "function" || typeof inst?.getSnapshotBeforeUpdate === "function";
		if (inst === null || f.crashed) {
			inst = new C(props, context);
			f.node = inst;
			w.did = true;
			w.isNew = true;
			inst.updater = updater;
			placeOf.set(inst, f);
			inst.props = props;
			inst.context = context;
			inst.refs = NO_REFS;
			let state = derive(inst.state ?? null);
			inst.state = state;
			if (typeof C.getDerivedStateFromProps !== "function" && typeof inst.getSnapshotBeforeUpdate !== "function") {
				inst.componentWillMount?.();
				inst.UNSAFE_componentWillMount?.();
				if (inst.state !== state) state = inst.state;
			}
			[state] = takeQueue(f, inst, state, props);
			inst.state = w.state = state;
		} else {
			const oldState = f.mounted ? f.state : inst.state;
			const kept = f.mounted ? (inst.__props ?? classProps(C, f.props)) : props;
			inst.props = kept;
			inst.state = oldState;
			if (!modern && (kept !== props || inst.context !== context) && w.props !== f.props) {
				inst.componentWillReceiveProps?.(props, context);
				inst.UNSAFE_componentWillReceiveProps?.(props, context);
				if (inst.state !== oldState) (f.queue ??= []).push({ partial: inst.state, replace: true, callback: null, force: false });
			}
			let [state, force] = takeQueue(f, inst, oldState, props);
			const errors = [...(f.caught ?? NONE), ...(w.failed === null ? NONE : [w.failed])];
			for (const { err, stack } of errors) {
				if (typeof C.getDerivedStateFromError === "function") state = Object.assign({}, state, C.getDerivedStateFromError(err));
				(w.calls ??= []).push(() => (f.root.onCaught ?? console.error)(err, { componentStack: stack }));
				if (typeof inst.componentDidCatch === "function") w.calls.push(() => inst.componentDidCatch(err, { componentStack: stack }));
				force = true;
			}
			if (force || w.props !== f.props || state !== oldState || !f.mounted || contextMoved(f)) state = derive(state);
			let draw = force || !f.mounted;
			if (!draw && (w.props !== f.props || state !== oldState || contextMoved(f))) {
				if (contextMoved(f)) draw = true;
				else if (typeof inst.shouldComponentUpdate === "function") draw = !!inst.shouldComponentUpdate(props, state, context);
				else if (C.prototype?.isPureReactComponent) draw = !sameObject(kept, props) || !sameObject(oldState, state);
				else draw = true;
			}
			if (draw && f.mounted) {
				if (!modern) {
					inst.componentWillUpdate?.(props, state, context);
					inst.UNSAFE_componentWillUpdate?.(props, state, context);
				}
				w.did = true;
				w.prevProps = kept;
				w.prevState = oldState;
			}
			inst.props = props;
			inst.state = w.state = state;
			inst.context = context;
			if (!draw) {
				const { deps } = w;
				const down = bail(f);
				w.state = state;
				w.deps = deps;
				w.newProps = props;
				return down;
			}
			if (errors.length) {
				w.newProps = props;
				return reconcile(f, typeof C.getDerivedStateFromError === "function" ? inst.render() : null, true);
			}
		}
		w.newProps = props;
		return reconcile(f, inst.render());
	};
	const beginSuspense = (f) => {
		const w = f.w;
		const shown = f.kids.find((k) => k.key === "shown");
		const wait = f.kids.find((k) => k.key === "wait");
		const kids = [];
		w.state = { suspended: w.suspended };
		w.dels = null;
		if (w.suspended) {
			// What was on screen stays as it is, out of sight.
			if (shown) addKid(f, w, kids, shown, shown.props, 0, true).skip = true;
			addKid(f, w, kids, wait ?? new Fiber(FRAG, null, "wait", f), w.props.fallback, 1, !!wait);
		} else {
			addKid(f, w, kids, shown ?? new Fiber(FRAG, null, "shown", f), w.props.children, 0, !!shown);
			if (wait) w.dels = [wait];
		}
		w.kids = kids;
		return true;
	};
	const begin = (f) => {
		const w = f.w;
		w.atDone = done.length;
		w.atBegun = begun.length;
		w.atCtx = ctxStack.length;
		begun.push(f);
		if (w.skip) {
			w.bail = true;
			w.kids = f.kids;
			w.state = f.state;
			w.deps = f.deps;
			return false;
		}
		if (w.crashed) return reconcile(f, f.root.fallback(f, w.props, w.error, w.crashed), true);
		if (f.mounted && w.props === f.props && f.dirty === 0 && f.caught === null && w.failed === null && !w.suspended && !(f.tag === SUSP && f.state?.suspended && f.kidDirty !== 0) && !contextMoved(f)) return bail(f);
		switch (f.tag) {
			case FUNC:
				return beginFunction(f);
			case CLASS:
				return beginClass(f);
			case HOST:
				return reconcile(f, hostKids(f.type, w.props));
			case TEXT:
				return false;
			case FRAG:
				return reconcile(f, isElementType(f.type) ? w.props.children : w.props);
			case ROOT:
			case PORT:
				return reconcile(f, w.props);
			case CTX: {
				const ctx = contextOf(f.type);
				pushContext(ctx, w.props.value);
				if (f.mounted && !Object.is(f.props.value, w.props.value)) markReaders(f, ctx, f.root.stamp);
				return reconcile(f, w.props.children);
			}
			case READ: {
				reader = f;
				try {
					return reconcile(f, w.props.children?.(readContext(f.type)));
				} finally {
					reader = null;
				}
			}
			case ACT:
				return reconcile(f, w.props.children);
			case SUSP:
				return beginSuspense(f);
			case WRAP: {
				const { type } = f;
				if (type.$$typeof === LAZY) {
					const T = type._init(type._payload);
					return reconcile(f, mkElement(T, null, withDefaults(T, { ...w.props })));
				}
				// Against the props it was last drawn with, not the last it got.
				if (f.mounted && !f.crashed && (type.compare ?? sameObject)(f.state, w.props) && f.state.ref === w.props.ref) return bail(f);
				w.state = w.props;
				return reconcile(f, mkElement(type.type, null, withDefaults(type.type, { ...w.props })));
			}
			case BAD:
				throw new Error(`Element type is invalid: expected a string (for built-in components) or a class/function (for composite components) but got: ${f.type === null ? "null" : typeof f.type}.`);
			default:
				return false;
		}
	};
	const isElementType = (type) => type !== null;
	const isWords = (c) => typeof c === "string" || typeof c === "number" || typeof c === "bigint";
	// An element whose only child is words holds them itself, as its markup
	// or a `<textarea>` its value: none of them have children of ours.
	const hostKids = (type, props) => (isWords(props.children) || type === "textarea" || type === "noscript" || props.dangerouslySetInnerHTML?.__html !== undefined ? null : props.children);
	const complete = (f) => {
		const w = f.w;
		popContexts(w.atCtx);
		if (f.node === null) {
			if (f.tag === HOST) {
				f.node = f.root.host.create(f, w.props);
				for (const n of nodesOf(f, w.kids)) f.node.appendChild(n);
				f.root.host.created?.(f, w.props);
			} else if (f.tag === TEXT) f.node = f.root.host.text(w.props);
		}
		done.push(f);
	};
	// The nodes a part of the tree puts into its parent's.
	const nodesOf = (f, kids) => {
		const out = [];
		const walk = (list) => {
			for (const k of list) {
				if (k.tag === HOST || k.tag === TEXT) {
					if (k.tag === TEXT || !k.away) out.push(k.node);
				} else if (k.tag !== PORT) walk(k.w !== null ? k.w.kids : k.kids);
			}
		};
		walk(kids);
		return out;
	};
	const rewind = (f) => {
		const w = f.w;
		for (let i = begun.length - 1; i > w.atBegun; i--) {
			const x = begun[i];
			if (x.w === null) continue;
			for (const k of x.w.kids) if (k !== f) k.w = null;
			x.w = null;
		}
		for (const k of w.kids) k.w = null;
		begun.length = w.atBegun;
		done.length = w.atDone;
		popContexts(w.atCtx);
		w.kids = NONE;
		w.dels = null;
		w.deps = null;
		w.bail = false;
		w.calls = null;
		w.waits = null;
		w.taken = 0;
	};
	const pings = new WeakMap();
	const retry = (f, thenable) => {
		let set = pings.get(f);
		if (!set) pings.set(f, (set = new WeakSet()));
		if (set.has(thenable)) return;
		set.add(thenable);
		const ping = () => {
			set.delete(thenable);
			if (!f.gone && !f.root.dead) schedule(f, true);
		};
		thenable.then(ping, ping);
	};
	const isBoundary = (f) => f.tag === CLASS && (typeof f.type.getDerivedStateFromError === "function" || typeof f.node?.componentDidCatch === "function");
	// `f` threw. A promise shows the nearest Suspense's fallback until it
	// settles, an error goes to the nearest boundary; the one found begins
	// again.
	const unwind = (f, err) => {
		const thenable = err instanceof Suspended ? err.thenable : isThenable(err) ? err : null;
		if (thenable !== null) {
			if (f.w.waits !== null) f.root.waits.set(spotOf(f), f.w.waits);
			for (let p = f.parent; p !== null; p = p.parent)
				if (p.tag === SUSP && !p.w.suspended) {
					// A transition does not hide what is on screen.
					if (f.root.patient && p.mounted && !p.state.suspended) break;
					rewind(p);
					p.w.suspended = true;
					retry(p, thenable);
					return p;
				}
			rewind(f.root.top);
			retry(f.root.top, thenable);
			return null;
		}
		for (let p = f.parent; p !== null; p = p.parent)
			if (isBoundary(p) && p.w.failed === null) {
				const stack = stackOf(f);
				rewind(p);
				p.w.failed = { err, stack };
				return p;
			}
		// Nobody catches it. React empties the whole root; here only the
		// component that threw goes, and the root's `fallback` says what
		// takes its place: a plugin's panel is worth more without one part
		// than gone.
		const { crashed } = f.w;
		rewind(f);
		f.w.crashed = crashed ? 2 : 1;
		f.w.error = err;
		if (!crashed) f.root.uncaught(f, err, stackOf(f));
		return f;
	};
	const renderTree = (root) => {
		const { top } = root;
		top.w = new Work(root.element, 0, 0);
		let f = top;
		for (;;) {
			let down = false;
			let threw = null;
			try {
				down = begin(f);
				if (!down) complete(f);
			} catch (err) {
				threw = { err };
			}
			if (threw !== null) {
				f = unwind(f, threw.err);
				if (f === null) return false;
				continue;
			}
			if (down) {
				f = f.w.kids[0];
				continue;
			}
			for (;;) {
				if (f === top) return true;
				const next = f.parent.w.kids[f.w.index + 1];
				if (next !== undefined) {
					f = next;
					break;
				}
				f = f.parent;
				complete(f);
			}
		}
	};

	// ---- the second half: put it on screen
	const guard = (f, fn) => {
		try {
			return fn();
		} catch (err) {
			for (let p = f.parent; p !== null; p = p.parent)
				if (isBoundary(p) && !p.gone) {
					(p.caught ??= []).push({ err, stack: stackOf(f) });
					schedule(p);
					return undefined;
				}
			f.root.uncaught(f, err, stackOf(f));
			return undefined;
		}
	};
	const setRef = (f, value, props = f.props) => {
		const ref = props?.ref;
		if (ref === null || ref === undefined) return;
		guard(f, () => {
			if (typeof ref === "function") {
				if (value === null && typeof f.stopRef === "function") {
					const stop = f.stopRef;
					f.stopRef = undefined;
					stop();
				} else {
					const stop = ref(value);
					f.stopRef = value === null ? undefined : stop;
				}
			} else if (typeof ref === "object") ref.current = value;
		});
	};
	// With the props and state it was on screen with: a render that was
	// given up may have left newer ones there.
	const unmountClass = (f, { props, state } = f) => {
		const inst = f.node;
		if (typeof inst?.componentWillUnmount !== "function") return;
		inst.props = classProps(f.type, props);
		inst.state = state;
		guard(f, () => inst.componentWillUnmount());
	};
	const cleanup = (f, h) => {
		const stop = h.inst.cleanup;
		h.inst.cleanup = undefined;
		if (typeof stop === "function") guard(f, stop);
	};
	const start = (f, h) => guard(f, () => {
		const stop = h.create();
		h.inst.cleanup = typeof stop === "function" ? stop : undefined;
	});
	const hooksOf = (f) => (f.tag === FUNC && f.state !== null ? f.state : NONE);
	// Whether `f` keeps its child `k` out of sight.
	const hides = (f, k) => (f.tag === ACT && f.props.mode === "hidden") || (f.tag === SUSP && f.state.suspended && k.key === "shown");
	const isHostParent = (f) => f.tag === HOST || f.tag === ROOT || f.tag === PORT;
	const intoOf = (f) => (f.tag === HOST ? f.node : f.tag === PORT ? f.type : f.root.container);
	const hostSibling = (f) => {
		let n = f;
		next: for (;;) {
			while (n.index + 1 >= n.parent.kids.length) {
				n = n.parent;
				if (n.parent === null || isHostParent(n)) return null;
			}
			n = n.parent.kids[n.index + 1];
			while (n.tag !== HOST && n.tag !== TEXT) {
				if (n.w?.placed || n.tag === PORT || n.kids.length === 0) continue next;
				n = n.kids[0];
			}
			if (!n.w?.placed && !n.away) return n.node;
		}
	};
	const place = (f) => {
		let p = f.parent;
		while (!isHostParent(p)) p = p.parent;
		const into = intoOf(p);
		const next = hostSibling(f);
		for (const n of f.tag === HOST || f.tag === TEXT ? (f.away ? NONE : [f.node]) : f.tag === PORT ? NONE : nodesOf(f, f.kids)) {
			if (next !== null && next.parentNode === into) into.insertBefore(n, next);
			else into.appendChild(n);
		}
		f.w.placed = false;
	};
	const takeOut = (f) => {
		if (f.tag !== HOST && f.tag !== TEXT) for (const n of nodesOf(f, f.kids)) n.parentNode?.removeChild(n);
		else if (!f.stays) f.node.parentNode?.removeChild(f.node);
	};
	// A part of the tree goes: its cleanups from the top down while its nodes
	// are still there, then the nodes.
	const unmountTree = (top, root) => {
		const portals = [];
		const todo = [top];
		while (todo.length) {
			const f = todo.pop();
			f.gone = true;
			if (f.tag === FUNC) {
				for (const h of hooksOf(f)) if (h.phase === INSERTION) cleanup(f, h);
				for (const h of hooksOf(f)) if (h.phase === LAYOUT) cleanup(f, h);
				for (const h of hooksOf(f)) if (h.phase === PASSIVE && h.inst.cleanup !== undefined) root.leaving.push([f, h]);
			} else if (f.tag === CLASS && !f.crashed && !f.unseen) {
				setRef(f, null);
				unmountClass(f);
			} else if (f.tag === HOST) {
				if (!f.unseen) setRef(f, null);
				if (f.away) portals.push(f);
			} else if (f.tag === PORT) portals.push(f);
			for (let i = f.kids.length - 1; i >= 0; i--) todo.push(f.kids[i]);
		}
		if (top.tag !== PORT) takeOut(top);
		for (const p of portals) {
			takeOut(p);
			if (p.tag === PORT) root.host.portalGone?.(p);
		}
	};
	// Suspense and Activity: what goes out of sight loses its layout effects
	// and refs (Activity: all its effects) and gets them back when it returns.
	const vanish = (f, all) => {
		const had = !f.unseen && !f.crashed && !f.w?.first;
		f.unseen = true;
		if (all) f.off = true;
		for (const h of hooksOf(f)) {
			if (h.phase === LAYOUT) cleanup(f, h);
			else if (all && h.phase === PASSIVE && h.inst.cleanup !== undefined) f.root.leaving.push([f, h]);
		}
		if (had && (f.tag === HOST || f.tag === CLASS) && !f.w?.newRef) setRef(f, null);
		if (had && f.tag === CLASS) unmountClass(f);
		for (const k of f.kids) if (all ? !k.off : !k.unseen) vanish(k, all);
	};
	const appear = (f) => {
		for (const k of f.kids) if (k.unseen && !hides(f, k)) appear(k);
		const { off, w } = f;
		f.unseen = f.off = false;
		if (f.crashed) return;
		for (const h of hooksOf(f)) {
			if (h.phase === LAYOUT) start(f, h);
			else if (off && h.phase === PASSIVE) f.root.entering.push([f, h]);
		}
		if (f.tag === CLASS) {
			guard(f, () => f.node.componentDidMount?.());
			for (const call of w?.calls ?? NONE) guard(f, () => call.call(f.node));
		} else if (f.tag === HOST && w?.first) guard(f, () => f.root.host.mounted?.(f));
		if (f.tag === HOST || f.tag === CLASS) setRef(f, f.node);
	};
	const setHidden = (f, on) => {
		for (const k of f.kids) {
			if (!on && hides(f, k)) continue;
			if (k.tag !== HOST && k.tag !== TEXT) setHidden(k, on);
			else if (!k.away) f.root.host.hide(k.node, on, k.props);
		}
	};
	const mutate = (f) => {
		const { w } = f;
		const { old, root } = { old: w.old, root: f.root };
		if (w.placed) place(f);
		if (w.crashed && old !== null) {
			for (const h of f.tag === FUNC && old.state !== null ? old.state : NONE) if (h.inst !== undefined) cleanup(f, h);
			if (f.tag === CLASS && !old.crashed && !f.unseen) {
				setRef(f, null, old.props);
				unmountClass(f, old);
			}
		} else if ((f.tag === HOST || f.tag === CLASS) && old !== null && old.props.ref !== f.props.ref) {
			if (!old.crashed && !f.unseen) setRef(f, null, old.props);
			w.newRef = true;
		}
		// What came into a hidden part since is hidden too.
		if (f.tag === ACT && f.props.mode === "hidden") setHidden(f, true);
		if (f.key === "shown" && f.parent.tag === SUSP && !w.first) {
			const hidden = f.parent.state.suspended;
			if ((f.parent.w.old?.state?.suspended ?? false) !== hidden) {
				setHidden(f, hidden);
				if (hidden && !f.unseen) vanish(f, false);
				else if (!hidden) w.back = [f];
			}
		}
		if (w.bail) return;
		switch (f.tag) {
			case FUNC:
				for (const h of hooksOf(f)) if (h.run && h.phase === INSERTION) cleanup(f, h);
				for (const h of hooksOf(f)) if (h.run && h.phase === INSERTION) start(f, h);
				for (const h of hooksOf(f)) if (h.run && h.phase === LAYOUT) cleanup(f, h);
				for (const h of hooksOf(f)) if (h.run && h.phase === PASSIVE && h.inst.cleanup !== undefined) root.leaving.push([f, h]);
				break;
			case HOST:
				if (old !== null) root.host.update(f, old.props, f.props);
				break;
			case TEXT:
				if (old !== null && old.props !== f.props) f.node.data = f.props;
				break;
			case PORT:
				if (w.first) root.host.portal?.(f);
				break;
			case ACT: {
				const hidden = f.props.mode === "hidden";
				if (old === null || (old.props.mode === "hidden") === hidden) break;
				if (!hidden) {
					setHidden(f, false);
					w.back = f.kids;
				} else for (const k of f.kids) if (!k.off) vanish(k, true);
				break;
			}
			default:
		}
	};
	const layout = (f) => {
		const { w } = f;
		if (w.back && !(f.tag === ACT ? f : f.parent).unseen) for (const k of w.back) if (k.unseen) appear(k);
		if (f.crashed || (f.unseen && f.tag !== FUNC)) return;
		if (f.tag === CLASS) {
			const inst = f.node;
			if (w.did) {
				if (w.isNew) guard(f, () => inst.componentDidMount?.());
				else guard(f, () => inst.componentDidUpdate?.(w.prevProps, w.prevState, w.snap));
			}
			for (const call of w.calls ?? NONE) guard(f, () => call.call(inst));
			if (w.isNew || w.newRef) setRef(f, inst);
			return;
		}
		if (w.bail) return;
		if (f.tag === FUNC) {
			for (const h of hooksOf(f)) {
				if (h.store !== undefined) {
					h.store.value = h.value;
					h.store.get = h.get;
					if (storeMoved(h.store)) schedule(f);
				}
				if (h.late) {
					L.internalTimeout(() => {
						if (f.gone) return;
						f.late = true;
						calmly(() => schedule(f));
					}, 0);
				}
				if (h.run && h.phase === LAYOUT && !f.unseen) start(f, h);
			}
			if (!f.off) for (const h of hooksOf(f)) if (h.run && h.phase === PASSIVE) f.root.entering.push([f, h]);
		} else if (f.tag === HOST) {
			if (w.first) guard(f, () => f.root.host.mounted?.(f));
			if (w.first || w.newRef) setRef(f, f.node);
		}
	};
	const commit = (root, stamp) => {
		const list = done;
		const started = begun;
		root.committing = true;
		for (const f of list) if (f.tag === CLASS && f.w.did && !f.w.isNew && typeof f.node.getSnapshotBeforeUpdate === "function") f.w.snap = guard(f, () => f.node.getSnapshotBeforeUpdate(f.w.prevProps, f.w.prevState));
		if (!root.drawn) {
			root.drawn = true;
			root.host.clear?.(root.container);
		}
		for (const f of list) {
			const { w } = f;
			w.first = !f.mounted;
			w.old = f.mounted ? { props: f.props, state: f.state, crashed: f.crashed } : null;
			f.props = w.props;
			f.state = w.crashed ? null : w.state;
			f.kids = w.kids;
			f.deps = w.deps;
			f.slot = w.slot;
			f.index = w.index;
			f.mounted = true;
			if (w.skip) continue;
			if (f.dirty !== 0 && f.dirty <= stamp) f.dirty = 0;
			if (f.kidDirty !== 0 && f.kidDirty <= stamp) f.kidDirty = 0;
			if (w.bail && f.tag !== CLASS) continue;
			f.crashed = w.crashed !== 0;
			if (f.tag === FUNC) {
				f.late = false;
				for (const h of hooksOf(f)) {
					if (h.event) h.event.fn = h.next;
					if (h.q === undefined) continue;
					if (h.taken) h.q.list.splice(0, h.taken);
					h.taken = 0;
					h.q.value = h.value;
				}
			} else if (f.tag === CLASS) {
				if (w.taken) f.queue.splice(0, w.taken);
				f.caught = null;
				if (w.newProps !== undefined && f.node !== null) Object.defineProperty(f.node, "__props", { value: w.newProps, configurable: true, writable: true });
			}
		}
		for (const f of list) if (f.tag === HOST && f.w.old !== null && !f.w.bail) root.host.emptied?.(f, f.w.old.props, f.props);
		// Of each place first what it loses goes, then its children change,
		// then the place itself.
		let next = 0;
		for (let i = 0; i < list.length; i++) {
			for (; next < started.length && started[next].w.atDone <= i; next++) for (const d of started[next].w.dels ?? NONE) unmountTree(d, root);
			mutate(list[i]);
		}
		for (const f of list) layout(f);
		for (const f of list) {
			if (!f.w.bail) for (const h of hooksOf(f)) if (h.run) h.run = false;
			f.w = null;
		}
		root.committing = false;
	};

	// ---------------------------------------------------------------- when
	let stampSeq = 0;
	let discrete = 0;
	const syncRoots = new Set();
	const schedule = (f, waited) => {
		const stamp = ++stampSeq;
		f.dirty = stamp;
		let p = f;
		while (p.parent !== null) {
			p = p.parent;
			p.kidDirty = stamp;
		}
		if (p.tag !== ROOT) return;
		if (!waited) p.root.news = stamp;
		if (!waited && !calm) p.root.hasty = true;
		request(p.root);
	};
	const request = (root) => {
		if (root.dead) return;
		root.due = true;
		if (root.working) {
			if (discrete > 0) root.hurry = true;
			return;
		}
		if (discrete > 0) {
			if (syncRoots.size === 0) queueMicrotask(flushSyncRoots);
			syncRoots.add(root);
			return;
		}
		if (root.queued) return;
		root.queued = true;
		// A tree that keeps setting state from its own effects gives way to
		// everything else after a while.
		L.internalTimeout(
			() => {
				root.queued = false;
				flush(root, false);
			},
			root.streak > 50 ? 16 : 0,
		);
	};
	const flushSyncRoots = () => {
		const list = [...syncRoots];
		syncRoots.clear();
		for (const root of list) flush(root, true);
	};
	const runEffects = (root) => {
		if (root.leaving.length === 0 && root.entering.length === 0) return;
		const { leaving, entering } = root;
		root.leaving = [];
		root.entering = [];
		// Nothing is drawn before all of them ran, whatever they ask for.
		root.working = true;
		try {
			for (const [f, h] of leaving) cleanup(f, h);
			for (const [f, h] of entering) if (!f.gone) start(f, h);
		} finally {
			root.working = false;
		}
	};
	// The components, their effects and their cleanups run as the plugin that
	// made the root. How is kept off the root, as whose it is.
	const runOf = L.notes();
	const flush = (root, sync) => {
		if (!root.working && !root.dead) runOf.of(root)(() => flushNow(root, sync));
	};
	const flushNow = (root, sync) => {
		runEffects(root);
		const { due } = root;
		let later = false;
		let n = 0;
		while (root.due && !root.dead) {
			if (++n > 50) {
				root.due = false;
				root.uncaught(root.top, new Error("Maximum update depth exceeded. This can happen when a component calls setState inside useLayoutEffect or componentDidUpdate. React limits the number of nested updates to prevent infinite loops."), "");
				break;
			}
			root.due = root.hurry = false;
			runEffects(root);
			draw(root);
			if (!sync || root.due) continue;
			runEffects(root);
			// What these ask for waits its turn, as after any other render.
			later = root.due && !root.hurry && !root.dying;
			if (later) break;
		}
		if (later) request(root);
		if (due) root.onSettled?.(false);
		if (root.leaving.length || root.entering.length) laterEffects(root);
		if (root.dying && !root.due) root.dead = true;
	};
	const laterEffects = (root) => {
		if (root.effectsQueued) return;
		root.effectsQueued = true;
		L.internalTimeout(() => {
			root.effectsQueued = false;
			if (root.working) return;
			const { due } = root;
			runOf.of(root)(() => runEffects(root));
			root.streak = root.due && !due ? root.streak + 1 : 0;
			if (!root.due) root.onSettled?.(true);
			else if (root.hurry || root.dying) flush(root, true);
			else request(root);
		}, 0);
	};
	const draw = (root) => {
		const saved = [done, begun, ctxStack];
		done = [];
		begun = [];
		ctxStack = [];
		root.working = true;
		if (root.news > root.stamp) root.waits.clear();
		root.stamp = stampSeq;
		root.patient = !root.hasty;
		root.hasty = false;
		try {
			if (renderTree(root)) commit(root, root.stamp);
			else root.top.w = null;
		} catch (err) {
			popContexts(0);
			for (const f of begun) f.w = null;
			root.committing = false;
			L.reportError(err);
		} finally {
			root.working = false;
			[done, begun, ctxStack] = saved;
		}
	};
	const batch = (fn) => {
		discrete++;
		try {
			return fn();
		} finally {
			discrete--;
		}
	};
	const flushSync = (fn) => {
		try {
			return fn === undefined ? undefined : batch(fn);
		} finally {
			flushSyncRoots();
		}
	};
	// `host` makes and changes the nodes, `lower` turns a `@luna/ui` or MUI
	// component into plain elements, `fallback` is what a component that threw
	// leaves behind, and `onSettled` hears of every change that is through
	// (`true`: of effects alone).
	const createTree = (container, { host, lower, fallback, plugin = L.currentPlugin(), run = (fn) => L.dom.runAs(plugin, fn), onCaught, onUncaught, onSettled, prefix = "" }) => {
		const root = {
			container,
			host,
			lower,
			fallback,
			onCaught,
			onSettled,
			prefix,
			uncaught: (f, err, stack) => (onUncaught ? onUncaught(err, { componentStack: stack }) : L.reportError(err)),
			top: null,
			element: null,
			stamp: 0,
			news: 0,
			waits: new Map(),
			hasty: false,
			patient: false,
			due: false,
			queued: false,
			effectsQueued: false,
			working: false,
			hurry: false,
			committing: false,
			drawn: false,
			dying: false,
			dead: false,
			streak: 0,
			leaving: [],
			entering: [],
		};
		L.setOwner(root, plugin);
		runOf.set(root, run);
		root.top = new Fiber(ROOT, null, null, null);
		root.top.root = root;
		root.top.mounted = true;
		root.top.props = null;
		return {
			root,
			render(element) {
				if (root.dying) throw new Error("Cannot update an unmounted root.");
				root.element = element;
				schedule(root.top);
			},
			unmount() {
				if (root.dying) return;
				root.dying = true;
				root.element = null;
				schedule(root.top);
				flush(root, true);
			},
		};
	};

	const React = {
		Activity: ACTIVITY,
		Children,
		Component,
		Fragment: FRAGMENT,
		Profiler: PROFILER,
		PureComponent,
		StrictMode: STRICT,
		Suspense: SUSPENSE,
		__COMPILER_RUNTIME: { __proto__: null, c: (size) => useMemoCache(size) },
		cache,
		cacheSignal: () => null,
		cloneElement,
		createContext,
		createElement,
		createRef,
		forwardRef,
		isValidElement,
		lazy,
		memo,
		startTransition,
		unstable_useCacheRefresh: () => useCallback(() => {}, []),
		use,
		useActionState,
		useCallback,
		useContext,
		useDebugValue,
		useDeferredValue,
		useEffect,
		useEffectEvent,
		useId,
		useImperativeHandle,
		useInsertionEffect,
		useLayoutEffect,
		useMemo,
		useOptimistic,
		useReducer,
		useRef,
		useState,
		useSyncExternalStore,
		useTransition,
		version: VERSION,
	};
	// React's shared internals, read by libraries bundled with their own
	// React pieces: `H` the hooks (they throw outside a component's body).
	React.__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE = {
		H: { readContext, use, useActionState, useCacheRefresh: () => () => {}, useCallback, useContext, useDebugValue, useDeferredValue, useEffect, useEffectEvent, useFormState: useActionState, useHostTransitionStatus: () => null, useId, useImperativeHandle, useInsertionEffect, useLayoutEffect, useMemo, useMemoCache, useOptimistic, useReducer, useRef, useState, useSyncExternalStore, useTransition },
		A: null,
		T: null,
		S: (transition, returnValue) => void [transition, returnValue],
	};
	React.default = React;
	const jsxRuntime = { Fragment: FRAGMENT, jsx, jsxs: jsx, jsxDEV: jsx };
	jsxRuntime.default = jsxRuntime;
	L.react = { React, jsxRuntime };
	L.reactCore = { ACT, FRAGMENT, FUNC, HOST, MEMO, PORT, PORTAL, ROOT, STRICT, SUSP, TEXT, VERSION, WRAP, batch, createTree, currentFiber: () => cur, flushSync, isElement: isValidElement, isWords, nameOf, readContext, runTransition, schedule };
})();
