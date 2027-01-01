// React, as plugins draw their settings and their parts of the page with it.
// The answers in react.json are those of the React in TIDAL's desktop app (19)
// in Microsoft Edge.
// Waits are longer the second time a case runs (run.js).
let pace = 1;
const wait = (ms = 40) => new Promise((r) => setTimeout(r, ms * pace));
const cases = {};
const mount = async (x, el) => {
	const c = document.createElement("div");
	document.body.appendChild(c);
	const root = x.ReactDOMClient.createRoot(c);
	root.render(el);
	await wait();
	return { c, root };
};
const fire = (el, type, init = {}, C = Event) => el.dispatchEvent(
	new C(type, { bubbles: true, cancelable: true, ...init })
);
const setVal = (el, v) => {
	const p = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement : el instanceof HTMLSelectElement ? HTMLSelectElement : HTMLInputElement;
	const d = Object.getOwnPropertyDescriptor(p.prototype, "value");
	d?.set ? d.set.call(el, v) : el.value = v;
};
cases.state_and_updater = async ({ React: R, ...x }) => {
	let set;
	const A = () => {
		const [n, s] = R.useState(() => 1);
		set = s;
		return R.createElement("b", null, n);
	};
	const { c } = await mount(x, R.createElement(A));
	set(5);
	set((v) => v + 1);
	set((v) => v + 1);
	await wait();
	return c.innerHTML;
};
cases.batching_reads_old_state = async ({ React: R, ...x }) => {
	const log = [];
	let inst;
	class A extends R.Component {
		constructor(p) {
			super(p);
			this.state = { n: 0 };
			inst = this;
		}
		render() {
			log.push("render" + this.state.n);
			return this.state.n;
		}
	}
	const { c } = await mount(x, R.createElement(A));
	inst.setState({ n: inst.state.n + 1 });
	inst.setState({ n: inst.state.n + 1 }, () => log.push("cb" + c.textContent));
	log.push("after" + inst.state.n);
	await wait();
	inst.setState((s, p) => ({ n: s.n + 10 }));
	inst.setState((s) => ({ n: s.n + 10 }));
	await wait();
	return [log, c.textContent];
};
cases.class_lifecycle = async ({ React: R, ...x }) => {
	const log = [];
	let up;
	class A extends R.Component {
		static getDerivedStateFromProps(p, s) {
			log.push(`gdsfp ${p.v} ${s.v ?? "-"}`);
			return { v: p.v };
		}
		constructor(p) {
			super(p);
			this.state = {};
			log.push("ctor");
		}
		shouldComponentUpdate(np, ns) {
			log.push(`scu ${this.props.v}->${np.v}`);
			return np.v !== 3;
		}
		getSnapshotBeforeUpdate(pp, ps) {
			log.push(`snap ${pp.v} ${ps.v}`);
			return "S";
		}
		componentDidMount() {
			log.push("mount");
		}
		componentDidUpdate(pp, ps, snap) {
			log.push(`update ${pp.v} ${ps.v} ${this.state.v} ${snap}`);
		}
		componentWillUnmount() {
			log.push("unmount");
		}
		render() {
			log.push("render " + this.props.v);
			return R.createElement("i", null, this.props.v);
		}
	}
	const P = () => {
		const [v, s] = R.useState(1);
		up = s;
		return v === 4 ? null : R.createElement(A, { v });
	};
	const { c } = await mount(x, R.createElement(P));
	up(2);
	await wait();
	up(3);
	await wait();
	log.push(c.innerHTML);
	up(4);
	await wait();
	log.push(c.innerHTML);
	return log;
};
cases.did_update_on_set_state = async ({ React: R, ...x }) => {
	const log = [];
	let i;
	class A extends R.Component {
		state = { a: 1, b: 2 };
		componentDidUpdate(pp, ps) {
			log.push([ps.a, this.state.a, ps.b, pp === this.props]);
		}
		render() {
			i = this;
			return this.state.a + "/" + this.state.b;
		}
	}
	const { c } = await mount(x, R.createElement(A));
	i.setState({ a: 9 });
	await wait();
	i.forceUpdate();
	await wait();
	i.setState(null);
	await wait();
	return [log, c.textContent];
};
cases.context_type_class = async ({ React: R, ...x }) => {
	const C = R.createContext("def");
	class A extends R.Component {
		static contextType = C;
		render() {
			return "ctx:" + this.context;
		}
	}
	const { c } = await mount(
		x,
		[
			R.createElement(A, { key: 1 }),
			R.createElement(C.Provider, { value: "given", key: 2 }, R.createElement(A))
		]
	);
	return c.innerHTML;
};
cases.context_as_provider = async ({ React: R, ...x }) => {
	const C = R.createContext("def");
	const A = () => R.useContext(C);
	const { c } = await mount(x, R.createElement(C, { value: "v19" }, R.createElement(A)));
	return c.innerHTML;
};
cases.context_consumer = async ({ React: R, ...x }) => {
	const C = R.createContext("def");
	const { c } = await mount(
		x,
		R.createElement(
			C.Provider, { value: "p" },
			R.createElement(C.Consumer, null, (v) => R.createElement("u", null, v))
		)
	);
	return c.innerHTML;
};
cases.context_updates_through_memo = async ({ React: R, ...x }) => {
	const C = R.createContext(0);
	let set, n = 0;
	const A = () => {
		n++;
		return R.useContext(C);
	};
	const M = R.memo(() => R.createElement(A));
	const P = () => {
		const [v, s] = R.useState(1);
		set = s;
		return R.createElement(C.Provider, { value: v }, R.createElement(M));
	};
	const { c } = await mount(x, R.createElement(P));
	set(2);
	await wait();
	return [c.innerHTML, n];
};
cases.use_context_and_promise = async ({ React: R, ...x }) => {
	const C = R.createContext("ctx");
	const p = new Promise((r) => setTimeout(() => r("data"), 60));
	const A = () => R.use(C) + ":" + R.use(p);
	const { c } = await mount(
		x, R.createElement(R.Suspense, { fallback: "wait" }, R.createElement(A))
	);
	const first = c.innerHTML;
	await wait(500);
	return [first, c.innerHTML];
};
cases.suspense_thrown_promise = async ({ React: R, ...x }) => {
	let done = false, p;
	const A = () => {
		if (!done) throw p ??= new Promise((r) => setTimeout(() => {
			done = true;
			r();
		}, 60));
		return "ready";
	};
	const { c } = await mount(
		x,
		R.createElement(
			"div", null, "a",
			R.createElement(
				R.Suspense, { fallback: R.createElement("em", null, "loading") }, R.createElement(A)
			)
		)
	);
	const first = c.innerHTML;
	await wait(500);
	return [first, c.innerHTML];
};
cases.lazy_with_fallback = async ({ React: R, ...x }) => {
	const Z = R.lazy(
		() => new Promise((r) => setTimeout(() => r({ default: ({ n }) => "lazy" + n }), 60))
	);
	const { c } = await mount(
		x, R.createElement(R.Suspense, { fallback: "fb" }, R.createElement(Z, { n: 7 }))
	);
	const first = c.innerHTML;
	await wait(500);
	return [first, c.innerHTML];
};
cases.lazy_rejection_hits_boundary = async ({ React: R, ...x }) => {
	class B extends R.Component {
		state = { e: null };
		static getDerivedStateFromError(e) {
			return { e };
		}
		render() {
			return this.state.e ? "caught " + this.state.e.message : this.props.children;
		}
	}
	const Z = R.lazy(() => Promise.reject(new Error("nope")));
	const { c } = await mount(
		x,
		R.createElement(
			B, null, R.createElement(R.Suspense, { fallback: "fb" }, R.createElement(Z))
		)
	);
	await wait(500);
	return c.innerHTML;
};
cases.error_boundary = async ({ React: R, ...x }) => {
	const log = [];
	let set;
	class B extends R.Component {
		state = { e: null };
		static getDerivedStateFromError(e) {
			return { e };
		}
		componentDidCatch(e, info) {
			log.push("didCatch " + e.message + " " + typeof info.componentStack);
		}
		render() {
			return this.state.e ? R.createElement(
				"button", { onClick: () => this.setState({ e: null }) },
				"retry " + this.state.e.message
			) : this.props.children;
		}
	}
	let bad = true;
	const A = () => {
		const [n, s] = R.useState(0);
		set = s;
		if (bad) throw new Error("boom");
		return "fine" + n;
	};
	const { c } = await mount(x, R.createElement(B, null, R.createElement(A)));
	log.push(c.innerHTML);
	bad = false;
	fire(c.querySelector("button"), "click");
	await wait();
	log.push(c.innerHTML);
	return log;
};
cases.swap_component_resets_state = async ({ React: R, ...x }) => {
	let tab;
	const log = [];
	const A = () => {
		const [v] = R.useState("a-state");
		const r = R.useRef("a-ref");
		R.useEffect(() => {
			log.push("A+");
			return () => log.push("A-");
		}, []);
		return v + "|" + r.current;
	};
	const B = () => {
		const r = R.useRef("b-ref");
		const [v] = R.useState("b-state");
		R.useEffect(() => {
			log.push("B+");
			return () => log.push("B-");
		}, []);
		return v + "|" + r.current;
	};
	const T = () => {
		const [t, s] = R.useState(0);
		tab = s;
		return R.createElement("div", null, t === 0 ? R.createElement(A) : R.createElement(B));
	};
	const { c } = await mount(x, R.createElement(T));
	log.push(c.innerHTML);
	tab(1);
	await wait();
	log.push(c.innerHTML);
	tab(0);
	await wait();
	log.push(c.innerHTML);
	return log;
};
cases.swap_host_type_resets_children = async ({ React: R, ...x }) => {
	let set, bump;
	const A = () => {
		const [n, s] = R.useState(0);
		bump = s;
		return "n" + n;
	};
	const T = () => {
		const [t, s] = R.useState("p");
		set = s;
		return R.createElement(t, null, R.createElement(A));
	};
	const { c } = await mount(x, R.createElement(T));
	bump(5);
	await wait();
	const a = c.innerHTML;
	set("section");
	await wait();
	return [a, c.innerHTML];
};
cases.swap_class_component = async ({ React: R, ...x }) => {
	let set;
	const log = [];
	class A extends R.Component {
		state = { w: "A" };
		componentWillUnmount() {
			log.push("A-");
		}
		render() {
			return this.state.w;
		}
	}
	class B extends R.Component {
		state = { w: "B" };
		componentDidMount() {
			log.push("B+");
		}
		render() {
			return this.state.w;
		}
	}
	const T = () => {
		const [t, s] = R.useState(true);
		set = s;
		return R.createElement(t ? A : B);
	};
	const { c } = await mount(x, R.createElement(T));
	const a = c.innerHTML;
	set(false);
	await wait();
	return [a, c.innerHTML, log];
};
cases.key_change_resets = async ({ React: R, ...x }) => {
	let set, bump;
	const A = () => {
		const [n, s] = R.useState(0);
		bump = s;
		return "n" + n;
	};
	const T = () => {
		const [k, s] = R.useState("a");
		set = s;
		return R.createElement(A, { key: k });
	};
	const { c } = await mount(x, R.createElement(T));
	bump(3);
	await wait();
	const a = c.innerHTML;
	set("b");
	await wait();
	return [a, c.innerHTML];
};
cases.keyed_reorder_keeps_state = async ({ React: R, ...x }) => {
	let order;
	let id = 0;
	const A = ({ n }) => {
		const [i] = R.useState(() => ++id);
		return R.createElement("li", null, n + i);
	};
	const T = () => {
		const [o, s] = R.useState(["x", "y", "z"]);
		order = s;
		return R.createElement("ul", null, o.map((n) => R.createElement(A, { key: n, n })));
	};
	const { c } = await mount(x, R.createElement(T));
	const first = c.querySelector("li");
	order(["z", "x", "y"]);
	await wait();
	return [c.innerHTML, c.querySelectorAll("li")[1] === first];
};
cases.key_and_index_do_not_collide = async ({ React: R, ...x }) => {
	let id = 0;
	const A = ({ n }) => {
		const [i] = R.useState(() => n + ++id);
		return R.createElement("i", null, i);
	};
	const { c } = await mount(
		x,
		R.createElement(
			"div", null, R.createElement(A, { key: "1", n: "k" }), R.createElement(A, { n: "u" })
		)
	);
	return c.innerHTML;
};
cases.sibling_stays_when_first_goes = async ({ React: R, ...x }) => {
	let set;
	const A = () => {
		const [n] = R.useState(() => "s" + Math.min(1, 1));
		return n;
	};
	const I = () => {
		const r = R.useRef(null);
		r.current ??= {};
		return R.createElement("i", { ref: (e) => {
			if (e) e.__same = (e.__same ?? 0) + 1;
		} }, R.createElement(A));
	};
	const T = () => {
		const [on, s] = R.useState(true);
		set = s;
		return R.createElement(
			"div", null, on && R.createElement("b", null, "x"), R.createElement(I)
		);
	};
	const { c } = await mount(x, R.createElement(T));
	const el = c.querySelector("i");
	set(false);
	await wait();
	return [c.innerHTML, c.querySelector("i") === el];
};
cases.effects_order = async ({ React: R, ...x }) => {
	const log = [];
	let set;
	const K = ({ n }) => {
		R.useInsertionEffect(() => {
			log.push("ins " + n);
			return () => log.push("ins- " + n);
		});
		R.useLayoutEffect(() => {
			log.push("lay " + n);
			return () => log.push("lay- " + n);
		});
		R.useEffect(() => {
			log.push("eff " + n);
			return () => log.push("eff- " + n);
		});
		return null;
	};
	const P = () => {
		const [v, s] = R.useState(0);
		set = s;
		log.push("render");
		R.useLayoutEffect(() => {
			log.push("lay P");
			return () => log.push("lay- P");
		});
		R.useEffect(() => {
			log.push("eff P");
			return () => log.push("eff- P");
		});
		return R.createElement(
			R.Fragment, null, R.createElement(K, { n: "a" }), R.createElement(K, { n: "b" })
		);
	};
	const { root } = await mount(x, R.createElement(P));
	log.push("--");
	set(1);
	await wait();
	log.push("--");
	root.unmount();
	await wait();
	return log.join(",");
};
cases.effect_deps = async ({ React: R, ...x }) => {
	const log = [];
	let set;
	const A = () => {
		const [v, s] = R.useState({ a: 1, b: 1 });
		set = s;
		R.useEffect(() => {
			log.push("a" + v.a);
		}, [v.a]);
		R.useEffect(() => {
			log.push("none");
		}, []);
		R.useEffect(() => {
			log.push("every");
		});
		R.useEffect(() => {
			log.push("nulldeps");
		}, null);
		return null;
	};
	await mount(x, R.createElement(A));
	set({ a: 1, b: 2 });
	await wait();
	set({ a: 2, b: 2 });
	await wait();
	return log.join();
};
cases.refs_object_and_callback = async ({ React: R, ...x }) => {
	const log = [];
	let set;
	const o = R.createRef();
	const stable = (e) => log.push("stable " + (e ? e.tagName : e));
	const A = () => {
		const [n, s] = R.useState(0);
		set = s;
		R.useEffect(() => {
			log.push("eff " + o.current?.tagName);
		});
		return n === 2 ? null : R.createElement(
			"div", { ref: o }, R.createElement("span", { ref: stable }),
			R.createElement("b", { ref: (e) => log.push("inline " + (e ? e.tagName : e)) })
		);
	};
	await mount(x, R.createElement(A));
	log.push("--");
	set(1);
	await wait();
	log.push("--");
	set(2);
	await wait();
	log.push(o.current);
	return log;
};
cases.ref_cleanup_function = async ({ React: R, ...x }) => {
	const log = [];
	const { root } = await mount(x, R.createElement("p", { ref: (e) => {
		log.push("set " + e?.tagName);
		return () => log.push("clean");
	} }));
	root.unmount();
	await wait();
	return log;
};
cases.ref_as_prop = async ({ React: R, ...x }) => {
	const r = R.createRef();
	const A = ({ ref, t }) => R.createElement("q", { ref }, t);
	await mount(x, R.createElement(A, { ref: r, t: "z" }));
	return [r.current?.tagName ?? null, r.current?.textContent ?? null];
};
cases.forward_ref_and_handle = async ({ React: R, ...x }) => {
	const log = [];
	const F = R.forwardRef((p, ref) => {
		R.useImperativeHandle(ref, () => ({ hi: () => "hi" + p.n }), [p.n]);
		return "f";
	});
	let set;
	const P = () => {
		const r = R.useRef(null);
		const [n, s] = R.useState(1);
		set = s;
		R.useEffect(() => {
			log.push("eff " + r.current?.hi());
		});
		R.useLayoutEffect(() => {
			log.push("lay " + r.current?.hi());
		});
		return R.createElement(F, { ref: r, n });
	};
	const { root } = await mount(x, R.createElement(P));
	set(2);
	await wait();
	return log;
};
cases.class_ref = async ({ React: R, ...x }) => {
	const r = R.createRef();
	class A extends R.Component {
		hello() {
			return "hello";
		}
		render() {
			return "x";
		}
	}
	const { root } = await mount(x, R.createElement(A, { ref: r }));
	const v = r.current?.hello?.();
	root.unmount();
	await wait();
	return [v ?? null, r.current];
};
cases.memo_renders = async ({ React: R, ...x }) => {
	let n = 0, m = 0, set;
	const A = R.memo(({ v }) => {
		n++;
		return v;
	});
	const B = R.memo(({ v }) => {
		m++;
		return v;
	}, () => true);
	const P = () => {
		const [v, s] = R.useState(0);
		set = s;
		return [
			R.createElement(A, { key: 1, v: v > 1 ? 1 : 0 }), R.createElement(B, { key: 2, v })
		];
	};
	const { c } = await mount(x, R.createElement(P));
	set(1);
	await wait();
	set(2);
	await wait();
	return [n, m, c.innerHTML];
};
cases.pure_component = async ({ React: R, ...x }) => {
	let n = 0, set;
	class A extends R.PureComponent {
		render() {
			n++;
			return this.props.v;
		}
	}
	const P = () => {
		const [v, s] = R.useState(0);
		set = s;
		return R.createElement(A, { v: v > 1 ? 1 : 0 });
	};
	const { c } = await mount(x, R.createElement(P));
	set(1);
	await wait();
	set(2);
	await wait();
	return [n, c.innerHTML];
};
cases.same_element_bails_out = async ({ React: R, ...x }) => {
	let n = 0, set;
	const A = () => {
		n++;
		return "a";
	};
	const el = R.createElement(A);
	const P = () => {
		const [v, s] = R.useState(0);
		set = s;
		return R.createElement("p", { "data-v": v }, el);
	};
	const { c } = await mount(x, R.createElement(P));
	set(1);
	await wait();
	return [n, c.innerHTML];
};
cases.set_same_state_no_render = async ({ React: R, ...x }) => {
	let n = 0, set;
	const A = () => {
		n++;
		const [v, s] = R.useState(1);
		set = s;
		return v;
	};
	await mount(x, R.createElement(A));
	set(1);
	await wait();
	return n;
};
cases.reducer_uses_latest_props = async ({ React: R, ...x }) => {
	let d, set;
	const A = ({ step }) => {
		const [n, dis] = R.useReducer((s) => s + step, 0);
		d = dis;
		return n;
	};
	const P = () => {
		const [v, s] = R.useState(1);
		set = s;
		return R.createElement(A, { step: v });
	};
	const { c } = await mount(x, R.createElement(P));
	d();
	await wait();
	set(10);
	await wait();
	d();
	await wait();
	return c.innerHTML;
};
cases.set_state_in_render = async ({ React: R, ...x }) => {
	let set;
	const A = ({ v }) => {
		const [p, sp] = R.useState(v);
		const [n, sn] = R.useState(0);
		if (p !== v) {
			sp(v);
			sn(n + 1);
		}
		return v + ":" + n;
	};
	const P = () => {
		const [v, s] = R.useState("a");
		set = s;
		return R.createElement(A, { v });
	};
	const { c } = await mount(x, R.createElement(P));
	set("b");
	await wait();
	return c.innerHTML;
};
cases.external_store = async ({ React: R, ...x }) => {
	const log = [];
	const mk = (name) => {
		let v = name + 0;
		const l = new Set();
		return { sub: (f) => {
			log.push("sub " + name);
			l.add(f);
			return () => {
				log.push("unsub " + name);
				l.delete(f);
			};
		}, get: () => v, set: (n) => {
			v = n;
			for (const f of [...l]) f();
		} };
	};
	const s1 = mk("one"), s2 = mk("two");
	let sw;
	const A = () => {
		const [w, s] = R.useState(0);
		sw = s;
		const st = w ? s2 : s1;
		return R.useSyncExternalStore(st.sub, st.get);
	};
	const { c, root } = await mount(x, R.createElement(A));
	s1.set("one1");
	await wait();
	log.push(c.innerHTML);
	sw(1);
	await wait();
	s2.set("two1");
	await wait();
	log.push(c.innerHTML);
	root.unmount();
	await wait();
	return log;
};
cases.transition_pending = async ({ React: R, ...x }) => {
	const log = [];
	let go;
	const A = () => {
		const [p, start] = R.useTransition();
		const [v, s] = R.useState(0);
		go = () => start(async () => {
			await wait(30);
			s(1);
		});
		log.push(p + ":" + v);
		return null;
	};
	await mount(x, R.createElement(A));
	go();
	await wait(120);
	return log;
};
cases.children_utils = async ({ React: R }) => {
	const e = (k) => R.createElement("i", { key: k });
	const C = R.Children;
	return [C.count(null), C.count([null, "a", false, [1, 2]]), C.toArray([e("a"), null, [e("b"), "t"], false]).map((v) => v.key ?? v), C.map(
		[null, e("a"), "x"],
		(c, i) => c === null ? "n" + i : typeof c === "string" ? c + i : c.key + i
	), C.map(null, (c) => c), C.map(e("z"), (c) => [c, c]).map((v) => v.key), (() => {
		try {
			return C.only([e("a")]);
		} catch (er) {
			return "throws";
		}
	})()];
};
cases.clone_and_create = async ({ React: R }) => {
	const a = R.createElement("a", { href: "#", key: 5, ref: null }, "x", "y");
	const b = R.cloneElement(a, { title: "t", key: "n" }, "z");
	return [
		a.key, a.props, b.key, b.props, a.type, R.isValidElement(a), R.isValidElement({}),
		Object.keys(a.props)
	];
};
cases.click_bubbles_and_stops = async ({ React: R, ...x }) => {
	const log = [];
	const { c } = await mount(x, R.createElement("div", {
		onClick: () => log.push("div"), onClickCapture: () => log.push("cap")
	}, R.createElement("p", { onClick: (e) => {
		log.push("p");
		e.stopPropagation();
	} }, R.createElement("b", { onClick: (e) => {
		log.push("b " + e.type + " " + (e.currentTarget === e.target));
	} }))));
	fire(c.querySelector("b"), "click", {}, MouseEvent);
	return log;
};
cases.synthetic_event_api = async ({ React: R, ...x }) => {
	const out = [];
	const { c } = await mount(x, R.createElement("button", { onClick: (e) => {
		out.push(
			typeof e.persist, typeof e.nativeEvent, e.nativeEvent?.type ?? null,
			e.isDefaultPrevented(), e.isPropagationStopped()
		);
		e.preventDefault();
		out.push(
			e.isDefaultPrevented(), e.defaultPrevented, e.bubbles, e.button, typeof e.timeStamp
		);
	} }));
	fire(c.querySelector("button"), "click", {}, MouseEvent);
	return out;
};
cases.controlled_input = async ({ React: R, ...x }) => {
	const log = [];
	const A = () => {
		const [v, s] = R.useState("a");
		return R.createElement("input", { value: v, onChange: (e) => {
			log.push(e.type + " " + e.target.value);
			s(e.target.value.toUpperCase());
		} });
	};
	const { c } = await mount(x, R.createElement(A));
	const i = c.querySelector("input");
	setVal(i, "ab");
	fire(i, "input");
	await wait();
	return [log, i.value];
};
cases.input_that_ignores_change = async ({ React: R, ...x }) => {
	const { c } = await mount(x, R.createElement("input", { value: "fixed", onChange: () => {} }));
	const i = c.querySelector("input");
	setVal(i, "other");
	fire(i, "input");
	await wait();
	return i.value;
};
cases.checkbox_and_radio = async ({ React: R, ...x }) => {
	const log = [];
	const A = () => {
		const [v, s] = R.useState(false);
		return R.createElement("label", null, R.createElement("input", { type: "checkbox", checked: v, onChange: (e) => {
			log.push(e.target.checked);
			s(e.target.checked);
		} }), String(v));
	};
	const { c } = await mount(x, R.createElement(A));
	const i = c.querySelector("input");
	i.click();
	await wait();
	return [log, i.checked, c.textContent];
};
cases.select_control = async ({ React: R, ...x }) => {
	const log = [];
	const A = () => {
		const [v, s2] = R.useState("b");
		return R.createElement("select", { value: v, onChange: (e) => {
			log.push(e.target.value);
			s2(e.target.value);
		} }, ["a", "b", "c"].map((o) => R.createElement("option", { key: o, value: o }, o)));
	};
	const { c } = await mount(x, R.createElement(A));
	const s = c.querySelector("select");
	const first = s.value;
	setVal(s, "c");
	fire(s, "change");
	await wait();
	return [first, log, s.value, s.selectedIndex];
};
cases.textarea_and_defaults = async ({ React: R, ...x }) => {
	const { c } = await mount(
		x,
		[
			R.createElement("textarea", { key: 1, defaultValue: "dv" }),
			R.createElement("textarea", { key: 2, value: "cv", readOnly: true }),
			R.createElement("input", { key: 3, defaultValue: "in" }),
			R.createElement("input", { key: 4, type: "checkbox", defaultChecked: true })
		]
	);
	return [...c.children].map((e) => [e.value, e.localName === "input" && e.checked]);
};
cases.focus_blur_bubble = async ({ React: R, ...x }) => {
	const log = [];
	const { c } = await mount(
		x,
		R.createElement(
			"div",
			{
				onFocus: (e) => log.push("focus " + e.type + " " + e.target.id),
				onBlur: (e) => log.push("blur " + e.target.id)
			},
			R.createElement("input", { id: "f1" }), R.createElement("input", { id: "f2" })
		)
	);
	c.querySelector("#f1").focus();
	c.querySelector("#f2").focus();
	c.querySelector("#f2").blur();
	await wait();
	return log;
};
cases.mouse_enter_leave = async ({ React: R, ...x }) => {
	const log = [];
	const { c } = await mount(
		x,
		R.createElement(
			"div",
			{
				id: "o", onMouseEnter: () => log.push("enter o"),
				onMouseLeave: () => log.push("leave o"), onMouseOver: () => log.push("over")
			},
			R.createElement(
				"p",
				{
					id: "i", onMouseEnter: () => log.push("enter i"),
					onMouseLeave: () => log.push("leave i")
				}
			)
		)
	);
	const o = c.querySelector("#o"), i = c.querySelector("#i");
	fire(i, "mouseover", { relatedTarget: document.body }, MouseEvent);
	fire(i, "mouseout", { relatedTarget: document.body }, MouseEvent);
	return log;
};
cases.key_events = async ({ React: R, ...x }) => {
	const log = [];
	const { c } = await mount(
		x,
		R.createElement(
			"input",
			{
				onKeyDown: (e) => log.push(
					[e.type, e.key, e.code, e.ctrlKey, e.keyCode, typeof e.getModifierState]
				),
				onKeyUp: (e) => log.push(e.type)
			}
		)
	);
	const i = c.querySelector("input");
	fire(i, "keydown", { key: "a", code: "KeyA", ctrlKey: true, keyCode: 65 }, KeyboardEvent);
	fire(i, "keyup", { key: "a" }, KeyboardEvent);
	return log;
};
cases.other_events = async ({ React: R, ...x }) => {
	const log = [];
	const p = {};
	for (const n of [
		"onDoubleClick", "onContextMenu", "onWheel", "onPointerDown", "onPointerMove",
		"onDragStart", "onDrop", "onScroll", "onAnimationEnd", "onTransitionEnd", "onSubmit",
		"onPaste", "onLoad", "onTouchStart", "onInput", "onSelect", "onAuxClick",
		"onGotPointerCapture"
	]) p[n] = (e) => log.push(e.type);
	const { c } = await mount(x, R.createElement("form", p));
	const f = c.querySelector("form");
	for (const t of [
		"dblclick", "contextmenu", "wheel", "pointerdown", "pointermove", "dragstart", "drop",
		"scroll", "animationend", "transitionend", "submit", "paste", "touchstart", "input",
		"auxclick", "gotpointercapture"
	]) fire(f, t);
	return log;
};
cases.portal = async ({ React: R, ...x }) => {
	const log = [];
	const target = document.createElement("section");
	document.body.appendChild(target);
	let set;
	const A = () => {
		const [on, s] = R.useState(true);
		set = s;
		return R.createElement(
			"div", { onClick: () => log.push("parent got click") }, "in",
			on && x.ReactDOM.createPortal(R.createElement("b", null, "portal"), target)
		);
	};
	const { c, root } = await mount(x, R.createElement(A));
	log.push(c.innerHTML, target.innerHTML);
	fire(target.querySelector("b"), "click");
	set(false);
	await wait();
	log.push(target.innerHTML);
	set(true);
	await wait();
	root.unmount();
	await wait();
	log.push(target.innerHTML);
	return log;
};
cases.portal_keeps_foreign_children = async ({ React: R, ...x }) => {
	const target = document.createElement("section");
	target.innerHTML = "<i>own</i>";
	await mount(x, x.ReactDOM.createPortal(R.createElement("b", null, "p"), target));
	return target.innerHTML;
};
cases.flush_sync = async ({ React: R, ...x }) => {
	let set;
	const A = () => {
		const [v, s] = R.useState(0);
		set = s;
		return v;
	};
	const { c } = await mount(x, R.createElement(A));
	x.ReactDOM.flushSync(() => set(4));
	return c.innerHTML;
};
cases.style_and_attrs = async ({ React: R, ...x }) => {
	let set;
	const A = () => {
		const [v, s] = R.useState(0);
		set = s;
		return R.createElement(
			"div",
			v === 0 ? {
				className: "a b",
				style: {
					width: 10, opacity: 0.5, "--x": 3, marginTop: "2em", lineHeight: 2,
					WebkitLineClamp: 2, zIndex: 0
				},
				hidden: true, "data-a": 1, "aria-label": "l", tabIndex: 0, title: "",
				draggable: true, id: "q", role: void 0, spellCheck: false
			} : { style: { width: 20 }, "data-a": null, "aria-hidden": false, "data-f": false }
		);
	};
	const { c } = await mount(x, R.createElement(A));
	const norm = () => {
		const e = c.firstChild;
		return Object.fromEntries(
			[...e.attributes].map((a2) => [a2.name, a2.value]).sort((p, q) => p[0] < q[0] ? -1 : 1)
		);
	};
	const a = norm();
	set(1);
	await wait();
	return [a, norm()];
};
cases.inner_html_and_svg = async ({ React: R, ...x }) => {
	const { c } = await mount(
		x,
		[
			R.createElement("div", { key: 1, dangerouslySetInnerHTML: { __html: "<b>x</b>" } }),
			R.createElement(
				"svg",
				{ key: 2, viewBox: "0 0 1 1", strokeWidth: 2, className: "s", xlinkHref: "#a" },
				R.createElement("path", { d: "M0 0", fillOpacity: 0.5, strokeLinecap: "round" })
			)
		]
	);
	const p = c.querySelector("path");
	return [c.innerHTML, p.namespaceURI, c.querySelector("svg").getAttribute("stroke-width")];
};
cases.empty_and_text = async ({ React: R, ...x }) => {
	const { c } = await mount(
		x,
		R.createElement(
			"div", null, 0, "", null, false, true, void 0, "a", 1, ["b", [2]],
			R.createElement(R.Fragment, { key: "f" }, "c"), 10n
		)
	);
	return [c.innerHTML, c.firstChild.childNodes.length];
};
cases.component_returns = async ({ React: R, ...x }) => {
	const { c } = await mount(
		x,
		[
			R.createElement(() => null, { key: 1 }), R.createElement(() => void 0, { key: 2 }),
			R.createElement(() => ["x", "y"], { key: 3 }), R.createElement(() => 5, { key: 4 }),
			R.createElement(() => false, { key: 5 })
		]
	);
	return c.innerHTML;
};
cases.rerender_root_keeps_state = async ({ React: R, ...x }) => {
	let bump;
	const A = ({ p }) => {
		const [n, s] = R.useState(0);
		bump = s;
		return p + n;
	};
	const { c, root } = await mount(x, R.createElement(A, { p: "a" }));
	bump(2);
	await wait();
	root.render(R.createElement(A, { p: "b" }));
	await wait();
	const v = c.innerHTML;
	root.unmount();
	await wait();
	return [v, c.innerHTML];
};
cases.root_render_replaces_container = async ({ React: R, ...x }) => {
	const c = document.createElement("div");
	c.innerHTML = "<p>old</p>";
	document.body.appendChild(c);
	x.ReactDOMClient.createRoot(c).render("new");
	await wait();
	return c.innerHTML;
};
cases.use_id_stable = async ({ React: R, ...x }) => {
	let set;
	const ids = [];
	const A = () => {
		const id = R.useId();
		const [, s] = R.useState(0);
		set = s;
		ids.push(id);
		return null;
	};
	await mount(x, R.createElement(A));
	set(1);
	await wait();
	return [ids.length, ids[0] === ids[1], typeof ids[0], ids[0].length > 1];
};
cases.memo_and_callback_hooks = async ({ React: R, ...x }) => {
	let set;
	const log = [];
	let prev;
	const A = () => {
		const [v, s] = R.useState(0);
		set = s;
		const m = R.useMemo(() => {
			log.push("calc");
			return {};
		}, [v > 1]);
		const cb = R.useCallback(() => {}, []);
		log.push(prev ? prev[0] === m && prev[1] === cb : "first");
		prev = [m, cb];
		return null;
	};
	await mount(x, R.createElement(A));
	set(1);
	await wait();
	set(2);
	await wait();
	return log;
};
cases.optimistic_and_action_state = async ({ React: R, ...x }) => {
	const log = [];
	let act;
	const A = () => {
		const [st, dispatch, pending] = R.useActionState(async (p, inc) => {
			await wait(30);
			return p + inc;
		}, 1);
		act = dispatch;
		log.push(st + ":" + pending);
		return null;
	};
	await mount(x, R.createElement(A));
	R.startTransition(() => act(4));
	await wait(140);
	return log;
};
cases.form_action = async ({ React: R, ...x }) => {
	const log = [];
	const { c } = await mount(x, R.createElement("form", { action: (fd) => {
		log.push(fd.get("q"));
	} }, R.createElement(
		"input", { name: "q", defaultValue: "v" }
	), R.createElement("button", { type: "submit" })));
	fire(
		c.querySelector("form"), "submit", {},
		typeof SubmitEvent === "function" ? SubmitEvent : Event
	);
	await wait(60);
	return log;
};
cases.activity_hidden = async ({ React: R, ...x }) => {
	const { c } = await mount(
		x, R.createElement(R.Activity, { mode: "hidden" }, R.createElement("p", null, "h"))
	);
	await wait(60);
	const p = c.querySelector("p");
	return p ? p.style.display : null;
};
cases.strict_mode_and_profiler = async ({ React: R, ...x }) => {
	const { c } = await mount(
		x,
		R.createElement(
			R.StrictMode, null, R.createElement(R.Profiler, { id: "p", onRender() {} }, "ok")
		)
	);
	return c.innerHTML;
};
cases.es5_class = async ({ React: R, ...x }) => {
	function A(props, ctx) {
		const t = R.Component.call(this, props, ctx) || this;
		t.state = { v: "es5" };
		return t;
	}
	A.prototype = Object.create(R.Component.prototype, { constructor: { value: A } });
	Object.setPrototypeOf(A, R.Component);
	A.prototype.render = function() {
		return this.state.v;
	};
	const { c } = await mount(x, R.createElement(A));
	return c.innerHTML;
};
cases.create_react_class_style = async ({ React: R, ...x }) => {
	function A() {}
	A.prototype = new R.Component();
	A.prototype.constructor = A;
	A.prototype.render = function() {
		return "p" + this.props.n;
	};
	const { c } = await mount(x, R.createElement(A, { n: 1 }));
	return c.innerHTML;
};
cases.set_state_after_unmount = async ({ React: R, ...x }) => {
	let set;
	const A = () => {
		const [v, s] = R.useState(0);
		set = s;
		return v;
	};
	const { c, root } = await mount(x, R.createElement(A));
	root.unmount();
	await wait();
	set(3);
	await wait();
	return c.innerHTML;
};
cases.effect_state_update_settles = async ({ React: R, ...x }) => {
	let n = 0;
	const A = () => {
		const [v, s] = R.useState(0);
		n++;
		R.useEffect(() => {
			if (v < 3) s(v + 1);
		}, [v]);
		return v;
	};
	const { c } = await mount(x, R.createElement(A));
	await wait(80);
	return [c.innerHTML, n];
};
cases.layout_effect_before_paint_measures = async ({ React: R, ...x }) => {
	const log = [];
	const A = () => {
		const r = R.useRef();
		R.useLayoutEffect(() => {
			log.push(r.current.isConnected, r.current.parentNode?.tagName);
		}, []);
		return R.createElement("p", { ref: r });
	};
	await mount(x, R.createElement(A));
	return log;
};
cases.jsx_runtime = async ({ JSX, React: R }) => {
	const e = JSX.jsx("a", { children: "x", href: "h" }, "k");
	const f = JSX.jsxs(JSX.Fragment, { children: ["a", "b"] });
	return [e.key, e.props, e.type, f.props.children.length, f.type === R.Fragment];
};
cases.custom_element_props = async ({ React: R, ...x }) => {
	const { c } = await mount(
		x, R.createElement("x-thing", { foo: "1", className: "k", onfoo: null, "data-z": true })
	);
	return c.innerHTML;
};
cases.document_metadata = async ({ React: R, ...x }) => {
	const { c } = await mount(
		x,
		R.createElement(
			"div", null,
			R.createElement("style", { href: "s1", precedence: "low" }, ".zz{color:red}"), "body"
		)
	);
	return [c.innerHTML, !!document.head.querySelector('style[data-href="s1"]')];
};
// A component that says when it comes and goes.
const speaker = (R, log) => ({ n, children }) => {
	R.useInsertionEffect(() => {
		log.push(`${n} insertion`);
		return () => log.push(`${n} insertion off`);
	}, []);
	R.useLayoutEffect(() => {
		log.push(`${n} layout`);
		return () => log.push(`${n} layout off`);
	}, []);
	R.useEffect(() => {
		log.push(`${n} effect`);
		return () => log.push(`${n} effect off`);
	}, []);
	return children ?? n;
};
const later = (v, ms) => new Promise((r) => setTimeout(r, ms * pace, v));
// What is on screen: hidden elements left out.
const seen = (c) => {
	const copy = c.cloneNode(true);
	for (const e of copy.querySelectorAll("*")) if (e.style.display === "none") e.remove();
	return copy.textContent;
};
const boundary = (R, log) => class extends R.Component {
	state = { e: null };
	static getDerivedStateFromError(e) {
		return { e };
	}
	componentDidCatch(e) {
		log.push(`${this.props.n} did catch ${e.message}`);
	}
	render() {
		return this.state.e ? `${this.props.n} caught ${this.state.e.message}` : this.props.children;
	}
};
cases.same_key_twice = async ({ React: R, ...x }) => {
	const log = [];
	const Row = ({ n }) => {
		R.useEffect(() => {
			log.push(`+${n}`);
			return () => log.push(`-${n}`);
		}, []);
		return R.createElement("li", null, n);
	};
	const list = (keys) => keys.map((key, n) => R.createElement(Row, { key, n }));
	const { c, root } = await mount(x, list(["a", "a", "b", null]));
	const out = [c.textContent];
	for (let i = 0; i < 3; i++) {
		root.render(list(["a", "a", "b", null]));
		await wait();
		out.push(c.textContent);
	}
	return [out, log];
};
cases.memo_compares_with_what_is_drawn = async ({ React: R, ...x }) => {
	let set;
	const log = [];
	const near = (a, b) => {
		log.push([a.n, b.n]);
		return Math.abs(a.n - b.n) < 3;
	};
	const Level = R.memo(({ n }) => n, near);
	const A = () => {
		const [n, s] = R.useState(0);
		set = s;
		return R.createElement(Level, { n });
	};
	const { c } = await mount(x, R.createElement(A));
	const out = [];
	for (const n of [1, 2, 3, 4]) {
		set(n);
		await wait();
		out.push(c.textContent);
	}
	return [out, log];
};
cases.child_alone_or_in_a_list_keeps_state = async ({ React: R, ...x }) => {
	let set;
	const log = [];
	const Say = speaker(R, log);
	const A = () => {
		const [n, s] = R.useState(0);
		set = s;
		const kid = R.createElement(Say, { n: "kid" });
		if (n === 0) return [false, kid];
		if (n === 1) return kid;
		const kids = [R.createElement(Say, { key: "k", n: "k" })];
		const list = n === 2 ? kids : R.createElement(R.Fragment, null, ...kids);
		return R.createElement("p", null, list, "end");
	};
	const { c } = await mount(x, R.createElement(A));
	for (const n of [1, 2, 3]) {
		log.push(`-- ${n}`);
		set(n);
		await wait();
	}
	return [log, c.innerHTML];
};
cases.commit_order = async ({ React: R, ...x }) => {
	let set;
	const log = [];
	const Say = speaker(R, log);
	class Old extends R.Component {
		componentDidMount() {
			log.push("class did mount");
		}
		componentWillUnmount() {
			log.push("class will unmount");
		}
		render() {
			return this.props.children;
		}
	}
	const Dep = ({ n, v }) => {
		R.useLayoutEffect(() => {
			log.push(`${n} layout ${v}`);
			return () => log.push(`${n} layout off ${v}`);
		}, [v]);
		R.useEffect(() => {
			log.push(`${n} effect ${v}`);
			return () => log.push(`${n} effect off ${v}`);
		}, [v]);
		return R.createElement("i", { ref: (e) => void log.push(`${n} ref ${e ? "on" : "off"}`) });
	};
	const h = R.createElement;
	const A = () => {
		const [v, s] = R.useState(0);
		set = s;
		return h(
			"div", null,
			h(Dep, { n: "first", v }),
			v ? null : h("section", null, h(Old, null, h(Say, { n: "in" }, h(Say, { n: "deep" })))),
			h("p", null, v ? null : h(Say, { n: "gone" }), h(Dep, { n: "last", v })),
			v ? h(Say, { n: "new" }) : null
		);
	};
	const { c, root } = await mount(x, h(A));
	log.push("--");
	set(1);
	await wait();
	log.push("--", c.innerHTML);
	root.unmount();
	await wait();
	return log;
};
cases.effect_event_is_the_newest = async ({ React: R, ...x }) => {
	let set;
	const log = [];
	const Kid = ({ say, v }) => {
		R.useLayoutEffect(() => {
			say("on");
			return () => say("off");
		}, [v]);
		return null;
	};
	const A = () => {
		const [v, s] = R.useState(0);
		set = s;
		return R.createElement(Kid, { v, say: R.useEffectEvent((w) => log.push(w + v)) });
	};
	await mount(x, R.createElement(A));
	set(1);
	await wait();
	return log;
};
cases.effects_go_on_after_a_click = async ({ React: R, ...x }) => {
	const A = () => {
		const [n, s] = R.useState(0);
		R.useEffect(() => {
			if (n > 0 && n < 55) s(n + 1);
		}, [n]);
		return R.createElement("button", { onClick: () => s(1) }, n);
	};
	const { c } = await mount(x, R.createElement(A));
	fire(c.firstChild, "click");
	await wait(600);
	return c.textContent;
};
cases.flush_sync_in_a_handler = async ({ React: R, ...x }) => {
	const log = [];
	const A = () => {
		const [n, s] = R.useState(0);
		const go = (e) => {
			const now = () => log.push(e.currentTarget.textContent);
			s(1);
			now();
			x.ReactDOM.flushSync(() => s((v) => v + 1));
			now();
			try {
				x.ReactDOM.flushSync(() => {
					s((v) => v + 5);
					throw new Error("no");
				});
			} catch {}
			now();
		};
		return R.createElement("button", { onClick: go }, n);
	};
	const { c } = await mount(x, R.createElement(A));
	fire(c.firstChild, "click");
	return log;
};
cases.click_on_a_field_in_a_handler = async ({ React: R, ...x }) => {
	const log = [];
	const box = R.createRef();
	const A = () => {
		const [on, set] = R.useState(false);
		log.push(`drawn ${on}`);
		const go = () => {
			box.current.click();
			log.push(`still ${box.current.checked}`);
		};
		const change = (e) => set(e.target.checked);
		return R.createElement(
			"div", null, R.createElement("button", { onClick: go }),
			R.createElement("input", { type: "checkbox", ref: box, checked: on, onChange: change })
		);
	};
	const { c } = await mount(x, R.createElement(A));
	fire(c.querySelector("button"), "click");
	log.push(`after ${box.current.checked}`);
	return log;
};
cases.flush_and_unmount_in_an_effect = async ({ React: R, ...x }) => {
	const log = [];
	const c = document.createElement("div");
	document.body.appendChild(c);
	const root = x.ReactDOMClient.createRoot(c);
	const A = () => {
		const [n, s] = R.useState(0);
		R.useEffect(() => {
			x.ReactDOM.flushSync(() => s(1));
			log.push(`flushed ${c.textContent}`);
			return () => log.push("first off");
		}, []);
		R.useEffect(() => {
			if (n === 0) return;
			root.unmount();
			log.push(`unmounted ${c.textContent}`);
			return () => log.push("second off");
		}, [n]);
		return n;
	};
	root.render(R.createElement(A));
	await wait();
	return [log, c.innerHTML];
};
cases.caught_errors = async ({ React: R, ...x }) => {
	const log = [];
	let set;
	const B = boundary(R, log);
	const Bad = ({ n, when }) => {
		if (when === "render") throw new Error(n);
		R.useLayoutEffect(() => {
			if (when === "layout") throw new Error(n);
			return () => {
				if (when === "leaving") throw new Error(n);
			};
		}, []);
		return n;
	};
	const Broken = class extends R.Component {
		static getDerivedStateFromError() {
			return {};
		}
		render() {
			return this.props.children;
		}
	};
	const h = R.createElement;
	const A = () => {
		const [n, s] = R.useState(0);
		set = s;
		return [
			h(B, { key: 1, n: "a" }, h(Broken, null, h(Bad, { n: "r", when: "render" }))),
			h(
				B, { key: 2, n: "b" }, h(Bad, { n: "1", when: "layout" }),
				h(Bad, { n: "2", when: "layout" })
			),
			h(B, { key: 3, n: "c" }, n ? null : h(Bad, { n: "l", when: "leaving" })),
		];
	};
	const c = document.createElement("div");
	const onCaughtError = (e) => log.push(`logged ${e.message}`);
	x.ReactDOMClient.createRoot(c, { onCaughtError }).render(h(A));
	await wait();
	log.push(c.innerHTML);
	set(1);
	await wait();
	log.push(c.innerHTML);
	return log;
};
cases.failed_actions_reach_the_boundary = async ({ React: R, ...x }) => {
	const out = [];
	const B = boundary(R, []);
	const run = async (Use) => {
		const c = document.createElement("div");
		x.ReactDOMClient.createRoot(c, { onCaughtError() {} }).render(
			R.createElement(B, { n: "b" }, R.createElement(Use))
		);
		await wait();
		go();
		await wait(80);
		out.push(c.textContent);
	};
	let go;
	await run(() => {
		const [, start] = R.useTransition();
		go = () => start(() => {
			throw new Error("now");
		});
		return "a";
	});
	await run(() => {
		const [, start] = R.useTransition();
		go = () => start(async () => {
			await wait(5);
			throw new Error("later");
		});
		return "b";
	});
	await run(() => {
		const [s, act] = R.useActionState(async () => {
			throw new Error("action");
		}, "c");
		go = () => R.startTransition(() => act());
		return s;
	});
	return out;
};
cases.class_goes_with_what_it_showed = async ({ React: R, ...x }) => {
	const log = [];
	let set;
	class A extends R.Component {
		componentDidMount() {
			log.push(`mount ${this.props.n}`);
		}
		componentWillUnmount() {
			log.push(`unmount ${this.props.n}`);
		}
		render() {
			if (this.props.n === 2) throw new Error("no");
			return this.props.n;
		}
	}
	const T = () => {
		const [n, s] = R.useState(1);
		set = s;
		return R.createElement(A, { n });
	};
	const c = document.createElement("div");
	const quiet = { onCaughtError() {}, onUncaughtError() {} };
	x.ReactDOMClient.createRoot(c, quiet).render(
		R.createElement(boundary(R, []), { n: "b" }, R.createElement(T))
	);
	await wait();
	set(2);
	await wait();
	// The same with nobody to catch it.
	x.ReactDOMClient.createRoot(c, quiet).render(R.createElement(T));
	await wait();
	set(2);
	await wait();
	return log;
};
cases.force_update_derives_state = async ({ React: R, ...x }) => {
	let inst;
	let n = 0;
	class A extends R.Component {
		state = {};
		static getDerivedStateFromProps() {
			return { n: ++n };
		}
		render() {
			inst = this;
			return this.state.n;
		}
	}
	const { c } = await mount(x, R.createElement(A));
	inst.forceUpdate();
	await wait();
	return c.textContent;
};
cases.id_prefix = async ({ React: R, ...x }) => {
	const c = document.createElement("div");
	const A = () => R.useId();
	x.ReactDOMClient.createRoot(c, { identifierPrefix: "my-" }).render(R.createElement(A));
	await wait();
	return c.textContent.replace(/[0-9a-v]+_$/, "N_");
};
cases.updates_around_a_transition = async ({ React: R, ...x }) => {
	let set;
	const A = () => {
		const [n, s] = R.useState(1);
		set = s;
		return n;
	};
	const { c } = await mount(x, R.createElement(A));
	const out = [];
	R.startTransition(() => set(5));
	set(6);
	await wait();
	out.push(c.textContent);
	R.startTransition(() => set((v) => v * 2));
	set((v) => v + 1);
	await wait();
	out.push(c.textContent);
	return out;
};
cases.transition_keeps_what_is_shown = async ({ React: R, ...x }) => {
	const log = [];
	const data = new Map();
	const load = (k) => {
		if (!data.has(k)) data.set(k, later(`data ${k}`, 30));
		return data.get(k);
	};
	let go;
	let type;
	const Data = ({ k }) => (k ? R.use(load(k)) : "nothing yet");
	const A = () => {
		const [tab, setTab] = R.useState("");
		const [text, setText] = R.useState("");
		const [busy, start] = R.useTransition();
		go = (k) => start(() => setTab(k));
		type = setText;
		const late = R.useDeferredValue(text);
		const wait = { fallback: "loading" };
		return R.createElement(
			"div", null, busy ? "busy " : "", text, " ",
			R.createElement(R.Suspense, wait, R.createElement(Data, { k: tab })), " ",
			R.createElement(R.Suspense, wait, R.createElement(Data, { k: late }))
		);
	};
	const { c } = await mount(x, R.createElement(A));
	const watch = new MutationObserver(() => {
		if (log.at(-1) !== c.textContent) log.push(c.textContent);
	});
	watch.observe(c, { childList: true, subtree: true, characterData: true });
	go("a");
	await wait(400);
	type("b");
	await wait(400);
	return log;
};
cases.action_state_in_a_transition = async ({ React: R, ...x }) => {
	const out = [];
	for (const add of [(n, by) => n + by, async (n, by) => n + by]) {
		let act;
		const A = () => {
			const [s, dispatch, busy] = R.useActionState(add, 0);
			act = dispatch;
			return `${s} ${busy}`;
		};
		const { c } = await mount(x, R.createElement(A));
		for (const by of [1, 2]) {
			R.startTransition(() => act(by));
			await wait();
			out.push(c.textContent);
		}
	}
	return out;
};
cases.optimistic_after_an_await = async ({ React: R, ...x }) => {
	let add;
	const A = () => {
		const [shown, set] = R.useOptimistic("own");
		add = set;
		return shown;
	};
	const { c } = await mount(x, R.createElement(A));
	const out = [];
	R.startTransition(async () => {
		add("one");
		await later(0, 40);
		add("two");
		await later(0, 40);
	});
	await wait(20);
	out.push(c.textContent);
	await wait(40);
	out.push(c.textContent);
	await wait(120);
	out.push(c.textContent);
	return out;
};
cases.promise_made_in_render = async ({ React: R, ...x }) => {
	let n = 0;
	const own = async (v) => v;
	const Own = () => {
		n++;
		return R.use(own("own"));
	};
	const Kept = () => R.use(R.useState(() => own("kept"))[0]);
	const Both = async () => R.createElement("b", null, await own("both"));
	const { c } = await mount(
		x,
		[Own, Kept, Both].map((C, key) =>
			R.createElement(R.Suspense, { key, fallback: "wait" }, R.createElement(C))
		)
	);
	await wait(500);
	return [c.innerHTML, n < 20];
};
cases.text_back_from_a_fallback = async ({ React: R, ...x }) => {
	let set;
	const Data = ({ p }) => (p ? R.use(p) : "none");
	const A = () => {
		const [p, s] = R.useState(null);
		set = s;
		return R.createElement(
			R.Suspense, { fallback: "wait" }, p ? "new " : "old ", R.createElement(Data, { p })
		);
	};
	const { c } = await mount(x, R.createElement(A));
	const out = [c.textContent];
	set(later("data", 40));
	await wait(20);
	out.push(c.textContent);
	await wait(500);
	out.push(c.textContent);
	return out;
};
cases.back_from_a_fallback = async ({ React: R, ...x }) => {
	const log = [];
	const Say = speaker(R, log);
	const far = document.createElement("div");
	class Old extends R.Component {
		componentDidMount() {
			log.push("class did mount");
		}
		componentWillUnmount() {
			log.push("class will unmount");
		}
		render() {
			return "class ";
		}
	}
	const h = R.createElement;
	const Data = ({ p }) => {
		if (p) R.use(p);
		return h(Say, { n: "data" });
	};
	let set;
	const A = () => {
		const [p, s] = R.useState(null);
		set = s;
		return h(
			R.Suspense, { fallback: h("i", null, "wait") }, h("p", null, h(Say, { n: "kept" })),
			h(Old), x.ReactDOM.createPortal(h("u", null, "far"), far), p ? h(Data, { p }) : null
		);
	};
	const { c } = await mount(x, h(A));
	log.push("--");
	set(later("", 40));
	await wait(20);
	log.push("--", seen(c), seen(far));
	await wait(500);
	log.push("--", seen(c), seen(far));
	set(new Promise(() => {}));
	await wait();
	log.push("--");
	c.remove();
	return log;
};
cases.fallback_inside_a_fallback = async ({ React: R, ...x }) => {
	const h = R.createElement;
	let inner;
	let outer;
	const Data = ({ p }) => {
		if (p) R.use(p);
		return null;
	};
	const In = () => {
		const [p, s] = R.useState(null);
		inner = s;
		const fallback = h("i", null, "in waits");
		return h(R.Suspense, { fallback }, h("b", null, "in"), h(Data, { p }));
	};
	const A = () => {
		const [p, s] = R.useState(null);
		outer = s;
		const fallback = h("i", null, "waits");
		return h(R.Suspense, { fallback }, h(In), h("b", null, "out"), h(Data, { p }));
	};
	const { c } = await mount(x, h(A));
	const out = [];
	inner(new Promise(() => {}));
	await wait();
	out.push(seen(c));
	outer(later("", 20));
	await wait(5);
	out.push(seen(c));
	await wait(500);
	out.push(seen(c));
	return out;
};
cases.activity_hides_and_shows = async ({ React: R, ...x }) => {
	const h = R.createElement;
	const log = [];
	const Say = speaker(R, log);
	let mode;
	let more;
	const List = () => {
		const [n, s] = R.useState(1);
		more = s;
		return Array.from({ length: n }, (_, i) => h("i", { key: i }, i));
	};
	const A = () => {
		const [m, s] = R.useState("visible");
		mode = s;
		return h(
			R.Activity, { mode: m }, h(List),
			h(R.Activity, { mode: "hidden" }, h("b", null, "never")), h(Say, { n: "say" })
		);
	};
	const { c, root } = await mount(x, h(A));
	log.push(seen(c));
	mode("hidden");
	await wait(200);
	more(3);
	await wait(200);
	log.push(seen(c));
	mode("visible");
	await wait(200);
	log.push(seen(c));
	mode("hidden");
	await wait(200);
	log.push("--");
	root.unmount();
	await wait();
	return log;
};
cases.stylesheet_shared_and_kept = async ({ React: R, ...x }) => {
	let set;
	const h = R.createElement;
	const Style = () => h("style", { href: "shared", precedence: "p" }, ".q{color:red}");
	const A = () => {
		const [n, s] = R.useState(2);
		set = s;
		return Array.from({ length: n }, (_, key) => h(Style, { key }));
	};
	await mount(x, h(A));
	const count = () => document.head.querySelectorAll('style[data-href="shared"]').length;
	const out = [count()];
	for (const n of [1, 0, 1]) {
		set(n);
		await wait();
		out.push(count());
	}
	return out;
};
cases.custom_element_events = async ({ React: R, ...x }) => {
	const log = [];
	const say = (e) => log.push(`${e.type} ${e.nativeEvent ? "react" : "own"}`);
	const { c } = await mount(
		x,
		R.createElement(
			"x-button", { onClick: say, onClickCapture: say, onKeyDown: say, onchosen: say },
			R.createElement("i")
		)
	);
	fire(c.querySelector("i"), "click", {}, MouseEvent);
	fire(c.querySelector("i"), "keydown", { key: "a" }, KeyboardEvent);
	fire(c.firstChild, "chosen");
	return log;
};
cases.textarea_filled_by_a_script = async ({ React: R, ...x }) => {
	const log = [];
	const A = () => {
		const [v, set] = R.useState("a");
		const change = (e) => {
			log.push(e.target.value);
			set(e.target.value);
		};
		return R.createElement("textarea", { value: v, onChange: change });
	};
	const { c } = await mount(x, R.createElement(A));
	setVal(c.firstChild, "abc");
	fire(c.firstChild, "input");
	await wait();
	return [log, c.firstChild.value];
};
cases.number_attribute_after_blur = async ({ React: R, ...x }) => {
	const A = () => {
		const [v, set] = R.useState(10);
		const onChange = (e) => set(e.target.value);
		return R.createElement("input", { type: "number", value: v, onChange });
	};
	const { c } = await mount(x, R.createElement(A));
	const input = c.firstChild;
	input.focus();
	setVal(input, "7");
	fire(input, "input");
	await wait();
	const typing = input.getAttribute("value");
	input.blur();
	fire(input, "focusout", {}, FocusEvent);
	return [typing, input.getAttribute("value")];
};
