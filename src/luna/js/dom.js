// The plugins' DOM. Tidalfast has no web page; instead the UI describes its
// widgets as TIDAL-like markup (a HostTree, see src/luna/dom.rs), which is
// reconciled into this document by key. Plugins query, observe, restyle and
// extend it like TIDAL's page; what they change goes back to the UI as a
// DomOverlay (built here, coalesced to at most ~30 per second, only when
// something changed). Input on host widgets comes back as real DOM events.
//
// css.js (loaded next) parses stylesheets and computes the cascade.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const D = (L.dom = { __proto__: null });
	const flagged = new Set();
	// While the shims draw elements that are on no page (a settings panel's),
	// only what a plugin's own code does then counts as using the page, and
	// not what it does with the panel's elements.
	let offPage = 0;
	D.offPage = (fn) => {
		offPage++;
		try {
			return fn();
		} finally {
			offPage--;
		}
	};
	// The element a settings panel is drawn into.
	D.panelRoot = () => {
		const el = D.offPage(() => g.document.createElement("div"));
		el._panel = true;
		return el;
	};
	const inPanel = (node) => {
		while (node?.parentNode || node?.host instanceof Element) node = node.parentNode ?? node.host;
		return node?._panel === true;
	};
	// Flags the plugin changing the document (once); returns it.
	const touch = (node) => {
		if (reconciling) return undefined;
		const plugin = offPage > 0 ? L.pluginFromStack() : L.currentPlugin();
		if (plugin === undefined) return undefined;
		L.lateWork?.(plugin);
		if (flagged.has(plugin) || inPanel(node)) return plugin;
		flagged.add(plugin);
		try {
			L.callOp("plugin.uses_dom", { plugin });
		} catch {}
		return plugin;
	};
	const SVG_NS = "http://www.w3.org/2000/svg";
	const HTML_NS = "http://www.w3.org/1999/xhtml";
	let reconciling = false;

	// ---------------------------------------------------------------- dirty / flush
	// Anything that can change the overlay calls markDirty(); the overlay is
	// rebuilt on a runtime timer, at most every 33 ms, and only then.
	let dirty = false;
	let flushQueued = false;
	let lastFlush = 0;
	// Bumped by every change: cached cascades hold until it moves.
	let domGen = 0;
	D.domGen = () => domGen;
	D.bumpDomGen = () => {
		domGen++;
	};
	// A live collection reads its elements again after any change of the tree
	// or of an attribute (js/collections.js).
	const liveList = (read, target) => L.lists.live(read, () => nonStyleTreeVer, target);
	D.liveList = liveList;
	// One that asks for no attribute reads them again only when nodes came or
	// went: a loop over an element's 2,000 `children` that sets a class on
	// each read all of them 2,000 times.
	const nodesList = (read) => L.lists.live(read, () => nodesVer);
	const hostIds = new Set(["wimp"]);
	const hostClasses = new Set();
	let hostVocabVer = 0;
	D.hostIds = hostIds;
	D.hostClasses = hostClasses;
	D.hostVocabVer = () => hostVocabVer;
	const noteHostVocab = (attrs) => {
		const id = attrs.get("id");
		if (id && !hostIds.has(id)) {
			hostIds.add(id);
			hostVocabVer++;
		}
		const cls = attrs.get("class");
		if (cls) {
			for (const raw of cls.split(/\s+/)) {
				if (!raw) continue;
				const c = canonClass(raw);
				if (c && !hostClasses.has(c)) {
					hostClasses.add(c);
					hostVocabVer++;
				}
			}
		}
	};
	const isHostTracked = (el) => !!el && (el._hostKey !== undefined || el === html || el === body || el === wimp);
	const { ownerOf, runAs, setOwner } = L;
	const pushStackEntry = (stack, plugin, val) => {
		const i = stack.findIndex((e) => e.plugin === plugin);
		if (i >= 0) stack.splice(i, 1);
		stack.push({ plugin, val });
	};
	const dropStackPlugin = (stack, plugin) => {
		let removed = false;
		for (let i = stack.length - 1; i >= 0; i--) {
			if (stack[i].plugin === plugin) {
				stack.splice(i, 1);
				removed = true;
			}
		}
		return removed;
	};
	const cloneDecl = (d) => (d ? { value: d.value, important: !!d.important } : null);
	const noteHostStyleProp = (el, prop, prev, next) => {
		if (reconciling || !isHostTracked(el)) return;
		const by = L.currentPlugin();
		if (by === undefined) return;
		const m = (el._styleBy ??= new Map());
		let rec = m.get(prop);
		if (!rec) {
			rec = { base: cloneDecl(prev), stack: [] };
			m.set(prop, rec);
		}
		pushStackEntry(rec.stack, by, cloneDecl(next));
	};
	const noteHostAttr = (el, attr, prev, next, by) => {
		if (reconciling || !isHostTracked(el) || by === undefined) return;
		const m = (el._attrBy ??= new Map());
		let rec = m.get(attr);
		if (!rec) {
			const base = el._hostAttrs?.has(attr) ? el._hostAttrs.get(attr) : prev;
			rec = { base: base ?? null, stack: [] };
			m.set(attr, rec);
		}
		pushStackEntry(rec.stack, by, next ?? null);
	};
	const noteHostClass = (el, cls, wasPresent, nowPresent, by) => {
		if (reconciling || !isHostTracked(el) || by === undefined) return;
		const m = (el._classBy ??= new Map());
		let rec = m.get(cls);
		if (!rec) {
			const hostCls = el._hostAttrs ? (el._hostAttrs.get("class") ?? "").split(/\s+/).filter(Boolean) : null;
			rec = { base: hostCls ? hostCls.includes(cls) : !!wasPresent, stack: [] };
			m.set(cls, rec);
		}
		pushStackEntry(rec.stack, by, !!nowPresent);
	};
	const noteHostText = (el, val, by) => {
		if (reconciling || !isHostTracked(el) || by === undefined) return;
		const rec = (el._textBy ??= { base: el._hostTextVal ?? null, stack: [] });
		pushStackEntry(rec.stack, by, String(val ?? ""));
	};
	const noteHostRemoved = (el, by) => {
		if (reconciling || el._hostKey === undefined || by === undefined) return;
		const arr = (el._removedBy ??= []);
		if (!arr.includes(by)) arr.push(by);
		if (MENU_PARTS.has(el._hostKey)) Promise.resolve().then(() => el._pluginRemoved && closeMenu());
	};
	// The open context menu closes when a plugin takes it out of the
	// document (waveform-seekbar's rows do it on a click) as when its close
	// button is clicked.
	const MENU_PARTS = new Set(["contextmenu-box", "contextmenu", "contextmenu-list"]);
	const closeMenu = () => {
		try {
			L.reduxStore?.dispatch({ type: "contextMenu/CLOSE" });
		} catch {}
	};
	const noteHostMoved = (el, parent, by) => {
		if (reconciling || el._hostKey === undefined || by === undefined) return;
		const arr = (el._movedBy ??= []);
		pushStackEntry(arr, by, parent);
	};
	const wrapAdopted = (owner, list) => {
		const arr = [...(list ?? [])];
		const stamp = (items) => {
			const by = L.currentPlugin?.();
			if (by === undefined) return;
			for (const s of items) if (s && s._by === undefined) s._by = by;
		};
		stamp(arr);
		return new Proxy(arr, {
			get(t, k, r) {
				if (k === "push" || k === "unshift") {
					return (...items) => {
						touch();
						stamp(items);
						const n = Array.prototype[k].apply(t, items);
						if (owner.isConnected) cssChanged();
						return n;
					};
				}
				if (k === "splice") {
					return (start, del, ...items) => {
						touch();
						stamp(items);
						const out = Array.prototype.splice.call(t, start, del, ...items);
						if (owner.isConnected) cssChanged();
						return out;
					};
				}
				if (k === "pop" || k === "shift") {
					return () => {
						touch();
						const out = Array.prototype[k].call(t);
						if (owner.isConnected) cssChanged();
						return out;
					};
				}
				return Reflect.get(t, k, t);
			},
			set(t, k, v) {
				const ok = Reflect.set(t, k, v, t);
				if (typeof k === "string" && /^\d+$/.test(k)) {
					touch();
					if (v && v._by === undefined) {
						const by = L.currentPlugin?.();
						if (by !== undefined) v._by = by;
					}
					if (owner.isConnected) cssChanged();
				} else if (k === "length") {
					if (owner.isConnected) cssChanged();
				}
				return ok;
			},
		});
	};
	// Bumped by every change to the document a script can see (each
	// mutation record, made or not) and every restyle: what `qsa` keeps
	// holds until it moves. `nonStyleTreeVer` ignores pure inline `style`
	// attribute edits so sprite/animation ticks never wipe non-`[style]`
	// querySelector caches.
	let treeVer = 0;
	let nonStyleTreeVer = 0;
	let nodesVer = 0;
	// Bumped by anything a frame changes (see animation frames).
	let frameWork = 0;
	// What has to go out next is more than `stylePatch` below: the whole
	// overlay is built.
	let wholeDue = true;
	let hostMutGen = 1;
	let hasMovedHost = false;
	D.hostMutGen = () => hostMutGen;
	const bumpHost = () => {
		hostMutGen++;
	};
	let lsVer = 1;
	let mediaVer = 1;
	const vnodeJson = new WeakMap();
	const parentUp = (p) => p?.parentNode ?? (p instanceof ShadowRoot ? p.host : null);
	const bumpInjVer = (el) => {
		for (let p = el; p; p = parentUp(p)) {
			p._injTreeVer = (p._injTreeVer ?? 0) + 1;
			if (!L.page && (p._hostKey !== undefined || p === wimp || p === body || p === html)) break;
		}
	};
	D.bumpInjVer = bumpInjVer;
	const markDirty = () => {
		// TIDALFAST_LUNA_STATS: who makes every cascade start over.
		if (L.stat) L.stat(`restyle by ${L.pluginFromStack?.() ?? "host"}`, Date.now());
		flushFailures = 0;
		hostMutGen++;
		domGen++;
		treeVer++;
		nonStyleTreeVer++;
		frameWork++;
		dirty = true;
		wholeDue = true;
		if (flushQueued) return;
		flushQueued = true;
		const wait = Math.max(0, 33 - (Date.now() - lastFlush));
		L.internalTimeout(() => D.flush(), wait);
	};
	D.markDirty = markDirty;
	// An element's inline style changed (an animation loop moving a sprite):
	// the document's structure and the matched rules stay, so the cascade of
	// every other element is kept (css.js) and only this one is redone.
	let styleGen = 0;
	const restyled = new Set();
	// The overlay must be built again, but no selector can match differently
	// (a text node's data, an aria-/data- attribute no rule names).
	const markContentDirty = () => {
		// The UI's own text and aria-/data- changes (the playing second, a
		// title) leave the overlay as it was: it carries what plugins did.
		// Plugins reacting to them mark it themselves.
		if (reconciling) return;
		contentDirty();
	};
	const contentDirty = () => {
		flushFailures = 0;
		treeVer++;
		nonStyleTreeVer++;
		wholeDue = true;
		flushDue();
	};
	const flushDue = () => {
		flushFailures = 0;
		frameWork++;
		dirty = true;
		if (flushQueued) return;
		flushQueued = true;
		L.internalTimeout(() => D.flush(), Math.max(0, 33 - (Date.now() - lastFlush)));
	};
	// A picture or a frame finished loading: what is drawn changed (an
	// <img> without a CSS size takes its natural one), but no selector
	// reads whether an image has loaded, so every cascade stays. Each cover
	// of a page was a whole-page restyle as it came in, the page's first
	// one under a large theme again and again.
	D.loadedDirty = () => {
		mediaVer++;
		contentDirty();
	};
	// A plugin's own element whose inline style changed (a sprite's frame, an
	// animation loop moving it) changes that element and what inherits from
	// it, nothing else of the 350 kB overlay: the styles go out alone
	// (`sendStyles`) unless something else changed too. oneko's sleeping cat
	// made a whole build, about 50 ms with 18 plugins, four times a second.
	const stylePatch = new Set();
	const markStyleDirty = (el) => {
		restyled.add(el);
		styleGen++;
		noteLayout(el);
		const movedHost = el._hostKey === undefined && hasMovedHost && someDescendant(el, (n) => n._hostKey !== undefined);
		if (el._hostKey === undefined) bumpInjVer(el);
		if (el._hostKey !== undefined || movedHost) bumpHost();
		if (L.page || el._hostKey !== undefined || movedHost || el === html || el === body || el === wimp) {
			if (el === html || el === body || el === wimp) bumpHost();
			return contentDirty();
		}
		stylePatch.add(el);
		flushDue();
	};
	// The host rewrote an app element's inline style (`before` held its
	// declarations) and every property that changed is a custom property no
	// rule reads: TIDAL's progress bar sets `--progress` every second. No
	// element's style can change, so only that element's cascade is redone
	// (`getComputedStyle` reads the variable) and the overlay is not built
	// again; the overlay build that every second asked for came out the same
	// and cost the runtime most of its time at rest. Not on the page's roots
	// (their variables are the overlay's), nor round a plugin's element,
	// whose markup may name the variable.
	const NO_DECLS = new Map();
	const quietStyle = (el, before) => {
		if (!reconciling || el._hostKey === undefined || el === html || el === body || el === wimp) return false;
		const read = L.css?.varsRead?.();
		if (!read || L.css.attrMatters("style")) return false;
		const after = el._style?._m ?? NO_DECLS;
		const unread = (k) => k.startsWith("--") && !read.has(k);
		for (const [k, d] of after) {
			const b = before.get(k);
			if (b && b.value === d.value && !!b.important === !!d.important) continue;
			if (!unread(k)) return false;
		}
		for (const k of before.keys()) if (!after.has(k) && !unread(k)) return false;
		return !someDescendant(el, (n) => n._hostKey === undefined);
	};
	const styleSet = (el, before) => {
		if (!quietStyle(el, before)) return markStyleDirty(el);
		restyled.add(el);
		styleGen++;
	};
	const declsOf = (text) => (text ? new Map(parseDecls(text).map((d) => [d.name, d])) : NO_DECLS);
	// A style, class or matched attribute of an app element (or of the
	// page round them) changed: the boxes may move, and a box read before
	// the overlay goes out publishes it at once (see forced layout).
	let layoutDirty = false;
	const noteLayout = (el) => {
		if (el && (el._hostKey !== undefined || el.localName === "html" || el.localName === "body" || el.id === "wimp")) layoutDirty = true;
	};
	// Plugin elements whose own box a script read: the overlay lists them
	// (`measure`) and the UI's tree says where it drew them (`node_rects`).
	// A read that asks for one such box asks for all of them (`build`):
	// Chromium lays the whole page out once for a read and answers every
	// later read from that layout until something changes, so a script
	// that reads the box of each element in the page (DownloadManager walks
	// `body *`) waits for the UI once, not once per element.
	const wantRects = new Set();
	let askedRects = false;
	D.wantRect = (el) => {
		if (wantRects.has(el)) return;
		wantRects.add(el);
		askedRects = true;
		layoutDirty = true;
		bumpHost();
		contentDirty();
	};
	const SKIP = new Set(["style", "script", "link", "meta", "template", "head", "title", "noscript"]);
	// A plugin element whose box only the UI knows, not measured yet: one
	// inside another element, or one floating over the page whose size is
	// its content's. Elements the overlay never turns into VNodes (`_sprite`,
	// `<svg>` internals, `SKIP`, unassigned children of a shadow host) are
	// never measured by the UI and must not trigger layout waits.
	const unmeasured = (el) => {
		if (el.nodeType !== 1 || el._hostKey !== undefined || el._rect || !el.isConnected || el._pluginRemoved) return false;
		if (el._sprite || SKIP.has(el.localName)) return false;
		for (let p = el.parentNode; p instanceof Element; p = p.parentNode) {
			if (p._sprite || p.localName === "svg" || SKIP.has(p.localName)) return false;
		}
		if (el.parentNode?._shadow && !assignedSlotOf(el)) return false;
		const up = el.parentNode;
		return (up instanceof Element && up !== html && up !== body && up !== wimp) || floatsUnsized(el);
	};
	// ---------------------------------------------------------------- style passes
	// A browser works out the style of an element it was given at its next
	// frame (or when `getComputedStyle` asks), and a change after that is
	// what a transition runs from: a canvas inserted at `opacity: 0` and given
	// `.visible` a frame later fades in. The overlay goes out at most every
	// 33 ms, so both can land in the first overlay that shows the element;
	// the style it had at its first pass goes with it (`VNode.from`), only
	// for elements with a `transition`.
	const fresh = new Set();
	D.freshCount = () => fresh.size;
	let freshArmed = false;
	let shownBefore = new Map();
	const noteFresh = (el) => {
		fresh.add(el);
		if (freshArmed) return;
		freshArmed = true;
		L.internalTimeout(() => D.styleTick(), 16);
	};
	D.styleTick = () => {
		freshArmed = false;
		if (!fresh.size) return;
		const roots = [...fresh];
		fresh.clear();
		if (!L.css?.styleNow) return;
		let budget = 2000;
		const walk = (el) => {
			if (budget-- <= 0) return;
			if (el._vid === undefined || !shownBefore.has(el._vid)) {
				const st = L.css.styleNow(el);
				if (st) {
					el._before = st;
					if (el._hostKey === undefined) bumpInjVer(el);
				}
			}
			for (const c of el.childNodes) if (c instanceof Element) walk(c);
		};
		for (const root of roots) if (root.isConnected) walk(root);
	};
	// The properties a transition can move, as the element had them at its
	// first style pass: all of them, so a missing one reads as unset.
	const MOVING = ["opacity", "transform", "color", "background-color", "border", "border-color", "width", "height", "transition"];
	const beforeOf = (before, now) => {
		let differs = false;
		const out = {};
		for (const k of MOVING) {
			if (before[k] !== undefined) out[k] = before[k];
			if (k !== "transition" && (before[k] ?? null) !== (now?.[k] ?? null)) differs = true;
		}
		return differs ? out : null;
	};
	// Attributes whose changes cannot affect matching unless a selector names
	// them (pseudo-classes such as :checked or :disabled read other ones).
	// Any other attribute no selector names (an SVG `width`, `d` or `fill`
	// a plugin repaints, a `title`) only changes what is drawn too, so the
	// cascades of every element stay (a full recascade of a big page costs
	// ~100 ms, and star-ratings repaints its stars every 1.5 s).
	const MATCH_ATTRS = new Set(["class", "id", "checked", "disabled", "selected", "open", "type", "hidden", "lang", "dir"]);
	const attrChanged = (k, el) => {
		const name = String(k).toLowerCase();
		// Which slot a host's child goes to, and what `::part` reaches:
		// the whole page is matched again (shadow trees are few).
		if (el && (name === "slot" || name === "part" || name === "exportparts" || (name === "name" && el.localName === "slot")) && D.shadowRoots().length) {
			markDirty();
			D.slotsMayChange();
		} else if (el && (el.localName === "style" || el.localName === "link") && (name === "disabled" || name === "media" || name === "rel" || name === "href")) {
			if (L.stat) L.stat(`restyle for [${name}] on ${el?.localName}`, Date.now());
			L.css?.sheetAttrChanged?.(el, name);
			cssChanged();
		} else if (!MATCH_ATTRS.has(name) && !L.css?.attrMatters(name)) {
			if (el._hostKey === undefined) bumpInjVer(el);
			else if (!reconciling) bumpHost();
			markContentDirty();
		} else if (el && !SHEET_TAGS.has(el.localName) && L.css) {
			noteLayout(el);
			if (el._hostKey === undefined) bumpInjVer(el);
			else if (!reconciling) bumpHost();
			markMatchDirty(el);
		} else {
			noteLayout(el);
			if (L.stat) L.stat(`restyle for [${name}] on ${el?.localName}`, Date.now());
			markDirty();
		}
	};
	// Elements whose attributes change the style sheets themselves
	// (`disabled`, `media`), or whose subtree is the whole page anyway.
	const SHEET_TAGS = new Set(["style", "link", "html", "body"]);
	// A class, id or other matched attribute changed on `el`: `el` and what
	// is inside it can match differently, and where a rule reads siblings
	// (`.x + i`, `:nth-child(2 of .x)`) so can its siblings: its parent is
	// noted as reshaped. css.js matches those again (and the ancestors a
	// `:has` rule may match) and keeps every other element's cascade, as it
	// does for inserted nodes. tidal-genres and star-ratings retag their
	// badges several times a second; each was a full recascade of the page.
	const markMatchDirty = (el) => {
		if (L.stat) L.stat(`rematch by ${L.pluginFromStack?.() ?? "host"}`, Date.now());
		inserted.add(el);
		if (el.parentNode) reshaped.add(el.parentNode);
		structGen++;
		contentDirty();
	};
	// A field's value or checkedness set by a script (a select's pick, a
	// form's reset): what reads it (`:checked`, `:placeholder-shown`, a
	// `:has()` round it) is the field, what is inside it, its siblings and
	// its ancestors, as for a changed class; every other element keeps its
	// cascade. visiuun.dj sets its panel's select once a second, and each
	// time the whole page was matched again.
	const markFormState = (el) => (el?.isConnected ? markMatchDirty(el) : contentDirty());
	D.markFormState = markFormState;
	// Nodes inserted or removed: css.js keeps the cascades of every element
	// a change cannot reach and redoes the inserted subtrees, the siblings a
	// sibling or position rule reads and the ancestors a `:has` rule may
	// match (tidal-genres re-renders its badges on every mutation in the
	// document, each time a full recascade of the page before).
	let structGen = 0;
	const inserted = new Set();
	const markStructDirty = (node) => {
		if (L.stat) L.stat(`restructure by ${L.pluginFromStack?.() ?? "host"}`, Date.now());
		if (node) inserted.add(node);
		structGen++;
		D.slotsMayChange?.();
		contentDirty();
	};
	D.structGen = () => structGen;
	D.takeInserted = () => {
		const out = [...inserted];
		inserted.clear();
		return out;
	};
	// The parents nodes were removed from (`:has` may stop matching them).
	const detachedFrom = new Set();
	D.takeDetached = () => {
		const out = [...detachedFrom];
		detachedFrom.clear();
		return out;
	};
	// The nodes whose children came, went or moved, or one of whose
	// children's classes changed: where a rule reads siblings or position
	// (`+`, `~`, `:nth-child`, `:empty`...), css.js matches their children
	// again, not the whole page.
	const reshaped = new Set();
	D.takeReshaped = () => {
		const out = [...reshaped];
		reshaped.clear();
		return out;
	};	D.styleGen = () => styleGen;
	// The pointer moved or a press started/ended. Only the elements whose
	// `:hover` / `:active` state changed (those over the old one and not the
	// new one, and the other way round) that a matching compound can match
	// (`subjects`), and what a selector can reach from them, can match
	// differently. When nothing matches (or `tryForgetState` sees nothing
	// cached can change), no generation bumps and no overlay build runs.
	let hoverGen = 0;
	let activeGen = 0;
	const hoverTops = new Set();
	const activeTops = new Set();
	const flatAnc = (e) => e.parentElement ?? (e.parentNode instanceof ShadowRoot ? e.parentNode.host : null);
	const collectStateChanged = (was, now, subjects) => {
		const chain = (e) => {
			const out = new Set();
			for (let x = e; x; x = flatAnc(x)) out.add(x);
			return out;
		};
		const overWas = chain(was);
		const overNow = chain(now);
		const changed = [];
		const add = (e, other) => {
			for (let x = e; x && !other.has(x); x = flatAnc(x)) if (subjects.some((c) => compoundTest(x, c, null))) changed.push(x);
		};
		add(was, overNow);
		add(now, overWas);
		return changed;
	};
	const stateMoved = (which, was, now, subjects) => {
		const changed = collectStateChanged(was, now, subjects);
		if (!changed.length) return;
		const eager = L.css?.tryForgetState?.(which, changed);
		if (eager === false) return;
		if (which === "active") {
			if (eager === null) for (const x of changed) activeTops.add(x);
			activeGen++;
		} else {
			if (eager === null) for (const x of changed) hoverTops.add(x);
			hoverGen++;
		}
		if (eager === true) L.css.syncStateGen(which);
		contentDirty();
	};
	const hoverMoved = (was, now, subjects) => stateMoved("hover", was, now, subjects);
	const activeMoved = (was, now, subjects) => stateMoved("active", was, now, subjects);
	// A hovered or pressed element taken out of the document (the row under
	// the pointer scrolled away, or a pressed button removed): the elements
	// that held it lose `:hover` / `:active` as it goes, so its ancestor
	// chain is kept (`unhover` / `unpress`) and css.js forgets matching
	// elements before using any cascade (`loseHover` / `loseActive`).
	let hoverLost = null;
	let activeLost = null;
	// What held that element as it went: the pointer is still in there, so
	// the next one it comes over (a row made anew) is all it enters.
	let hoverHeld = null;
	const holdHover = (c) => {
		const at = hoverHeld ?? hovered;
		if (!at || !c.isConnected || !flatContains(c, at)) return;
		const p = parentForEvents(c);
		hoverHeld = p instanceof ShadowRoot ? p.host : p;
	};
	const unhover = (c) => {
		if (!hovered || !(c instanceof Element) || !c.isConnected || !(c === hovered || flatContains(c, hovered))) return;
		hoverLost ??= new Set();
		for (let x = hovered; x; x = flatAnc(x)) hoverLost.add(x);
	};
	const unpress = (c) => {
		if (!pressed || !(c instanceof Element) || !c.isConnected || !(c === pressed || flatContains(c, pressed))) return;
		activeLost ??= new Set();
		for (let x = pressed; x; x = flatAnc(x)) activeLost.add(x);
	};
	D.loseHover = (subjects) => {
		if (!hoverLost) return;
		const lost = hoverLost;
		hoverLost = null;
		// No `:hover` rule, or one any element may answer (the next hover
		// event restyles the page then).
		if (!subjects) return;
		let hit = false;
		for (const x of lost)
			if (subjects.some((c) => compoundTest(x, c, null))) {
				hoverTops.add(x);
				hit = true;
			}
		if (hit) hoverGen++;
	};
	D.loseActive = (subjects) => {
		if (!activeLost) return;
		const lost = activeLost;
		activeLost = null;
		if (!subjects) return;
		let hit = false;
		for (const x of lost)
			if (subjects.some((c) => compoundTest(x, c, null))) {
				activeTops.add(x);
				hit = true;
			}
		if (hit) activeGen++;
	};
	D.hoverGen = () => hoverGen;
	D.activeGen = () => activeGen;
	// Moves when any of the six generations does (each only grows).
	D.genSum = () => domGen + structGen + styleGen + hoverGen + activeGen + cssVersion;
	D.takeHoverTops = () => {
		const out = [...hoverTops];
		hoverTops.clear();
		return out;
	};
	D.takeActiveTops = () => {
		const out = [...activeTops];
		activeTops.clear();
		return out;
	};
	D.takeRestyled = () => {
		const out = [...restyled];
		restyled.clear();
		return out;
	};
	let cssVersion = 0;
	const cssChanged = () => {
		if (L.stat) L.stat("restyle for a style sheet", Date.now());
		cssVersion++;
		bumpHost();
		contentDirty();
	};
	D.cssChanged = cssChanged;
	D.cssVersion = () => cssVersion;

	// ---------------------------------------------------------------- events
	const EP = g.Event.prototype;
	EP.stopPropagation = function () {
		this._stopProp = true;
	};
	EP.stopImmediatePropagation = function () {
		this._stopProp = true;
		this._stop = true;
	};
	// Only while it is dispatched, and without the nodes of a closed shadow
	// tree the current listener is not inside.
	EP.composedPath = function () {
		if (!this._path || !this.currentTarget) return [];
		const cur = this.currentTarget === g ? winTarget : this.currentTarget;
		const hidden = (n) => {
			for (let r = n instanceof ShadowRoot ? n : treeOf(n); r; r = treeOf(r.host)) if (r.mode === "closed" && retarget(n, cur) !== n) return true;
			return false;
		};
		return this._path.filter((n) => n === winTarget || !hidden(n)).map((n) => (n === winTarget ? g : n));
	};
	Object.defineProperty(EP, "cancelBubble", { get() { return !!this._stopProp; }, set(v) { if (v) this._stopProp = true; }, configurable: true });
	Object.defineProperty(EP, "returnValue", { get() { return !this.defaultPrevented; }, set(v) { if (v === false) this.preventDefault(); }, configurable: true });
	Object.defineProperty(EP, "srcElement", { get() { return this.target; }, configurable: true });
	EP.initEvent = function (type, bubbles, cancelable) {
		this.type = type;
		this.bubbles = !!bubbles;
		this.cancelable = !!cancelable;
	};
	for (const [k, v] of Object.entries({ NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 })) g.Event[k] = v;
	const pick = (o, init, defaults) => {
		for (const k of Object.keys(defaults)) o[k] = init?.[k] ?? defaults[k];
	};
	const modKeys = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
	class UIEvent extends g.Event {
		constructor(t, i = {}) {
			super(t, i);
			pick(this, i, { view: null, detail: 0, composed: false });
		}
	}
	class MouseEvent extends UIEvent {
		constructor(t, i = {}) {
			super(t, i);
			pick(this, i, { clientX: 0, clientY: 0, screenX: 0, screenY: 0, pageX: i.clientX ?? 0, pageY: i.clientY ?? 0, offsetX: 0, offsetY: 0, movementX: 0, movementY: 0, button: 0, buttons: 0, relatedTarget: null, ...modKeys });
			this.x = this.clientX;
			this.y = this.clientY;
		}
		getModifierState(k) {
			return { Control: this.ctrlKey, Shift: this.shiftKey, Alt: this.altKey, Meta: this.metaKey }[k] ?? false;
		}
	}
	class WheelEvent extends MouseEvent {
		constructor(t, i = {}) {
			super(t, i);
			pick(this, i, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 });
			this.wheelDelta = -this.deltaY;
			this.wheelDeltaY = -this.deltaY;
		}
	}
	WheelEvent.DOM_DELTA_PIXEL = 0;
	WheelEvent.DOM_DELTA_LINE = 1;
	WheelEvent.DOM_DELTA_PAGE = 2;
	const keyCodes = { Enter: 13, Escape: 27, " ": 32, Space: 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Backspace: 8, Tab: 9, Delete: 46, Home: 36, End: 35, PageUp: 33, PageDown: 34 };
	const keyCodeOf = (key) => {
		if (keyCodes[key]) return keyCodes[key];
		const f = /^F(\d{1,2})$/.exec(key ?? "");
		if (f) return 111 + Number(f[1]);
		if (typeof key === "string" && key.length === 1) return key.toUpperCase().charCodeAt(0);
		return 0;
	};
	class KeyboardEvent extends UIEvent {
		constructor(t, i = {}) {
			super(t, i);
			pick(this, i, { key: "", code: "", location: 0, repeat: false, isComposing: false, ...modKeys });
			this.keyCode = i.keyCode ?? 0;
			this.which = i.which ?? this.keyCode;
			this.charCode = i.charCode ?? 0;
		}
		getModifierState(k) {
			return MouseEvent.prototype.getModifierState.call(this, k);
		}
	}
	class FocusEvent extends UIEvent {
		constructor(t, i = {}) {
			super(t, i);
			this.relatedTarget = i.relatedTarget ?? null;
		}
	}
	class InputEvent extends UIEvent {
		constructor(t, i = {}) {
			super(t, i);
			pick(this, i, { data: null, inputType: "", isComposing: false });
			if (i?.dataTransfer) Object.defineProperty(this, "_dataTransfer", { value: i.dataTransfer });
		}
	}
	Object.assign(g, { UIEvent, MouseEvent, WheelEvent, KeyboardEvent, FocusEvent, InputEvent });
	g.PointerEvent = class PointerEvent extends MouseEvent {
		constructor(t, i = {}) {
			super(t, i);
			pick(this, i, { pointerId: 0, pointerType: "", isPrimary: false, width: 1, height: 1, pressure: 0 });
		}
	};
	g.DragEvent = class DragEvent extends MouseEvent {
		constructor(t, i = {}) {
			super(t, i);
			this.dataTransfer = i.dataTransfer ?? null;
		}
	};
	for (const n of ["ClipboardEvent", "AnimationEvent", "TransitionEvent", "ProgressEvent", "ErrorEvent", "PopStateEvent", "StorageEvent", "MessageEvent"])
		g[n] ??= class extends g.Event {
			constructor(t, i = {}) {
				super(t, i);
				for (const [k, v] of Object.entries(i)) if (!(k in this)) this[k] = v;
			}
		};

	// What a listener calls, and as which plugin. The lists are on the node,
	// where every plugin reaches them: what one writes over there must not
	// run as another.
	const calls = L.notes();
	const listener = (l) => {
		calls.set(l, { cb: l.cb, plugin: l.plugin });
		return l;
	};
	// Listener storage shared by nodes and the window.
	class Target extends g.EventTarget {
		addEventListener(type, cb, opts) {
			const domish = this instanceof Node || this === winTarget;
			if (domish) touch(this);
			if (!cb) return;
			const capture = typeof opts === "boolean" ? opts : !!opts?.capture;
			const ls = (this._ls ??= new Map());
			let arr = ls.get(type);
			if (!arr) ls.set(type, (arr = []));
			if (arr.some((l) => l.cb === cb && l.capture === capture)) return;
			const l = listener({ __proto__: null, cb, capture, once: typeof opts === "object" && !!opts?.once, passive: typeof opts === "object" && !!opts?.passive, plugin: L.currentPlugin() });
			arr.push(l);
			const signal = typeof opts === "object" ? opts?.signal : null;
			if (signal) {
				if (signal.aborted) return this.removeEventListener(type, cb, opts);
				signal.addEventListener?.("abort", () => this.removeEventListener(type, cb, opts));
			}
			if (domish) listensChanged();
		}
		removeEventListener(type, cb, opts) {
			const capture = typeof opts === "boolean" ? opts : !!opts?.capture;
			const arr = this._ls?.get(type);
			if (!arr) return;
			const i = arr.findIndex((l) => l.cb === cb && l.capture === capture);
			if (i < 0) return;
			arr[i].removed = true;
			arr.splice(i, 1);
			if (!arr.length) this._ls.delete(type);
			if (this instanceof Node || this === winTarget) listensChanged();
		}
		dispatchEvent(ev) {
			return dispatch(this, ev);
		}
	}
	const listensChanged = () => {
		lsVer++;
		bumpHost();
		contentDirty();
	};
	// A listener of the runtime's own (React's at its roots), which hears
	// what reaches the node but asks the page for nothing: it makes no
	// element clickable, and no event is sent for it.
	const listenQuietly = (node, type, cb, capture, plugin) => {
		const ls = (node._ls ??= new Map());
		if (!ls.has(type)) ls.set(type, []);
		ls.get(type).push(listener({ __proto__: null, cb, capture, once: false, passive: false, plugin, quiet: true }));
	};
	const winTarget = new Target();
	// A node a slot shows goes on to the slot (then its tree, then the host).
	const parentForEvents = (n) => (n.parentNode?._shadow ? (assignedSlotOf(n) ?? n.parentNode) : n.parentNode) ?? (n === g.document ? winTarget : n instanceof ShadowRoot ? n.host : null);
	// `phase` is the event's phase; at the target (2) `only` runs the
	// capturing listeners first, then the others, as Chromium does.
	const invoke = (node, ev, phase, only) => {
		// TIDAL's root (React's handlers run there) heard it bubble.
		if (node === D.wimp && phase !== 1) ev._root = true;
		// The document heard it bubble, where TIDAL's own key shortcuts run
		// before the listeners plugins add there later.
		else if (node === g.document && phase === 3) ev._docBubble = true;
		if (node === g.document && phase !== 1 && only !== "capture" && ev.type === "securitypolicyviolation") L.onCspViolation?.(ev);
		const arr = node._ls?.get(ev.type);
		const self = node === winTarget ? g : node;
		ev.currentTarget = self;
		ev.eventPhase = phase;
		if (arr)
			for (const l of [...arr]) {
				if ((phase === 1 || only === "capture") && !l.capture) continue;
				if ((phase === 3 || only === "bubble") && l.capture) continue;
				const call = calls.of(l);
				if (l.removed || call === undefined) continue;
				if (l.once) node.removeEventListener(ev.type, l.cb, { capture: l.capture });
				ev._inPassive = l.passive;
				try {
					runAs(call.plugin, () => (typeof call.cb === "function" ? call.cb.call(self, ev) : call.cb.handleEvent(ev)));
				} catch (err) {
					L.reportError(err);
				}
				ev._inPassive = false;
				if (ev._stop) return;
			}
	};
	const dispatch = (target, ev) => {
		const path = [];
		const own = target === winTarget ? g : target;
		// A related target (mouseover's, focusin's) in a shadow tree, or
		// the target in one: each listener sees it as its own tree does.
		const rel = ev.relatedTarget instanceof Node && (treeOf(ev.relatedTarget) || (own instanceof Node && treeOf(own))) ? ev.relatedTarget : null;
		// One that is the target as the target's own tree sees it (moving
		// from a host's shadow tree onto the host) is not dispatched.
		if (rel && own instanceof Node && own !== rel && retarget(rel, own) === own) return true;
		// An event that is not `composed` stays in the shadow tree it
		// started in (its root is the last node it reaches); one with a
		// related target in a shadow tree ends where it would leave that
		// tree for a host that holds them both (Chromium: moving between
		// two nodes of one shadow tree does not reach the host).
		for (let n = target; n; ) {
			path.push(n);
			if (n instanceof ShadowRoot && !ev.composed) break;
			const p = parentForEvents(n);
			if (rel && n instanceof ShadowRoot && p === n.host && retarget(rel, p) === p && retarget(own, p) === p) break;
			n = p;
		}
		ev.target = own;
		ev._path = path;
		// Inside a shadow tree, each listener sees the target as its own
		// tree does: the host of each shadow tree it is not inside.
		const shadowed = own instanceof Node && treeOf(own) !== null;
		const at = (i, phase, only) => {
			const seen = path[i] === winTarget ? g.document : path[i];
			if (shadowed) ev.target = retarget(own, seen);
			if (rel) ev.relatedTarget = retarget(rel, seen);
			invoke(path[i], ev, phase, only);
		};
		// The host of a shadow tree the target is in is a target too: it
		// hears an event that does not bubble (a `focus`).
		const isTarget = (n) => n === path[0] || (shadowed && n._shadow && retarget(own, n) === n);
		// A stop set before dispatching (cancelBubble) holds; the flags
		// clear when the dispatch ends.
		for (let i = path.length - 1; i >= 0 && !ev._stopProp; i--) at(i, isTarget(path[i]) ? 2 : 1, "capture");
		for (let i = 0; i < path.length && !ev._stopProp; i++) {
			if (isTarget(path[i])) at(i, 2, "bubble");
			else if (ev.bubbles) at(i, 3, "bubble");
		}
		// Afterwards the target is what the document sees, and none when
		// that is still inside a shadow tree (Chromium).
		const last = path.at(-1) === winTarget ? g.document : path.at(-1);
		if (shadowed) {
			const t = retarget(own, last);
			ev.target = treeOf(t) ? null : t;
		}
		if (rel) {
			const r = retarget(rel, last);
			ev.relatedTarget = treeOf(r) ? null : r;
		}
		ev.currentTarget = null;
		ev.eventPhase = 0;
		// What the app's input reads after the dispatch (a key stopped
		// before the document heard it).
		ev._wasStopped = !!ev._stopProp;
		ev._stopProp = false;
		ev._stop = false;
		return !ev.defaultPrevented;
	};
	// Sets a field's property as the user's own input does: past the property
	// a library put on the element itself (React knows a script's changes from
	// the user's by that).
	const setRaw = (el, key, v) => {
		for (let p = Object.getPrototypeOf(el); p; p = Object.getPrototypeOf(p)) {
			const d = Object.getOwnPropertyDescriptor(p, key);
			if (d) return void d.set.call(el, v);
		}
	};
	// A click with the browser's activation behaviour: a checkbox or radio
	// button changes before the listeners run (back again when one cancels)
	// and then reports `input` and `change`; a click elsewhere in a `<label>`
	// clicks its control (multipleplaylists' rows, a box and a title), and one
	// on a form's submit or reset button submits or resets the form.
	const clickWith = (el, ev) => {
		// A disabled button, input, select or text area, or something inside
		// one, takes no clicks, from the pointer or from `.click()`
		// (OneClickLyrics' button while the song has no words).
		for (let n = el; n && n.nodeType === 1; n = n.parentNode) {
			if (/^(button|input|select|textarea)$/.test(n.localName)) {
				if (n.hasAttribute("disabled")) return false;
				break;
			}
		}
		const kind = el?.localName === "input" ? String(el.getAttribute("type") ?? "").toLowerCase() : "";
		const box = (kind === "checkbox" || kind === "radio") && !el.hasAttribute("disabled");
		let was = false;
		let others = [];
		if (box) {
			was = el.checked;
			if (kind === "radio") {
				const name = el.getAttribute("name");
				others = name ? [...el.getRootNode().querySelectorAll('input[type="radio"]')].filter((r) => r !== el && r.getAttribute("name") === name && r.form === el.form && r.checked) : [];
				for (const r of others) setRaw(r, "checked", false);
			}
			setRaw(el, "checked", kind === "checkbox" ? !was : true);
		}
		const ok = dispatch(el, ev);
		if (box) {
			if (!ok) {
				setRaw(el, "checked", was);
				for (const r of others) setRaw(r, "checked", true);
			} else if (el.checked !== was) {
				dispatch(el, new InputEvent("input", { bubbles: true, composed: true }));
				dispatch(el, new g.Event("change", { bubbles: true }));
			}
			return ok;
		}
		if (ok && kind === "file" && el._hostKey === undefined && !el.hasAttribute("disabled")) {
			el.showPicker?.();
			return ok;
		}
		if (!ok || typeof el?.closest !== "function") return ok;
		// Clicking [data-test="context-menu-close-button"] closes the native menu.
		const closeMenuBtn = el.closest('[data-test="context-menu-close-button"]');
		if (closeMenuBtn) {
			closeMenu();
			return ok;
		}
		// Native <details>/<summary> click toggle + non-bubbling "toggle" event.
		const summary = el.closest("summary");
		if (summary && summary.parentElement?.localName === "details") {
			const details = summary.parentElement;
			const firstSummary = details.childNodes.find((c) => c.localName === "summary");
			if (firstSummary === summary) {
				const innerCtrl = el.closest("a, button, input, select, textarea");
				if (!innerCtrl || !summary.contains(innerCtrl)) {
					details.toggleAttribute("open");
					dispatch(details, new g.Event("toggle", { bubbles: false }));
					return ok;
				}
			}
		}
		// <a download href="..."> triggers the native save dialog (data:/blob:/http).
		const anchor = el.closest("a");
		if (anchor && anchor.hasAttribute("download")) {
			const href = anchor.getAttribute("href");
			if (href) {
				const rawName = String(anchor.getAttribute("download") ?? "");
				const sepIdx = Math.max(rawName.lastIndexOf("/"), rawName.lastIndexOf("\\"));
				const baseName = (sepIdx >= 0 ? rawName.slice(sepIdx + 1) : rawName).trim();
				const filename =
					!baseName ||
					baseName === "." ||
					baseName === ".." ||
					baseName.includes("..") ||
					/[\x00-\x1f\x7f<>:"|?*]/.test(baseName)
						? "download"
						: baseName;
				const plugin = L.pluginFromStack?.() ?? L.running ?? null;
				const saveBytes = (bytes) =>
					L.callOpAsync("file_dialog", {
						plugin,
						kind: "save",
						defaultPath: filename,
						contentBase64: L.b64enc(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes)),
					}).catch((err) => L.reportError?.(err));
				if (href.startsWith("data:")) {
					const comma = href.indexOf(",");
					if (comma >= 0) {
						const meta = href.slice(5, comma);
						const payload = href.slice(comma + 1);
						try {
							const bytes = /;base64/i.test(meta) ? L.b64dec(decodeURIComponent(payload)) : L.utf8enc(decodeURIComponent(payload));
							saveBytes(bytes);
						} catch (err) {
							L.reportError?.(err);
						}
					}
				} else if (href.startsWith("blob:")) {
					const blob = L.blobUrls?.get(href);
					if (blob && typeof blob.arrayBuffer === "function") {
						blob.arrayBuffer().then(saveBytes).catch((err) => L.reportError?.(err));
					} else if (typeof g.fetch === "function") {
						g.fetch(href)
							.then((r) => r.arrayBuffer())
							.then(saveBytes)
							.catch((err) => L.reportError?.(err));
					}
				} else if (/^https?:/i.test(href) && typeof g.fetch === "function") {
					g.fetch(href)
						.then((r) => (r.ok ? r.arrayBuffer() : Promise.reject(new Error(`HTTP ${r.status}`))))
						.then(saveBytes)
						.catch((err) => L.reportError?.(err));
				}
				return ok;
			}
		}
		const button = el.closest("button, input");
		if (button?.form && button.form._hostKey === undefined) {
			if (button.type === "submit" || button.type === "image") button.form.requestSubmit(button);
			else if (button.type === "reset") button.form.reset();
		}
		const label = el.closest("label");
		if (!label) return ok;
		const inner = el.closest("a, button, input, select, textarea");
		if (inner && label.contains(inner)) return ok;
		const id = label.getAttribute("for");
		const control = id ? doc.getElementById(id) : label.querySelector("input, select, textarea, button");
		if (control && control !== el && !control.hasAttribute("disabled")) {
			// A click on a field's name is one in the field, which takes the keys.
			if (!/^(button|checkbox|color|file|image|radio|range|reset|select-.*|submit)$/.test(control.type)) control.focus();
			control.click();
		}
		return ok;
	};
	const onTypes = ["click", "dblclick", "contextmenu", "wheel", "mousedown", "mouseup", "mousemove", "mouseenter", "mouseleave", "mouseover", "mouseout", "pointerdown", "pointerup", "pointermove", "pointerenter", "pointerleave", "keydown", "keyup", "keypress", "input", "change", "focus", "blur", "scroll", "resize", "load", "error", "submit", "fullscreenchange", "animationend", "transitionend", "dragstart", "drop", "dragover", "loadstart", "loadedmetadata", "loadeddata", "canplay", "canplaythrough", "play", "playing", "pause", "ended", "seeking", "seeked", "timeupdate", "durationchange", "ratechange", "emptied", "abort", "afterprint", "animationcancel", "animationiteration", "animationstart", "appinstalled", "auxclick", "beforecopy", "beforecut", "beforeinput", "beforeinstallprompt", "beforematch", "beforepaste", "beforeprint", "beforetoggle", "beforeunload", "beforexrselect", "cancel", "close", "command", "contentvisibilityautostatechange", "contextlost", "contextrestored", "copy", "cuechange", "cut", "devicemotion", "deviceorientation", "deviceorientationabsolute", "drag", "dragend", "dragenter", "dragleave", "encrypted", "formdata", "freeze", "fullscreenerror", "gamepadconnected", "gamepaddisconnected", "gotpointercapture", "hashchange", "invalid", "languagechange", "lostpointercapture", "message", "messageerror", "mousewheel", "offline", "online", "pagehide", "pagereveal", "pageshow", "pageswap", "paste", "pointercancel", "pointerlockchange", "pointerlockerror", "pointerout", "pointerover", "pointerrawupdate", "popstate", "prerenderingchange", "progress", "readystatechange", "rejectionhandled", "reset", "resume", "scrollend", "scrollsnapchange", "scrollsnapchanging", "search", "securitypolicyviolation", "select", "selectionchange", "selectstart", "slotchange", "stalled", "storage", "suspend", "toggle", "transitioncancel", "transitionrun", "transitionstart", "unhandledrejection", "unload", "visibilitychange", "volumechange", "waiting", "waitingforkey", "webkitanimationend", "webkitanimationiteration", "webkitanimationstart", "webkitfullscreenchange", "webkitfullscreenerror", "webkittransitionend"];
	// `rec`, an `on...` handler's listener, calls `fn` from now on.
	const handles = (rec, fn, plugin) =>
		calls.set(rec, {
			cb(ev) {
				if (fn.call(this, ev) === false) ev.preventDefault();
			},
			plugin,
		});
	// The window keeps its own definitions of the names added later.
	const onTypesBase = new Set(["click", "dblclick", "contextmenu", "wheel", "mousedown", "mouseup", "mousemove", "mouseenter", "mouseleave", "mouseover", "mouseout", "pointerdown", "pointerup", "pointermove", "pointerenter", "pointerleave", "keydown", "keyup", "keypress", "input", "change", "focus", "blur", "scroll", "resize", "load", "error", "submit", "fullscreenchange", "animationend", "transitionend", "dragstart", "drop", "dragover", "loadstart", "loadedmetadata", "loadeddata", "canplay", "canplaythrough", "play", "playing", "pause", "ended", "seeking", "seeked", "timeupdate", "durationchange", "ratechange", "emptied"]);
	const defineOn = (obj, holder, skipOwn) => {
		for (const t of onTypes) {
			if (skipOwn && !onTypesBase.has(t) && Object.prototype.hasOwnProperty.call(obj, `on${t}`)) continue;
			Object.defineProperty(obj, `on${t}`, {
				get() {
					return holder(this)._on?.[t] ?? null;
				},
				set(v) {
					const h = holder(this);
					const fn = typeof v === "function" ? v : null;
					const by = L.currentPlugin();
					const prevFn = h._on?.[t] ?? null;
					(h._on ??= {})[t] = fn;
					h._onBy ??= {};
					h._onRec ??= {};
					if (by !== undefined) {
						const rec = (h._onBy[t] ??= { base: prevFn, stack: [] });
						pushStackEntry(rec.stack, by, fn);
						calls.set(rec.stack.at(-1), { cb: fn, plugin: by });
					}
					const ls = (h._ls ??= new Map());
					if (fn) {
						if (!h._onRec[t]) {
							const rec = { capture: false, once: false, passive: false, plugin: by };
							h._onRec[t] = rec;
							if (!ls.has(t)) ls.set(t, []);
							ls.get(t).push(rec);
						} else {
							h._onRec[t].plugin = by;
						}
						handles(h._onRec[t], fn, by);
					} else if (h._onRec[t]) {
						const arr = ls.get(t);
						const i = arr ? arr.indexOf(h._onRec[t]) : -1;
						if (i >= 0) {
							arr[i].removed = true;
							arr.splice(i, 1);
							if (!arr.length) ls.delete(t);
						}
						delete h._onRec[t];
					}
					touch(h);
					listensChanged();
				},
				configurable: true,
			});
		}
	};
	defineOn(Target.prototype, (x) => x);
	g.addEventListener = (t, cb, o) => winTarget.addEventListener(t, cb, o);
	g.removeEventListener = (t, cb, o) => winTarget.removeEventListener(t, cb, o);
	g.dispatchEvent = (e) => dispatch(winTarget, e);
	defineOn(g, () => winTarget, true);

	// ---------------------------------------------------------------- mutation observers
	class MutationRecord {}
	g.MutationRecord = MutationRecord;
	const observers = new Set();
	let deliverQueued = false;
	const deliver = () => {
		deliverQueued = false;
		for (const o of [...observers]) {
			if (!o._queue.length) continue;
			const recs = o._queue;
			o._queue = [];
			try {
				runAs(ownerOf(o), () => o._cb.call(o, recs, o));
			} catch (err) {
				L.reportError(err);
			}
		}
	};
	const record = (type, target, extra) => {
		treeVer++;
		if (type !== "attributes" || extra?.attributeName !== "style") nonStyleTreeVer++;
		if (type === "childList") nodesVer++;
		if (!observers.size || target._standIn) return;
		for (const o of observers)
			for (const r of o._regs) {
				const opt = r.options;
				if (r.target !== target && !(opt.subtree && r.target.contains(target))) continue;
				if (type === "childList" && !opt.childList) continue;
				if (type === "attributes") {
					if (!opt.attributes) continue;
					if (opt.attributeFilter && !opt.attributeFilter.includes(extra.attributeName)) continue;
				}
				if (type === "characterData" && !opt.characterData) continue;
				const rec = Object.setPrototypeOf({ type, target, addedNodes: [], removedNodes: [], previousSibling: null, nextSibling: null, attributeName: null, attributeNamespace: null, oldValue: null, ...extra }, MutationRecord.prototype);
				// Made by the host tree (TIDAL's own re-render), not a plugin.
				if (reconciling) Object.defineProperty(rec, "_host", { value: true });
				if (!((type === "attributes" && opt.attributeOldValue) || (type === "characterData" && opt.characterDataOldValue))) rec.oldValue = null;
				o._queue.push(rec);
				if (!deliverQueued) {
					deliverQueued = true;
					Promise.resolve().then(deliver);
				}
				break;
			}
	};
	class MutationObserver {
		constructor(cb) {
			this._cb = cb;
			this._regs = [];
			this._queue = [];
			setOwner(this, L.currentPlugin());
		}
		observe(target, options = {}) {
			touch(target);
			if (!target) throw new TypeError("MutationObserver.observe: target is not a Node");
			const o = { ...options };
			if (o.attributeFilter || o.attributeOldValue) o.attributes ??= true;
			if (o.characterDataOldValue) o.characterData ??= true;
			if (!o.childList && !o.attributes && !o.characterData) throw new TypeError("Failed to execute 'observe' on 'MutationObserver': The options object must set at least one of 'attributes', 'characterData', or 'childList' to true.");
			this._regs = this._regs.filter((r) => r.target !== target);
			this._regs.push({ target, options: o });
			observers.add(this);
		}
		disconnect() {
			this._regs = [];
			this._queue = [];
			observers.delete(this);
		}
		takeRecords() {
			const r = this._queue;
			this._queue = [];
			return r;
		}
	}
	g.MutationObserver = MutationObserver;
	g.WebKitMutationObserver = MutationObserver;
	// The watchdog stopped a script (in an observer callback or elsewhere):
	// the stopped plugin's observers hear nothing more (its unloads still
	// run, and a callback that ran away runs away again), and the records
	// the other observers were waiting for in the delivery it cut short go
	// to them now, not when something else changes the page.
	const stopped = (plugin) => {
		if (plugin !== null) {
			for (const o of [...observers]) if (ownerOf(o) === plugin) o.disconnect();
			for (const o of [...sizeObservers]) if (ownerOf(o) === plugin) o.disconnect();
		}
		if (!deliverQueued && [...observers].some((o) => o._queue.length)) {
			deliverQueued = true;
			Promise.resolve().then(deliver);
		}
	};

	// ---------------------------------------------------------------- nodes
	const isStyleish = (n) => n?.localName === "style";
	// A node that brings sheets with it: a `<style>` inside it, or in a
	// shadow tree inside it.
	const holdsSheets = (c) => {
		if (!(c instanceof Element)) return false;
		if (c.childNodes.length > 0 && c.querySelector("style")) return true;
		if (!shadowRoots.size) return false;
		return [c, ...descendants(c)].some((e) => e._shadow && (e._shadow._adopted.length > 0 || e._shadow.childNodes.some((k) => isStyleish(k) || holdsSheets(k))));
	};
	const textChangedIn = (parent) => {
		for (let p = parent; p; p = p.parentNode)
			if (isStyleish(p)) {
				L.css?.styleElementDirty?.(p);
				if (p.isConnected) cssChanged();
				return;
			}
	};
	// What `append`, `before` and the others are given: a node, or anything
	// else as its text (`null` too).
	const nodeOf = (c) => (c instanceof Node ? c : new Text(String(c)));
	// The first of `n` and the ones after it that the call does not move
	// itself: putting its nodes in front of one of them would turn their
	// order round (`button.after(a, b)` with `a` already there).
	const pastThem = (n, moved) => {
		while (n && moved.includes(n)) n = n.nextSibling;
		return n;
	};
	class Node extends Target {
		constructor() {
			super();
			this.childNodes = [];
			this.parentNode = null;
		}
		get parentElement() {
			return this.parentNode instanceof Element ? this.parentNode : null;
		}
		get firstChild() {
			return this.childNodes[0] ?? null;
		}
		get lastChild() {
			return this.childNodes.at(-1) ?? null;
		}
		get nextSibling() {
			const s = this.parentNode?.childNodes;
			const i = s ? s.indexOf(this) : -1;
			return i < 0 ? null : (s[i + 1] ?? null);
		}
		get previousSibling() {
			const s = this.parentNode?.childNodes;
			if (!s) return null;
			const i = s.indexOf(this);
			return i > 0 ? s[i - 1] : null;
		}
		// A node in a shadow tree is connected when its host is.
		get isConnected() {
			let n = this;
			for (;;) {
				while (n.parentNode) n = n.parentNode;
				if (!(n instanceof ShadowRoot)) return n === g.document;
				n = n.host;
			}
		}
		get ownerDocument() {
			return this === g.document ? null : g.document;
		}
		get nodeValue() {
			return this instanceof CharacterData ? this.data : null;
		}
		set nodeValue(v) {
			if (this instanceof CharacterData) this.data = v;
		}
		hasChildNodes() {
			return this.childNodes.length > 0;
		}
		// `{ composed: true }` goes on from a shadow root to its host.
		getRootNode(opts) {
			let n = this;
			for (;;) {
				while (n.parentNode) n = n.parentNode;
				if (!(opts?.composed && n instanceof ShadowRoot)) return n;
				n = n.host;
			}
		}
		contains(n) {
			for (; n; n = n.parentNode) if (n === this) return true;
			return false;
		}
		// Insert `c` before `ref` (null: at the end). Fragments insert their children.
		insertBefore(c, ref) {
			const by = touch(this);
			if (c === null || c === undefined) throw new TypeError("insertBefore: node is null");
			// The plugin that first put a node of its own into the document:
			// what it leaves behind goes when it stops (dropPlugin).
			if (by !== undefined && c._hostKey === undefined && c._by === undefined && !(c instanceof DocumentFragment)) c._by = by;
			if (ref === undefined) ref = null;
			if (c instanceof DocumentFragment) {
				for (const k of [...c.childNodes]) this.insertBefore(k, ref);
				return c;
			}
			if (c === ref) return c;
			if (c.contains(this)) throw new g.DOMException("The new child element contains the parent.", "HierarchyRequestError");
			if (c.parentNode) c.parentNode._detach(c);
			const i = ref ? this.childNodes.indexOf(ref) : -1;
			const at = i < 0 ? this.childNodes.length : i;
			this.childNodes.splice(at, 0, c);
			c.parentNode = this;
			if (!(this instanceof Element && (SKIP.has(this.localName) || this._sprite))) {
				const selfW = c instanceof Element
					? (SKIP.has(c.localName) || c._sprite || c === html || c === body || c === wimp || c._hostKey !== undefined ? 0 : 1)
					: c instanceof Text && !(this._hostKey !== undefined && c === this._hostText && !this._textTouched) ? 1 : 0;
				c._inInjSelf = selfW;
				const w = selfW + (c._injCount ?? 0);
				if (w) for (let p = this; p; p = parentUp(p)) p._injCount = (p._injCount ?? 0) + w;
			} else c._inInjSelf = 0;
			if (!reconciling && (c._hostKey !== undefined || (c instanceof Text && this._hostKey !== undefined && this._textTouched))) bumpHost();
			else if (c._hostKey === undefined) bumpInjVer(this);
			if (c._hostKey !== undefined && !reconciling) {
				c._pluginRemoved = false;
				c._removedBy = null;
				if (this !== c._hostParent) {
					c._pluginMoved = true;
					noteHostMoved(c, this, L.currentPlugin());
					hasMovedHost = true;
				}
			}
			record("childList", this, { addedNodes: [c], previousSibling: this.childNodes[at - 1] ?? null, nextSibling: this.childNodes[at + 1] ?? null });
			if (this.isConnected && (isStyleish(c) || holdsSheets(c))) cssChanged();
			else if (c instanceof CharacterData) textChangedIn(this);
			D.connected?.(c);
			if (c instanceof Element && c._hostKey === undefined && !reconciling && this.isConnected) noteFresh(c);
			reshaped.add(this);
			markStructDirty(c);
			return c;
		}
		_detach(c) {
			const i = this.childNodes.indexOf(c);
			if (i < 0) return c;
			const prev = this.childNodes[i - 1] ?? null;
			const next = this.childNodes[i + 1] ?? null;
			purgeDetachedState(c);
			if (!(this instanceof Element && (SKIP.has(this.localName) || this._sprite))) {
				const w = (c._inInjSelf ?? 0) + (c._injCount ?? 0);
				if (w) for (let p = this; p; p = parentUp(p)) p._injCount = (p._injCount ?? 0) - w;
			}
			c._inInjSelf = 0;
			this.childNodes.splice(i, 1);
			c.parentNode = null;
			if (!reconciling && (c._hostKey !== undefined || (c instanceof Text && this._hostKey !== undefined && this._textTouched))) bumpHost();
			else if (c._hostKey === undefined) bumpInjVer(this);
			if (c._hostKey !== undefined && !reconciling) {
				c._pluginRemoved = true;
				noteHostRemoved(c, L.currentPlugin());
			}
			if (c === this._hostText && !reconciling) {
				this._textTouched = true;
				let own = "";
				for (const k of this.childNodes) if (k instanceof Text) own += k._data;
				noteHostText(this, own, L.currentPlugin());
			}
			record("childList", this, { removedNodes: [c], previousSibling: prev, nextSibling: next });
			if (this.isConnected && (isStyleish(c) || holdsSheets(c))) cssChanged();
			else if (c instanceof CharacterData) textChangedIn(this);
			if (this instanceof Element) detachedFrom.add(this);
			reshaped.add(this);
			markStructDirty(null);
			return c;
		}
		appendChild(c) {
			return this.insertBefore(c, null);
		}
		removeChild(c) {
			if (c?.parentNode !== this) throw new g.DOMException("The node to be removed is not a child of this node.", "NotFoundError");
			return this._detach(c);
		}
		replaceChild(n, o) {
			this.insertBefore(n, o);
			return n === o ? o : this.removeChild(o);
		}
		append(...cs) {
			for (const c of cs) this.appendChild(nodeOf(c));
		}
		prepend(...cs) {
			const ref = pastThem(this.firstChild, cs);
			for (const c of cs) this.insertBefore(nodeOf(c), ref);
		}
		replaceChildren(...cs) {
			for (const c of [...this.childNodes]) this._detach(c);
			this.append(...cs);
		}
		remove() {
			this.parentNode?._detach(this);
		}
		before(...ns) {
			const p = this.parentNode;
			if (!p) return;
			let prev = this.previousSibling;
			while (prev && ns.includes(prev)) prev = prev.previousSibling;
			const ref = pastThem(prev ? prev.nextSibling : p.firstChild, ns);
			for (const n of ns) p.insertBefore(nodeOf(n), ref);
		}
		after(...ns) {
			const p = this.parentNode;
			if (!p) return;
			const ref = pastThem(this.nextSibling, ns);
			for (const n of ns) p.insertBefore(nodeOf(n), ref);
		}
		replaceWith(...ns) {
			const p = this.parentNode;
			if (!p) return;
			const ref = pastThem(this.nextSibling, ns);
			this.remove();
			for (const n of ns) p.insertBefore(nodeOf(n), ref);
		}
		get textContent() {
			let s = "";
			for (const c of this.childNodes) if (!(c instanceof Comment)) s += c.textContent;
			return s;
		}
		set textContent(v) {
			touch(this);
			// The same text again (a style tag or label a plugin rewrites on
			// every mutation it observes) changes nothing: no mutation record,
			// no restyle, so observers reacting to each other settle.
			const same = v === null || v === undefined ? "" : String(v);
			const only = this.childNodes;
			if (!(isStyleish(this) && this._sheet?._cssom) && ((only.length === 0 && same === "") || (only.length === 1 && only[0] instanceof Text && only[0]._data === same))) {
				if (this._hostKey !== undefined && !reconciling && this._textBy) noteHostText(this, same, L.currentPlugin());
				return;
			}
			const removed = [...this.childNodes];
			let deltaW = 0;
			const skipC = this instanceof Element && (SKIP.has(this.localName) || this._sprite);
			for (const c of removed) {
				if (!skipC) deltaW -= (c._inInjSelf ?? 0) + (c._injCount ?? 0);
				c._inInjSelf = 0;
				purgeDetachedState(c);
				c.parentNode = null;
				if (c._hostKey !== undefined && !reconciling) {
					c._pluginRemoved = true;
					noteHostRemoved(c, L.currentPlugin());
				}
			}
			this.childNodes.length = 0;
			const s = v === null || v === undefined ? "" : String(v);
			if (s !== "") {
				const t = new Text(s);
				this.childNodes.push(t);
				t.parentNode = this;
				const selfW = !skipC && !(this._hostKey !== undefined && !reconciling) ? 1 : 0;
				t._inInjSelf = selfW;
				deltaW += selfW;
			}
			if (deltaW) for (let p = this; p; p = parentUp(p)) p._injCount = (p._injCount ?? 0) + deltaW;
			if (this._hostKey !== undefined && !reconciling) {
				this._textTouched = true;
				noteHostText(this, s, L.currentPlugin());
				bumpHost();
			} else if (!reconciling) bumpInjVer(this);
			if (removed.length || s) record("childList", this, { removedNodes: removed, addedNodes: [...this.childNodes] });
			if (this.isConnected && removed.some((c) => isStyleish(c) || holdsSheets(c))) cssChanged();
			else textChangedIn(this);
			// Text replacing text (a label a plugin rewrites every second)
			// cannot change what selectors match unless `:empty` flips: the
			// overlay is rebuilt, but every element keeps its cascade.
			const wasText = removed.every((c) => c instanceof Text || c instanceof Comment);
			const hadText = removed.some((c) => c instanceof Text && c._data !== "");
			if (wasText && hadText === (s !== "")) contentDirty();
			else {
				if (removed.some((c) => c instanceof Element)) detachedFrom.add(this);
				reshaped.add(this);
				markStructDirty(this.firstChild);
			}
		}
		cloneNode(deep) {
			const c = this._cloneSelf();
			if (deep) for (const k of this.childNodes) c.appendChild(k.cloneNode(true));
			if (deep && this.localName === "template" && this.content) c.content.append(this.content.cloneNode(true));
			return c;
		}
		isEqualNode(o) {
			return !!o && o.nodeType === this.nodeType && (this.outerHTML ?? this.textContent) === (o.outerHTML ?? o.textContent);
		}
		isSameNode(o) {
			return o === this;
		}
		compareDocumentPosition(o) {
			if (o === this) return 0;
			if (this.contains(o)) return 20;
			if (o.contains(this)) return 10;
			const order = [];
			const walk = (n) => {
				order.push(n);
				for (const c of n.childNodes) walk(c);
			};
			walk(this.getRootNode());
			const a = order.indexOf(this);
			const b = order.indexOf(o);
			if (b < 0) return 1 | 32;
			return b > a ? 4 : 2;
		}
		normalize() {
			let last = null;
			for (const c of [...this.childNodes]) {
				if (!(c instanceof Text)) {
					last = null;
					c.normalize();
				} else if (c._data === "") this.removeChild(c);
				else if (last === null) last = c;
				else {
					last.data += c._data;
					this.removeChild(c);
				}
			}
		}
		lookupNamespaceURI() {
			return null;
		}
	}
	Object.assign(Node, { ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11, DOCUMENT_POSITION_DISCONNECTED: 1, DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8, DOCUMENT_POSITION_CONTAINED_BY: 16 });
	for (const [k, v] of Object.entries({ ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_FRAGMENT_NODE: 11 })) Node.prototype[k] = v;

	class CharacterData extends Node {
		constructor(t) {
			super();
			this._data = t === undefined || t === null ? "" : String(t);
		}
		get data() {
			return this._data;
		}
		set data(v) {
			const old = this._data;
			v = v === null || v === undefined ? "" : String(v);
			if (v === old) return;
			this._data = v;
			if (!reconciling && this.parentNode?._hostText === this) {
				this.parentNode._textTouched = true;
				noteHostText(this.parentNode, v, L.currentPlugin());
			}
			if (!reconciling) {
				if (this.parentNode?._hostKey !== undefined && this.parentNode._textTouched) bumpHost();
				else bumpInjVer(this.parentNode ?? this);
			}
			record("characterData", this, { oldValue: old });
			textChangedIn(this.parentNode);
			if (this instanceof Text && (old === "" || v === "") && this.parentNode instanceof Element && this.isConnected) {
				reshaped.add(this.parentNode);
				if (reconciling) {
					inserted.add(this.parentNode);
					structGen++;
				} else {
					markStructDirty(this.parentNode);
				}
			} else {
				markContentDirty();
			}
		}
		get length() {
			return this._data.length;
		}
		get textContent() {
			return this._data;
		}
		set textContent(v) {
			this.data = v;
		}
		get nodeName() {
			return this.nodeType === 8 ? "#comment" : "#text";
		}
		get wholeText() {
			const all = this.parentNode?.childNodes ?? [this];
			let from = all.indexOf(this);
			while (from > 0 && all[from - 1] instanceof Text) from--;
			let text = "";
			for (let i = from; all[i] instanceof Text; i++) text += all[i]._data;
			return text;
		}
		appendData(s) {
			this.data = this._data + s;
		}
		substringData(o, n) {
			return this._data.substr(o, n);
		}
		splitText(o) {
			const rest = new Text(this._data.slice(o));
			this.data = this._data.slice(0, o);
			this.after(rest);
			return rest;
		}
	}
	class Text extends CharacterData {
		get nodeType() {
			return 3;
		}
		_cloneSelf() {
			return new Text(this._data);
		}
	}
	class Comment extends CharacterData {
		get nodeType() {
			return 8;
		}
		_cloneSelf() {
			return new Comment(this._data);
		}
	}

	// ---------------------------------------------------------------- style declarations
	const kebab = (k) => {
		if (k.startsWith("--")) return k;
		if (k === "cssFloat") return "float";
		const s = k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);
		return /^(webkit|moz|ms)-/.test(s) ? `-${s}` : s;
	};
	const camel = (k) => k.replace(/^-(webkit|moz|ms)-/, "$1-").replace(/-([a-z])/g, (_, c) => c.toUpperCase());
	// Chromium's prefixed aliases: a declaration of one is the standard
	// property's, under the standard name (radiant-lyrics sets
	// `backdrop-filter` and `-webkit-backdrop-filter` on the player bar,
	// which is one property there). A `-moz-`, `-ms-` or `-o-` property is
	// not one of Chromium's: it is dropped.
	const ALIASED = new Set(["align-content", "align-items", "align-self", "animation", "animation-delay", "animation-direction", "animation-duration", "animation-fill-mode", "animation-iteration-count", "animation-name", "animation-play-state", "animation-timing-function", "appearance", "backdrop-filter", "backface-visibility", "background-clip", "background-origin", "background-size", "border-bottom-left-radius", "border-bottom-right-radius", "border-radius", "border-top-left-radius", "border-top-right-radius", "box-shadow", "box-sizing", "clip-path", "column-count", "column-gap", "column-rule", "column-rule-color", "column-rule-style", "column-rule-width", "column-span", "column-width", "columns", "filter", "flex", "flex-basis", "flex-direction", "flex-flow", "flex-grow", "flex-shrink", "flex-wrap", "font-feature-settings", "justify-content", "mask-image", "order", "perspective", "perspective-origin", "transform", "transform-origin", "transform-style", "transition", "transition-delay", "transition-duration", "transition-property", "transition-timing-function"]);
	const canonical = (k) => {
		if (k.startsWith("-webkit-")) {
			const s = k.slice(8);
			return ALIASED.has(s) ? s : k;
		}
		return /^-(moz|ms|o)-/.test(k) ? null : k;
	};
	// Split `a; b; c` at top level (outside parens and strings): jumps to
	// the next quote, paren or semicolon and slices (a theme's sheet holds
	// thousands of these).
	const DECL_MARK = /["'();]/g;
	const splitDecls = (text) => {
		const out = [];
		let depth = 0,
			st = 0,
			i = 0;
		for (;;) {
			DECL_MARK.lastIndex = i;
			const m = DECL_MARK.exec(text);
			if (!m) break;
			i = m.index;
			const ch = m[0];
			if (ch === '"' || ch === "'") {
				let j = i + 1;
				for (; j < text.length; j++) {
					const c = text[j];
					if (c === "\\") j++;
					else if (c === ch) break;
				}
				if (j >= text.length) break;
				i = j + 1;
				continue;
			}
			if (ch === "(") depth++;
			else if (ch === ")") depth = Math.max(0, depth - 1);
			else if (depth === 0) {
				out.push(text.slice(st, i));
				st = i + 1;
			}
			i++;
		}
		out.push(text.slice(st));
		return out;
	};
	// A declared value as Chromium serializes it: a colour it parsed reads
	// back in its own notation, not the text it was given. `#3fe`, `hsl()`
	// and the other sRGB forms are `rgb(51, 255, 238)`, or `rgba(r, g, b, a)`
	// when not opaque (radiant-lyrics sets its progress colour `#3fe` and
	// TIDAL's style attribute reads `rgb(51, 255, 238)`), wherever the colour
	// stands in the value (a shadow, a gradient). A custom property, and a
	// value with `var()` (substituted only when computed), keep their text;
	// so do colour names, `url()` and strings.
	const COLOUR_HINT = /#[0-9a-f]{3}|(rgba?|hsla?)\(/i;
	const alphaText = (a) => String(Number(Math.min(1, Math.max(0, a)).toFixed(6)));
	const rgbText = (r, g, b, a) => {
		const c = (x) => Math.round(Math.min(255, Math.max(0, x)));
		return a >= 1 ? `rgb(${c(r)}, ${c(g)}, ${c(b)})` : `rgba(${c(r)}, ${c(g)}, ${c(b)}, ${alphaText(a)})`;
	};
	const hexColour = (h) => {
		if (h.length === 3 || h.length === 4) h = [...h].map((x) => x + x).join("");
		const n = (i) => parseInt(h.slice(i, i + 2), 16);
		if (h.length === 6) return rgbText(n(0), n(2), n(4), 1);
		// An alpha byte reads with two decimals when they name the same byte,
		// else three (`#0000004d` is `rgba(0, 0, 0, 0.3)`).
		const byte = n(6);
		const two = Math.round((byte / 255) * 100) / 100;
		return rgbText(n(0), n(2), n(4), Math.round(two * 255) === byte ? two : Math.round((byte / 255) * 1000) / 1000);
	};
	const NUMBER_ARG = /^([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)(%|deg)?$/i;
	const colourFunction = (fn, args) => {
		const parts = args
			.trim()
			.split(/\s*,\s*|\s*\/\s*|\s+/)
			.filter(Boolean);
		if (parts.length < 3 || parts.length > 4) return null;
		const nums = parts.map((p) => NUMBER_ARG.exec(p));
		if (nums.some((m) => !m)) return null;
		const val = (m) => parseFloat(m[1]);
		const alpha = nums[3] ? (nums[3][2] === "%" ? val(nums[3]) / 100 : nums[3][2] ? NaN : val(nums[3])) : 1;
		if (!Number.isFinite(alpha)) return null;
		if (fn.startsWith("rgb")) {
			if (nums.slice(0, 3).some((m) => m[2] && m[2] !== "%")) return null;
			const ch = (m) => (m[2] === "%" ? (val(m) * 255) / 100 : val(m));
			return rgbText(ch(nums[0]), ch(nums[1]), ch(nums[2]), alpha);
		}
		if (nums[0][2] === "%" || nums[1][2] === "deg" || nums[2][2] === "deg") return null;
		const h = (((val(nums[0]) % 360) + 360) % 360) / 360;
		const s = Math.min(1, Math.max(0, val(nums[1]) / 100));
		const l = Math.min(1, Math.max(0, val(nums[2]) / 100));
		const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
		const p = 2 * l - q;
		const hue = (t) => {
			t = ((t % 1) + 1) % 1;
			if (t < 1 / 6) return p + (q - p) * 6 * t;
			if (t < 1 / 2) return q;
			if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6;
			return p;
		};
		return rgbText(hue(h + 1 / 3) * 255, hue(h) * 255, hue(h - 1 / 3) * 255, alpha);
	};
	// Strings and addresses are matched first so that what is in them stays.
	const COLOUR_TOKEN = /"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|\burl\([^)]*\)|(^|[^-\w])#([0-9a-f]+)(?![-\w])|\b(rgba?|hsla?)\(([^()]*)\)/gi;
	// Values seen before, as sheets and per-frame writes repeat them.
	const serialized = new Map();
	const serializeColours = (name, value) => {
		if (name.startsWith("--") || !COLOUR_HINT.test(value) || /var\(/i.test(value)) return value;
		let out = serialized.get(value);
		if (out !== undefined) return out;
		out = value.replace(COLOUR_TOKEN, (m, pre, hex, fn, args) => {
			if (hex !== undefined) return [3, 4, 6, 8].includes(hex.length) ? pre + hexColour(hex.toLowerCase()) : m;
			// A colour function this does not read (a relative colour,
			// `calc()` in it) keeps its text.
			if (fn !== undefined) return colourFunction(fn.toLowerCase(), args) ?? m;
			return m;
		});
		if (serialized.size >= 4096) serialized.clear();
		serialized.set(value, out);
		return out;
	};
	D.serializeColours = serializeColours;
	// A margin or padding value the browser rejects as it parses (Sugarcoat's
	// `margin: a` after `margin-bottom: .15em`): the declaration is dropped,
	// so it neither sets nor resets anything. A value with a variable is only
	// checked once it is resolved, as in a browser.
	const BOX_SIDE = /^(margin|padding)(-(top|right|bottom|left))?$/;
	const GLOBAL_WORD = /^(inherit|initial|unset|revert|revert-layer)$/i;
	const LENGTH_WORD = /^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?(px|em|rem|%|vh|vw|vmin|vmax|svh|lvh|dvh|svw|lvw|dvw|pt|pc|cm|mm|in|q|ch|ex|ic|cap|lh|rlh|cqw|cqh|cqi|cqb|cqmin|cqmax)$/i;
	const ZERO_WORD = /^[-+]?(0+\.?0*|\.0+)$/;
	const MATH_WORD = /^(calc|min|max|clamp|env|-webkit-calc)\(.*\)$/i;
	const invalidBoxValue = (name, value) => {
		const m = BOX_SIDE.exec(name);
		if (!m) return false;
		const v = String(value).trim();
		if (/var\(/i.test(v) || GLOBAL_WORD.test(v)) return false;
		const words = [];
		let depth = 0;
		let cur = "";
		for (const ch of v) {
			if (ch === "(") depth++;
			if (ch === ")") depth--;
			if (/\s/.test(ch) && depth === 0) {
				if (cur) words.push(cur);
				cur = "";
			} else cur += ch;
		}
		if (cur) words.push(cur);
		if (!words.length || words.length > (m[2] ? 1 : 4)) return true;
		const margin = m[1] === "margin";
		return !words.every((w) => {
			if (MATH_WORD.test(w)) return true;
			if (margin && /^auto$/i.test(w)) return true;
			if (!ZERO_WORD.test(w) && !LENGTH_WORD.test(w)) return false;
			return margin || !w.startsWith("-");
		});
	};
	D.invalidBoxValue = invalidBoxValue;
	const parseDecls = (text) => {
		const out = [];
		for (const part of splitDecls(String(text ?? ""))) {
			const i = part.indexOf(":");
			if (i < 0) continue;
			const name = part.slice(0, i).trim();
			let value = part.slice(i + 1).trim();
			if (!name || !value) continue;
			let important = false;
			const m = /\s*!\s*important\s*$/i.exec(value);
			if (m) {
				important = true;
				value = value.slice(0, m.index).trim();
			}
			const key = name.startsWith("--") ? name : canonical(name.toLowerCase());
			if (key !== null && !invalidBoxValue(key, value)) out.push({ name: key, value: serializeColours(key, value), important });
		}
		return out;
	};
	D.parseDecls = parseDecls;
	D.splitDecls = splitDecls;
	// What the declarations `m` say of `key`, through a shorthand too.
	const declared = (m, key) => m.get(key)?.value ?? (m.size === 0 ? undefined : L.longhand(m, key)) ?? "";
	// A CSSStyleDeclaration: ordered property -> { value, important }. `owner`
	// is told about changes (an element's inline style, or a CSS rule).
	// `shared`: a map handed out to many (a computed style's), copied before
	// this declaration changes it.
	class CSSStyleDeclaration {
		constructor(owner, shared) {
			Object.defineProperty(this, "_m", { value: shared ?? new Map(), writable: true });
			Object.defineProperty(this, "_owner", { value: owner ?? null, writable: true });
			if (shared) Object.defineProperty(this, "_shared", { value: true, writable: true });
		}
		_own() {
			if (this._shared) {
				this._m = new Map(this._m);
				this._shared = false;
			}
		}
		_changed() {
			this._owner?._styleChanged?.();
		}
		getPropertyValue(k) {
			k = String(k);
			return declared(this._m, k.startsWith("--") ? k : canonical(k.toLowerCase()));
		}
		getPropertyPriority(k) {
			k = String(k);
			return this._m.get(k.startsWith("--") ? k : canonical(k.toLowerCase()))?.important ? "important" : "";
		}
		setProperty(k, v, prio) {
			k = String(k);
			if (!k.startsWith("--")) k = canonical(k.toLowerCase());
			if (k === null) return;
			if (v === null || v === undefined || String(v).trim() === "") return this.removeProperty(k);
			let value = String(v).trim();
			let important = String(prio ?? "").toLowerCase() === "important";
			const m = /\s*!\s*important\s*$/i.exec(value);
			if (m) {
				important = true;
				value = value.slice(0, m.index).trim();
			}
			if (invalidBoxValue(k, value)) return;
			value = serializeColours(k, value);
			const cur = this._m.get(k);
			let changed = !(cur && cur.value === value && cur.important === important);
			if (k === "animation") {
				for (const ak of ANIM_LONG_INLINE) {
					const prev = this._m.get(ak);
					if (prev && (important || !prev.important)) {
						if (this._owner instanceof Element && !this._owner._styleSync) noteHostStyleProp(this._owner, ak, prev, null);
						if (!changed) {
							this._own();
							changed = true;
						}
						this._m.delete(ak);
					}
				}
			}
			if (!changed) {
				if (this._owner instanceof Element && !this._owner._styleSync && this._owner._styleBy?.has(k)) {
					noteHostStyleProp(this._owner, k, cur ?? null, { value, important });
				}
				return;
			}
			if (this._owner instanceof Element && !this._owner._styleSync) noteHostStyleProp(this._owner, k, cur ?? null, { value, important });
			this._own();
			this._m.set(k, { value, important });
			this._changed();
		}
		removeProperty(k) {
			k = String(k);
			if (!k.startsWith("--")) k = canonical(k.toLowerCase()) ?? k;
			const cur = this._m.get(k);
			if (!cur) return "";
			if (this._owner instanceof Element && !this._owner._styleSync) noteHostStyleProp(this._owner, k, cur, null);
			this._own();
			this._m.delete(k);
			this._changed();
			return cur.value;
		}
		get cssText() {
			return [...this._m].map(([k, d]) => `${k}: ${d.value}${d.important ? " !important" : ""};`).join(" ");
		}
		set cssText(v) {
			const prevMap = this._owner instanceof Element && !this._owner._styleSync && isHostTracked(this._owner) ? this._m : null;
			this._m = new Map();
			if (this._shared) this._shared = false;
			for (const d of parseDecls(v)) this._m.set(d.name, { value: d.value, important: d.important });
			if (prevMap) {
				for (const [k, old] of prevMap) noteHostStyleProp(this._owner, k, old, this._m.get(k) ?? null);
				for (const [k, next] of this._m) if (!prevMap.has(k)) noteHostStyleProp(this._owner, k, null, next);
			}
			this._changed();
		}
		_setSilently(text) {
			this._m = new Map();
			if (this._shared) this._shared = false;
			for (const d of parseDecls(text)) this._m.set(d.name, { value: d.value, important: d.important });
		}
		get length() {
			return this._m.size;
		}
		item(i) {
			return [...this._m.keys()][i] ?? "";
		}
		*[Symbol.iterator]() {
			yield* this._m.keys();
		}
		get parentRule() {
			return this._owner?._isRule ? this._owner : null;
		}
	}
	// Chromium's CSS properties as a style names them (`'backdropFilter' in
	// el.style` is how scripts feature-detect one), from TIDAL 2.47's.
	const STYLE_NAMES = new Set("accentColor additiveSymbols alignContent alignItems alignSelf alignmentBaseline all anchorName anchorScope animation animationComposition animationDelay animationDirection animationDuration animationFillMode animationIterationCount animationName animationPlayState animationRange animationRangeEnd animationRangeStart animationTimeline animationTimingFunction animationTrigger appRegion appearance ascentOverride aspectRatio backdropFilter backfaceVisibility background backgroundAttachment backgroundBlendMode backgroundClip backgroundColor backgroundImage backgroundOrigin backgroundPosition backgroundPositionX backgroundPositionY backgroundRepeat backgroundSize basePalette baselineShift baselineSource blockSize border borderBlock borderBlockColor borderBlockEnd borderBlockEndColor borderBlockEndStyle borderBlockEndWidth borderBlockStart borderBlockStartColor borderBlockStartStyle borderBlockStartWidth borderBlockStyle borderBlockWidth borderBottom borderBottomColor borderBottomLeftRadius borderBottomRightRadius borderBottomStyle borderBottomWidth borderCollapse borderColor borderEndEndRadius borderEndStartRadius borderImage borderImageOutset borderImageRepeat borderImageSlice borderImageSource borderImageWidth borderInline borderInlineColor borderInlineEnd borderInlineEndColor borderInlineEndStyle borderInlineEndWidth borderInlineStart borderInlineStartColor borderInlineStartStyle borderInlineStartWidth borderInlineStyle borderInlineWidth borderLeft borderLeftColor borderLeftStyle borderLeftWidth borderRadius borderRight borderRightColor borderRightStyle borderRightWidth borderShape borderSpacing borderStartEndRadius borderStartStartRadius borderStyle borderTop borderTopColor borderTopLeftRadius borderTopRightRadius borderTopStyle borderTopWidth borderWidth bottom boxDecorationBreak boxShadow boxSizing breakAfter breakBefore breakInside bufferedRendering captionSide caretAnimation caretColor caretShape clear clip clipPath clipRule color colorInterpolation colorInterpolationFilters colorRendering colorScheme columnCount columnFill columnGap columnHeight columnRule columnRuleBreak columnRuleColor columnRuleInset columnRuleInsetCap columnRuleInsetCapEnd columnRuleInsetCapStart columnRuleInsetEnd columnRuleInsetJunction columnRuleInsetJunctionEnd columnRuleInsetJunctionStart columnRuleInsetStart columnRuleStyle columnRuleVisibilityItems columnRuleWidth columnSpan columnWidth columnWrap columns contain containIntrinsicBlockSize containIntrinsicHeight containIntrinsicInlineSize containIntrinsicSize containIntrinsicWidth container containerName containerType content contentVisibility cornerBlockEndShape cornerBlockStartShape cornerBottomLeftShape cornerBottomRightShape cornerBottomShape cornerEndEndShape cornerEndStartShape cornerInlineEndShape cornerInlineStartShape cornerLeftShape cornerRightShape cornerShape cornerStartEndShape cornerStartStartShape cornerTopLeftShape cornerTopRightShape cornerTopShape counterIncrement counterReset counterSet cursor cx cy d descentOverride direction display dominantBaseline dynamicRangeLimit electronCornerSmoothing emptyCells epubCaptionSide epubTextCombine epubTextEmphasis epubTextEmphasisColor epubTextEmphasisStyle epubTextOrientation epubTextTransform epubWordBreak epubWritingMode fallback fieldSizing fill fillOpacity fillRule filter flex flexBasis flexDirection flexFlow flexGrow flexLineCount flexShrink flexWrap float floodColor floodOpacity font fontDisplay fontFamily fontFeatureSettings fontKerning fontLanguageOverride fontOpticalSizing fontPalette fontSize fontSizeAdjust fontStretch fontStyle fontSynthesis fontSynthesisSmallCaps fontSynthesisStyle fontSynthesisWeight fontVariant fontVariantAlternates fontVariantCaps fontVariantEastAsian fontVariantEmoji fontVariantLigatures fontVariantNumeric fontVariantPosition fontVariationSettings fontWeight forcedColorAdjust frameSizing gap grid gridArea gridAutoColumns gridAutoFlow gridAutoRows gridColumn gridColumnEnd gridColumnGap gridColumnStart gridGap gridRow gridRowEnd gridRowGap gridRowStart gridTemplate gridTemplateAreas gridTemplateColumns gridTemplateRows height hyphenateCharacter hyphenateLimitChars hyphens imageOrientation imageRendering inherits initialLetter initialValue inlineSize inset insetBlock insetBlockEnd insetBlockStart insetInline insetInlineEnd insetInlineStart interactivity interestDelay interestDelayEnd interestDelayStart interpolateSize isolation justifyContent justifyItems justifySelf left letterSpacing lightingColor lineBreak lineGapOverride lineHeight listStyle listStyleImage listStylePosition listStyleType margin marginBlock marginBlockEnd marginBlockStart marginBottom marginInline marginInlineEnd marginInlineStart marginLeft marginRight marginTop marginTrim marker markerEnd markerMid markerStart mask maskClip maskComposite maskImage maskMode maskOrigin maskPosition maskRepeat maskSize maskType mathDepth mathShift mathStyle maxBlockSize maxHeight maxInlineSize maxWidth minBlockSize minHeight minInlineSize minWidth mixBlendMode navigation negative objectFit objectPosition objectViewBox offset offsetAnchor offsetDistance offsetPath offsetPosition offsetRotate opacity order orphans outline outlineColor outlineOffset outlineStyle outlineWidth overflow overflowAnchor overflowBlock overflowClipMargin overflowInline overflowWrap overflowX overflowY overlay overrideColors overscrollBehavior overscrollBehaviorBlock overscrollBehaviorInline overscrollBehaviorX overscrollBehaviorY pad padding paddingBlock paddingBlockEnd paddingBlockStart paddingBottom paddingInline paddingInlineEnd paddingInlineStart paddingLeft paddingRight paddingTop page pageBreakAfter pageBreakBefore pageBreakInside pageMarginSafety pageOrientation paintOrder perspective perspectiveOrigin placeContent placeItems placeSelf pointerEvents position positionAnchor positionArea positionTry positionTryFallbacks positionTryOrder positionVisibility prefix printColorAdjust quotes r range readingFlow readingOrder resize result right rotate rowGap rowRule rowRuleBreak rowRuleColor rowRuleInset rowRuleInsetCap rowRuleInsetCapEnd rowRuleInsetCapStart rowRuleInsetEnd rowRuleInsetJunction rowRuleInsetJunctionEnd rowRuleInsetJunctionStart rowRuleInsetStart rowRuleStyle rowRuleVisibilityItems rowRuleWidth rubyAlign rubyOverhang rubyPosition rule ruleBreak ruleColor ruleInset ruleInsetCap ruleInsetEnd ruleInsetJunction ruleInsetStart ruleOverlap ruleStyle ruleVisibilityItems ruleWidth rx ry scale scrollAxisLock scrollBehavior scrollInitialTarget scrollMargin scrollMarginBlock scrollMarginBlockEnd scrollMarginBlockStart scrollMarginBottom scrollMarginInline scrollMarginInlineEnd scrollMarginInlineStart scrollMarginLeft scrollMarginRight scrollMarginTop scrollMarkerGroup scrollPadding scrollPaddingBlock scrollPaddingBlockEnd scrollPaddingBlockStart scrollPaddingBottom scrollPaddingInline scrollPaddingInlineEnd scrollPaddingInlineStart scrollPaddingLeft scrollPaddingRight scrollPaddingTop scrollSnapAlign scrollSnapStop scrollSnapType scrollTargetGroup scrollTimeline scrollTimelineAxis scrollTimelineName scrollbarColor scrollbarGutter scrollbarWidth shapeImageThreshold shapeMargin shapeOutside shapeRendering size sizeAdjust speak speakAs src stopColor stopOpacity stroke strokeDasharray strokeDashoffset strokeLinecap strokeLinejoin strokeMiterlimit strokeOpacity strokeWidth suffix symbols syntax system tabSize tableLayout textAlign textAlignLast textAnchor textAutospace textBox textBoxEdge textBoxTrim textCombineUpright textDecoration textDecorationColor textDecorationInset textDecorationLine textDecorationSkipInk textDecorationStyle textDecorationThickness textEmphasis textEmphasisColor textEmphasisPosition textEmphasisStyle textFit textIndent textJustify textOrientation textOverflow textRendering textShadow textSizeAdjust textSpacingTrim textTransform textUnderlineOffset textUnderlinePosition textWrap textWrapMode textWrapStyle timelineScope timelineTrigger timelineTriggerActivationRange timelineTriggerActivationRangeEnd timelineTriggerActivationRangeStart timelineTriggerActiveRange timelineTriggerActiveRangeEnd timelineTriggerActiveRangeStart timelineTriggerName timelineTriggerSource top touchAction transform transformBox transformOrigin transformStyle transition transitionBehavior transitionDelay transitionDuration transitionProperty transitionTimingFunction translate triggerScope types unicodeBidi unicodeRange userSelect vectorEffect verticalAlign viewTimeline viewTimelineAxis viewTimelineInset viewTimelineName viewTransitionClass viewTransitionGroup viewTransitionName viewTransitionScope visibility webkitAlignContent webkitAlignItems webkitAlignSelf webkitAnimation webkitAnimationDelay webkitAnimationDirection webkitAnimationDuration webkitAnimationFillMode webkitAnimationIterationCount webkitAnimationName webkitAnimationPlayState webkitAnimationTimingFunction webkitAppRegion webkitAppearance webkitBackfaceVisibility webkitBackgroundClip webkitBackgroundOrigin webkitBackgroundSize webkitBorderAfter webkitBorderAfterColor webkitBorderAfterStyle webkitBorderAfterWidth webkitBorderBefore webkitBorderBeforeColor webkitBorderBeforeStyle webkitBorderBeforeWidth webkitBorderBottomLeftRadius webkitBorderBottomRightRadius webkitBorderEnd webkitBorderEndColor webkitBorderEndStyle webkitBorderEndWidth webkitBorderHorizontalSpacing webkitBorderImage webkitBorderRadius webkitBorderStart webkitBorderStartColor webkitBorderStartStyle webkitBorderStartWidth webkitBorderTopLeftRadius webkitBorderTopRightRadius webkitBorderVerticalSpacing webkitBoxAlign webkitBoxDecorationBreak webkitBoxDirection webkitBoxFlex webkitBoxOrdinalGroup webkitBoxOrient webkitBoxPack webkitBoxReflect webkitBoxShadow webkitBoxSizing webkitClipPath webkitColumnBreakAfter webkitColumnBreakBefore webkitColumnBreakInside webkitColumnCount webkitColumnGap webkitColumnRule webkitColumnRuleColor webkitColumnRuleStyle webkitColumnRuleWidth webkitColumnSpan webkitColumnWidth webkitColumns webkitFilter webkitFlex webkitFlexBasis webkitFlexDirection webkitFlexFlow webkitFlexGrow webkitFlexShrink webkitFlexWrap webkitFontFeatureSettings webkitFontSmoothing webkitHyphenateCharacter webkitJustifyContent webkitLineBreak webkitLineClamp webkitLocale webkitLogicalHeight webkitLogicalWidth webkitMarginAfter webkitMarginBefore webkitMarginEnd webkitMarginStart webkitMask webkitMaskBoxImage webkitMaskBoxImageOutset webkitMaskBoxImageRepeat webkitMaskBoxImageSlice webkitMaskBoxImageSource webkitMaskBoxImageWidth webkitMaskClip webkitMaskComposite webkitMaskImage webkitMaskOrigin webkitMaskPosition webkitMaskPositionX webkitMaskPositionY webkitMaskRepeat webkitMaskSize webkitMaxLogicalHeight webkitMaxLogicalWidth webkitMinLogicalHeight webkitMinLogicalWidth webkitOpacity webkitOrder webkitPaddingAfter webkitPaddingBefore webkitPaddingEnd webkitPaddingStart webkitPerspective webkitPerspectiveOrigin webkitPerspectiveOriginX webkitPerspectiveOriginY webkitPrintColorAdjust webkitRtlOrdering webkitRubyPosition webkitShapeImageThreshold webkitShapeMargin webkitShapeOutside webkitTapHighlightColor webkitTextCombine webkitTextDecorationsInEffect webkitTextEmphasis webkitTextEmphasisColor webkitTextEmphasisPosition webkitTextEmphasisStyle webkitTextFillColor webkitTextOrientation webkitTextSecurity webkitTextSizeAdjust webkitTextStroke webkitTextStrokeColor webkitTextStrokeWidth webkitTransform webkitTransformOrigin webkitTransformOriginX webkitTransformOriginY webkitTransformOriginZ webkitTransformStyle webkitTransition webkitTransitionDelay webkitTransitionDuration webkitTransitionProperty webkitTransitionTimingFunction webkitUserDrag webkitUserModify webkitUserSelect webkitWritingMode whiteSpace whiteSpaceCollapse widows width willChange windowDrag wordBreak wordSpacing wordWrap writingMode x y zIndex zoom cssFloat".split(" "));
	// One handler for every declaration (a computed style is one per call).
	const DECL_HANDLER = {
		get(t, k, r) {
			if (typeof k !== "string" || k in t) {
				const v = Reflect.get(t, k, t);
				return typeof v === "function" ? v.bind(t) : v;
			}
			const c0 = k.charCodeAt(0);
			if (c0 >= 48 && c0 <= 57 && /^\d+$/.test(k)) return t.item(Number(k));
			return declared(t._m, readKeyOf(k));
		},
		set(t, k, v) {
			if (typeof k !== "string") return true;
			if (k in t) return Reflect.set(t, k, v, t);
			t.setProperty(kebabOf(k), v === null || v === undefined ? "" : String(v));
			return true;
		},
		has(t, k) {
			return k in t || (typeof k === "string" && (STYLE_NAMES.has(k) || STYLE_NAMES.has(camel(k)) || t._m.has(kebabOf(k))));
		},
		ownKeys(t) {
			return [...new Set([...Reflect.ownKeys(t), ...[...t._m.keys()].map(camel)])];
		},
		getOwnPropertyDescriptor(t, k) {
			if (typeof k === "string" && t._m.has(kebabOf(k))) return { value: t.getPropertyValue(kebabOf(k)), enumerable: true, configurable: true, writable: true };
			return Reflect.getOwnPropertyDescriptor(t, k);
		},
	};
	// Property names as scripts write them (`backgroundImage`), converted
	// once each.
	const kebabs = new Map();
	const kebabOf = (k) => {
		let s = kebabs.get(k);
		if (s === undefined) {
			if (kebabs.size > 4096) kebabs.clear();
			s = kebab(k);
			s = canonical(s) ?? s;
			kebabs.set(k, s);
		}
		return s;
	};
	// The key `getPropertyValue` looks a property read as `style[k]` up by,
	// worked out once per name (a page walk reads one per element).
	const readKeys = new Map();
	const readKeyOf = (k) => {
		let s = readKeys.get(k);
		if (s === undefined) {
			if (readKeys.size > 4096) readKeys.clear();
			const kk = kebabOf(k);
			s = kk.startsWith("--") ? kk : canonical(kk.toLowerCase());
			readKeys.set(k, s);
		}
		return s;
	};
	const declProxy = (decl) => new Proxy(decl, DECL_HANDLER);
	// What `getComputedStyle` hands out, as Chromium's: a new object each
	// call, live (each read asks for the element's computed values as they
	// are then, `D.computedOf`, set by css.js) and read only (a write throws
	// NoModificationAllowedError). Its properties are accessors on its
	// prototype, as a browser's are, not a proxy's traps: it was a proxy
	// over a copy of the values made on every call, which a script walking
	// the page (uwu-ifier reads each element's background image for every
	// element added) paid for on every element.
	const readOnly = (what, k) => {
		throw new g.DOMException(`Failed to ${what} on 'CSSStyleDeclaration': These styles are computed, and therefore the '${k}' property is read-only.`, "NoModificationAllowedError");
	};
	const declProto = CSSStyleDeclaration.prototype;
	const CS_EL = Symbol("element");
	class ComputedStyle {
		constructor(el) {
			this[CS_EL] = el;
		}
		get _m() {
			return D.computedOf(this[CS_EL]);
		}
	}
	// What css.js last confirmed the cascade token for (`D.computedOf`): while
	// the document, the window and its preferences are as they were then, an
	// element whose result carries that token reads it at once.
	const quick = (D.quick = { tok: null, sum: -1, w: -1, h: -1, scheme: null, rm: null });
	const quickBase = (el) => {
		const m = el._cs;
		const q = quick;
		if (m === undefined || m.tok !== q.tok || fresh.size !== 0 || q.sum !== D.genSum() || q.w !== g.innerWidth || q.h !== g.innerHeight || q.scheme !== D.colorScheme || q.rm !== !!D.reducedMotion) return null;
		return m.res.base;
	};
	// What Chromium's computed style reads for a property no rule, inline
	// style or other part of the cascade gives the element (each measured
	// on plain elements in Chrome 157, the same for every kind): its initial
	// value, and for an inherited property the parent's, up to the initial
	// value at the root. Such a property read "" (uwu-ifier tests
	// `backgroundImage` against "none", as Chromium answers). A shorthand
	// that holds the property without writing it out is read for it
	// (js/shorthand.js); one that cannot be leaves it "".
	const tableOf = (s) =>
		new Map(
			s.split("|").map((x) => {
				const i = x.indexOf(":");
				return [x.slice(0, i), x.slice(i + 1)];
			}),
		);
	const ANIM_LONG_INLINE = ["animation-name", "animation-duration", "animation-delay", "animation-iteration-count", "animation-direction", "animation-timing-function", "animation-play-state", "animation-fill-mode"];
	const INITIAL = tableOf("-webkit-border-image:none|-webkit-box-align:stretch|-webkit-box-decoration-break:slice|-webkit-box-direction:normal|-webkit-box-flex:0|-webkit-box-ordinal-group:1|-webkit-box-orient:horizontal|-webkit-box-pack:start|-webkit-box-reflect:none|-webkit-line-clamp:none|-webkit-mask-box-image:none|-webkit-mask-box-image-outset:0|-webkit-mask-box-image-repeat:stretch|-webkit-mask-box-image-slice:0 fill|-webkit-mask-box-image-source:none|-webkit-mask-box-image-width:auto|-webkit-mask-position-x:0%|-webkit-mask-position-y:0%|-webkit-user-drag:auto|align-content:normal|align-items:normal|align-self:auto|alignment-baseline:auto|anchor-name:none|anchor-scope:none|animation-composition:replace|animation-delay:0s|animation-direction:normal|animation-duration:0s|animation-fill-mode:none|animation-iteration-count:1|animation-name:none|animation-play-state:running|animation-range-end:normal|animation-range-start:normal|animation-timeline:auto|animation-timing-function:ease|animation-trigger:none|app-region:none|aspect-ratio:auto|backdrop-filter:none|backface-visibility:visible|background-attachment:scroll|background-blend-mode:normal|background-clip:border-box|background-image:none|background-origin:padding-box|background-position:0% 0%|background-repeat:repeat|background-size:auto|baseline-shift:0px|baseline-source:auto|border-bottom-left-radius:0px|border-bottom-right-radius:0px|border-end-end-radius:0px|border-end-start-radius:0px|border-image-outset:0|border-image-repeat:stretch|border-image-slice:100%|border-image-source:none|border-image-width:1|border-shape:none|border-start-end-radius:0px|border-start-start-radius:0px|border-top-left-radius:0px|border-top-right-radius:0px|box-decoration-break:slice|box-shadow:none|break-after:auto|break-before:auto|break-inside:auto|buffered-rendering:auto|clear:none|clip:auto|clip-path:none|column-count:auto|column-fill:balance|column-gap:normal|column-height:auto|column-rule-break:normal|column-rule-inset-cap-end:0px|column-rule-inset-cap-start:0px|column-rule-inset-junction-end:0px|column-rule-inset-junction-start:0px|column-rule-style:none|column-rule-visibility-items:normal|column-rule-width:3px|column-span:none|column-width:auto|column-wrap:auto|contain:none|contain-intrinsic-block-size:none|contain-intrinsic-height:none|contain-intrinsic-inline-size:none|contain-intrinsic-size:none|contain-intrinsic-width:none|container-name:none|container-type:normal|content:normal|content-visibility:visible|corner-bottom-left-shape:superellipse(1)|corner-bottom-right-shape:superellipse(1)|corner-end-end-shape:superellipse(1)|corner-end-start-shape:superellipse(1)|corner-start-end-shape:superellipse(1)|corner-start-start-shape:superellipse(1)|corner-top-left-shape:superellipse(1)|corner-top-right-shape:superellipse(1)|counter-increment:none|counter-reset:none|counter-set:none|cx:0px|cy:0px|d:none|field-sizing:fixed|filter:none|flex-basis:auto|flex-direction:row|flex-grow:0|flex-line-count:1|flex-shrink:1|flex-wrap:nowrap|float:none|flood-color:rgb(0, 0, 0)|flood-opacity:1|frame-sizing:auto|grid-auto-columns:auto|grid-auto-flow:row|grid-auto-rows:auto|grid-column-end:auto|grid-column-start:auto|grid-row-end:auto|grid-row-start:auto|grid-template-areas:none|grid-template-columns:none|grid-template-rows:none|initial-letter:normal|inset-block-end:auto|inset-block-start:auto|inset-inline-end:auto|inset-inline-start:auto|interest-delay-end:normal|interest-delay-start:normal|interpolate-size:numeric-only|isolation:auto|justify-content:normal|justify-items:normal|justify-self:auto|lighting-color:rgb(255, 255, 255)|margin-inline-end:0px|margin-inline-start:0px|margin-left:0px|margin-right:0px|margin-trim:none|mask-clip:border-box|mask-composite:add|mask-image:none|mask-mode:match-source|mask-origin:border-box|mask-position:0% 0%|mask-repeat:repeat|mask-size:auto|mask-type:luminance|max-block-size:none|max-height:none|max-inline-size:none|max-width:none|min-block-size:0px|min-height:0px|min-inline-size:0px|min-width:0px|mix-blend-mode:normal|object-fit:fill|object-position:50% 50%|object-view-box:none|offset-anchor:auto|offset-distance:0px|offset-path:none|offset-position:normal|offset-rotate:auto 0deg|order:0|outline-offset:0px|outline-style:none|outline-width:3px|overflow-anchor:auto|overlay:none|overscroll-behavior-block:auto|overscroll-behavior-inline:auto|overscroll-behavior-x:auto|overscroll-behavior-y:auto|perspective:none|position-anchor:normal|position-area:none|position-try-fallbacks:none|position-try-order:normal|position-visibility:anchor-visible|r:0px|reading-flow:normal|reading-order:0|resize:none|rotate:none|row-gap:normal|row-rule-break:normal|row-rule-inset-cap-end:0px|row-rule-inset-cap-start:0px|row-rule-inset-junction-end:0px|row-rule-inset-junction-start:0px|row-rule-style:none|row-rule-visibility-items:normal|row-rule-width:3px|rule-overlap:row-over-column|rx:auto|ry:auto|scale:none|scroll-axis-lock:auto|scroll-behavior:auto|scroll-initial-target:none|scroll-margin-block-end:0px|scroll-margin-block-start:0px|scroll-margin-bottom:0px|scroll-margin-inline-end:0px|scroll-margin-inline-start:0px|scroll-margin-left:0px|scroll-margin-right:0px|scroll-margin-top:0px|scroll-marker-group:none|scroll-padding-block-end:auto|scroll-padding-block-start:auto|scroll-padding-bottom:auto|scroll-padding-inline-end:auto|scroll-padding-inline-start:auto|scroll-padding-left:auto|scroll-padding-right:auto|scroll-padding-top:auto|scroll-snap-align:none|scroll-snap-stop:normal|scroll-snap-type:none|scroll-target-group:none|scroll-timeline-axis:block|scroll-timeline-name:none|scrollbar-color:auto|scrollbar-gutter:auto|scrollbar-width:auto|shape-image-threshold:0|shape-margin:0px|shape-outside:none|stop-color:rgb(0, 0, 0)|stop-opacity:1|table-layout:auto|text-box-trim:none|text-decoration-inset:0px|text-decoration-style:solid|text-decoration-thickness:auto|text-overflow:clip|timeline-scope:none|timeline-trigger-activation-range-end:normal|timeline-trigger-activation-range-start:normal|timeline-trigger-active-range-end:auto|timeline-trigger-active-range-start:auto|timeline-trigger-name:none|timeline-trigger-source:auto|touch-action:auto|transform-box:view-box|transform-style:flat|transition-behavior:normal|transition-delay:0s|transition-duration:0s|transition-property:all|transition-timing-function:ease|translate:none|trigger-scope:none|user-select:auto|vector-effect:none|vertical-align:baseline|view-timeline-axis:block|view-timeline-inset:auto|view-timeline-name:none|view-transition-class:none|view-transition-group:normal|view-transition-name:none|view-transition-scope:none|will-change:auto|window-drag:none|x:0px|y:0px|zoom:1");
	const INHERITED_INITIAL = tableOf("-webkit-border-horizontal-spacing:0px|-webkit-border-vertical-spacing:0px|-webkit-font-smoothing:auto|-webkit-line-break:auto|-webkit-locale:auto|-webkit-rtl-ordering:logical|-webkit-ruby-position:before|-webkit-tap-highlight-color:rgba(0, 0, 0, 0.18)|-webkit-text-combine:none|-webkit-text-orientation:vertical-right|-webkit-text-security:none|-webkit-text-stroke-width:0px|-webkit-user-modify:read-only|-webkit-writing-mode:horizontal-tb|accent-color:auto|border-collapse:separate|caption-side:top|caret-animation:auto|caret-shape:auto|clip-rule:nonzero|color-interpolation:srgb|color-interpolation-filters:linearrgb|color-rendering:auto|color-scheme:normal|direction:ltr|dominant-baseline:auto|dynamic-range-limit:no-limit|empty-cells:show|fill:rgb(0, 0, 0)|fill-opacity:1|fill-rule:nonzero|font-feature-settings:normal|font-kerning:auto|font-language-override:normal|font-optical-sizing:auto|font-palette:normal|font-size-adjust:none|font-stretch:100%|font-style:normal|font-synthesis-small-caps:auto|font-synthesis-style:auto|font-synthesis-weight:auto|font-variant:normal|font-variant-alternates:normal|font-variant-caps:normal|font-variant-east-asian:normal|font-variant-emoji:normal|font-variant-ligatures:normal|font-variant-numeric:normal|font-variant-position:normal|font-variation-settings:normal|forced-color-adjust:auto|hyphenate-character:auto|hyphenate-limit-chars:auto|hyphens:manual|image-orientation:from-image|image-rendering:auto|interactivity:auto|letter-spacing:normal|line-break:auto|list-style-image:none|list-style-position:outside|list-style-type:disc|marker-end:none|marker-mid:none|marker-start:none|math-depth:0|math-shift:normal|math-style:normal|orphans:2|overflow-wrap:normal|paint-order:normal|pointer-events:auto|print-color-adjust:economy|quotes:auto|ruby-align:space-around|ruby-overhang:auto|ruby-position:over|shape-rendering:auto|speak:normal|stroke:none|stroke-dasharray:none|stroke-dashoffset:0px|stroke-linecap:butt|stroke-linejoin:miter|stroke-miterlimit:4|stroke-opacity:1|stroke-width:1px|tab-size:8|text-align-last:auto|text-anchor:start|text-autospace:no-autospace|text-box-edge:auto|text-combine-upright:none|text-decoration-skip-ink:auto|text-emphasis-position:over|text-emphasis-style:none|text-fit:none|text-indent:0px|text-justify:auto|text-orientation:mixed|text-rendering:auto|text-shadow:none|text-size-adjust:auto|text-spacing-trim:normal|text-transform:none|text-underline-offset:auto|text-underline-position:auto|text-wrap-mode:wrap|text-wrap-style:auto|white-space-collapse:collapse|widows:2|word-break:normal|word-spacing:0px|writing-mode:horizontal-tb");
	// Shorthands not named by a leading part of the property's name, and
	// leading parts that are properties of their own, not shorthands.
	const SHORTHAND_OF = new Map([
		...["border-top-left-radius", "border-top-right-radius", "border-bottom-left-radius", "border-bottom-right-radius", "border-start-start-radius", "border-start-end-radius", "border-end-start-radius", "border-end-end-radius"].map((k) => [k, ["border-radius"]]),
		["row-gap", ["gap"]],
		["column-gap", ["gap"]],
		["align-content", ["place-content"]],
		["justify-content", ["place-content"]],
		["align-items", ["place-items"]],
		["justify-items", ["place-items"]],
		["align-self", ["place-self"]],
		["justify-self", ["place-self"]],
		["white-space-collapse", ["white-space"]],
		["text-wrap-mode", ["white-space", "text-wrap"]],
		["column-count", ["columns"]],
		["column-width", ["columns"]],
		["grid-row-start", ["grid-area"]],
		["grid-row-end", ["grid-area"]],
		["grid-column-start", ["grid-area"]],
		["grid-column-end", ["grid-area"]],
		["-webkit-mask-position-x", ["mask", "mask-position"]],
		["-webkit-mask-position-y", ["mask", "mask-position"]],
		["-webkit-border-horizontal-spacing", ["border-spacing"]],
		["-webkit-border-vertical-spacing", ["border-spacing"]],
		["inset-block-start", ["inset"]],
		["inset-block-end", ["inset"]],
		["inset-inline-start", ["inset"]],
		["inset-inline-end", ["inset"]],
		["row-rule-style", ["rule"]],
		["row-rule-width", ["rule"]],
		["column-rule-break", ["rule-break"]],
		["row-rule-break", ["rule-break"]],
		["column-rule-visibility-items", ["rule-visibility-items"]],
		["row-rule-visibility-items", ["rule-visibility-items"]],
		["column-rule-inset-cap-start", ["rule-inset", "rule-inset-cap"]],
		["column-rule-inset-cap-end", ["rule-inset", "rule-inset-cap"]],
		["row-rule-inset-cap-start", ["rule-inset", "rule-inset-cap"]],
		["row-rule-inset-cap-end", ["rule-inset", "rule-inset-cap"]],
		["column-rule-inset-junction-start", ["rule-inset", "rule-inset-junction"]],
		["column-rule-inset-junction-end", ["rule-inset", "rule-inset-junction"]],
		["row-rule-inset-junction-start", ["rule-inset", "rule-inset-junction"]],
		["row-rule-inset-junction-end", ["rule-inset", "rule-inset-junction"]],
		["corner-top-left-shape", ["corner-shape", "corner-top-shape", "corner-left-shape"]],
		["corner-top-right-shape", ["corner-shape", "corner-top-shape", "corner-right-shape"]],
		["corner-bottom-right-shape", ["corner-shape", "corner-bottom-shape", "corner-right-shape"]],
		["corner-bottom-left-shape", ["corner-shape", "corner-bottom-shape", "corner-left-shape"]],
		["corner-start-start-shape", ["corner-shape", "corner-block-start-shape", "corner-inline-start-shape"]],
		["corner-start-end-shape", ["corner-shape", "corner-block-start-shape", "corner-inline-end-shape"]],
		["corner-end-end-shape", ["corner-shape", "corner-block-end-shape", "corner-inline-end-shape"]],
		["corner-end-start-shape", ["corner-shape", "corner-block-end-shape", "corner-inline-start-shape"]],
		["font-variant", ["font-variant-ligatures", "font-variant-caps", "font-variant-numeric", "font-variant-east-asian", "font-variant-alternates", "font-variant-position", "font-variant-emoji"]],
	]);
	const NOT_SHORTHANDS = new Set(["transform", "stroke", "contain", "fill", "color", "position", "text-align", "clip", "overflow", "perspective", "content", "font-size"]);
	const NOT_COVERED = new Map([
		["animation-trigger", new Set(["animation"])],
		["border-shape", new Set(["border"])],
		["flex-line-count", new Set(["flex"])],
		["margin-trim", new Set(["margin"])],
		["text-decoration-inset", new Set(["text-decoration"])],
		...["column-rule-break", "column-rule-visibility-items", "column-rule-inset-cap-start", "column-rule-inset-cap-end", "column-rule-inset-junction-start", "column-rule-inset-junction-end"].map((k) => [k, new Set(["column-rule"])]),
		...["row-rule-break", "row-rule-visibility-items", "row-rule-inset-cap-start", "row-rule-inset-cap-end", "row-rule-inset-junction-start", "row-rule-inset-junction-end"].map((k) => [k, new Set(["row-rule"])]),
	]);
	// Worked out from the `background` shorthand already (css.js).
	const FROM_SHORTHAND = new Set(["background-image", "background-color"]);
	const coveredBy = (m, key) => {
		if (FROM_SHORTHAND.has(key)) return false;
		const hasDecl = (s) => {
			const d = m.get(s);
			return d !== undefined && !d.synth;
		};
		const skip = NOT_COVERED.get(key);
		for (let i = key.indexOf("-", 1); i > 0; i = key.indexOf("-", i + 1)) {
			const head = key.slice(0, i);
			if (hasDecl(head) && !NOT_SHORTHANDS.has(head) && !skip?.has(head)) return true;
		}
		return SHORTHAND_OF.get(key)?.some((s) => hasDecl(s)) ?? false;
	};
	// As computed values are written: `0` with its unit, a number whole.
	const computedLonghand = (value, initial) => (/^[+-]?0+(\.0+)?$/.test(value) && /px$/.test(initial ?? "0px") ? "0px" : /^\.\d/.test(value) ? `0${value}` : value);
	const computedRead = (el, m, key) => {
		const d = m.get(key);
		if (d !== undefined) return d.value;
		if (key.startsWith("--")) return D.tokenOf?.(el, key) ?? "";
		const initial = INITIAL.get(key);
		const covered = coveredBy(m, key);
		if (covered) return computedLonghand(L.longhand(m, key) ?? "", initial);
		if (initial !== undefined) return initial;
		const inherited = INHERITED_INITIAL.get(key);
		if (inherited === undefined) return "";
		const up = D.flatParent?.(el) ?? el.parentNode;
		return up instanceof Element ? computedRead(up, quickBase(up) ?? D.computedOf(up), key) : inherited;
	};
	const computedProto = ComputedStyle.prototype;
	Object.setPrototypeOf(computedProto, declProto);
	const fixed = (value) => ({ value, writable: true, configurable: true });
	Object.defineProperties(computedProto, {
		constructor: fixed(CSSStyleDeclaration),
		_owner: { value: null, configurable: true },
		_shared: { value: false, configurable: true },
		_own: fixed(() => {}),
		_setSilently: fixed(() => {}),
		getPropertyValue: fixed(function (k) {
			k = String(k);
			return computedRead(this[CS_EL], quickBase(this[CS_EL]) ?? this._m, k.startsWith("--") ? k : canonical(k.toLowerCase()));
		}),
		setProperty: fixed(function (k) {
			readOnly("execute 'setProperty'", String(k));
		}),
		removeProperty: fixed(function (k) {
			readOnly("execute 'removeProperty'", String(k));
		}),
		cssText: {
			get: Object.getOwnPropertyDescriptor(declProto, "cssText").get,
			set() {
				readOnly("set the 'cssText' property", "cssText");
			},
			configurable: true,
		},
	});
	// Each property by its names (`backgroundImage`, `background-image`,
	// `webkitTransform`, `WebkitTransform`), and the names by index.
	for (const n of STYLE_NAMES) {
		const names = [n, kebab(n)];
		if (n.startsWith("webkit")) names.push(`W${n.slice(1)}`);
		for (const name of names) {
			if (name in computedProto) continue;
			const key = readKeyOf(name);
			Object.defineProperty(computedProto, name, {
				get() {
					return computedRead(this[CS_EL], quickBase(this[CS_EL]) ?? this._m, key);
				},
				set() {
					readOnly(`set the '${name}' property`, name);
				},
				enumerable: true,
				configurable: true,
			});
		}
	}
	for (let i = 0; i < 512; i++)
		Object.defineProperty(computedProto, String(i), {
			get() {
				return i < this._m.size ? [...this._m.keys()][i] : undefined;
			},
			configurable: true,
		});
	D.computedDecl = (el) => new ComputedStyle(el);
	D.CSSStyleDeclaration = CSSStyleDeclaration;
	D.declProxy = declProxy;
	D.kebab = kebab;
	g.CSSStyleDeclaration = CSSStyleDeclaration;

	// ---------------------------------------------------------------- class list / dataset
	class DOMTokenList {
		constructor(el, attr) {
			this._el = el;
			this._attr = attr;
		}
		_get() {
			return this._attr === "class" ? elClassList(this._el).slice() : [...new Set((this._el.getAttribute(this._attr) ?? "").split(/\s+/).filter(Boolean))];
		}
		_set(list) {
			this._el.setAttribute(this._attr, list.join(" "));
		}
		add(...cs) {
			const by = touch(this._el);
			const l = this._get();
			let changed = false;
			for (const c of cs.map(String)) {
				if (!c) continue;
				if (!l.includes(c)) {
					l.push(c);
					changed = true;
				} else if (this._attr === "class" && !reconciling && isHostTracked(this._el) && by !== undefined && this._el._classBy?.has(c)) {
					noteHostClass(this._el, c, true, true, by);
				}
			}
			if (changed || !this._el.hasAttribute(this._attr)) this._set(l);
		}
		remove(...cs) {
			const by = !reconciling ? L.currentPlugin() : undefined;
			const l = this._get();
			const drop = cs.map(String);
			const n = l.filter((c) => !drop.includes(c));
			if (this._attr === "class" && !reconciling && isHostTracked(this._el) && by !== undefined) {
				for (const c of drop) if (c && !l.includes(c) && this._el._classBy?.has(c)) noteHostClass(this._el, c, false, false, by);
			}
			if (n.length !== l.length) this._set(n);
		}
		toggle(c, force) {
			c = String(c);
			const has = this._get().includes(c);
			const on = force === undefined ? !has : !!force;
			if (on && !has) this.add(c);
			if (!on && has) this.remove(c);
			return on;
		}
		contains(c) {
			return this._get().includes(String(c));
		}
		replace(a, b) {
			const l = this._get();
			const i = l.indexOf(a);
			if (i < 0) return false;
			l[i] = b;
			this._set([...new Set(l)]);
			return true;
		}
		item(i) {
			return this._get()[i] ?? null;
		}
		supports() {
			return true;
		}
		get length() {
			return this._get().length;
		}
		get value() {
			return this._el.getAttribute(this._attr) ?? "";
		}
		set value(v) {
			this._el.setAttribute(this._attr, v);
		}
		toString() {
			return this.value;
		}
		forEach(cb, self) {
			this._get().forEach((c, i) => cb.call(self, c, i, this));
		}
		entries() {
			return this._get().entries();
		}
		keys() {
			return this._get().keys();
		}
		values() {
			return this._get().values();
		}
		[Symbol.iterator]() {
			return this._get()[Symbol.iterator]();
		}
	}
	g.DOMTokenList = DOMTokenList;
	const dataKey = (k) => `data-${k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}`;
	class DOMStringMap {}
	g.DOMStringMap = DOMStringMap;
	// `classList[0]`: no list read by index is longer.
	for (let i = 0; i < 64; i++)
		Object.defineProperty(DOMTokenList.prototype, i, {
			get() {
				return this._get()[i];
			},
			configurable: true,
		});
	const datasetOf = (el) =>
		new Proxy(
			Object.create(DOMStringMap.prototype),
			{
				get: (_, k) => (typeof k === "string" ? (el.getAttribute(dataKey(k)) ?? undefined) : undefined),
				set: (_, k, v) => (el.setAttribute(dataKey(String(k)), v), true),
				deleteProperty: (_, k) => (el.removeAttribute(dataKey(String(k))), true),
				has: (_, k) => typeof k === "string" && el.hasAttribute(dataKey(k)),
				ownKeys: () => el.getAttributeNames().filter((n) => n.startsWith("data-")).map((n) => n.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase())),
				getOwnPropertyDescriptor: (_, k) => (typeof k === "string" && el.hasAttribute(dataKey(k)) ? { value: el.getAttribute(dataKey(k)), enumerable: true, configurable: true, writable: true } : undefined),
			},
		);

	// ---------------------------------------------------------------- elements
	const VOID = new Set(["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"]);
	const rectObj = (r) => new g.DOMRect(...(r ?? []));
	// The rect plugins see: an element's own (host elements), else the nearest
	// ancestor's that has one (the UI leaves small parts such as cells
	// without a rect; parts not on screen are not in the tree at all).
	// A `position: fixed|absolute` element a plugin appended to the page (a
	// context menu, a tooltip) has no box of the UI's; it measures itself,
	// then places itself (`min(clientX, innerWidth - width - 10)`). Its size
	// is what its style declares, as lengths in px, em, %, vw or vh, not
	// the viewport's, which would push it to the page's corner.
	// A size its style leaves to its content (a menu's rows) is the size the
	// UI laid it out at (`_rect`, see `floatsUnsized`); its place is always
	// its style's, so a script that moves it reads the new place at once.
	// The parent, and from a shadow root its host: a box in a shadow tree
	// is placed as its host's content.
	const upFlat = (n) => n.parentNode ?? (n instanceof ShadowRoot ? n.host : null);
	const floatingRect = (el) => {
		for (let n = el; n && n !== html && n !== body && n !== wimp; n = upFlat(n)) {
			if (n.nodeType !== 1 || n._hostKey !== undefined) continue;
			// The declared style only: a computed width asks for this very box.
			const props = L.css?.cascaded(n).props;
			if (!props) continue;
			const pos = String(props.get("position") ?? "").trim();
			if (pos !== "fixed" && pos !== "absolute") continue;
			// A side from its own property or from `inset` (one to four values).
			const side = (name) => {
				const own = props.get(name);
				if (own !== undefined) return own;
				const all = String(props.get("inset") ?? "").trim().split(/\s+/).filter(Boolean);
				const [t, r = t, bt = t, l = r] = all;
				return { top: t, right: r, bottom: bt, left: l }[name];
			};
			const len = (name, base) => {
				const m = /^(-?[\d.]+)(px|%|vw|vh|em|rem)?$/.exec(String((/^(top|right|bottom|left)$/.test(name) ? side(name) : props.get(name)) ?? "").trim());
				if (!m) return null;
				const v = parseFloat(m[1]);
				if (m[2] === "%") return (base * v) / 100;
				if (m[2] === "vw") return (g.innerWidth * v) / 100;
				if (m[2] === "vh") return (g.innerHeight * v) / 100;
				// TIDAL's root font is 14 px (`:root { --baseFontSize: 14 }`).
				return m[2] === "rem" ? v * 14 : m[2] === "em" ? v * 16 : v;
			};
			const laid = n._rect;
			const [left, right, top, bottom] = [len("left", g.innerWidth), len("right", g.innerWidth), len("top", g.innerHeight), len("bottom", g.innerHeight)];
			// A fixed box with no size of its own between two sides: the
			// space they leave in the window (a backdrop at `inset: 0`).
			const fixed = pos === "fixed";
			const across = fixed && left !== null && right !== null ? Math.max(0, g.innerWidth - left - right) : null;
			const down = fixed && top !== null && bottom !== null ? Math.max(0, g.innerHeight - top - bottom) : null;
			const w = len("width", g.innerWidth) ?? across ?? laid?.[2] ?? len("min-width", g.innerWidth);
			const h = len("height", g.innerHeight) ?? down ?? laid?.[3] ?? len("min-height", g.innerHeight);
			if (w === null && h === null) continue;
			return [left ?? (right !== null ? g.innerWidth - right - (w ?? 0) : 0), top ?? (bottom !== null ? g.innerHeight - bottom - (h ?? 0) : 0), w ?? 0, h ?? 0];
		}
		return null;
	};
	// A `position: fixed|absolute` element a plugin appended to the page
	// whose style leaves its width or height to its content: only the UI
	// knows that size, so a read of its box asks where the UI drew it.
	const floatsUnsized = (el) => {
		const up = el.parentNode;
		if (el._hostKey !== undefined || (up !== html && up !== body && up !== wimp)) return false;
		const props = L.css?.cascaded(el).props;
		if (!props) return false;
		const pos = String(props.get("position") ?? "").trim();
		if (pos !== "fixed" && pos !== "absolute") return false;
		const sized = (name) => /^-?[\d.]+(px|%|vw|vh|em|rem)?$/.test(String(props.get(name) ?? "").trim());
		return !sized("width") || !sized("height");
	};
	// A `position: fixed` element is placed against the window wherever it
	// was inserted (radiant-lyrics' backdrop, `100vw` x `100vh` inside
	// `main`): it does not take the box of the app element round it.
	const fixedPlugin = (n) => n.nodeType === 1 && n._hostKey === undefined && String(L.css?.cascaded(n)?.props?.get("position") ?? "").trim() === "fixed";
	// The size a plugin's element was given in px: what is known of one the
	// UI has not drawn. One that is not displayed has none.
	const ownSize = (el) => {
		if (el._hostKey !== undefined || el === html || el === body || el === wimp) return null;
		for (let n = el; n instanceof Element && n._hostKey === undefined; n = upFlat(n)) if (String(L.css?.cascaded(n)?.props?.get("display") ?? "").trim() === "none") return [0, 0, 0, 0];
		const [w, h] = ["width", "height"].map((k) => /^([\d.]+)px$/.exec(String(L.css?.cascaded(el)?.props?.get(k) ?? "").trim())?.[1]);
		return w === undefined || h === undefined ? null : [0, 0, Number(w), Number(h)];
	};
	const rectOf = (el) => {
		// Measured once (`_rect`), it is still placed by its style.
		if (el._rect && el._hostKey === undefined && floatsUnsized(el)) {
			const r = floatingRect(el);
			if (r) return r;
		}
		for (let n = el; n; n = upFlat(n)) {
			if (n._rect && n !== html && n !== body && n !== wimp) return n._rect;
			if (n === html || n === body || n === wimp) {
				return floatingRect(el) ?? n._rect ?? ownSize(el) ?? [0, 0, g.innerWidth, g.innerHeight];
			}
			if (fixedPlugin(n)) {
				const r = floatingRect(el);
				if (r) return r;
			}
		}
		return null;
	};
	D.rectOf = rectOf;
	// What the UI moves by a plugin's `transform` once all is laid out
	// (`HostTree.moved`): an app element's key and `[x, y, scale]`.
	let movedHosts = new Map();
	const elementsIn = (node) => node.childNodes.filter((n) => n instanceof Element);
	const childrenOf = (node) => (node._children ??= nodesList(() => elementsIn(node)));
	class Element extends Node {
		constructor(tag = "div", ns = HTML_NS) {
			super();
			this.namespaceURI = ns;
			this.localName = ns === HTML_NS ? String(tag).toLowerCase() : String(tag);
			this._attrs = new Map();
			this._style = null;
		}
		get nodeType() {
			return 1;
		}
		get tagName() {
			return this.namespaceURI === HTML_NS ? this.localName.toUpperCase() : this._prefix ? `${this._prefix}:${this.localName}` : this.localName;
		}
		get nodeName() {
			return this.tagName;
		}
		get prefix() {
			return this._prefix ?? null;
		}
		_cloneSelf() {
			const c = createEl(this.localName, this.namespaceURI);
			if (this._prefix) c._prefix = this._prefix;
			for (const [k, v] of this._attrs) c._attrs.set(k, v);
			if (this._hasUpperAttr) c._hasUpperAttr = true;
			if (this._attrs.has("style")) (c._style = new CSSStyleDeclaration(c))._setSilently(this._attrs.get("style"));
			if (this._attrs.has("src")) c._load?.();
			if (this._value !== undefined) c._value = this._value;
			if (this._checked !== undefined) c._checked = this._checked;
			return c;
		}
		_name(k) {
			k = String(k);
			return this.namespaceURI === HTML_NS ? k.toLowerCase() : k;
		}
		getAttribute(k) {
			k = this._name(k);
			// The attribute's text as it was set (Chromium keeps it); a change
			// through the style object writes the declarations' serialization.
			if (k === "style") return this._attrs.get("style") ?? (this._style?.length ? this._style.cssText : null);
			return this._attrs.get(k) ?? null;
		}
		hasAttribute(k) {
			return this._attrs.has(this._name(k)) || (this._name(k) === "style" && !!this._style?.length);
		}
		getAttributeNames() {
			return [...this._attrs.keys()];
		}
		setAttribute(k, v) {
			const by = touch(this);
			k = this._name(k);
			v = String(v);
			let prevStyle = null;
			let prevCls = null;
			const oldAttr = !reconciling && k !== "style" && k !== "class" ? (this._attrs.get(k) ?? null) : null;
			if (!reconciling) {
				if (k === "style") {
					this._pluginStyle = true;
					if (isHostTracked(this) && by !== undefined) prevStyle = new Map(this._style?._m ?? declsOf(this._attrs.get("style") ?? null));
				} else if (k === "class") {
					if (isHostTracked(this) && by !== undefined) prevCls = (this._attrs.get("class") ?? "").split(/\s+/).filter(Boolean);
				} else if (isHostTracked(this)) {
					if (this._hostKey !== undefined) (this._pluginAttrs ??= new Set()).add(k);
					noteHostAttr(this, k, oldAttr, v, by);
				}
			}
			this._setAttr(k, v);
			if (prevStyle) {
				const nextStyle = this._style?._m ?? NO_DECLS;
				for (const [pk, old] of prevStyle) noteHostStyleProp(this, pk, old, nextStyle.get(pk) ?? null);
				for (const [pk, next] of nextStyle) if (!prevStyle.has(pk)) noteHostStyleProp(this, pk, null, next);
			}
			if (prevCls) {
				const nextCls = v.split(/\s+/).filter(Boolean);
				for (const c of nextCls) if (!prevCls.includes(c)) noteHostClass(this, c, false, true, by);
				for (const c of prevCls) if (!nextCls.includes(c)) noteHostClass(this, c, true, false, by);
			}
		}
		_setAttr(k, v) {
			const old = this._attrs.get(k) ?? null;
			if (old === v && k !== "style") return;
			this._attrs.set(k, v);
			if (this.namespaceURI !== HTML_NS && k !== k.toLowerCase()) this._hasUpperAttr = true;
			if (k === "class") {
				this._clsList = null;
				this._canon = null;
				syncFullscreenClass(this, old, v);
			}
			let before = NO_DECLS;
			if (k === "style") {
				before = this._style?._m ?? declsOf(old);
				this._styleSync = true;
				(this._style ??= new CSSStyleDeclaration(this))._setSilently(v);
				this._styleSync = false;
			}
			if (!reconciling) {
				if (this._hostKey !== undefined) bumpHost();
				else bumpInjVer(this);
			}
			record("attributes", this, { attributeName: k, oldValue: old });
			// An element outside the document changes nothing drawn; it is
			// matched afresh when it is inserted.
			if (!this.isConnected) {
			} else if (k === "style") styleSet(this, before);
			else attrChanged(k, this);
			if (k === "href" || k === "src" || k === "rel") D.connected?.(this);
		}
		removeAttribute(k) {
			const by = !reconciling ? L.currentPlugin() : undefined;
			k = this._name(k);
			if (!reconciling && k === "style") {
				this._pluginStyle = true;
				if (isHostTracked(this) && by !== undefined) {
					const prevStyle = this._style?._m ?? declsOf(this._attrs.get("style") ?? null);
					for (const [pk, old] of prevStyle) noteHostStyleProp(this, pk, old, null);
				}
			} else if (!reconciling && k === "class" && isHostTracked(this) && by !== undefined) {
				const prevCls = (this._attrs.get("class") ?? "").split(/\s+/).filter(Boolean);
				for (const c of prevCls) noteHostClass(this, c, true, false, by);
			} else if (!reconciling && isHostTracked(this) && by !== undefined) {
				noteHostAttr(this, k, this._attrs.get(k) ?? null, null, by);
			}
			this._pluginAttrs?.delete(k);
			this._removeAttr(k);
		}
		_removeAttr(k) {
			if (!this._attrs.has(k)) return;
			const old = this._attrs.get(k);
			this._attrs.delete(k);
			if (k === "class") {
				this._clsList = null;
				this._canon = null;
			}
			const before = k === "style" ? (this._style?._m ?? declsOf(old)) : NO_DECLS;
			if (k === "style" && this._style) this._style._setSilently("");
			if (k === "popover") {
				this._popoverOpen = false;
				D.openPopovers.delete(this);
			}
			if (k === "open") {
				this._modal = false;
				D.openModals.delete(this);
			}
			if (!reconciling) {
				if (this._hostKey !== undefined) bumpHost();
				else bumpInjVer(this);
			}
			record("attributes", this, { attributeName: k, oldValue: old });
			// An element outside the document changes nothing drawn; it is
			// matched afresh when it is inserted.
			if (!this.isConnected) {
			} else if (k === "style") styleSet(this, before);
			else attrChanged(k, this);
		}
		toggleAttribute(k, f) {
			const on = f === undefined ? !this.hasAttribute(k) : !!f;
			on ? this.setAttribute(k, "") : this.removeAttribute(k);
			return on;
		}
		getAttributeNS(_, k) {
			return this.getAttribute(k);
		}
		setAttributeNS(_, k, v) {
			return this.setAttribute(String(k), v);
		}
		removeAttributeNS(_, k) {
			return this.removeAttribute(k);
		}
		hasAttributeNS(_, k) {
			return this.hasAttribute(k);
		}
		get attributes() {
			const list = [...this._attrs].map(([name, value]) => ({ name, value, localName: name, nodeName: name, specified: true }));
			return Object.assign(list, { getNamedItem: (n) => list.find((a) => a.name === n) ?? null, item: (i) => list[i] ?? null });
		}
		hasAttributes() {
			return this._attrs.size > 0;
		}
		get style() {
			if (!this._style) {
				this._style = new CSSStyleDeclaration(this);
				if (this._attrs.has("style")) this._style._setSilently(this._attrs.get("style"));
			}
			return (this._styleProxy ??= declProxy(this._style));
		}
		set style(v) {
			this.style.cssText = v;
		}
		_styleChanged() {
			if (this._styleSync) return;
			this._pluginStyle = true;
			touch(this);
			const old = this._attrs.get("style") ?? null;
			const text = this._style.cssText;
			if (text) this._attrs.set("style", text);
			else this._attrs.delete("style");
			record("attributes", this, { attributeName: "style", oldValue: old });
			if (this.isConnected) markStyleDirty(this);
		}
		get id() {
			return this.getAttribute("id") ?? "";
		}
		set id(v) {
			this.setAttribute("id", v);
		}
		get className() {
			return this.getAttribute("class") ?? "";
		}
		set className(v) {
			this.setAttribute("class", v);
		}
		get classList() {
			return (this._cl ??= new DOMTokenList(this, "class"));
		}
		get dataset() {
			return (this._ds ??= datasetOf(this));
		}
		get children() {
			return childrenOf(this);
		}
		get childElementCount() {
			return elementsIn(this).length;
		}
		get firstElementChild() {
			return this.childNodes.find((n) => n instanceof Element) ?? null;
		}
		get lastElementChild() {
			return this.childNodes.findLast((n) => n instanceof Element) ?? null;
		}
		get nextElementSibling() {
			const s = this.parentNode?.childNodes ?? [];
			for (let i = s.indexOf(this) + 1; i < s.length && i > 0; i++) if (s[i] instanceof Element) return s[i];
			return null;
		}
		get previousElementSibling() {
			const s = this.parentNode?.childNodes ?? [];
			for (let i = s.indexOf(this) - 1; i >= 0; i--) if (s[i] instanceof Element) return s[i];
			return null;
		}
		get innerHTML() {
			if (this.localName === "template" && this.content) return this.content.innerHTML;
			return this.childNodes.map(serialize).join("");
		}
		set innerHTML(v) {
			const by = touch(this);
			const prepParsed = (node) => {
				if (by !== undefined && node._hostKey === undefined && node._by === undefined) node._by = by;
				if (!(node instanceof Element)) return 0;
				const skip = SKIP.has(node.localName) || node._sprite;
				let total = 0;
				const kids = node.localName === "template" && node.content ? node.content.childNodes : node.childNodes;
				for (const c of kids) {
					const sub = prepParsed(c);
					if (skip) {
						c._inInjSelf = 0;
						continue;
					}
					const selfW = c instanceof Element ? (SKIP.has(c.localName) || c._sprite || c === html || c === body || c === wimp || c._hostKey !== undefined ? 0 : 1) : c instanceof Text ? 1 : 0;
					c._inInjSelf = selfW;
					total += selfW + sub;
				}
				if (!skip && total) node._injCount = (node._injCount ?? 0) + total;
				return skip ? 0 : total;
			};
			// A template's markup is its content's, as in Chromium; the
			// template itself keeps no children.
			if (this.localName === "template" && this.content) {
				const nodes = parseHTML(String(v ?? ""), false, "template");
				for (const n of nodes) prepParsed(n);
				this.content.replaceChildren(...nodes);
				return;
			}
			const nodes = parseHTML(String(v ?? ""), this.namespaceURI === SVG_NS || this.localName === "svg", this.localName);
			const removed = [...this.childNodes];
			let deltaW = 0;
			const skipC = SKIP.has(this.localName) || this._sprite;
			for (const c of removed) {
				if (!skipC) deltaW -= (c._inInjSelf ?? 0) + (c._injCount ?? 0);
				c._inInjSelf = 0;
				purgeDetachedState(c);
				c.parentNode = null;
				if (c._hostKey !== undefined && !reconciling) {
					c._pluginRemoved = true;
					noteHostRemoved(c, L.currentPlugin());
				}
			}
			this.childNodes.length = 0;
			for (const n of nodes) {
				const sub = prepParsed(n);
				this.childNodes.push(n);
				n.parentNode = this;
				const selfW = !skipC ? (n instanceof Element ? (SKIP.has(n.localName) || n._sprite || n === html || n === body || n === wimp || n._hostKey !== undefined ? 0 : 1) : n instanceof Text && !(this._hostKey !== undefined && !reconciling) ? 1 : 0) : 0;
				n._inInjSelf = selfW;
				deltaW += selfW + (skipC ? 0 : sub);
			}
			if (deltaW) for (let p = this; p; p = parentUp(p)) p._injCount = (p._injCount ?? 0) + deltaW;
			if (this._hostKey !== undefined && !reconciling) {
				this._textTouched = true;
				let own = "";
				for (const c of this.childNodes) if (c instanceof Text) own += c._data;
				noteHostText(this, own, by);
				bumpHost();
			} else if (!reconciling) bumpInjVer(this);
			record("childList", this, { removedNodes: removed, addedNodes: [...nodes] });
			if (isStyleish(this)) L.css?.styleElementDirty?.(this);
			if (this.isConnected && (isStyleish(this) || removed.some((n) => isStyleish(n) || holdsSheets(n)) || nodes.some((n) => isStyleish(n) || holdsSheets(n)))) {
				cssChanged();
			}
			for (const n of nodes) D.connected?.(n);
			for (const n of nodes) inserted.add(n);
			if (removed.length) detachedFrom.add(this);
			reshaped.add(this);
			markStructDirty(null);
		}
		get outerHTML() {
			return serialize(this);
		}
		set outerHTML(v) {
			const by = touch(this);
			const p = this.parentNode;
			if (!p) return;
			const nodes = parseHTML(String(v ?? ""), false, p.localName);
			const markTree = (node) => {
				if (by !== undefined && node._hostKey === undefined && node._by === undefined) node._by = by;
				if (!(node instanceof Element)) return 0;
				const skip = SKIP.has(node.localName) || node._sprite;
				let total = 0;
				const kids = node.localName === "template" && node.content ? node.content.childNodes : node.childNodes;
				for (const c of kids) {
					const sub = markTree(c);
					if (skip) {
						c._inInjSelf = 0;
						continue;
					}
					const selfW = c instanceof Element ? (SKIP.has(c.localName) || c._sprite || c === html || c === body || c === wimp || c._hostKey !== undefined ? 0 : 1) : c instanceof Text ? 1 : 0;
					c._inInjSelf = selfW;
					total += selfW + sub;
				}
				if (!skip && total) node._injCount = (node._injCount ?? 0) + total;
				return skip ? 0 : total;
			};
			for (const n of nodes) markTree(n);
			const ref = this.nextSibling;
			this.remove();
			for (const n of nodes) p.insertBefore(n, ref);
		}
		get innerText() {
			return this.textContent;
		}
		set innerText(v) {
			this.textContent = v;
		}
		get outerText() {
			return this.textContent;
		}
		insertAdjacentElement(pos, el) {
			switch (String(pos).toLowerCase()) {
				case "beforebegin":
					if (!this.parentNode) return null;
					this.parentNode.insertBefore(el, this);
					return el;
				case "afterbegin":
					return this.insertBefore(el, this.firstChild);
				case "beforeend":
					return this.appendChild(el);
				case "afterend":
					if (!this.parentNode) return null;
					this.parentNode.insertBefore(el, this.nextSibling);
					return el;
			}
			throw new g.DOMException(`Invalid position ${pos}`, "SyntaxError");
		}
		insertAdjacentHTML(pos, html) {
			touch(this);
			const frag = new DocumentFragment();
			for (const n of parseHTML(String(html ?? ""), this.namespaceURI === SVG_NS, this.localName)) frag.appendChild(n);
			this.insertAdjacentElement(pos, frag);
		}
		insertAdjacentText(pos, text) {
			this.insertAdjacentElement(pos, new Text(text));
		}
		// ------------------------------------------------ geometry
		// The box the page's layout gives the element, before any `transform`.
		_laidRect() {
			touch(this);
			if (L.css?._animOn && L.css._animAt !== D.genSum()) L.css.checkAnimReflow();
			if (!this.isConnected || this._pluginRemoved) {
				forceLayout();
				return rectObj(null);
			}
			// A plugin element inside another one or inside an app element
			// (a button in the player bar's row), or one floating over the
			// page whose size is its content's, has no box of its own yet:
			// the UI is asked where it draws it, and this read waits for that.
			// It is not the box of the element round it.
			if (unmeasured(this)) D.wantRect(this);
			forceLayout();
			const r = rectOf(this);
			if (!r) return rectObj(null);
			return rectObj(r);
		}
		getBoundingClientRect() {
			const r = this._laidRect();
			if (!movedHosts.size || (!r.width && !r.height)) return r;
			// Where the box is seen: moved with every element round it. A script
			// that lifts the player bar's rows and measures them again
			// (waveform-seekbar) lifted them farther each time, off the bar.
			let [x, y, k] = [0, 0, 1];
			for (let n = this; n && !fixedPlugin(n); n = upFlat(n)) {
				const m = movedHosts.get(n._hostKey);
				if (m) [x, y, k] = [m[0] + m[2] * x, m[1] + m[2] * y, m[2] * k];
			}
			return rectObj([x + k * r.x, y + k * r.y, k * r.width, k * r.height]);
		}
		getClientRects() {
			const r = this.getBoundingClientRect();
			return r.width || r.height ? [r] : [];
		}
		get offsetWidth() {
			return this._laidRect().width;
		}
		get offsetHeight() {
			return this._laidRect().height;
		}
		get clientWidth() {
			return this._laidRect().width;
		}
		get clientHeight() {
			return this._laidRect().height;
		}
		get offsetTop() {
			const p = this.offsetParent;
			return this._laidRect().top - (p ? p._laidRect().top : 0);
		}
		get offsetLeft() {
			const p = this.offsetParent;
			return this._laidRect().left - (p ? p._laidRect().left : 0);
		}
		get offsetParent() {
			return this.parentElement;
		}
		get clientTop() {
			return 0;
		}
		get clientLeft() {
			return 0;
		}
		get scrollWidth() {
			const r = this._laidRect();
			if (r.width === 0 && r.height === 0) return 0;
			let need = false;
			for (const c of this.childNodes) {
				if (c.nodeType === 1 && c._style?.getPropertyValue?.("display")?.trim() !== "none" && !wantRects.has(c) && unmeasured(c)) {
					D.wantRect(c);
					need = true;
				}
			}
			if (need) forceLayout();
			let maxRight = r.right;
			const walk = (n, depth) => {
				for (const c of n.childNodes) {
					if (c.nodeType !== 1 || c._pluginRemoved) continue;
					const cr = c._rect;
					if (cr && (cr[2] > 0 || cr[3] > 0)) {
						const right = cr[0] + cr[2];
						if (right > maxRight) maxRight = right;
					}
					if (c.childNodes.length === 0 || depth >= 8) continue;
					let ovx = c._style?.getPropertyValue?.("overflow-x") || c._style?.getPropertyValue?.("overflow") || "";
					if (!ovx) {
						const props = L.css?.cascaded?.(c)?.props;
						ovx = props?.get("overflow-x") || props?.get("overflow") || "";
					}
					if (!/hidden|clip|scroll|auto/.test(ovx)) walk(c, depth + 1);
				}
			};
			if (this.childNodes.length > 0) walk(this, 0);
			return Math.max(r.width, maxRight - r.left);
		}
		get scrollHeight() {
			if (this._scroll) return Math.max(this._scroll[1], this.clientHeight);
			return this.clientHeight;
		}
		get scrollTop() {
			return this._scrollTop ?? this._scroll?.[0] ?? 0;
		}
		set scrollTop(v) {
			this.scrollTo({ top: Number(v) || 0 });
		}
		get scrollLeft() {
			return 0;
		}
		set scrollLeft(_) {}
		scrollTo(a, b) {
			const top = typeof a === "object" && a !== null ? a.top : b;
			if (top === undefined || top === null || Number.isNaN(Number(top))) return;
			const max = Math.max(0, this.scrollHeight - this.clientHeight);
			const t = Math.max(0, Math.min(Number(top), max || Number(top)));
			this._scrollTop = t;
			D.requestScroll(this, t);
		}
		scroll(a, b) {
			this.scrollTo(a, b);
		}
		scrollBy(a, b) {
			const dy = typeof a === "object" && a !== null ? (a.top ?? 0) : (b ?? 0);
			this.scrollTo({ top: this.scrollTop + Number(dy) });
		}
		scrollIntoView(opts) {
			touch(this);
			D.scrollIntoView(this, opts);
		}
		scrollIntoViewIfNeeded(center) {
			this.scrollIntoView({ block: center === false ? "nearest" : "center" });
		}
		focus() {
			if (focusable(this)) moveFocus(this, false);
		}
		blur() {
			if (focused === this) moveFocus(null, false);
		}
		click() {
			const ok = clickWith(this, new g.PointerEvent("click", { bubbles: true, cancelable: true, composed: true, view: g, pointerId: -1 }));
			// A click a plugin makes on a native widget reaches the widget.
			if (this._hostKey !== undefined && (ok || !this.hasAttribute("disabled"))) D.hostClick(this._hostKey);
		}
		animate() {
			return { cancel() {}, finish() {}, play() {}, pause() {}, reverse() {}, finished: Promise.resolve(), onfinish: null, addEventListener() {}, removeEventListener() {} };
		}
		getAnimations() {
			return [];
		}
		// Chromium's rules: one root per element, only on the elements
		// that may host one, and `mode` is required. The root's tree is
		// drawn as the element's content (`D.flatKids`); a closed one is not
		// handed out by `shadowRoot`.
		attachShadow(init) {
			const fail = (msg, name) => {
				throw name ? new g.DOMException(`Failed to execute 'attachShadow' on 'Element': ${msg}`, name) : new TypeError(`Failed to execute 'attachShadow' on 'Element': ${msg}`);
			};
			const mode = init?.mode;
			if (mode === undefined) fail("Failed to read the 'mode' property from 'ShadowRootInit': Required member is undefined.");
			if (mode !== "open" && mode !== "closed") fail(`Failed to read the 'mode' property from 'ShadowRootInit': The provided value '${mode}' is not a valid enum value of type ShadowRootMode.`);
			if (this.namespaceURI !== HTML_NS || !(SHADOW_HOSTS.has(this.localName) || /^[a-z][^A-Z]*-/.test(this.localName))) fail("This element does not support attachShadow", "NotSupportedError");
			if (this._shadow) fail("Shadow root cannot be created on a host which already hosts a shadow tree.", "NotSupportedError");
			touch();
			this._shadow = new ShadowRoot(this, init);
			shadowRoots.add(this._shadow);
			if (this._hostKey === undefined) bumpInjVer(this);
			else bumpHost();
			// Its light children are drawn only through slots from now on.
			markMatchDirty(this);
			return this._shadow;
		}
		get shadowRoot() {
			return this._shadow?.mode === "open" ? this._shadow : null;
		}
		get assignedSlot() {
			const s = assignedSlotOf(this);
			return s && s.getRootNode().mode === "open" ? s : null;
		}
		requestFullscreen() {
			return D.requestFullscreen(this);
		}
		webkitRequestFullscreen() {
			return D.requestFullscreen(this);
		}
		setPointerCapture(pointerId) {
			if (!this.isConnected) throw new g.DOMException("Failed to execute 'setPointerCapture' on 'Element': InvalidStateError", "InvalidStateError");
			const id = Number(pointerId ?? 1);
			const prev = pointerCaptures.get(id);
			if (prev === this) return;
			if (prev) {
				pointerCaptures.delete(id);
				dispatch(prev, new PointerEvent("lostpointercapture", { pointerId: id, bubbles: true }));
			}
			pointerCaptures.set(id, this);
			listensChanged();
			dispatch(this, new PointerEvent("gotpointercapture", { pointerId: id, bubbles: true }));
		}
		releasePointerCapture(pointerId) {
			const id = Number(pointerId ?? 1);
			if (pointerCaptures.get(id) !== this) return;
			pointerCaptures.delete(id);
			listensChanged();
			dispatch(this, new PointerEvent("lostpointercapture", { pointerId: id, bubbles: true }));
		}
		hasPointerCapture(pointerId) {
			return pointerCaptures.get(Number(pointerId ?? 1)) === this;
		}
		select() {
			selection._ranges = [];
			selection._control = this;
		}
		setSelectionRange() {}
		setRangeText() {}
		checkVisibility(options) {
			if (!this.isConnected || this._pluginRemoved) return false;
			if (typeof g.getComputedStyle !== "function") return true;
			const checkCssVis = !!(options?.checkVisibilityCSS || options?.visibilityProperty);
			const checkOpacity = !!(options?.checkOpacity || options?.opacityProperty);
			if (checkCssVis) {
				const selfVis = g.getComputedStyle(this).visibility;
				if (selfVis === "hidden" || selfVis === "collapse") return false;
			}
			for (let cur = this; cur && cur.nodeType === 1; cur = cur.parentNode) {
				const cs = g.getComputedStyle(cur);
				if (cs.display === "none") return false;
				if (checkOpacity && parseFloat(cs.opacity) === 0) return false;
			}
			return true;
		}
		get value() {
			if (this._value !== undefined) return this._value;
			if (this._hostValue !== undefined) return this._hostValue;
			if (this.localName === "textarea") return this.textContent;
			if (this.localName === "select") return this.querySelector("option[selected]")?.value ?? this.querySelector("option")?.value ?? "";
			return this._attrs.get("value") ?? (this.localName === "option" ? this.textContent : "");
		}
		set value(v) {
			this._value = v === null || v === undefined ? "" : String(v);
			this._typed = undefined;
			// A script's value is no edit of the user's: no `change` for it.
			this._userEdit = false;
			this._changeBase = this._value;
			if (this._hostKey === undefined) bumpInjVer(this);
			else bumpHost();
			markFormState(this);
		}
		// An empty field holds no number, which is not 0.
		get valueAsNumber() {
			return this.value === "" ? NaN : Number(this.value);
		}
		set valueAsNumber(v) {
			this.value = String(v);
		}
		get checked() {
			return this._checked ?? this._attrs.has("checked");
		}
		set checked(v) {
			this._checked = !!v;
			if (this._hostKey === undefined) bumpInjVer(this);
			else bumpHost();
			markFormState(this);
		}
		get disabled() {
			return this._attrs.has("disabled");
		}
		set disabled(v) {
			this.toggleAttribute("disabled", !!v);
		}
		get readOnly() {
			return this._attrs.has("readonly");
		}
		set readOnly(v) {
			this.toggleAttribute("readonly", !!v);
		}
		get hidden() {
			return this._attrs.has("hidden");
		}
		set hidden(v) {
			this.toggleAttribute("hidden", !!v);
		}
		get tabIndex() {
			return Number(this._attrs.get("tabindex") ?? -1);
		}
		set tabIndex(v) {
			this.setAttribute("tabindex", v);
		}
		get isContentEditable() {
			return false;
		}
	}
	// Reflected string attributes.
	for (const [prop, attr] of Object.entries({ title: "title", lang: "lang", dir: "dir", name: "name", type: "type", placeholder: "placeholder", alt: "alt", rel: "rel", target: "target", htmlFor: "for", role: "role", min: "min", max: "max", step: "step", draggable: "draggable", ariaLabel: "aria-label", ariaHidden: "aria-hidden", ariaPressed: "aria-pressed", slot: "slot", width: "width", height: "height", download: "download" }))
		Object.defineProperty(Element.prototype, prop, {
			get() {
				return this.getAttribute(attr) ?? "";
			},
			set(v) {
				this.setAttribute(attr, v);
			},
			configurable: true,
		});
	Object.defineProperty(Element.prototype, "open", {
		get() {
			return this._attrs.has("open");
		},
		set(v) {
			this.toggleAttribute("open", !!v);
		},
		configurable: true,
	});
	for (const prop of ["src", "href"])
		Object.defineProperty(Element.prototype, prop, {
			get() {
				const v = this.getAttribute(prop);
				if (v === null) return "";
				if (/^[a-z][\w+.-]*:/i.test(v) || v.startsWith("#")) return v;
				try {
					return new g.URL(v, "https://desktop.tidal.com/").href;
				} catch {
					return v;
				}
			},
			set(v) {
				this.setAttribute(prop, v);
			},
			configurable: true,
		});
	class HTMLElement extends Element {}
	// The class of an SVG element as a browser gives it: an object with the
	// text in it (plugins copy an icon's with `svg.className.baseVal`).
	class SVGAnimatedString {
		#el;
		constructor(el) {
			this.#el = el;
		}
		get baseVal() {
			return this.#el.getAttribute("class") ?? "";
		}
		set baseVal(v) {
			this.#el.setAttribute("class", v);
		}
		get animVal() {
			return this.baseVal;
		}
		get [Symbol.toStringTag]() {
			return "SVGAnimatedString";
		}
	}
	g.SVGAnimatedString = SVGAnimatedString;
	class SVGElement extends Element {
		constructor(tag = "svg") {
			super(tag, SVG_NS);
		}
		get className() {
			return (this._className ??= new SVGAnimatedString(this));
		}
		get ownerSVGElement() {
			return this.closest?.("svg") ?? null;
		}
		getBBox() {
			const r = this._laidRect();
			return { x: 0, y: 0, width: r.width, height: r.height };
		}
		getScreenCTM() {
			const svg = this.localName === "svg" ? this : this.ownerSVGElement;
			const r = (svg ?? this).getBoundingClientRect();
			let sx = 1, sy = 1, ox = 0, oy = 0;
			const vb = svg?.getAttribute("viewBox");
			if (vb) {
				const parts = vb.trim().split(/[\s,]+/).map(Number);
				if (parts.length === 4 && parts[2] > 0 && parts[3] > 0 && r.width > 0 && r.height > 0) {
					sx = r.width / parts[2];
					sy = r.height / parts[3];
					ox = -parts[0] * sx;
					oy = -parts[1] * sy;
				}
			}
			const M = g.DOMMatrix;
			return M ? new M([sx, 0, 0, sy, r.left + ox, r.top + oy]) : { a: sx, b: 0, c: 0, d: sy, e: r.left + ox, f: r.top + oy };
		}
		getCTM() {
			return this.getScreenCTM();
		}
	}
	class DocumentFragment extends Node {
		get nodeType() {
			return 11;
		}
		get nodeName() {
			return "#document-fragment";
		}
		_cloneSelf() {
			return new DocumentFragment();
		}
		get children() {
			return childrenOf(this);
		}
		get childElementCount() {
			return elementsIn(this).length;
		}
		get firstElementChild() {
			return elementsIn(this)[0] ?? null;
		}
		get innerHTML() {
			return this.childNodes.map(serialize).join("");
		}
		getElementById(id) {
			return this.querySelector(`#${CSS.escape(id)}`);
		}
	}
	class ShadowRoot extends DocumentFragment {
		constructor(host, init) {
			super();
			this.host = host;
			this.mode = init?.mode === "closed" ? "closed" : "open";
			this.delegatesFocus = !!init?.delegatesFocus;
			this.slotAssignment = init?.slotAssignment === "manual" ? "manual" : "named";
			this.clonable = !!init?.clonable;
			this.serializable = !!init?.serializable;
			this._adopted = wrapAdopted(this, []);
		}
		get adoptedStyleSheets() {
			return this._adopted;
		}
		set adoptedStyleSheets(v) {
			touch();
			this._adopted = wrapAdopted(this, v);
			if (this.isConnected) cssChanged();
		}
		get styleSheets() {
			return L.css?.treeSheets?.(this) ?? [];
		}
		// The focused element as this tree sees it: inside it, or the host
		// of a shadow tree inside it that holds it.
		get activeElement() {
			const t = focused ? retarget(focused, this) : null;
			return t && t.getRootNode() === this ? t : null;
		}
		set innerHTML(v) {
			const by = touch(this);
			const nodes = parseHTML(String(v ?? ""), false, "div");
			const markTree = (node) => {
				if (by !== undefined && node._hostKey === undefined && node._by === undefined) node._by = by;
				if (!(node instanceof Element)) return 0;
				const skip = SKIP.has(node.localName) || node._sprite;
				let total = 0;
				const kids = node.localName === "template" && node.content ? node.content.childNodes : node.childNodes;
				for (const c of kids) {
					const sub = markTree(c);
					if (skip) {
						c._inInjSelf = 0;
						continue;
					}
					const selfW = c instanceof Element ? (SKIP.has(c.localName) || c._sprite || c === html || c === body || c === wimp || c._hostKey !== undefined ? 0 : 1) : c instanceof Text ? 1 : 0;
					c._inInjSelf = selfW;
					total += selfW + sub;
				}
				if (!skip && total) node._injCount = (node._injCount ?? 0) + total;
				return skip ? 0 : total;
			};
			for (const n of nodes) markTree(n);
			this.replaceChildren(...nodes);
		}
		get innerHTML() {
			return this.childNodes.map(serialize).join("");
		}
	}

	// ---------------------------------------------------------------- shadow trees
	// The elements that may host a shadow root (custom elements too).
	const SHADOW_HOSTS = new Set(["article", "aside", "blockquote", "body", "div", "footer", "h1", "h2", "h3", "h4", "h5", "h6", "header", "main", "nav", "p", "section", "span"]);
	// Every shadow root made (css.js takes the connected ones' sheets).
	const shadowRoots = new Set();
	D.shadowRoots = () => [...shadowRoots].filter((r) => r.host.isConnected);
	// The shadow root `n` is in, or null in the document (or a detached tree).
	const treeOf = (n) => {
		while (n.parentNode) n = n.parentNode;
		return n instanceof ShadowRoot ? n : null;
	};
	D.treeOf = treeOf;
	// `a` as a listener at `b` sees it: the host of each shadow tree round
	// `a` that `b` is not inside.
	const retarget = (a, b) => {
		for (;;) {
			const r = a instanceof Node ? treeOf(a) : null;
			if (!r) return a;
			let inside = false;
			for (let n = b; n; ) {
				if (n === r) {
					inside = true;
					break;
				}
				n = n.parentNode ?? (n instanceof ShadowRoot ? n.host : null);
			}
			if (inside) return a;
			a = r.host;
		}
	};
	D.retarget = retarget;
	const slotsOf = (root) => descendants(root).filter((e) => e.localName === "slot");
	// The slot a host's child goes to: its own `slot` name's first slot in
	// tree order (the unnamed one for text and unnamed elements), or with
	// manual assignment the first slot that was handed it.
	const assignedSlotOf = (n) => {
		const host = n.parentNode;
		if (!(host instanceof Element) || !host._shadow || !(n instanceof Element || n instanceof Text)) return null;
		const slots = slotsOf(host._shadow);
		if (host._shadow.slotAssignment === "manual") return slots.find((s) => s._manual?.includes(n)) ?? null;
		const name = n instanceof Element ? (n.getAttribute("slot") ?? "") : "";
		return slots.find((s) => (s.getAttribute("name") ?? "") === name) ?? null;
	};
	const assignedOf = (slot) => {
		const r = treeOf(slot);
		if (!r) return [];
		return r.host.childNodes.filter((n) => assignedSlotOf(n) === slot);
	};
	const flatAssigned = (slot) => {
		const out = [];
		const own = assignedOf(slot);
		for (const n of own.length ? own : slot.childNodes) {
			if (n instanceof Element && n.localName === "slot" && treeOf(n)) out.push(...flatAssigned(n));
			else if (own.length || n instanceof Element || n instanceof Text) out.push(n);
		}
		return out;
	};
	D.slotOf = assignedSlotOf;
	// The node `n` is drawn in and inherits from: its slot, the host of
	// the shadow tree it tops, else its parent.
	D.flatParent = (n) => {
		const p = n.parentNode;
		if (p instanceof ShadowRoot) return p.host;
		if (p instanceof Element && p._shadow) return assignedSlotOf(n);
		return p;
	};
	// What is drawn inside `n` (the flat tree): a host's shadow tree, a
	// slot's assigned nodes (its own children while none), else the children.
	D.flatKids = (n) => {
		if (n._shadow) return n._aside?.length ? [...n._shadow.childNodes, ...n._aside] : n._shadow.childNodes;
		if (n.localName === "slot" && treeOf(n)) {
			const a = assignedOf(n);
			return a.length ? a : n.childNodes;
		}
		return allKids(n);
	};
	// The app's samples of what TIDAL shows only now and then
	// (`HostNode::stand_in`) are kept beside their parent's children, in
	// `_aside`: their parent, and so the rules that reach them, are as ever,
	// and no script that walks or searches the page meets them, which TIDAL
	// does not have (`querySelector("[data-test=contextmenu]")` answered the
	// sample, and what a plugin put in it was never seen). The cascade asks
	// for both.
	const NO_KIDS = [];
	const allKids = (n) => (n._aside?.length ? [...n.childNodes, ...n._aside] : (n.childNodes ?? NO_KIDS));
	D.allKids = allKids;
	// Every element of the page, with the samples.
	D.everyElement = () => {
		const out = descendants(g.document);
		for (const el of hosts.values()) if (el._standIn) out.push(el);
		return out;
	};
	// `slotchange`, as Chromium fires it: at a slot whose assigned nodes
	// changed, once per task, bubbling inside its tree only.
	let slotsDue = false;
	const slotsMayChange = () => {
		if (slotsDue || !shadowRoots.size) return;
		slotsDue = true;
		queueMicrotask(() => {
			slotsDue = false;
			for (const r of shadowRoots)
				for (const s of slotsOf(r)) {
					const now = assignedOf(s);
					const was = s._assigned ?? [];
					s._assigned = now;
					if (now.length !== was.length || now.some((n, i) => n !== was[i])) if (s._assignedSeen || now.length) dispatch(s, new g.Event("slotchange", { bubbles: true }));
					s._assignedSeen = true;
				}
		});
	};
	D.slotsMayChange = slotsMayChange;
	const slotProto = {
		assignedNodes(opts) {
			return opts?.flatten ? flatAssigned(this).filter((n) => n instanceof Element || n instanceof Text) : assignedOf(this);
		},
		assignedElements(opts) {
			return this.assignedNodes(opts).filter((n) => n instanceof Element);
		},
		assign(...nodes) {
			this._manual = nodes;
			markStructDirty(this);
			slotsMayChange();
		},
	};

	// ---------------------------------------------------------------- element classes
	const tagClass = {};
	const elementClasses = {
		HTMLDivElement: ["div"], HTMLSpanElement: ["span"], HTMLButtonElement: ["button"], HTMLInputElement: ["input"], HTMLStyleElement: ["style"], HTMLImageElement: ["img"], HTMLAnchorElement: ["a"], HTMLVideoElement: ["video"], HTMLAudioElement: ["audio"], HTMLCanvasElement: ["canvas"], HTMLSelectElement: ["select"], HTMLTextAreaElement: ["textarea"], HTMLLIElement: ["li"], HTMLUListElement: ["ul"], HTMLOListElement: ["ol"], HTMLParagraphElement: ["p"], HTMLLinkElement: ["link"], HTMLScriptElement: ["script"], HTMLIFrameElement: ["iframe"], HTMLHeadingElement: ["h1", "h2", "h3", "h4", "h5", "h6"], HTMLTableElement: ["table"], HTMLTableRowElement: ["tr"], HTMLTableCellElement: ["td", "th"], HTMLLabelElement: ["label"], HTMLFormElement: ["form"], HTMLOptionElement: ["option"], HTMLPreElement: ["pre"], HTMLBRElement: ["br"], HTMLHRElement: ["hr"], HTMLSourceElement: ["source"], HTMLMetaElement: ["meta"], 		HTMLTemplateElement: ["template"], HTMLDialogElement: ["dialog"], HTMLDetailsElement: ["details"], HTMLProgressElement: ["progress"], HTMLSlotElement: ["slot"], HTMLBodyElement: ["body"], HTMLHeadElement: ["head"], HTMLHtmlElement: ["html"], HTMLUnknownElement: [], HTMLMediaElement: [],
	};
	for (const [n, tags] of Object.entries(elementClasses)) {
		g[n] = n === "HTMLVideoElement" || n === "HTMLAudioElement" ? class extends (g.HTMLMediaElement ?? HTMLElement) {} : class extends HTMLElement {};
		Object.defineProperty(g[n], "name", { value: n });
		for (const t of tags) tagClass[t] = n;
	}
	g.HTMLVideoElement = class HTMLVideoElement extends g.HTMLMediaElement {};
	g.HTMLAudioElement = class HTMLAudioElement extends g.HTMLMediaElement {};
	tagClass.video = "HTMLVideoElement";
	tagClass.audio = "HTMLAudioElement";
	g.SVGSVGElement = class SVGSVGElement extends SVGElement {};
	g.SVGPathElement = class SVGPathElement extends SVGElement {};
	g.SVGGraphicsElement = SVGElement;
	for (const [k, f] of Object.entries(slotProto)) Object.defineProperty(g.HTMLSlotElement.prototype, k, { value: f, writable: true, configurable: true });
	Object.defineProperty(Text.prototype, "assignedSlot", Object.getOwnPropertyDescriptor(Element.prototype, "assignedSlot"));
	const createEl = (tag, ns) => {
		tag = String(tag);
		if (ns === SVG_NS || (ns === undefined && tag === "svg")) {
			const C = tag === "svg" ? g.SVGSVGElement : tag === "path" ? g.SVGPathElement : SVGElement;
			return new C(tag);
		}
		const C = g[tagClass[tag.toLowerCase()]] ?? HTMLElement;
		const el = new C(tag, HTML_NS);
		if (tag.toLowerCase() === "template") el.content = new DocumentFragment();
		return el;
	};
	D.createEl = createEl;
	Object.assign(g.HTMLMediaElement.prototype, { play: () => Promise.resolve(), pause() {}, load() {}, canPlayType: () => "" });
	for (const [k, first] of Object.entries({ paused: true, currentTime: 0, duration: NaN, volume: 1, muted: false, readyState: 0, playbackRate: 1, ended: false }))
		Object.defineProperty(g.HTMLMediaElement.prototype, k, {
			get() {
				return this._media?.[k] ?? first;
			},
			set: ["paused", "duration", "readyState", "ended"].includes(k)
				? undefined
				: function (v) {
						(this._media ??= {})[k] = typeof first === "boolean" ? !!v : Number(v);
					},
			enumerable: true,
			configurable: true,
		});
	for (const C of [g.HTMLImageElement, g.HTMLMediaElement, g.HTMLScriptElement, g.HTMLIFrameElement, g.HTMLSourceElement]) Object.defineProperty(C.prototype, "src", Object.getOwnPropertyDescriptor(Element.prototype, "src"));
	for (const C of [g.HTMLAnchorElement, g.HTMLLinkElement]) Object.defineProperty(C.prototype, "href", Object.getOwnPropertyDescriptor(Element.prototype, "href"));
	Object.assign(g.HTMLImageElement.prototype, { complete: true, naturalWidth: 0, naturalHeight: 0, decode: () => Promise.resolve(), loading: "eager" });
	// An image's and a source's `srcset` and `sizes` reflect their attributes,
	// as in a browser: a script that clears them (uwu-ifier, on every picture
	// it replaces) changes the attribute, which observers and the page see.
	for (const C of [g.HTMLImageElement, g.HTMLSourceElement])
		for (const prop of ["srcset", "sizes"])
			Object.defineProperty(C.prototype, prop, {
				get() {
					return this.getAttribute(prop) ?? "";
				},
				set(v) {
					this.setAttribute(prop, v);
				},
				configurable: true,
			});
	g.Audio = class Audio extends g.HTMLAudioElement {
		constructor(src) {
			super("audio");
			if (src) this.setAttribute("src", src);
		}
	};
	g.Image = class Image extends g.HTMLImageElement {
		constructor(w, h) {
			super("img");
			if (w !== undefined) this.setAttribute("width", w);
			if (h !== undefined) this.setAttribute("height", h);
		}
	};
	g.Option = class Option extends g.HTMLOptionElement {
		constructor(text = "", value = undefined, defaultSelected = false, selected = false) {
			super("option");
			if (text !== "") this.append(String(text));
			if (value !== undefined) this.setAttribute("value", value);
			if (defaultSelected) this.setAttribute("selected", "");
			if (selected) this.selected = true;
		}
	};
	Object.defineProperty(g.HTMLStyleElement.prototype, "sheet", {
		get() {
			return L.css?.sheetOf(this) ?? null;
		},
		configurable: true,
	});

	// ---------------------------------------------------------------- HTML parsing / serialising
	// The character names of HTML 4 (and three of HTML 5's): the ones from
	// U+00A0 to U+00FF in order, then the others.
	const ENT = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
	"nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml".split(" ").forEach((k, i) => (ENT[k] = String.fromCharCode(160 + i)));
	for (const x of "OElig:Œ oelig:œ Scaron:Š scaron:š Yuml:Ÿ fnof:ƒ circ:ˆ tilde:˜ Alpha:Α Beta:Β Gamma:Γ Delta:Δ Epsilon:Ε Zeta:Ζ Eta:Η Theta:Θ Iota:Ι Kappa:Κ Lambda:Λ Mu:Μ Nu:Ν Xi:Ξ Omicron:Ο Pi:Π Rho:Ρ Sigma:Σ Tau:Τ Upsilon:Υ Phi:Φ Chi:Χ Psi:Ψ Omega:Ω alpha:α beta:β gamma:γ delta:δ epsilon:ε zeta:ζ eta:η theta:θ iota:ι kappa:κ lambda:λ mu:μ nu:ν xi:ξ omicron:ο pi:π rho:ρ sigmaf:ς sigma:σ tau:τ upsilon:υ phi:φ chi:χ psi:ψ omega:ω thetasym:ϑ upsih:ϒ piv:ϖ ensp:\u2002 emsp:\u2003 thinsp:\u2009 zwnj:\u200c zwj:\u200d lrm:\u200e rlm:\u200f ndash:\u2013 mdash:\u2014 lsquo:‘ rsquo:’ sbquo:‚ ldquo:“ rdquo:” bdquo:„ dagger:† Dagger:‡ bull:• hellip:… permil:‰ prime:′ Prime:″ lsaquo:‹ rsaquo:› oline:‾ frasl:⁄ euro:€ image:ℑ weierp:℘ real:ℜ trade:™ alefsym:ℵ larr:← uarr:↑ rarr:→ darr:↓ harr:↔ crarr:↵ lArr:⇐ uArr:⇑ rArr:⇒ dArr:⇓ hArr:⇔ forall:∀ part:∂ exist:∃ empty:∅ nabla:∇ isin:∈ notin:∉ ni:∋ prod:∏ sum:∑ minus:− lowast:∗ radic:√ prop:∝ infin:∞ ang:∠ and:∧ or:∨ cap:∩ cup:∪ int:∫ there4:∴ sim:∼ cong:≅ asymp:≈ ne:≠ equiv:≡ le:≤ ge:≥ sub:⊂ sup:⊃ nsub:⊄ sube:⊆ supe:⊇ oplus:⊕ otimes:⊗ perp:⊥ sdot:⋅ lceil:⌈ rceil:⌉ lfloor:⌊ rfloor:⌋ lang:⟨ rang:⟩ loz:◊ spades:♠ clubs:♣ hearts:♥ diams:♦ check:✓ star:☆ starf:★".split(" ")) ENT[x.slice(0, -2)] = x.at(-1);
	const WIN_1252 = "€,,‚,ƒ,„,…,†,‡,ˆ,‰,Š,‹,Œ,,Ž,,,‘,’,“,”,•,\u2013,\u2014,˜,™,š,›,œ,,ž,Ÿ".split(",");
	const decode = (s) =>
		s.replace(/&(#x[0-9a-f]+|#\d+|[a-z][a-z0-9]*);/gi, (m, e) => {
			if (e[0] === "#") {
				const n = e[1] === "x" || e[1] === "X" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
				if (!Number.isFinite(n)) return m;
				// No character has the number: a browser shows U+FFFD there. The
				// ones from 128 to 159 are Windows' (`&#146;`, a curly quote).
				if (n === 0 || n > 0x10ffff || (n >= 0xd800 && n <= 0xdfff)) return "\ufffd";
				return (n >= 128 && n <= 159 && WIN_1252[n - 128]) || String.fromCodePoint(n);
			}
			return ENT[e] ?? ENT[e.toLowerCase()] ?? m;
		});
	const escText = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/ /g, "&nbsp;");
	const escAttr = (s) => s.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/ /g, "&nbsp;");
	const RAW = new Set(["style", "script", "textarea", "title"]);
	// End tags HTML leaves out: what an opening tag closes first (the
	// nearest of `names` that no element of `within` comes before).
	const words = (s) => new Set(s.split(" "));
	const HOLDS_P = words("applet button caption html marquee object table td template th");
	const HOLDS_LI = words("article aside blockquote body button dd details dl dt fieldset figure footer form header main menu nav ol section select summary table tbody td template tfoot th thead tr ul");
	const HOLDS_DD = words("article aside blockquote body button details dl fieldset figure footer form header li main menu nav ol section select summary table tbody td template tfoot th thead tr ul");
	const CLOSES = new Map([
		..."address article aside blockquote center details dialog dir div dl fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 header hgroup hr main menu nav ol p pre search section summary table ul".split(" ").map((t) => [t, [words("p"), HOLDS_P]]),
		["li", [words("li"), HOLDS_LI]],
		["dt", [words("dt dd"), HOLDS_DD]],
		["dd", [words("dt dd"), HOLDS_DD]],
		["option", [words("option"), words("select optgroup datalist template")]],
		["optgroup", [words("option optgroup"), words("select template")]],
		["td", [words("td th"), words("tr table template")]],
		["th", [words("td th"), words("tr table template")]],
		["tr", [words("tr caption colgroup"), words("table tbody thead tfoot template")]],
		...["tbody", "thead", "tfoot"].map((t) => [t, [words("tbody thead tfoot caption colgroup"), words("table template")]]),
		["button", [words("button"), words("table td th template")]],
		["a", [words("a"), HOLDS_P]],
	]);
	// The table parts HTML adds round a row or a cell.
	const WRAPS = { tr: { table: ["tbody"] }, td: { table: ["tbody", "tr"], tbody: ["tr"], thead: ["tr"], tfoot: ["tr"] } };
	WRAPS.th = WRAPS.td;
	// A forgiving HTML(+SVG) parser: tags, attributes, text, comments, raw-text
	// elements, void elements, implied end tags; unclosed tags close at their
	// parent's end.
	const parseHTML = (html, inSvg, context) => {
		const root = new DocumentFragment();
		const stack = [{ el: root, svg: !!inSvg }];
		const top = () => stack[stack.length - 1];
		let i = 0;
		const n = html.length;
		const addText = (t) => {
			if (!t) return;
			const parent = top().el;
			const last = parent.childNodes.at(-1);
			if (last instanceof Text) last._data += decode(t);
			else {
				const tn = new Text(decode(t));
				parent.childNodes.push(tn);
				tn.parentNode = parent;
			}
		};
		if (RAW.has(context)) {
			addText(html);
			return [...root.childNodes].map((c) => ((c.parentNode = null), c));
		}
		while (i < n) {
			const lt = html.indexOf("<", i);
			if (lt < 0) {
				addText(html.slice(i));
				break;
			}
			if (lt > i) addText(html.slice(i, lt));
			i = lt;
			if (html.startsWith("<!--", i)) {
				const end = html.indexOf("-->", i + 4);
				const body = html.slice(i + 4, end < 0 ? n : end);
				const c = new Comment(body);
				top().el.childNodes.push(c);
				c.parentNode = top().el;
				i = end < 0 ? n : end + 3;
				continue;
			}
			if (html.startsWith("<![CDATA[", i)) {
				const end = html.indexOf("]]>", i + 9);
				const body = html.slice(i + 9, end < 0 ? n : end);
				if (body) {
					const parent = top().el;
					const tn = new Text(body);
					parent.childNodes.push(tn);
					tn.parentNode = parent;
				}
				i = end < 0 ? n : end + 3;
				continue;
			}
			if (html[i + 1] === "!" || html[i + 1] === "?") {
				const end = html.indexOf(">", i);
				i = end < 0 ? n : end + 1;
				continue;
			}
			if (html[i + 1] === "/") {
				const end = html.indexOf(">", i);
				const name = html.slice(i + 2, end < 0 ? n : end).trim().toLowerCase();
				i = end < 0 ? n : end + 1;
				for (let k = stack.length - 1; k > 0; k--)
					if ((stack[k].name ?? stack[k].el.localName.toLowerCase()) === name) {
						stack.length = k;
						break;
					}
				continue;
			}
			const m = /^<([A-Za-z][\w:-]*)/.exec(html.slice(i, i + 64));
			if (!m) {
				addText("<");
				i++;
				continue;
			}
			i += m[0].length;
			const rawName = m[1];
			const svg = top().svg || rawName.toLowerCase() === "svg";
			if (!svg) {
				const name = rawName.toLowerCase();
				const closes = CLOSES.get(name);
				const nameAt = (k) => stack[k].name ?? stack[k].el.localName;
				if (closes !== undefined)
					for (let k = stack.length - 1; k > 0 && !closes[1].has(nameAt(k)); k--)
						if (closes[0].has(nameAt(k))) {
							stack.length = k;
							break;
						}
				const wraps = WRAPS[name]?.[stack.length > 1 ? nameAt(stack.length - 1) : context];
				if (wraps !== undefined)
					for (const w of wraps) {
						const el = createEl(w);
						top().el.childNodes.push(el);
						el.parentNode = top().el;
						stack.push({ el, svg: false });
					}
			}
			const el = svg ? createEl(rawName, SVG_NS) : createEl(rawName.toLowerCase());
			// attributes
			let selfClose = false;
			for (;;) {
				while (i < n && /\s/.test(html[i])) i++;
				if (i >= n) break;
				if (html[i] === ">") {
					i++;
					break;
				}
				if (html[i] === "/" && html[i + 1] === ">") {
					selfClose = true;
					i += 2;
					break;
				}
				const am = /^[^\s"'>\/=]+/.exec(html.slice(i, i + 256));
				if (!am) {
					i++;
					continue;
				}
				i += am[0].length;
				let val = "";
				while (i < n && /\s/.test(html[i])) i++;
				if (html[i] === "=") {
					i++;
					while (i < n && /\s/.test(html[i])) i++;
					const q = html[i];
					if (q === '"' || q === "'") {
						const end = html.indexOf(q, i + 1);
						val = html.slice(i + 1, end < 0 ? n : end);
						i = end < 0 ? n : end + 1;
					} else {
						const vm = /^[^\s>]*/.exec(html.slice(i));
						val = vm[0];
						i += val.length;
					}
				}
				const an = svg ? am[0] : am[0].toLowerCase();
				el._attrs.set(an, decode(val));
				if (svg && an !== an.toLowerCase()) el._hasUpperAttr = true;
			}
			if (el._attrs.has("style")) (el._style = new CSSStyleDeclaration(el))._setSilently(el._attrs.get("style"));
			if (el._attrs.has("src")) el._load?.();
			const parent = top().el;
			parent.childNodes.push(el);
			el.parentNode = parent;
			const lname = el.localName.toLowerCase();
			if (selfClose || (!svg && VOID.has(lname))) continue;
			if (!svg && RAW.has(lname)) {
				const re = new RegExp(`</${lname}\\s*>`, "i");
				const rest = html.slice(i);
				const em = re.exec(rest);
				const body = em ? rest.slice(0, em.index) : rest;
				if (body) {
					const tn = new Text(lname === "textarea" || lname === "title" ? decode(body) : body);
					el.childNodes.push(tn);
					tn.parentNode = el;
				}
				i += em ? em.index + em[0].length : rest.length;
				continue;
			}
			if (lname === "template") {
				// Its markup goes into its content, a fragment with no tag of
				// its own: the closing tag finds it by this name.
				stack.push({ el: el.content ?? el, svg, name: lname });
				continue;
			}
			stack.push({ el, svg });
		}
		const out = [...root.childNodes];
		for (const c of out) c.parentNode = null;
		return out;
	};
	D.parseHTML = parseHTML;
	const serialize = (node) => {
		if (node instanceof Text) return /^(style|script)$/.test(node.parentNode?.localName) ? node._data : escText(node._data);
		if (node instanceof Comment) return `<!--${node._data}-->`;
		if (node instanceof DocumentFragment) return node.childNodes.map(serialize).join("");
		if (!(node instanceof Element)) return "";
		const tag = node.localName;
		let s = `<${tag}`;
		for (const k of node._attrs.keys()) s += ` ${k}="${escAttr(node.getAttribute(k) ?? "")}"`;
		if (node._style?.length && !node._attrs.has("style")) s += ` style="${escAttr(node._style.cssText)}"`;
		if (node.namespaceURI === HTML_NS && VOID.has(tag)) return `${s}>`;
		const inner = (tag === "template" && node.content ? node.content.childNodes : node.childNodes).map(serialize).join("");
		return `${s}>${inner}</${tag}>`;
	};
	D.serialize = serialize;

	// ---------------------------------------------------------------- selectors
	// A real selector parser: compound selectors with tag, #id, .class,
	// [attr op value i], pseudo-classes (:not/:is/:where/:has/:nth-*/...),
	// pseudo-elements, and the four combinators. Dynamic states (:hover,
	// :focus, ...) and pseudo-elements never match.
	const unesc = (s) => (s.includes("\\") ? s.replace(/\\([0-9a-fA-F]{1,6}\s?|[\s\S])/g, (_, e) => (/^[0-9a-fA-F]/.test(e) ? String.fromCodePoint(parseInt(e, 16)) : e)) : s);
	const IDENT_Y = /(?:--|-?(?:[_a-zA-Z\u00a0-\uffff]|\\[0-9a-fA-F]{1,6}\s?|\\[\s\S]))(?:[\w\-\u00a0-\uffff]|\\[0-9a-fA-F]{1,6}\s?|\\[\s\S])*/y;
	const ATTR_OP_Y = /([~|^$*]?=)/y;
	const ATTR_FLAG_Y = /([iIsS])(?![\w-])/y;
	class SelErr extends Error {}
	const splitSelList = (src) => {
		const out = [];
		let depth = 0,
			sq = 0,
			q = null,
			st = 0;
		for (let i = 0; i < src.length; i++) {
			const ch = src[i];
			if (q) {
				if (ch === "\\") i++;
				else if (ch === q) q = null;
			} else if (ch === '"' || ch === "'") q = ch;
			else if (ch === "\\") i++;
			else if (ch === "(") depth++;
			else if (ch === ")") depth = Math.max(0, depth - 1);
			else if (ch === "[") sq++;
			else if (ch === "]") sq = Math.max(0, sq - 1);
			else if (ch === "," && depth === 0 && sq === 0) {
				out.push(src.slice(st, i));
				st = i + 1;
			}
		}
		out.push(src.slice(st));
		return out;
	};
	const parseSelectors = (src, relative, parentSel = null) => {
		const s = String(src);
		let i = 0;
		const ws = () => {
			while (i < s.length && /\s/.test(s[i])) i++;
		};
		const ident = () => {
			IDENT_Y.lastIndex = i;
			const m = IDENT_Y.exec(s);
			if (!m) throw new SelErr(`bad identifier at ${i} in ${s}`);
			i = IDENT_Y.lastIndex;
			return unesc(m[0]);
		};
		const balanced = () => {
			// after "(": return text until matching ")"
			let depth = 1,
				q = null;
			const st = i;
			for (; i < s.length; i++) {
				const ch = s[i];
				if (q) {
					if (ch === "\\") i++;
					else if (ch === q) q = null;
				} else if (ch === '"' || ch === "'") q = ch;
				else if (ch === "(") depth++;
				else if (ch === ")" && --depth === 0) break;
			}
			const body = s.slice(st, i);
			i++;
			return body;
		};
		const parseForgiving = (txt) => {
			const out = [];
			for (const part of splitSelList(String(txt ?? ""))) {
				const t = part.trim();
				if (!t) continue;
				try {
					const parsed = parseSelectors(t, false, parentSel);
					if (parsed.length === 1) out.push(parsed[0]);
				} catch (err) {
					if (!(err instanceof SelErr)) throw err;
				}
			}
			return out;
		};
		const parseNth = (txt) => {
			let t = txt.trim();
			let of = null;
			const om = /\s+of\s+/i.exec(t);
			if (om) {
				of = parseSelectors(t.slice(om.index + om[0].length), false, parentSel);
				t = t.slice(0, om.index).trim();
			}
			t = t.toLowerCase().replace(/\s+/g, "");
			if (t === "odd") return { a: 2, b: 1, of };
			if (t === "even") return { a: 2, b: 0, of };
			const m = /^([+-]?\d*)?n([+-]\d+)?$/.exec(t);
			if (m) {
				const a = m[1] === undefined || m[1] === "" || m[1] === "+" ? 1 : m[1] === "-" ? -1 : Number(m[1]);
				return { a, b: Number(m[2] ?? 0), of };
			}
			if (/^[+-]?\d+$/.test(t)) return { a: 0, b: Number(t), of };
			throw new SelErr(`bad nth ${txt}`);
		};
		const compound = () => {
			const c = { tag: null, ids: [], classes: [], attrs: [], pseudos: [], pe: false, scope: false, nest: false };
			let any = false;
			for (;;) {
				const ch = s[i];
				if (ch === "*") {
					i++;
					any = true;
					if (s[i] === "|") i++;
				} else if (ch === "#") {
					i++;
					c.ids.push(ident());
					any = true;
				} else if (ch === ".") {
					i++;
					c.classes.push(ident());
					any = true;
				} else if (ch === "[") {
					i++;
					ws();
					let name = ident();
					if (s[i] === "|" && s[i + 1] !== "=") {
						i++;
						name = ident();
					}
					ws();
					let op = null,
						val = "",
						flag = "";
					ATTR_OP_Y.lastIndex = i;
					const om = ATTR_OP_Y.exec(s);
					if (om) {
						op = om[1];
						i = ATTR_OP_Y.lastIndex;
						ws();
						const q = s[i];
						if (q === '"' || q === "'") {
							let j = i + 1,
								out = "";
							for (; j < s.length && s[j] !== q; j++) {
								if (s[j] === "\\") {
									out += s[j] + (s[j + 1] ?? "");
									j++;
								} else out += s[j];
							}
							val = unesc(out);
							i = j + 1;
						} else val = ident();
						ws();
						ATTR_FLAG_Y.lastIndex = i;
						const fm = ATTR_FLAG_Y.exec(s);
						if (fm) {
							flag = fm[1].toLowerCase();
							i = ATTR_FLAG_Y.lastIndex;
							ws();
						}
					}
					if (s[i] !== "]") throw new SelErr(`bad attribute selector in ${s}`);
					i++;
					c.attrs.push({ name: name.toLowerCase(), op, val, ci: flag === "i" });
					any = true;
				} else if (ch === ":") {
					i++;
					let pe = false;
					if (s[i] === ":") {
						i++;
						pe = true;
					}
					const name = ident().toLowerCase();
					let arg = null;
					if (s[i] === "(") {
						i++;
						arg = balanced();
					}
					if (pe || ["before", "after", "first-line", "first-letter", "selection", "placeholder", "marker", "backdrop"].includes(name) || name.startsWith("-webkit-") || name.startsWith("-moz-")) {
						if (name === "-webkit-any" && !pe) c.pseudos.push({ name: "is", list: parseForgiving(arg ?? "") });
						else {
							c.pe = true;
							// ::before / ::after: the stylesheet index keeps
							// these for the anchors' box layers.
							if (name === "before" || name === "after" || name === "selection") c.peName = name;
							// A range input's track and thumb, as Chromium and
							// Firefox name them (HorizontalVolumeSlider's bar).
							else if (name === "-webkit-slider-runnable-track" || name === "-moz-range-track") c.peName = "track";
							else if (name === "-webkit-slider-thumb" || name === "-moz-range-thumb") c.peName = "thumb";
							else if (name === "-webkit-scrollbar") c.peName = "scrollbar";
							else if (name === "-webkit-scrollbar-track") c.peName = "scrollbar-track";
							else if (name === "-webkit-scrollbar-thumb") c.peName = "scrollbar-thumb";
							// A shadow tree's sheet styling the nodes its slots
							// show, and an outer sheet styling the elements a
							// shadow tree names as its parts.
							else if (name === "slotted") {
								c.peName = "slotted";
								c.slotted = parseSelectors(arg ?? "", false, parentSel);
								if (c.slotted.some((x) => x.steps.length !== 1)) throw new SelErr(`::slotted takes a compound in ${s}`);
							} else if (name === "part") {
								c.peName = "part";
								c.parts = String(arg ?? "").trim().split(/\s+/).filter(Boolean);
								if (!c.parts.length) throw new SelErr(`::part needs a name in ${s}`);
							}
						}
					} else if (name === "not" || name === "is" || name === "where" || name === "matches" || name === "any")
						c.pseudos.push({ name: name === "not" ? "not" : name === "where" ? "where" : "is", list: name === "not" ? parseSelectors(arg ?? "", false, parentSel) : parseForgiving(arg ?? "") });
					// `key`: the argument as written; the same one gives the same answer.
					else if (name === "has") c.pseudos.push({ name, list: parseSelectors(arg ?? "", true, parentSel), key: `:has(${arg ?? ""})` });
					else if (name.startsWith("nth-")) c.pseudos.push({ name, nth: parseNth(arg ?? "") });
					else if (name === "scope") c.scope = true;
					// `:host(...)` and `:host-context(...)` take a compound.
					else if ((name === "host" || name === "host-context") && arg !== null) c.pseudos.push({ name, arg, list: parseSelectors(arg, false, parentSel) });
					else c.pseudos.push({ name, arg });
					any = true;
				} else if (ch === "&") {
					i++;
					if (parentSel) c.pseudos.push({ name: "is", list: parentSel });
					else c.nest = true;
					any = true;
				} else if (/[\w\-\\ -￿]/.test(ch ?? "")) {
					if (any) throw new SelErr(`unexpected ${ch} in ${s}`);
					c.tag = ident();
					if (s[i] === "|") {
						i++;
						c.tag = s[i] === "*" ? (i++, null) : ident();
					}
					any = true;
				} else break;
			}
			if (!any) throw new SelErr(`empty compound in ${s}`);
			if (c.peName === "scrollbar-thumb" && c.pseudos.some((p) => p.name === "hover")) {
				c.peName = "scrollbar-thumb-hover";
				c.pseudos = c.pseudos.filter((p) => p.name !== "hover");
			}
			return c;
		};
		const complex = () => {
			const steps = [];
			ws();
			let comb = null;
			if (/[>+~]/.test(s[i] ?? "")) {
				if (!relative) throw new SelErr(`leading combinator in ${s}`);
				steps.push({ comb: null, c: { tag: null, ids: [], classes: [], attrs: [], pseudos: [], pe: false, scope: true } });
				comb = s[i++];
				ws();
			} else if (relative) {
				steps.push({ comb: null, c: { tag: null, ids: [], classes: [], attrs: [], pseudos: [], pe: false, scope: true } });
				comb = " ";
			}
			for (;;) {
				steps.push({ comb, c: compound() });
				const st = i;
				ws();
				const ch = s[i];
				if (ch === undefined || ch === "," || ch === ")") break;
				if (/[>+~]/.test(ch)) {
					comb = ch;
					i++;
					ws();
				} else if (i > st) comb = " ";
				else throw new SelErr(`unexpected ${ch} in ${s}`);
			}
			return steps;
		};
		const list = [];
		for (;;) {
			const steps = complex();
			list.push({ steps, spec: specOf(steps) });
			ws();
			if (i >= s.length) break;
			if (s[i] === ",") {
				i++;
				continue;
			}
			throw new SelErr(`unexpected ${s[i]} in ${s}`);
		}
		return list;
	};
	const specOf = (steps) => {
		let a = 0,
			b = 0,
			c = 0;
		for (const { c: k } of steps) {
			a += k.ids.length;
			b += k.classes.length + k.attrs.length;
			if (k.tag && k.tag !== "*") c++;
			if (k.pe) c++;
			if (k.slotted) {
				const m = k.slotted.reduce((best, x) => (cmpSpec(x.spec, best) > 0 ? x.spec : best), [0, 0, 0]);
				a += m[0];
				b += m[1];
				c += m[2];
			}
			for (const p of k.pseudos) {
				if (p.name === "where") continue;
				if (p.list) {
					// `:host(...)` is a pseudo-class and its argument.
					if (p.name === "host" || p.name === "host-context") b++;
					const m = p.list.reduce((best, x) => (cmpSpec(x.spec, best) > 0 ? x.spec : best), [0, 0, 0]);
					a += m[0];
					b += m[1];
					c += m[2];
				} else {
					b++;
					if (p.nth?.of) {
						const m = p.nth.of.reduce((best, x) => (cmpSpec(x.spec, best) > 0 ? x.spec : best), [0, 0, 0]);
						a += m[0];
						b += m[1];
						c += m[2];
					}
				}
			}
		}
		return [a, b, c];
	};
	const cmpSpec = (x, y) => x[0] - y[0] || x[1] - y[1] || x[2] - y[2];
	// TIDAL's CSS-module classes are `_name_<hash>`, and the hash changes
	// with TIDAL builds and between modules of one name; the anchors carry
	// hashes of their own (TIDAL's exact one only where themes pin one
	// module to one hash). A theme naming a module by a full hashed class
	// (`._dataContainer_5bb6028`, `[class*="_wrapper_512d5f4"]`) matches
	// that module's anchor whatever the hash, unless the name is too
	// generic to say which module it is, the anchor carries TIDAL's exact
	// current-build hash on an exact `[class="..."]` selector (then that
	// exact class must match), or the hash is of an older build.
	const MODULE_RE = /^_([A-Za-z][A-Za-z0-9]*)_[0-9a-f]{7}$/;
	const GENERIC_MODULES = new Set(["container", "wrapper", "header", "title", "button", "icon", "link", "item", "items", "text", "content", "inner", "root", "list", "row", "image", "label", "cell", "column", "section", "body", "footer", "grid", "info", "name", "subtitle", "description", "actions", "active", "selected", "visible", "hidden", "small", "large", "primary", "secondary", "default", "base", "outer", "main", "img", "overlay", "background", "gradient"]);
	const literalModules = new Set(g.__lunaModuleLiterals ?? []);
	// Single classes kept exact where their module's other anchors are not
	// (an album's and a playlist's header container, TIDAL's hash).
	const literalClasses = new Set(g.__lunaClassLiterals ?? []);
	// TIDAL's own module classes (`tidalClasses` in tidal_cascade.js, which
	// loads after this file): those of the build the anchor tree follows, and
	// those of older builds it no longer has, as `name:hash,hash;...`. A
	// theme's class of an older build names a module TIDAL renamed since:
	// it matches nothing in TIDAL, so it stays exact here (no anchor carries
	// it). A class of the current build names one module: it matches an
	// element carrying that very class, or a stand-in of its module (an
	// anchor whose hash is not TIDAL's), not another module of the same name
	// (`._detailContainer_32ed9f5` is not an album's `_detailContainer_
	// 5b36b6c`). A hash in neither list (a TIDAL build newer than this table)
	// keeps the lenient match.
	let tidalTable;
	const tidalClasses = () => {
		if (tidalTable !== undefined) return tidalTable;
		const src = L.tidalClasses;
		if (!src) return null;
		const parse = (s) => {
			const out = new Map();
			for (const part of String(s ?? "").split(";")) {
				const i = part.indexOf(":");
				if (i > 0) out.set(part.slice(0, i), new Set(part.slice(i + 1).split(",")));
			}
			return out;
		};
		return (tidalTable = { now: parse(src.now), old: parse(src.old) });
	};
	// "now", "old" or null for a module class `_name_hash` of TIDAL's.
	const tidalBuildOf = (name, hash) => {
		const t = tidalClasses();
		if (!t) return null;
		return t.now.get(name)?.has(hash) ? "now" : t.old.get(name)?.has(hash) ? "old" : null;
	};
	const canonCache = new Map();
	const canonClass = (t) => {
		let c = canonCache.get(t);
		if (c === undefined) {
			const m = MODULE_RE.exec(t);
			c = m && !GENERIC_MODULES.has(m[1]) && !literalModules.has(m[1]) && !literalClasses.has(t) && tidalBuildOf(m[1], t.slice(-7)) !== "old" ? `_${m[1]}_*` : t;
			if (canonCache.size < 8192 && tidalTable !== undefined) canonCache.set(t, c);
		}
		return c;
	};
	// The current-build classes among `classes` that canonClass widened, as
	// [class, module name]: each must be on the element itself unless the
	// element only has a stand-in of that module.
	const exactOf = (classes) => {
		let out = null;
		for (const t of classes) {
			const m = MODULE_RE.exec(t);
			if (m && canonClass(t) !== t && tidalBuildOf(m[1], t.slice(-7)) === "now") (out ??= []).push([t, m[1]]);
		}
		return out ?? NO_EXACT;
	};
	const NO_EXACT = [];
	const exactHolds = (e, exact) => {
		if (!exact.length) return true;
		const cc = elClasses(e);
		if (!cc.raw) {
			cc.raw = new Set(elClassList(e));
			// Modules the element has a stand-in of: a class whose hash is
			// not one of TIDAL's current build.
			cc.stand = new Set();
			for (const k of cc.raw) {
				const m = MODULE_RE.exec(k);
				if (m && tidalBuildOf(m[1], k.slice(-7)) !== "now") cc.stand.add(m[1]);
			}
		}
		for (const [t, name] of exact) if (!cc.raw.has(t) && !cc.stand.has(name)) return false;
		return true;
	};
	const canonClasses = (v) =>
		String(v)
			.split(/\s+/)
			.filter(Boolean)
			.map(canonClass)
			.join(" ");
	const elClassList = (e) => {
		let l = e._clsList;
		if (l) return l;
		const src = e._attrs?.get("class") ?? "";
		return (e._clsList = src ? src.split(/\s+/).filter((c, i, all) => c !== "" && all.indexOf(c) === i) : NO_EXACT);
	};
	// An element's canonical classes, kept until its class attribute changes.
	const elClasses = (e) => {
		const src = e.getAttribute("class") ?? "";
		let cc = e._canon;
		if (!cc || cc.src !== src) {
			const list = elClassList(e);
			const set = new Set();
			for (let i = 0; i < list.length; i++) set.add(canonClass(list[i]));
			cc = e._canon = { src, set, str: null };
		}
		return cc;
	};
	const elClassStr = (e) => {
		const cc = elClasses(e);
		if (cc.str === null) {
			const list = elClassList(e);
			if (!list.length) cc.str = "";
			else if (list.length === 1) cc.str = canonClass(list[0]);
			else {
				let s = canonClass(list[0]);
				for (let i = 1; i < list.length; i++) s += " " + canonClass(list[i]);
				cc.str = s;
			}
		}
		return cc.str;
	};
	D.canonClass = canonClass;
	D.elClassList = elClassList;
	D.elClassSet = (el) => elClasses(el).set;
	// A class every element an attribute selector on `class` matches
	// carries: `[class="_wrapper_512d5f4 x"]` only matches elements of class
	// `_wrapper_512d5f4`. `=`, `~=` and a `^=` whose value holds a whole
	// first class; a case-insensitive one, `*=` and the others have none.
	const classToken = (attrs) => {
		for (const a of attrs) {
			if (a.name !== "class" || a.ci || typeof a.val !== "string") continue;
			const v = a.val;
			if (a.op === "=" || (a.op === "^=" && /\S\s/.test(v))) {
				const t = v.trim().split(/\s+/)[0];
				if (t) return t;
			} else if (a.op === "~=" && v !== "" && !/\s/.test(v)) return v;
		}
		return null;
	};
	// The ancestor filter (Chromium's selector filter): a 256-bit Bloom
	// filter of the tags, ids, classes and attribute names of an element and
	// all its ancestors, kept on the element while the document's matching
	// generations hold, and of each selector the ones its ancestor compounds
	// need. A rule whose ancestors cannot all be there (`#nowPlaying
	// ._item_235a32d ... *` on an element outside the now-playing view) is
	// left without walking the element's ancestors; a filter only ever says
	// "maybe" for one that can, so what matches is what matched.
	const bloomAdd = (bits, key) => {
		let h = 0x811c9dc5;
		for (let i = 0; i < key.length; i++) h = Math.imul(h ^ key.charCodeAt(i), 0x01000193);
		bits[(h >>> 5) & 7] |= 1 << (h & 31);
		bits[(h >>> 13) & 7] |= 1 << ((h >>> 8) & 31);
	};
	const NO_BITS = new Int32Array(8);
	// The filter of `e` and its ancestors.
	const chainBits = (e) => {
		const chain = [];
		let base = NO_BITS;
		for (let x = e; x; x = x.parentElement) {
			const c = x._af;
			if (c && c.d === domGen && c.s === structGen) {
				base = c.bits;
				break;
			}
			chain.push(x);
		}
		for (let i = chain.length - 1; i >= 0; i--) {
			const x = chain[i];
			const bits = new Int32Array(base);
			bloomAdd(bits, `<${x.localName.toLowerCase()}`);
			const id = x._attrs.get("id");
			if (id) bloomAdd(bits, `#${id}`);
			for (const k of elClasses(x).set) bloomAdd(bits, `.${k}`);
			if (x._hasUpperAttr) {
				for (const k of x._attrs.keys()) bloomAdd(bits, `@${k.toLowerCase()}`);
			} else {
				for (const k of x._attrs.keys()) bloomAdd(bits, `@${k}`);
			}
			x._af = { d: domGen, s: structGen, bits };
			base = bits;
		}
		return base;
	};
	// What a selector's ancestor compounds need (those reached from the
	// element by descendant and child combinators only; a sibling's own
	// parts are not on the element's chain), or null for none.
	const needBits = (steps) => {
		if (steps._need !== undefined) return steps._need;
		let bits = null;
		const need = (key) => bloomAdd((bits ??= new Int32Array(8)), key);
		for (let j = steps.length - 1; j >= 1; j--) {
			if (steps[j].comb === "+" || steps[j].comb === "~") continue;
			const c = steps[j - 1].c;
			if (c.tag && c.tag !== "*") need(`<${c.tag.toLowerCase()}`);
			for (const id of c.ids) need(`#${id}`);
			for (const k of (c.cclasses ??= c.classes.map(canonClass))) need(`.${k}`);
			const token = classToken(c.attrs);
			if (token) need(`.${canonClass(token)}`);
			for (const a of c.attrs) if (a.name !== "style") need(`@${a.name}`);
		}
		steps._need = bits;
		return bits;
	};
	// Whether `e`'s ancestors may match the ancestor compounds of `steps`
	// (`e` in the document: a detached tree changes silently).
	const ancestorsMayMatch = (e, steps) => {
		const need = needBits(steps);
		if (!need) return true;
		const p = e.parentElement;
		const have = p ? chainBits(p) : NO_BITS;
		for (let i = 0; i < 8; i++) if ((have[i] & need[i]) !== need[i]) return false;
		return true;
	};
	const attrVal = (e, name) => {
		if (name === "class" || name === "id" || name === "style") return e.getAttribute(name);
		const v = e._attrs.get(name);
		if (v !== undefined) return v;
		if (!e._hasUpperAttr) return null;
		// SVG/XML camelCase names (`viewBox`) only when this element carries one.
		for (const k of e._attrs.keys()) if (k.toLowerCase() === name) return e._attrs.get(k);
		return null;
	};
	// Known current-build TIDAL module tokens on `e` (cached on `elClasses(e)`):
	// on exact `[class="..."]` attribute selectors, every current-build TIDAL
	// module class carried by `e` must appear literally in the selector value,
	// preventing cross-module or unknown-hash false matches (e.g.
	// `[class="_detailContainer_32ed9f5"]` against `_detailContainer_5b36b6c`)
	// while still allowing fuzzy matching on synthetic/stand-in classes.
	const elNowTokens = (e) => {
		const cc = elClasses(e);
		if (!cc.nowTokens) {
			let now = null;
			for (const k of elClassList(e)) {
				const m = MODULE_RE.exec(k);
				if (m && tidalBuildOf(m[1], k.slice(-7)) === "now") (now ??= []).push(k);
			}
			cc.nowTokens = now ?? NO_EXACT;
		}
		return cc.nowTokens;
	};
	const attrTest = (e, t) => {
		let a = attrVal(e, t.name);
		if (a === null || a === undefined) return false;
		if (t.op === null) return true;
		let v = t.val;
		if (t.name === "class" && t.op !== "|=" && t.op !== "$=" && (t.hashed ??= /_[0-9a-f]{7}/.test(v))) {
			if (t.op === "=") {
				const nowTokens = elNowTokens(e);
				if (nowTokens.length) {
					const vTokens = (t.tokens ??= String(v).split(/\s+/).filter(Boolean));
					if (t.ci) {
						const vLow = (t.tokensLow ??= vTokens.map((x) => x.toLowerCase()));
						if (nowTokens.some((k) => !vLow.includes(k.toLowerCase()))) return false;
					} else if (nowTokens.some((k) => !vTokens.includes(k))) {
						return false;
					}
				}
			}
			a = elClassStr(e);
			const exact = (t.exact ??= exactOf(String(v).split(/\s+/).filter(Boolean)));
			v = t.cval ??= canonClasses(v) + (/\s$/.test(v) ? " " : "");
			return valueTest(a, v, t) && exactHolds(e, exact);
		}
		return valueTest(a, v, t);
	};
	// Whether an attribute's value passes a test of it (`[href*="/album/"]`;
	// not the class attribute's, which `attrTest` reads as the element's
	// classes).
	const attrValueTest = (a, t) => (t.op === null ? true : valueTest(String(a), t.val, t));
	const valueTest = (a, v, t) => {
		if (t.ci) {
			a = a.toLowerCase();
			v = v.toLowerCase();
		}
		switch (t.op) {
			case "=":
				return a === v;
			case "~=":
				return v !== "" && !/\s/.test(v) && a.split(/\s+/).includes(v);
			case "|=":
				return a === v || a.startsWith(`${v}-`);
			case "^=":
				return v !== "" && a.startsWith(v);
			case "$=":
				return v !== "" && a.endsWith(v);
			case "*=":
				return v !== "" && a.includes(v);
		}
		return false;
	};
	const elSiblings = (e) => (e.parentNode ? (e._isAside ? allKids(e.parentNode) : e.parentNode.childNodes).filter((n) => n instanceof Element) : [e]);
	const nthMatch = (pos, { a, b }) => (a === 0 ? pos === b : (pos - b) / a >= 0 && (pos - b) % a === 0);
	// `:dir()`: an element's directionality as HTML defines it, from the
	// nearest `dir` attribute (`ltr`, `rtl`, or `auto` and `<bdi>`: the
	// first strong letter of its text, a text field's value, leaving out
	// descendants with a `dir` of their own and script, style and text
	// fields; `ltr` without one), `ltr` at the root. Not the CSS
	// `direction` property.
	const RTL_STRONG = /[֐-ࣿיִ-﷿ﹰ-﻿\u{10800}-\u{10FFF}\u{1E800}-\u{1EFFF}]/u;
	const strongDir = (text) => {
		for (const ch of text) {
			if (RTL_STRONG.test(ch)) return "rtl";
			if (/\p{L}/u.test(ch)) return "ltr";
		}
		return null;
	};
	const autoDir = (e) => {
		if (e.localName === "textarea" || (e.localName === "input" && /^(|text|search|tel|url|email)$/.test(String(e.getAttribute("type") ?? "").toLowerCase()))) return strongDir(String(e.value ?? "")) ?? "ltr";
		const walk = (n) => {
			for (const c of n.childNodes) {
				if (c instanceof Text) {
					const d = strongDir(c._data);
					if (d) return d;
				} else if (c instanceof Element) {
					if (c.hasAttribute("dir") || c.localName === "bdi" || /^(script|style|textarea)$/.test(c.localName)) continue;
					const d = walk(c);
					if (d) return d;
				}
			}
			return null;
		};
		return walk(e);
	};
	const directionality = (e) => {
		for (let n = e; n instanceof Element; n = n.parentNode) {
			const v = String(n.getAttribute("dir") ?? "").trim().toLowerCase();
			if (v === "ltr" || v === "rtl") return v;
			if (v === "auto" || (n.localName === "bdi" && !n.hasAttribute("dir"))) return autoDir(n) ?? "ltr";
		}
		return "ltr";
	};
	const pseudoTest = (e, p, scope) => {
		switch (p.name) {
			case "not":
				return !p.list.some((x) => matchSteps(e, x.steps, scope));
			case "is":
			case "where":
				return p.list.some((x) => matchSteps(e, x.steps, scope));
			case "has": {
				// Remembered until the document changes: a rule such as
				// scroll-to-playing's `[aria-rowindex]:has(a[href*=...]) span`
				// asks it of a row once for every element inside the row.
				if (hasGens[0] !== domGen || hasGens[1] !== structGen || hasGens[2] !== styleGen || hasGens[3] !== hovered || hasGens[4] !== focused || hasGens[5] !== pressed) {
					hasMemo = new WeakMap();
					hasGens = [domGen, structGen, styleGen, hovered, focused, pressed];
				}
				// (Only in the document: a detached tree changes silently.)
				let m = e.isConnected ? hasMemo.get(e) : new Map();
				if (!m) hasMemo.set(e, (m = new Map()));
				// (By the argument: scroll-to-playing repeats one in a dozen
				// selectors, and each searched the row again.)
				let hit = m.get(p.key ?? p);
				if (hit === undefined) {
					// Counted for the tests that check what is searched.
					D.hasSearches = (D.hasSearches ?? 0) + 1;
					hit = p.list.some((x) => {
						const test = (cnd) => matchSteps(cnd, x.steps, e);
						if (x.steps[1]?.comb === "+" || x.steps[1]?.comb === "~") {
							for (let n = e.nextElementSibling; n; n = n.nextElementSibling) if (test(n) || someDescendant(n, test)) return true;
							return false;
						}
						return someDescendant(e, test);
					});
					m.set(p.key ?? p, hit);
				}
				return hit;
			}
			case "first-child":
				return elSiblings(e)[0] === e;
			case "last-child":
				return elSiblings(e).at(-1) === e;
			case "only-child":
				return elSiblings(e).length === 1;
			case "first-of-type":
				return elSiblings(e).find((x) => x.localName === e.localName) === e;
			case "last-of-type":
				return elSiblings(e).findLast((x) => x.localName === e.localName) === e;
			case "only-of-type":
				return elSiblings(e).filter((x) => x.localName === e.localName).length === 1;
			case "nth-child":
			case "nth-last-child":
			case "nth-of-type":
			case "nth-last-of-type": {
				let sibs = elSiblings(e);
				if (p.name.endsWith("of-type")) sibs = sibs.filter((x) => x.localName === e.localName);
				else if (p.nth.of) sibs = sibs.filter((x) => p.nth.of.some((y) => matchSteps(x, y.steps, scope)));
				let idx = sibs.indexOf(e);
				if (idx < 0) return false;
				if (p.name.includes("last")) idx = sibs.length - 1 - idx;
				return nthMatch(idx + 1, p.nth);
			}
			case "empty":
				return !e.childNodes.some((n) => n instanceof Element || (n instanceof Text && n._data !== ""));
			case "root":
				return e === g.document.documentElement;
			case "checked":
				// An option by its selectedness (a select's pick), as Chromium.
				return e.localName === "option" ? !!(e.selected ?? e.hasAttribute("selected")) : !!e.checked;
			case "disabled":
				return e.hasAttribute("disabled");
			case "enabled":
				return /^(button|input|select|textarea|option)$/.test(e.localName) && !e.hasAttribute("disabled");
			case "link":
			case "any-link":
				return e.localName === "a" && e.hasAttribute("href");
			case "defined":
				return true;
			case "lang":
				return (e.closest("[lang]")?.getAttribute("lang") ?? "en").toLowerCase().startsWith(String(p.arg ?? "").trim().toLowerCase());
			case "dir":
				return directionality(e) === String(p.arg ?? "").trim().toLowerCase();
			// A host holds the focus and the pointer that are in its shadow tree.
			case "focus":
			case "focus-within":
			case "focus-visible":
				return focused !== null && (p.name === "focus-within" ? flatContains(e, focused) : retarget(focused, e) === e);
			case "active":
				return pressed !== null && pressed.isConnected && flatContains(e, pressed);
			case "hover":
				return hovered !== null && hovered.isConnected && flatContains(e, hovered);
			case "popover-open":
				return !!e._popoverOpen && e.isConnected && e.hasAttribute("popover");
			case "modal":
				return !!e._modal && e.isConnected && e.hasAttribute("open");
			default:
				// :visited, :target, ...: states that never hold here.
				return false;
		}
	};
	// Whether `n` is `e` or inside it, shadow trees included.
	const flatContains = (e, n) => {
		for (; n; n = n.parentNode ?? (n instanceof ShadowRoot ? n.host : null)) if (n === e) return true;
		return false;
	};
	// A shadow tree's host as its tree's selectors see it: featureless,
	// only `:host`, `:host(...)` and `:host-context(...)` match it.
	const hostOnly = (el, c) => {
		if (c.pe || (c.tag && c.tag !== "*") || c.ids.length || c.classes.length || c.attrs.length || !c.pseudos.length) return false;
		const was = hostSubject;
		hostSubject = null;
		try {
			for (const p of c.pseudos) {
				if (p.name !== "host" && p.name !== "host-context") return false;
				if (!p.list) continue;
				if (p.name === "host" && !p.list.some((x) => matchSteps(el, x.steps, null))) return false;
				if (p.name === "host-context") {
					let hit = false;
					for (let n = el; n && !hit; n = n.parentNode ?? (n instanceof ShadowRoot ? n.host : null)) if (n instanceof Element && p.list.some((x) => matchSteps(n, x.steps, null))) hit = true;
					if (!hit) return false;
				}
			}
			return true;
		} finally {
			hostSubject = was;
		}
	};
	// The host a `:host` rule is matched on (css.js), else none.
	let hostSubject = null;
	const compoundTest = (e, c, scope) => {
		if (!(e instanceof Element)) return false;
		if (c.pe) return false;
		if (c.scope && e !== (scope ?? g.document.documentElement)) return false;
		if (c.nest && (!scope || e !== scope)) return false;
		if (c.tag && c.tag !== "*") {
			// Lower-cased only when the lengths agree (no string is made for
			// the tags a type selector rules out).
			const ln = e.localName;
			if (ln.length !== c.tag.length || (ln !== c.tag && (c.ltag ??= c.tag.toLowerCase()) !== ln.toLowerCase())) return false;
		}
		// Indexed loops: a page walk tests a compound on every element, and
		// an iterator per empty list was most of what `*` cost.
		const ids = c.ids;
		for (let i = 0; i < ids.length; i++) if (e.getAttribute("id") !== ids[i]) return false;
		if (c.classes.length) {
			const cls = elClasses(e).set;
			const want = (c.cclasses ??= c.classes.map(canonClass));
			for (let i = 0; i < want.length; i++) if (!cls.has(want[i])) return false;
			if (!exactHolds(e, (c.exact ??= exactOf(c.classes)))) return false;
		}
		const attrs = c.attrs;
		for (let i = 0; i < attrs.length; i++) if (!attrTest(e, attrs[i])) return false;
		const pseudos = c.pseudos;
		for (let i = 0; i < pseudos.length; i++) if (!pseudoTest(e, pseudos[i], scope)) return false;
		return true;
	};
	// Whether an element or one of its ancestors matches the first steps of a
	// selector, remembered until the document changes: the cascade asks it of
	// the same row for every element inside the row (`.row .x span`).
	let ancMemo = new WeakMap();
	let ancGens = [];
	// `memo`: only for elements in the document (css.js's cascade), whose
	// every change moves one of the generations below; a detached tree's
	// attributes change silently.
	const matchSteps = (e, steps, scope, memo = false) => {
		// A selector of a shadow tree's sheet reaches its host above the
		// tree's top (`:host > .x`), featureless, and nothing above that.
		let crossed = e === hostSubject ? e : null;
		const up = (el) => {
			if (el === crossed) return null;
			const p = el.parentElement;
			if (p) return p;
			const r = el.parentNode;
			return r instanceof ShadowRoot ? (crossed = r.host) : null;
		};
		// The element itself first: most rules tried on it fail there, before
		// anything below is set up.
		if (!(crossed ? hostOnly(e, steps[steps.length - 1].c) : compoundTest(e, steps[steps.length - 1].c, scope))) return false;
		if (memo && (ancGens[0] !== domGen || ancGens[1] !== structGen || ancGens[2] !== styleGen || ancGens[3] !== hovered || ancGens[4] !== focused || ancGens[5] !== pressed)) {
			ancMemo = new WeakMap();
			ancGens = [domGen, structGen, styleGen, hovered, focused, pressed];
		}
		// Some ancestor of `el` matches steps[0..=i].
		const anc = (el, i) => {
			const p = up(el);
			if (!p) return false;
			if (p === crossed) return at(p, i);
			let m = ancMemo.get(p);
			if (!m) ancMemo.set(p, (m = new Map()));
			let s = m.get(steps);
			if (!s) m.set(steps, (s = []));
			let r = s[i];
			if (r === undefined) s[i] = r = at(p, i) || anc(p, i);
			return r;
		};
		const at = (el, i) => (el === crossed ? hostOnly(el, steps[i].c) : compoundTest(el, steps[i].c, scope)) && (i === 0 || after(el, i));
		// `el` matches steps[i]: whether what is round it matches the steps before.
		const after = (el, i) => {
			const comb = steps[i].comb;
			if (comb === ">") {
				const p = up(el);
				return !!p && at(p, i - 1);
			}
			if (el === crossed) return false;
			if (comb === "+") {
				const p = el.previousElementSibling;
				return !!p && at(p, i - 1);
			}
			if (comb === "~") {
				for (let p = el.previousElementSibling; p; p = p.previousElementSibling) if (at(p, i - 1)) return true;
				return false;
			}
			if (memo) return anc(el, i - 1);
			for (let p = up(el); p; p = up(p)) if (at(p, i - 1)) return true;
			return false;
		};
		const last = steps.length - 1;
		if (last === 0) return true;
		// Counted for the tests that check what the ancestor filter spares.
		D.selectorWalks = (D.selectorWalks ?? 0) + 1;
		return after(e, last);
	};
	// What an element's own tag, id, classes and attributes say of a
	// compound (its pseudo-classes left out).
	const owns = new WeakMap();
	const ownTest = (e, c) => {
		let own = owns.get(c);
		if (!own) owns.set(c, (own = c.pseudos.length ? { ...c, pseudos: [] } : c));
		return compoundTest(e, own, null);
	};
	const selCache = new Map();
	const compileList = (sel, parentSel = null) => {
		sel = String(sel);
		if (parentSel) {
			try {
				return parseSelectors(sel, false, parentSel);
			} catch (err) {
				if (!(err instanceof SelErr)) throw err;
				throw new g.DOMException(`'${sel}' is not a valid selector`, "SyntaxError");
			}
		}
		let l = selCache.get(sel);
		if (l === undefined) {
			try {
				l = parseSelectors(sel);
			} catch (err) {
				if (!(err instanceof SelErr)) throw err;
				l = null;
			}
			if (selCache.size > 5000) selCache.clear();
			selCache.set(sel, l);
		}
		if (l === null) throw new g.DOMException(`'${sel}' is not a valid selector`, "SyntaxError");
		return l;
	};
	const matchesList = (e, list, scope) => list.some((x) => matchSteps(e, x.steps, scope));
	// A `:host` rule of `host`'s shadow tree, matched on the host.
	const matchHost = (host, steps) => {
		const was = hostSubject;
		hostSubject = host;
		try {
			return matchSteps(host, steps, null);
		} finally {
			hostSubject = was;
		}
	};
	D.sel = { parse: parseSelectors, compile: compileList, matches: matchesList, matchSteps, matchHost, cmpSpec, SelErr, classToken, ancestorsMayMatch, ownTest, attrValueTest };
	// The element descendants of `root` in document order, until `fn`
	// answers true (then true). A loop with its own stack: a recursive
	// generator costs a step per level for every element it yields, and
	// TIDAL's pages are deep.
	const someDescendant = (root, fn) => {
		const kidsOf = (n) => (n.localName === "template" && n.content ? n.content.childNodes : n.childNodes) ?? [];
		const stack = [];
		const push = (kids) => {
			for (let i = kids.length - 1; i >= 0; i--) if (kids[i] instanceof Element) stack.push(kids[i]);
		};
		push(kidsOf(root));
		while (stack.length) {
			const c = stack.pop();
			if (fn(c)) return true;
			push(kidsOf(c));
		}
		return false;
	};
	const descendants = (root) => {
		const out = [];
		someDescendant(root, (e) => {
			out.push(e);
		});
		return out;
	};
	D.descendants = descendants;
	let hasMemo = new WeakMap();
	let hasGens = [];
	// What a query found, kept until anything in the document changes
	// (`treeVer`): a script that walks the page with the same query again
	// and again (uwu-ifier asks for `img` and `*` once for every element
	// added) gets a copy of the last answer. Only for queries whose answer
	// rests on the tree, tags, ids, classes and attributes alone (no
	// pseudo-class: `:hover`, `:checked` and the like read other state),
	// from a root in the document (a detached tree changes silently).
	D.openPopovers = new Set();
	D.openModals = new Set();
	const topLayerMask = (list) => {
		if (list._topLayer !== undefined) return list._topLayer;
		let mask = 0;
		for (const x of list) {
			if (x.steps.length !== 1) return (list._topLayer = 0);
			const c = x.steps[0].c;
			if (c.pe || c.scope || c.nest || (c.tag && c.tag !== "*") || c.ids.length || c.classes.length || c.attrs.length || c.pseudos.length !== 1) {
				return (list._topLayer = 0);
			}
			const name = c.pseudos[0].name;
			if (name === "popover-open") mask |= 1;
			else if (name === "modal") mask |= 2;
			else return (list._topLayer = 0);
		}
		return (list._topLayer = mask);
	};
	const isDescendantInTree = (root, el) => {
		for (let p = el.parentNode; p; p = p.parentNode) if (p === root) return true;
		return false;
	};
	const qsaTopLayer = (root, mask, first) => {
		const out = [];
		const seen = mask === 3 ? new Set() : null;
		const consider = (el) => {
			if (seen) {
				if (seen.has(el)) return;
				seen.add(el);
			}
			if (isDescendantInTree(root, el)) out.push(el);
		};
		if (mask & 1) {
			for (const el of D.openPopovers) {
				if (!el._popoverOpen) {
					D.openPopovers.delete(el);
					continue;
				}
				if (el.isConnected && el.hasAttribute("popover")) consider(el);
			}
		}
		if (mask & 2) {
			for (const el of D.openModals) {
				if (!el._modal) {
					D.openModals.delete(el);
					continue;
				}
				if (el.isConnected && el.hasAttribute("open")) consider(el);
			}
		}
		if (out.length > 1) out.sort((a, b) => (a.compareDocumentPosition(b) & 4 ? -1 : 1));
		return first ? (out.length ? [out[0]] : []) : out;
	};
	let qsaMemo = new Map();
	let qsaMemoVer = -1;
	let qsaStyleMemo = new Map();
	let qsaStyleMemoVer = -1;
	const plainList = (list) => (list._plain ??= list.every((x) => x.steps.every((st) => !st.c.pseudos.length && !st.c.scope && !st.c.nest && !st.c.pe)));
	const readsStyleAttr = (list) => (list._readsStyle ??= list.some((x) => x.steps.some((st) => st.c.attrs.some((a) => a.name === "style"))));
	const qsa = (root, sel, first) => {
		touch(root);
		const list = compileList(sel);
		const topMask = topLayerMask(list);
		if (topMask) return qsaTopLayer(root, topMask, first);
		if (!plainList(list) || !(root === g.document || (root instanceof Element && root.isConnected))) return qsaRun(root, sel, list, first);
		const usesStyle = readsStyleAttr(list);
		const curVer = usesStyle ? treeVer : nonStyleTreeVer;
		let memo;
		if (usesStyle) {
			if (qsaStyleMemoVer !== curVer) {
				qsaStyleMemo = new Map();
				qsaStyleMemoVer = curVer;
			}
			memo = qsaStyleMemo;
		} else {
			if (qsaMemoVer !== curVer) {
				qsaMemo = new Map();
				qsaMemoVer = curVer;
			}
			memo = qsaMemo;
		}
		let byRoot = memo.get(root);
		if (!byRoot) memo.set(root, (byRoot = new Map()));
		const key = first ? list : sel;
		let hit = byRoot.get(key);
		if (hit === undefined) {
			hit = qsaRun(root, sel, list, first);
			if (byRoot.size > 64) byRoot.clear();
			const afterVer = usesStyle ? treeVer : nonStyleTreeVer;
			if (afterVer === curVer) byRoot.set(key, hit);
			// D.qsaRuns counts the walks, for the tests.
			D.qsaRuns = (D.qsaRuns ?? 0) + 1;
		}
		return hit.slice();
	};
	const rewriteLegacySelector = (sel) => {
		const s = String(sel);
		let next = s;
		if (next.includes("new-media-table-row")) {
			next = next.replace(/\[data-test\s*=\s*["']?new-media-table-row["']?\]/g, '[data-test="tracklist-row"]');
		}
		if (next.includes('data-test="notification"') || next.includes("data-test='notification'") || next.includes("data-test=notification")) {
			next = next.replace(/\[data-test\s*=\s*["']?notification["']?\]/g, '[role="alert"]');
		}
		return next === s ? null : next;
	};
	const qsaRun = (root, sel, list, first, isFallback = false) => {
		const scope = root instanceof Element ? root : null;
		// `:host` in a shadow tree's own query is its host, above the root:
		// matched upwards.
		let out;
		if (downward(list) && !(String(sel).includes(":host") && treeOf(root))) out = qsaDown(root, list, scope, first);
		else {
			out = [];
			someDescendant(root, (e) => {
				if (!matchesList(e, list, scope)) return false;
				out.push(e);
				return !!first;
			});
		}
		if (out.length === 0 && !isFallback) {
			const alt = rewriteLegacySelector(sel);
			if (alt) {
				try {
					out = qsaRun(root, alt, compileList(alt), first, true);
				} catch {}
			}
		}
		return out;
	};
	// A selector list whose combinators are all descendant and child ones
	// (nearly every query a plugin makes: `footer a[href*="/track/"]`,
	// `[data-test=new-now-playing] [class*=_artworkWrapper_] :is(img,
	// video)`) is matched from the root down as the walk goes, not from each
	// element up: every element carries which leading compounds of each
	// selector it and its ancestors matched, so a compound is tried only
	// where the ones before it hold, and no element's ancestors are walked
	// again. TidalEQ asks for its cover every frame and tidal-genres for the
	// playing song twice a second, each a walk of the whole page that tried
	// the last compound on every element and walked up from every picture to
	// the root. The elements found, and their order, are the bottom-up
	// match's.
	const downward = (list) => (list._down ??= list.every((x) => x.steps.length <= 30 && x.steps.every((st, i) => i === 0 || st.comb === " " || st.comb === ">")));
	const qsaDown = (root, list, scope, first) => {
		if (list.every((x) => x.steps.length === 1)) return qsaOne(root, list, scope, first);
		const K = list.length;
		const ZERO = new Array(K).fill(0);
		// Bit j of `own[k]`: the element matches the compounds 0 to j of
		// selector k, its ancestors (`anc`) or its parent (`par`) the ones
		// before as the combinators ask.
		const own = new Array(K).fill(0);
		const test = (e, anc, par) => {
			let hit = false;
			for (let k = 0; k < K; k++) {
				const steps = list[k].steps;
				let m = 0;
				for (let j = 0; j < steps.length; j++) {
					if (j > 0 && !(((steps[j].comb === ">" ? par[k] : anc[k]) >>> (j - 1)) & 1)) continue;
					if (compoundTest(e, steps[j].c, scope)) m |= 1 << j;
				}
				own[k] = m;
				if ((m >>> (steps.length - 1)) & 1) hit = true;
			}
			return hit;
		};
		// What the children of the element just tested start from.
		let kidAnc = ZERO;
		let kidPar = ZERO;
		const descend = (anc) => {
			kidAnc = anc;
			kidPar = ZERO;
			if (!own.some((m) => m !== 0)) return;
			kidAnc = anc.map((m, k) => m | own[k]);
			kidPar = own.slice();
		};
		// The root's own ancestors count (`div span` from an element finds a
		// span whose div is outside it), as they do bottom-up; a document's
		// or a fragment's children have no parent element.
		let anc = ZERO;
		let par = ZERO;
		if (root instanceof Element) {
			const chain = [];
			for (let x = root; x; x = x.parentElement) chain.push(x);
			for (let i = chain.length - 1; i >= 0; i--) {
				test(chain[i], anc, par);
				descend(anc);
				anc = kidAnc;
				par = kidPar;
			}
		}
		const out = [];
		const nodes = [];
		const ancs = [];
		const pars = [];
		const push = (n, a, p) => {
			let kids = n.childNodes;
			// A template's content is a fragment: no parent element above it.
			if (n.localName === "template" && n.content) {
				kids = n.content.childNodes;
				a = p = ZERO;
			}
			if (!kids) return;
			for (let i = kids.length - 1; i >= 0; i--)
				if (kids[i] instanceof Element) {
					nodes.push(kids[i]);
					ancs.push(a);
					pars.push(p);
				}
		};
		push(root, anc, par);
		while (nodes.length) {
			const e = nodes.pop();
			const a = ancs.pop();
			const p = pars.pop();
			if (test(e, a, p)) {
				out.push(e);
				if (first) break;
			}
			descend(a);
			push(e, kidAnc, kidPar);
		}
		return out;
	};
	// A list of single compounds (`*`, `img`, `.row`, `a[href]`): nothing
	// above an element counts, so the walk only tests each element, with
	// no record of what its ancestors matched (uwu-ifier walks `*` and
	// `img` over the whole page for every element added).
	const qsaOne = (root, list, scope, first) => {
		const cs = list.map((x) => x.steps[0].c);
		const K = cs.length;
		// `*` alone: every element.
		const all = cs.some((c) => !c.pe && !c.scope && !c.nest && (!c.tag || c.tag === "*") && !c.ids.length && !c.classes.length && !c.attrs.length && !c.pseudos.length);
		const out = [];
		const stack = [];
		const push = (n) => {
			const kids = n.localName === "template" && n.content ? n.content.childNodes : n.childNodes;
			if (!kids) return;
			for (let i = kids.length - 1; i >= 0; i--) if (kids[i] instanceof Element) stack.push(kids[i]);
		};
		push(root);
		while (stack.length) {
			const e = stack.pop();
			if (all) {
				out.push(e);
				if (first) return out;
			} else
				for (let k = 0; k < K; k++)
					if (compoundTest(e, cs[k], scope)) {
					out.push(e);
					if (first) return out;
					break;
				}
			push(e);
		}
		return out;
	};
	const nodeList = L.lists.nodes;
	for (const C of [Element, DocumentFragment]) {
		C.prototype.querySelector = function (sel) {
			return qsa(this, sel, true)[0] ?? null;
		};
		C.prototype.querySelectorAll = function (sel) {
			return nodeList(qsa(this, sel));
		};
		C.prototype.getElementsByClassName = function (names) {
			const ns = String(names).trim().split(/\s+/).filter(Boolean);
			return liveList(() => (ns.length === 0 ? [] : [...descendants(this)].filter((e) => ns.every((n) => elClassList(e).includes(n)))));
		};
		C.prototype.getElementsByTagName = function (tag) {
			touch(this);
			const t = String(tag).toLowerCase();
			return nodesList(() => [...descendants(this)].filter((e) => t === "*" || (e._prefix ? e.tagName : e.localName).toLowerCase() === t));
		};
	}
	Element.prototype.matches = function (sel) {
		return matchesList(this, compileList(sel), null);
	};
	Element.prototype.webkitMatchesSelector = Element.prototype.matches;
	Element.prototype.closest = function (sel) {
		const list = compileList(sel);
		for (let e = this; e instanceof Element; e = e.parentNode) if (matchesList(e, list, null)) return e;
		return null;
	};

	// ---------------------------------------------------------------- document
	let focused = null;
	// A text field's `change`, as Chromium sends it on Enter and when the
	// field loses focus: only after the user edited it, and only when its
	// value differs from the one at its last `change` (or the script's).
	const changeIfEdited = (el) => {
		if (!el._userEdit) return;
		el._userEdit = false;
		if (el.value === el._changeBase) return;
		el._changeBase = el.value;
		dispatch(el, eventFor("change", {}));
	};
	// Focus going from the focused element to `to` (null: to nobody), with
	// Chromium's events: the old one's `change` (an edited field) once it
	// is no longer the active element, `blur` and `focusout`, then the new
	// one's `focus` and `focusin`, each naming the other as relatedTarget.
	// `trusted`: the user moved it (the UI's report), not a script.
	const moveFocus = (to, trusted) => {
		const from = focused;
		if (from === to) return;
		// The overlay marks the focused element: the UI gives a field the
		// script focused the keyboard.
		if (from && from._hostKey === undefined) bumpInjVer(from);
		if (to && to._hostKey === undefined) bumpInjVer(to);
		markDirty();
		const fev = (type, related) => {
			const ev = new FocusEvent(type, { relatedTarget: related ?? null, bubbles: type === "focusin" || type === "focusout", composed: true, view: g });
			if (trusted) Object.defineProperty(ev, "isTrusted", { value: true });
			return ev;
		};
		focused = null;
		if (from) {
			changeIfEdited(from);
			dispatch(from, fev("blur", to));
			dispatch(from, fev("focusout", to));
		}
		// A listener above may have moved focus itself.
		if (focused !== null) return;
		focused = to;
		if (!to) return;
		if (!to._userEdit) to._changeBase = to.value;
		dispatch(to, fev("focus", from));
		dispatch(to, fev("focusin", from));
	};
	// What a script's `focus()` can focus, as in Chromium (measured in TIDAL
	// 2.47.0): a field or button that is not disabled, a link with an
	// address, an element with a `tabindex` or editable content, while it
	// is in the document and shown; a plain `<div>`, a hidden field and a
	// disabled one stay as they are. TIDAL's own elements keep taking it
	// (the mirror does not carry every `tabindex` TIDAL's markup has).
	const focusable = (el) => {
		if (el._hostKey !== undefined) return true;
		if (!el.isConnected) return false;
		const t = el.localName;
		const control = /^(input|select|textarea|button)$/.test(t);
		if (control && el.hasAttribute("disabled")) return false;
		if (t === "input" && String(el.getAttribute("type")).toLowerCase() === "hidden") return false;
		const ce = String(el.getAttribute("contenteditable") ?? "false").toLowerCase();
		if (!(control || el.hasAttribute("tabindex") || ((t === "a" || t === "area") && el.hasAttribute("href")) || /^(iframe|summary)$/.test(t) || ce === "" || ce === "true" || ce === "plaintext-only")) return false;
		for (let n = el; n instanceof Element; n = n.parentNode) if (String(L.css?.cascaded(n)?.props?.get("display") ?? "").trim() === "none") return false;
		return true;
	};
	// See `handleEvent`'s "keystroke". `d`: the key's fields (none for text
	// that came without a key, an input method's), `text` (what it types),
	// `inputType` (the edit it makes), `clipboard` ("paste", "cut", "copy").
	const keystroke = (el, d) => {
		const mods = { shiftKey: !!d.shiftKey, ctrlKey: !!d.ctrlKey, altKey: !!d.altKey, metaKey: !!d.metaKey };
		const send = (ev) => {
			dispatch(el, ev);
			return ev.defaultPrevented;
		};
		let cancelled = false;
		if (d.key !== undefined) cancelled = send(eventFor("keydown", { key: d.key, code: d.code ?? "", repeat: !!d.repeat, ...mods }));
		const text = typeof d.text === "string" ? d.text : null;
		// A character key's `keypress`, its code the character's (Enter's 13);
		// none for a shortcut with Ctrl, Alt or Meta.
		if (!cancelled && d.key !== undefined && (text !== null || d.inputType === "insertLineBreak") && !d.clipboard) {
			const cc = text !== null ? (text.codePointAt(0) ?? 0) : 13;
			cancelled = send(eventFor("keypress", { key: d.key, code: d.code ?? "", repeat: !!d.repeat, ...mods, keyCode: cc, charCode: cc, which: cc }));
		}
		if (!cancelled && d.clipboard) {
			const data = new g.DataTransfer();
			if (d.clipboard === "paste" && text !== null) data.setData("text/plain", text);
			const ev = new g.ClipboardEvent(d.clipboard, { bubbles: true, cancelable: true, composed: true, clipboardData: data });
			Object.defineProperty(ev, "isTrusted", { value: true });
			cancelled = send(ev);
		}
		const isReadOnly = (el.localName === "input" || el.localName === "textarea") && el.hasAttribute("readonly");
		if (!cancelled && d.inputType && !isReadOnly) {
			const data = /^insert(Text|FromPaste|ReplacementText)$/.test(d.inputType) ? text : null;
			cancelled = send(eventFor("beforeinput", { inputType: d.inputType, data }));
			if (!cancelled && d.inputType === "insertText" && text !== null && D.textEvent) cancelled = send(D.textEvent(text));
		}
		if (!cancelled && d.inputType === "insertLineBreak" && el.localName === "input") {
			changeIfEdited(el);
			if (el._hostKey === undefined) D.submitByEnter?.(el);
		}
		return { cancelled };
	};
	// The element under the pointer, as the UI reports it (`hover` events),
	// so `:hover` rules apply to it and its ancestors.
	let hovered = null;
	// The element the primary button was pressed on, while it is held
	// (`:active` on it and the elements round it, as in Chromium).
	let pressed = null;
	class Document extends Node {
		constructor() {
			super();
			this.readyState = "complete";
			this.visibilityState = "visible";
			this.hidden = false;
			this.cookie = "";
			this.characterSet = "UTF-8";
			this.contentType = "text/html";
			this.compatMode = "CSS1Compat";
			this._adopted = wrapAdopted(this, []);
		}
		get nodeType() {
			return 9;
		}
		get nodeName() {
			return "#document";
		}
		get documentElement() {
			return this.childNodes.find((n) => n instanceof Element) ?? null;
		}
		get title() {
			return (this.documentElement?.querySelector("title")?.textContent ?? "").replace(/[\t\n\f\r ]+/g, " ").trim();
		}
		set title(v) {
			let el = this.documentElement?.querySelector("title");
			if (!el) el = this.head?.appendChild(this.createElement("title"));
			if (el) el.textContent = String(v);
		}
		get head() {
			return this.documentElement?.childNodes.find((n) => n.localName === "head") ?? null;
		}
		get body() {
			return this.documentElement?.childNodes.find((n) => n.localName === "body") ?? null;
		}
		get children() {
			return childrenOf(this);
		}
		get firstElementChild() {
			return this.documentElement;
		}
		get activeElement() {
			return focused ? retarget(focused, this) : this.body;
		}
		get defaultView() {
			return g;
		}
		get scrollingElement() {
			return this.documentElement;
		}
		get location() {
			return g.location;
		}
		get URL() {
			return g.location.href;
		}
		get documentURI() {
			return g.location.href;
		}
		get baseURI() {
			return g.location.href;
		}
		get styleSheets() {
			return L.css?.documentSheets() ?? [];
		}
		get adoptedStyleSheets() {
			return this._adopted;
		}
		set adoptedStyleSheets(v) {
			touch();
			this._adopted = wrapAdopted(this, v);
			if (this.isConnected) cssChanged();
		}
		get fullscreenElement() {
			return fsElement;
		}
		get webkitFullscreenElement() {
			return fsElement;
		}
		get fullscreenEnabled() {
			return true;
		}
		get webkitIsFullScreen() {
			return !!fsElement;
		}
		get fullscreen() {
			return !!fsElement;
		}
		exitFullscreen() {
			return D.exitFullscreen();
		}
		webkitExitFullscreen() {
			return D.exitFullscreen();
		}
		hasFocus() {
			return true;
		}
		createElement(tag) {
			touch();
			return createEl(String(tag));
		}
		createElementNS(ns, tag) {
			touch();
			return createEl(String(tag), ns === SVG_NS ? SVG_NS : String(tag) === "svg" ? SVG_NS : HTML_NS);
		}
		createTextNode(t) {
			return new Text(t);
		}
		createComment(t) {
			return new Comment(t ?? "");
		}
		createDocumentFragment() {
			return new DocumentFragment();
		}
		createEvent(t) {
			const C = { mouseevent: MouseEvent, mouseevents: MouseEvent, keyboardevent: KeyboardEvent, customevent: g.CustomEvent, uievent: UIEvent, focusevent: FocusEvent }[String(t).toLowerCase()] ?? g.Event;
			const e = new C("");
			if (C === g.CustomEvent)
				e.initCustomEvent = function (type, b, c, detail) {
					this.initEvent(type, b, c);
					this.detail = detail;
				};
			return e;
		}
		getElementById(id) {
			touch();
			const want = String(id);
			let found = null;
			someDescendant(this, (e) => e.getAttribute("id") === want && ((found = e), true));
			return found;
		}
		getElementsByName(n) {
			return this.querySelectorAll(`[name="${CSS.escape(n)}"]`);
		}
		querySelector(sel) {
			return qsa(this, sel, true)[0] ?? null;
		}
		querySelectorAll(sel) {
			return nodeList(qsa(this, sel));
		}
		getElementsByClassName(n) {
			return Element.prototype.getElementsByClassName.call(this, n);
		}
		getElementsByTagName(t) {
			return Element.prototype.getElementsByTagName.call(this, t);
		}
		elementFromPoint(x, y) {
			return this.elementsFromPoint(x, y)[0] ?? null;
		}
		elementsFromPoint(x, y) {
			// A plugin element has a box of its own once the UI said where it
			// drew it: ask for those it has not said yet, and wait, as a read
			// of one box does (not the box of the app element round them).
			let asked = false;
			for (const e of descendants(this))
				if (e._hostKey === undefined && !e._rect && e._vid !== undefined && vnodes.get(e._vid) === e && !e._pluginRemoved && !wantRects.has(e)) {
					D.wantRect(e);
					asked = true;
				}
			if (asked) forceLayout();
			if (L.css?._animOn && L.css._animAt !== D.genSum()) L.css.checkAnimReflow();
			const out = [];
			for (const e of descendants(this)) {
				const r = e._rect;
				if (r && x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]) out.push(e);
			}
			return out.reverse();
		}
		execCommand(cmd) {
			if (String(cmd).toLowerCase() === "copy") {
				const s = String(g.getSelection());
				if (s) {
					try {
						L.callOp("clipboard", { text: s });
					} catch {}
					return true;
				}
			}
			return false;
		}
		adoptNode(n) {
			n.remove?.();
			return n;
		}
		importNode(n, deep) {
			return n.cloneNode(deep);
		}
		open() {
			return this;
		}
		write() {}
		writeln() {}
		close() {}
		_cloneSelf() {
			return new Document();
		}
	}
	defineOn(Document.prototype, (x) => x);
	Document.prototype.addEventListener = Target.prototype.addEventListener;
	const doc = new Document();
	const html = createEl("html");
	html._attrs.set("lang", "en");
	const head = createEl("head");
	const body = createEl("body");
	const wimp = createEl("div");
	wimp._attrs.set("id", "wimp");
	wimp._attrs.set("data-version", "2026.8.3");
	const pointerCaptures = new Map();
	// The element that holds the pointer (`setPointerCapture`): until it lets
	// go it hears the moves wherever they are, and the pointer counts as on it.
	const holder = () => [...pointerCaptures.values()].find((el) => el.isConnected) ?? null;
	// Where the pointer went meanwhile: the `hover` event that said so.
	let wentTo = null;
	let mirroringFullscreen = false;
	const syncFullscreenClass = (el, oldVal, newVal) => {
		if (mirroringFullscreen || L.page) return;
		const had = /\bis-fullscreen\b/.test(oldVal ?? "");
		const has = /\bis-fullscreen\b/.test(newVal ?? "");
		if (had === has) return;
		const shell = hosts.get("shell");
		const firstDiv = elementsIn(wimp).find((c) => c.localName === "div") ?? null;
		if (el !== shell && el !== firstDiv && el !== wimp) return;
		mirroringFullscreen = true;
		try {
			for (const peer of [shell, firstDiv]) {
				if (!peer || peer === el) continue;
				const cls = (peer._attrs.get("class") ?? "").split(/\s+/).filter(Boolean);
				const peerHas = cls.includes("is-fullscreen");
				if (has && !peerHas) peer._setAttr("class", [...cls, "is-fullscreen"].join(" "));
				else if (!has && peerHas) peer._setAttr("class", cls.filter((c) => c !== "is-fullscreen").join(" "));
			}
		} finally {
			mirroringFullscreen = false;
		}
	};
	// A plugin window's page (`L.page`, src/luna/page.rs) is a plain HTML
	// document: its body holds the page, with no app shell in it.
	const pageTitle = createEl("title");
	for (const [p, c] of [
		[doc, html],
		[html, head],
		[head, pageTitle],
		[pageTitle, new Text("TIDAL")],
		[html, body],
		...(L.page ? [] : [[body, wimp]]),
	]) {
		p.childNodes.push(c);
		c.parentNode = p;
	}
	g.document = doc;
	D.wimp = wimp;
	if (!L.page) g.wimp = wimp;
	// TIDAL's sprite: `<use href="#player__shuffle">` finds its symbol here.
	// The sprite is hidden (never drawn as a plugin element); the UI gets the
	// symbols inlined where an svg uses them.
	const SPRITE = {
		// The shuffle Tidalfast draws for TIDAL's own button, a stroked
		// icon (the others are filled glyphs).
		player__shuffle: { stroke: "M18 14l4 4-4 4M18 2l4 4-4 4M2 18h1.973a4 4 0 0 0 3.3-1.7l5.454-8.6a4 4 0 0 1 3.3-1.7H22M2 6h1.972a4 4 0 0 1 3.6 2.2M22 18h-6.041a4 4 0 0 1-3.3-1.8l-.359-.45" },
		player__play: "M8 5v14l11-7z",
		player__pause: "M6 19h4V5H6v14zm8-14v14h4V5h-4z",
		player__next: "M6 18l8.5-6L6 6v12zM16 6v12h2V6h-2z",
		player__previous: "M6 6h2v12H6zm3.5 6l8.5 6V6z",
		player__repeat: "M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4z",
		player__maximize: "M7 14H5v5h5v-2H7v-3zm-2-4h2V7h3V5H5v5zm12 7h-3v2h5v-5h-2v3zM14 5v2h3v3h2V5h-5z",
		"general__lyrics-sync": "M12 4V1L8 5l4 4V6c3.31 0 6 2.69 6 6 0 1.01-.25 1.97-.7 2.8l1.46 1.46C19.54 15.03 20 13.57 20 12c0-4.42-3.58-8-8-8zm0 14c-3.31 0-6-2.69-6-6 0-1.01.25-1.97.7-2.8L5.24 7.74C4.46 8.97 4 10.43 4 12c0 4.42 3.58 8 8 8v3l4-4-4-4v3z",
		general__link: { stroke: "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" },
		general__embed: { stroke: "M16 18l6-6-6-6M8 6l-6 6 6 6" },
		"general__arrow-right": { stroke: "M9 18l6-6-6-6" },
		sidebar__plus: { stroke: "M5 12h14M12 5v14" },
		player__heart: "M12 21.35l-1.45-1.32C5.4 15.36 2 12.28 2 8.5 2 5.42 4.42 3 7.5 3c1.74 0 3.41.81 4.5 2.09C13.09 3.81 14.76 3 16.5 3 19.58 3 22 5.42 22 8.5c0 3.78-3.4 6.86-8.55 11.54L12 21.35z",
	};
	// Not in a plugin window's page: that document is the page's alone.
	if (!L.page) {
		const sprite = createEl("svg", SVG_NS);
		sprite._sprite = true;
		sprite._attrs.set("id", "svg-sprite");
		sprite._attrs.set("aria-hidden", "true");
		sprite._attrs.set("style", "display:none");
		for (const [id, glyph] of Object.entries(SPRITE)) {
			const symbol = createEl("symbol", SVG_NS);
			symbol._attrs.set("id", id);
			symbol._attrs.set("viewBox", "0 0 24 24");
			symbol._hasUpperAttr = true;
			const path = createEl("path", SVG_NS);
			path._attrs.set("d", glyph.stroke ?? glyph);
			path._attrs.set("fill", glyph.stroke ? "none" : "currentColor");
			if (glyph.stroke) path._attrs.set("stroke", "currentColor");
			symbol.childNodes.push(path);
			path.parentNode = symbol;
			sprite.childNodes.push(symbol);
			symbol.parentNode = sprite;
		}
		body.childNodes.push(sprite);
		sprite.parentNode = body;
	}
	// A symbol is drawn in its own 24-unit box scaled to the `<use>`'s
	// (the whole svg here), and its paths take the paint CSS gives the
	// svg (`fill`, inherited: LuckyLP's 60 % white), else the text colour:
	// the renderer puts that in for `__luna-paint__`.
	const inlineUses = (m) =>
		m.replace(/<use\b([^>]*?)\/?>(?:<\/use>)?/g, (all, attrs) => {
			const id = /\bhref="#([^"]+)"/.exec(attrs)?.[1];
			const glyph = !L.page && id && SPRITE[id];
			if (!glyph) return all;
			const path = glyph.stroke
				? `<path d="${glyph.stroke}" fill="none" stroke="__luna-paint__" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>`
				: `<path d="${glyph}" fill="__luna-paint__"/>`;
			return `<svg viewBox="0 0 24 24" width="100%" height="100%">${path}</svg>`;
		});
	Object.assign(g, { Node, CharacterData, Text, Comment, Element, HTMLElement, SVGElement, Document, HTMLDocument: Document, DocumentFragment, ShadowRoot });
	g.EventTarget = Target;

	// ---------------------------------------------------------------- window bits
	g.window = g;
	g.self = g;
	g.top = g;
	g.parent = g;
	g.frames = g;
	g.opener = null;
	g.innerWidth = 1280;
	g.innerHeight = 800;
	g.outerWidth = 1280;
	g.outerHeight = 800;
	g.scrollX = g.scrollY = g.pageXOffset = g.pageYOffset = 0;
	// The display the window is on and its scale, from the UI (op `screen`,
	// DIPs as Chromium gives them), read again at most once a second.
	let screenRead = null;
	let screenAt = 0;
	const screenInfo = () => {
		const now = Date.now();
		if (!screenRead || now - screenAt >= 1000) {
			try {
				screenRead = L.callOp("screen", null) ?? {};
			} catch {
				screenRead = {};
			}
			screenAt = now;
		}
		return screenRead;
	};
	const ONE_SCREEN = { bounds: { x: 0, y: 0, width: 1920, height: 1080 }, workArea: { x: 0, y: 0, width: 1920, height: 1080 } };
	const onScreen = () => {
		const s = screenInfo();
		const all = Array.isArray(s.displays) ? s.displays : [];
		return all.find((d) => d.id === s.current) ?? all[0] ?? ONE_SCREEN;
	};
	class ScreenOrientation extends Target {
		get type() {
			const b = onScreen().bounds;
			return b.width >= b.height ? "landscape-primary" : "portrait-primary";
		}
		get angle() {
			return 0;
		}
		lock() {
			return Promise.reject(new g.DOMException("The page cannot lock the screen's orientation.", "NotSupportedError"));
		}
		unlock() {}
	}
	const orientation = new ScreenOrientation();
	class Screen extends Target {
		get width() {
			return onScreen().bounds.width;
		}
		get height() {
			return onScreen().bounds.height;
		}
		get availWidth() {
			return onScreen().workArea.width;
		}
		get availHeight() {
			return onScreen().workArea.height;
		}
		get availLeft() {
			return onScreen().workArea.x;
		}
		get availTop() {
			return onScreen().workArea.y;
		}
		get colorDepth() {
			return 24;
		}
		get pixelDepth() {
			return 24;
		}
		get isExtended() {
			return (screenInfo().displays?.length ?? 1) > 1;
		}
		get orientation() {
			return orientation;
		}
	}
	g.Screen = Screen;
	g.ScreenOrientation = ScreenOrientation;
	g.screen = new Screen();
	// The window's scale, its zoom included; a page may replace it, as in
	// a browser.
	let dprSet;
	Object.defineProperty(g, "devicePixelRatio", {
		get() {
			return dprSet !== undefined ? dprSet : Number(screenInfo().dpr) || 1;
		},
		set(v) {
			dprSet = v;
		},
		configurable: true,
		enumerable: true,
	});
	const loc = { href: "https://desktop.tidal.com/", origin: "https://desktop.tidal.com", protocol: "https:", host: "desktop.tidal.com", hostname: "desktop.tidal.com", port: "", pathname: "/", search: "", hash: "", reload() {}, assign() {}, replace() {}, toString() { return this.href; } };
	g.location = loc;
	const setPath = (path) => {
		const p = String(path || "/");
		const q = p.indexOf("?");
		loc.pathname = q < 0 ? p : p.slice(0, q);
		loc.search = q < 0 ? "" : p.slice(q);
		loc.href = `${loc.origin}${loc.pathname}${loc.search}${loc.hash}`;
	};
	g.history = { pushState() {}, replaceState() {}, back() {}, forward() {}, go() {}, state: null, length: 1, scrollRestoration: "auto" };
	g.scrollTo = g.scroll = g.scrollBy = () => {};
	g.getSelection = () => selection;
	Document.prototype.getSelection = g.getSelection;

	// ---------------------------------------------------------------- fullscreen
	let fsElement = null;
	const purgeDetachedState = (root) => {
		if (!root) return;
		holdHover(root);
		const visit = (n) => {
			unhover(n);
			unpress(n);
			if (n instanceof Element) {
				if (D.openPopovers?.delete(n)) n._popoverOpen = false;
				if (D.openModals?.delete(n)) n._modal = false;
				if (focused === n) focused = null;
				if (fsElement === n) D.exitFullscreen();
				for (const c of n.childNodes) visit(c);
				if (n._shadow) for (const c of n._shadow.childNodes) visit(c);
			}
		};
		visit(root);
	};
	const fireFullscreen = (target) => {
		Promise.resolve().then(() => dispatch(target ?? doc, new g.Event("fullscreenchange", { bubbles: true })));
	};
	D.requestFullscreen = (el) => {
		touch();
		const was = fsElement;
		fsElement = el;
		try {
			L.callOp("window.fullscreen", { value: true });
		} catch {}
		if (was !== el) fireFullscreen(el);
		return Promise.resolve();
	};
	D.exitFullscreen = () => {
		if (!fsElement) return Promise.resolve();
		const was = fsElement;
		fsElement = null;
		try {
			L.callOp("window.fullscreen", { value: false });
		} catch {}
		fireFullscreen(was.isConnected ? was : doc);
		return Promise.resolve();
	};

	// ---------------------------------------------------------------- scrolling
	let scrollSeq = 0;
	let clickSeq = 0;
	// The last clicks, not only the newest: two in one turn (the player
	// bar, then the Lyrics toggle) must both reach their widgets.
	const hostClicks = [];
	D.hostClick = (key) => {
		hostClicks.push([key, ++clickSeq]);
		if (hostClicks.length > 16) hostClicks.shift();
		contentDirty();
	};
	let scrollTo = null;
	let scrollTop = null;
	const hostAnchorOf = (el) => {
		for (let n = el; n; n = n.parentNode) if (n._hostKey !== undefined) return n;
		return null;
	};
	// Scrolls asked of the plugins' own elements (in the app or a plugin
	// window's page), the newest per element, for the UI. The count starts
	// from the clock so a restarted runtime's requests are newer still.
	const nodeScrolls = new Map();
	let nodeScrollSeq = Date.now();
	const ownNode = (el) => el instanceof Element && el._hostKey === undefined && el.isConnected && vidOf(el) !== undefined;
	const askNodeScroll = (el, ask) => {
		nodeScrolls.delete(el._vid);
		nodeScrolls.set(el._vid, { id: el._vid, ...ask, seq: ++nodeScrollSeq });
		for (const id of nodeScrolls.keys()) {
			if (nodeScrolls.size <= 64) break;
			nodeScrolls.delete(id);
		}
		contentDirty();
	};
	D.nodeScrolls = () => [...nodeScrolls.values()].filter((s) => vnodes.has(s.id)).sort((a, b) => a.id - b.id);
	D.scrollIntoView = (el, opts) => {
		if (ownNode(el)) {
			const o = typeof opts === "object" && opts !== null ? opts : { block: opts === false ? "end" : "start" };
			const block = ["start", "center", "end", "nearest"].includes(o.block) ? o.block : "start";
			askNodeScroll(el, { block, smooth: o.behavior === "smooth" });
			return;
		}
		const h = hostAnchorOf(el);
		if (!h) return;
		scrollTo = [h._hostKey, ++scrollSeq];
		contentDirty();
	};
	// A scroll position asked of a host container: remembered for the UI, and
	// translated to the host row nearest the middle of the new viewport.
	D.requestScroll = (el, top) => {
		if (ownNode(el)) {
			askNodeScroll(el, { top });
			return;
		}
		const h = hostAnchorOf(el);
		if (!h) return;
		scrollTop = [h._hostKey, top, ++scrollSeq];
		const cr = rectOf(h);
		if (cr) {
			const cur = h._scroll?.[0] ?? 0;
			const center = cr[1] + cr[3] / 2 + (top - cur);
			let best = null,
				dist = Infinity;
			for (const e of descendants(h)) {
				if (e._hostKey === undefined || !e._rect || e.getAttribute("role") !== "row") continue;
				const d = Math.abs(e._rect[1] + e._rect[3] / 2 - center);
				if (d < dist) {
					dist = d;
					best = e;
				}
			}
			if (best) scrollTo = [best._hostKey, scrollSeq];
		}
		markDirty();
	};

	// ---------------------------------------------------------------- animation frames
	// Callbacks wait for the next ~16 ms frame boundary; nothing runs while
	// none are queued.
	let rafQ = new Map();
	let rafSeq = 1;
	let rafArmed = false;
	let frameAnchor = 0;
	// Frames at ~60 Hz while they change something (the document, a style,
	// a canvas); after IDLE_AFTER frames in a row that changed nothing (a loop
	// waiting for its next step, a sleeping sprite), ~10 Hz until one does
	// again or the user acts. Tidalfast repaints only on change, so an idle
	// loop at full rate would cost CPU for no visible frame.
	const FRAME_MS = 1000 / 60;
	const IDLE_FRAME_MS = 100;
	const IDLE_AFTER = 10;
	// While the window is in the background (not focused), animations that
	// change every frame (spinning covers, visualisers) run at ~30 Hz;
	// loops that change now and then (oneko's sleeping cat flips a sprite
	// every few steps) and idle ones run at ~4 Hz, so a sprite's change
	// does not bring back a fast loop.
	const BACKGROUND_FRAME_MS = 1000 / 30;
	const BACKGROUND_IDLE_MS = 250;
	const BACKGROUND_STEADY = 3;
	let lastFrameEvery = FRAME_MS;
	let idleFrames = 0;
	// Frames in a row that changed something.
	let busyFrames = 0;
	D.wakeFrames = () => {
		idleFrames = 0;
	};
	if (g.__canvas) {
		if (typeof g.__canvas.publish === "function") {
			const f = g.__canvas.publish;
			g.__canvas.publish = (...a) => {
				const r = f(...a);
				if (r !== false) frameWork++;
				return r;
			};
		}
		if (typeof g.__canvas.glPublish === "function") {
			const f = g.__canvas.glPublish;
			g.__canvas.glPublish = (...a) => {
				const r = f(...a);
				if (r === -1) return 0;
				frameWork++;
				return r;
			};
		}
	}
	const armFrame = () => {
		if (rafArmed || L.hidden || !rafQ.size) return;
		rafArmed = true;
		const idle = idleFrames >= IDLE_AFTER;
		const every = L.unfocused ? (busyFrames >= BACKGROUND_STEADY ? BACKGROUND_FRAME_MS : BACKGROUND_IDLE_MS) : idle ? IDLE_FRAME_MS : FRAME_MS;
		lastFrameEvery = every;
		const now = g.performance.now();
		const delay = every >= IDLE_FRAME_MS ? every : frameAnchor > 0 ? Math.max(0, Math.round(frameAnchor + every - now)) : 0;
		L.internalTimeout(runFrame, delay);
	};
	const runFrame = () => {
		rafArmed = false;
		// A hidden window draws no frames: callbacks wait until it shows.
		if (L.hidden) return;
		const t = g.performance.now();
		// Advance the cadence anchor for active animations without bursting
		// after a stall; idle loops always measure their full sleep from now.
		frameAnchor = frameAnchor > 0 && lastFrameEvery < IDLE_FRAME_MS && t - frameAnchor <= lastFrameEvery * 2 ? frameAnchor + lastFrameEvery : t;
		const q = rafQ;
		rafQ = new Map();
		const work = frameWork;
		inFrame = true;
		for (const { cb, plugin } of q.values()) {
			const prev = L.running;
			L.running = plugin;
			if (L.turn !== plugin) L.turn = undefined;
			try {
				cb(t);
			} catch (err) {
				L.reportError(err);
			} finally {
				L.running = prev;
			}
		}
		inFrame = false;
		// The frame's style and canvas passes run right after its callbacks so
		// canvas draws publish inside the frame and count toward frameWork.
		if (fresh.size) D.styleTick();
		L.media?.flush?.();
		// A single isolated change from an already-idle loop (such as a slow
		// sleeping sprite flip) probes one 60 Hz frame: if the next frame also
		// changes something it enters full-rate cadence, otherwise it returns
		// straight to idle instead of burning IDLE_AFTER empty frames at 60 Hz.
		const worked = frameWork !== work;
		busyFrames = worked ? busyFrames + 1 : 0;
		idleFrames = worked ? (idleFrames >= IDLE_AFTER ? IDLE_AFTER - 1 : 0) : idleFrames + 1;
		armFrame();
	};
	let inFrame = false;
	g.requestAnimationFrame = (cb) => {
		const id = rafSeq++;
		rafQ.set(id, { cb, plugin: L.currentPlugin() });
		if (!inFrame) armFrame();
		return id;
	};
	// The window was hidden or shown (Msg::Hidden): document visibility,
	// `visibilitychange`, paused animation frames, throttled plugin timers.
	D.setHidden = (hidden) => {
		hidden = !!hidden;
		if (hidden === L.hidden) return;
		L.setTimersHidden(hidden);
		const doc = g.document;
		doc.hidden = hidden;
		doc.visibilityState = hidden ? "hidden" : "visible";
		try {
			doc.dispatchEvent(new g.Event("visibilitychange"));
		} catch (err) {
			L.reportError(err);
		}
		armFrame();
	};
	D.setFocused = (focused) => {
		L.unfocused = !focused;
	};
	g.cancelAnimationFrame = (id) => rafQ.delete(id);
	g.webkitRequestAnimationFrame = g.requestAnimationFrame;
	D.rafPending = () => rafQ.size;

	// ---------------------------------------------------------------- resize / intersection observers
	const sizeObservers = new Set();
	// An element's box without its borders and paddings, placed in it.
	const contentRect = (el, { width, height }) => {
		const style = width || height ? g.getComputedStyle(el) : null;
		const px = (k) => (style && parseFloat(style.getPropertyValue(k))) || 0;
		const [t, r, b, l] = ["top", "right", "bottom", "left"].map((side) => px(`padding-${side}`));
		const line = (side) => px(`border-${side}-width`);
		return new g.DOMRectReadOnly(l, t, Math.max(0, width - l - r - line("left") - line("right")), Math.max(0, height - t - b - line("top") - line("bottom")));
	};
	class ResizeObserverEntry {
		constructor(target, rect) {
			const size = (width, height) => Object.freeze([{ inlineSize: width, blockSize: height }]);
			this.target = target;
			this.contentRect = contentRect(target, rect);
			this.borderBoxSize = size(rect.width, rect.height);
			this.contentBoxSize = this.devicePixelContentBoxSize = size(this.contentRect.width, this.contentRect.height);
		}
	}
	g.ResizeObserverEntry = ResizeObserverEntry;
	class IntersectionObserverEntry {
		constructor(init) {
			Object.assign(this, init);
		}
	}
	g.IntersectionObserverEntry = IntersectionObserverEntry;
	class ResizeObserver {
		constructor(cb) {
			this._cb = cb;
			this._t = new Map();
			setOwner(this, L.currentPlugin());
		}
		observe(el) {
			touch(el);
			// Already observed: nothing new, as in a browser (tidal-genres
			// observes every row again after each change on the page).
			if (this._t.has(el)) return;
			this._t.set(el, null);
			sizeObservers.add(this);
			// Its first report comes with the next flush; no style changed.
			contentDirty();
		}
		unobserve(el) {
			this._t.delete(el);
		}
		disconnect() {
			this._t.clear();
			sizeObservers.delete(this);
		}
		_check() {
			const entries = [];
			for (const [el, last] of this._t) {
				const r = el._laidRect();
				const sig = `${r.width}x${r.height}`;
				if (sig === last) continue;
				this._t.set(el, sig);
				entries.push(new ResizeObserverEntry(el, r));
			}
			if (entries.length)
				try {
					runAs(ownerOf(this), () => this._cb.call(this, entries, this));
				} catch (err) {
					L.reportError(err);
				}
		}
	}
	const parseRootMargin = (raw) => {
		const s = String(raw ?? "0px").trim();
		if (!s) return [[0, false], [0, false], [0, false], [0, false]];
		const tokens = s.split(/\s+/);
		if (tokens.length > 4) return [[0, false], [0, false], [0, false], [0, false]];
		const parsed = [];
		for (const tok of tokens) {
			if (tok === "0") {
				parsed.push([0, false]);
				continue;
			}
			const m = /^([+-]?(?:\d+\.?\d*|\.\d+))(px|%)$/i.exec(tok);
			if (!m) return [[0, false], [0, false], [0, false], [0, false]];
			parsed.push([parseFloat(m[1]), m[2] === "%"]);
		}
		const [t, r = t, b = t, l = r] = parsed;
		return [t, r, b, l];
	};
	class IntersectionObserver {
		constructor(cb, opts = {}) {
			this._cb = cb;
			this._t = new Map();
			this.root = opts.root ?? null;
			this._margin = parseRootMargin(opts.rootMargin);
			this.rootMargin = this._margin.map(([n, percent]) => `${n}${percent ? "%" : "px"}`).join(" ");
			const th = opts.threshold ?? 0;
			this.thresholds = Array.isArray(th) ? th : [th];
			setOwner(this, L.currentPlugin());
		}
		observe(el) {
			touch(el);
			// Already observed: nothing new, as in a browser (tidal-genres
			// observes every row again after each change on the page).
			if (this._t.has(el)) return;
			this._t.set(el, null);
			sizeObservers.add(this);
			// Its first report comes with the next flush; no style changed.
			contentDirty();
		}
		unobserve(el) {
			this._t.delete(el);
		}
		disconnect() {
			this._t.clear();
			sizeObservers.delete(this);
		}
		takeRecords() {
			return [];
		}
		_check() {
			const base = this.root ? this.root.getBoundingClientRect() : rectObj([0, 0, g.innerWidth, g.innerHeight]);
			const [mt, mr, mb, ml] = this._margin;
			const top = base.top - (mt[1] ? (base.height * mt[0]) / 100 : mt[0]);
			const right = base.right + (mr[1] ? (base.width * mr[0]) / 100 : mr[0]);
			const bottom = base.bottom + (mb[1] ? (base.height * mb[0]) / 100 : mb[0]);
			const left = base.left - (ml[1] ? (base.width * ml[0]) / 100 : ml[0]);
			const rr = rectObj([left, top, Math.max(0, right - left), Math.max(0, bottom - top)]);
			const entries = [];
			for (const [el, last] of this._t) {
				const r = el.getBoundingClientRect();
				const connected = el.isConnected && !el._pluginRemoved;
				const ix = Math.max(0, Math.min(r.right, rr.right) - Math.max(r.left, rr.left));
				const iy = Math.max(0, Math.min(r.bottom, rr.bottom) - Math.max(r.top, rr.top));
				const area = r.width * r.height;
				const ratio = connected && area > 0 ? (ix * iy) / area : 0;
				const inter = connected && area > 0 && ix * iy > 0;
				const bucket = this.thresholds.filter((t) => ratio >= t && (t > 0 || inter)).length;
				const sig = `${inter}:${bucket}`;
				if (sig === last) continue;
				this._t.set(el, sig);
				entries.push(new IntersectionObserverEntry({ target: el, isIntersecting: inter, intersectionRatio: ratio, boundingClientRect: r, rootBounds: rr, intersectionRect: rectObj([Math.max(r.left, rr.left), Math.max(r.top, rr.top), ix, iy]), time: g.performance.now(), isVisible: inter }));
			}
			if (entries.length)
				try {
					runAs(ownerOf(this), () => this._cb.call(this, entries, this));
				} catch (err) {
					L.reportError(err);
				}
		}
	}
	g.ResizeObserver = ResizeObserver;
	g.IntersectionObserver = IntersectionObserver;
	const checkGeometry = () => {
		const busy = layoutBusy;
		layoutBusy = true;
		try {
			for (const o of [...sizeObservers]) o._check();
		} finally {
			layoutBusy = busy;
		}
	};

	// ---------------------------------------------------------------- forced layout
	// A browser lays the page out when a script reads a box after changing
	// a style. Here the UI lays it out: once an overlay that can move boxes
	// went out (`dom.overlay` says so), the first read of a box waits for
	// the UI's tree laid out from it, on the UI's frame that draws it
	// (`layout.rs`), so a plugin that measures after its change
	// (radiant-lyrics hangs its menu under its widened Lyrics tab 200 ms
	// after the click) reads the new box. One wait per change, none while
	// the window is hidden, and none at all while nothing changed.
	let boxesPending = false;
	let layoutBusy = false;
	// The least time the UI gets to start drawing the change.
	const LAYOUT_WAIT_MS = 64;
	const forceLayout = () => {
		if (layoutBusy || reconciling || L.hidden) return;
		// The change is not out yet (the overlay goes at most every 33 ms):
		// out with it now, as a browser works out styles on such a read.
		if (layoutDirty && dirty && !inFrame) {
			layoutBusy = true;
			try {
				D.flush();
			} finally {
				layoutBusy = false;
			}
		}
		if (!boxesPending) return;
		boxesPending = false;
		let tree = null;
		const t0 = L.stat ? Date.now() : 0;
		try {
			tree = L.callOp("dom.wait_layout", { ms: LAYOUT_WAIT_MS });
			if (tree) tree = received(tree);
		} catch (err) {
			L.reportError(err);
		}
		if (L.stat) L.stat(tree ? "layout wait" : "layout wait, no tree", t0);
		if (tree) layoutSync(tree);
	};
	// A layout read takes the boxes of the tree laid out with the change;
	// the rest of that tree (TIDAL's elements that went or came, their
	// attributes and words) is reconciled after the running task, as
	// Chromium answers a read without running TIDAL's render: a script
	// never sees the page change under it within one task (a walk that
	// reads each element's look met a row's cell cut from its row, its
	// plugin child at the root of a detached subtree). A newer tree from
	// the app replaces it.
	let laterTree = null;
	const layoutSync = (tree) => {
		for (const n of tree.nodes ?? []) {
			const el = n?.key ? hosts.get(n.key) : undefined;
			if (!el) continue;
			el._rect = Array.isArray(n.rect) ? n.rect : null;
			el._scroll = Array.isArray(n.scroll) ? n.scroll : null;
			if (el._scroll) el._scrollTop = undefined;
		}
		for (const [id, r] of tree.node_rects ?? []) {
			const el = vnodes.get(Number(id));
			if (el && Array.isArray(r) && r.length === 4) el._rect = r.map(Number);
		}
		movedHosts = new Map(tree.moved);
		const first = laterTree === null;
		laterTree = tree;
		if (first)
			L.internalTimeout(() => {
				const t = laterTree;
				laterTree = null;
				// Observers and `resize` hear of it as of a frame.
				if (t) sync(t, true);
			}, 0);
	};

	// ---------------------------------------------------------------- unload hygiene
	// A plugin's observers, frame callbacks and listeners go with it.
	const dropPlugin = (plugin) => {
		for (const o of [...observers]) if (ownerOf(o) === plugin) o.disconnect();
		for (const o of [...sizeObservers]) if (ownerOf(o) === plugin) o.disconnect();
		for (const [id, r] of rafQ) if (r.plugin === plugin) rafQ.delete(id);
		const strip = (t) => {
			if (t._onBy) {
				for (const type of Object.keys(t._onBy)) {
					const rec = t._onBy[type];
					if (!rec?.stack || !dropStackPlugin(rec.stack, plugin)) continue;
					const top = calls.of(rec.stack.at(-1));
					const nextFn = top ? top.cb : rec.base;
					const nextPlugin = top?.plugin;
					if (!rec.stack.length) delete t._onBy[type];
					(t._on ??= {})[type] = nextFn;
					const ls = (t._ls ??= new Map());
					if (nextFn) {
						if (!t._onRec?.[type]) {
							t._onRec ??= {};
							const entry = { capture: false, once: false, passive: false, plugin: nextPlugin };
							t._onRec[type] = entry;
							if (!ls.has(type)) ls.set(type, []);
							ls.get(type).push(entry);
						} else {
							t._onRec[type].plugin = nextPlugin;
						}
						handles(t._onRec[type], nextFn, nextPlugin);
						listensChanged();
					} else if (t._onRec?.[type]) {
						const arr = ls.get(type);
						const idx = arr ? arr.indexOf(t._onRec[type]) : -1;
						if (idx >= 0) {
							arr[idx].removed = true;
							arr.splice(idx, 1);
							if (!arr.length) ls.delete(type);
						}
						delete t._onRec[type];
						listensChanged();
					}
				}
			}
			if (t._on) {
				for (const type of Object.keys(t._on)) {
					if (t._onRec?.[type]?.plugin === plugin) {
						t._on[type] = null;
						const rec = t._onRec[type];
						const arr = t._ls?.get(type);
						const idx = arr ? arr.indexOf(rec) : -1;
						if (idx >= 0) {
							arr[idx].removed = true;
							arr.splice(idx, 1);
							if (!arr.length) t._ls.delete(type);
						}
						delete t._onRec[type];
						listensChanged();
					}
				}
			}
			if (!t._ls) return;
			for (const [type, arr] of t._ls) {
				const keep = arr.filter((l) => l.plugin !== plugin);
				if (keep.length !== arr.length) {
					keep.length ? t._ls.set(type, keep) : t._ls.delete(type);
					listensChanged();
				}
			}
		};
		strip(winTarget);
		strip(doc);
		const dropInTree = (root) => {
			for (const e of descendants(root)) strip(e);
			// Elements (and <style> sheets) and text it added and did not take away.
			const left = [];
			for (const e of descendants(root)) {
				if (e._by === plugin) left.push(e);
				else for (const c of e.childNodes) if (!(c instanceof Element) && c._by === plugin) left.push(c);
			}
			for (const e of left) e.parentNode?._detach(e);
		};
		dropInTree(doc);
		for (const sr of shadowRoots) {
			strip(sr);
			dropInTree(sr);
		}
		// Revert host-element mutations (inline styles, classes, attributes,
		// text overrides, removed/moved host anchors) made by this plugin,
		// preserving any remaining active plugin's entry underneath on the stack.
		let hostReverted = false;
		let movedDirty = false;
		const revertHost = (el) => {
			if (!el) return;
			if (el._styleBy?.size) {
				let styleReverted = false;
				for (const [prop, rec] of [...el._styleBy]) {
					if (!dropStackPlugin(rec.stack, plugin)) continue;
					const nextVal = rec.stack.length ? rec.stack[rec.stack.length - 1].val : rec.base;
					if (!rec.stack.length) el._styleBy.delete(prop);
					if (nextVal && !el._style) el._style = new CSSStyleDeclaration(el);
					if (el._style) {
						el._style._own();
						if (nextVal) el._style._m.set(prop, { value: nextVal.value, important: nextVal.important });
						else el._style._m.delete(prop);
					}
					styleReverted = true;
				}
				if (styleReverted) {
					el._styleSync = true;
					const text = el._style?.cssText ?? "";
					if (text) el._attrs.set("style", text);
					else el._attrs.delete("style");
					el._styleSync = false;
					if (!el._styleBy.size) el._pluginStyle = false;
					restyled.add(el);
					styleGen++;
					el._ovMemo = null;
					hostReverted = true;
				}
			}
			if (el._classBy?.size) {
				const cur = (el._attrs.get("class") ?? "").split(/\s+/).filter(Boolean);
				const hostCls = (el._hostAttrs?.get("class") ?? "").split(/\s+/).filter(Boolean);
				let next = cur;
				let clsReverted = false;
				for (const [c, rec] of [...el._classBy]) {
					if (!dropStackPlugin(rec.stack, plugin)) continue;
					const want = rec.stack.length ? rec.stack[rec.stack.length - 1].val : (el._hostAttrs ? hostCls.includes(c) : rec.base);
					if (!rec.stack.length) el._classBy.delete(c);
					const has = next.includes(c);
					if (want && !has) {
						next.push(c);
						clsReverted = true;
					} else if (!want && has) {
						next = next.filter((x) => x !== c);
						clsReverted = true;
					}
				}
				if (clsReverted) {
					const joined = next.join(" ");
					if (joined || el._hostAttrs?.has("class")) el._setAttr("class", joined);
					else el._removeAttr("class");
					el._ovMemo = null;
					hostReverted = true;
				}
			}
			if (el._attrBy?.size) {
				for (const [k, rec] of [...el._attrBy]) {
					if (!dropStackPlugin(rec.stack, plugin)) continue;
					if (rec.stack.length) {
						const top = rec.stack[rec.stack.length - 1].val;
						if (top !== null) {
							if (el._hostKey !== undefined) (el._pluginAttrs ??= new Set()).add(k);
							el._setAttr(k, top);
						} else {
							el._pluginAttrs?.delete(k);
							el._removeAttr(k);
						}
					} else {
						el._attrBy.delete(k);
						el._pluginAttrs?.delete(k);
						if (el._hostAttrs?.has(k)) el._setAttr(k, el._hostAttrs.get(k));
						else if (rec.base !== null) el._setAttr(k, rec.base);
						else el._removeAttr(k);
					}
					el._ovMemo = null;
					hostReverted = true;
				}
			}
			if (el._textBy && dropStackPlugin(el._textBy.stack, plugin)) {
				const prevRec = reconciling;
				reconciling = true;
				try {
					if (el._textBy.stack.length) {
						const top = el._textBy.stack[el._textBy.stack.length - 1].val;
						for (const c of [...el.childNodes]) if (c instanceof Text && c !== el._hostText) el._detach(c);
						if (el._hostText) {
							el._hostText._data = top;
							if (el._hostText.parentNode !== el) el.insertBefore(el._hostText, el.firstChild);
						} else {
							const t = new Text(top);
							el.insertBefore(t, el.firstChild);
						}
						el._textTouched = true;
					} else {
						const baseText = el._hostTextVal ?? el._textBy.base ?? null;
						el._textTouched = false;
						el._textBy = undefined;
						for (const c of [...el.childNodes]) if (c instanceof Text && c !== el._hostText) el._detach(c);
						if (baseText !== null) {
							if (!el._hostText) el._hostText = new Text(baseText);
							else el._hostText._data = baseText;
							if (el._hostText.parentNode !== el) el.insertBefore(el._hostText, el.firstChild);
						}
					}
				} finally {
					reconciling = prevRec;
				}
				el._ovMemo = null;
				hostReverted = true;
			}
			if (el._removedBy?.length) {
				const idx = el._removedBy.indexOf(plugin);
				if (idx >= 0) {
					el._removedBy.splice(idx, 1);
					if (!el._removedBy.length) {
						el._removedBy = null;
						if (el._pluginRemoved) {
							el._pluginRemoved = false;
							if (!el.parentNode && el._hostParent?.isConnected) {
								const prevRec = reconciling;
								reconciling = true;
								try {
									el._hostParent.appendChild(el);
								} finally {
									reconciling = prevRec;
								}
							}
							el._ovMemo = null;
							hostReverted = true;
						}
					}
				}
			}
			if (el._movedBy?.length && dropStackPlugin(el._movedBy, plugin)) {
				movedDirty = true;
				const prevRec = reconciling;
				reconciling = true;
				try {
					const top = el._movedBy.length ? el._movedBy[el._movedBy.length - 1].val : null;
					if (top && top.isConnected) {
						if (el.parentNode !== top) top.appendChild(el);
					} else {
						el._pluginMoved = false;
						el._movedBy = null;
						if (el._hostParent?.isConnected && el.parentNode !== el._hostParent) {
							el._hostParent.appendChild(el);
						}
					}
				} finally {
					reconciling = prevRec;
				}
				el._ovMemo = null;
				hostReverted = true;
			}
		};
		revertHost(html);
		revertHost(body);
		revertHost(wimp);
		for (const el of hosts.values()) revertHost(el);
		if (movedDirty) {
			hasMovedHost = false;
			for (const el of hosts.values()) {
				if (el._pluginMoved) {
					hasMovedHost = true;
					break;
				}
			}
		}
		if (hostReverted) {
			domGen++;
			bumpHost();
			cssChanged();
		}
		// Fonts and adoptedStyleSheets added by this plugin.
		let fontsGone = false;
		for (const f of [...fontSet])
			if (f?._by === plugin) {
				fontSet.delete(f);
				fontsGone = true;
			}
		if (fontsGone) markDirty();
		let sheetsGone = false;
		if (doc._adopted?.length) {
			const keep = doc._adopted.filter((s) => s?._by !== plugin);
			if (keep.length !== doc._adopted.length) {
				doc._adopted = wrapAdopted(doc, keep);
				sheetsGone = true;
			}
		}
		for (const sr of shadowRoots) {
			if (!sr._adopted?.length) continue;
			const keep = sr._adopted.filter((s) => s?._by !== plugin);
			if (keep.length !== sr._adopted.length) {
				sr._adopted = wrapAdopted(sr, keep);
				if (sr.isConnected) sheetsGone = true;
			}
		}
		if (sheetsGone) cssChanged();
	};
	L.domFlagReset = (plugin) => {
		flagged.delete(plugin);
		dropPlugin(plugin);
	};

	// ---------------------------------------------------------------- host tree reconcile
	const hosts = new Map();
	D.hosts = hosts;
	const classDiff = (el, prev, next) => {
		const p = prev.split(/\s+/).filter(Boolean);
		const n = next.split(/\s+/).filter(Boolean);
		const cur = (el._attrs.get("class") ?? "").split(/\s+/).filter(Boolean);
		// Host classes first (in host order), then what plugins added.
		const extra = cur.filter((c) => !p.includes(c) && !n.includes(c));
		const removedByPlugin = p.filter((c) => !cur.includes(c));
		const out = [...n.filter((c) => !removedByPlugin.includes(c) || !p.includes(c)), ...extra];
		const v = [...new Set(out)].join(" ");
		if (v !== (el._attrs.get("class") ?? "")) el._setAttr("class", v);
	};
	// A tree as the app sends it (`HostTree::wire`): a node as it was in the
	// tree before comes as its key and box, and is that node again here with
	// its new box. A key the tree before did not have cannot come so; if it
	// does, the call fails and the app sends the next tree whole.
	let lastNodes = new Map();
	const received = (tree) => {
		const nodes = tree.nodes ?? [];
		const next = new Map();
		for (let i = 0; i < nodes.length; i++) {
			let n = nodes[i];
			if (n?.same) {
				const o = lastNodes.get(n.key);
				if (!o) throw new Error(`host tree: ${n.key} came as before without a tree before it`);
				n = nodes[i] = { key: o.key, parent: o.parent, tag: o.tag, attrs: o.attrs, text: o.text, value: o.value, stand_in: o.stand_in, rect: n.rect, scroll: n.scroll };
			}
			if (n?.key !== undefined && !next.has(n.key)) next.set(n.key, n);
		}
		lastNodes = next;
		return tree;
	};
	// Whether two trees gave an element the same attributes, in order.
	const sameAttrs = (a, b) => {
		if (a === b) return true;
		if (a === undefined || a.length !== b.length) return false;
		for (let i = 0; i < a.length; i++) if (a[i]?.[0] !== b[i]?.[0] || a[i]?.[1] !== b[i]?.[1]) return false;
		return true;
	};
	// A sample of the app's goes beside `parent`'s children (`allKids`).
	const putAside = (el, parent) => {
		if (el.parentNode === parent) return;
		takeOut(el);
		(parent._aside ??= []).push(el);
		el.parentNode = parent;
		markStructDirty(el);
	};
	// An element of the app's leaves the page.
	const takeOut = (el) => {
		if (!el._isAside) return el.remove();
		const beside = el.parentNode?._aside;
		if (!beside) return;
		beside.splice(beside.indexOf(el), 1);
		el.parentNode = null;
		markStructDirty(null);
	};
	// Count of anchor trees received, so waits for TIDAL's elements can tell
	// whether the app has drawn since they began.
	let syncs = 0;
	D.syncCount = () => syncs;
	const sync = (tree, forced) => {
		// The app's newer tree supersedes one a layout read left for later.
		laterTree = null;
		syncs++;
		reconciling = true;
		let resized = false;
		let hostDomChanged = false;
		try {
			const [w, h] = tree.viewport ?? [];
			if (w > 0 && h > 0 && (w !== g.innerWidth || h !== g.innerHeight)) {
				g.innerWidth = g.outerWidth = w;
				g.innerHeight = g.outerHeight = h;
				resized = true;
			}
			// `prefers-color-scheme` follows the app's Light/Dark choice.
			const scheme = tree.light ? "light" : "dark";
			if (scheme !== D.colorScheme) {
				D.colorScheme = scheme;
				L.syncMuiThemePolarity?.(!!tree.light);
				resized = true;
			}
			// `prefers-reduced-motion` follows the desktop, as the app does.
			const reduce = !!tree.reduced_motion;
			if (reduce !== !!D.reducedMotion) {
				D.reducedMotion = reduce;
				resized = true;
			}
			if (!L.page && typeof tree.path === "string" && (tree.path !== loc.pathname + loc.search || !synced)) {
				setPath(tree.path);
				pageChanged = true;
			}
			if (resized || pageChanged || !synced) hostDomChanged = true;
			synced = true;
			// What went leaves whole, as React unmounts a subtree: only its
			// top element is taken from its parent, the rest stays inside it
			// (a plugin holding a row that went still finds its cells, and a
			// badge in a cell its row; an observer hears of the top alone).
			const letGo = (gone) => {
				if (gone.size) hostDomChanged = true;
				for (const [el, k] of gone) {
					hosts.delete(k);
					if (el.parentNode && !el._pluginMoved && !gone.has(el.parentNode)) takeOut(el);
				}
				for (const el of gone.keys()) {
					el._hostKey = undefined;
					if (el.parentNode && !(el._inInjSelf > 0) && !(el.parentNode instanceof Element && (SKIP.has(el.parentNode.localName) || el.parentNode._sprite)) && !SKIP.has(el.localName) && !el._sprite && el !== html && el !== body && el !== wimp) {
						el._inInjSelf = 1;
						for (let p = el.parentNode; p; p = parentUp(p)) p._injCount = (p._injCount ?? 0) + 1;
						bumpInjVer(el);
					}
				}
			};
			// Another context menu opened: its elements are new ones, not the
			// last one's with what plugins did to them.
			const menu = tree.menu ?? 0;
			if (menu !== menuOpen) {
				menuClosed = menuOpen !== 0;
				menuOpen = menu;
				const old = new Map();
				for (const [k, el] of hosts) if (k.startsWith("contextmenu")) old.set(el, k);
				letGo(old);
			}
			const seen = new Set();
			const order = new Map();
			for (const n of tree.nodes ?? []) {
				if (!n?.key || seen.has(n.key)) continue;
				const parent = n.parent === undefined || n.parent === null ? wimp : hosts.get(n.parent);
				if (!parent || !seen.has(n.parent ?? "") && parent !== wimp) continue;
				seen.add(n.key);
				const tag = String(n.tag || "div");
				let el = hosts.get(n.key);
				const aside = !!n.stand_in;
				if (el && (el.localName.toLowerCase() !== tag.toLowerCase() || el._isAside !== aside)) {
					hostDomChanged = true;
					takeOut(el);
					hosts.delete(n.key);
					el = undefined;
				}
				// Most elements come with the attributes they came with last
				// time (every element of the page, about thirty times a second
				// while a list scrolls): nothing to compare or apply then.
				const raw = n.attrs ?? [];
				const same = !!el && sameAttrs(el._hostRaw, raw);
				// TIDAL renders a new page element when the page changes, so
				// plugins that observe pages see them arrive.
				const pid = same ? el._hostPid : raw.find(([k]) => String(k).toLowerCase() === "data-track--page-id")?.[1];
				const was = el?._hostAttrs?.get("data-track--page-id");
				if (el && pid !== undefined && was !== undefined && String(pid) !== was) {
					hostDomChanged = true;
					el.remove();
					hosts.delete(n.key);
					el = undefined;
				}
				const fresh = !el;
				if (fresh) {
					hostDomChanged = true;
					el = createEl(tag, tag === "svg" ? SVG_NS : undefined);
					el._hostKey = n.key;
					el._hostAttrs = new Map();
					el._isAside = aside;
					hosts.set(n.key, el);
				}
				el._hostParent = parent;
				el._standIn = aside || !!parent._standIn;
				// attributes: apply what the host changed since last time
				if (fresh || !same) {
					hostDomChanged = true;
					const next = new Map(raw.map(([k, v]) => [String(k).toLowerCase(), String(v)]));
					const prev = el._hostAttrs;
					for (const [k, v] of next) {
						if (!fresh && prev.get(k) === v) continue;
						if (k === "class") classDiff(el, prev.get(k) ?? "", v);
						else el._setAttr(k, String(v));
					}
					for (const [k] of prev) if (!next.has(k)) k === "class" ? classDiff(el, prev.get(k), "") : el._removeAttr(k);
					el._hostAttrs = next;
					noteHostVocab(next);
					el._hostRaw = raw;
					el._hostPid = pid;
				}
				// own text
				const text = n.text ?? null;
				if (text !== (el._hostTextVal ?? null) || fresh) {
					hostDomChanged = true;
					el._hostTextVal = text;
					if (text === null) {
						if (el._hostText?.parentNode === el) el._detach(el._hostText);
						el._hostText = null;
					} else if (el._hostText) el._hostText.data = text;
					else {
						el._hostText = new Text(text);
						if (!el._textTouched) el.insertBefore(el._hostText, el.firstChild);
					}
				}
				el._rect = Array.isArray(n.rect) ? n.rect : null;
				el._scroll = Array.isArray(n.scroll) ? n.scroll : null;
				if (el._scroll) el._scrollTop = undefined;
				const value = n.value ?? undefined;
				if (value !== el._hostValue) {
					hostDomChanged = true;
					el._hostValue = value;
					el._value = undefined;
				}
				if (aside) {
					putAside(el, parent);
					continue;
				}
				if (!order.has(parent)) order.set(parent, []);
				order.get(parent).push(el);
			}
			const gone = new Map();
			for (const [k, el] of hosts) if (!seen.has(k)) gone.set(el, k);
			letGo(gone);
			// placement: host children in tree order; plugin nodes keep their spot.
			// The deepest parents first, as React commits a new subtree: it is
			// put together while detached and goes in as one node, so a new
			// page is one mutation record with its root (TIDAL's), not one per
			// element (an observer that scans the page for every added node
			// scanned it hundreds of times). A parent's entry comes before its
			// descendants' (`order` is filled in tree order), so backwards is
			// deepest first.
			for (const [parent, want] of [...order].reverse()) {
				const kids = parent.childNodes;
				let scan = 0;
				for (const el of want) {
					if (el._pluginRemoved || (el._pluginMoved && el.parentNode !== parent)) continue;
					let nextIdx = -1;
					for (let i = scan; i < kids.length; i++) {
						const k = kids[i];
						if (k._hostKey !== undefined && k._hostParent === parent) {
							nextIdx = i;
							break;
						}
					}
					if (nextIdx >= 0 && kids[nextIdx] === el) {
						scan = nextIdx + 1;
						continue;
					}
					hostDomChanged = true;
					const ref = nextIdx >= 0 ? kids[nextIdx] : null;
					parent.insertBefore(el, ref);
					el._pluginMoved = false;
					if (ref !== null && kids[nextIdx] === el) scan = nextIdx + 1;
					else if (ref === null && kids[kids.length - 1] === el) scan = kids.length;
					else {
						const pos = kids.indexOf(el);
						if (pos >= 0) scan = pos + 1;
					}
				}
			}
		} finally {
			reconciling = false;
			if (hostDomChanged) bumpHost();
		}
		// Where the UI drew the plugin elements scripts read the boxes of.
		for (const [id, r] of tree.node_rects ?? []) {
			const el = vnodes.get(Number(id));
			if (el && Array.isArray(r) && r.length === 4) el._rect = r.map(Number);
		}
		movedHosts = new Map(tree.moved);
		const after = () => {
			if (resized) dispatch(winTarget, new g.Event("resize"));
			checkGeometry();
			// Structure, class and attribute changes marked the overlay while
			// they were applied; a new viewport or colour scheme can change
			// what @media rules match.
			if (resized) markDirty();
		};
		if (forced) Promise.resolve().then(after);
		else after();
		// The open context menu is gone (`contextMenu/CLOSE`, as TIDAL
		// dispatches however it closes).
		if (menuClosed) {
			menuClosed = false;
			Promise.resolve().then(() => L.contextMenuClosed?.());
		}
		// TIDAL announces each rendered page; DOM plugins hook their elements then.
		if (pageChanged) {
			pageChanged = false;
			const pageId = doc.querySelector("[data-track--page-id]")?.getAttribute("data-track--page-id") ?? (loc.pathname.split("/")[1] || "home");
			Promise.resolve().then(() => {
				try {
					L.hostDispatch?.("page/SET_PAGE_ID", JSON.stringify({ pageId }));
				} catch (err) {
					L.reportError(err);
				}
			});
		}
	};
	let synced = false;
	let pageChanged = false;
	// The open context menu's number (`HostTree::menu`), 0 with none open.
	let menuOpen = 0;
	let menuClosed = false;
	D.sync = sync;

	// ---------------------------------------------------------------- input from the UI
	const eventFor = (type, data) => {
		const d = data && typeof data === "object" ? data : {};
		const noBubble = /^(mouseenter|mouseleave|pointerenter|pointerleave|focus|blur|scroll|resize|load|error)$/.test(type);
		const init = { view: g, ...d, bubbles: !noBubble, cancelable: !/^(scroll|resize|focus|blur|focusin|focusout|input|change|search|select|selectionchange|mouseenter|mouseleave|pointerenter|pointerleave)$/.test(type), composed: !/^(change|select|scroll|scrollend|resize|load|error|toggle|mouseenter|mouseleave|pointerenter|pointerleave)$/.test(type) };
		if (/^key/.test(type)) {
			init.keyCode ??= keyCodeOf(init.key);
			init.which ??= init.keyCode;
		}
		if (/^pointer/.test(type)) {
			init.pointerId ??= 1;
			init.pointerType ??= "mouse";
			init.isPrimary ??= true;
		}
		let ev;
		if (type === "wheel") ev = new WheelEvent(type, init);
		else if (/^key/.test(type)) ev = new KeyboardEvent(type, init);
		else if (/^(click|dblclick|contextmenu|auxclick|mouse)/.test(type)) ev = new MouseEvent(type, init);
		else if (/^pointer/.test(type)) ev = new g.PointerEvent(type, init);
		else if (type === "focus" || type === "blur" || type === "focusin" || type === "focusout") ev = new FocusEvent(type, init);
		else if (type === "input" || type === "beforeinput") ev = new InputEvent(type, init);
		// The UI's transition and animation events: `propertyName`,
		// `animationName`, `elapsedTime` as the event's own fields; they
		// bubble and cannot be cancelled, as in Chromium.
		else if (/^transition(run|start|end|cancel)$/.test(type)) ev = new g.TransitionEvent(type, { ...init, cancelable: false });
		else if (/^animation(start|iteration|end|cancel)$/.test(type)) ev = new g.AnimationEvent(type, { ...init, cancelable: false });
		else if (type === "drop" || type === "dragover" || type === "dragenter") {
			// Files dropped on the window: [{ name, type, b64 }] become File objects.
			const files = (d.files ?? []).map((f) => {
				const bin = g.atob(f.b64 ?? "");
				const bytes = new Uint8Array(bin.length);
				for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
				return new g.File([bytes], f.name ?? "", { type: f.type ?? "" });
			});
			const items = files.map((file) => ({ kind: "file", type: file.type, getAsFile: () => file }));
			init.dataTransfer = { files, items, types: files.length ? ["Files"] : [], dropEffect: "copy", effectAllowed: "all", getData: () => "", setData() {}, clearData() {} };
			ev = new g.DragEvent(type, init);
		} else ev = new g.Event(type, init);
		Object.defineProperty(ev, "isTrusted", { value: true });
		return ev;
	};
	// The pointer went from `from` to `to` (`null`: no element, outside the
	// window): the events Chromium fires on the way, pointer events first,
	// then mouse events. `*out` on the element left and `*over` on the one
	// entered, which bubble; `*leave` on each element left, innermost first,
	// and `*enter` on each entered, outermost first, the document last and
	// first, which do not. Each names the other end as `relatedTarget`.
	// `gone`: `from` only held the element left, which is out of the document
	// and hears nothing.
	let crossListened = false;
	const cross = (from, to, d, gone) => {
		if (!crossListened) return;
		const up = (n) => {
			const out = [];
			for (let e = n; e; e = parentForEvents(e)) out.push(e);
			return out;
		};
		const above = up(from);
		const below = up(to);
		const inTo = new Set(below);
		const inFrom = new Set(above);
		const boxed = (n) => n !== winTarget && !(n instanceof ShadowRoot);
		const left = above.filter((n) => boxed(n) && !inTo.has(n));
		const entered = below.filter((n) => boxed(n) && !inFrom.has(n)).reverse();
		// Most elements on the way have no listener: an event is made only
		// where one hears it.
		const fire = (type, n, path, bubbles, related) => {
			const hears = (p) => p._ls?.get(type)?.some((l) => bubbles || p === n || l.capture);
			if (path.some(hears)) dispatch(n, eventFor(type, { ...d, relatedTarget: related }));
		};
		for (const kind of ["pointer", "mouse"]) {
			if (from && !gone) fire(`${kind}out`, from, above, true, to);
			for (const n of left) fire(`${kind}leave`, n, above, false, to);
			if (to) fire(`${kind}over`, to, below, true, from);
			for (const n of entered) fire(`${kind}enter`, n, below, false, from);
		}
	};
	const handleEvent = ({ target, type, data }) => {
		let el = null;
		if (target?.kind === "node") el = vnodes.get(Number(target.id)) ?? null;
		else if (target?.kind === "host") el = target.id ? (hosts.get(target.id) ?? null) : null;
		if (type === "measure") {
			// A plugin element's own box, from the UI's layout (no event).
			if (target?.kind === "node" && el && Array.isArray(data?.rect) && data.rect.length === 4) {
				el._rect = data.rect.map(Number);
				markDirty();
			}
			return;
		}
		if (type === "hover") {
			wentTo = holder() && { target, type, data };
			if (wentTo) el = holder();
			// Pointer moved onto another element: `:hover` styles change, and
			// it fires the events of crossing over. The plugin elements there
			// come with their boxes, which a listener may ask for.
			const { boxes, ...at } = data && typeof data === "object" ? data : {};
			for (const [id, ...rect] of boxes ?? []) {
				const n = vnodes.get(Number(id));
				if (n && rect.length === 4) n._rect = rect.map(Number);
			}
			if (hovered !== el) {
				// One taken out of the document lost its hover as it went.
				const was = hovered?.isConnected ? hovered : null;
				const held = !was && hoverHeld?.isConnected ? hoverHeld : null;
				hovered = el;
				hoverHeld = null;
				const reach = L.css?.hoverReach?.() ?? null;
				if (reach === "all") markDirty();
				else if (reach) hoverMoved(was, el, reach);
				cross(was ?? held, el, at, held !== null);
			}
			return;
		}
		if (type === "active") {
			// The primary button pressed (`down`) or let go: only `:active` styles change.
			const now = data?.down === true ? el : null;
			if (pressed !== now) {
				const was = pressed;
				pressed = now;
				const reach = L.css?.activeReach?.() ?? null;
				if (reach === "all") markDirty();
				else if (reach) activeMoved(was?.isConnected ? was : null, now, reach);
			}
			return;
		}
		if (target?.kind === "node" && !el) return;
		if (target?.kind === "host" && target.id && !el) return;
		const d = data && typeof data === "object" ? data : {};
		// A plugin element's drawn box comes with its events: from then on
		// `getBoundingClientRect()` is its own (and its children's, until they
		// get theirs), not the anchor's.
		if (target?.kind === "node" && Array.isArray(d.rect) && d.rect.length === 4) el._rect = d.rect.map(Number);
		if (type === "fullscreenchange") {
			const on = d.fullscreen ?? d.value ?? !fsElement;
			const was = fsElement;
			fsElement = on ? (fsElement ?? html) : null;
			if (was !== fsElement) dispatch(was ?? fsElement ?? doc, eventFor(type, d));
			return;
		}
		if (type === "resize") {
			if (d.width > 0 && d.height > 0) {
				g.innerWidth = d.width;
				g.innerHeight = d.height;
			}
			dispatch(winTarget, eventFor(type, d));
			checkGeometry();
			return;
		}
		if (!el) el = /^key/.test(type) ? (focused ?? body) : body;
		if (type === "pointermove" || type === "mousemove" || type === "pointerup" || type === "pointercancel") {
			const pid = Number(d.pointerId ?? 1);
			const cap = pointerCaptures.get(pid);
			if (cap && cap.isConnected) el = cap;
			else if (cap) pointerCaptures.delete(pid);
		}
		if ((type === "input" || type === "change") && d.value !== undefined) {
			const was = [el.checked, el.value, el._typed];
			if (d.checked !== undefined) el._checked = !!d.checked;
			if (el.localName === "select") el.value = String(d.value);
			else el._value = String(d.value);
			// On the way to a number (`-`, `1.`, `2e`) a number field shows what
			// is typed, and its value is the number so far or nothing.
			if (el.type === "number") {
				el._typed = el._value;
				el._value = el._value.replace(/\.$/, "");
			}
			if (el._hostKey !== undefined) el._hostValue = String(d.value);
			else bumpInjVer(el);
			// What the UI shows of a box, a field or a choice is the
			// overlay's value, so a change it made goes out as one (and
			// `:checked` styles follow it), whatever else is or is not
			// changing the page.
			if (el.checked !== was[0] || el.value !== was[1] || el._typed !== was[2]) markDirty();
			// The user typed in a text field: its `change` comes on Enter
			// or when it loses focus (`changeIfEdited`), not from the UI.
			if (type === "input" && d.inputType !== undefined) el._userEdit = true;
			if (d.edit !== undefined) el._heard = d.edit;
		}
		// The user moved focus (a click in a field, Tab): Chromium's
		// focus events. A field the user leaves reports `blur`.
		if (type === "focus") {
			moveFocus(el, true);
			return;
		}
		if (type === "blur") {
			if (focused === el) moveFocus(null, true);
			return;
		}
		// A key typed in a focused text field, before the field acts on it:
		// `keydown`, then for a character `keypress`, for a clipboard
		// shortcut its `paste`/`cut`/`copy`, then for an edit `beforeinput`
		// (and `textInput` for typed text), stopping at the first a listener
		// cancels; the UI then leaves the field as it was. Enter in a
		// one-line field sends its `change`. The `input` comes from the UI
		// with the new value once the field changed.
		if (type === "keystroke") return keystroke(el, d);
		if (type === "scroll" && d.scrollTop !== undefined) {
			el._scroll = [Number(d.scrollTop) || 0, d.scrollHeight !== undefined ? Number(d.scrollHeight) || 0 : (el._scroll?.[1] ?? 0)];
			el._scrollTop = undefined;
			// What the box holds changed, or its first report: no scroll happened.
			if (d.quiet === true) return;
		}
		if (type === "mousedown" && !(d.button > 0)) {
			dragFrom = { el, point: textPoint(d) };
			selection.removeAllRanges();
		} else if (type === "mouseup" && !(d.button > 0) && dragFrom) {
			const from = dragFrom;
			dragFrom = null;
			selectBetween(from.el, el, d.dragged === true, from.point, textPoint(d));
		}
		if (type === "click") {
			const ev = eventFor(type, d);
			clickWith(el, ev);
			// A click stopped before TIDAL's root heard it: TIDAL's own
			// handler does not run (TidalEQ keeps Credits open this way).
			return { cancelled: wimp.contains(el) && el !== wimp && !ev._root };
		} else {
			const ev = eventFor(type, d);
			dispatch(el, ev);
			if (type === "pointerup" || type === "pointercancel") {
				const pid = Number(d.pointerId ?? 1);
				const cap = pointerCaptures.get(pid);
				if (cap) {
					pointerCaptures.delete(pid);
					listensChanged();
					dispatch(cap, new PointerEvent("lostpointercapture", { pointerId: pid, bubbles: true }));
				}
			}
			if (wentTo && !holder()) handleEvent(wentTo);
			// A right-click a listener cancelled, or stopped before TIDAL's
			// root heard it: TIDAL's own menu does not open.
			if (type === "contextmenu") return { cancelled: ev.defaultPrevented || (wimp.contains(el) && !ev._root) };
			// A key stopped before it bubbled to the document: TIDAL's
			// shortcuts there never hear it (AltPlay's Space while it plays).
			if (type === "keydown") return { cancelled: !!ev._wasStopped && !ev._docBubble };
		}
		if (type === "scroll") checkGeometry();
	};
	D.event = handleEvent;
	Object.assign(D, { changeIfEdited, clickWith, dispatch, eventFor, keystroke, listenQuietly, runAs, setRaw });

	// ---------------------------------------------------------------- overlay
	let vnodes = new Map();
	// A plugin window's elements are numbered apart from the app page's
	// (`L.page.vidBase`): the UI keys its per-element state by these ids.
	let vidSeq = L.page?.vidBase ?? 1;
	let lastJson = "";
	const listenTypes = (n) => {
		if (!n._ls?.size && !n._on) return NO_TYPES;
		const out = [];
		if (n._ls) for (const [k, arr] of n._ls) if (arr.some((l) => !l.quiet)) out.push(k);
		if (n._on) for (const [k, v] of Object.entries(n._on)) if (v) out.push(k);
		return out.length ? out : NO_TYPES;
	};
	const NO_TYPES = [];
	const POSITIONED = /^(fixed|absolute|sticky|relative)$/;
	const LIFT_INHERITED = ["color", "font-family", "font-size", "font-weight", "font-style", "line-height", "letter-spacing", "text-align", "text-transform", "white-space", "cursor", "visibility"];
	// The events the pointer fires crossing from one element to another.
	const CROSSING = /^(mouse|pointer)(over|out|enter|leave)$/;
	const sameTypes = (a, b) => a === b || (a?.length === b.length && a.every((t, i) => t === b[i]));
	// Types listened for on `el` and every node an event on it reaches.
	const listensUp = (el, stopAt) => {
		const set = new Set();
		for (let n = el; n; n = parentForEvents(n)) {
			for (const t of listenTypes(n)) set.add(t);
			if (n === stopAt) break;
		}
		return [...set].sort();
	};
	// The most plugin nodes the overlay carries (each is drawn every frame):
	// a plugin adding a row per event without removing old ones would make
	// every flush and frame slower until the heap fills.
	const MAX_OVERLAY_NODES = 10000;
	let nodeBudget = MAX_OVERLAY_NODES;
	let overBudget = false;
	// How many boxes the overlay nests: the UI draws each inside the one
	// around it, on the main thread's stack, and the runtime's JSON reader
	// takes 127 levels, two for an element. What a box further in holds
	// takes its place.
	const MAX_NESTING = 56;
	const WHOLE = /^(svg|select|video|canvas)$/;
	const holdsBoxes = (el) => !WHOLE.test(el.localName) && !SKIP.has(el.localName) && D.flatKids(el).some((k) => k instanceof Element);
	let warnedBudget = false;
	// `var(--x)` in SVG markup takes the variables in scope at the element, so
	// a custom property set on an ancestor (star-ratings' `--star-on` per
	// widget) colours it; names nobody defines stay for the UI's theme values.
	const svgVars = (m, vars) =>
		vars?.size
			? m.replace(/var\(\s*(--[\w-]+)\s*(?:,(?:[^()]|\([^()]*\))*)?\)/g, (all, name) => {
					const v = vars.get(name);
					return v !== undefined && v.trim() !== "" ? D.resolveVars(v, vars).trim() : all;
				})
			: m;
	const memoStack = [];
	// A plugin element listens for the pointer crossing into it or out of it.
	let nodesCrossed = false;
	const noteCrossed = () => {
		nodesCrossed = true;
		if (memoStack.length) memoStack.at(-1).crossed = true;
	};
	// Boxes in one another below the element being built, itself included.
	const noteTall = (below) => {
		const top = memoStack.at(-1);
		if (top) top.tall = Math.max(top.tall, below + 1);
	};
	const regVNode = (id, node) => {
		vnodes.set(id, node);
		if (memoStack.length) memoStack.at(-1).vnodes.push([id, node]);
	};
	const regShown = (el, v) => {
		shownNodes.set(el, v);
		if (memoStack.length) memoStack.at(-1).shown.push([el, v]);
	};
	const isTopLayer = (n) => (!!n._popoverOpen && n.isConnected && n.hasAttribute("popover")) || (n.localName === "dialog" && !!n._modal && n.isConnected && n.hasAttribute("open"));
	const buildVNode = (n, comp, anchor) => {
		if (nodeBudget <= 0) {
			overBudget = true;
			return null;
		}
		if (n instanceof Text) {
			nodeBudget--;
			if (n._data.trim() !== "") return { id: vidOf(n), tag: "#text", text: n._data };
			// White space between two siblings is the gap between words
			// that flow in a line (radiant-lyrics' word spans, a " " text
			// node apart); the UI drops it where boxes do not flow in lines,
			// as a browser does in flex and grid boxes.
			return n.previousSibling && n.nextSibling ? { id: vidOf(n), tag: "#text", text: " " } : null;
		}
		if (!(n instanceof Element) || SKIP.has(n.localName)) {
			nodeBudget--;
			return null;
		}
		const memo = n._vMemo;
		const ver = n._injTreeVer ?? 0;
		const stNow = comp.get(n);
		const boxesNow = curBoxes?.get(n);
		const topLayerNow = isTopLayer(n);
		if (
			memo &&
			memo.ver === ver &&
			memo.lsVer === lsVer &&
			memo.anchor === anchor &&
			memo.st === stNow &&
			memo.boxes === boxesNow &&
			memo.topLayer === topLayerNow &&
			(!memo.hasMedia || memo.mediaVer === mediaVer) &&
			!n._before &&
			!slotStyled.has(n) &&
			nodeBudget >= memo.count &&
			memoStack.length + memo.tall <= MAX_NESTING + 1
		) {
			nodeBudget -= memo.count;
			noteTall(memo.tall);
			for (let i = 0; i < memo.vnodes.length; i++) regVNode(memo.vnodes[i][0], memo.vnodes[i][1]);
			for (let i = 0; i < memo.shown.length; i++) regShown(memo.shown[i][0], memo.shown[i][1]);
			if (memo.hasMedia && memoStack.length) memoStack.at(-1).hasMedia = true;
			if (memo.crossed) noteCrossed();
			return memo.v;
		}
		const startBudget = nodeBudget;
		nodeBudget--;
		const isInputLike = n.localName === "input" || n.localName === "textarea" || n.localName === "select";
		const inputType = isInputLike ? (n.getAttribute("type") ?? "").toLowerCase() : "";
		const frame = {
			vnodes: [],
			shown: [],
			tall: 1,
			hasMedia: n.localName === "img",
			ok: !n._before && !slotStyled.has(n) && !treeOf(n) && n.localName !== "canvas" && n.localName !== "video" && !(n.localName === "input" && inputType === "range"),
		};
		memoStack.push(frame);
		let v = null;
		try {
			v = { id: vidOf(n), tag: n.localName };
			if (n === focused) v.focused = true;
			if (n._animGen) v.anim_gen = n._animGen;
			if (topLayerNow) v.top_layer = true;
			regShown(n, v);
			const attrs = [];
			for (const k of n._attrs.keys()) if (k !== "style") attrs.push([k, n.getAttribute(k)]);
			if (attrs.length) v.attrs = attrs;
			const st = comp.get(n);
			if (st) v.style = st;
			// First shown with a style newer than its first style pass: where its
			// transitions start from.
			if (n._before) {
				if (!shownBefore.has(v.id)) {
					const from = beforeOf(n._before, st);
					if (from) v.from = from;
				}
				n._before = undefined;
			}
			const ls = listensUp(n, anchor);
			if (ls.length) v.listens = ls;
			if (ls.some((t) => CROSSING.test(t))) noteCrossed();
			if (n.localName === "svg") {
				const SVG_CSS_ATTRS = ["fill", "fill-opacity", "stroke", "stroke-width", "stroke-opacity", "stroke-dasharray", "stroke-dashoffset", "stroke-linecap", "stroke-linejoin", "opacity"];
				const SVG_SHAPES = new Set(["svg", "g", "rect", "circle", "ellipse", "path", "polygon", "polyline", "line", "text", "tspan"]);
				const serializeSvg = (node, fallbackColor) => {
					if (!(node instanceof Element)) return serialize(node);
					const tag = node.localName;
					let s = `<${tag}`;
					for (const k of node._attrs.keys()) s += ` ${k}="${escAttr(node.getAttribute(k) ?? "")}"`;
					if (node._style?.length && !node._attrs.has("style")) s += ` style="${escAttr(node._style.cssText)}"`;
					const cc = L.css?.cascaded?.(node);
					const props = cc?.props;
					const vars = cc?.vars ?? node._cc?.myVars;
					let curColor = fallbackColor;
					if (props) {
						const c = props.get("color");
						if (c && c !== "inherit") curColor = svgVars(String(c), vars).trim();
						if (SVG_SHAPES.has(tag)) {
							for (const prop of SVG_CSS_ATTRS) {
								if (node._attrs.has(prop)) continue;
								const inlineVal = node._style?.getPropertyValue?.(prop);
								let raw = inlineVal ? inlineVal : props.get(prop);
								if (raw === undefined || raw === null) continue;
								let val = String(raw).trim();
								if (!val || val === "inherit" || val === "initial" || val === "unset") continue;
								if (val.includes("var(")) val = svgVars(val, vars).trim();
								if (/^currentcolor$/i.test(val) && curColor) val = curColor;
								s += ` ${prop}="${escAttr(val)}"`;
							}
						}
					}
					const kids = (tag === "template" && node.content ? node.content.childNodes : node.childNodes).map((c) => serializeSvg(c, curColor)).join("");
					return `${s}>${kids}</${tag}>`;
				};
				let m = serializeSvg(n, null);
				if (!/^<svg[^>]*\sxmlns=/.test(m)) m = m.replace(/^<svg/, `<svg xmlns="${SVG_NS}"`);
				if (m.includes("var(")) m = svgVars(m, n._cc?.myVars);
				v.markup = m.includes("<use") ? inlineUses(m) : m;
				return v;
			}
			if (n.localName === "img") {
				const src = n.getAttribute("src");
				if (src) v.markup = n.src;
				if (n._nw > 0 && n._nh > 0) v.natural = [n._nw, n._nh];
			}
			if (n.localName === "canvas") {
				const key = L.media?.canvasKey(n);
				if (key != null) v.markup = `canvas:${key}`;
			}
			if (n.localName === "video") {
				const key = L.media?.videoKey?.(n);
				if (key != null) v.markup = `video:${key}`;
			}
			if (isInputLike) {
				v.value = inputType === "checkbox" || inputType === "radio" ? (n.checked ? "true" : "false") : inputType === "number" ? (n._typed ?? n.value) : n.value;
				if (n._heard) v.heard = n._heard;
				if (inputType === "range" && L.css?.rangeParts) {
					const parts = L.css.rangeParts(n);
					if (parts?.track) v.track = parts.track;
					if (parts?.thumb) v.thumb = parts.thumb;
				}
			}
			const kids = [];
			const full = memoStack.length >= MAX_NESTING;
			const addKids = (of, inh) => {
				for (const c of D.flatKids(of)) {
					const unboxed = full && c instanceof Element && holdsBoxes(c);
					if (unboxed) frame.ok = false;
					if (unboxed && String(comp.get(c)?.display ?? "").trim() === "none") continue;
					if (unboxed || (c instanceof Element && c.localName === "slot" && treeOf(c) && (comp.get(c)?.display ?? "contents") === "contents")) {
						const st = comp.get(c);
						let next = inh;
						for (const k of LIFT_INHERITED) if (st?.[k] !== undefined) next = { ...next, [k]: st[k] };
						addKids(c, next);
						continue;
					}
					let k = buildVNode(c, comp, anchor);
					if (!k) continue;
					if (inh && k.tag === "#text" && k.text.trim() !== "") {
						c._slotVid ??= vidSeq++;
						regVNode(c._slotVid, c.parentNode);
						kids.push({ id: c._slotVid, tag: "span", style: { ...inh, display: "inline" }, children: [k] });
						continue;
					}
					if (inh && !k.tag.startsWith("#")) {
						const add = {};
						for (const [p, x] of Object.entries(inh)) if (k.style?.[p] === undefined) add[p] = x;
						k = { ...k, style: { ...add, ...k.style } };
						slotStyled.add(c);
						frame.ok = false;
					}
					kids.push(k);
				}
			};
			addKids(n, null);
			// Its own `::before` and `::after` boxes, as its first and last child
			// (ids of their own, kept with the element; events go to it).
			const boxes = curBoxes?.get(n);
			if (boxes) {
				n._pv ??= { before: vidSeq++, after: vidSeq++, beforeText: vidSeq++, afterText: vidSeq++ };
				for (const kind of ["before", "after"]) {
					const b = boxes[kind];
					if (!b) continue;
					regVNode(n._pv[kind], n);
					const p = { id: n._pv[kind], tag: `::${kind}`, style: b.style };
					if (b.text) p.children = [{ id: n._pv[`${kind}Text`], tag: "#text", text: b.text }];
					if (kind === "before") kids.unshift(p);
					else kids.push(p);
				}
			}
			if (kids.length) v.children = kids;
			return v;
		} finally {
			memoStack.pop();
			const parentFrame = memoStack.at(-1);
			noteTall(frame.tall);
			if (parentFrame) {
				for (let i = 0; i < frame.vnodes.length; i++) parentFrame.vnodes.push(frame.vnodes[i]);
				for (let i = 0; i < frame.shown.length; i++) parentFrame.shown.push(frame.shown[i]);
				if (frame.hasMedia) parentFrame.hasMedia = true;
				if (frame.crossed) parentFrame.crossed = true;
				if (!frame.ok || overBudget) parentFrame.ok = false;
			}
			if (frame.ok && !overBudget && !slotStyled.has(n) && v) {
				n._vMemo = { ver, lsVer, anchor, st: stNow, boxes: boxesNow, topLayer: topLayerNow, hasMedia: frame.hasMedia, crossed: frame.crossed === true, mediaVer, count: startBudget - nodeBudget, tall: frame.tall, vnodes: frame.vnodes, shown: frame.shown, v };
			} else {
				n._vMemo = null;
			}
		}
	};
	let curBoxes = null;
	// Elements drawn with what a slot passes on (a style patch alone would
	// lose it: they are built again).
	let slotStyled = new WeakSet();
	const vidOf = (n) => {
		n._vid ??= vidSeq++;
		regVNode(n._vid, n);
		return n._vid;
	};
	const isHost = (n) => n._hostKey !== undefined;
	// The elements of the last build, by element.
	let shownNodes = new Map();
	// `stylePatch`'s new styles alone, on the overlay that went out last.
	// False when that cannot say it (see `restyle` in css.js): an element
	// the build drew in another way (`hiddenBy`, what `buildVNode` works out
	// from a style) or that it did not draw, or an overlay that has gone.
	const sendStyles = () => {
		const changed = L.css?.restyle?.(stylePatch);
		if (!changed) return false;
		const out = [];
		for (const [el, st] of changed) {
			const v = shownNodes.get(el);
			if (!v || slotStyled.has(el) || (v.anim_gen ?? 0) !== (el._animGen ?? 0) || /^(svg|input|textarea|select)$/.test(v.tag)) return false;
			if (L.stringify(v.style ?? null) === L.stringify(st ?? null)) continue;
			if (st) v.style = st;
			else delete v.style;
			vnodeJson.delete(v);
			bumpInjVer(el);
			out.push([v.id, st ?? {}]);
		}
		if (!out.length) return true;
		const moved = L.callOpJson("dom.overlay_styles", L.stringify(out));
		if (moved === "missing") return false;
		if (moved === true) boxesPending = true;
		// The next build's JSON differs from the last one's, whatever it says.
		lastJson = "";
		// The runtime's overlay moved on with it, and its plugin elements no
		// longer read as the ones that went out: all of them go again.
		if (went) {
			went.seq++;
			went.groups = [];
		}
		D.stylePatches = (D.stylePatches ?? 0) + 1;
		return true;
	};
	let lastHostOut = null;
	let lastHostCrossings = false;
	let lastHostMutGen = -1;
	let lastCssIx = null;
	const build = () => {
		// Counted for the tests that check what a change builds again.
		D.overlayBuilds = (D.overlayBuilds ?? 0) + 1;
		shownNodes = new Map();
		slotStyled = new WeakSet();
		// Elements this build shows for the first time get their first style
		// here: no earlier pass to start a transition from.
		fresh.clear();
		shownBefore = vnodes;
		vnodes = new Map();
		nodeBudget = MAX_OVERLAY_NODES;
		overBudget = false;
		const t0 = L.stat ? Date.now() : 0;
		const css = L.css ? L.css.compute() : { styles: new Map(), vars: {}, page: {}, fonts: [], bytes: 0 };
		if (L.stat) L.stat("overlay css", t0);
		const comp = css.styles;
		curBoxes = css.boxes ?? null;
		// What CSS hides with an element, as a browser does: `display: none`
		// takes the element and everything in it out of the page (element-
		// hider's "Hide This Element" on a sidebar or a header), and
		// `visibility` is inherited, so the nearest element that sets it
		// decides (`visible` on a child shows it again).
		const goneMemo = new Map();
		const goneAt = (el) => {
			if (!(el instanceof Element)) return false;
			let v = goneMemo.get(el);
			if (v === undefined) {
				v = /^none$/i.test(String(comp.get(el)?.display ?? "").trim()) || goneAt(el.parentElement);
				goneMemo.set(el, v);
			}
			return v;
		};
		const ownVisibility = (el) => {
			const v = String(comp.get(el)?.visibility ?? "")
				.trim()
				.toLowerCase();
			if (v === "" || v === "inherit" || v === "unset") return undefined;
			return v === "hidden" || v === "collapse";
		};
		const invisMemo = new Map();
		const invisibleAt = (el) => {
			if (!(el instanceof Element)) return false;
			let v = invisMemo.get(el);
			if (v === undefined) {
				v = ownVisibility(el) ?? invisibleAt(el.parentElement);
				invisMemo.set(el, v);
			}
			return v;
		};
		// The style an element in `parent` is drawn with when CSS hides it
		// through `parent`, else its own.
		const hiddenBy = (parent, el, style) => {
			if (goneAt(parent)) return { ...(style ?? {}), display: "none" };
			if (invisibleAt(parent) && (!(el instanceof Element) || ownVisibility(el) === undefined)) return { ...(style ?? {}), visibility: "hidden" };
			return style;
		};
		// Boxes whose containing block is the viewport: `top_layer` (open
		// popovers and modal dialogs, escaping every ancestor clip/transform),
		// `position: fixed` (when no ancestor sets `transform`/`filter`), and
		// `position: absolute` directly under `body` with no positioned
		// ancestor. Lifted out so the UI draws them at window level with the
		// inherited properties collected along the way.
		const trapsFixedBlock = (st) => !!(st?.transform && st.transform !== "none") || !!(st?.filter && st.filter !== "none");
		const hostTrapsFixed = (el) => {
			for (let p = el.parentElement; p && p !== body && p !== html; p = p.parentElement) {
				if (trapsFixedBlock(comp.get(p))) return true;
			}
			return false;
		};
		const applyLiftInh = (node, inh) => {
			const st = node.style ?? {};
			const add = {};
			let hasAdd = false;
			for (const k of LIFT_INHERITED)
				if (inh[k] !== undefined && st[k] === undefined) {
					add[k] = inh[k];
					hasAdd = true;
				}
			return hasAdd ? { ...node, style: { ...add, ...st } } : node;
		};
		const liftFixed = (v, allowAbsolute = true, allowFixed = true) => {
			const out = [];
			const walk = (node, inh, positionedAbove, fixedTrapped) => {
				if (!node.children || String(node.style?.display ?? "").trim() === "none") return node;
				let changed = false;
				const nextKids = [];
				for (const c of node.children) {
					if (c.tag.startsWith("#") || c.tag.startsWith("::")) {
						nextKids.push(c);
						continue;
					}
					const st = c.style ?? {};
					const disp = String(st.display ?? "").trim();
					const pos = String(st.position ?? "").trim();
					const next = { ...inh };
					for (const k of LIFT_INHERITED) if (st[k] !== undefined) next[k] = st[k];
					const cTraps = trapsFixedBlock(st);
					if (c.top_layer && disp !== "none") {
						const inner = walk(c, next, true, cTraps);
						out.push(applyLiftInh(inner, inh));
						changed = true;
						continue;
					}
					if (disp !== "none" && ((!fixedTrapped && allowFixed && pos === "fixed") || (allowAbsolute && pos === "absolute" && !positionedAbove))) {
						const inner = walk(c, next, true, cTraps);
						out.push(applyLiftInh(inner, inh));
						changed = true;
						continue;
					}
					const c2 = walk(c, next, positionedAbove || POSITIONED.test(pos), fixedTrapped || cTraps);
					if (c2 !== c) changed = true;
					nextKids.push(c2);
				}
				if (!changed) return node;
				const copy = { ...node };
				if (nextKids.length) copy.children = nextKids;
				else delete copy.children;
				return copy;
			};
			const inh = {};
			for (const k of LIFT_INHERITED) if (v.style?.[k] !== undefined) inh[k] = v.style[k];
			const rootPos = String(v.style?.position ?? "").trim();
			const rootTraps = trapsFixedBlock(v.style);
			v = walk(v, inh, POSITIONED.test(rootPos), !allowFixed || rootTraps);
			return { v, out };
		};
		let hostsOut = {};
		// Some element or the document listens for the pointer crossing
		// into or out of an element (`mouseover`, `mouseleave`, ...).
		let crossings = false;
		nodesCrossed = false;
		const injected = [];
		const push = (anchor, position, node) => {
			const last = injected.at(-1);
			if (last && last.anchor === anchor && last.position === position) last.nodes.push(node);
			else injected.push({ anchor, position, nodes: [node] });
		};
		// Plugin nodes, grouped by the host node they sit in or next to.
		const scan = (parent, anchorKey) => {
			if (!L.page && !(parent._injCount > 0)) return;
			const kids = parent.childNodes;
			const hostIdx = [];
			for (let i = 0; i < kids.length; i++) {
				const k = kids[i];
				if (isHost(k) || k === parent._hostText) hostIdx.push(i);
			}
			const hostCount = hostIdx.length;
			let hCursor = 0;
			for (let i = 0; i < kids.length; i++) {
				const k = kids[i];
				if (isHost(k)) {
					if (k._injCount > 0) scan(k, k._hostKey);
					continue;
				}
				if (k === parent._hostText) continue;
				// Text a plugin wrote straight into a host element is the
				// element's own text (`text` below), not an element beside
				// it: custom-fonts' `title.innerHTML += ...` showed the
				// title twice.
				if (k instanceof Text && isHost(parent) && parent._textTouched) continue;
				if (k._sprite || (k instanceof Element && SKIP.has(k.localName))) continue;
				if (k === wimp || k === body || k === html) {
					if (k._injCount > 0) scan(k, "");
					continue;
				}
				while (hCursor < hostCount && hostIdx[hCursor] < i) hCursor++;
				const hasBefore = hCursor > 0;
				const hasAfter = hCursor < hostCount;
				let anchor = anchorKey,
					pos = "append";
				const prevHost = hasBefore ? kids[hostIdx[hCursor - 1]] : null;
				if (!hostCount) pos = "append";
				else if (!hasBefore) pos = "prepend";
				else if (!hasAfter) pos = "append";
				else if (prevHost && isHost(prevHost)) {
					anchor = prevHost._hostKey;
					pos = "after";
				} else pos = "prepend";
				if (anchorKey === "" && (prevHost || hasAfter) && parent === wimp) {
					const h = prevHost && isHost(prevHost) ? prevHost : kids[hostIdx[hCursor]];
					if (h && isHost(h)) {
						anchor = h._hostKey;
						pos = prevHost && isHost(prevHost) ? "after" : "before";
					}
				}
				if (anchor === undefined || anchor === null) continue;
				let v = buildVNode(k, comp, isHost(parent) ? parent : null);
				if (!v) continue;
				// Inside an app element CSS hides, a plugin's element is
				// hidden with it.
				const style = hiddenBy(parent, k, v.style);
				if (style !== v.style) {
					v = { ...v, style };
					shownNodes.delete(k);
				}
				const posCss = String(v.style?.position ?? "").trim();
				const dispCss = String(v.style?.display ?? "").trim();
				const atRoot =
					anchor === "" ||
					anchor === "shell" ||
					anchor === "market" ||
					(isHost(parent) && (parent._hostKey === "shell" || parent._hostKey === "market")) ||
					parent === body ||
					parent === html;
				const trappedFixed = !atRoot && hostTrapsFixed(k);
				if (dispCss !== "none" && (v.top_layer || (!atRoot && posCss === "fixed" && !trappedFixed))) {
					const lifted = liftFixed(v, false, true);
					v = lifted.v;
					push("", "append", v);
					for (const f of lifted.out) push("", "append", f);
				} else if (anchor === "" && !/^(fixed|absolute|sticky)$/.test(posCss)) {
					const lifted = liftFixed(v, true, true);
					v = lifted.v;
					push(anchor, pos, v);
					for (const f of lifted.out) push(anchor, pos, f);
				} else {
					const lifted = liftFixed(v, false, !trappedFixed);
					v = lifted.v;
					push(anchor, pos, v);
					for (const f of lifted.out) push("", "append", f);
				}
			}
		};
		// A plugin window's page is drawn whole, from its root element, as
		// a browser draws a document; the app page's plugin elements sit at
		// the anchors around them.
		const ts = L.stat ? Date.now() : 0;
		if (L.page) {
			const v = buildVNode(html, comp, null);
			if (v) push("", "append", v);
		} else scan(html, "");
		if (L.stat) L.stat("overlay scan", ts);
		const th = L.stat ? Date.now() : 0;
		if (css.fastInj && lastHostOut && lastHostMutGen === hostMutGen && lastCssIx === css.ix) {
			hostsOut = lastHostOut;
			crossings = lastHostCrossings;
		} else {
			// The types listened for on each app element and every node an
			// event on it reaches (`listensUp`), worked out once a build from its
			// parent's: each element walked its ancestors to the window, and any
			// node put in or taken out anywhere (a plugin's badge, a row of the
			// list) made every app element's entry again for that alone.
			const upCache = new Map();
			const listensOn = (n) => {
				if (!n) return NO_TYPES;
				let v = upCache.get(n);
				if (v !== undefined) return v;
				const above = listensOn(parentForEvents(n));
				const own = listenTypes(n);
				v = own.every((t) => above.includes(t)) ? above : [...new Set([...above, ...own])].sort();
				upCache.set(n, v);
				return v;
			};
			// Whether a click on an element meets a `click` listener before
			// TIDAL's root (`#wimp`, where React's handlers run) hears it
			// bubble: a capture listener anywhere up the tree, or any listener
			// between the element and the root. Only such a listener can stop
			// what TIDAL does with the click; one that runs after (a document's
			// bubbling listener closing a menu) cannot, and so costs no wait.
			const earlyCache = new Map();
			const earlyOn = (n) => {
				if (!n) return [false, false];
				let v = earlyCache.get(n);
				if (v !== undefined) return v;
				const up = parentForEvents(n);
				const [above, aboveInside] = earlyOn(up);
				const inside = up === wimp || aboveInside;
				const ls = n._ls?.get("click");
				const own = !!(ls?.some((l) => !l.quiet && (l.capture || inside)) || (inside && typeof n._on?.click === "function"));
				v = [above || own, inside];
				earlyCache.set(n, v);
				return v;
			};
			for (const [key, el] of hosts) {
				// What the entry is made of. While all of it is as it was (the
				// clock's second rewrites the tree every second, and the progress
				// bar's inline style with it), the entry made last time is the
				// entry: making it again for every app element cost an overlay
				// build most of its time with nothing changed.
				const st = comp.get(el);
				const ps = css.pseudo?.get(el);
				const sel = !!css.selectable?.has(el);
				const gone = !!el._pluginRemoved || (!el.isConnected && !el._pluginMoved);
				const up = gone ? null : el.parentElement;
				const hidden = up ? goneAt(up) : false;
				const invisible = up ? invisibleAt(up) : false;
				const hostClass = el._hostAttrs.get("class") ?? "";
				const curClass = el._attrs.get("class") ?? "";
				const ls = listensOn(el);
				if (!crossings && ls.some((t) => CROSSING.test(t))) crossings = true;
				const early = earlyOn(el)[0];
				const animGen = el._animGen ?? 0;
				const memo = el._ovMemo;
				if (
					memo &&
					!el._pluginAttrs?.size &&
					!el._textTouched &&
					memo.st === st &&
					memo.ps === ps &&
					memo.sel === sel &&
					memo.gone === gone &&
					memo.up === up &&
					memo.hidden === hidden &&
					memo.invisible === invisible &&
					memo.hostClass === hostClass &&
					memo.curClass === curClass &&
					memo.early === early &&
					memo.animGen === animGen &&
					sameTypes(memo.ls, ls)
				) {
					if (memo.keep) hostsOut[key] = memo.o;
					continue;
				}
				D.hostBuilds = (D.hostBuilds ?? 0) + 1;
				const o = {};
				if (st) o.style = { ...st };
				// TIDAL's own panel glass is drawn natively: the host says only
				// that a theme's rules left it in place.
				const glass = L.css?.panelGlass;
				if (glass && o.style && String(o.style["background-image"] ?? "").replace(/\s+/g, " ").trim() === glass) {
					delete o.style["background-image"];
					o.glass = true;
					if (!Object.keys(o.style).length) delete o.style;
				}
				// So is its own border while a theme leaves it as it is.
				const line = L.css?.panelBorder;
				if (line && o.style && String(o.style.border ?? "").replace(/\s+/g, " ").trim() === line && /(^|\s)_container_b3e8f28(\s|$)/.test(el.getAttribute("class") ?? "")) {
					delete o.style.border;
					if (!Object.keys(o.style).length) delete o.style;
				}
				if (ps?.before) o.before = ps.before;
				if (ps?.after) o.after = ps.after;
				if (ps?.selection) o.selection = ps.selection;
				if (sel) o.selectable = true;
				if (gone) o.style = { ...(o.style ?? {}), display: "none" };
				else {
					// An app element inside one CSS hides is hidden with it.
					const style = hiddenBy(up, el, o.style);
					if (style !== o.style) o.style = style;
				}
				const hostCls = hostClass.split(/\s+/);
				const curCls = curClass.split(/\s+/);
				const added = curCls.filter((c) => c && !hostCls.includes(c));
				if (added.length) o.classes = added;
				// TIDAL's own classes a plugin took away (AltPlay moves the
				// sidebar's `_selected_` to its own link).
				const removed = hostCls.filter((c) => c && !curCls.includes(c));
				if (removed.length) o.removed = removed;
				if (el._pluginAttrs?.size) {
					const at = [];
					for (const k of el._pluginAttrs) if (el._attrs.has(k) && el._attrs.get(k) !== el._hostAttrs.get(k)) at.push([k, el._attrs.get(k)]);
					if (at.length) o.attrs = at;
				}
				if (el._textTouched) {
					let own = "";
					for (const c of el.childNodes) if (c instanceof Text) own += c._data;
					if (own !== (el._hostTextVal ?? "")) o.text = own;
				}
				if (ls.length) o.listens = ls;
				if (early) o.cancels_click = true;
				if (animGen) o.anim_gen = animGen;
				const keep = Object.keys(o).length > 0;
				el._ovMemo = { st, ps, sel, gone, up, hidden, invisible, hostClass, curClass, ls, early, animGen, keep, o };
				if (keep) hostsOut[key] = o;
			}
			const held = holder() ? listensUp(holder()).filter((t) => /^(pointer|mouse)move$/.test(t)) : [];
			const docLs = [...new Set([...listenTypes(doc), ...listenTypes(winTarget), ...listenTypes(body), ...listenTypes(html), ...held])].sort();
			if (docLs.length) hostsOut[""] = { listens: docLs };
			if (!crossings && docLs.some((t) => CROSSING.test(t))) crossings = true;
			lastHostOut = hostsOut;
			lastHostCrossings = crossings;
			lastHostMutGen = hostMutGen;
			lastCssIx = css.ix ?? null;
		}
		if (L.stat) L.stat("overlay hosts", th);
		const ov = { vars: css.vars, page: css.page, hosts: hostsOut, injected, fonts: [...css.fonts, ...fontFaces()], scroll_to: scrollTo, css_bytes: css.bytes };
		if (css.wimpFill) ov.wimp_fill = css.wimpFill;
		if (css.scrollbar) ov.scrollbar = css.scrollbar;
		if (scrollTop) ov.scroll_top = scrollTop;
		const ns = D.nodeScrolls();
		if (ns.length) ov.node_scrolls = ns;
		if (hostClicks.length) ov.clicks = hostClicks.slice();
		if (css.keyframes && Object.keys(css.keyframes).length) ov.keyframes = css.keyframes;
		if (imageOverrides && Object.keys(imageOverrides).length) ov.image_overrides = imageOverrides;
		// The pointer's element is wanted for `:hover` rules, and for the
		// listeners of the events it fires crossing into another one.
		crossListened = crossings || nodesCrossed;
		if (css.hover || crossListened) ov.hover = true;
		// A press held is wanted for `:active` rules.
		if (css.active) ov.active = true;
		// Any `keydown` listener on window, document, html or body (capture or
		// bubbling) requests key-first delivery so plugins like PlayerKeyScroller
		// and NativeFullscreen receive keys before host shortcuts consume them.
		const keyFirst = (n, any) => !!n._ls?.get("keydown")?.some((l) => !l.quiet && (any || l.capture)) || (any && typeof n._on?.keydown === "function");
		if (keyFirst(winTarget, true) || keyFirst(doc, true) || keyFirst(html, true) || keyFirst(body, true)) ov.keys_first = true;
		const measure = [];
		if (askedRects) {
			askedRects = false;
			for (const el of vnodes.values()) if (!wantRects.has(el) && unmeasured(el)) wantRects.add(el);
		}
		for (const el of wantRects) {
			if (!el.isConnected || el._pluginRemoved || el._vid === undefined || vnodes.get(el._vid) !== el) wantRects.delete(el);
			else measure.push(el._vid);
		}
		if (measure.length) ov.measure = measure.sort((a, b) => a - b);
		if (overBudget && !warnedBudget) L.callOp("log", { plugin: null, level: "warn", msg: `Plugins added more than ${MAX_OVERLAY_NODES} elements to the page; the rest are not shown` });
		warnedBudget = overBudget;
		return ov;
	};
	D.build = build;
	// The overlay that went out last, part by part: what the runtime holds,
	// so that the next one goes as the parts that changed
	// (`dom.overlay_patch`), not whole. The runtime counts what it took
	// (`seq`); one that counted otherwise asks for the whole overlay.
	// A plugin window's page goes whole.
	let went = null;
	const wentOf = (ov) => {
		const top = new Map();
		const topVals = new Map();
		const hostsWent = new Map();
		for (const [k, v] of Object.entries(ov)) {
			if (k === "hosts") for (const [key, o] of Object.entries(v)) hostsWent.set(key, { o, json: null });
			else if (k !== "injected") {
				const json = L.stringify(v);
				top.set(k, json);
				topVals.set(k, v);
			}
		}
		return { seq: (went?.seq ?? 0) + 1, top, topVals, hosts: hostsWent, hostsObj: ov.hosts, groups: ov.injected.map(groupOf) };
	};
	// A group of plugin elements at one place, each top element as JSON.
	const nodeJson = (n) => {
		let j = vnodeJson.get(n);
		if (j === undefined) {
			j = L.stringify(n);
			vnodeJson.set(n, j);
		}
		return j;
	};
	const groupOf = (g) => ({ anchor: g.anchor, position: g.position, nodes: g.nodes.map(nodeJson) });
	const groupJson = (g) => `{"anchor":${L.stringify(g.anchor)},"position":${L.stringify(g.position)},"nodes":[${g.nodes.join(",")}]}`;
	const sendChanges = (ov) => {
		if (!went || L.page || D.wholeOverlays) return false;
		const t0 = L.stat ? Date.now() : 0;
		const set = [];
		const unset = [];
		for (const [k, v] of Object.entries(ov)) {
			if (k === "hosts" || k === "injected" || v === undefined) continue;
			if (went.topVals.get(k) === v && went.top.has(k)) continue;
			const json = L.stringify(v);
			if (went.top.get(k) !== json) set.push([k, json, v]);
			else went.topVals.set(k, v);
		}
		for (const k of went.top.keys()) if (ov[k] === undefined) unset.push(k);
		// An app element's entry is the object made last time while nothing
		// it is made of moved (`_ovMemo`): only the others are compared.
		const hostSet = [];
		const hostGone = [];
		if (went.hostsObj !== ov.hosts) {
			for (const [key, o] of Object.entries(ov.hosts)) {
				const was = went.hosts.get(key);
				if (was?.o === o) continue;
				const json = L.stringify(o);
				if (was && (was.json ?? L.stringify(was.o)) === json) {
					went.hosts.set(key, { o, json });
					continue;
				}
				hostSet.push([key, o, json]);
			}
			for (const key of went.hosts.keys()) if (!Object.hasOwn(ov.hosts, key)) hostGone.push(key);
		}
		// A group at the same place sends the run of its elements that
		// changed, between those that are as they were at its start and at
		// its end (one added or taken out, one restyled); any other, the
		// whole group.
		const groups = ov.injected.map(groupOf);
		const groupSet = [];
		const nodeSet = [];
		groups.forEach((gr, i) => {
			const was = went.groups[i];
			if (!was || was.anchor !== gr.anchor || was.position !== gr.position) return groupSet.push([i, groupJson(gr)]);
			const a = was.nodes;
			const b = gr.nodes;
			let head = 0;
			while (head < a.length && head < b.length && a[head] === b[head]) head++;
			let tail = 0;
			while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
			if (head === a.length && head === b.length) return;
			nodeSet.push([i, head, a.length - head - tail, b.slice(head, b.length - tail)]);
		});
		const sameLen = groups.length === went.groups.length;
		if (L.stat) L.stat("overlay diff", t0);
		if (!set.length && !unset.length && !hostSet.length && !hostGone.length && !groupSet.length && !nodeSet.length && sameLen) return true;
		const parts = [`"base":${went.seq}`];
		if (set.length) parts.push(`"set":{${set.map(([k, json]) => `${L.stringify(k)}:${json}`).join(",")}}`);
		if (unset.length) parts.push(`"unset":${L.stringify(unset)}`);
		if (hostSet.length) parts.push(`"hosts":{${hostSet.map(([k, , json]) => `${L.stringify(k)}:${json}`).join(",")}}`);
		if (hostGone.length) parts.push(`"hosts_removed":${L.stringify(hostGone)}`);
		if (!sameLen) parts.push(`"injected_len":${groups.length}`);
		if (groupSet.length) parts.push(`"injected_set":[${groupSet.map(([i, json]) => `[${i},${json}]`).join(",")}]`);
		if (nodeSet.length) parts.push(`"injected_splices":[${nodeSet.map(([i, at, gone, nodes]) => `[${i},${at},${gone},[${nodes.join(",")}]]`).join(",")}]`);
		const json = `{${parts.join(",")}}`;
		const t1 = L.stat ? Date.now() : 0;
		const out = L.callOpJson("dom.overlay_patch", json);
		if (L.stat) L.stat(`overlay patch sent (~${Math.round(json.length / 1000)} kB)`, t1);
		if (out === "missing") return false;
		if (out === true) boxesPending = true;
		went.seq++;
		went.hostsObj = ov.hosts;
		for (const [k, json, val] of set) {
			went.top.set(k, json);
			went.topVals.set(k, val);
		}
		for (const k of unset) {
			went.top.delete(k);
			went.topVals.delete(k);
		}
		for (const [key, o, json] of hostSet) went.hosts.set(key, { o, json });
		for (const key of hostGone) went.hosts.delete(key);
		went.groups = groups;
		// A whole overlay compares with what went out whole.
		lastJson = "";
		D.overlayPatches = (D.overlayPatches ?? 0) + 1;
		return true;
	};
	const MAX_FLUSH_RETRIES = 5;
	let flushFailures = 0;
	const scheduleFlushRetry = () => {
		flushFailures++;
		if (flushFailures > MAX_FLUSH_RETRIES) {
			dirty = false;
			return;
		}
		dirty = true;
		wholeDue = true;
		if (!flushQueued) {
			flushQueued = true;
			const delay = 250 << Math.min(flushFailures - 1, 4);
			L.internalTimeout(() => D.flush(), delay);
		}
	};
	D.flushRetryState = () => ({ failures: flushFailures, max: MAX_FLUSH_RETRIES, queued: flushQueued, dirty });
	D.flush = () => {
		flushQueued = false;
		if (!dirty) return;
		// A plugin window's page waits for the stylesheets its parser met
		// (page.js), as Chromium does not draw a page before them.
		if (D.holdPaint?.()) return;
		const layout = layoutDirty;
		dirty = false;
		layoutDirty = false;
		lastFlush = Date.now();
		// The watchdog stops a turn of the runtime's own that runs too long
		// (a heavy theme's first cascade of a page on a slow or busy
		// machine), and nothing after it runs: the overlay is then still
		// due, with no change left to ask for it. A retry waits for it,
		// dropped once the build is done; the cascades worked out before the
		// stop are kept, so the next try goes on from there.
		const retry = L.internalTimeout(() => {
			dirty = true;
			wholeDue = true;
			layoutDirty ||= layout;
			D.flush();
		}, 33);
		try {
			checkGeometry();
			if (!wholeDue && stylePatch.size) {
				let sent = false;
				try {
					sent = sendStyles();
				} catch (err) {
					L.reportError(err);
				}
				if (sent) {
					L.clearInternal(retry);
					stylePatch.clear();
					flushFailures = 0;
					return;
				}
			}
			// Before the build: a change while it runs asks for the next one.
			wholeDue = false;
			stylePatch.clear();
			let ov;
			try {
				ov = build();
			} catch (err) {
				L.clearInternal(retry);
				L.reportError(err);
				scheduleFlushRetry();
				return;
			}
			L.clearInternal(retry);
			try {
				if (sendChanges(ov)) {
					flushFailures = 0;
					return;
				}
			} catch (err) {
				went = null;
				L.reportError(err);
			}
			const t0 = L.stat ? Date.now() : 0;
			let json;
			try {
				json = L.stringify(ov);
			} catch (err) {
				L.reportError(err);
				scheduleFlushRetry();
				return;
			}
			if (L.stat) L.stat("overlay json", t0);
			if (json === lastJson) {
				flushFailures = 0;
				return;
			}
			const t1 = L.stat ? Date.now() : 0;
			went = null;
			try {
				// The JSON just made is what goes, not a second one of the same.
				if (L.callOpJson("dom.overlay", json) === true) boxesPending = true;
				lastJson = json;
				went = wentOf(ov);
				flushFailures = 0;
			} catch (err) {
				L.reportError(err);
				scheduleFlushRetry();
			}
			if (L.stat) L.stat(`overlay sent (~${Math.round(json.length / 1000)} kB)`, t1);
		} finally {
			// Measure the 33 ms coalesce window from when this flush finished
			// so a slow build never causes a 0 ms back-to-back flush in the
			// same tick before the UI has seen the overlay.
			lastFlush = Date.now();
		}
	};
	if (L.stat) {
		const flush = D.flush;
		D.flush = () => {
			const t0 = Date.now();
			const was = dirty;
			flush();
			if (was) L.stat("overlay build", t0);
		};
	}
	D.flushNow = () => {
		flushFailures = 0;
		dirty = true;
		wholeDue = true;
		D.flush();
	};
	g.__luna_dom = (kind, json) => {
		if (L.stat) {
			const t0 = Date.now();
			try {
				return domCall(kind, json);
			} finally {
				L.stat(`dom ${kind === "event" ? `event ${JSON.parse(json).kind}` : kind}`, t0);
			}
		}
		return domCall(kind, json);
	};
	const domCall = (kind, json) => {
		L.turn = undefined;
		const arg = json ? JSON.parse(json) : {};
		switch (kind) {
			case "sync":
				return void sync(received(arg));
			case "event":
				D.wakeFrames();
				return handleEvent(arg) ?? null;
			case "flush":
				flushFailures = 0;
				dirty = true;
				wholeDue = true;
				return void D.flush();
			case "stopped":
				return void stopped(arg.name ?? null);
			default:
				throw new Error(`Unknown DOM call ${kind}`);
		}
	};

	// ---------------------------------------------------------------- media queries & CSS.supports
	const stripOuterParens = (s) => {
		let t = s.trim();
		while (t.startsWith("(") && t.endsWith(")")) {
			let depth = 0,
				q = null,
				wraps = true;
			for (let i = 0; i < t.length; i++) {
				const ch = t[i];
				if (q) {
					if (ch === "\\") i++;
					else if (ch === q) q = null;
				} else if (ch === '"' || ch === "'") q = ch;
				else if (ch === "(") depth++;
				else if (ch === ")") {
					depth--;
					if (depth === 0 && i < t.length - 1) {
						wraps = false;
						break;
					}
				}
			}
			if (!wraps || depth !== 0) break;
			t = t.slice(1, -1).trim();
		}
		return t;
	};
	const tokenizeCond = (src) => {
		const toks = [];
		const s = String(src ?? "").trim();
		let i = 0;
		while (i < s.length) {
			while (i < s.length && /\s/.test(s[i])) i++;
			if (i >= s.length) break;
			if (s[i] === "(") {
				const st = i;
				let depth = 1,
					q = null;
				i++;
				while (i < s.length && depth > 0) {
					const ch = s[i];
					if (q) {
						if (ch === "\\") i++;
						else if (ch === q) q = null;
					} else if (ch === '"' || ch === "'") q = ch;
					else if (ch === "(") depth++;
					else if (ch === ")") depth--;
					i++;
				}
				if (depth !== 0) return null;
				toks.push({ kind: "paren", raw: s.slice(st, i), inner: s.slice(st + 1, i - 1).trim() });
			} else {
				const st = i;
				while (i < s.length && !/[\s(]/.test(s[i])) i++;
				if (s[i] === "(") {
					let depth = 1,
						q = null;
					i++;
					while (i < s.length && depth > 0) {
						const ch = s[i];
						if (q) {
							if (ch === "\\") i++;
							else if (ch === q) q = null;
						} else if (ch === '"' || ch === "'") q = ch;
						else if (ch === "(") depth++;
						else if (ch === ")") depth--;
						i++;
					}
					if (depth !== 0) return null;
					toks.push({ kind: "fn", raw: s.slice(st, i) });
				} else {
					toks.push({ kind: "word", raw: s.slice(st, i) });
				}
			}
		}
		return toks;
	};
	const evalCondExpr = (expr, leafEval) => {
		const toks = tokenizeCond(expr);
		if (!toks || !toks.length) return false;
		const evalAtom = (tok) => {
			if (tok.kind === "paren") {
				const sub = tokenizeCond(tok.inner);
				if (
					sub &&
					sub.length > 0 &&
					(sub[0].kind === "paren" ||
						(sub[0].kind === "word" && sub[0].raw.toLowerCase() === "not") ||
						sub.some((t) => t.kind === "word" && (t.raw.toLowerCase() === "and" || t.raw.toLowerCase() === "or")))
				) {
					return evalCondExpr(tok.inner, leafEval);
				}
				return leafEval(tok);
			}
			return leafEval(tok);
		};
		if (toks[0].kind === "word" && toks[0].raw.toLowerCase() === "not") {
			if (toks.length === 2) return !evalAtom(toks[1]);
			return !evalCondExpr(toks.slice(1).map((t) => t.raw).join(" "), leafEval);
		}
		let op = null;
		const items = [];
		for (let idx = 0; idx < toks.length; idx++) {
			const t = toks[idx];
			if (idx % 2 === 1) {
				const w = t.kind === "word" ? t.raw.toLowerCase() : "";
				if (w !== "and" && w !== "or") return false;
				if (op && op !== w) return false;
				op = w;
			} else {
				items.push(t);
			}
		}
		if (toks.length % 2 === 0) return false;
		if (op === "or") return items.some(evalAtom);
		return items.every(evalAtom);
	};
	const parseMqLength = (raw, ctx) => {
		const s = String(raw ?? "").trim().toLowerCase();
		const m = /^([+-]?(?:\d+\.?\d*|\.\d+))(px|em|rem|pt|vw|vh|cm|mm|in)?$/.exec(s);
		if (!m) return NaN;
		const n = parseFloat(m[1]);
		const u = m[2] ?? "";
		if (!u) return n === 0 ? 0 : NaN;
		if (u === "px") return n;
		if (u === "em" || u === "rem") return n * 16;
		if (u === "pt") return (n * 4) / 3;
		if (u === "vw") return (n * (ctx?.width ?? g.innerWidth)) / 100;
		if (u === "vh") return (n * (ctx?.height ?? g.innerHeight)) / 100;
		if (u === "in") return n * 96;
		if (u === "cm") return (n * 96) / 2.54;
		if (u === "mm") return (n * 96) / 25.4;
		return NaN;
	};
	const parseMqRatio = (raw) => {
		const s = String(raw ?? "").trim();
		const m = /^(\d*\.?\d+)\s*\/\s*(\d*\.?\d+)$/.exec(s);
		if (m) {
			const den = parseFloat(m[2]);
			return den > 0 ? parseFloat(m[1]) / den : NaN;
		}
		const n = parseFloat(s);
		return Number.isFinite(n) && n >= 0 ? n : NaN;
	};
	const parseMqResolution = (raw) => {
		const s = String(raw ?? "").trim().toLowerCase();
		const m = /^(\d*\.?\d+)(dppx|x|dpi|dpcm)?$/.exec(s);
		if (!m) return NaN;
		const n = parseFloat(m[1]);
		const u = m[2] ?? "dppx";
		if (u === "dppx" || u === "x") return n;
		if (u === "dpi") return n / 96;
		if (u === "dpcm") return (n * 2.54) / 96;
		return NaN;
	};
	const cmpMq = (a, op, b) => {
		if (!Number.isFinite(a) || !Number.isFinite(b)) return false;
		if (op === "<") return a < b;
		if (op === "<=") return a <= b;
		if (op === ">") return a > b;
		if (op === ">=") return a >= b;
		if (op === "=") return Math.abs(a - b) < 1e-6;
		return false;
	};
	const evalFeatureExpr = (raw, ctx = null) => {
		const inner = stripOuterParens(String(raw ?? "")).trim();
		if (!inner) return false;
		const width = ctx?.width ?? g.innerWidth;
		const height = ctx?.height ?? g.innerHeight;
		const dpr = Number(ctx?.dpr ?? g.devicePixelRatio) || 1;
		const metric = (name) => {
			switch (name) {
				case "width":
				case "inline-size":
					return { val: width, parse: (x) => parseMqLength(x, ctx) };
				case "height":
				case "block-size":
					return { val: height, parse: (x) => parseMqLength(x, ctx) };
				case "aspect-ratio":
					return { val: height > 0 ? width / height : 0, parse: parseMqRatio };
				case "resolution":
				case "-webkit-device-pixel-ratio":
					return { val: dpr, parse: parseMqResolution };
				case "color":
					return { val: 8, parse: (x) => parseFloat(x) };
				case "monochrome":
					return { val: 0, parse: (x) => parseFloat(x) };
				default:
					return null;
			}
		};
		// MQ4 range syntax: `400px <= width <= 1200px`, `width >= 768px`, `768px <= width`.
		const range2 = /^(.+?)\s*(<=|>=|<|>|=)\s*([a-z-]+)\s*(<=|>=|<|>|=)\s*(.+)$/i.exec(inner);
		if (range2) {
			const [, left, op1, feat, op2, right] = range2;
			const m = metric(feat.toLowerCase());
			if (!m) return false;
			if ((op1.includes("<") && op2.includes(">")) || (op1.includes(">") && op2.includes("<"))) return false;
			return cmpMq(m.parse(left), op1, m.val) && cmpMq(m.val, op2, m.parse(right));
		}
		const range1 = /^(.+?)\s*(<=|>=|<|>|=)\s*(.+)$/.exec(inner);
		if (range1 && !inner.includes(":")) {
			const [, lhs, op, rhs] = range1;
			const ml = metric(lhs.trim().toLowerCase());
			if (ml) return cmpMq(ml.val, op, ml.parse(rhs));
			const mr = metric(rhs.trim().toLowerCase());
			if (mr) return cmpMq(mr.parse(lhs), op, mr.val);
			return false;
		}
		const m = /^([\w-]+)\s*(?::\s*([\s\S]*))?$/.exec(inner);
		if (!m) return false;
		const f = m[1].toLowerCase();
		const v = (m[2] ?? "").trim().toLowerCase();
		switch (f) {
			case "prefers-color-scheme":
				return v === "" ? true : v === D.colorScheme;
			case "prefers-reduced-motion":
				return v === "" ? !!D.reducedMotion : v === (D.reducedMotion ? "reduce" : "no-preference");
			case "prefers-contrast":
			case "forced-colors":
				return v === "" ? false : v === "no-preference" || v === "none";
			case "min-width":
			case "min-inline-size":
				return cmpMq(width, ">=", parseMqLength(v, ctx));
			case "max-width":
			case "max-inline-size":
				return cmpMq(width, "<=", parseMqLength(v, ctx));
			case "width":
			case "inline-size":
				return v === "" ? width > 0 : cmpMq(width, "=", parseMqLength(v, ctx));
			case "min-height":
			case "min-block-size":
				return cmpMq(height, ">=", parseMqLength(v, ctx));
			case "max-height":
			case "max-block-size":
				return cmpMq(height, "<=", parseMqLength(v, ctx));
			case "height":
			case "block-size":
				return v === "" ? height > 0 : cmpMq(height, "=", parseMqLength(v, ctx));
			case "min-aspect-ratio":
				return cmpMq(height > 0 ? width / height : 0, ">=", parseMqRatio(v));
			case "max-aspect-ratio":
				return cmpMq(height > 0 ? width / height : 0, "<=", parseMqRatio(v));
			case "aspect-ratio":
				return v === "" ? width > 0 && height > 0 : cmpMq(height > 0 ? width / height : 0, "=", parseMqRatio(v));
			case "orientation":
				return v === "" ? true : v === (width >= height ? "landscape" : "portrait");
			case "hover":
			case "any-hover":
				return v === "" || v === "hover";
			case "pointer":
			case "any-pointer":
				return v === "" || v === "fine";
			case "display-mode":
				return v === "browser";
			case "min-resolution":
			case "-webkit-min-device-pixel-ratio":
				return cmpMq(dpr, ">=", parseMqResolution(v));
			case "max-resolution":
			case "-webkit-max-device-pixel-ratio":
				return cmpMq(dpr, "<=", parseMqResolution(v));
			case "resolution":
			case "-webkit-device-pixel-ratio":
				return v === "" ? dpr > 0 : cmpMq(dpr, "=", parseMqResolution(v));
			case "color":
				return v === "" ? true : cmpMq(8, "=", parseFloat(v));
			case "min-color":
				return cmpMq(8, ">=", parseFloat(v));
			case "max-color":
				return cmpMq(8, "<=", parseFloat(v));
			case "monochrome":
				return v === "" ? false : cmpMq(0, "=", parseFloat(v));
			default:
				return false;
		}
	};
	const evalMedia = (q) => {
		const s = String(q ?? "").trim();
		if (!s) return true;
		const low = s.toLowerCase();
		if (low === "all" || low === "screen") return true;
		return splitSelList(s).some((part) => {
			let p = part.trim();
			if (!p) return false;
			let neg = false;
			// Leading `not` before a media type (`not print`, `not screen and (...)`)
			// negates the whole media query; `not (...)` is handled by evalCondExpr.
			const leadNot = /^not\s+(?!\()([\s\S]+)$/i.exec(p);
			if (leadNot) {
				neg = true;
				p = leadNot[1].trim();
			}
			p = p.replace(/^only\s+/i, "");
			const ok = evalCondExpr(p, (tok) => {
				if (tok.kind === "word") {
					const w = tok.raw.toLowerCase();
					if (w === "screen" || w === "all") return true;
					if (w === "print" || w === "speech") return false;
					return false;
				}
				if (tok.kind === "paren") return evalFeatureExpr(tok.inner);
				return false;
			});
			return neg ? !ok : ok;
		});
	};
	D.evalMedia = evalMedia;
	D.evalFeatureExpr = evalFeatureExpr;
	D.evalCondExpr = evalCondExpr;
	D.colorScheme = "dark";
	D.reducedMotion = false;
	class MediaQueryList extends Target {}
	g.MediaQueryList = MediaQueryList;
	g.matchMedia = (q) => {
		const t = new MediaQueryList();
		return Object.assign(t, { media: String(q), get matches() { return evalMedia(q); }, onchange: null, addListener() {}, removeListener() {} });
	};
	const SUPPORTED_PROPS = new Set([
		...INITIAL.keys(),
		"all", "animation", "appearance", "-webkit-appearance", "background", "background-color",
		"border", "border-bottom", "border-bottom-color", "border-bottom-style", "border-bottom-width",
		"border-collapse", "border-color", "border-image", "border-left", "border-left-color",
		"border-left-style", "border-left-width", "border-radius", "border-right", "border-right-color",
		"border-right-style", "border-right-width", "border-spacing", "border-style", "border-top",
		"border-top-color", "border-top-style", "border-top-width", "border-width", "bottom",
		"box-sizing", "caret-color", "color", "color-scheme", "column-rule", "column-rule-color",
		"columns", "container", "cursor", "direction", "display", "empty-cells", "fill", "fill-opacity",
		"fill-rule", "flex", "flex-flow", "font", "font-family", "font-feature-settings", "font-kerning",
		"font-optical-sizing", "font-size", "font-stretch", "font-style", "font-synthesis",
		"font-variant", "font-variation-settings", "font-weight", "gap", "grid", "grid-area",
		"grid-column", "grid-row", "grid-template", "height", "hyphens", "image-rendering", "inset",
		"inset-block", "inset-inline", "left", "letter-spacing", "line-height", "list-style",
		"list-style-image", "list-style-position", "list-style-type", "margin", "margin-block",
		"margin-bottom", "margin-inline", "margin-top", "mask", "opacity", "outline", "outline-color",
		"overflow", "overflow-wrap", "overflow-x", "overflow-y", "overscroll-behavior", "padding",
		"padding-block", "padding-block-end", "padding-block-start", "padding-bottom", "padding-inline",
		"padding-inline-end", "padding-inline-start", "padding-left", "padding-right", "padding-top",
		"paint-order", "place-content", "place-items", "place-self", "pointer-events", "position",
		"quotes", "right", "scroll-margin", "scroll-padding", "stroke", "stroke-dasharray",
		"stroke-dashoffset", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-opacity",
		"stroke-width", "tab-size", "text-align", "text-align-last", "text-decoration",
		"text-decoration-color", "text-decoration-line", "text-fill-color", "text-indent",
		"text-rendering", "text-shadow", "text-transform", "text-underline-offset", "text-wrap", "top",
		"transform", "transform-origin", "transition", "unicode-bidi", "visibility", "white-space",
		"width", "word-break", "word-spacing", "word-wrap", "writing-mode", "z-index",
		"-webkit-app-region", "-webkit-backdrop-filter", "-webkit-background-clip", "-webkit-filter",
		"-webkit-mask", "-webkit-mask-image", "-webkit-text-fill-color", "-webkit-user-select",
	]);
	const balancedCssValue = (val) => {
		let paren = 0,
			sq = 0,
			q = null;
		for (let i = 0; i < val.length; i++) {
			const ch = val[i];
			if (q) {
				if (ch === "\\") i++;
				else if (ch === q) q = null;
			} else if (ch === '"' || ch === "'") q = ch;
			else if (ch === "(") paren++;
			else if (ch === ")") {
				if (--paren < 0) return false;
			} else if (ch === "[") sq++;
			else if (ch === "]") {
				if (--sq < 0) return false;
			} else if ((ch === ";" || ch === "{" || ch === "}") && paren === 0 && sq === 0) return false;
		}
		return q === null && paren === 0 && sq === 0;
	};
	const SUPPORTS_ENUMS = {
		display: /^(block|inline|inline-block|flex|inline-flex|grid|inline-grid|contents|none|table|inline-table|table-row|table-cell|table-column|table-caption|table-row-group|table-header-group|table-footer-group|table-column-group|list-item|flow-root|ruby|subgrid|revert|revert-layer|initial|inherit|unset)$/i,
		position: /^(static|relative|absolute|fixed|sticky|revert|revert-layer|initial|inherit|unset)$/i,
		"mix-blend-mode": /^(normal|multiply|screen|overlay|darken|lighten|color-dodge|color-burn|hard-light|soft-light|difference|exclusion|hue|saturation|color|luminosity|plus-darker|plus-lighter|revert|revert-layer|initial|inherit|unset)$/i,
		"background-blend-mode": /^(normal|multiply|screen|overlay|darken|lighten|color-dodge|color-burn|hard-light|soft-light|difference|exclusion|hue|saturation|color|luminosity|revert|revert-layer|initial|inherit|unset)(\s*,\s*(normal|multiply|screen|overlay|darken|lighten|color-dodge|color-burn|hard-light|soft-light|difference|exclusion|hue|saturation|color|luminosity))*$/i,
		"container-type": /^(normal|size|inline-size|scroll-state|revert|revert-layer|initial|inherit|unset)(\s+(size|inline-size|scroll-state))*$/i,
		visibility: /^(visible|hidden|collapse|revert|revert-layer|initial|inherit|unset)$/i,
		"box-sizing": /^(content-box|border-box|revert|revert-layer|initial|inherit|unset)$/i,
		"pointer-events": /^(auto|none|visiblepainted|visiblefill|visiblestroke|visible|painted|fill|stroke|all|bounding-box|revert|revert-layer|initial|inherit|unset)$/i,
	};
	const COLOR_PROPS = new Set([
		"color",
		"background-color",
		"border-top-color",
		"border-right-color",
		"border-bottom-color",
		"border-left-color",
		"outline-color",
		"text-decoration-color",
		"caret-color",
		"column-rule-color",
		"accent-color",
		"fill",
		"stroke",
	]);
	const SYSTEM_COLORS = /^(canvas|canvastext|linktext|visitedtext|activetext|buttonface|buttontext|buttonborder|field|fieldtext|highlight|highlighttext|selecteditem|selecteditemtext|mark|marktext|graytext|accentcolor|accentcolortext)$/i;
	const REL_COLOR_RE = /^(rgba?|hsla?|hwba?|oklab|oklch|lab|lch|color)\(\s*from\s+([\s\S]+)\)$/i;
	const COLOR_SPACES_RE = /^(srgb|srgb-linear|display-p3|a98-rgb|prophoto-rgb|rec2020|xyz|xyz-d65|xyz-d50)$/i;
	const splitTopCommaCss = (s) => {
		const out = [];
		let depth = 0,
			q = null,
			start = 0;
		for (let i = 0; i < s.length; i++) {
			const ch = s[i];
			if (q) {
				if (ch === "\\") i++;
				else if (ch === q) q = null;
			} else if (ch === '"' || ch === "'") q = ch;
			else if (ch === "(") depth++;
			else if (ch === ")") depth--;
			else if (ch === "," && depth === 0) {
				out.push(s.slice(start, i).trim());
				start = i + 1;
			}
		}
		out.push(s.slice(start).trim());
		return out;
	};
	const replaceValidLightDark = (s, depth) => {
		if (!/light-dark\s*\(/i.test(s)) return s;
		let out = "";
		let i = 0;
		const re = /light-dark\s*\(/gi;
		for (;;) {
			re.lastIndex = i;
			const m = re.exec(s);
			if (!m) break;
			if (m.index > 0 && /[\w-]/.test(s[m.index - 1])) {
				out += s.slice(i, re.lastIndex);
				i = re.lastIndex;
				continue;
			}
			out += s.slice(i, m.index);
			let pd = 1,
				j = re.lastIndex;
			for (; j < s.length && pd > 0; j++) {
				if (s[j] === "(") pd++;
				else if (s[j] === ")") pd--;
			}
			if (pd !== 0) return null;
			const parts = splitTopCommaCss(s.slice(re.lastIndex, j - 1));
			if (parts.length !== 2 || !isSupportedColor(parts[0], depth + 1) || !isSupportedColor(parts[1], depth + 1)) return null;
			out += "#000000";
			i = j;
		}
		return out + s.slice(i);
	};
	const isSupportedColor = (raw, depth = 0) => {
		if (depth > 8) return false;
		const v = String(raw ?? "").trim();
		if (!v) return false;
		if (/^(transparent|currentcolor)$/i.test(v) || SYSTEM_COLORS.test(v)) return true;
		if (/\bvar\(/i.test(v)) return balancedCssValue(v);
		if (/^light-dark\s*\(/i.test(v) && v.endsWith(")")) {
			const parts = splitTopCommaCss(v.slice(v.indexOf("(") + 1, -1));
			return parts.length === 2 && isSupportedColor(parts[0], depth + 1) && isSupportedColor(parts[1], depth + 1);
		}
		const rm = REL_COLOR_RE.exec(v);
		if (rm) {
			const body = rm[2].trim();
			if (!body) return false;
			let end = 0,
				pd = 0;
			while (end < body.length) {
				const ch = body[end];
				if (ch === "(") pd++;
				else if (ch === ")") pd = Math.max(0, pd - 1);
				else if (pd === 0 && /\s/.test(ch)) break;
				end++;
			}
			const origin = body.slice(0, end);
			const rest = body.slice(end).trim();
			if (!rest || !isSupportedColor(origin, depth + 1)) return false;
			if (rm[1].toLowerCase() === "color") {
				const sp = /^([a-z0-9-]+)\s+\S/i.exec(rest);
				if (!sp || !COLOR_SPACES_RE.test(sp[1])) return false;
			}
			return true;
		}
		const flat = replaceValidLightDark(v, depth);
		if (flat === null) return false;
		if (L.media?.parseColor) return L.media.parseColor(flat) !== null;
		return true;
	};
	const supportsDecl = (prop, val) => {
		const p = String(prop ?? "").trim().toLowerCase();
		const v = String(val ?? "").replace(/\/\*[\s\S]*?\*\//g, "").trim();
		if (!p || !v) return false;
		if (/!\s*important\s*$/i.test(v)) return false;
		if (!balancedCssValue(v)) return false;
		if (p.startsWith("--")) return p.length > 2;
		if (!SUPPORTED_PROPS.has(p)) return false;
		if (/^(initial|inherit|unset|revert|revert-layer)$/i.test(v) || /\bvar\(/i.test(v)) return true;
		if (p in SUPPORTS_ENUMS) return SUPPORTS_ENUMS[p].test(v);
		if (p === "filter" || p === "-webkit-filter" || p === "backdrop-filter" || p === "-webkit-backdrop-filter") {
			return /^none$/i.test(v) || /(blur|brightness|contrast|drop-shadow|grayscale|hue-rotate|invert|opacity|saturate|sepia|url)\s*\(/i.test(v);
		}
		if (COLOR_PROPS.has(p)) {
			if ((p === "fill" || p === "stroke") && /^(none|context-fill|context-stroke|url\([\s\S]+\))$/i.test(v)) return true;
			if ((p === "caret-color" || p === "accent-color") && /^auto$/i.test(v)) return true;
			return isSupportedColor(v, 0);
		}
		return true;
	};
	const supportsCond = (cond) => {
		const raw = String(cond ?? "").replace(/\/\*[\s\S]*?\*\//g, "").trim();
		if (!raw) return false;
		const expr = !raw.startsWith("(") && !/^(not\b|selector\()/i.test(raw) && raw.includes(":") ? `(${raw})` : raw;
		return evalCondExpr(expr, (tok) => {
			if (tok.kind === "fn") {
				const sm = /^selector\(\s*([\s\S]+?)\s*\)$/i.exec(tok.raw);
				if (!sm) return false;
				try {
					compileList(sm[1]);
					return true;
				} catch {
					return false;
				}
			}
			if (tok.kind === "paren") {
				const inner = tok.inner;
				const sm = /^selector\(\s*([\s\S]+?)\s*\)$/i.exec(inner);
				if (sm) {
					try {
						compileList(sm[1]);
						return true;
					} catch {
						return false;
					}
				}
				const colon = inner.indexOf(":");
				if (colon <= 0) return false;
				const prop = inner.slice(0, colon).trim();
				const val = inner.slice(colon + 1).trim();
				return supportsDecl(prop, val);
			}
			return false;
		});
	};
	g.CSS = {
		supports: (a, b) => (b === undefined ? supportsCond(a) : supportsDecl(a, b)),
		escape: (s) =>
			String(s).replace(/([\0-\x1f\x7f]|^-?\d)|^-$|[^\w-\u0080-￿]/g, (ch, ctl) => {
				if (ch === "\0") return "�";
				if (ctl) return `\\${ch.charCodeAt(ch.length - 1).toString(16)} `.replace(/^\\2d /, "-").replace(/^-(\d)/, (m, d) => `-\\${d.charCodeAt(0).toString(16)} `);
				return `\\${ch}`;
			}),
		registerProperty() {},
		px: (n) => `${n}px`,
	};

	// ---------------------------------------------------------------- tree walking
	g.NodeFilter = {
		FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3,
		SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 0x1, SHOW_ATTRIBUTE: 0x2, SHOW_TEXT: 0x4, SHOW_CDATA_SECTION: 0x8, SHOW_PROCESSING_INSTRUCTION: 0x40, SHOW_COMMENT: 0x80, SHOW_DOCUMENT: 0x100, SHOW_DOCUMENT_TYPE: 0x200, SHOW_DOCUMENT_FRAGMENT: 0x400,
	};
	const shows = (what, n) => (what & (n.nodeType === 3 ? 0x4 : n.nodeType === 1 ? 0x1 : n.nodeType === 9 ? 0x100 : n.nodeType === 11 ? 0x400 : 0x80)) !== 0;
	// A tree walker as the DOM standard has it: each step goes from the
	// current node through the live tree, asking the filter only about the
	// nodes it passes (Chromium's). It made a list of every node under the
	// root on its first step, asking the filter about each, and found the
	// current node in it again at every step: a walk over the page's text
	// (uwu-ifier's, for every element added) took time growing with the
	// square of the page, and missed what a script added while it walked.
	class TreeWalker {
		constructor(root, what = 0xffffffff, filter = null) {
			touch();
			this.root = root;
			this.whatToShow = what;
			this.filter = filter;
			this.currentNode = root;
		}
		// 1 accept, 2 reject, 3 skip.
		_accepts(n) {
			if (!shows(this.whatToShow, n)) return 3;
			const f = this.filter;
			if (!f) return 1;
			return Number(typeof f === "function" ? f(n) : f.acceptNode(n));
		}
		nextNode() {
			let node = this.currentNode;
			let r = 1;
			for (;;) {
				while (r !== 2 && node.firstChild) {
					node = node.firstChild;
					r = this._accepts(node);
					if (r === 1) return (this.currentNode = node);
				}
				let next = null;
				for (let t = node; t; t = t.parentNode) {
					if (t === this.root) return null;
					if ((next = t.nextSibling)) break;
				}
				if (!next) return null;
				node = next;
				r = this._accepts(node);
				if (r === 1) return (this.currentNode = node);
			}
		}
		previousNode() {
			let node = this.currentNode;
			while (node !== this.root) {
				let sib = node.previousSibling;
				while (sib) {
					node = sib;
					let r = this._accepts(node);
					while (r !== 2 && node.lastChild) {
						node = node.lastChild;
						r = this._accepts(node);
					}
					if (r === 1) return (this.currentNode = node);
					sib = node.previousSibling;
				}
				if (node === this.root || !node.parentNode) return null;
				node = node.parentNode;
				if (this._accepts(node) === 1) return (this.currentNode = node);
			}
			return null;
		}
		_children(first) {
			let node = first ? this.currentNode.firstChild : this.currentNode.lastChild;
			while (node) {
				const r = this._accepts(node);
				if (r === 1) return (this.currentNode = node);
				if (r === 3) {
					const c = first ? node.firstChild : node.lastChild;
					if (c) {
						node = c;
						continue;
					}
				}
				for (;;) {
					const sib = first ? node.nextSibling : node.previousSibling;
					if (sib) {
						node = sib;
						break;
					}
					const p = node.parentNode;
					if (!p || p === this.root || p === this.currentNode) return null;
					node = p;
				}
			}
			return null;
		}
		firstChild() {
			return this._children(true);
		}
		lastChild() {
			return this._children(false);
		}
		parentNode() {
			let node = this.currentNode;
			while (node && node !== this.root) {
				node = node.parentNode;
				if (node && this._accepts(node) === 1) return (this.currentNode = node);
			}
			return null;
		}
		_siblings(next) {
			let node = this.currentNode;
			if (node === this.root) return null;
			for (;;) {
				let sib = next ? node.nextSibling : node.previousSibling;
				while (sib) {
					node = sib;
					const r = this._accepts(node);
					if (r === 1) return (this.currentNode = node);
					sib = next ? node.firstChild : node.lastChild;
					if (r === 2 || !sib) sib = next ? node.nextSibling : node.previousSibling;
				}
				node = node.parentNode;
				if (!node || node === this.root) return null;
				if (this._accepts(node) === 1) return null;
			}
		}
		nextSibling() {
			return this._siblings(true);
		}
		previousSibling() {
			return this._siblings(false);
		}
	}
	g.TreeWalker = TreeWalker;
	Document.prototype.createTreeWalker = (root, what, filter) => new TreeWalker(root, what, filter);
	// The root and every node under it, in tree order. A node its filter
	// rejects is passed over alone, unlike a tree walker's.
	class NodeIterator {
		constructor(root, what = 0xffffffff, filter = null) {
			Object.assign(this, { root, whatToShow: what, filter });
			const walker = new TreeWalker(root, what, filter);
			const step = (n, forward) => {
				if (forward) {
					if (n.firstChild) return n.firstChild;
					for (let t = n; t && t !== root; t = t.parentNode) if (t.nextSibling) return t.nextSibling;
					return null;
				}
				if (n === root) return null;
				let p = n.previousSibling;
				if (!p) return n.parentNode;
				while (p.lastChild) p = p.lastChild;
				return p;
			};
			this.referenceNode = root;
			this.pointerBeforeReferenceNode = true;
			Object.defineProperty(this, "_go", {
				value: (forward) => {
					let n = this.referenceNode;
					let stay = this.pointerBeforeReferenceNode === forward;
					for (;;) {
						if (!stay) n = step(n, forward);
						stay = false;
						if (!n) return null;
						if (walker._accepts(n) !== 1) continue;
						this.referenceNode = n;
						this.pointerBeforeReferenceNode = !forward;
						return n;
					}
				},
			});
		}
		nextNode() {
			return this._go(true);
		}
		previousNode() {
			return this._go(false);
		}
		detach() {}
	}
	g.NodeIterator = NodeIterator;
	Document.prototype.createNodeIterator = (root, what, filter) => new NodeIterator(root, what, filter);
	// A boundary point (node, offset) as the child indices down to its node,
	// then the offset: two points compare lexicographically, a prefix first.
	const pointPath = (n, o) => {
		const p = [o];
		for (let c = n; c.parentNode; c = c.parentNode) p.unshift(Array.prototype.indexOf.call(c.parentNode.childNodes, c));
		return p;
	};
	const cmpPath = (a, b) => {
		for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
		return a.length === b.length ? 0 : a.length < b.length ? -1 : 1;
	};
	const nodeLen = (n) => (n.nodeType === 3 || n.nodeType === 8 ? n._data.length : n.childNodes.length);
	const textNodes = (root, out = []) => {
		if (root.nodeType === 3) out.push(root);
		else for (const c of root.childNodes) textNodes(c, out);
		return out;
	};
	// What lies between a range's points, in a fragment: copied, or taken
	// out of the page.
	const contentsOf = (range, take) => {
		const [from, to] = [range._start(), range._end()];
		// Settled for every node first: taking one moves the others.
		const plan = (parent) => {
			const out = [];
			const at = pointPath(parent, 0).slice(0, -1);
			parent.childNodes.forEach((node, i) => {
				const [before, after] = [[...at, i], [...at, i + 1]];
				if (cmpPath(after, from) <= 0 || cmpPath(to, before) <= 0) return;
				if (cmpPath(from, before) <= 0 && cmpPath(after, to) <= 0) out.push({ node, whole: true });
				else if (node instanceof CharacterData) out.push({ node, text: [node === range.startContainer ? range.startOffset : 0, node === range.endContainer ? range.endOffset : node._data.length] });
				else out.push({ node, inner: plan(node) });
			});
			return out;
		};
		const apply = (steps, into) => {
			for (const { node, whole, text, inner } of steps) {
				if (whole) {
					into.appendChild(take ? node : node.cloneNode(true));
					continue;
				}
				const copy = node.cloneNode(false);
				into.appendChild(copy);
				if (text !== undefined) {
					copy.data = node._data.slice(...text);
					if (take) node.data = node._data.slice(0, text[0]) + node._data.slice(text[1]);
				} else apply(inner, copy);
			}
			return into;
		};
		const root = range.commonAncestorContainer;
		const steps = range.collapsed ? [] : root instanceof CharacterData ? [{ node: root, text: [range.startOffset, range.endOffset] }] : plan(root);
		return apply(steps, new DocumentFragment());
	};
	class Range {
		constructor() {
			this.startContainer = this.endContainer = doc;
			this.startOffset = this.endOffset = 0;
		}
		get commonAncestorContainer() {
			let a = this.startContainer;
			while (a && !a.contains(this.endContainer)) a = a.parentNode;
			return a ?? doc;
		}
		get collapsed() {
			return this.startContainer === this.endContainer && this.startOffset === this.endOffset;
		}
		_start() {
			return pointPath(this.startContainer, this.startOffset);
		}
		_end() {
			return pointPath(this.endContainer, this.endOffset);
		}
		setStart(n, o) {
			this.startContainer = n;
			this.startOffset = o;
			if (cmpPath(this._start(), this._end()) > 0) {
				this.endContainer = n;
				this.endOffset = o;
			}
		}
		setEnd(n, o) {
			this.endContainer = n;
			this.endOffset = o;
			if (cmpPath(this._start(), this._end()) > 0) {
				this.startContainer = n;
				this.startOffset = o;
			}
		}
		setStartBefore(n) {
			this.setStart(n.parentNode, Array.prototype.indexOf.call(n.parentNode.childNodes, n));
		}
		setStartAfter(n) {
			this.setStart(n.parentNode, Array.prototype.indexOf.call(n.parentNode.childNodes, n) + 1);
		}
		setEndBefore(n) {
			this.setEnd(n.parentNode, Array.prototype.indexOf.call(n.parentNode.childNodes, n));
		}
		setEndAfter(n) {
			this.setEnd(n.parentNode, Array.prototype.indexOf.call(n.parentNode.childNodes, n) + 1);
		}
		selectNode(n) {
			const parent = n.parentNode;
			if (!parent) return this.selectNodeContents(n);
			const i = Array.prototype.indexOf.call(parent.childNodes, n);
			this.startContainer = this.endContainer = parent;
			this.startOffset = i;
			this.endOffset = i + 1;
		}
		selectNodeContents(n) {
			this.startContainer = this.endContainer = n;
			this.startOffset = 0;
			this.endOffset = nodeLen(n);
		}
		collapse(toStart) {
			if (toStart) {
				this.endContainer = this.startContainer;
				this.endOffset = this.startOffset;
			} else {
				this.startContainer = this.endContainer;
				this.startOffset = this.endOffset;
			}
		}
		cloneRange() {
			const r = new Range();
			Object.assign(r, { startContainer: this.startContainer, startOffset: this.startOffset, endContainer: this.endContainer, endOffset: this.endOffset });
			return r;
		}
		intersectsNode(n) {
			const parent = n.parentNode;
			if (!parent) return true;
			const i = Array.prototype.indexOf.call(parent.childNodes, n);
			return cmpPath(this._end(), pointPath(parent, i)) > 0 && cmpPath(this._start(), pointPath(parent, i + 1)) < 0;
		}
		getBoundingClientRect() {
			return this.startContainer instanceof Element ? this.startContainer.getBoundingClientRect() : rectObj(null);
		}
		getClientRects() {
			return [];
		}
		createContextualFragment(h) {
			const f = new DocumentFragment();
			for (const n of parseHTML(String(h ?? ""), false, "div")) f.appendChild(n);
			return f;
		}
		cloneContents() {
			return contentsOf(this, false);
		}
		extractContents() {
			const all = this.commonAncestorContainer;
			let [node, offset] = [this.startContainer, this.startOffset];
			if (!node.contains(this.endContainer)) {
				while (node.parentNode !== all) node = node.parentNode;
				[node, offset] = [all, all.childNodes.indexOf(node) + 1];
			}
			const out = contentsOf(this, true);
			this.startContainer = this.endContainer = node;
			this.startOffset = this.endOffset = offset;
			return out;
		}
		deleteContents() {
			this.extractContents();
		}
		insertNode(n) {
			const { startContainer: at, startOffset: offset, collapsed } = this;
			const last = n instanceof DocumentFragment ? n.lastChild : n;
			if (at instanceof Text) at.parentNode.insertBefore(n, at.splitText(offset));
			else at.insertBefore(n, at.childNodes[offset] ?? null);
			if (collapsed && last) this.setEndAfter(last);
		}
		surroundContents(parent) {
			const inside = this.extractContents();
			parent.replaceChildren();
			this.insertNode(parent);
			parent.appendChild(inside);
			this.selectNode(parent);
		}
		detach() {}
		// The text between the two points: the text nodes in between, cut at
		// the ends.
		toString() {
			const s = this._start();
			const e = this._end();
			if (cmpPath(s, e) >= 0) return "";
			let out = "";
			for (const t of textNodes(this.commonAncestorContainer)) {
				const base = pointPath(t, 0).slice(0, -1);
				const len = t._data.length;
				const lo = t === this.startContainer ? this.startOffset : cmpPath(s, [...base, 0]) <= 0 ? 0 : -1;
				const hi = t === this.endContainer ? this.endOffset : cmpPath([...base, len], e) <= 0 ? len : -1;
				if (lo >= 0 && hi > lo) out += t._data.slice(lo, hi);
			}
			return out;
		}
	}
	g.Range = Range;
	// `window.getSelection()`: one range (as in Chrome), or the contents of
	// the input a plugin called `select()` on (the copy-to-clipboard trick).
	const selection = {
		_ranges: [],
		_control: null,
		get rangeCount() {
			return this._ranges.length;
		},
		get isCollapsed() {
			return !this._control && this._ranges.every((r) => r.collapsed);
		},
		get type() {
			return this._control || this._ranges.some((r) => !r.collapsed) ? "Range" : this._ranges.length ? "Caret" : "None";
		},
		get anchorNode() {
			return this._ranges[0]?.startContainer ?? null;
		},
		get anchorOffset() {
			return this._ranges[0]?.startOffset ?? 0;
		},
		get focusNode() {
			return this._ranges[0]?.endContainer ?? null;
		},
		get focusOffset() {
			return this._ranges[0]?.endOffset ?? 0;
		},
		getRangeAt(i) {
			const r = this._ranges[i];
			if (!r) throw new g.DOMException("The index is not in the allowed range.", "IndexSizeError");
			return r;
		},
		addRange(r) {
			this._control = null;
			if (this._ranges.length === 0) this._ranges = [r];
		},
		removeRange(r) {
			this._ranges = this._ranges.filter((x) => x !== r);
		},
		removeAllRanges() {
			this._ranges = [];
			this._control = null;
		},
		empty() {
			this.removeAllRanges();
		},
		collapse(n, o = 0) {
			this._control = null;
			if (!n) return this.removeAllRanges();
			const r = new Range();
			r.setStart(n, o);
			r.setEnd(n, o);
			this._ranges = [r];
		},
		setPosition(n, o) {
			this.collapse(n, o);
		},
		collapseToStart() {
			this._ranges[0]?.collapse(true);
		},
		collapseToEnd() {
			this._ranges[0]?.collapse(false);
		},
		selectAllChildren(n) {
			this._control = null;
			const r = new Range();
			r.selectNodeContents(n);
			this._ranges = [r];
		},
		setBaseAndExtent(a, ao, f, fo) {
			this._control = null;
			const r = new Range();
			r.setStart(a, ao);
			r.setEnd(f, fo);
			this._ranges = [r];
		},
		containsNode(n, partial) {
			const parent = n.parentNode;
			if (!parent) return false;
			const i = Array.prototype.indexOf.call(parent.childNodes, n);
			return this._ranges.some((r) => (partial ? r.intersectsNode(n) : cmpPath(r._start(), pointPath(parent, i)) <= 0 && cmpPath(pointPath(parent, i + 1), r._end()) <= 0));
		},
		modify() {},
		toString() {
			if (this._control) return String(this._control.value ?? this._control._value ?? "");
			return this._ranges.map((r) => r.toString()).join("");
		},
	};
	let dragFrom = null;
	// Where in a host's text the UI measured the pointer (a character
	// offset, UTF-16 as in the DOM): `{ el, offset }`, or null.
	const textPoint = (d) => {
		const p = d?.textPoint;
		const el = p && typeof p.key === "string" ? hosts.get(p.key) : null;
		return el && Number.isFinite(p.offset) ? { el, offset: Math.max(0, Math.floor(p.offset)) } : null;
	};
	// The text node and offset in it `offset` characters into `el`'s text.
	const textAt = (el, offset) => {
		const ts = textNodes(el);
		for (const t of ts) {
			if (offset <= t._data.length) return [t, offset];
			offset -= t._data.length;
		}
		const last = ts.at(-1);
		return last ? [last, last._data.length] : null;
	};
	// A press on one element and a release on another select the text from
	// one to the other, whole elements (the UI draws lyrics as one piece, so
	// no character positions come with a press): what a drag over text does
	// in a browser, for elements that allow it (`user-select`).
	const selectBetween = (a, b, dragged, pa, pb) => {
		// The UI measured both ends in characters (lyric lines): the
		// characters between them, as a browser selects them.
		if (pa && pb) {
			a = pa.el;
			b = pb.el;
		} else if (a === b && !dragged) return;
		const allowed = (el) => {
			try {
				return String(L.css?.computedStyle(el)?.getPropertyValue("user-select") ?? "").trim() !== "none";
			} catch {
				return true;
			}
		};
		if (!allowed(a) || !allowed(b)) return;
		if (pa && pb) {
			let s = textAt(pa.el, pa.offset);
			let e = textAt(pb.el, pb.offset);
			if (!s || !e) return;
			if (cmpPath(pointPath(...s), pointPath(...e)) > 0) [s, e] = [e, s];
			const r = new Range();
			r.setStart(...s);
			r.setEnd(...e);
			selection._control = null;
			selection._ranges = r.collapsed ? [] : [r];
			return;
		}
		if (a !== b && a.compareDocumentPosition(b) & 2) [a, b] = [b, a];
		const ta = textNodes(a);
		const tb = textNodes(b);
		if (ta.length === 0 || tb.length === 0) return;
		const r = new Range();
		r.setStart(ta[0], 0);
		r.setEnd(tb[tb.length - 1], tb[tb.length - 1]._data.length);
		selection._control = null;
		selection._ranges = [r];
	};
	Document.prototype.createRange = () => new Range();

	// ---------------------------------------------------------------- fonts
	class FontFace {
		constructor(family, source, desc = {}) {
			Object.assign(this, { family: String(family), source, status: "unloaded", style: "normal", weight: "normal", display: "auto", ...desc });
			const { promise, resolve } = Promise.withResolvers();
			this.loaded = promise;
			Object.defineProperty(this, "_ready", { value: resolve });
			this._by = L.currentPlugin?.();
		}
		load() {
			this.status = "loaded";
			this._ready(this);
			return this.loaded;
		}
	}
	g.FontFace = FontFace;
	const fontSet = new Set();
	const fontFaces = () => {
		const out = [];
		for (const f of fontSet) {
			const src = typeof f.source === "string" ? f.source : null;
			if (src) {
				const weight = String(f.weight ?? "").trim();
				const face = { family: f.family.replace(/^["']|["']$/g, ""), src };
				if (weight && weight !== "normal") face.weight = weight;
				out.push(face);
			}
		}
		return out;
	};
	const fonts = {
		status: "loaded",
		add: (f) => {
			if (f && f._by === undefined) f._by = L.currentPlugin?.();
			fontSet.add(f);
			f?.load?.();
			markDirty();
			return fonts;
		},
		delete: (f) => (markDirty(), fontSet.delete(f)),
		clear: () => (markDirty(), fontSet.clear()),
		has: (f) => fontSet.has(f),
		check: () => true,
		load: async () => [],
		forEach: (cb) => fontSet.forEach((f) => cb(f, f, fonts)),
		values: () => fontSet.values(),
		[Symbol.iterator]: () => fontSet.values(),
		get size() {
			return fontSet.size;
		},
		addEventListener() {},
		removeEventListener() {},
		onloadingdone: null,
	};
	fonts.ready = Promise.resolve(fonts);
	Object.defineProperty(Document.prototype, "fonts", { get: () => fonts, configurable: true });
	g.queryLocalFonts = async () => [];

	// ---------------------------------------------------------------- storage
	// localStorage: one persisted store shared by all plugins, like TIDAL's origin.
	// Cached in memory after first read; mutations persist only the changed key
	// so reads and single-key writes never clone or re-serialize the whole store.
	let lsCache = null;
	const lsLoad = () => {
		if (lsCache === null) {
			const d = Object.create(null);
			const raw = L.callOp("storage.local_get_all", null);
			if (raw && typeof raw === "object" && !Array.isArray(raw)) Object.assign(d, raw);
			lsCache = d;
		}
		return lsCache;
	};
	// A full store throws what Chromium throws: a DOMException named
	// QuotaExceededError (code 22), which plugins check for to make room.
	const lsWrapQuota = (fn) => {
		try {
			return fn();
		} catch (err) {
			if (/^QuotaExceededError\b/.test(String(err?.message))) throw new g.DOMException(err.message, "QuotaExceededError");
			throw err;
		}
	};
	L.forgetLocalStorage = (keys) => {
		if (lsCache === null) return;
		if (!Array.isArray(keys)) {
			lsCache = null;
			return;
		}
		for (const k of keys) delete lsCache[k];
	};
	// Storage, as Chromium's: the methods on Storage.prototype and each
	// stored item a named property of the object (`localStorage.k`,
	// `"k" in localStorage`, `Object.keys(localStorage)`, `delete
	// localStorage.k`, `JSON.stringify(localStorage)`), which never hides a
	// member of the prototype chain; assigning any string-named property
	// stores an item. `backend`: get/has/set/remove/clear/keys.
	const storageAreas = new WeakMap();
	const area = (s) => {
		const b = storageAreas.get(s);
		if (!b) throw new TypeError("Illegal invocation");
		return b;
	};
	const needArgs = (name, n, got) => {
		if (got < n) throw new TypeError(`Failed to execute '${name}' on 'Storage': ${n} argument${n > 1 ? "s" : ""} required, but only ${got} present.`);
	};
	class Storage {
		constructor() {
			throw new TypeError("Illegal constructor");
		}
		get length() {
			return area(this).keys().length;
		}
		key(i) {
			needArgs("key", 1, arguments.length);
			return area(this).keys()[Number(i) >>> 0] ?? null;
		}
		getItem(k) {
			needArgs("getItem", 1, arguments.length);
			const b = area(this);
			return b.has(String(k)) ? b.get(String(k)) : null;
		}
		setItem(k, v) {
			needArgs("setItem", 2, arguments.length);
			area(this).set(String(k), String(v));
		}
		removeItem(k) {
			needArgs("removeItem", 1, arguments.length);
			area(this).remove(String(k));
		}
		clear() {
			area(this).clear();
		}
	}
	Object.defineProperty(Storage.prototype, Symbol.toStringTag, { value: "Storage", configurable: true });
	g.Storage = Storage;
	D.makeStorage = (backend) => {
		const target = Object.create(Storage.prototype);
		const visible = (p) => typeof p === "string" && !(p in target) && backend.has(p);
		const proxy = new Proxy(target, {
			get: (t, p, rc) => (visible(p) ? backend.get(p) : Reflect.get(t, p, rc)),
			set: (t, p, v, rc) => {
				if (typeof p !== "string") return Reflect.set(t, p, v, rc);
				backend.set(p, String(v));
				return true;
			},
			has: (t, p) => visible(p) || Reflect.has(t, p),
			deleteProperty: (t, p) => {
				if (visible(p)) {
					backend.remove(p);
					return true;
				}
				return Reflect.deleteProperty(t, p);
			},
			ownKeys: (t) => [...backend.keys().filter((k) => !(k in t)), ...Reflect.ownKeys(t)],
			getOwnPropertyDescriptor: (t, p) => (visible(p) ? { value: backend.get(p), writable: true, enumerable: true, configurable: true } : Reflect.getOwnPropertyDescriptor(t, p)),
			defineProperty: (t, p, d) => {
				if (typeof p !== "string" || !("value" in d)) return Reflect.defineProperty(t, p, d);
				backend.set(p, String(d.value));
				return true;
			},
		});
		storageAreas.set(proxy, backend);
		return proxy;
	};
	D.mapStorage = () => {
		const m = new Map();
		return D.makeStorage({
			get: (k) => m.get(k),
			has: (k) => m.has(k),
			set: (k, v) => void m.set(k, v),
			remove: (k) => void m.delete(k),
			clear: () => m.clear(),
			keys: () => [...m.keys()],
		});
	};
	const own = Object.prototype.hasOwnProperty;
	g.localStorage = D.makeStorage({
		get: (k) => lsLoad()[k],
		has: (k) => own.call(lsLoad(), k),
		set: (k, v) => {
			const d = lsLoad();
			if (own.call(d, k) && d[k] === v) return;
			lsWrapQuota(() => L.callOp("storage.local_set", { key: k, value: v }));
			d[k] = v;
		},
		remove: (k) => {
			const d = lsLoad();
			if (!own.call(d, k)) return;
			delete d[k];
			L.callOp("storage.local_del", { key: k });
		},
		clear: () => {
			lsCache = Object.create(null);
			L.callOp("storage.local_clear", null);
		},
		keys: () => Object.keys(lsLoad()),
	});
	g.sessionStorage = D.mapStorage();

	// <canvas>, Path2D, ImageData, Image loading and createImageBitmap are
	// in media.js.
	let imageOverrides = null;
	L.setImageOverrides = (map) => {
		const next = map && Object.keys(map).length ? { ...map } : null;
		const prevJson = imageOverrides ? L.stringify(imageOverrides) : "";
		const nextJson = next ? L.stringify(next) : "";
		if (prevJson === nextJson) return;
		imageOverrides = next;
		markDirty();
	};
	// Parse XML strictly enough for DOMParser("application/xml"): preserves
	// tag/attribute case, handles CDATA and namespace prefixes (`p:tag` ->
	// localName `tag`), and flags malformed markup with `<parsererror>`.
	const parseXML = (text) => {
		const d = new Document();
		const s = String(text ?? "");
		const fail = (msg) => {
			const root = createEl("parsererror", "http://www.mozilla.org/newlayout/xml/parsererror.xml");
			const tn = new Text(msg);
			root.childNodes.push(tn);
			tn.parentNode = root;
			d.childNodes = [root];
			root.parentNode = d;
			return d;
		};
		const stack = [];
		let rootEl = null;
		let i = 0;
		const n = s.length;
		const addText = (t) => {
			if (!t || stack.length === 0) return;
			const parent = stack[stack.length - 1].el;
			const last = parent.childNodes.at(-1);
			if (last instanceof Text) last._data += t;
			else {
				const tn = new Text(t);
				parent.childNodes.push(tn);
				tn.parentNode = parent;
			}
		};
		while (i < n) {
			const lt = s.indexOf("<", i);
			if (lt < 0) {
				const tail = s.slice(i);
				if (stack.length > 0) addText(decode(tail));
				else if (tail.trim()) return fail("Unexpected text outside XML root");
				break;
			}
			if (lt > i) {
				const chunk = s.slice(i, lt);
				if (stack.length > 0) addText(decode(chunk));
				else if (chunk.trim()) return fail("Unexpected text before XML root");
			}
			i = lt;
			if (s.startsWith("<!--", i)) {
				const end = s.indexOf("-->", i + 4);
				if (end < 0) return fail("Unterminated XML comment");
				if (stack.length > 0) {
					const c = new Comment(s.slice(i + 4, end));
					stack[stack.length - 1].el.childNodes.push(c);
					c.parentNode = stack[stack.length - 1].el;
				}
				i = end + 3;
				continue;
			}
			if (s.startsWith("<![CDATA[", i)) {
				const end = s.indexOf("]]>", i + 9);
				if (end < 0 || stack.length === 0) return fail("Invalid CDATA section");
				addText(s.slice(i + 9, end));
				i = end + 3;
				continue;
			}
			if (s.startsWith("<?", i)) {
				const end = s.indexOf("?>", i + 2);
				if (end < 0) return fail("Unterminated processing instruction");
				i = end + 2;
				continue;
			}
			if (s.startsWith("<!", i)) {
				const end = s.indexOf(">", i + 2);
				if (end < 0) return fail("Unterminated declaration");
				i = end + 1;
				continue;
			}
			if (s[i + 1] === "/") {
				const end = s.indexOf(">", i + 2);
				if (end < 0) return fail("Unterminated closing tag");
				const qname = s.slice(i + 2, end).trim();
				if (stack.length === 0 || stack[stack.length - 1].qname !== qname) return fail(`Mismatched closing tag </${qname}>`);
				stack.pop();
				i = end + 1;
				continue;
			}
			const m = /^<([A-Za-z_][\w:.-]*)/.exec(s.slice(i, i + 128));
			if (!m) return fail("Malformed XML tag");
			const qname = m[1];
			const colon = qname.indexOf(":");
			const local = colon >= 0 ? qname.slice(colon + 1) : qname;
			i += m[0].length;
			const el = createEl(local, SVG_NS);
			if (colon >= 0) el._prefix = qname.slice(0, colon);
			let selfClose = false;
			let closed = false;
			for (;;) {
				while (i < n && /\s/.test(s[i])) i++;
				if (i >= n) break;
				if (s[i] === ">") {
					i++;
					closed = true;
					break;
				}
				if (s[i] === "/" && s[i + 1] === ">") {
					selfClose = true;
					closed = true;
					i += 2;
					break;
				}
				const am = /^[A-Za-z_][\w:.-]*/.exec(s.slice(i, i + 256));
				if (!am) return fail("Malformed XML attribute");
				const an = am[0];
				i += an.length;
				while (i < n && /\s/.test(s[i])) i++;
				if (s[i] !== "=") return fail(`Expected '=' after attribute ${an}`);
				i++;
				while (i < n && /\s/.test(s[i])) i++;
				const q = s[i];
				if (q !== '"' && q !== "'") return fail(`Expected quote for attribute ${an}`);
				const end = s.indexOf(q, i + 1);
				if (end < 0) return fail(`Unterminated attribute ${an}`);
				const val = decode(s.slice(i + 1, end));
				i = end + 1;
				el._attrs.set(an, val);
				if (an !== an.toLowerCase()) el._hasUpperAttr = true;
			}
			if (!closed) return fail(`Unterminated tag <${qname}>`);
			if (stack.length === 0) {
				if (rootEl !== null) return fail("Multiple XML root elements");
				rootEl = el;
				d.childNodes = [el];
				el.parentNode = d;
			} else {
				const parent = stack[stack.length - 1].el;
				parent.childNodes.push(el);
				el.parentNode = parent;
			}
			if (!selfClose) stack.push({ el, qname });
		}
		if (rootEl === null || stack.length !== 0) return fail("Incomplete XML document");
		return d;
	};
	const HEAD_TAGS = words("base link meta noscript script style template title");
	g.DOMParser = class DOMParser {
		parseFromString(text, type) {
			touch();
			const mime = String(type ?? "");
			if (/^(?:application|text)\/xml$|^\S+\+xml$/.test(mime.split(";")[0].trim().toLowerCase()) && !/svg/i.test(mime)) {
				return parseXML(text);
			}
			const d = new Document();
			const svg = /svg|xml/.test(mime);
			const [h, head, b] = [createEl("html"), createEl("head"), createEl("body")];
			const put = (parent, n) => {
				parent.childNodes.push(n);
				n.parentNode = parent;
			};
			put(d, h);
			put(h, head);
			put(h, b);
			const nodes = parseHTML(String(text ?? ""), svg, "div");
			if (svg && nodes.find((n) => n instanceof Element)) {
				d.childNodes = [nodes.find((n) => n instanceof Element)];
				d.childNodes[0].parentNode = d;
				return d;
			}
			// Its own `<html>`, `<head>` and `<body>`, or none: then what
			// belongs in a head goes there until the first other thing.
			let inBody = false;
			const same = (to, from) => {
				for (const [k, v] of from._attrs) if (!to._attrs.has(k)) to.setAttribute(k, v);
			};
			const place = (list) => {
				for (const n of list) {
					const name = n instanceof Element ? n.localName : "";
					if (name === "html") {
						same(h, n);
						place([...n.childNodes]);
					} else if (name === "head") {
						same(head, n);
						for (const c of n.childNodes) put(head, c);
					} else if (name === "body") {
						same(b, n);
						inBody = true;
						for (const c of n.childNodes) put(b, c);
					} else if (!inBody && HEAD_TAGS.has(name)) put(head, n);
					else if (inBody || !(n instanceof Text) || /\S/.test(n._data)) {
						inBody ||= name !== "" || n instanceof Text;
						put(b, n);
					}
				}
			};
			place(nodes);
			return d;
		}
	};
	// As XML: an empty element closes itself, and a namespace is declared
	// where it starts (an image made from a drawn svg needs its own).
	const serializeXML = (node, outer) => {
		if (node instanceof Document || node instanceof DocumentFragment) return node.childNodes.map((n) => serializeXML(n, outer)).join("");
		if (node instanceof Text) return escText(node._data);
		if (!(node instanceof Element)) return serialize(node);
		const ns = node.namespaceURI ?? "";
		let s = `<${node.localName}`;
		if (ns !== outer && !node._attrs.has("xmlns") && (ns !== "" || outer !== "")) s += ` xmlns="${ns}"`;
		for (const k of node._attrs.keys()) s += ` ${k}="${escAttr(node.getAttribute(k) ?? "")}"`;
		if (node._style?.length && !node._attrs.has("style")) s += ` style="${escAttr(node._style.cssText)}"`;
		if (node.childNodes.length === 0 && (ns !== HTML_NS || VOID.has(node.localName))) return ns === HTML_NS ? `${s} />` : `${s}/>`;
		return `${s}>${node.childNodes.map((n) => serializeXML(n, ns)).join("")}</${node.localName}>`;
	};
	g.XMLSerializer = class XMLSerializer {
		serializeToString(n) {
			return serializeXML(n, "");
		}
	};
	g.requestIdleCallback = (cb) => setTimeout(() => cb({ didTimeout: false, timeRemaining: () => 10 }), 1);
	g.cancelIdleCallback = (id) => clearTimeout(id);
	g.customElements = { define() {}, get: () => undefined, whenDefined: () => Promise.resolve(), upgrade() {} };
	g.getComputedStyle = (el, pseudo) => {
		// Asking for a style runs the style pass a frame would.
		if (fresh.size) D.styleTick();
		if (L.css?._animOn && L.css._animAt !== D.genSum()) L.css.checkAnimReflow();
		if (pseudo == null && el instanceof Element && L.css) return new ComputedStyle(el);
		return L.css ? L.css.computedStyle(el, pseudo) : declProxy(new CSSStyleDeclaration());
	};
})();
