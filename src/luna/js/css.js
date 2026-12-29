// Plugin CSS: <style> elements, constructed stylesheets (adoptedStyleSheets,
// insertRule, replaceSync), the cascade (specificity, order, !important,
// inline styles), custom properties with var() fallbacks, @media and
// @supports, @font-face. dom.js asks compute() for the resolved style of
// every element when it builds the overlay.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const D = L.dom;
	const { CSSStyleDeclaration, declProxy, splitDecls } = D;
	// Plugin and theme CSS together stop here: every cascade and every
	// overlay flush pays for all of it. A sheet larger than this alone is
	// not even parsed.
	const MAX_CSS_BYTES = 4 << 20;

	// ---------------------------------------------------------------- text helpers
	// These read a sheet of hundreds of kB: each jumps with a regular
	// expression to the next character that matters (a quote, a bracket, a
	// stop) and slices, instead of walking and copying one character at a
	// time.
	//
	// From a quote at `i`: the index after its closing quote, or at an
	// unescaped newline (CSS Syntax Level 3 bad-string recovery), or, when the
	// text ends inside it, `-j` where the scan stopped.
	const skipQuoted = (s, i) => {
		const q = s[i];
		let j = i + 1;
		for (; j < s.length; j++) {
			const ch = s[j];
			if (ch === "\\") {
				if (s[j + 1] === "\r" && s[j + 2] === "\n") j += 2;
				else j++;
			} else if (ch === q) return j + 1;
			else if (ch === "\n" || ch === "\r" || ch === "\f") return j;
		}
		return -j;
	};
	const COMMENT_OR_QUOTE = /\/\*|["']/g;
	const stripComments = (s) => {
		if (!s.includes("/*")) return s;
		let out = "",
			i = 0;
		for (;;) {
			COMMENT_OR_QUOTE.lastIndex = i;
			const m = COMMENT_OR_QUOTE.exec(s);
			if (!m) return out + s.slice(i);
			if (m[0] === "/*") {
				out += s.slice(i, m.index);
				const end = s.indexOf("*/", m.index + 2);
				if (end < 0) return out;
				i = end + 2;
			} else {
				const j = skipQuoted(s, m.index);
				if (j < 0) return out + s.slice(i);
				out += s.slice(i, j);
				i = j;
			}
		}
	};
	const untilRes = new Map();
	// Read from `i` up to the first top-level char in `stops`; returns [text, index].
	const readUntil = (s, i, stops) => {
		let re = untilRes.get(stops);
		if (!re) untilRes.set(stops, (re = new RegExp(`["'()\\[\\]${stops.replace(/[\]\\^-]/g, "\\$&")}]`, "g")));
		let depth = 0;
		const st = i;
		for (;;) {
			re.lastIndex = i;
			const m = re.exec(s);
			if (!m) {
				i = Math.max(i, s.length);
				break;
			}
			i = m.index;
			const ch = m[0];
			if (depth === 0 && stops.includes(ch)) break;
			if (ch === '"' || ch === "'") {
				const j = skipQuoted(s, i);
				if (j < 0) {
					i = -j;
					break;
				}
				i = j;
				continue;
			}
			if (ch === "(" || ch === "[") depth++;
			else if (ch === ")" || ch === "]") depth = Math.max(0, depth - 1);
			i++;
		}
		return [s.slice(st, i), i];
	};
	const BRACE_OR_QUOTE = /[{}"']/g;
	// After a "{" at i-1: the block body and the index after the matching "}".
	const readBlock = (s, i) => {
		let depth = 1;
		const st = i;
		for (;;) {
			BRACE_OR_QUOTE.lastIndex = i;
			const m = BRACE_OR_QUOTE.exec(s);
			if (!m) {
				i = Math.max(i, s.length);
				break;
			}
			i = m.index;
			const ch = m[0];
			if (ch === "{") depth++;
			else if (ch === "}") {
				if (--depth === 0) break;
			} else {
				const j = skipQuoted(s, i);
				if (j < 0) {
					i = -j;
					break;
				}
				i = j;
				continue;
			}
			i++;
		}
		return [s.slice(st, i), i + 1];
	};

	// ---------------------------------------------------------------- CSSOM
	class CSSRule {
		constructor(sheet, parent) {
			this.parentStyleSheet = sheet ?? null;
			this.parentRule = parent ?? null;
		}
	}
	Object.assign(CSSRule, { STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, NAMESPACE_RULE: 10, SUPPORTS_RULE: 12 });
	let nextSheetId = 1;
	const treeIds = new WeakMap();
	let nextTreeId = 1;
	const treeIdOf = (t) => {
		if (!t) return 0;
		let id = treeIds.get(t);
		if (!id) treeIds.set(t, (id = nextTreeId++));
		return id;
	};
	const isSheetConnected = (sh) => {
		if (!sh) return false;
		if (sh === mainUa || sh === tidal || sh === tidalAuthor || sh === themedTidal || sh === looks || sh === userAgentSheet) return true;
		if (sh.ownerNode) return !!sh.ownerNode.isConnected;
		if (g.document._adopted?.includes(sh)) return true;
		return (D.shadowRoots?.() ?? []).some((r) => r._adopted?.includes(sh));
	};
	const ruleChanged = (sh) => {
		if (!sh) return;
		sh._ver = (sh._ver ?? 1) + 1;
		if (isSheetConnected(sh)) D.cssChanged();
	};
	class CSSStyleRule extends CSSRule {
		constructor(sel, body, sheet, parent) {
			super(sheet, parent);
			this._isRule = true;
			this._sel = String(sel).trim();
			this._decl = new CSSStyleDeclaration(this);
			this._decl._setSilently(body);
			this.cssRules = [];
			this._parsed = undefined;
		}
		get type() {
			return 1;
		}
		get selectorText() {
			return this._sel;
		}
		set selectorText(v) {
			this._sel = String(v).trim();
			this._parsed = undefined;
			this._ruleSig = undefined;
			ruleChanged(this.parentStyleSheet);
		}
		get style() {
			return (this._proxy ??= declProxy(this._decl));
		}
		set style(v) {
			this._decl.cssText = v;
		}
		_styleChanged() {
			this._ruleSig = undefined;
			ruleChanged(this.parentStyleSheet);
		}
		get cssText() {
			return `${this._sel} { ${this._decl.cssText} }`;
		}
		get selectors() {
			if (this._parsed === undefined) {
				try {
					this._parsed = D.sel.parse(this._sel);
				} catch {
					this._parsed = null;
				}
			}
			return this._parsed;
		}
	}
	class CSSGroupingRule extends CSSRule {
		constructor(cond, body, sheet, parent) {
			super(sheet, parent);
			this.conditionText = String(cond).trim();
			this.cssRules = parseRules(body, sheet, this);
		}
		insertRule(text, index = 0) {
			const rs = parseRules(String(text), this.parentStyleSheet, this);
			if (!rs.length) throw new g.DOMException("Failed to parse the rule", "SyntaxError");
			this.cssRules.splice(index, 0, rs[0]);
			ruleChanged(this.parentStyleSheet);
			return index;
		}
		deleteRule(i) {
			this.cssRules.splice(i, 1);
			ruleChanged(this.parentStyleSheet);
		}
	}
	class CSSMediaRule extends CSSGroupingRule {
		get type() {
			return 4;
		}
		get media() {
			return { mediaText: this.conditionText, length: 1, item: () => this.conditionText };
		}
		get active() {
			return D.evalMedia(this.conditionText);
		}
		get cssText() {
			return `@media ${this.conditionText} { ${this.cssRules.map((r) => r.cssText).join(" ")} }`;
		}
	}
	class CSSSupportsRule extends CSSGroupingRule {
		get type() {
			return 12;
		}
		get active() {
			return g.CSS.supports(this.conditionText);
		}
		get cssText() {
			return `@supports ${this.conditionText} { ${this.cssRules.map((r) => r.cssText).join(" ")} }`;
		}
	}
	const parseContainerPrelude = (cond) => {
		const raw = String(cond ?? "").trim();
		const m = /^([a-zA-Z_-][\w-]*)\s+([\s\S]+)$/.exec(raw);
		if (m && !/^(not|and|or)$/i.test(m[1])) {
			return { name: m[1], query: m[2].trim() };
		}
		return { name: "", query: raw };
	};
	const evalStyleQuery = (inner, vars) => {
		const trimmed = String(inner ?? "").trim();
		if (!trimmed) return false;
		if (/^not\b/i.test(trimmed) || trimmed.startsWith("(") || /\s+(and|or)\s+/i.test(trimmed)) {
			return D.evalCondExpr(trimmed, (tok) => {
				if (tok.kind === "paren") return evalStyleQuery(tok.inner, vars);
				return false;
			});
		}
		const colon = trimmed.indexOf(":");
		if (colon < 0) {
			const prop = trimmed;
			if (!prop.startsWith("--")) return false;
			const cur = vars?.get(prop);
			return cur !== undefined && String(cur).trim() !== "";
		}
		const prop = trimmed.slice(0, colon).trim();
		const want = trimmed.slice(colon + 1).trim();
		if (!prop.startsWith("--")) return false;
		const cur = vars?.get(prop);
		if (cur === undefined) return false;
		const norm = (s) => fastResolve(String(s), vars).trim().replace(/\s+/g, " ").toLowerCase();
		return norm(cur) === norm(want);
	};
	const evalContainerQuery = (query, ctx) => {
		const q = String(query ?? "").trim();
		if (!q) return false;
		return D.evalCondExpr(q, (tok) => {
			if (tok.kind === "fn") {
				const sm = /^style\(\s*([\s\S]+?)\s*\)$/i.exec(tok.raw);
				if (sm) return evalStyleQuery(sm[1], ctx?.vars ?? baseVars());
				return false;
			}
			if (tok.kind === "paren") {
				const sm = /^style\(\s*([\s\S]+?)\s*\)$/i.exec(tok.inner);
				if (sm) return evalStyleQuery(sm[1], ctx?.vars ?? baseVars());
				return D.evalFeatureExpr(tok.inner, ctx);
			}
			return false;
		});
	};
	class CSSContainerRule extends CSSGroupingRule {
		constructor(cond, body, sheet, parent) {
			super(cond, body, sheet, parent);
			const parsed = parseContainerPrelude(cond);
			this.containerName = parsed.name;
			this.containerQuery = parsed.query;
		}
		get type() {
			return 0;
		}
		get active() {
			return evalContainerQuery(this.containerQuery, { width: g.innerWidth, height: g.innerHeight, vars: rootVarsForContainer() });
		}
		get cssText() {
			return `@container ${this.conditionText} { ${this.cssRules.map((r) => r.cssText).join(" ")} }`;
		}
	}
	class CSSLayerBlockRule extends CSSGroupingRule {
		get type() {
			return 0;
		}
		get name() {
			return this.conditionText;
		}
		get active() {
			return true;
		}
		get cssText() {
			return this.conditionText ? `@layer ${this.conditionText} { ${this.cssRules.map((r) => r.cssText).join(" ")} }` : `@layer { ${this.cssRules.map((r) => r.cssText).join(" ")} }`;
		}
	}
	class CSSTransparentGroupRule extends CSSGroupingRule {
		constructor(name, cond, body, sheet, parent) {
			super(cond, body, sheet, parent);
			this._name = name;
		}
		get type() {
			return 0;
		}
		get active() {
			return true;
		}
		get cssText() {
			return `@${this._name}${this.conditionText ? ` ${this.conditionText}` : ""} { ${this.cssRules.map((r) => r.cssText).join(" ")} }`;
		}
	}
	class CSSOtherRule extends CSSRule {
		constructor(name, prelude, body, sheet, parent) {
			super(sheet, parent);
			this.name = name;
			this._prelude = String(prelude).trim();
			this._body = body;
			this.cssRules = [];
		}
		get type() {
			return /keyframes/.test(this.name) ? 7 : this.name === "import" ? 3 : 0;
		}
		get cssText() {
			return this._body === null ? `@${this.name} ${this._prelude};` : `@${this.name} ${this._prelude} { ${this._body} }`;
		}
	}
	class CSSFontFaceRule extends CSSRule {
		constructor(body, sheet, parent) {
			super(sheet, parent);
			this._decl = new CSSStyleDeclaration(this);
			this._decl._setSilently(body);
		}
		get type() {
			return 5;
		}
		get style() {
			return declProxy(this._decl);
		}
		_styleChanged() {
			ruleChanged(this.parentStyleSheet);
		}
		get cssText() {
			return `@font-face { ${this._decl.cssText} }`;
		}
	}
	// Style rule body: declarations, plus nested rules (CSS nesting).
	const styleRule = (sel, body, sheet, parent, out) => {
		if (!body.includes("{")) {
			out.push(new CSSStyleRule(sel, body, sheet, parent));
			return;
		}
		let decls = "";
		const nested = [];
		let i = 0;
		while (i < body.length) {
			const [pre, j] = readUntil(body, i, ";{");
			if (body[j] === "{") {
				const [inner, k] = readBlock(body, j + 1);
				nested.push([pre.trim(), inner]);
				i = k;
			} else {
				decls += `${pre};`;
				i = j + 1;
			}
		}
		out.push(new CSSStyleRule(sel, decls, sheet, parent));
		const parents = splitTopComma(sel);
		const isSimpleCompound = (s) => !/[\s>+~,]/.test(s.replace(/\[[^\]]*\]|\([^)]*\)/g, ""));
		const hasTopAmp = (p) => {
			let q = null;
			for (let idx = 0; idx < p.length; idx++) {
				const ch = p[idx];
				if (q) {
					if (ch === "\\") idx++;
					else if (ch === q) q = null;
				} else if (ch === '"' || ch === "'") q = ch;
				else if (ch === "&") return true;
			}
			return false;
		};
		const replaceAmp = (p, par) => {
			const complex = !isSimpleCompound(par);
			const startsTag = /^[a-zA-Z_-]/.test(par);
			let res = "",
				q = null;
			for (let idx = 0; idx < p.length; idx++) {
				const ch = p[idx];
				if (q) {
					res += ch;
					if (ch === "\\") res += p[++idx] ?? "";
					else if (ch === q) q = null;
				} else if (ch === '"' || ch === "'") {
					q = ch;
					res += ch;
				} else if (ch === "&") {
					const prev = p[idx - 1] ?? "";
					const next = p[idx + 1] ?? "";
					const gluedBefore = prev !== "" && !/[\s>+~,(]/.test(prev);
					const gluedAfterTag = /[a-zA-Z_-]/.test(next);
					const needWrap = (complex && (gluedBefore || idx > 0)) || (gluedBefore && startsTag) || gluedAfterTag;
					res += needWrap ? `:is(${par})` : par;
				} else res += ch;
			}
			return res;
		};
		for (const [pre, inner] of nested) {
			if (pre.startsWith("@")) {
				const rs = parseRules(`${pre} { ${sel} { ${inner} } }`, sheet, parent);
				out.push(...rs);
				continue;
			}
			const full = splitTopComma(pre)
				.flatMap((p) => parents.map((par) => (hasTopAmp(p) ? replaceAmp(p, par) : `${par} ${p}`)))
				.join(", ");
			styleRule(full, inner, sheet, parent, out);
		}
	};
	const splitTopComma = (s) => {
		const out = [];
		let i = 0;
		while (i <= s.length) {
			const [p, j] = readUntil(s, i, ",");
			out.push(p.trim());
			i = j + 1;
		}
		return out.filter(Boolean);
	};
	const SPACE_OR_SEMI = /[\s;]*/y;
	const parseRules = (text, sheet, parent) => {
		const s = stripComments(String(text ?? ""));
		const out = [];
		let i = 0;
		while (i < s.length) {
			SPACE_OR_SEMI.lastIndex = i;
			i += SPACE_OR_SEMI.exec(s)[0].length;
			if (i >= s.length) break;
			if (s[i] === "}") {
				i++;
				continue;
			}
			const [pre, j] = readUntil(s, i, ";{}");
			const prelude = pre.trim();
			if (s[j] !== "{") {
				// statement at-rule (@import, @charset, @layer a, b;) or junk
				if (prelude.startsWith("@")) {
					const m = /^@([\w-]+)\s*([\s\S]*)$/.exec(prelude);
					if (m) out.push(new CSSOtherRule(m[1].toLowerCase(), m[2], null, sheet, parent));
				}
				i = j + 1;
				continue;
			}
			const [body, k] = readBlock(s, j + 1);
			i = k;
			if (prelude.startsWith("@")) {
				const m = /^@([\w-]+)\s*([\s\S]*)$/.exec(prelude);
				if (!m) continue;
				const name = m[1].toLowerCase();
				const cond = m[2];
				if (name === "media") out.push(new CSSMediaRule(cond, body, sheet, parent));
				else if (name === "supports") out.push(new CSSSupportsRule(cond, body, sheet, parent));
				else if (name === "container") out.push(new CSSContainerRule(cond, body, sheet, parent));
				else if (name === "layer") out.push(new CSSLayerBlockRule(cond, body, sheet, parent));
				else if (name === "scope" || name === "document" || name === "-moz-document") out.push(new CSSTransparentGroupRule(name, cond, body, sheet, parent));
				else if (name === "font-face") out.push(new CSSFontFaceRule(body, sheet, parent));
				else out.push(new CSSOtherRule(name, cond, body, sheet, parent));
			} else if (prelude) styleRule(prelude, body, sheet, parent, out);
		}
		return out;
	};

	class StyleSheet {}
	class CSSStyleSheet extends StyleSheet {
		constructor(opts = {}) {
			super();
			this._id = nextSheetId++;
			this._ver = 1;
			this._by = L.currentPlugin?.();
			this.cssRules = [];
			this._disabled = !!opts.disabled;
			this.ownerNode = null;
			this.ownerRule = null;
			this.href = null;
			this.title = null;
			this.type = "text/css";
			this._media = opts.media ?? "";
		}
		get rules() {
			return this.cssRules;
		}
		// Turning a sheet off or on restyles the page, as in Chromium.
		get disabled() {
			return this._disabled;
		}
		set disabled(v) {
			if (!!v === this._disabled) return;
			this._disabled = !!v;
			ruleChanged(this);
		}
		get media() {
			return { mediaText: String(this._media), length: this._media ? 1 : 0, item: () => this._media, appendMedium() {}, deleteMedium() {} };
		}
		insertRule(text, index = 0) {
			const rs = parseRules(String(text), this, null);
			if (!rs.length) throw new g.DOMException(`Failed to parse the rule '${text}'`, "SyntaxError");
			if (index < 0 || index > this.cssRules.length) throw new g.DOMException("Index out of range", "IndexSizeError");
			this.cssRules.splice(index, 0, ...rs);
			this._cssom = true;
			ruleChanged(this);
			return index;
		}
		addRule(sel, style, index) {
			return this.insertRule(`${sel} { ${style} }`, index ?? this.cssRules.length);
		}
		deleteRule(i) {
			this.cssRules.splice(i, 1);
			this._cssom = true;
			ruleChanged(this);
		}
		removeRule(i) {
			this.deleteRule(i ?? 0);
		}
		replaceSync(text) {
			text = String(text ?? "");
			this.cssRules = text.length > MAX_CSS_BYTES ? [] : parseRules(text, this, null);
			this._cssom = true;
			ruleChanged(this);
		}
		replace(text) {
			try {
				this.replaceSync(text);
				return Promise.resolve(this);
			} catch (e) {
				return Promise.reject(e);
			}
		}
	}
	Object.assign(g, { CSSRule, CSSStyleRule, CSSMediaRule, CSSSupportsRule, CSSContainerRule, CSSFontFaceRule, CSSGroupingRule, CSSStyleSheet, StyleSheet });

	// A <style> element's sheet: reparsed when its text changes, unless the
	// plugin edited the sheet through the CSSOM since.
	const sheetOf = (el) => {
		// A plugin window's `<link rel="stylesheet">` holds the sheet it
		// loaded (page.js).
		const text = el.localName === "link" ? (el._linkText ?? "") : el.textContent;
		let sh = el._sheet;
		if (!sh) {
			sh = el._sheet = new CSSStyleSheet({ media: el.getAttribute("media") ?? "" });
			sh.ownerNode = el;
			sh._src = null;
		}
		const media = el.getAttribute("media") ?? "";
		if (sh._media !== media) {
			sh._media = media;
			sh._ver++;
		}
		if (sh._src !== text) {
			sh._src = text;
			sh.cssRules = text.length > MAX_CSS_BYTES ? [] : parseRules(text, sh, null);
			sh._cssom = false;
			sh._ver++;
			// New text is a new sheet in Chromium: it starts on.
			if (el.localName === "style") sh._disabled = false;
		}
		// A `<link disabled>` is off; a `<style>` has no such attribute.
		if (el.localName === "link") {
			const dis = el.hasAttribute("disabled");
			if (sh._linkDisabled !== dis) {
				sh._linkDisabled = dis;
				sh._disabled = dis;
				sh._ver++;
			}
		}
		return sh;
	};
	const styleElementDirty = (el) => {
		if (el._sheet) {
			el._sheet._src = null;
			el._sheet._ver = (el._sheet._ver ?? 1) + 1;
		}
	};
	const sheetAttrChanged = (el, name) => {
		const sh = el._sheet;
		if (sh && name === "media") sh._media = el.getAttribute("media") ?? "";
		if (el.localName === "link") {
			if (sh && name === "disabled") sh._disabled = sh._linkDisabled = el.hasAttribute("disabled");
			else if (name === "href") {
				el._linkState = undefined;
				el._linkText = undefined;
			} else if (name === "rel") {
				if (/\bstylesheet\b/i.test(el.getAttribute("rel") ?? "")) {
					if (sh) sh._disabled = !!sh._linkDisabled;
				} else {
					el._linkState = undefined;
					el._linkText = undefined;
					if (sh) sh._disabled = true;
				}
			}
		}
		if (sh) sh._ver = (sh._ver ?? 1) + 1;
	};
	const styleElements = () => {
		const out = [];
		for (const e of D.descendants(g.document)) {
			if (e.localName === "style") out.push(e);
			else if (L.page && e.localName === "link") {
				// One a script put in the page loads now.
				if (e._linkState === undefined) L.pageLink?.(e);
				if (typeof e._linkText === "string" && /\bstylesheet\b/i.test(e.getAttribute("rel") ?? "")) out.push(e);
			}
		}
		return out;
	};
	// A shadow tree's own sheets: its `<style>` elements, then the sheets
	// adopted into it, as Chromium orders them.
	const treeSheets = (root) => {
		const list = D.descendants(root)
			.filter((e) => e.localName === "style")
			.map(sheetOf);
		return Object.assign(list, { item: (i) => list[i] ?? null });
	};
	const documentSheets = () => {
		const list = styleElements().map(sheetOf);
		return Object.assign(list, { item: (i) => list[i] ?? null });
	};

	// TIDAL's rules that join the cascade only while a theme's sheet is in the
	// document: the look with no theme is Tidalfast's own, which leaves them
	// out. The search pill's frosted glass (TIDAL 2.47.0's rule, three
	// classes deep) is drawn under a theme alone, the maintainer's decision;
	// its colour there is what a theme's lighter rule for the pill loses to.
	const makeInternalSheet = (text) => {
		const sh = new CSSStyleSheet();
		sh._src = text;
		sh.cssRules = parseRules(text, sh, null);
		return sh;
	};
	let themedTidal = null;
	const themedTidalSheet = () => {
		if (!themedTidal) {
			themedTidal = makeInternalSheet(
				":is(._container_cb5cbe4 ._searchFieldWithPopover_267e090) .searchFieldWithinSearchFieldWithPopover { backdrop-filter: var(--frosted-glass-nav-blur, blur(20px) saturate(180%)); background: var(--frosted-glass-floating-surface, #282828bf); }\n" +
					// The header pills' hover fill (TIDAL 2.47.0's `._primary_1d16h_6:not(
					// ._disabledFunctionally_1d16h_1):hover`, its dark-mode tokens): a
					// theme's lighter fill for the pill gives way to it while the pointer
					// is over the pill, an `!important` one (Catppuccin's) stays.
					"._primary_1d16h_6:not(._disabledFunctionally_1d16h_1):hover { background-color: var(--market-button-normal-variant-primary-rank-hover-state-background-color, rgba(255, 255, 255, 0.35)); }\n" +
					"._secondary_1d16h_7:not(._disabledFunctionally_1d16h_1):hover { background-color: var(--market-button-normal-variant-secondary-rank-hover-state-background-color, rgba(255, 255, 255, 0.15)); }\n" +
					// A caption's own colour token (TIDAL 2.47.0's `[data-wave-color=
					// "textDefault"]` rule): a theme's text token colours it over the
					// button's colour it would inherit (the Cotton Candy Nights family's
					// playlist captions). With no such token the rule says nothing and
					// Tidalfast's own colour stays. `textSecondary` is left out: TIDAL's
					// own class rules, which Tidalfast does not carry, beat it on the
					// meta lines and card subtitles that have it.
					'[data-wave-color="textDefault"] { color: var(--wave-color-text-main); }\n' +
					// The parts TIDAL 2.47.0 colours by a class or tag of their own:
					// a theme's lighter rule (Meteor Night's `* { color }`) does
					// not reach them, where it does the elements inside with no
					// colour of their own. Tidalfast draws those colours itself.
					// TIDAL's own rules (tidal_cascade.js) say this for the
					// others; these have no fact there.
					"._utilityButtons_4d7aaf9 button, ._submenuItem_3d0e609 ._label_cd5bc9e, div._searchField_b2eb7f7 input, ._button_wl3o7_17, .wave-badge-color-high, ._artistCreatorText_b699bdf, ._badgeCounter_bd84d2f, ._sectionHeader_f4932eb, ._textWhite_1lyag_319 { color: revert; }\n" +
					// The Collection row's arrow, TIDAL 2.47.0's `._arrowRight_f57b400:is(
					// ._navigationItem_4e9deae ._icon_b8b52c1) { color: var(--market-core-
					// text-30-color) }`, three classes deep.
					"._arrowRight_f57b400:is(._navigationItem_4e9deae ._icon_b8b52c1) { color: revert; }\n" +
					// The parts TIDAL gives corners or a shadow by a class of their own:
					// a lighter rule (Synthwave '77's `* { border-radius: 0; box-shadow:
					// none }`) does not reach those either. TIDAL's own rules
					// (tidal_cascade.js) say this for the others; these have no fact
					// there.
					"._artworkContainer_3cdbf46, ._badgeCounter_bd84d2f, ._contentItem_684cbbe, ._coverArt_79d862c, ._link_0c5cc7e, ._link_5308097, ._nativeRange_7e12413, ._navigationItem_4e9deae, ._round_5776dee { border-radius: revert; }\n" +
					// The header art's corners and shadow, which TIDAL sets by
					// rules heavier than one class (`._artwork_1d717fe._artwork_1d717fe`,
					// `._image_d7a36dc img`, `:is(._coverArtContainer_2eafdf9
					// ._coverArt_79d862c) img`): a theme's lighter rule (Meteor
					// Night's `img` and `[class*="artwork"]` corners and shadow)
					// does not reach them, a heavier one does.
					"._artwork_1d717fe._artwork_1d717fe, ._image_d7a36dc img, :is(._coverArtContainer_2eafdf9 ._coverArt_79d862c) img { border-radius: revert; }\n" +
					"._shadow_32a27bc img, :is(._coverArtContainer_2eafdf9 ._coverArt_79d862c) img { box-shadow: revert; }\n" +
					"._artworkContainer_3cdbf46, ._artwork_b010eae, ._coverArt_79d862c, ._nativeRange_7e12413, ._searchInput_79eecb3, ._smallHeader_f2c3791, ._syncButton_8b33227 { box-shadow: revert; }",
			);
		}
		return themedTidal;
	};

	// ---------------------------------------------------------------- rule index
	// What TIDAL's own stylesheet does to its containers that a plugin can
	// take over by copying their class: the fullscreen now-playing container
	// covers the view (betterFullscreen swaps in its own player). A button a
	// plugin puts among the player bar's utility buttons gets TIDAL's
	// button look there: a transparent 32 x 32 box with its icon at 16 x 16
	// (OneClickLyrics' button, whose SVG says 32px). An artist card's
	// picture is a circle that a theme's plain `[class*="image"]` radius
	// (Meteor Night's, one class deep) does not change in TIDAL, while a
	// deeper rule (Giorgeous's `[class*="_card_"] [class*="_imageContainer_"]
	// [class*="round"]`) or an `!important` one (Tidal TUI's) does. A queue
	// row's artist line has TIDAL's own grey, which a theme's catch-all `*
	// { color }` (Meteor Night's white) does not reach in TIDAL and a class
	// rule does (`initial`: the app's own colour). A navigation row has
	// TIDAL's own colour on its class, so a theme's rule for a tag (Synthwave
	// '77's `button { color }`, which the Collection row is) does not reach
	// it in TIDAL and a class rule does. Its words take the row's
	// colour over a theme's catch-all `* { color }` (Meteor Night's white
	// leaves TIDAL's inactive rows dim), while any rule naming them (one
	// class, TidalCustomTheme's `[class^="_marketText_"]`) still wins: the
	// rule adds no weight of its own. The row's icon has no colour of its
	// own in TIDAL, so the catch-all reaches it (white under Meteor Night).
	// The playing playlist's name in the sidebar and the queue's playing
	// title keep TIDAL's teal and accent through its own rules for their
	// quality classes (TIDAL 2.46.0, captured under Meteor Night's `* {
	// color }`), which a rule with more weight still beats (Blur's
	// `[class*="_marketText_"] { color: ... !important }`).
	// A track list's playing title has TIDAL's own rule as it is
	// (`._textHigh_bbc1075 { color: var(--wave-color-solid-accent-fill) }`,
	// TIDAL 2.46.0): a theme's accent colours it, a catch-all does not.
	// A context menu's title is in TIDAL's contrast token as it stands at
	// the menu: Cotton Candy Nights sets the token to black on
	// `._contextMenu_` alone, and TIDAL 2.46.0 draws the title black there
	// (white with no theme).
	// TIDAL's play queue panel is grey glass of its own (TIDAL 2.46.0:
	// `._container_b3e8f28 { background: linear-gradient(...) }` with a
	// backdrop blur): a theme's `background-color` lies under it (Blur,
	// Abyss Neptune, Lunallena), its `background` shorthand or
	// `background-image` replaces it (the cotton candy family, Solo v2).
	// Tidalfast draws that glass natively; the host only says it survived.
	const PANEL_GLASS = "linear-gradient(rgba(60, 60, 60, 0.35) 0%, rgba(70, 70, 70, 0.35) 100%)";
	// Its own half-point border too (TIDAL 2.46.0's `._container_b3e8f28 {
	// border: .5px solid rgba(255, 255, 255, .1) }`), drawn natively while
	// it stands: a theme's `border-style` and `border-color` for the panel
	// (the cotton candy family's) recolour TIDAL's line, as in TIDAL.
	const PANEL_BORDER = "0.5px solid rgba(255, 255, 255, 0.1)";
	// TIDAL's layout variables on its root (TIDAL 2.46.0's own sheet, the
	// narrow window's values under 577 points): themes size and shift their
	// boxes by them (the cotton candy family's `.mainContent {
	// padding-bottom: var(--miniPlayerHeight) }`). The container row's own
	// `--sidebarWidth` and `--playQueueWidth` are the app's real widths.
	const TIDAL_ROOT =
		":root { --pageWidth: 1500px; --resonancePageMaxWidth: 92vw; --pageHorizontalMargin: 28px; --pageHorizontalMarginWide: 48px; --pageBottomMargin: 48px; --pageMaxWidth: calc(var(--pageWidth) - var(--pageHorizontalMargin)); --headerHeight: 56px; --footerHeight: 96px; --tabbarHeight: 56px; --sidebarWidth: 240px; --responsiveSidebarWidth: 20vw; --collapsedSidebarWidth: 78px; --windowsTitleBarHeight: 30px; --miniPlayerHeight: 88px; --miniPlayerClearance: calc(var(--miniPlayerHeight) + 24px); --floating-panel-border-radius: 16px; }\n" +
		"@media (max-width: 576px) { :root { --pageHorizontalMargin: 16px; --pageHorizontalMarginWide: 20px; --pageBottomMargin: 20px; --miniPlayerHeight: 72px; --floating-panel-border-radius: 32px; } }\n" +
		".is-desktop-app { --floating-panel-border-radius: 12px; }\n" +
		// Its stacking levels and the profile gradient, which plugins build
		// on (betterFullscreen lays its background at `--z-index-low` and its
		// words at `--z-index-high` over a backdrop of the gradient).
		":root { --user-profile-linear-gradient: linear-gradient(160deg, #50a581 1.22%, #2e4958 40.51%, #0c0c0c 79.07%); --z-index-low: 10; --z-index-header: 20; --z-index-sidebar: 50; --z-index-play-queue: 45; --z-index-floating-aside: 70; --z-index-player: 80; --z-index-floating-aside-over-player: 90; --z-index-play-queue-over-player: 91; --z-index-search-popup: 95; --z-index-modal: 500; --z-index-context-menu: 550; --z-index-drag-layer: 600; --z-index-notifications: 700; --z-index-overlay: 900; --z-index-high-backdrop: 950; --z-index-high: 1000; }\n";
	let mainUa = null;
	const mainUaSheet = () => {
		if (!mainUa) {
			mainUa = makeInternalSheet(
				":where([popover]:not(:popover-open)) { display: none; }\n" +
					":where(dialog:not([open])) { display: none; }\n" +
					":where([popover]:popover-open) { position: fixed; }\n" +
					":where(dialog:modal) { position: fixed; }\n",
			);
		}
		return mainUa;
	};
	let tidal = null;
	const tidalSheet = () => {
		if (!tidal) {
			tidal = makeInternalSheet(
				TIDAL_ROOT +
					// TIDAL 2.46.0's fullscreen now-playing section, in the root:
					// it covers the window, black, and shows only while the root
					// is `.is-fullscreen` (betterFullscreen takes its place with
					// its own player, copying its class).
					'[class^="_fullscreen_"] { background-color: var(--market-core-fill-black-color, #000); opacity: 0; pointer-events: none; z-index: 80; position: fixed; inset: 0; }\n' +
					'.is-fullscreen [class^="_fullscreen_"], .is-compact-mode [class^="_fullscreen_"] { opacity: 1; pointer-events: auto; }\n' +
					// The badge's words take the tier's colour over a theme's rule
					// on all of TIDAL's text (`._marketText_ { color }`).
					":root { --market-core-teal-text-color: #16d8a7; --market-core-yellow-text-color: #ffbf00; }\n" +
					// A disabled button in the player is at half strength
					// (TIDAL 2.46.0's own rule): OneClickLyrics' button for a
					// song without words.
					":is(._player_8c80ae6 button):disabled { opacity: 0.5; }\n",
			);
		}
		return tidal;
	};
	// TIDAL's own host-element cascade rules that only matter when at least one
	// author stylesheet (theme or plugin `<style>` / `adoptedStyleSheets`) is
	// active. Keeping these (especially the `:hover` row play-button rules) off
	// when no author stylesheets exist avoids running `:hover` matching and
	// per-row cascade work on every scroll frame with 0 themes installed.
	let tidalAuthor = null;
	const tidalAuthorSheet = () => {
		if (!tidalAuthor) {
			tidalAuthor = makeInternalSheet(
				// TIDAL's own `withBackground` buttons (the queue button) keep
				// their disc: the bare button's look is for plugin buttons
				// that copy its class. Its padding, border and fill weigh
				// nothing: TIDAL's button has the browser's padding and lighter
				// rules of its own, so a theme's `button` or `*` rule sets them.
				'[class^="_utilityButtons_"] > button:where(:not(.withBackground)) { display: flex; width: 32px; height: 32px; align-items: center; justify-content: center; cursor: pointer; }\n' +
					':where([class^="_utilityButtons_"] > button:not(.withBackground)) { padding: 1px 6px; border: 0; background-color: transparent; }\n' +
					'[class^="_utilityButtons_"] > button svg { width: 16px; height: 16px; }\n' +
					"._high_4b5525b ._badgeText_1c9dd30 { color: var(--market-core-teal-text-color); }\n" +
					"._max_894bc7c ._badgeText_1c9dd30 { color: var(--market-core-yellow-text-color); }\n" +
					"._soundOutputButton_a6d011c { min-width: 32px; min-height: 32px; }\n" +
					"._artistVariant_63c8c96 ._round_5776dee { border-radius: 50%; }\n" +
					"._artistText_73966a1 { color: initial; }\n" +
					"._navigationItem_4e9deae { color: initial; }\n" +
					":where(._navigationItem_4e9deae) > ._marketText_1lyag_1 { color: initial; }\n" +
					"._qualityHigh_39ef787:is(._textContent_462c76e ._title_8b245d1, ._textContent_462c76e ._subtitle_c0fd197) { color: initial; }\n" +
					"._qualityMax_749cef8:is(._textContent_462c76e ._title_8b245d1, ._textContent_462c76e ._subtitle_c0fd197) { color: initial; }\n" +
					"._textHigh_ee6a2ff, ._textHigh_ee6a2ff span { color: initial; }\n" +
					"._textMax_26ee91a, ._textMax_26ee91a span { color: initial; }\n" +
					"._textHigh_bbc1075 { color: var(--wave-color-solid-accent-fill); }\n" +
					"._textMax_002bfe5 { color: var(--wave-color-solid-rainbow-yellow-fill); }\n" +
					"._title_2bc5e10 { color: var(--wave-color-solid-contrast-fill); }\n" +
					'[data-test="progress-indicator"] { background-color: currentColor; }\n' +
					"._knob_34bda21 { background-color: var(--wave-color-solid-contrast-fill); }\n" +
					"._tableHeader_ebaf366, ._trackcells-sort_ecf19dd, ._button_c25ce4d, ._contextMenuButton_4c9ff38, ._gray_c82f8e6 { color: var(--wave-color-opacity-contrast-fill-thick); }\n" +
					// TIDAL's medium market buttons (the header's Play and
					// Shuffle) set their text in 16 points, so `em` in a
					// theme's corners for them is 16 (TIDAL 2.46.0, computed).
					":where(._marketButton_1d16h_1._medium_1d16h_4) { font-size: 16px; }\n" +
					// An album's and playlist's title is TIDAL's 32-point
					// title text: `em` in a theme's lengths for it is 32
					// (the cotton candy family's `translateY(-.4em)` is 12.8).
					":where(.wave-text-title-bold) { font-size: 32px; }\n" +
					// TIDAL 2.47.0's player scrubber timestamps are 12px so `em`
					// rules (such as 1.05em -> 12.6px) resolve against 12px.
					':where(p._paragraph10_1lyag_156[class*="_scrubberTime_"], ._scrubberTime_f2b9e3c, ._text_518b2d4, time[class*="_scrubberTimeText_"]) { font-size: 12px; }\n' +
					// The search pill has no shadow of its own (TIDAL 2.47.0's
					// rule, three classes deep): a theme's lighter rule for the
					// pill's `._container_` class (the cotton candy family's
					// drop shadow on every `._container_f1be359`) does not
					// reach it in TIDAL, a rule as deep or deeper does.
					":is(._container_cb5cbe4 ._searchFieldWithPopover_267e090) .searchFieldWithinSearchFieldWithPopover { box-shadow: none; }\n" +
					// TIDAL 2.47.0 colours its library rows and My Collection's
					// links by class (`._contentItem_684cbbe`, `._submenuItem_
					// 3d0e609`, the open one's `_selected_` or `_active_`: its
					// grey and white tokens), so a theme's lighter rule (Cotton
					// Candy Nights' `a { color }`) does not reach them there, a
					// rule as heavy does. Tidalfast draws those colours itself:
					// `revert` leaves them to it.
					"._contentItem_684cbbe { color: revert; }\n" +
					"._contentItem_684cbbe._selected_ae83ba5 { color: revert; }\n" +
					"._submenuItem_3d0e609 { color: revert; }\n" +
					"._submenuItem_3d0e609._active_c099c70 { color: revert; }\n" +
					// TIDAL centres the artist backdrop with `left: 50%; transform:
					// translateX(-50%)`; recording `left: 50%` lets box_transform
					// cancel a theme's matching `-50%` centering translate.
					"._profileBackground_87495fe { left: 50%; }\n" +
					`._container_b3e8f28 { background-image: ${PANEL_GLASS}; border: ${PANEL_BORDER}; }`,
			);
		}
		return tidalAuthor;
	};
	// TIDAL's hover-only card/tile/cover/row play overlays stay invisible
	// until their card or row is hovered, so theme rules that paint their
	// fill or shadow only show on hover. Kept out of `tidalAuthorSheet()` so
	// widget-only plugin CSS never activates host `:hover` tracking.
	let tidalHover = null;
	const tidalHoverSheet = () => {
		if (!tidalHover) {
			const cardHover = ':where([class*="_imageContainer_"]:hover, [data-test="tile"]:hover, ._card_38c6c04:hover, ._cellContainer_19b23ad:hover)';
			const rowHover = ':where(._tableRow_299a426:hover, tr._rowContainer_ebb4cfc:hover, [data-test="tracklist-row"]:hover)';
			tidalHover = makeInternalSheet(
				"._overlay_91ba65b, ._fxHoverControls_cb86dc6, ._overlay_aab3645, ._overlay_e10407a, ._playButton_4942431, ._playButton_19e2b1e, ._invisiblePlayButton_53eb685 { opacity: 0; }\n" +
					`${cardHover} ._overlay_91ba65b, ${cardHover} ._fxHoverControls_cb86dc6, ${cardHover} ._overlay_aab3645, ${cardHover} ._overlay_e10407a, ${cardHover} ._playButton_19e2b1e, ${rowHover} ._playButton_4942431, ${rowHover} ._playButton_19e2b1e, ._overlay_91ba65b:hover, ._fxHoverControls_cb86dc6:hover, ._overlay_aab3645:hover, ._overlay_e10407a:hover, ._playButton_4942431:hover, ._playButton_19e2b1e:hover { opacity: 1; }`,
			);
		}
		return tidalHover;
	};
	// TIDAL's look of its own elements, for plugin elements that copy their
	// class (AltPlay's sidebar link takes `a[data-test=sidebar-music]`'s
	// `_navigationItem_`), measured in TIDAL 2.43.2: a 208 x 40 row (its box
	// with the padding), 16 in
	// from the sidebar's edges, 8 padding and gap, 12 corners, 14-point
	// semibold at 55 % white; white on a 10 % white fill when selected.
	// The now-playing header's tabs (TIDAL 2.46.0's `_toggleButton_934359e`,
	// LangRomanizer's button copies the Lyrics tab's classes) look like the pills Tidalfast draws
	// beside them: 30 high, 11 in, 14-point semibold in their grey, a white
	// pill with near-black words when pressed (TIDAL's own tabs all look
	// alike too).
	// Tidalfast draws its own elements itself, so these never apply to them.
	let looks = null;
	const looksSheet = () => {
		if (!looks) {
			looks = makeInternalSheet(
				'[class*="_navigationItem_"] { display: flex; align-items: center; gap: 8px; padding: 8px; margin: 0 16px; width: 192px; height: 24px; border-radius: 12px; font-size: 14px; font-weight: 600; color: rgba(255, 255, 255, 0.55); }' +
					'[class*="_navigationItem_"][class*="_selected_"] { color: rgb(255, 255, 255); background-color: rgba(255, 255, 255, 0.1); }' +
					'[class*="_toggleButton_934359e"] { display: flex; align-items: center; height: 30px; padding: 0 11px; border-radius: 15px; font-size: 14px; font-weight: 600; color: #b4b4b8; }' +
					'[class*="_toggleButton_934359e"][aria-pressed="true"] { color: #101010; background-color: #fff; }' +
					'[class^="_utilityButtons_"] > button:where(:not(.withBackground)) { display: flex; width: 32px; height: 32px; align-items: center; justify-content: center; cursor: pointer; }' +
					':where([class^="_utilityButtons_"] > button:not(.withBackground)) { padding: 1px 6px; border: 0; background-color: transparent; }' +
					'[class^="_utilityButtons_"] > button svg { width: 16px; height: 16px; }' +
					"._soundOutputButton_a6d011c { min-width: 32px; min-height: 32px; }",
			);
		}
		return looks;
	};
	// A plugin window's page: the browser's own sheet (page.js), first and
	// outside the document, as Chromium's is not one of `document.styleSheets`.
	let userAgentSheet = null;
	const setUserAgentSheet = (text) => {
		userAgentSheet = new CSSStyleSheet();
		userAgentSheet.replaceSync(String(text));
		D.markDirty?.();
	};
	let index = null;
	let indexKey = "";
	// Nothing in the document changed since the index was checked: reuse it
	// without looking at every style element (getComputedStyle in a loop).
	let warnedCss = false;
	// What the index was built for, compared without building the key
	// (`getComputedStyle` asks once per element of a page walk).
	let indexAt = [];
	const POSITIONAL = new Set(["nth-child", "nth-last-child", "nth-of-type", "nth-last-of-type", "first-child", "last-child", "only-child", "first-of-type", "last-of-type", "only-of-type", "empty"]);
	const readsPseudo = (c, name) => c.pseudos.some((p) => p.name === name || [...(p.list ?? []), ...(p.nth?.of ?? [])].some((x) => x.steps.some((st) => readsPseudo(st.c, name))));
	const hoverOwn = (c) => ({ ...c, pseudos: [], pe: false, scope: false });
	const hoverKey = (c) => [c.tag, c.ids, c.classes, c.attrs];
	const hoverSubjectObjs = new Map();
	const hoverSubject = (c) => {
		const own = hoverOwn(c);
		const key = JSON.stringify(hoverKey(own));
		if (!hoverSubjectObjs.has(key)) hoverSubjectObjs.set(key, own);
		return hoverSubjectObjs.get(key);
	};
	const bare = (c) => ({ ...c, pseudos: [], pe: false, scope: false });
	const hasIn = (c) => c.pseudos.some((p) => p.name === "has" || (p.list ?? []).some((x) => x.steps.some((st) => hasIn(st.c))));
	const sibComb = (s) => s !== undefined && (s.comb === "+" || s.comb === "~");
	const hasReadsSiblings = (steps) =>
		steps.some((st, k) => {
			if (hasIn(st.c) && (sibComb(st) || sibComb(steps[k + 1]))) return true;
			return st.c.pseudos.some(
				(p) =>
					(p.name === "has" && p.list.some((x) => x.steps.some(sibComb))) ||
					(p.nth?.of ?? []).some((x) => x.steps.some((s) => hasIn(s.c))) ||
					[...(p.list ?? []), ...(p.nth?.of ?? [])].some((x) => hasReadsSiblings(x.steps)),
			);
		});
	const PSEUDO_KINDS = new Set(["before", "after", "track", "thumb", "selection", "scrollbar", "scrollbar-track", "scrollbar-thumb", "scrollbar-thumb-hover"]);
	const sheetSize = (sh) => (sh._szVer === sh._ver ? sh._sz : ((sh._szVer = sh._ver), (sh._sz = (sh._src ?? "").length || sh.cssRules.reduce((n, r) => n + (r.cssText?.length ?? 0), 0))));
	let tidalHoverItems = null;
	let tidalActiveItems = null;
	const buildTidalStateItems = (pseudoName, pairs) => {
		const out = [];
		for (const [state, how] of pairs)
			for (const name of Object.keys(CASCADE?.states?.[state] ?? {})) {
				const m = /^([a-z][a-z0-9-]*)(?:\.(.+)|(_[A-Za-z0-9]+_)\*|@(.+)|#(.+))?$/.exec(name);
				if (!m) continue;
				const q = (v) => JSON.stringify(v);
				const sel = m[2] !== undefined ? `${m[1]}[class~=${q(m[2])}]` : m[3] ? `${m[1]}[class*=${q(m[3])}]` : m[4] !== undefined ? `${m[1]}[data-test=${q(m[4])}]` : m[5] !== undefined ? `${m[1]}[id=${q(m[5])}]` : m[1];
				let list;
				try {
					list = D.sel.parse(how === "self" ? `${sel}:${pseudoName}` : `:${pseudoName} ${sel}`);
				} catch (_) {
					continue;
				}
				for (const s of list) {
					const c = hoverOwn(s.steps[0].c);
					const subject = how === "down" ? hoverSubject(s.steps.at(-1).c) : null;
					const key = JSON.stringify([hoverKey(c), how, subject && hoverKey(subject), false]);
					out.push([key, { c, how, subject, sib: false, tidalOnly: true }]);
				}
			}
		return out;
	};
	const compileSheet = (sh, tree, own, pluginOnly, sizeKey, themeDefault = false) => {
		const cache = (sh._cache ??= new Map());
		const prev = cache.get(tree);
		if (prev && prev.ver === (sh._ver ?? 1) && prev.own === own && prev.pluginOnly === pluginOnly && prev.themeDefault === themeDefault && (!prev.hasMedia || prev.sizeKey === sizeKey)) return prev;
		let hasMedia = false;
		const rules = [];
		const layerOps = [];
		let anonLayerIdx = 0;
		const normalizeLayerName = (raw) => {
			const parts = String(raw ?? "")
				.trim()
				.split(".")
				.map((s) => s.trim());
			if (!parts.length || parts.some((s) => !s || /\s/.test(s))) return null;
			return parts.join(".");
		};
		const fonts = [];
		const keyframes = [];
		const initials = [];
		const regVars = new Set();
		const attrNames = new Set();
		const ownAttrs = new Set();
		const ownIds = new Set();
		const ownTests = new Map();
		const varNames = new Set();
		const hoverItems = new Map();
		const activeItems = new Map();
		const sibItems = new Map();
		const hasItems = new Map();
		const hasSigs = [];
		const pseudoSigs = [];
		let hover = false;
		let active = false;
		let hoverHas = false;
		let activeHas = false;
		let userSelect = false;
		let styleAttr = false;
		let styleSiblings = false;
		let structural = false;
		let hasSiblings = false;
		let empty = false;
		let author = false;
		let authorVars = false;
		let hasStyleContainer = false;
		let localOrder = 0;
		const readsVars = (v) => {
			if (v.includes("var(")) for (const m of v.matchAll(/var\(\s*(--[\w-]+)/g)) varNames.add(m[1]);
		};
		const ownReads = (c) => {
			for (const id of c.ids) ownIds.add(id);
			for (const a of c.attrs) {
				const name = a.name.toLowerCase();
				ownAttrs.add(name);
				if (a.op === null) continue;
				let tests = ownTests.get(name);
				if (!tests) ownTests.set(name, (tests = new Map()));
				tests.set(JSON.stringify([a.op, a.val, !!a.ci]), a);
			}
			for (const p of c.pseudos) if ((p.name === "is" || p.name === "where") && p.list?.length === 1) ownReads(p.list[0].steps.at(-1).c);
		};
		const pseudoAt = (c, name, items, how, subject, sib, found) => {
			if (c.pseudos.some((p) => p.name === name)) {
				const h = { c: hoverOwn(c), how, subject: how === "down" || how === "side" || how === "next" ? subject : null, sib: how === "whole" && sib };
				const key = JSON.stringify([hoverKey(h.c), h.how, h.subject && hoverKey(h.subject), h.sib]);
				if (!items.has(key)) items.set(key, h);
				found.n++;
			}
			for (const p of c.pseudos)
				for (const x of p.list ?? []) x.steps.forEach((st, j) => pseudoAt(st.c, name, items, how === "self" && j === x.steps.length - 1 ? "self" : "whole", null, sib, found));
		};
		const collectPseudo = (r, list, name, items) => {
			let has = r._sel.includes(":has(");
			const sib = /[+~]/.test(r._sel);
			for (const sel of list) {
				const found = { n: 0 };
				const last = sel.steps.length - 1;
				const subject = hoverSubject(sel.steps[last].c);
				sel.steps.forEach((st, i) => {
					const next = sel.steps[i + 1]?.comb;
					const further = sel.steps.slice(i + 2).some((s) => s.comb === "+" || s.comb === "~");
					const how = i === last ? "self" : next === "+" && !further ? "next" : next === "+" || next === "~" ? "side" : "down";
					pseudoAt(st.c, name, items, how, subject, sib, found);
				});
				if (!found.n && sel.steps.some((st) => readsPseudo(st.c, name))) has = true;
			}
			return has;
		};
		const siblingSubjectsOf = (steps, outer) => {
			for (let k = 0; k < steps.length; k++) {
				const c = steps[k].c;
				const sib = (s) => s !== undefined && (s.comb === "+" || s.comb === "~");
				if (sib(steps[k]) || sib(steps[k + 1]) || c.pseudos.some((p) => POSITIONAL.has(p.name))) {
					const s = c.scope && outer ? outer : bare(c);
					const deep = outer !== null || steps.slice(k + 1).some((x) => x.comb === " " || x.comb === ">");
					const key = JSON.stringify([s.tag, s.ids, s.classes, s.attrs]);
					const had = sibItems.get(key);
					if (!had) sibItems.set(key, { steps: [{ c: s }], deep });
					else if (deep) had.deep = true;
				}
				for (const p of c.pseudos) for (const x of [...(p.list ?? []), ...(p.nth?.of ?? [])]) siblingSubjectsOf(x.steps, bare(c));
			}
		};
		const walk = (listRules, containers = null, layerPath = null) => {
			for (const r of listRules) {
				if (r instanceof CSSStyleRule) {
					const list = r.selectors;
					if (!list) continue;
					if (r._sel.includes(":active")) {
						active = true;
						if (collectPseudo(r, list, "active", activeItems)) activeHas = true;
					}
					if (r._sel.includes(":hover")) {
						hover = true;
						if (collectPseudo(r, list, "hover", hoverItems)) hoverHas = true;
					}
					const readsStyle = /\[\s*style\b/i.test(r._sel);
					if (readsStyle) styleAttr = true;
					if (readsStyle && /[+~]/.test(r._sel)) styleSiblings = true;
					const positional = /[+~]|:(nth-|first-child|last-child|only-child|empty|first-of-type|last-of-type|only-of-type)/i.test(r._sel);
					if (positional) {
						structural = true;
						if (!hasSiblings && r._sel.includes(":has(") && list.some((sel) => hasReadsSiblings(sel.steps))) hasSiblings = true;
						if (/:empty/i.test(r._sel)) empty = true;
						for (const sel of list) siblingSubjectsOf(sel.steps, null);
					}
					for (const m of r._sel.matchAll(/\[\s*([\w-]+)/g)) attrNames.add(m[1].toLowerCase());
					const decls = [...r._decl._m].filter(([name, d]) => !invalidDecl(name, d.value)).map(([name, d]) => ({ name, value: d.value, important: d.important }));
					if (!decls.length) continue;
					for (const d of decls) readsVars(String(d.value));
					if (!userSelect && decls.some((d) => /^(-webkit-)?user-select$/.test(d.name))) userSelect = true;
					const hasRevertLayer = decls.some((d) => /^\s*revert-layer\s*$/i.test(String(d.value)));
					if (r._sel.includes(":has(")) {
						hasSigs.push(r._sel);
						for (const sel of list)
							for (const [j, st] of sel.steps.entries())
								if (hasIn(st.c)) {
									const cNoPe = { ...st.c, pe: false, peName: undefined };
									const step = [...sel.steps.slice(0, j), { ...st, c: { ...cNoPe, pseudos: [] } }];
									const whole = [...sel.steps.slice(0, j), { ...st, c: cNoPe }];
									const key = JSON.stringify(whole);
									const cur = hasItems.get(key);
									if (!cur) hasItems.set(key, { step, whole, isStyle: readsStyle });
									else if (readsStyle) cur.isStyle = true;
								}
					}
					const baseSig = (r._ruleSig ??= `${r._sel}\0${r._decl.cssText}`);
					const layerSuffix = layerPath ?? "";
					for (let si = 0; si < list.length; si++) {
						const sel = list[si];
						const sig = `${baseSig}\0${si}\0${layerSuffix}`;
						const last = sel.steps.at(-1).c;
						let steps = sel.steps;
						if (last.peName === "slotted" || last.peName === "part") {
							if (last.peName === "slotted" && !tree) continue;
							const at = [...steps.slice(0, -1), { ...steps.at(-1), c: { ...last, pe: false, peName: undefined, slotted: undefined, parts: undefined } }];
							const entry = { steps: at, spec: sel.spec, localOrder: localOrder++, decls, pluginOnly: false, own: false, tree, slotted: last.slotted, parts: last.parts, containers, layerPath, hasRevertLayer };
							author = true;
							rules.push({ sig, kind: last.peName, targetKey: null, entry });
							continue;
						}
						if (tree && last.pseudos.some((p) => p.name === "host" || p.name === "host-context")) {
							const entry = { steps, spec: sel.spec, localOrder: localOrder++, decls, pluginOnly: false, own: false, tree, containers, layerPath, hasRevertLayer };
							author = true;
							rules.push({ sig, kind: "host", targetKey: null, entry });
							continue;
						}
						if (last.pe) {
							if (!last.peName || !PSEUDO_KINDS.has(last.peName)) continue;
							steps = [...steps.slice(0, -1), { ...steps.at(-1), c: { ...last, pe: false, peName: undefined } }];
							const entry = { steps, spec: sel.spec, localOrder: localOrder++, decls, pluginOnly, own, tree, containers, layerPath, hasRevertLayer };
							const pkey = keyOf(last);
							const targetKey = [last.peName, pkey];
							rules.push({ sig, kind: "pseudo", targetKey, scope: pkey ? null : scopeOf(steps, last), entry });
							pseudoSigs.push(`${last.peName}:${sig}`);
							continue;
						}
						const usesVar = decls.some((d) => String(d.value).includes("var("));
						if (!own && decls.some((d) => d.name.startsWith("--"))) authorVars = true;
						const entry = { steps, spec: sel.spec, localOrder: localOrder++, decls, pluginOnly, own, themeDefault, usesVar, tree, containers, layerPath, hasRevertLayer };
						if (!own) author = true;
						ownReads(steps.at(-1).c);
						const tkey = keyOf(last);
						rules.push({ sig, kind: "reg", targetKey: tkey, scope: tkey ? null : scopeOf(steps, last), entry });
					}
				} else if (r instanceof CSSLayerBlockRule) {
					const rawName = r.conditionText.trim();
					if (rawName.includes(",")) continue;
					let nextLayer;
					if (!rawName) {
						const seg = `\0a${sh._id}_${anonLayerIdx++}`;
						nextLayer = layerPath ? `${layerPath}.${seg}` : seg;
					} else {
						const clean = normalizeLayerName(rawName);
						if (!clean) continue;
						nextLayer = layerPath ? `${layerPath}.${clean}` : clean;
					}
					layerOps.push(nextLayer);
					walk(r.cssRules, containers, nextLayer);
				} else if (r instanceof CSSContainerRule) {
					hasMedia = true;
					if (/style\s*\(/i.test(String(r.containerQuery ?? ""))) hasStyleContainer = true;
					const nextContainers = containers ? [...containers, { name: r.containerName, query: r.containerQuery }] : [{ name: r.containerName, query: r.containerQuery }];
					walk(r.cssRules, nextContainers, layerPath);
				} else if (r instanceof CSSGroupingRule) {
					if (r instanceof CSSMediaRule) hasMedia = true;
					if (r.active) walk(r.cssRules, containers, layerPath);
				} else if (r instanceof CSSOtherRule && r.name === "layer" && r._body === null) {
					for (const part of String(r._prelude ?? "").split(",")) {
						const clean = normalizeLayerName(part);
						if (!clean) continue;
						layerOps.push(layerPath ? `${layerPath}.${clean}` : clean);
					}
				} else if (r instanceof CSSFontFaceRule) {
					const fam = r._decl.getPropertyValue("font-family").replace(/^["']|["']$/g, "").trim();
					const src = r._decl.getPropertyValue("src");
					const m = /url\(\s*(["']?)([^"')]+)\1\s*\)/.exec(src) ?? /local\(\s*(["']?)([^"')]+)\1\s*\)/.exec(src);
					if (fam && m) {
						const weight = r._decl.getPropertyValue("font-weight").trim();
						fonts.push(weight ? { family: fam, src: m[2], weight } : { family: fam, src: m[2] });
					}
				} else if (r instanceof CSSOtherRule && r.type === 7 && r._body) {
					const frames = parseKeyframes(r._body);
					if (frames.length) keyframes.push([r._prelude.replace(/^["']|["']$/g, ""), frames]);
					for (const [, decls] of frames) for (const [, v] of decls) readsVars(String(v));
					for (const [, decls] of frames) for (const k of decls.keys()) if (k.startsWith("--")) regVars.add(k);
				} else if (r instanceof CSSOtherRule && r.name === "property" && r._prelude.startsWith("--")) {
					regVars.add(r._prelude.trim());
					const desc = new Map();
					for (const d of String(r._body ?? "").split(";")) {
						const at = d.indexOf(":");
						if (at > 0) desc.set(d.slice(0, at).trim().toLowerCase(), d.slice(at + 1).trim());
					}
					const syntax = (desc.get("syntax") ?? "").replace(/^["']|["']$/g, "").trim();
					const initial = desc.get("initial-value");
					if (initial && syntax && syntax !== "*") initials.push([r._prelude.trim(), initial]);
				}
			}
		};
		walk(sh.cssRules);
		for (const item of hasItems.values()) ownReads(item.step.at(-1).c);
		for (const h of hoverItems.values()) {
			ownReads(h.c);
			if (h.subject) ownReads(h.subject);
		}
		for (const h of activeItems.values()) {
			ownReads(h.c);
			if (h.subject) ownReads(h.subject);
		}
		for (const x of sibItems.values()) ownReads(x.steps[0].c);
		const out = {
			ver: sh._ver ?? 1,
			own,
			pluginOnly,
			themeDefault,
			hasMedia,
			hasStyleContainer,
			sizeKey,
			localOrder,
			rules,
			layerOps,
			fonts,
			keyframes,
			initials,
			regVars,
			attrNames,
			ownAttrs,
			ownIds,
			ownTests,
			varNames,
			hoverItems,
			activeItems,
			sibItems,
			hasItems,
			hover,
			active,
			hoverHas,
			activeHas,
			userSelect,
			styleAttr,
			styleSiblings,
			structural,
			hasSiblings,
			empty,
			author,
			authorVars,
			pseudoSig: pseudoSigs.join("\u0002"),
			hasSig: hasSigs.join("\0"),
		};
		cache.set(tree, out);
		return out;
	};
	const buildIndex = () => {
		const at = indexAt;
		const dpr = Number(g.devicePixelRatio) || 1;
		const hv = D.hostVocabVer?.() ?? 0;
		if (index && at[0] === D.domGen() && at[1] === g.innerWidth && at[2] === g.innerHeight && at[3] === D.colorScheme && at[4] === !!D.reducedMotion && at[5] === D.cssVersion() && at[6] === dpr && (index.hasHostAuthor || at[7] === hv)) return index;
		indexAt = [D.domGen(), g.innerWidth, g.innerHeight, D.colorScheme, !!D.reducedMotion, D.cssVersion(), dpr, hv];
		const size = `${g.innerWidth}x${g.innerHeight}|${D.colorScheme}|${D.reducedMotion ? "reduce" : ""}|${dpr}`;
		const els = styleElements();
		// A plugin window's page has only its own sheets: TIDAL's are the
		// app page's.
		const themed = !L.page && els.some((el) => el.hasAttribute?.("data-luna-theme"));
		const docAuthorSheets = [...els.map(sheetOf), ...(g.document.adoptedStyleSheets ?? [])];
		const hasAuthor = !L.page && docAuthorSheets.length > 0;
		const hostIds = D.hostIds;
		const hostClasses = D.hostClasses;
		const keyTargetsHost = (k) => {
			if (!k || k[0] === "root" || k[0] === "byTag" || k[0] === "byAttr") return true;
			if (k[0] === "byId") return !hostIds || hostIds.has(k[1]);
			if (k[0] === "byClass") return !hostClasses || hostClasses.has(k[1]);
			return true;
		};
		const ruleTargetsHost = (item) => {
			if (item.kind === "pseudo") {
				const pkind = item.targetKey?.[0];
				return pkind === "selection" || String(pkind ?? "").startsWith("scrollbar");
			}
			if (item.kind !== "reg") return false;
			if (item.targetKey) return keyTargetsHost(item.targetKey);
			if (item.scope?.kind === "match" && item.scope.list?.length) {
				return item.scope.list.some(keyTargetsHost);
			}
			return true;
		};
		const sheetTargetsHost = (sh) => {
			if (!sh || sh.disabled) return false;
			if (sh._media && !D.evalMedia(sh._media)) return false;
			const cs = compileSheet(sh, null, false, false, size, false);
			return cs.authorVars || cs.fonts.length > 0 || cs.userSelect || cs.rules.some(ruleTargetsHost);
		};
		const hasHostAuthor = !L.page && (themed || docAuthorSheets.some(sheetTargetsHost));
		const sheets = [...(L.page ? [userAgentSheet].filter(Boolean) : [mainUaSheet(), tidalSheet(), looksSheet()]), ...(hasAuthor ? [tidalAuthorSheet()] : []), ...(hasHostAuthor ? [tidalHoverSheet()] : []), ...(themed ? [themedTidalSheet()] : []), ...docAuthorSheets];
		// The sheets of each shadow tree in the document, whose rules match
		// in that tree alone (and its host, slotted nodes and parts).
		const treeOfSheet = new Map();
		for (const root of D.shadowRoots?.() ?? [])
			for (const sh of [...treeSheets(root), ...root.adoptedStyleSheets]) {
				treeOfSheet.set(sh, root);
				sheets.push(sh);
			}
		const srcKey = `${size}|${els.length}|ha:${hasHostAuthor ? 1 : 0}|th:${themed ? 1 : 0}|${sheets.map((s) => `${s._id}:${s._ver}:${s._disabled ? 1 : 0}:${s._media}:${treeIdOf(treeOfSheet.get(s))}`).join(",")}`;
		if (index && srcKey === indexKey) return index;
		indexKey = srcKey;
		D.cssIndexBuilds = (D.cssIndexBuilds ?? 0) + 1;
		const byId = new Map(),
			byClass = new Map(),
			byTag = new Map(),
			byAttr = new Map(),
			any = [],
			root = [];
		const pseudoIx = () => ({ byId: new Map(), byClass: new Map(), byTag: new Map(), byAttr: new Map(), any: [], root: [], size: 0 });
		const pseudo = {
			before: pseudoIx(),
			after: pseudoIx(),
			track: pseudoIx(),
			thumb: pseudoIx(),
			selection: pseudoIx(),
			scrollbar: pseudoIx(),
			"scrollbar-track": pseudoIx(),
			"scrollbar-thumb": pseudoIx(),
			"scrollbar-thumb-hover": pseudoIx(),
		};
		const fonts = [];
		const keyframes = new Map();
		const initials = new Map();
		registered.clear();
		let hover = false;
		let active = false;
		let hoverHas = false;
		let activeHas = false;
		const hoverReach = new Map();
		const activeReach = new Map();
		let userSelect = false;
		let styleAttr = false;
		let structural = false;
		const siblingSubjects = new Map();
		let hasSiblings = false;
		let empty = false;
		const hasSteps = [];
		const hasStyleSteps = [];
		const hasWhole = [];
		const hasSeen = new Set();
		const hasStyleSeen = new Set();
		let styleSiblings = false;
		const attrNames = new Set();
		const ownAttrs = new Set();
		const ownTests = new Map();
		const ownIds = new Set();
		const ownReads = (c) => {
			for (const id of c.ids) ownIds.add(id);
			for (const a of c.attrs) {
				const name = a.name.toLowerCase();
				ownAttrs.add(name);
				if (a.op === null) continue;
				let tests = ownTests.get(name);
				if (!tests) ownTests.set(name, (tests = new Map()));
				tests.set(JSON.stringify([a.op, a.val, !!a.ci]), a);
			}
			for (const p of c.pseudos) if ((p.name === "is" || p.name === "where") && p.list?.length === 1) ownReads(p.list[0].steps.at(-1).c);
		};
		const varNames = new Set();
		let order = 0;
		let bytes = 0;
		let author = false;
		let authorVars = false;
		let hasStyleContainer = false;
		const hostRules = [];
		const slotted = [];
		const parts = [];
		const add = (m, k, r) => {
			let a = m.get(k);
			if (!a) m.set(k, (a = []));
			a.push(r);
		};
		const UNLAYERED_RANK = 0x3fffffff;
		const layerRoot = new Map();
		const registerLayer = (path) => {
			let cur = layerRoot;
			for (const seg of path.split(".")) {
				if (!seg) return;
				let next = cur.get(seg);
				if (!next) cur.set(seg, (next = new Map()));
				cur = next;
			}
		};
		const compiledList = [];
		let skipped = 0;
		for (const sh of sheets) {
			if (!sh || sh.disabled) continue;
			if (sh._media && !D.evalMedia(sh._media)) continue;
			const pluginOnly = sh === looks;
			const tree = treeOfSheet.get(sh) ?? null;
			const own = sh === mainUa || sh === tidal || sh === tidalAuthor || sh === tidalHover || sh === themedTidal || sh === looks || sh === userAgentSheet;
			if (sh !== mainUa && sh !== tidal && sh !== tidalAuthor && sh !== tidalHover && sh !== themedTidal && sh !== looks) {
				const sz = sheetSize(sh);
				if (bytes + sz > MAX_CSS_BYTES) {
					skipped++;
					continue;
				}
				bytes += sz;
			}
			const themeDefault = sh === themedTidal;
			const cs = compileSheet(sh, tree, own, pluginOnly, size, themeDefault);
			compiledList.push({ sh, cs, tree, own, pluginOnly });
			for (const path of cs.layerOps) registerLayer(path);
		}
		const layerRanks = new Map();
		if (layerRoot.size) {
			let nextRank = 0;
			const assignRanks = (map, prefix) => {
				for (const [seg, children] of map) {
					const full = prefix ? `${prefix}.${seg}` : seg;
					if (children.size) assignRanks(children, full);
					layerRanks.set(full, nextRank++);
				}
			};
			assignRanks(layerRoot, "");
		}
		const hasLayers = layerRanks.size > 0;
		const layerSig = hasLayers ? [...layerRanks.entries()].map(([k, v]) => `${k}=${v}`).join("\0") : "";
		for (const { sh, cs } of compiledList) {
			const isUa = sh === userAgentSheet || sh === mainUa;
			const baseOrder = order;
			order += cs.localOrder;
			for (const item of cs.rules) {
				const layerRank = item.entry.layerPath !== null ? (layerRanks.get(item.entry.layerPath) ?? UNLAYERED_RANK) : isUa ? -1 : UNLAYERED_RANK;
				const e = { ...item.entry, order: baseOrder + item.entry.localOrder, layerRank };
				if (item.kind === "reg") {
					const k = item.targetKey;
					if (!k) any.push(e);
					else if (k[0] === "root") root.push(e);
					else add(k[0] === "byId" ? byId : k[0] === "byClass" ? byClass : k[0] === "byTag" ? byTag : byAttr, k[1], e);
				} else if (item.kind === "pseudo") {
					const p = pseudo[item.targetKey[0]];
					p.size++;
					const k = item.targetKey[1];
					if (!k) p.any.push(e);
					else if (k[0] === "root") p.root.push(e);
					else add(p[k[0]], k[1], e);
				} else if (item.kind === "host") hostRules.push(e);
				else if (item.kind === "slotted") slotted.push(e);
				else if (item.kind === "part") parts.push(e);
			}
			for (const f of cs.fonts) fonts.push(f);
			for (const [k, v] of cs.keyframes) keyframes.set(k, v);
			for (const [k, v] of cs.initials) initials.set(k, v);
			for (const k of cs.regVars) registered.add(k);
			for (const k of cs.attrNames) attrNames.add(k);
			for (const k of cs.varNames) varNames.add(k);
			for (const k of cs.ownIds) ownIds.add(k);
			for (const k of cs.ownAttrs) ownAttrs.add(k);
			for (const [name, tm] of cs.ownTests) {
				let tests = ownTests.get(name);
				if (!tests) ownTests.set(name, (tests = new Map()));
				for (const [tk, tv] of tm) tests.set(tk, tv);
			}
			for (const [k, h] of cs.hoverItems) if (!hoverReach.has(k)) hoverReach.set(k, h);
			for (const [k, h] of cs.activeItems) if (!activeReach.has(k)) activeReach.set(k, h);
			for (const [k, it] of cs.hasItems) {
				if (!hasSeen.has(k)) {
					hasSeen.add(k);
					hasSteps.push(it.step);
					hasWhole.push(it.whole);
				}
				if (it.isStyle && !hasStyleSeen.has(k)) {
					hasStyleSeen.add(k);
					hasStyleSteps.push(it.step);
				}
			}
			for (const [k, x] of cs.sibItems) {
				const had = siblingSubjects.get(k);
				if (!had) siblingSubjects.set(k, { steps: x.steps, deep: x.deep });
				else if (x.deep) had.deep = true;
			}
			if (cs.hover) hover = true;
			if (cs.active) active = true;
			if (cs.hoverHas) hoverHas = true;
			if (cs.activeHas) activeHas = true;
			if (cs.userSelect) userSelect = true;
			if (cs.styleAttr) styleAttr = true;
			if (cs.styleSiblings) styleSiblings = true;
			if (cs.structural) structural = true;
			if (cs.hasSiblings) hasSiblings = true;
			if (cs.empty) empty = true;
			if (cs.author) author = true;
			if (cs.authorVars) authorVars = true;
			if (cs.hasStyleContainer) hasStyleContainer = true;
		}
		if (hasHostAuthor && !L.page) {
			tidalHoverItems ??= buildTidalStateItems("hover", [
				["hover", "self"],
				["^hover", "down"],
			]);
			hover = true;
			for (const [key, h] of tidalHoverItems) {
				if (!hoverReach.has(key)) hoverReach.set(key, h);
				ownReads(h.c);
				if (h.subject) ownReads(h.subject);
			}
			if (CASCADE?.states?.active) {
				tidalActiveItems ??= buildTidalStateItems("active", [["active", "self"]]);
				active = true;
				for (const [key, h] of tidalActiveItems) {
					if (!activeReach.has(key)) activeReach.set(key, h);
					ownReads(h.c);
					if (h.subject) ownReads(h.subject);
				}
			}
		}
		if (skipped && !warnedCss) L.callOp("log", { plugin: null, level: "warn", msg: `${skipped} style sheet(s) left out: plugin and theme CSS is capped at ${MAX_CSS_BYTES >> 20} MB` });
		warnedCss = skipped > 0;
		const regSig = registered.size || initials.size ? `${[...registered].sort().join("\0")}\u0001${[...initials].map(([k, v]) => `${k}=${v}`).sort().join("\0")}` : "";
		const pseudoSig = compiledList.filter((s) => s.cs.pseudoSig).map((s) => `${s.sh._id}:${treeIdOf(s.tree)}:${s.cs.pseudoSig}`).join("\u0003");
		const hasSig = compiledList.filter((s) => s.cs.hasSig).map((s) => `${s.sh._id}:${treeIdOf(s.tree)}:${s.cs.hasSig}`).join("\u0003");
		index = { shadow: treeOfSheet.size > 0 || parts.length > 0, hostRules, slotted, parts, byId, byClass, byTag, byAttr, any, root, fonts, keyframes, initials, hover, hoverHas, hoverReach: [...hoverReach.values()], hoverSubjects: [...new Map([...hoverReach.values()].map((h) => [JSON.stringify(hoverKey(h.c)), h.c])).values()], active, activeHas, activeReach: [...activeReach.values()], activeSubjects: [...new Map([...activeReach.values()].map((h) => [JSON.stringify(hoverKey(h.c)), h.c])).values()], styleAttr, structural, siblingSubjects: [...siblingSubjects.values()].sort((a, b) => b.deep - a.deep), hasSiblings, empty, hasSteps, hasWhole, hasStyleSteps, styleSiblings, attrNames, ownAttrs, ownIds, ownTests: new Map([...ownTests].map(([k, m]) => [k, [...m.values()]])), varNames, bytes, size: order, pseudo, userSelect, tidalRules: author && !L.page, hasHostAuthor, themed, authorVars, hasStyleContainer, regSig, pseudoSig, hasSig, hasLayers, layerSig, sheets: compiledList };
		return index;
	};
	// `@keyframes` body -> [[offset 0..1, Map name -> value]], sorted.
	const parseKeyframes = (body) => {
		const out = [];
		let i = 0;
		while (i < body.length) {
			const [pre, j] = readUntil(body, i, "{");
			if (j >= body.length) break;
			const [inner, k] = readBlock(body, j + 1);
			i = k;
			const decls = new Map();
			for (const part of splitDecls(inner)) {
				const c = part.indexOf(":");
				if (c > 0) decls.set(part.slice(0, c).trim().toLowerCase(), part.slice(c + 1).replace(/!important\s*$/i, "").trim());
			}
			for (const sel of pre.split(",")) {
				const s = sel.trim().toLowerCase();
				const off = s === "from" ? 0 : s === "to" ? 1 : /%$/.test(s) ? parseFloat(s) / 100 : NaN;
				if (Number.isFinite(off)) out.push([Math.min(1, Math.max(0, off)), decls]);
			}
		}
		return out.sort((a, b) => a[0] - b[0]);
	};
	// A declaration the browser drops as it parses, so that the one before it
	// stays: a negative padding (the cotton candy family's `padding-bottom:
	// -3em` on the album's list panel, which TIDAL 2.46.0 ignores).
	const invalidDecl = (name, value) => /^padding(-(top|right|bottom|left))?$/.test(name) && /(^|\s)-(\d|\.\d)/.test(String(value)) && !/var\(|calc\(|min\(|max\(|clamp\(/i.test(String(value));
	const usesHover = () => !!buildIndex().hover;
	// What a change of the hovered or pressed element can restyle: nothing
	// (null), anything ("all"), or what is in and after the elements whose
	// state changed and one of these compounds matches.
	const hoverReach = () => {
		const ix = buildIndex();
		return !ix.hover ? null : ix.hoverHas ? "all" : ix.hoverSubjects;
	};
	const activeReach = () => {
		const ix = buildIndex();
		return !ix.active ? null : ix.activeHas ? "all" : ix.activeSubjects;
	};
	// Where a rule is indexed, by the compound its selector ends in (the
	// element it styles): its id, else its first class, else the tag, else
	// an attribute it reads; `:root` with the root alone, and a compound
	// that is all `:is(...)` or `:where(...)` of one selector (`:is(button):
	// not(:disabled):hover`) by that selector's own. Only rules with none of
	// these are tried on every element.
	const keyOf = (c) => {
		if (c.ids.length) return ["byId", c.ids[0]];
		if (c.classes.length) return ["byClass", D.canonClass(c.classes[0])];
		const token = D.sel.classToken(c.attrs);
		if (token) return ["byClass", D.canonClass(token)];
		if (c.tag && c.tag !== "*") return ["byTag", c.tag.toLowerCase()];
		if (c.pseudos.some((p) => p.name === "root")) return ["root"];
		for (const p of c.pseudos)
			if ((p.name === "is" || p.name === "where") && p.list?.length === 1) {
				const key = keyOf(p.list[0].steps.at(-1).c);
				if (key) return key;
			}
		if (c.attrs.length) return ["byAttr", c.attrs[0].name.toLowerCase()];
		return null;
	};
	const candidates = (ix, el) => {
		const out = [...ix.any];
		if (el === g.document.documentElement) out.push(...ix.root);
		const id = el._attrs.get("id");
		if (id) out.push(...(ix.byId.get(id) ?? []));
		if (el._attrs.has("class")) for (const c of D.elClassSet(el)) out.push(...(ix.byClass.get(c) ?? []));
		out.push(...(ix.byTag.get(el.localName.toLowerCase()) ?? []));
		for (const a of el._attrs.keys()) out.push(...(ix.byAttr.get(a.toLowerCase()) ?? []));
		if (el._style?.length && !el._attrs.has("style")) out.push(...(ix.byAttr.get("style") ?? []));
		return out;
	};

	// What an element's own tag, id, classes and attributes decide of the
	// compounds rules end in, the `:has` compounds and the sibling
	// subjects (pseudo-classes and what is round the element are matched
	// after), worked out once for each kind of element: all those
	// compounds read is in the kind's key (the attributes they name, and
	// where one's value is tested, which of the tests it passes: a row's
	// `href` or `data-track-id`, its own in every row, is one kind for the
	// plugins' `a[href*="/album/"]`; an id no compound names, TIDAL's
	// `titleCell-123` in every row, the same). A row's every element tried
	// some 20 `[class*=...]` rules a theme or plugin writes, and every
	// ancestor of a change each `:has` compound, each failing on the element
	// itself.
	let kinds = new Map();
	let kindsIx = null;
	// For each tested attribute, what its values pass: value -> "0110".
	let passes = new Map();
	const passed = (name, tests, v) => {
		let m = passes.get(name);
		if (!m) passes.set(name, (m = new Map()));
		let bits = m.get(v);
		if (bits === undefined) {
			if (m.size >= 5000) m.clear();
			bits = "";
			for (const t of tests) bits += D.sel.attrValueTest(v, t) ? "1" : "0";
			m.set(v, bits);
		}
		return bits;
	};
	const kindOf = (ix, el) => {
		if (kindsIx !== ix) {
			kinds = new Map();
			passes = new Map();
			kindsIx = ix;
		}
		const id = el._attrs.get("id");
		const idKey = id === undefined ? "\u0003" : ix.ownIds.has(id) ? id : `\u0004${ix.ownTests.has("id") ? passed("id", ix.ownTests.get("id"), id) : ""}`;
		let key = `${el.localName}\u0001${idKey}\u0001${el._attrs.get("class") ?? ""}\u0001${el._style?.length && !el._attrs.has("style") ? 1 : 0}${el === g.document.documentElement ? "\u0001root" : ""}`;
		for (const [k, v] of el._attrs) {
			const lk = k.toLowerCase();
			if (lk === "id" || lk === "class" || !ix.ownAttrs.has(lk)) continue;
			const tests = ix.ownTests.get(lk);
			key += tests ? `\u0001${k}=${passed(lk, tests, v)}` : `\u0001${k}`;
		}
		if (ix.ownAttrs.has("style")) key += `\u0002${el.getAttribute("style") ?? ""}`;
		let kind = kinds.get(key);
		if (!kind) {
			if (kinds.size >= 20000) kinds.clear();
			// Counted for the tests that check what makes a kind.
			D.kindsMade = (D.kindsMade ?? 0) + 1;
			kind = { cands: null, has: null, sib: undefined, hover: null, active: null };
			kinds.set(key, kind);
		}
		return kind;
	};
	// The candidates of `el` its own tag, id, classes and attributes allow.
	const kindCandidates = (ix, el) => {
		const kind = kindOf(ix, el);
		return (kind.cands ??= candidates(ix, el).filter((r) => D.sel.ownTest(el, r.steps.at(-1).c)));
	};
	// The `:has` compounds (their indexes) those allow.
	const kindHas = (ix, el) => {
		const kind = kindOf(ix, el);
		return (kind.has ??= ix.hasSteps.flatMap((st, i) => (D.sel.ownTest(el, st.at(-1).c) ? [i] : [])));
	};
	// The first sibling subject that matches `el` (deep ones first), or null.
	const kindSibling = (ix, el) => {
		const kind = kindOf(ix, el);
		if (kind.sib === undefined) kind.sib = ix.siblingSubjects.find((x) => D.sel.ownTest(el, x.steps[0].c)) ?? null;
		return kind.sib;
	};

	// The `:hover` / `:active` compounds (`hoverReach` / `activeReach` entries) those allow.
	const kindHover = (ix, el) => {
		const kind = kindOf(ix, el);
		return (kind.hover ??= ix.hoverReach.filter((h) => D.sel.ownTest(el, h.c)));
	};
	const kindActive = (ix, el) => {
		const kind = kindOf(ix, el);
		return (kind.active ??= ix.activeReach.filter((h) => D.sel.ownTest(el, h.c)));
	};

	// ---------------------------------------------------------------- cascade
	// The winning declarations of `el`: Map name -> value (unresolved).
	// Cascades by element, good while the document and the index stay as
	// they are (getComputedStyle on every element walks each one's ancestors).
	let memo = new WeakMap();
	// The `::before`/`::after` styles of an anchor, good while its cascade is
	// (forgotten and reset with `memo`).
	let pmemo = new WeakMap();
	let memoIx = null;
	let memoGen = -1;
	let memoStyleGen = -1;
	let memoStructGen = -1;
	let memoHoverGen = -1;
	let memoActiveGen = -1;
	// What the `:has(...)` compounds answered for an element (see `up` in
	// cascade) when its cascade or the last change inside it was matched:
	// what every cascade kept in its subtree was matched under. Forgotten
	// with the subtree's cascades.
	let hasAnswers = new WeakMap();
	const answersOf = (ix, x) => {
		let answers = "";
		const asked = kindHas(ix, x);
		// Counted for the tests that check what a change asks.
		D.hasAnswerTests = (D.hasAnswerTests ?? 0) + asked.length;
		for (const i of asked) if (D.sel.matchSteps(x, ix.hasSteps[i], null)) answers += D.sel.matchSteps(x, ix.hasWhole[i], null) ? `${i}+` : `${i}-`;
		return answers;
	};
	let hostForgetSeq = 0;
	const noteHostForget = (x) => {
		if (x && (x._hostKey !== undefined || x === g.document.documentElement || x === g.document.body || x === D.wimp)) hostForgetSeq++;
	};
	// (`into`: a set that collects what was forgotten.)
	const forgetSubtree = (n, into) => {
		noteHostForget(n);
		memo.delete(n);
		hasAnswers.delete(n);
		pmemo.delete(n);
		into?.add(n);
		for (const c of n.childNodes ?? []) forgetSubtree(c, into);
		if (n._shadow) for (const c of n._shadow.childNodes) forgetSubtree(c, into);
	};
	// The elements whose `:hover` or `:active` state changed (each one a
	// matching compound matches): what each compound's change reaches is
	// forgotten, and every other element keeps its cascade. A `tidalOnly`
	// rule (from `CASCADE.states`, with no author rule for that state) can
	// only alter an element that already has an author declaration or an
	// inherited style from its parent, so unstyled host elements skip
	// invalidation altogether. Returns true iff at least one cached element
	// was forgotten.
	const canSkipTidal = (el) => {
		const cur = memo.get(el);
		return cur !== undefined && !(cur && cur._author) && !!el._cc && !el._cc.parent && !el._cc.inh;
	};
	const forgetState = (ix, changed, kindFn) => {
		const down = new Map();
		const side = new Map();
		const next = new Map();
		let forgot = false;
		const forgetOne = (el, tidalOnly) => {
			if (tidalOnly && canSkipTidal(el)) return;
			if (!memo.has(el) && !pmemo.has(el) && !el._cc) return;
			noteHostForget(el);
			memo.delete(el);
			pmemo.delete(el);
			forgot = true;
		};
		const into = (m, x, s, tidalOnly) => {
			let a = m.get(x);
			if (!a) m.set(x, (a = new Map()));
			const prev = a.get(s);
			if (prev === undefined || (prev && !tidalOnly)) a.set(s, !!tidalOnly);
		};
		for (const x of changed) {
			if (!(x instanceof g.Element)) continue;
			for (const h of kindFn(ix, x)) {
				if (h.how === "self") forgetOne(x, !!h.tidalOnly);
				else if (h.how === "down") into(down, x, h.subject, !!h.tidalOnly);
				else if (h.how === "side") into(side, x, h.subject, !!h.tidalOnly);
				else if (h.how === "next") into(next, x, h.subject, !!h.tidalOnly);
				else {
					forgetSubtree(x);
					if (h.sib) for (let n = x.nextSibling; n; n = n.nextSibling) forgetSubtree(n);
					forgot = true;
				}
			}
		}
		const forgetIn = (n, subjects) => {
			let matched = false;
			let tidalOnly = true;
			for (const [s, t] of subjects) {
				if (D.sel.ownTest(n, s)) {
					matched = true;
					if (!t) {
						tidalOnly = false;
						break;
					}
				}
			}
			if (matched) forgetOne(n, tidalOnly);
			for (const c of n.childNodes) if (c instanceof g.Element) forgetIn(c, subjects);
			if (n._shadow) for (const c of n._shadow.childNodes) if (c instanceof g.Element) forgetIn(c, subjects);
		};
		for (const [x, subjects] of down) {
			// One inside another that asks the same: done there.
			let covered = false;
			for (let y = x.parentElement; y && !covered; y = y.parentElement) {
				const above = down.get(y);
				if (above && [...subjects].every(([s, t]) => above.has(s) && (!above.get(s) || t))) covered = true;
			}
			if (!covered) {
				for (const c of x.childNodes) if (c instanceof g.Element) forgetIn(c, subjects);
				if (x._shadow) for (const c of x._shadow.childNodes) if (c instanceof g.Element) forgetIn(c, subjects);
			}
		}
		for (const [x, subjects] of side) for (let n = x.nextSibling; n; n = n.nextSibling) if (n instanceof g.Element) forgetIn(n, subjects);
		for (const [x, subjects] of next)
			for (let n = x.nextSibling; n; n = n.nextSibling)
				if (n instanceof g.Element) {
					forgetIn(n, subjects);
					break;
				}
		return forgot;
	};
	const forgetHover = (ix, changed) => forgetState(ix, changed, kindHover);
	const forgetActive = (ix, changed) => forgetState(ix, changed, kindActive);
	// Eagerly forget affected elements for a hover/active transition while the
	// cascade cache is warm: returns `true` when at least one element was
	// forgotten, `false` when nothing could change (skipping any overlay build),
	// or `null` when the cache is not yet warm and the change should be queued.
	const tryForgetState = (which, changed) => {
		const ix = buildIndex();
		if (!memoIx || memoIx !== ix || memoGen !== D.domGen() || memoHoverGen !== D.hoverGen() || memoActiveGen !== D.activeGen()) return null;
		return forgetState(ix, changed, which === "active" ? kindActive : kindHover);
	};
	const syncStateGen = (which) => {
		if (which === "active") memoActiveGen = D.activeGen();
		else memoHoverGen = D.hoverGen();
	};
	const BG_LONG = ["background-color", "background-image", "background-position", "background-size", "background-repeat", "background-attachment"];
	const RADIUS_LONG = ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"];
	const TRANS_LONG = ["transition-property", "transition-duration", "transition-delay", "transition-timing-function", "transition-behavior"];
	const OUTLINE_LONG = ["outline-width", "outline-style", "outline-color"];
	const BORDER_LONG = [
		"border-width",
		"border-style",
		"border-color",
		"border-top",
		"border-right",
		"border-bottom",
		"border-left",
		"border-top-width",
		"border-right-width",
		"border-bottom-width",
		"border-left-width",
		"border-top-style",
		"border-right-style",
		"border-bottom-style",
		"border-left-style",
		"border-top-color",
		"border-right-color",
		"border-bottom-color",
		"border-left-color",
	];
	// Writes a declaration so the map's order is the cascade's: a property
	// written again moves to the end (a Map keeps a key's first place), and
	// shorthands reset their longhands, as in CSS.
	const LONGHANDS_OF = {
		animation: ["animation-name", "animation-duration", "animation-delay", "animation-iteration-count", "animation-direction", "animation-timing-function", "animation-play-state", "animation-fill-mode"],
		transition: TRANS_LONG,
		background: BG_LONG,
		border: BORDER_LONG,
		outline: OUTLINE_LONG,
		"border-radius": RADIUS_LONG,
		margin: ["margin-top", "margin-right", "margin-bottom", "margin-left"],
		padding: ["padding-top", "padding-right", "padding-bottom", "padding-left"],
		"border-top": ["border-top-width", "border-top-style", "border-top-color"],
		"border-right": ["border-right-width", "border-right-style", "border-right-color"],
		"border-bottom": ["border-bottom-width", "border-bottom-style", "border-bottom-color"],
		"border-left": ["border-left-width", "border-left-style", "border-left-color"],
		"border-width": ["border-top-width", "border-right-width", "border-bottom-width", "border-left-width"],
		"border-style": ["border-top-style", "border-right-style", "border-bottom-style", "border-left-style"],
		"border-color": ["border-top-color", "border-right-color", "border-bottom-color", "border-left-color"],
	};
	const isRevertLayer = (v) => /^\s*revert-layer\s*$/i.test(String(v));
	const applyRevertLayer = (dst, prev, name, keepForHost) => {
		if (name === "all") {
			for (const k of [...dst.keys()]) if (!k.startsWith("--") && k !== "direction" && k !== "unicode-bidi") dst.delete(k);
			if (prev) for (const [k, v] of prev) if (!k.startsWith("--") && k !== "direction" && k !== "unicode-bidi") dst.set(k, v);
			return;
		}
		const keys = LONGHANDS_OF[name] ? [name, ...LONGHANDS_OF[name]] : [name];
		let restored = false;
		for (const k of keys) dst.delete(k);
		if (prev) {
			for (const k of keys) {
				if (prev.has(k)) {
					dst.set(k, prev.get(k));
					restored = true;
				}
			}
		}
		if (!restored && keepForHost) dst.set(name, "revert-layer");
	};
	const put = (m, name, value) => {
		// `all` takes the place of every property said before it (custom
		// properties, `direction` and `unicode-bidi` stay).
		if (name === "all") for (const k of [...m.keys()]) if (!k.startsWith("--") && k !== "direction" && k !== "unicode-bidi") m.delete(k);
		m.delete(name);
		if (name === "animation") {
			for (const k of ANIM_LONG) m.delete(k);
		} else if (name === "transition") {
			for (const k of TRANS_LONG) m.delete(k);
		} else if (name === "background") {
			for (const k of BG_LONG) m.delete(k);
		} else if (name === "border") {
			for (const k of BORDER_LONG) m.delete(k);
		} else if (name === "outline") {
			for (const k of OUTLINE_LONG) m.delete(k);
		} else if (name === "border-top" || name === "border-right" || name === "border-bottom" || name === "border-left") {
			m.delete(`${name}-width`);
			m.delete(`${name}-style`);
			m.delete(`${name}-color`);
		} else if (name === "border-width" || name === "border-style" || name === "border-color") {
			const prop = name.slice(7);
			for (const side of ["top", "right", "bottom", "left"]) m.delete(`border-${side}-${prop}`);
		} else if (name === "border-radius") {
			for (const k of RADIUS_LONG) m.delete(k);
		} else if (name === "margin" || name === "padding") {
			for (const side of ["top", "right", "bottom", "left"]) m.delete(`${name}-${side}`);
		}
		m.set(name, value);
	};
	// ------------------------------------------------------- TIDAL's own rules
	// What TIDAL's own sheet declares for an element, as far as a theme's or
	// plugin's rule competes with it (`tidal_cascade.js`, measured in TIDAL
	// 2.47.0's pages): by the element's tag, and its classes (exact, or the
	// module whatever its hash), `data-test` and id each with its tag (a
	// rule for TIDAL's buttons says nothing of an anchor that carries a
	// button's class on another element), the lowest specificity and
	// importance TIDAL's winning declaration had for each property on every
	// element of that name. A theme's declaration that ranks below it loses
	// to TIDAL's in Chromium (`span { color }` under TIDAL's `._title_ {
	// color }`), and is left out here: the anchor keeps TIDAL's value, which
	// Tidalfast draws itself, or the colour around it where TIDAL's own
	// declaration is `inherit`. A rule as heavy wins, as the later sheet.
	// Tidalfast's stand-ins for TIDAL's rules (above) are not filtered.
	const CASCADE = L.tidalCascade ?? null;
	let tidalNames = null;
	// `padding`, `margin` and `border-radius` are weighed side by side (corner
	// by corner): a cell holds for all four, or for each (`top/right/bottom/
	// left`, empty where TIDAL has no rule on that side: `#main`'s top padding).
	const FACT_SIDES = new Map([
		["padding", ["padding-top", "padding-right", "padding-bottom", "padding-left"]],
		["margin", ["margin-top", "margin-right", "margin-bottom", "margin-left"]],
		["border-radius", ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"]],
	]);
	const factsOf = (table) => {
		const out = new Map();
		const props = CASCADE.props;
		const fact = (prop, cell) => {
			// `=v`: TIDAL's own value on that side of `padding` or `margin`.
			const m = /^(\d+)\.(\d+)\.(\d+)(!?)(i?)(?:=(.+))?$/.exec(cell);
			return m ? { prop, spec: [+m[1], +m[2], +m[3]], imp: m[4] === "!", inherit: m[5] === "i", value: m[6] } : null;
		};
		for (const [name, row] of Object.entries(table)) {
			const facts = [];
			row.split(",").forEach((cell, i) => {
				// `n`: no element of that name has a value of its own.
				if (cell === "n") return facts.push({ prop: props[i], none: true });
				const sides = FACT_SIDES.get(props[i]);
				if (sides) {
					const cells = cell.split("/");
					sides.forEach((side, j) => {
						const f = fact(side, cells.length === 4 ? cells[j] : cell);
						if (f) facts.push(f);
					});
					return;
				}
				const f = fact(props[i], cell);
				if (f) facts.push(f);
			});
			if (facts.length) out.set(name, facts);
		}
		return out;
	};
	const tidalNamesOf = () => {
		if (tidalNames) return tidalNames;
		tidalNames = CASCADE ? factsOf(CASCADE.names) : new Map();
		return tidalNames;
	};
	// TIDAL's rules in a state (`states`: `hover`, `disabled`, `aria-checked`,
	// ...): for each name, its facts while an element of that name is in that
	// state, where TIDAL's winning declaration is then heavier than at rest
	// (`._navigationItem_:hover`). Measured against TIDAL 2.47.0's own
	// stylesheets on its captured pages.
	let tidalStates = null;
	const tidalStatesOf = () => {
		if (tidalStates) return tidalStates;
		tidalStates = new Map();
		for (const [state, table] of Object.entries(CASCADE?.states ?? {})) tidalStates.set(state, factsOf(table));
		return tidalStates;
	};
	// The states of TIDAL's that `el` is in now: under the pointer (or
	// inside an element under it, `^hover`), focused, an attribute TIDAL's
	// rules read (`[aria-checked=true]`, `:disabled`), inside an element
	// with one of TIDAL's state classes (`^._tableRowSelected_fb04c2a`), or
	// inside the elements a rule of TIDAL's names before its subject (the
	// header's search box, `^._container_cb5cbe4._searchFieldWithPopover_267e090`).
	let hoverSel = null;
	let focusSel = null;
	let activeSel = null;
	// The states read from the element itself, and those read from the
	// classes above it (`^.a.b`: inside elements with each of TIDAL's
	// classes, as written or as its module where TIDAL's hash is not the
	// anchor's: `_searchFieldWithPopover_*`), with every class they need.
	let stateKinds = null;
	const stateKindsOf = () => {
		if (stateKinds) return stateKinds;
		const own = [];
		const anc = [];
		const need = new Set();
		for (const state of tidalStatesOf().keys()) {
			if (!state.startsWith("^.")) own.push(state);
			else {
				const cls = state.slice(2).split(".").map(D.canonClass);
				for (const c of cls) need.add(c);
				anc.push([state, cls]);
			}
		}
		return (stateKinds = { own, anc, need });
	};
	// The classes of `x` some `^.` state needs, kept until its class
	// attribute changes.
	const ctxClassesOf = (x, need) => {
		const src = x._attrs?.get("class") ?? "";
		let cc = x._ctxCls;
		if (!cc || cc.src !== src) {
			const list = [];
			const cls = D.elClassList(x);
			for (let i = 0; i < cls.length; i++) {
				const c = cls[i];
				if (need.has(c)) list.push(c);
				const k = D.canonClass(c);
				if (k !== c && need.has(k)) list.push(k);
			}
			cc = x._ctxCls = { src, list };
		}
		return cc.list;
	};
	let ancCtxGen = -1;
	let ancCtxMemo = new WeakMap();
	const ancCtxOf = (x, need) => {
		if (!x) return null;
		const gen = D.domGen() + D.structGen();
		if (gen !== ancCtxGen) {
			ancCtxGen = gen;
			ancCtxMemo = new WeakMap();
		}
		let hit = ancCtxMemo.get(x);
		if (hit !== undefined) return hit;
		const up = ancCtxOf(x.parentElement, need);
		const own = ctxClassesOf(x, need);
		if (!own.length) hit = up;
		else {
			hit = new Set(up ?? undefined);
			for (let i = 0; i < own.length; i++) hit.add(own[i]);
		}
		ancCtxMemo.set(x, hit);
		return hit;
	};
	const statesOf = (el, wantOwn, wantAnc) => {
		// How often an element's states are worked out (the cascade's
		// work per element, for the tests).
		D.cssStatesRead = (D.cssStatesRead ?? 0) + 1;
		const out = [];
		const { own, anc, need } = stateKindsOf();
		const checkOwn = wantOwn ?? own;
		const checkAnc = wantAnc ?? anc;
		for (const state of checkOwn) {
			if (state === "hover" || state === "^hover") {
				hoverSel ??= D.sel.compile(":hover");
				const at = state === "hover" ? el : el.parentElement;
				if (at && D.sel.matches(at, hoverSel)) out.push(state);
			} else if (state === "focus") {
				// Focused, or holding the focused element (TIDAL's search
				// field box by `:focus-within`).
				focusSel ??= D.sel.compile(":focus-within");
				if (D.sel.matches(el, focusSel)) out.push(state);
			} else if (state === "active") {
				// A press held on it or on an element inside it.
				activeSel ??= D.sel.compile(":active");
				if (D.sel.matches(el, activeSel)) out.push(state);
			} else if (state === "disabled") {
				if (el._attrs?.has("disabled")) out.push(state);
			} else if (el._attrs?.get(state) === "true") out.push(state);
		}
		if (checkAnc.length) {
			const up = ancCtxOf(el.parentElement, need);
			if (up) for (const [state, cls] of checkAnc) if (cls.every((c) => up.has(c))) out.push(state);
		}
		return out;
	};
	const tidalBaseMemo = new Map();
	const tidalMemo = new Map();
	const NO_RULES = new Map();
	const rank = (f) => (f.imp ? 1e9 : 0) + f.spec[0] * 1e6 + f.spec[1] * 1e3 + f.spec[2];
	const tidalRulesOf = (el) => {
		if (typeof el._hostKey === "string" && el._hostKey.startsWith("theme-roles")) return NO_RULES;
		const tag = el.localName;
		const cls = el._attrs?.get("class") ?? "";
		const test = el._attrs?.get("data-test") ?? "";
		const id = el._attrs?.get("id") ?? "";
		const baseKey = `${tag}|${cls}|${test}|${id}`;
		let base = tidalBaseMemo.get(baseKey);
		if (base === undefined) {
			const namesList = [tag];
			const clsTokens = D.elClassList(el);
			for (let i = 0; i < clsTokens.length; i++) {
				const c = clsTokens[i];
				namesList.push(`${tag}.${c}`);
				const k = D.canonClass(c);
				if (k !== c) namesList.push(tag + k);
			}
			if (test) namesList.push(`${tag}@${test}`);
			if (id) namesList.push(`${tag}#${id}`);
			const baseNames = tidalNamesOf();
			let baseOut = null;
			for (let i = 0; i < namesList.length; i++) {
				const facts = baseNames.get(namesList[i]);
				if (!facts) continue;
				baseOut ??= new Map();
				for (const f of facts) {
					const had = baseOut.get(f.prop);
					if (!had || (had.none && !f.none) || (!f.none && rank(f) > rank(had))) baseOut.set(f.prop, f);
				}
			}
			baseOut ??= NO_RULES;
			const { own, anc } = stateKindsOf();
			const stMap = tidalStatesOf();
			const relOwn = [];
			for (const s of own) {
				const m = stMap.get(s);
				if (m && namesList.some((n) => m.has(n))) relOwn.push(s);
			}
			const relAnc = [];
			for (const item of anc) {
				const m = stMap.get(item[0]);
				if (m && namesList.some((n) => m.has(n))) relAnc.push(item);
			}
			base = { baseOut, relOwn, relAnc, namesList };
			if (tidalBaseMemo.size > 8192) tidalBaseMemo.clear();
			tidalBaseMemo.set(baseKey, base);
		}
		if (!base.relOwn.length && !base.relAnc.length) return base.baseOut;
		const states = statesOf(el, base.relOwn, base.relAnc);
		if (!states.length) return base.baseOut;
		const key = `${baseKey}|${states.join(" ")}`;
		let out = tidalMemo.get(key);
		if (out !== undefined) return out;
		out = base.baseOut === NO_RULES ? null : new Map(base.baseOut);
		const stMap = tidalStatesOf();
		const namesList = base.namesList;
		for (const s of states) {
			const names = stMap.get(s);
			for (let i = 0; i < namesList.length; i++) {
				const facts = names.get(namesList[i]);
				if (!facts) continue;
				out ??= new Map();
				for (const f of facts) {
					const had = out.get(f.prop);
					if (!had || (had.none && !f.none) || (!f.none && rank(f) > rank(had))) out.set(f.prop, f);
				}
			}
		}
		out ??= NO_RULES;
		if (tidalMemo.size > 8192) tidalMemo.clear();
		tidalMemo.set(key, out);
		return out;
	};
	// Whether TIDAL's own declaration for `d`'s property beats `d` (a rule of
	// specificity `spec`), and what stands instead: nothing (`put` false:
	// TIDAL's value, drawn by Tidalfast), `inherit`, or what is left of a
	// `background` shorthand once its colour lost (its image).
	// The border's colour, written for all sides or one (a `border`
	// shorthand also sets its width and style, which TIDAL's colour rule
	// does not decide: it is left to compete as it is).
	const BORDER_COLORS = new Set(["border-color", "border-top-color", "border-right-color", "border-bottom-color", "border-left-color"]);
	// A shorthand's values for its four sides (`1px 2px` -> 1px 2px 1px 2px),
	// or null where they cannot be told before variables are substituted
	// (`padding: var(--x)`) or a radius is elliptical.
	const fourSides = (value) => {
		const v = String(value).trim().replace(/\s+/g, " ");
		if (/var\(|\//i.test(v)) return null;
		const parts = [];
		for (let i = 0; i <= v.length; ) {
			const [p, j] = readUntil(v, i, " ");
			if (p.trim()) parts.push(p.trim());
			i = j + 1;
		}
		if (!parts.length || parts.length > 4) return null;
		const [a, b = a, c = a, d = b] = parts;
		return [a, b, c, d];
	};
	// Facts TIDAL's stylesheets alone gave (no capture read them): they carry
	// an inherited value (`inkOf`), not weighed against a theme's rule.
	const INHERIT_ONLY = new Set(["font-family", "line-height", "text-transform", "cursor"]);
	const loses = (rules, d, spec) => {
		if (rules === NO_RULES) return null;
		const sides = FACT_SIDES.get(d.name);
		if (sides) {
			// Each side against TIDAL's rule on it: where some lose and some
			// win, the winning sides are written alone, as in Chromium.
			const lost = sides.map((side) => losesTo(rules, side, d, spec));
			if (lost.every((x) => x === null)) return null;
			if (lost.every((x) => x !== null)) return lost[0];
			const values = fourSides(d.value);
			if (!values) {
				// Not to be split: the weakest side's rule decides for all.
				let weak = null;
				for (const side of sides) {
					const f = rules.get(side);
					if (!f || f.none) return null;
					if (!weak || rank(f) < rank(weak)) weak = f;
				}
				return verdict(weak, d, spec);
			}
			// A side TIDAL keeps has TIDAL's own value where the facts know
			// it, so the box's composed sides are TIDAL's there, not none.
			const partial = d.name === "margin" && lost.some((x, i) => x && rules.get(sides[i])?.value === undefined);
			return {
				put: true,
				imp: d.important,
				partial,
				sides: sides.map((side, i) => (lost[i] ? (rules.get(side)?.value !== undefined ? [side, rules.get(side).value] : null) : [side, values[i]])).filter(Boolean),
			};
		}
		return losesTo(rules, d.name === "background" ? "background-color" : BORDER_COLORS.has(d.name) ? "border-color" : d.name, d, spec);
	};
	const losesTo = (rules, prop, d, spec) => verdict(rules.get(prop), d, spec, prop);
	const verdict = (f, d, spec, prop) => {
		if (!f || f.none || INHERIT_ONLY.has(prop ?? f.prop)) return null;
		const ahead = D.sel.cmpSpec(spec, f.spec) >= 0;
		const wins = f.imp ? d.important && ahead : d.important || ahead;
		if (wins) return null;
		if (d.name === "background") {
			const bg = parseBackground(String(d.value));
			return { put: true, imp: d.important, name: "background-image", value: bg.image };
		}
		return f.inherit ? { put: true, imp: f.imp, name: d.name, value: "inherit" } : { put: false };
	};
	const branchKeys = (c, depth = 0) => {
		const k = keyOf(c);
		if (k) return [k];
		if (depth > 4) return null;
		for (const p of c.pseudos) {
			if ((p.name === "is" || p.name === "where") && p.list?.length >= 1) {
				const out = [];
				let ok = true;
				for (const sel of p.list) {
					const ks = branchKeys(sel.steps.at(-1).c, depth + 1);
					if (!ks) {
						ok = false;
						break;
					}
					out.push(...ks);
				}
				if (ok && out.length) return out;
			}
		}
		return null;
	};
	const scopeOf = (steps, last) => {
		const bk = branchKeys(last);
		if (bk) return { kind: "keys", list: bk };
		const rank = { byId: 4, byClass: 3, byTag: 2, byAttr: 1 };
		let bestList = null;
		let bestRank = 0;
		for (let j = steps.length - 1; j >= 1; j--) {
			if (steps[j].comb !== " " && steps[j].comb !== ">") break;
			const ks = branchKeys(steps[j - 1].c);
			if (!ks || ks.some((k) => k[0] === "root")) continue;
			let r = 4;
			for (const k of ks) r = Math.min(r, rank[k[0]] ?? 0);
			if (r > bestRank) {
				bestRank = r;
				bestList = ks;
			}
		}
		return bestList ? { kind: "scope", list: bestList } : null;
	};
	const forgetMemoSubtree = (n) => {
		memo.delete(n);
		pmemo.delete(n);
		for (const c of n.childNodes ?? []) if (c instanceof g.Element) forgetMemoSubtree(c);
	};
	const forgetPmemoSubtree = (n) => {
		pmemo.delete(n);
		for (const c of n.childNodes ?? []) if (c instanceof g.Element) forgetPmemoSubtree(c);
	};
	const addKeyToSet = (key, ks) => {
		if (key[0] === "byId") ks.ids.add(key[1]);
		else if (key[0] === "byClass") ks.classes.add(key[1]);
		else if (key[0] === "byTag") ks.tags.add(key[1]);
		else if (key[0] === "byAttr") ks.attrs.add(key[1]);
	};
	const matchesKeySet = (el, ks) => {
		if (ks.ids.size && ks.ids.has(el._attrs.get("id"))) return true;
		if (ks.tags.size && ks.tags.has(el.localName.toLowerCase())) return true;
		if (ks.classes.size && el._attrs.has("class")) for (const c of D.elClassSet(el)) if (ks.classes.has(c)) return true;
		if (ks.attrs.size) {
			for (const a of el._attrs.keys()) if (ks.attrs.has(a.toLowerCase())) return true;
			if (ks.attrs.has("style") && el._style?.length && !el._attrs.has("style")) return true;
		}
		return false;
	};
	const invalidateRuleDiff = (prevIx, ix) => {
		if (prevIx.hasSig !== ix.hasSig) hasAnswers = new WeakMap();
		const a = prevIx.sheets;
		const b = ix.sheets;
		let p = 0;
		while (p < a.length && p < b.length && a[p].cs === b[p].cs) p++;
		let s = 0;
		while (s < a.length - p && s < b.length - p && a[a.length - 1 - s].cs === b[b.length - 1 - s].cs) s++;
		const aMid = a.slice(p, a.length - s);
		const bMid = b.slice(p, b.length - s);
		const diffRules = [];
		if (aMid.length === 1 && bMid.length === 1 && aMid[0].sh === bMid[0].sh && aMid[0].tree === bMid[0].tree && aMid[0].own === bMid[0].own && aMid[0].pluginOnly === bMid[0].pluginOnly) {
			const oR = aMid[0].cs.rules;
			const nR = bMid[0].cs.rules;
			let rp = 0;
			while (rp < oR.length && rp < nR.length && oR[rp].sig === nR[rp].sig) rp++;
			let rs = 0;
			while (rs < oR.length - rp && rs < nR.length - rp && oR[oR.length - 1 - rs].sig === nR[nR.length - 1 - rs].sig) rs++;
			for (let i = rp; i < oR.length - rs; i++) diffRules.push(oR[i]);
			for (let i = rp; i < nR.length - rs; i++) diffRules.push(nR[i]);
		} else {
			for (const x of aMid) for (const r of x.cs.rules) diffRules.push(r);
			for (const x of bMid) for (const r of x.cs.rules) diffRules.push(r);
		}
		if (!diffRules.length) return true;
		let fullDoc = false;
		let docRoot = false;
		const docKeys = { ids: new Set(), classes: new Set(), tags: new Set(), attrs: new Set() };
		const docScopes = { ids: new Set(), classes: new Set(), tags: new Set(), attrs: new Set() };
		let pseudoFullDoc = false;
		let pseudoDocRoot = false;
		const pseudoKeys = { ids: new Set(), classes: new Set(), tags: new Set(), attrs: new Set() };
		const pseudoScopes = { ids: new Set(), classes: new Set(), tags: new Set(), attrs: new Set() };
		const shadowWork = new Map();
		const shadowPseudoWork = new Map();
		const hostEls = new Set();
		const slottedHosts = new Set();
		let partsChanged = false;
		for (const item of diffRules) {
			if (item.kind === "host") {
				if (item.entry.tree?.host) hostEls.add(item.entry.tree.host);
				continue;
			}
			if (item.kind === "slotted") {
				if (item.entry.tree?.host) slottedHosts.add(item.entry.tree.host);
				continue;
			}
			if (item.kind === "part") {
				partsChanged = true;
				continue;
			}
			if (item.kind === "pseudo") {
				const tree = item.entry.tree;
				const pkey = item.targetKey?.[1];
				if (!tree) {
					if (!pkey) {
						if (!item.scope) pseudoFullDoc = true;
						else {
							const target = item.scope.kind === "scope" ? pseudoScopes : pseudoKeys;
							for (const k of item.scope.list) {
								if (k[0] === "root") pseudoDocRoot = true;
								else addKeyToSet(k, target);
							}
						}
					} else if (pkey[0] === "root") pseudoDocRoot = true;
					else addKeyToSet(pkey, pseudoKeys);
				} else {
					let sw = shadowPseudoWork.get(tree);
					if (!sw) shadowPseudoWork.set(tree, (sw = { all: false, ids: new Set(), classes: new Set(), tags: new Set(), attrs: new Set() }));
					if (!pkey) sw.all = true;
					else addKeyToSet(pkey, sw);
				}
				continue;
			}
			const tree = item.entry.tree;
			const key = item.targetKey;
			if (!tree) {
				if (!key) {
					if (!item.scope) {
						fullDoc = true;
						break;
					}
					const target = item.scope.kind === "scope" ? docScopes : docKeys;
					for (const k of item.scope.list) {
						if (k[0] === "root") docRoot = true;
						else addKeyToSet(k, target);
					}
					continue;
				}
				if (key[0] === "root") docRoot = true;
				else addKeyToSet(key, docKeys);
			} else {
				let sw = shadowWork.get(tree);
				if (!sw) shadowWork.set(tree, (sw = { all: false, ids: new Set(), classes: new Set(), tags: new Set(), attrs: new Set() }));
				if (!key) sw.all = true;
				else addKeyToSet(key, sw);
			}
		}
		if (fullDoc) return false;
		if (docRoot && (prevIx.hasStyleContainer || ix.hasStyleContainer)) return false;
		if (pseudoFullDoc) pmemo = new WeakMap();
		if (docRoot || pseudoDocRoot) {
			const de = g.document.documentElement;
			if (de) {
				if (docRoot) memo.delete(de);
				if (docRoot || pseudoDocRoot) pmemo.delete(de);
			}
		}
		const hasDocKeys = docKeys.ids.size || docKeys.classes.size || docKeys.tags.size || docKeys.attrs.size;
		const hasDocScopes = docScopes.ids.size || docScopes.classes.size || docScopes.tags.size || docScopes.attrs.size;
		const hasPsKeys = !pseudoFullDoc && (pseudoKeys.ids.size || pseudoKeys.classes.size || pseudoKeys.tags.size || pseudoKeys.attrs.size);
		const hasPsScopes = !pseudoFullDoc && (pseudoScopes.ids.size || pseudoScopes.classes.size || pseudoScopes.tags.size || pseudoScopes.attrs.size);
		if (hasDocKeys || hasDocScopes || hasPsKeys || hasPsScopes) {
			for (const el of D.descendants(g.document)) {
				if (hasDocScopes && matchesKeySet(el, docScopes)) forgetMemoSubtree(el);
				else if (hasDocKeys && matchesKeySet(el, docKeys)) {
					memo.delete(el);
					pmemo.delete(el);
				}
				if (hasPsScopes && matchesKeySet(el, pseudoScopes)) forgetPmemoSubtree(el);
				else if (hasPsKeys && matchesKeySet(el, pseudoKeys)) pmemo.delete(el);
			}
		}
		for (const [tree, sw] of shadowWork)
			for (const el of D.descendants(tree))
				if (sw.all || matchesKeySet(el, sw)) {
					memo.delete(el);
					pmemo.delete(el);
				}
		if (!pseudoFullDoc)
			for (const [tree, sw] of shadowPseudoWork)
				for (const el of D.descendants(tree))
					if (sw.all || matchesKeySet(el, sw)) pmemo.delete(el);
		for (const h of hostEls) {
			memo.delete(h);
			pmemo.delete(h);
		}
		for (const h of slottedHosts)
			for (const c of h.childNodes)
				if (c instanceof g.Element) {
					memo.delete(c);
					pmemo.delete(c);
				}
		if (partsChanged)
			for (const sr of D.shadowRoots?.() ?? [])
				for (const el of D.descendants(sr))
					if (el._attrs.has("part")) {
						memo.delete(el);
						pmemo.delete(el);
					}
		return true;
	};
	const cascade = (ix, el) => {
		// A hovered or pressed element left the document: what lost `:hover` /
		// `:active` with it is handed over with the state changes (below).
		D.loseHover(ix.hover && !ix.hoverHas ? ix.hoverSubjects : null);
		D.loseActive(ix.active && !ix.activeHas ? ix.activeSubjects : null);
		const mustReset = !memoIx || memoGen !== D.domGen() || (memoStructGen !== D.structGen() && (ix.hasSiblings || memoIx.hasSiblings)) || (memoIx !== ix && (memoIx.regSig !== ix.regSig || memoIx.layerSig !== ix.layerSig || memoIx.tidalRules !== ix.tidalRules || memoIx.themed !== ix.themed || !invalidateRuleDiff(memoIx, ix)));
		if (mustReset) {
			rootMemo = null;
			hostForgetSeq++;
			if (L.stat) L.stat(memoIx !== ix ? "recascade: css" : memoGen !== D.domGen() ? "recascade: dom" : "recascade: structure", Date.now());
			D.cascadeResets = (D.cascadeResets ?? 0) + 1;
			memo = new WeakMap();
			pmemo = new WeakMap();
			hasAnswers = new WeakMap();
			memoIx = ix;
			memoGen = D.domGen();
			memoStyleGen = D.styleGen();
			memoStructGen = D.structGen();
			memoHoverGen = D.hoverGen();
			memoActiveGen = D.activeGen();
			D.takeHoverTops();
			D.takeActiveTops();
			D.takeRestyled();
			D.takeInserted();
			D.takeDetached();
			D.takeReshaped();
		} else if (memoIx !== ix) {
			memoIx = ix;
		}
		if (memoStructGen !== D.structGen()) {
			memoStructGen = D.structGen();
			const inserted = D.takeInserted();
			const detached = D.takeDetached();
			const reshaped = D.takeReshaped();
			// What this pass forgot whole (with all inside it).
			const gone = ix.hasSteps.length ? new Set() : undefined;
			const forgetWatch = (n, seen) => {
				noteHostForget(n);
				memo.delete(n);
				pmemo.delete(n);
				seen?.add(n);
				for (const c of n.childNodes ?? []) if (c instanceof g.Element) forgetWatch(c, seen);
			};
			for (const n of inserted) forgetWatch(n, gone);
			if (ix.structural) {
				const parents = new Set(reshaped);
				if (ix.empty) for (const p of reshaped) if (p.parentNode) parents.add(p.parentNode);
				for (const p of parents)
					for (const c of p.childNodes ?? []) {
						if (!(c instanceof g.Element)) continue;
						// Deep subjects come first: the first that matches decides.
						const s = kindSibling(ix, c);
						if (s?.deep) forgetWatch(c, gone);
						else if (s) {
							noteHostForget(c);
							memo.delete(c);
							pmemo.delete(c);
						}
					}
			}
			if (ix.hasSteps.length) {
				const done = new Set();
				const up = (a) => {
					for (let x = a; x instanceof g.Element && !done.has(x); x = x.parentElement) {
						done.add(x);
						if (gone.has(x)) continue;
						const answers = answersOf(ix, x);
						if (!answers || hasAnswers.get(x) === answers) continue;
						forgetWatch(x);
						hasAnswers.set(x, answers);
					}
				};
				for (const n of inserted) up(n.parentElement);
				for (const p of detached) up(p);
				for (const p of reshaped) if (p instanceof g.Element) up(p);
			}
		}
		if (memoStyleGen !== D.styleGen()) {
			// Only inline styles changed: redo those elements.
			memoStyleGen = D.styleGen();
			const els = D.takeRestyled();
			if (ix.styleAttr) {
				const done = new Set();
				for (const e of els) {
					forgetSubtree(e);
					if (ix.styleSiblings) for (let n = e.nextSibling; n; n = n.nextSibling) forgetSubtree(n);
					if (ix.hasStyleSteps.length) {
						if (ix.hasSiblings && e.parentElement) forgetSubtree(e.parentElement);
						const removedStyle = !e._attrs.has("style") && !e._style?.length;
						for (let x = e.parentElement; x instanceof g.Element && !done.has(x); x = x.parentElement) {
							done.add(x);
							if (removedStyle || hasAnswers.has(x) || ix.hasStyleSteps.some((st) => D.sel.matchSteps(x, st, null))) forgetSubtree(x);
						}
					}
				}
			} else
				for (const e of els) {
					noteHostForget(e);
					memo.delete(e);
					pmemo.delete(e);
				}
		}
		if (memoHoverGen !== D.hoverGen()) {
			// The pointer moved: what the elements whose `:hover` changed hold,
			// and the siblings after them where a rule reads those.
			memoHoverGen = D.hoverGen();
			forgetHover(ix, D.takeHoverTops());
		}
		if (memoActiveGen !== D.activeGen()) {
			// A press started or ended: forget only what the changed `:active`
			// elements reach.
			memoActiveGen = D.activeGen();
			forgetActive(ix, D.takeActiveTops());
		}
		if (memo.has(el)) return memo.get(el);
		const t0 = L.stat ? Date.now() : 0;
		const out = cascadeNow(ix, el);
		if (L.stat) L.stat("css: cascade one", t0);
		if (el.isConnected) memo.set(el, out);
		if (ix.hasSteps.length && !hasAnswers.has(el)) {
			const answers = answersOf(ix, el);
			if (answers) hasAnswers.set(el, answers);
		}
		return out;
	};
	const containerPropsOf = (el) => {
		let cType = el._style?.getPropertyValue("container-type") || "";
		let cName = el._style?.getPropertyValue("container-name") || "";
		const short = el._style?.getPropertyValue("container") || "";
		const decls = el._cc?.decls;
		if (decls) {
			if (!cType) cType = decls.get("container-type") ?? "";
			if (!cName) cName = decls.get("container-name") ?? "";
			const ds = decls.get("container");
			if (ds && (!cType || !cName)) {
				const [n, t] = String(ds).split("/");
				if (!cName && n) cName = n.trim();
				if (!cType && t) cType = t.trim();
			}
		}
		if (short) {
			const [n, t] = String(short).split("/");
			if (!cName && n) cName = n.trim();
			if (!cType && t) cType = t.trim();
		}
		return { type: String(cType).trim().toLowerCase(), names: String(cName).trim().split(/\s+/).filter((x) => x && x !== "none") };
	};
	const containerDimPx = (el, prop, fallback) => {
		const raw = el._style?.getPropertyValue(prop) || el._cc?.decls?.get(prop) || "";
		const m = /^(\d*\.?\d+)(px|em|rem)?$/i.exec(String(raw).trim());
		if (m) {
			const n = parseFloat(m[1]);
			return m[2]?.toLowerCase() === "em" || m[2]?.toLowerCase() === "rem" ? n * 16 : n;
		}
		return fallback;
	};
	const rootVarsForContainer = () => {
		const out = new Map(baseVars());
		const root = g.document?.documentElement;
		if (root?._cc?.myVars) for (const [k, v] of root._cc.myVars) out.set(k, v);
		if (root?._style?._m) for (const [k, d] of root._style._m) if (k.startsWith("--")) out.set(k, d.value);
		return out;
	};
	const varsAtContainer = (el) => {
		const out = rootVarsForContainer();
		const chain = [];
		for (let p = el; p instanceof g.Element; p = p.parentElement) chain.push(p);
		for (let i = chain.length - 1; i >= 0; i--) {
			const p = chain[i];
			if (p._cc?.myVars) for (const [k, v] of p._cc.myVars) out.set(k, v);
			if (p._style?._m) for (const [k, d] of p._style._m) if (k.startsWith("--")) out.set(k, d.value);
		}
		return out;
	};
	const matchesContainers = (el, containers) => {
		for (const cq of containers) {
			const needStyleOnly = /\bstyle\s*\(/i.test(cq.query) && !/\b(width|height|inline-size|block-size|aspect-ratio|orientation)\b/i.test(cq.query);
			let target = null;
			for (let p = el.parentElement; p instanceof g.Element; p = p.parentElement) {
				const cp = containerPropsOf(p);
				const hasSizeType = cp.type && cp.type !== "normal";
				if (cq.name) {
					if (cp.names.includes(cq.name) && (needStyleOnly || hasSizeType || p._rect)) {
						target = p;
						break;
					}
				} else if (needStyleOnly) {
					target = p;
					break;
				} else if (hasSizeType) {
					target = p;
					break;
				}
			}
			if (cq.name && !target) return false;
			const rect = target?._rect;
			const w = rect ? rect[2] : target ? containerDimPx(target, "width", g.innerWidth) : g.innerWidth;
			const h = rect ? rect[3] : target ? containerDimPx(target, "height", g.innerHeight) : g.innerHeight;
			const vars = varsAtContainer(target ?? el.parentElement);
			if (!evalContainerQuery(cq.query, { width: w, height: h, vars })) return false;
		}
		return true;
	};
	const cascadeNow = (ix, el) => {
		// Counted for the tests that check what a change keeps.
		D.cascadeRuns = (D.cascadeRuns ?? 0) + 1;
		const live = el.isConnected;
		const tried = ix.size ? kindCandidates(ix, el) : [];
		// The rules matched against an element, counted for the same tests.
		D.candidatesTried = (D.candidatesTried ?? 0) + tried.length;
		// Only the rules of the element's own tree (the document's, or its
		// shadow tree's).
		const tree = ix.shadow ? D.treeOf(el) : null;
		const matched = tried.filter((r) => r.tree === tree && !(r.pluginOnly && el._hostKey !== undefined) && (!r.containers || matchesContainers(el, r.containers)) && (!live || D.sel.ancestorsMayMatch(el, r.steps)) && D.sel.matchSteps(el, r.steps, null, live));
		const inline = el._style?._m;
		if (ix.shadow) {
			const reach = reachingRules(ix, el, tree);
			if (reach) {
				const out = shadowCascade(matched, reach, inline, ix.hasLayers);
				out._author = true;
				if (el._hostKey !== undefined && !out.has("margin") && !(out.has("margin-top") && out.has("margin-right") && out.has("margin-bottom") && out.has("margin-left"))) out._partialMargin = true;
				return out;
			}
		}
		if (!matched.length && !inline?.size) return null;
		const normal = new Map();
		const imp = new Map();
		let tidalOwn;
		const isHost = el._hostKey !== undefined;
		const trackRevert = ix.hasLayers && (matched.some((r) => r.hasRevertLayer) || (inline && [...inline.values()].some((d) => isRevertLayer(d.value))));
		const applyDecl = (dst, prev, r, d, keepForHost) => {
			if (ix.tidalRules && !r.own) {
				tidalOwn ??= tidalRulesOf(el);
				const lost = loses(tidalOwn, d, r.spec);
				if (lost) {
					const ld = lost.imp ? imp : normal;
					if (lost.sides) {
						for (const [k, v] of lost.sides) put(ld, k, v);
						if (lost.partial) ld._partialMargin = true;
					} else if (lost.put) put(ld, lost.name, lost.value);
					return;
				}
			}
			if (trackRevert && isRevertLayer(d.value)) {
				applyRevertLayer(dst, prev, d.name, keepForHost);
				return;
			}
			if (d.name === "margin") dst._partialMargin = false;
			put(dst, d.name, d.value);
		};
		if (!ix.hasLayers) {
			matched.sort((a, b) => D.sel.cmpSpec(a.spec, b.spec) || a.order - b.order);
			for (const r of matched)
				for (const d of r.decls) applyDecl(d.important ? imp : normal, null, r, d, isHost && !d.important);
		} else {
			// CSS Cascade 5: normal declarations sort by ascending layer rank;
			// `!important` declarations invert layer priority (earlier layers win).
			matched.sort((a, b) => a.layerRank - b.layerRank || D.sel.cmpSpec(a.spec, b.spec) || a.order - b.order);
			let curRank = null;
			let prevNormal = null;
			let impRules = null;
			for (const r of matched) {
				if (trackRevert && r.layerRank !== curRank) {
					prevNormal = new Map(normal);
					curRank = r.layerRank;
				}
				let hasImp = false;
				for (const d of r.decls) {
					if (d.important) hasImp = true;
					else applyDecl(normal, prevNormal, r, d, isHost);
				}
				if (hasImp) (impRules ??= []).push(r);
			}
			if (impRules) {
				impRules.sort((a, b) => b.layerRank - a.layerRank || D.sel.cmpSpec(a.spec, b.spec) || a.order - b.order);
				let curImpRank = null;
				let prevImp = null;
				for (const r of impRules) {
					if (trackRevert && r.layerRank !== curImpRank) {
						prevImp = new Map(imp);
						curImpRank = r.layerRank;
					}
					for (const d of r.decls) if (d.important) applyDecl(imp, prevImp, r, d, false);
				}
			}
		}
		if (inline) {
			const prevInlineNormal = trackRevert ? new Map(normal) : null;
			const prevInlineImp = trackRevert ? new Map(imp) : null;
			for (const [k, d] of inline) {
				const dst = d.important ? imp : normal;
				if (trackRevert && isRevertLayer(d.value)) {
					applyRevertLayer(dst, d.important ? prevInlineImp : prevInlineNormal, k, isHost && !d.important);
					continue;
				}
				if (k === "margin") dst._partialMargin = false;
				put(dst, k, d.value);
			}
		}
		if (imp._partialMargin !== undefined) normal._partialMargin = imp._partialMargin;
		for (const [k, v] of imp) put(normal, k, v);
		if (el._hostKey !== undefined) {
			const rootVarsAuthor = ix.authorVars || !!(g.document.documentElement?._pluginStyle || g.document.body?._pluginStyle || D.wimp?._pluginStyle);
			normal._author = !!el._pluginStyle || matched.some((r) => !r.own || r.themeDefault || (rootVarsAuthor && r.usesVar));
			if (!normal.has("margin") && !(normal.has("margin-top") && normal.has("margin-right") && normal.has("margin-bottom") && normal.has("margin-left"))) normal._partialMargin = true;
		}
		return normal;
	};
	// The rules of other trees that reach `el`: `:host` rules of its own
	// shadow tree and `::slotted` rules of the tree its slot is in (both
	// inner: they lose to its own tree's rules, unless `!important`), and
	// `::part` rules of the tree round its tree's host (outer: they win).
	const reachingRules = (ix, el, tree) => {
		const inner = [];
		const outer = [];
		if (el._shadow && ix.hostRules.length) for (const r of ix.hostRules) if (r.tree === el._shadow && D.sel.matchHost(el, r.steps)) inner.push(r);
		const slot = ix.slotted.length ? D.slotOf(el) : null;
		if (slot) {
			const t = D.treeOf(slot);
			for (const r of ix.slotted) if (r.tree === t && r.slotted.some((x) => D.sel.matchSteps(el, x.steps, null)) && D.sel.matchSteps(slot, r.steps, null)) inner.push(r);
		}
		if (tree && ix.parts.length && el._attrs.has("part")) {
			let names = String(el._attrs.get("part")).split(/\s+/).filter(Boolean);
			// A host's `exportparts` makes its tree's parts parts of the
			// tree round it too, under their exported names; each tree
			// further out wins over the one inside it.
			for (let host = tree.host, level = 2; host && names.length; level++) {
				const t = D.treeOf(host);
				for (const r of ix.parts) if (r.tree === t && r.parts.every((n) => names.includes(n)) && D.sel.matchSteps(host, r.steps, null)) outer.push([r, level]);
				if (!t || !host._attrs.has("exportparts")) break;
				names = exportedParts(names, host._attrs.get("exportparts"));
				host = t.host;
			}
		}
		return inner.length || outer.length ? { inner, outer } : null;
	};
	// The cascade with rules of other trees: between trees, the outer
	// tree's normal declarations win and the inner tree's `!important`
	// ones; the element's inline style is its own tree's, after its rules.
	// The names `exportparts` gives the parts `names` ("a, b: c": a as a,
	// b as c).
	const exportedParts = (names, list) => {
		const out = [];
		for (const item of String(list ?? "").split(",")) {
			const [inner, outerName = inner] = item.split(":").map((x) => x.trim());
			if (inner && outerName && names.includes(inner) && !out.includes(outerName)) out.push(outerName);
		}
		return out;
	};
	const shadowCascade = (matched, { inner, outer }, inline, hasLayers = false) => {
		const all = [...inner.map((r) => [r, 0]), ...matched.map((r) => [r, 1]), ...outer];
		if (inline?.size) all.push([{ spec: [1e9, 0, 0], order: 0, layerRank: 0x40000000, isInline: true, decls: [...inline].map(([name, d]) => ({ name, value: d.value, important: d.important })) }, 1]);
		const bySpec = (a, b) => D.sel.cmpSpec(a[0].spec, b[0].spec) || a[0].order - b[0].order;
		const normal = new Map();
		const imp = new Map();
		for (const [r] of [...all].sort((a, b) => a[1] - b[1] || (hasLayers ? (a[0].layerRank ?? 0x3fffffff) - (b[0].layerRank ?? 0x3fffffff) : 0) || bySpec(a, b)))
			for (const d of r.decls) if (!d.important) put(normal, d.name, d.value);
		const impRank = (r) => (r.isInline ? -2 : (r.layerRank ?? 0x3fffffff));
		for (const [r] of [...all].sort((a, b) => b[1] - a[1] || (hasLayers ? impRank(b[0]) - impRank(a[0]) : 0) || bySpec(a, b)))
			for (const d of r.decls) if (d.important) put(imp, d.name, d.value);
		for (const [k, v] of imp) put(normal, k, v);
		return normal;
	};
	// For the tests that check a kept cascade against a fresh one: the
	// element's cascade as kept (`fresh` false) or matched anew, unkept.
	D.cascadeOf = (el, fresh) => (fresh ? cascadeNow : cascade)(buildIndex(), el);
	// The winning declarations of an element's `::before`/`::after` (no
	// inline style: that is the element's own).
	const pseudoCascade = (px, el) => {
		const ix = buildIndex();
		const tree = ix.shadow ? D.treeOf(el) : null;
		const matched = candidates(px, el).filter((r) => r.tree === tree && (!r.containers || matchesContainers(el, r.containers)) && D.sel.matchSteps(el, r.steps, null, true));
		if (!matched.length) return null;
		const normal = new Map();
		const imp = new Map();
		if (!ix.hasLayers) {
			matched.sort((a, b) => D.sel.cmpSpec(a.spec, b.spec) || a.order - b.order);
			for (const r of matched) for (const d of r.decls) put(d.important ? imp : normal, d.name, d.value);
		} else {
			const trackRevert = matched.some((r) => r.hasRevertLayer);
			matched.sort((a, b) => a.layerRank - b.layerRank || D.sel.cmpSpec(a.spec, b.spec) || a.order - b.order);
			let curRank = null;
			let prevNormal = null;
			let impRules = null;
			for (const r of matched) {
				if (trackRevert && r.layerRank !== curRank) {
					prevNormal = new Map(normal);
					curRank = r.layerRank;
				}
				let hasImp = false;
				for (const d of r.decls) {
					if (d.important) hasImp = true;
					else if (trackRevert && isRevertLayer(d.value)) applyRevertLayer(normal, prevNormal, d.name, false);
					else put(normal, d.name, d.value);
				}
				if (hasImp) (impRules ??= []).push(r);
			}
			if (impRules) {
				impRules.sort((a, b) => b.layerRank - a.layerRank || D.sel.cmpSpec(a.spec, b.spec) || a.order - b.order);
				let curImpRank = null;
				let prevImp = null;
				for (const r of impRules) {
					if (trackRevert && r.layerRank !== curImpRank) {
						prevImp = new Map(imp);
						curImpRank = r.layerRank;
					}
					for (const d of r.decls) {
						if (!d.important) continue;
						if (trackRevert && isRevertLayer(d.value)) applyRevertLayer(imp, prevImp, d.name, false);
						else put(imp, d.name, d.value);
					}
				}
			}
		}
		for (const [k, v] of imp) put(normal, k, v);
		return normal;
	};
	const ENV_VARS = {
		"safe-area-inset-top": "0px",
		"safe-area-inset-right": "0px",
		"safe-area-inset-bottom": "0px",
		"safe-area-inset-left": "0px",
		"keyboard-inset-top": "0px",
		"keyboard-inset-right": "0px",
		"keyboard-inset-bottom": "0px",
		"keyboard-inset-left": "0px",
		"keyboard-inset-width": "0px",
		"keyboard-inset-height": "0px",
	};
	const resolveEnv = (value, vars, depth = 0) => {
		if (typeof value !== "string" || depth > 16 || !/env\s*\(/i.test(value)) return value;
		let out = "";
		let i = 0;
		const re = /env\s*\(/gi;
		for (;;) {
			re.lastIndex = i;
			const m = re.exec(value);
			if (!m) break;
			if (m.index > 0 && /[\w-]/.test(value[m.index - 1])) {
				out += value.slice(i, re.lastIndex);
				i = re.lastIndex;
				continue;
			}
			out += value.slice(i, m.index);
			const [inner, end] = readUntil(value, re.lastIndex, ")");
			if (end >= value.length) {
				out += value.slice(m.index);
				i = value.length;
				break;
			}
			const comma = readUntil(inner, 0, ",")[1];
			const name = inner.slice(0, comma).trim().toLowerCase();
			const fb = comma < inner.length ? inner.slice(comma + 1).trim() : null;
			if (Object.prototype.hasOwnProperty.call(ENV_VARS, name)) {
				out += ENV_VARS[name];
			} else if (fb !== null && fb !== "") {
				out += resolveVars(fb, vars, depth + 1);
			} else if (name === "titlebar-area-width") {
				out += "100%";
			} else {
				out += "0px";
			}
			i = end + 1;
		}
		return out + value.slice(i);
	};
	// Resolve var(--x, fallback) and env(name, fallback) against `vars`.
	// Unknown variables without a fallback stay as written, for the UI's theme.
	const resolveVars = (value, vars, depth = 0) => {
		if (typeof value !== "string" || depth > 16) return value;
		let cur = /env\s*\(/i.test(value) ? resolveEnv(value, vars, depth) : value;
		if (!cur.includes("var(")) return cur;
		let out = "";
		let i = 0;
		for (;;) {
			const at = cur.indexOf("var(", i);
			if (at < 0) break;
			out += cur.slice(i, at);
			const [inner, end] = readUntil(cur, at + 4, ")");
			const comma = readUntil(inner, 0, ",")[1];
			const name = inner.slice(0, comma).trim();
			const fb = comma < inner.length ? inner.slice(comma + 1).trim() : null;
			const v = vars.get(name);
			if (v !== undefined && v.trim() !== "" && v.trim() !== "initial") out += resolveVars(v, vars, depth + 1);
			else if (fb !== null) out += resolveVars(fb, vars, depth + 1);
			else out += `var(${name})`;
			i = end + 1;
		}
		const res = out + cur.slice(i);
		return /env\s*\(/i.test(res) ? resolveEnv(res, vars, depth + 1) : res;
	};
	D.resolveVars = resolveVars;
	// The variables a `@keyframes` body names (kept with the parsed frames).
	const kfVars = new WeakMap();
	const keyframeVars = (frames) => {
		let names = kfVars.get(frames);
		if (names) return names;
		names = new Set();
		for (const [, decls] of frames) for (const [, v] of decls) for (const m of String(v).matchAll(/var\(\s*(--[\w-]+)/g)) names.add(m[1]);
		kfVars.set(frames, names);
		return names;
	};
	const hashString = (s) => {
		let h = 0x811c9dc5;
		for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x01000193) >>> 0;
		return h.toString(36);
	};
	// A `var(--x)` left in a resolved value names a variable nothing defines:
	// TIDAL's `--wave-*` tokens (resolved later to the app's palette) and a
	// gradient's first argument (an angle `@property` registers, which an
	// animation turns: `linear-gradient(var(--rotate), ...)`) excepted.
	// Variables `@property` registers or a `@keyframes` animates: defined
	// in a browser though no rule declares them (Cotton Candy Twilight's
	// stars, `hsla(56, 100%, 90%, var(--star1))`, twinkle by `--star1`).
	const registered = new Set();
	const undefinedVar = (v) => {
		if (!v.includes("var(--")) return false;
		for (const m of v.matchAll(/var\((--[\w-]+)\)/g)) {
			if (m[1].startsWith("--wave-") || registered.has(m[1])) continue;
			if (/gradient\(\s*(?:from\s+)?$/i.test(v.slice(0, m.index))) continue;
			return m[1];
		}
		return false;
	};
	// Variable families TIDAL itself declares below the root (`--market-*`
	// on its market components, `--frosted-*`, `--player-*`, ...): one a
	// theme names may well be defined in TIDAL where Tidalfast has no value,
	// so a declaration naming one is only left out, never made `unset`.
	// `--img` is the cover TIDAL sets inline on the album and playlist
	// header (Abyss Neptune's `[class^="_dataContainer_"]::before {
	// background-image: var(--img) }` keeps TIDAL's art).
	const TIDAL_VAR = /^--((market|frosted|player|rounded|desktop|z|floating|os|swiper|spotlight|headliners|onboarding|user)-|img$)/;
	// What an `unset` declaration computes to where Tidalfast has no parent
	// value: TIDAL's body text (14px, weight 500, 20px lines) for inherited
	// properties, the initial value for the boxes the app paints.
	// A colour stays the parent's own: `inherit`, which a painter reads as
	// "the colour around it" (the cotton candy family's `color:
	// var(--SBTXT) !important` on the sidebar's names, with no value, keeps
	// the playing playlist's name the other names' colour, not the accent).
	const UNSET_INHERITED = { "font-size": "14px", "font-weight": "500", "line-height": "20px", color: "inherit" };
	const UNSET_INITIAL = { "background-color": "transparent", "background-image": "none", "border-radius": "0px", "box-shadow": "none" };
	const STYLE_FIELDS = new Set(["display", "visibility", "color", "background-color", "background-image", "background-clip", "background-blend-mode", "background-attachment", "font-family", "font-size", "font-weight", "font-style", "text-decoration", "padding", "margin", "margin-top", "margin-bottom", "margin-left", "margin-right", "column-gap", "row-gap", "padding-top", "padding-left", "padding-right", "padding-bottom", "border", "border-radius", "opacity", "width", "height", "gap", "flex-direction", "align-items", "align-self", "justify-items", "justify-content", "cursor", "transform", "transform-origin", "filter", "position", "top", "right", "bottom", "left", "z-index", "box-shadow", "min-width", "max-width", "min-height", "max-height", "text-align", "line-height", "overflow", "overflow-x", "outline", "outline-offset", "border-color", "letter-spacing", "text-transform", "fill", "fill-opacity", "stroke", "stroke-width", "stroke-opacity", "stroke-dasharray", "stroke-dashoffset", "stroke-linecap", "stroke-linejoin", "white-space", "flex", "flex-grow", "flex-shrink", "flex-basis", "flex-wrap", "order", "pointer-events", "background-position", "background-size", "background-repeat", "image-rendering", "text-shadow", "text-overflow", "object-fit", "grid-template-columns", "grid-template-rows", "grid-column", "grid-row", "overflow-y", "list-style-type", "scrollbar-width", "scrollbar-color", "clip-path", "border-image", "mask-image", "mask-size", "mask-position", "mask-repeat", "mask-composite", "box-sizing", "mix-blend-mode"]);
	const ANIM_LONG = ["animation-name", "animation-duration", "animation-delay", "animation-iteration-count", "animation-direction", "animation-timing-function", "animation-play-state", "animation-fill-mode"];
	const seconds = (t) => (/ms$/i.test(t) ? parseFloat(t) / 1000 : parseFloat(t));
	// A timing function as one word for the lists below: lower case, no spaces
	// around commas, other spaces as `_` (`linear(0, 0.25 75%, 1)` keeps its
	// percentages as `linear(0,0.25_75%,1)`).
	const timingWord = (t) => String(t).trim().toLowerCase().replace(/\s*([(),])\s*/g, "$1").replace(/\s+/g, "_");
	const TIMING = /^(linear|ease|ease-in|ease-out|ease-in-out|step-start|step-end)$|^(steps|cubic-bezier|linear)\(/i;
	// `animation` shorthand or longhands -> "name duration delay count direction timing state fill"
	// per animation, comma separated (count `infinite` or a number).
	const animation = (decls) => {
		const get = (k) => decls.get(k);
		const list = [];
		const fresh = () => ({ name: "", dur: 0, delay: 0, count: "1", dir: "normal", timing: "ease", state: "running", fill: "none" });
		const short = get("animation");
		if (short && !/^none$/i.test(short.trim())) {
			for (const part of splitTop(short)) {
				const a = fresh();
				let times = 0;
				for (const tok of part.match(/[\w-]+\([^)]*\)|[^\s]+/g) ?? []) {
					if (/^-?[\d.]+m?s$/i.test(tok)) {
						if (times++ === 0) a.dur = seconds(tok);
						else a.delay = seconds(tok);
					} else if (/^(infinite|[\d.]+)$/i.test(tok)) a.count = tok.toLowerCase();
					else if (/^(normal|reverse|alternate|alternate-reverse)$/i.test(tok)) a.dir = tok.toLowerCase();
					else if (TIMING.test(tok)) a.timing = timingWord(tok);
					else if (/^(paused|running)$/i.test(tok)) a.state = tok.toLowerCase();
					else if (/^(forwards|backwards|both)$/i.test(tok)) a.fill = tok.toLowerCase();
					else if (/^none$/i.test(tok)) {
						/* fill mode `none` */
					} else a.name = tok.replace(/^["']|["']$/g, "");
				}
				list.push(a);
			}
		}
		const at = (k, i, f) => {
			const v = get(k);
			if (!v) return undefined;
			const p = splitTop(v);
			return f(p[i % p.length].trim());
		};
		const names = get("animation-name");
		if (names) {
			splitTop(names).forEach((n, i) => {
				const a = list[i] ?? (list[i] = fresh());
				a.name = n.trim().replace(/^["']|["']$/g, "");
			});
		}
		// Longhands after the shorthand (or with the names) adjust each one.
		list.forEach((a, i) => {
			a.dur = at("animation-duration", i, seconds) ?? a.dur;
			a.delay = at("animation-delay", i, seconds) ?? a.delay;
			a.count = at("animation-iteration-count", i, (x) => x.toLowerCase()) ?? a.count;
			a.dir = at("animation-direction", i, (x) => x.toLowerCase()) ?? a.dir;
			a.timing = at("animation-timing-function", i, timingWord) ?? a.timing;
			a.fill = at("animation-fill-mode", i, (x) => x.toLowerCase()) ?? a.fill;
			a.state = at("animation-play-state", i, (x) => (/paused/i.test(x) ? "paused" : "running")) ?? a.state;
		});
		const ok = list.filter((a) => a.name && a.name !== "none" && a.dur > 0 && Number.isFinite(a.dur));
		return ok.length ? ok.map((a) => `${a.name} ${a.dur} ${Number.isFinite(a.delay) ? a.delay : 0} ${a.count} ${a.dir} ${a.timing} ${a.state} ${/^(forwards|backwards|both)$/.test(a.fill) ? a.fill : "none"}`).join(",") : null;
	};
	// `transition` shorthand or longhands -> "property duration delay timing" per
	// transition, comma separated (`all`, `opacity`, `transform`...).
	const transition = (decls) => {
		const get = (k) => decls.get(k);
		const list = [];
		const fresh = () => ({ prop: "all", dur: 0, delay: 0, timing: "ease" });
		const short = get("transition");
		if (short && !/^none$/i.test(short.trim())) {
			for (const part of splitTop(short)) {
				const t = fresh();
				let times = 0;
				for (const tok of part.match(/[\w-]+\([^)]*\)|[^\s]+/g) ?? []) {
					if (/^-?[\d.]+m?s$/i.test(tok)) {
						if (times++ === 0) t.dur = seconds(tok);
						else t.delay = seconds(tok);
					} else if (TIMING.test(tok)) t.timing = timingWord(tok);
					else t.prop = tok.toLowerCase();
				}
				list.push(t);
			}
		}
		const props = get("transition-property");
		if (props) {
			// `transition-property: none` stops every transition.
			if (/^none$/i.test(props.trim())) return null;
			splitTop(props).forEach((p, i) => {
				const t = list[i] ?? (list[i] = fresh());
				t.prop = p.trim().toLowerCase();
			});
		}
		const at = (k, i, f) => {
			const v = get(k);
			if (!v) return undefined;
			const p = splitTop(v);
			return f(p[i % p.length].trim());
		};
		list.forEach((t, i) => {
			t.dur = at("transition-duration", i, seconds) ?? t.dur;
			t.delay = at("transition-delay", i, seconds) ?? t.delay;
			t.timing = at("transition-timing-function", i, timingWord) ?? t.timing;
		});
		const ok = list.filter((t) => t.dur > 0 && Number.isFinite(t.dur) && t.prop !== "none");
		return ok.length ? ok.map((t) => `${t.prop} ${t.dur} ${Number.isFinite(t.delay) ? t.delay : 0} ${t.timing}`).join(",") : null;
	};
	const splitTop = (s) => {
		const out = [];
		let i = 0;
		while (i <= s.length) {
			const [p, j] = readUntil(s, i, ",");
			if (p.trim()) out.push(p.trim());
			i = j + 1;
		}
		return out;
	};
	// Chromium's initial values (its default font is Times New Roman, 16px),
	// for `all: initial`; `color` is CanvasText of the element's scheme.
	const ALL_INITIAL = { display: "inline", "font-family": "Times New Roman", "font-size": "16px", "font-weight": "400", "font-style": "normal", "line-height": "normal", "letter-spacing": "normal", "text-align": "start", "text-transform": "none", "white-space": "normal", cursor: "auto", visibility: "visible" };
	const INHERITED = new Set(["color", "color-scheme", "-webkit-text-fill-color", "font-family", "font-size", "font-weight", "font-style", "visibility", "line-height", "text-align", "cursor", "letter-spacing", "text-transform", "text-shadow", "fill", "fill-opacity", "stroke", "stroke-width", "stroke-opacity", "stroke-dasharray", "stroke-dashoffset", "stroke-linecap", "stroke-linejoin", "white-space", "direction", "list-style-type", "scrollbar-color"]);
	const isImage = (v) => /(?:^|[\s,])(?:(?:-webkit-)?(?:repeating-)?(?:linear|radial|conic)-gradient|url|(?:-webkit-)?image-set|cross-fade)\(/i.test(String(v));
	const BG_WORDS = /^(top|bottom|left|right|center|repeat|repeat-x|repeat-y|no-repeat|space|round|scroll|fixed|local|cover|contain|auto|none|border-box|padding-box|content-box|text|\/)$/i;
	const BG_REPEAT = /^(repeat-x|repeat-y|repeat|space|round|no-repeat)$/i;
	const BG_ATTACH = /^(scroll|fixed|local)$/i;
	const BG_BOX = /^(border-box|padding-box|content-box|text)$/i;
	const BG_POS_WORD = /^(left|center|right|top|bottom)$/i;
	const BG_SIZE_WORD = /^(cover|contain|auto)$/i;
	const BG_LEN = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:px|%|em|rem|vh|vw|vmin|vmax|ch|ex|pt|cm|mm|in)?$|^(?:calc|min|max|clamp)\(/i;
	const bgTokens = (layer) => {
		const toks = [];
		let depth = 0,
			q = null,
			cur = "";
		for (let i = 0; i < layer.length; i++) {
			const ch = layer[i];
			if (q) {
				cur += ch;
				if (ch === "\\") cur += layer[++i] ?? "";
				else if (ch === q) q = null;
			} else if (ch === '"' || ch === "'") {
				q = ch;
				cur += ch;
			} else if (ch === "(") {
				depth++;
				cur += ch;
			} else if (ch === ")") {
				depth = Math.max(0, depth - 1);
				cur += ch;
			} else if (depth === 0 && /\s/.test(ch)) {
				if (cur) {
					toks.push(cur);
					cur = "";
				}
			} else if (depth === 0 && ch === "/") {
				if (cur) {
					toks.push(cur);
					cur = "";
				}
				toks.push("/");
			} else {
				cur += ch;
			}
		}
		if (cur) toks.push(cur);
		return toks;
	};
	// CSS Backgrounds 3 shorthand decomposition (single- and multi-layer).
	const parseBackground = (raw) => {
		const layers = splitTop(String(raw ?? ""));
		if (!layers.length) return { color: "transparent", image: "none", position: "0% 0%", size: "auto", repeat: "repeat", attachment: "scroll" };
		const images = [],
			positions = [],
			sizes = [],
			repeats = [],
			attachments = [];
		let color = "transparent";
		for (let li = 0; li < layers.length; li++) {
			const toks = bgTokens(layers[li]);
			let img = "none";
			let attach = "scroll";
			const pos = [],
				size = [],
				rep = [];
			let inSize = false;
			for (const tok of toks) {
				if (tok === "/") {
					inSize = true;
					continue;
				}
				if (inSize) {
					if (size.length < 2 && (BG_SIZE_WORD.test(tok) || BG_LEN.test(tok))) {
						size.push(tok);
						continue;
					}
					inSize = false;
				}
				if (isImage(tok)) {
					img = tok;
				} else if (/^none$/i.test(tok)) {
					img = "none";
				} else if (BG_REPEAT.test(tok)) {
					rep.push(tok.toLowerCase());
				} else if (BG_ATTACH.test(tok)) {
					attach = tok.toLowerCase();
				} else if (BG_BOX.test(tok)) {
					// Consumed by shorthand; not part of image/color/position.
				} else if (BG_POS_WORD.test(tok) || BG_LEN.test(tok)) {
					pos.push(tok);
				} else if (li === layers.length - 1 && !BG_WORDS.test(tok)) {
					color = tok;
				}
			}
			images.push(img);
			positions.push(pos.length ? pos.join(" ") : "0% 0%");
			sizes.push(size.length ? size.join(" ") : "auto");
			repeats.push(rep.length ? rep.join(" ") : "repeat");
			attachments.push(attach);
		}
		return {
			color,
			image: images.join(", "),
			position: positions.join(", "),
			size: sizes.join(", "),
			repeat: repeats.join(", "),
			attachment: attachments.join(", "),
		};
	};
	const bgColor = (v) => parseBackground(v).color;
	const EMPTY_FILTER_DEFAULTS = {
		brightness: "1",
		contrast: "1",
		saturate: "1",
		opacity: "1",
		sepia: "1",
		grayscale: "1",
		invert: "1",
		blur: "0px",
		"hue-rotate": "0deg",
	};
	const normalizeFilter = (v) => String(v).replace(/(?<![\w-])(brightness|contrast|saturate|opacity|sepia|grayscale|invert|blur|hue-rotate)\(\s*\)/gi, (_, fn) => `${fn.toLowerCase()}(${EMPTY_FILTER_DEFAULTS[fn.toLowerCase()]})`);
	const INHERIT_INITIAL = {
		"background-color": "transparent",
		"background-image": "none",
		"background-position": "0% 0%",
		"background-size": "auto",
		"background-repeat": "repeat",
		"background-clip": "border-box",
		border: "0px none",
		"border-color": "currentcolor",
		"border-radius": "0px",
		"border-image": "none",
		outline: "0px none",
		"outline-offset": "0px",
		padding: "0px",
		"padding-top": "0px",
		"padding-right": "0px",
		"padding-bottom": "0px",
		"padding-left": "0px",
		margin: "0px",
		"margin-top": "0px",
		"margin-right": "0px",
		"margin-bottom": "0px",
		"margin-left": "0px",
		"box-shadow": "none",
		opacity: "1",
		transform: "none",
		filter: "none",
		"backdrop-filter": "none",
		"mask-image": "none",
		"clip-path": "none",
		"scrollbar-width": "auto",
		"scrollbar-color": "auto",
		"mix-blend-mode": "normal",
		width: "auto",
		height: "auto",
		"min-width": "auto",
		"min-height": "auto",
		"max-width": "none",
		"max-height": "none",
		top: "auto",
		right: "auto",
		bottom: "auto",
		left: "auto",
		"z-index": "auto",
		gap: "normal",
		"row-gap": "normal",
		"column-gap": "normal",
		"text-decoration": "none",
		overflow: "visible",
		"overflow-y": "visible",
		"text-overflow": "clip",
		"box-sizing": "content-box",
		"object-fit": "fill",
	};
	const FONT_KEYS = new Set(["font-family", "font-size", "font-weight", "font-style"]);
	const BOX_SIDES = ["top", "right", "bottom", "left"];
	const BORDER_SIDE_COLOR_RE = /^border-(top|right|bottom|left)(-color)?$/;
	const BORDER_SIDE_WIDTH_RE = /^border-(top|right|bottom|left)(-width)?$/;
	const fastResolve = (raw, vars) => (typeof raw === "string" && !raw.includes("var(") && !/env\s*\(/i.test(raw) ? raw : resolveVars(raw, vars));
	const effectiveColorScheme = (cs) => {
		const raw = String(cs ?? "").trim().toLowerCase();
		if (raw && raw !== "normal") {
			const toks = raw.split(/\s+/).filter((t) => t && t !== "only");
			const hasLight = toks.includes("light");
			const hasDark = toks.includes("dark");
			if (hasLight && !hasDark) return "light";
			if (hasDark && !hasLight) return "dark";
		}
		return D.colorScheme === "light" ? "light" : "dark";
	};
	const resolveColorSchemeDecl = (decls, vars, parentCs) => {
		const raw = decls?.get("color-scheme");
		if (raw === undefined) return parentCs;
		const v = fastResolve(raw, vars).trim();
		if (!v || /^inherit$/i.test(v)) return parentCs;
		if (/^(initial|unset|revert|revert-layer)$/i.test(v)) return "normal";
		return v;
	};
	const splitTopRaw = (s) => {
		const out = [];
		let i = 0;
		while (i <= s.length) {
			const [p, j] = readUntil(s, i, ",");
			out.push(p.trim());
			i = j + 1;
		}
		return out;
	};
	const resolveLightDark = (value, scheme, depth = 0) => {
		if (typeof value !== "string" || depth > 12 || !/light-dark\s*\(/i.test(value)) return value;
		let out = "";
		let i = 0;
		const re = /light-dark\s*\(/gi;
		for (;;) {
			re.lastIndex = i;
			const m = re.exec(value);
			if (!m) break;
			if (m.index > 0 && /[\w-]/.test(value[m.index - 1])) {
				out += value.slice(i, re.lastIndex);
				i = re.lastIndex;
				continue;
			}
			out += value.slice(i, m.index);
			const [inner, end] = readUntil(value, re.lastIndex, ")");
			if (end >= value.length) {
				out += value.slice(m.index);
				i = value.length;
				break;
			}
			const parts = splitTopRaw(inner);
			if (parts.length !== 2 || !parts[0] || !parts[1]) {
				out += value.slice(m.index, end + 1);
			} else {
				const chosen = scheme === "light" ? parts[0] : parts[1];
				out += resolveLightDark(chosen, scheme, depth + 1);
			}
			i = end + 1;
		}
		return out + value.slice(i);
	};
	const hasKeyPrefix = (map, prefix) => {
		for (const k of map.keys()) if (k.startsWith(prefix)) return true;
		return false;
	};
	const cssWords = (v) => {
		const out = [];
		let depth = 0;
		let cur = "";
		for (const ch of String(v).trim()) {
			if (ch === "(") depth++;
			if (ch === ")") depth--;
			if (/\s/.test(ch) && depth === 0) {
				if (cur) out.push(cur);
				cur = "";
			} else cur += ch;
		}
		if (cur) out.push(cur);
		return out;
	};
	const isCssColour = (w) => /^(#|rgb|hsl|hwb|lab|lch|oklab|oklch|color|light-dark|var\()/i.test(w) || (/^[a-z]+$/i.test(w) && !/^(none|hidden|solid|dashed|dotted|double|groove|ridge|inset|outset|thin|medium|thick)$/i.test(w));
	const cssWidthOf = (v) => {
		let w = null;
		let none = false;
		let bare = String(v);
		for (let was = ""; was !== bare; ) {
			was = bare;
			bare = bare.replace(/(?<![\w-])(?!calc|min|max|clamp)[a-z-]+\([^()]*\)/gi, " ");
		}
		for (const word of bare.trim().split(/\s+/)) {
			if (/^(none|hidden)$/i.test(word)) none = true;
			else if (/^(thin|medium|thick)$/i.test(word)) w = { thin: "1px", medium: "3px", thick: "5px" }[word.toLowerCase()];
			else if (/^-?[\d.]+[a-z%]*$/i.test(word) || /^(calc|min|max|clamp)\(/i.test(word)) w = /^0+(\.0*)?[a-z%]*$/i.test(word) ? "0px" : word;
		}
		return none ? "0px" : w;
	};
	const cssLined = (v) => /(^|\s)(solid|dashed|dotted|double|groove|ridge|inset|outset)(\s|$)/i.test(v);
	const cssLineStyle = (v) => /(^|\s)(none|hidden|solid|dashed|dotted|double|groove|ridge|inset|outset)(\s|$)/i.test(v);
	const cssOutlineStyle = (v) => /(^|\s)(none|hidden|auto|solid|dashed|dotted|double|groove|ridge|inset|outset)(\s|$)/i.test(v);
	// Winning declarations -> the overlay's Style (only what the renderer knows).
	const toStyle = (decls, vars, parentStyle, schemeOverride) => {
		const st = {};
		const scheme = schemeOverride ?? effectiveColorScheme(resolveColorSchemeDecl(decls, vars, parentStyle?.["color-scheme"]));
		const resolveVal = (raw) => resolveLightDark(fastResolve(raw, vars), scheme);
		const set = (k, v) => {
			v = String(v).trim();
			if (!v || /^(initial|unset|revert|revert-layer)$/i.test(v)) return;
			if (/^inherit$/i.test(v)) {
				if (parentStyle?.[k] !== undefined) st[k] = parentStyle[k];
				// Said outright, for the UI: a button's font is not the
				// page's unless asked for (`font: inherit`, a reset).
				else if (FONT_KEYS.has(k)) st[k] = "inherit";
				// Non-inherited properties fall back to their CSS initial value
				// when the parent carries no explicit declaration.
				else if (k in INHERIT_INITIAL) st[k] = INHERIT_INITIAL[k];
				return;
			}
			if (k === "filter" || k === "backdrop-filter") v = normalizeFilter(v);
			st[k] = v;
		};
		let textFill;
		for (const [name, raw] of decls) {
			if (name.startsWith("--")) continue;
			const v = resolveVal(raw);
			if (name === "all") {
				// `all: initial` (a shadow tree's `:host` reset): the inherited
				// properties start again from their initial values, as do the
				// box's; `inherit` takes the parent's; `unset` and `revert`
				// keep what is inherited. Later declarations go on top.
				const w = v.trim().toLowerCase();
				if (w === "initial") {
					const cs = String(decls.get("color-scheme") ?? "");
					const dark = /\bdark\b/i.test(cs) && !/\blight\b/i.test(cs);
					for (const k in ALL_INITIAL) if (!decls.has(k)) st[k] = ALL_INITIAL[k];
					if (!decls.has("color")) st.color = dark ? "#ffffff" : "#000000";
					textFill = null;
				} else if (w === "inherit") for (const k of STYLE_FIELDS) if (!decls.has(k) && parentStyle?.[k] !== undefined) st[k] = parentStyle[k];
				continue;
			}
			// A variable nothing defines, without a fallback, makes the whole
			// declaration invalid at computed-value time: the property is
			// `unset` (inherited from the parent or its initial value), as in
			// a browser. Tidal TUI's `outline: 14px solid var(--tui-main)`
			// draws nothing in TIDAL when its settings file is not installed.
			const missing = undefinedVar(v);
			if (missing) {
				// Inherited properties take the parent's value; with none
				// known, TIDAL's body text (Tidal TUI's `font-size:
				// var(--font-size)` on every heading and label: 14px in TIDAL).
				// Others take their initial value: its `[role="menu"] {
				// background-color: var(--tui-main) }` leaves TIDAL's menus
				// see-through and `border-radius: var(--border-radius)` its
				// Play and Shuffle square.
				if (name === "-webkit-text-fill-color" || name === "text-fill-color") {
					if (parentStyle?.["-webkit-text-fill-color"] !== undefined) textFill = parentStyle["-webkit-text-fill-color"];
				} else if (INHERITED.has(name)) {
					if (parentStyle?.[name] !== undefined) st[name] = parentStyle[name];
					else if (!TIDAL_VAR.test(missing) && UNSET_INHERITED[name]) st[name] = UNSET_INHERITED[name];
				} else if (missing === "--img" && name === "background-image") {
					// The cover TIDAL paints from `--img` on its header art
					// box: the value goes on as it is, so the app knows the
					// theme's layers are the cover (Abyss Neptune's
					// `background-image: var(--img)`, no veil).
					st[name] = v;
				} else if (!TIDAL_VAR.test(missing)) {
					if (UNSET_INITIAL[name]) st[name] = UNSET_INITIAL[name];
					else if (name === "background") {
						st["background-color"] = "transparent";
						st["background-image"] = "none";
						st["background-position"] = "0% 0%";
						st["background-size"] = "auto";
						st["background-repeat"] = "repeat";
						st["background-attachment"] = "scroll";
					}
				}
				continue;
			}
			if (name === "background-color" && /^(initial|unset)$/i.test(v.trim())) set(name, "transparent");
			else if (name === "background-clip" || name === "-webkit-background-clip") set("background-clip", v.trim().toLowerCase());
			else if (name === "-webkit-text-fill-color" || name === "text-fill-color") {
				const t = v.trim();
				if (/^(initial|unset|revert|revert-layer|currentcolor)$/i.test(t)) textFill = null;
				else if (/^inherit$/i.test(t)) textFill = parentStyle?.["-webkit-text-fill-color"] ?? null;
				else if (t) textFill = t;
			} else if (name === "border") {
				const t = v.trim();
				if (/^(initial|unset|revert|revert-layer|inherit)$/i.test(t)) set("border", t);
				else if (!cssLineStyle(t)) set("border", "0px none");
				else set("border", t);
			} else if (name === "outline") {
				const t = v.trim();
				if (/^(initial|unset|revert|revert-layer|inherit)$/i.test(t)) set("outline", t);
				else if (!cssOutlineStyle(t)) set("outline", "0px none");
				else set("outline", t);
			} else if (STYLE_FIELDS.has(name)) set(name, v);
			else if (name === "background") {
				const t = v.trim();
				if (/^(initial|unset)$/i.test(t)) {
					for (const k of BG_LONG) delete st[k];
					st["background-color"] = "transparent";
					st["background-image"] = "none";
					st["background-position"] = "0% 0%";
					st["background-size"] = "auto";
					st["background-repeat"] = "repeat";
					st["background-attachment"] = "scroll";
				} else if (/^(inherit|revert|revert-layer)$/i.test(t)) {
					for (const k of BG_LONG) {
						delete st[k];
						set(k, t);
					}
				} else {
					const bg = parseBackground(t);
					st["background-color"] = bg.color;
					st["background-image"] = bg.image;
					st["background-position"] = bg.position;
					st["background-size"] = bg.size;
					st["background-repeat"] = bg.repeat;
					st["background-attachment"] = bg.attachment;
				}
			} else if (name === "font") {
				// The shorthand: `inherit`, or [style] [weight] size[/line] family.
				const t = v.trim();
				if (/^(inherit|initial|unset|revert|revert-layer)$/i.test(t)) {
					for (const k of FONT_KEYS) set(k, t);
				} else {
					const m = /^((?:(?:italic|oblique|normal|small-caps|bold|bolder|lighter|[1-9]00)\s+)*)([\d.]+(?:px|em|rem|pt|%)|xx-small|x-small|small|medium|large|x-large|xx-large)(?:\s*\/\s*\S+)?\s+(.+)$/i.exec(t);
					if (m) {
						for (const w of m[1].trim().split(/\s+/).filter(Boolean)) {
							if (/^(italic|oblique)$/i.test(w)) set("font-style", w);
							else if (/^(bold|bolder|lighter|[1-9]00)$/i.test(w)) set("font-weight", w);
						}
						set("font-size", m[2]);
						set("font-family", m[3]);
					}
				}
			} else if (name === "inset") {
				const p = v.split(/\s+/);
				const [t, r = t, b = t, l = r] = p;
				set("top", t);
				set("right", r);
				set("bottom", b);
				set("left", l);
			} else if (name === "place-items") {
				const [ai, ji = ai] = v.trim().split(/\s+/);
				if (ai) set("align-items", ai);
				if (ji) set("justify-items", ji);
			} else if (name === "place-content") {
				const [ac, jc = ac] = v.trim().split(/\s+/);
				if (jc) set("justify-content", jc);
			} else if (name === "place-self") {
				const [as] = v.trim().split(/\s+/);
				if (as) set("align-self", as);
			} else if (name === "text-decoration-line") set("text-decoration", v);
			else if (name === "-webkit-filter") set("filter", v);
			else if (name === "-webkit-clip-path") set("clip-path", v);
			// Chromium reads `-webkit-mask-*`, `mask`, and `-webkit-mask`
			// shorthands into the unprefixed `mask-*` fields.
			else if (name === "-webkit-mask-image") set("mask-image", v);
			else if (name === "-webkit-mask-size") set("mask-size", v);
			else if (name === "-webkit-mask-position") set("mask-position", v);
			else if (name === "-webkit-mask-repeat") set("mask-repeat", v);
			else if (name === "-webkit-mask-composite") set("mask-composite", v);
			else if (name === "mask" || name === "-webkit-mask") {
				const imgs = splitTop(v)
					.map((layer) => {
						const t = layer.trim();
						if (/^none$/i.test(t)) return "none";
						const m = /(?:-webkit-)?(?:repeating-)?(?:linear|radial|conic)-gradient\(|url\(|var\(/i.exec(t);
						if (!m) return "";
						let depth = 0,
							end = t.length;
						for (let j = t.indexOf("(", m.index); j < t.length; j++) {
							if (t[j] === "(") depth++;
							else if (t[j] === ")" && --depth === 0) {
								end = j + 1;
								break;
							}
						}
						return t.slice(m.index, end);
					})
					.filter(Boolean);
				if (imgs.length) set("mask-image", imgs.join(", "));
			}
			// Electron's drag regions in a frameless window.
			else if (name === "-webkit-app-region" || name === "app-region") set("app-region", v.toLowerCase());
			// `none` too: a theme that takes TIDAL's own backdrop blur away
			// (Sunken Tidal's play queue) shows what is behind the box
			// unblurred, which the UI reads ("none" parses to no filter).
			else if (name === "backdrop-filter" || name === "-webkit-backdrop-filter") set("backdrop-filter", v);
			else if (name === "translate" || name === "rotate" || name === "scale") {
				if (!/^none$/i.test(v.trim())) set(`-${name}`, v);
			}
			// `list-style: none` (or `square inside`): the marker's type, which
			// list items inherit from their list.
			else if (name === "list-style") {
				const type = v.trim().split(/\s+/).find((w) => !/^(inside|outside|url\(.*)$/i.test(w));
				if (type) set("list-style-type", type);
			}
		}
		// `margin-left` / `-right` (LuckyLP's 16px gap after the title) and
		// the other sides written apart from `margin`: the later of the
		// shorthand and each side wins, in one `margin` value.
		if ((decls.has("margin-left") || decls.has("margin-right")) && !decls._partialMargin) {
			let idx = 0,
				short = -1,
				iTop = -1,
				iRight = -1,
				iBottom = -1,
				iLeft = -1;
			for (const k of decls.keys()) {
				if (k === "margin") short = idx;
				else if (k === "margin-top") iTop = idx;
				else if (k === "margin-right") iRight = idx;
				else if (k === "margin-bottom") iBottom = idx;
				else if (k === "margin-left") iLeft = idx;
				idx++;
			}
			const [t, r = t, b = t, l = r] = (st.margin ?? "0").trim().split(/\s+/);
			const takeSide = (k, pos, cur, sideIdx) => {
				if (pos < 0 || pos < short) return cur;
				const v = resolveVal(decls.get(k)).trim();
				if (!v || /^(initial|unset|revert|revert-layer)$/i.test(v)) return cur;
				if (/^inherit$/i.test(v)) {
					if (parentStyle?.[k] !== undefined) return parentStyle[k];
					if (parentStyle?.margin !== undefined) {
						const [pt, pr = pt, pb = pt, pl = pr] = String(parentStyle.margin).trim().split(/\s+/);
						return [pt, pr, pb, pl][sideIdx] ?? "0px";
					}
					return "0px";
				}
				return v;
			};
			st.margin = `${takeSide("margin-top", iTop, t, 0)} ${takeSide("margin-right", iRight, r, 1)} ${takeSide("margin-bottom", iBottom, b, 2)} ${takeSide("margin-left", iLeft, l, 3)}`;
		}
		// `outline` shorthand and `outline-style` / `-width` / `-color`
		// longhands resolved in declaration order so later overrides win.
		if (decls.has("outline-style") || decls.has("outline-width") || decls.has("outline-color")) {
			let idx = 0,
				iOutline = -1,
				iStyle = -1,
				iWidth = -1,
				iColor = -1;
			for (const k of decls.keys()) {
				if (k === "outline") iOutline = idx;
				else if (k === "outline-style") iStyle = idx;
				else if (k === "outline-width") iWidth = idx;
				else if (k === "outline-color") iColor = idx;
				idx++;
			}
			const getO = (k) => {
				if (!decls.has(k)) return "";
				const rv = resolveVal(decls.get(k)).trim();
				return !rv || undefinedVar(rv) ? "" : rv;
			};
			const rawShort = st.outline !== undefined && decls.has("outline") ? getO("outline") : "";
			const shortWords = rawShort ? cssWords(rawShort) : [];
			const baseStyle = st.outline !== undefined ? (shortWords.find((w) => /^(none|hidden|auto|solid|dashed|dotted|double|groove|ridge|inset|outset)$/i.test(w)) ?? "none") : "";
			const baseWidth = st.outline !== undefined ? (cssWidthOf(rawShort) ?? "") : "";
			const baseColor = st.outline !== undefined ? (shortWords.find(isCssColour) ?? "") : "";
			const overStyle = iStyle > iOutline ? getO("outline-style") : "";
			const overWidth = iWidth > iOutline ? getO("outline-width") : "";
			const overColor = iColor > iOutline ? getO("outline-color") : "";
			const effStyle = overStyle || baseStyle;
			if (overStyle && /^(none|hidden)$/i.test(overStyle)) {
				st.outline = "0px none";
			} else if (effStyle && !/^(none|hidden)$/i.test(effStyle)) {
				if (overStyle || (st.outline !== undefined && (overWidth || overColor))) {
					const width = overWidth || baseWidth || "3px";
					const colour = overColor || baseColor || st.color || parentStyle?.color || "currentcolor";
					set("outline", `${width} ${effStyle} ${colour}`);
				}
			}
		}
		// `border-style` / `-width` / `-color` written apart (the cotton candy
		// family's track list and queue panels: `border-style: solid;
		// border-width: 2px; border-color: ...`) make one `border` value, as
		// later than a `border` shorthand written before them; the width
		// defaults to `medium` (3px) and the colour to the element's `color`.
		let iBorderPos = -1,
			iBorderStylePos = -1;
		if (decls.has("border-style") || decls.has("border")) {
			let idx = 0;
			for (const k of decls.keys()) {
				if (k === "border") iBorderPos = idx;
				else if (k === "border-style") iBorderStylePos = idx;
				idx++;
			}
		}
		if (decls.has("border-style")) {
			const get = (k) => (decls.has(k) ? resolveVal(decls.get(k)).trim() : "");
			const style = get("border-style");
			if (style && iBorderStylePos > iBorderPos && !undefinedVar(style)) {
				// One to four sides' styles, top right bottom left.
				const [t, r = t, b = t, l = r] = style.split(/\s+/);
				const sides = [t, r, b, l].map((s) => !/^(none|hidden)$/i.test(s));
				if (!sides.some(Boolean)) {
					st.border = "0px none";
					st["border-width"] = "0px";
				} else {
					let width = get("border-width");
					let colour = get("border-color");
					if (undefinedVar(width)) width = "";
					if (undefinedVar(colour)) colour = "";
					const rawBorderShort = decls.has("border") ? get("border") : "";
					const short = rawBorderShort && !undefinedVar(rawBorderShort) ? cssWords(rawBorderShort) : st.border ? cssWords(st.border) : [];
					width ||= short.find((w) => /^[\d.]+[a-z%]*$/i.test(w) || /^(thin|medium|thick)$/i.test(w)) ?? "3px";
					// A `border-image` gradient paints the line (the family's
					// row separators fade in from both ends): its first stop
					// that is not see-through.
					if (!colour && decls.has("border-image")) {
						const g = /gradient\((.*)\)/is.exec(get("border-image"));
						const stops = g ? splitTop(g[1]).map((x) => x.trim()) : [];
						const solid = stops.find((x) => !/^(to\s|[\d.-]+(deg|turn|rad)\b)/i.test(x) && !/^(transparent|#0000(0000)?)\b/i.test(x) && !/^#[0-9a-f]{3}0\b/i.test(x) && !/^rgba\([^)]*,\s*0\)/i.test(x));
						if (solid && !undefinedVar(solid)) colour = solid.replace(/\s+[\d.]+%(\s+[\d.]+%)?$/, "");
					}
					colour ||= short.find(isCssColour) ?? st.color ?? parentStyle?.color ?? "currentcolor";
					set("border", `${width} ${[t, r, b, l][sides.indexOf(true)]} ${colour}`);
					// Sides with no style draw nothing (the family's track rows:
					// `border-style: solid none none none`, a line on top).
					if (!sides.every(Boolean)) st["border-width"] = sides.map((v) => (v ? width : "0px")).join(" ");
				}
			}
		}
		// `border: 1px solid;` (no colour, defaulting to `currentcolor`) or
		// `border` followed by a later `border-color` / `border-width` longhand
		// (Tidal TUI's `border: var(--border-width) var(--border-style);
		// border-color: var(--tui-border-inactive)`): fold into `border` so
		// single-shorthand consumers see the real width and colour.
		if (st.border && cssLined(st.border)) {
			let idx = 0,
				iBorder = -1,
				iStyle = -1,
				iColor = -1,
				iWidth = -1;
			for (const k of decls.keys()) {
				if (k === "border") iBorder = idx;
				else if (k === "border-style") iStyle = idx;
				else if (k === "border-color") iColor = idx;
				else if (k === "border-width") iWidth = idx;
				idx++;
			}
			const words = cssWords(st.border);
			const hasColor = words.some(isCssColour);
			const anchor = Math.max(iBorder, iStyle);
			const rawColor = iColor > anchor ? resolveVal(decls.get("border-color")).trim() : "";
			const overColor = rawColor && !undefinedVar(rawColor) ? (cssWords(rawColor)[0] ?? "") : "";
			const rawWidth = iWidth > anchor ? resolveVal(decls.get("border-width")).trim() : "";
			const overWidth = rawWidth && !undefinedVar(rawWidth) ? (cssWidthOf(cssWords(rawWidth)[0] ?? "") ?? "") : "";
			if (overColor || overWidth || !hasColor) {
				const styleWord = words.find((w) => /^(solid|dashed|dotted|double|groove|ridge|inset|outset)$/i.test(w)) ?? "solid";
				const width = overWidth || cssWidthOf(st.border) || "3px";
				const colour = overColor || words.find(isCssColour) || st.color || parentStyle?.color || "currentcolor";
				set("border", `${width} ${styleWord} ${colour}`);
			}
		}
		// A side's own colour (`border-top-color`, a spinner's bright arc, or
		// the colour in a side's shorthand: DownloadManager's nav items,
		// `border-left: 3px solid transparent`) makes `border-color` the four
		// sides' colours, top right bottom left, from `border-color` or the
		// `border` shorthand's colour.
		if (
			decls.has("border-top-color") ||
			decls.has("border-top") ||
			decls.has("border-right-color") ||
			decls.has("border-right") ||
			decls.has("border-bottom-color") ||
			decls.has("border-bottom") ||
			decls.has("border-left-color") ||
			decls.has("border-left")
		) {
			let base = ["currentcolor"];
			if (st["border-color"]) base = cssWords(st["border-color"]);
			else if (st.border) base = [cssWords(st.border).find(isCssColour) ?? "currentcolor"];
			const [t, r = t, b = t, l = r] = base;
			const four = [t, r, b, l];
			// In the order they were written, the later winning.
			for (const [k, raw] of decls) {
				if (k === "border-color") {
					const v = resolveVal(raw).trim();
					if (v && !undefinedVar(v)) {
						const [ct, cr = ct, cb = ct, cl = cr] = cssWords(v);
						if (ct) four.splice(0, 4, ct, cr, cb, cl);
					}
					continue;
				}
				const m = BORDER_SIDE_COLOR_RE.exec(k);
				if (!m) continue;
				const v = resolveVal(raw).trim();
				const i = BOX_SIDES.indexOf(m[1]);
				if (m[2]) four[i] = v;
				else {
					const c = cssWords(v).find(isCssColour);
					if (c) four[i] = c;
				}
			}
			st["border-color"] = four.join(" ");
		}
		// A side's own width (`border-bottom: 0`, `border-left-width`) makes
		// `border-width` the four sides' widths, top right bottom left, in
		// the order the declarations were written: a CSS triangle (a box with
		// no size and `border: 10px solid transparent; border-bottom: 0`).
		// A side's shorthand with no border of the box's own (`border-right:
		// 1px solid ...` alone, or after `border: none`) is the box's border,
		// on that side: its width, style and colour, the other sides none.
		const noBox = !st.border || cssWidthOf(st.border) === "0px";
		const borderAnchor = Math.max(iBorderPos, iBorderStylePos);
		const sidePos = (name) => {
			let idx = 0;
			for (const k of decls.keys()) {
				if (k === name) return idx;
				idx++;
			}
			return -1;
		};
		const lineSide =
			noBox &&
			BOX_SIDES.find((s) => {
				if (!decls.has(`border-${s}`) || sidePos(`border-${s}`) < borderAnchor) return false;
				const v = resolveVal(decls.get(`border-${s}`));
				return cssLined(v) && cssWidthOf(v) !== "0px";
			});
		if (lineSide) {
			const v = resolveVal(decls.get(`border-${lineSide}`)).trim();
			const colour = String(st["border-color"]).split(/\s+(?![^(]*\))/)[BOX_SIDES.indexOf(lineSide)];
			st.border = `${cssWidthOf(v) ?? "3px"} solid ${colour}`;
		}
		let hasBw = false;
		if (st.border && cssLined(st.border)) {
			if (decls.has("border-width")) hasBw = true;
			else
				for (const k of decls.keys())
					if (BORDER_SIDE_WIDTH_RE.test(k)) {
						hasBw = true;
						break;
					}
		}
		if (hasBw) {
			const four = Array(4).fill(lineSide ? "0px" : (cssWidthOf(st.border) ?? "3px"));
			for (const [k, raw] of decls) {
				const v = resolveVal(raw);
				if (k === "border") four.fill(lineSide ? "0px" : (cssWidthOf(v) ?? "3px"));
				else if (k === "border-width") {
					const p = v.trim().split(/\s+/);
					const [t, r = t, b = t, l = r] = p;
					four.splice(0, 4, t, r, b, l);
				} else {
					const m = BORDER_SIDE_WIDTH_RE.exec(k);
					if (!m) continue;
					const w = cssWidthOf(v);
					if (w !== null) four[BOX_SIDES.indexOf(m[1])] = w;
					else if (!m[2]) four[BOX_SIDES.indexOf(m[1])] = "3px";
				}
			}
			if (four.some((w) => w !== four[0])) st["border-width"] = four.join(" ");
		}
		// Fold per-corner `border-*-radius` longhands (including split TIDAL
		// cascade sides) back into `border-radius` (`tl tr br bl`).
		if (RADIUS_LONG.some((k) => decls.has(k))) {
			let idx = 0,
				short = -1;
			const pos = [-1, -1, -1, -1];
			for (const k of decls.keys()) {
				if (k === "border-radius") short = idx;
				else {
					const ci = RADIUS_LONG.indexOf(k);
					if (ci >= 0) pos[ci] = idx;
				}
				idx++;
			}
			const baseRaw = (st["border-radius"] ?? "0px").split("/")[0].trim();
			const baseParts = cssWords(baseRaw);
			const [tl, tr = tl, br = tl, bl = tr] = baseParts.length ? baseParts : ["0px"];
			const four = [tl, tr, br, bl];
			let any = st["border-radius"] !== undefined;
			for (let i = 0; i < 4; i++) {
				if (pos[i] < 0 || pos[i] < short) continue;
				const resolved = resolveVal(decls.get(RADIUS_LONG[i])).trim();
				if (!resolved || undefinedVar(resolved)) continue;
				if (/^(initial|unset|revert|revert-layer)$/i.test(resolved)) {
					four[i] = "0px";
					any = true;
					continue;
				}
				if (/^inherit$/i.test(resolved)) {
					if (parentStyle?.["border-radius"] !== undefined) {
						const pParts = cssWords(String(parentStyle["border-radius"]).split("/")[0].trim());
						const [ptl, ptr = ptl, pbr = ptl, pbl = ptr] = pParts.length ? pParts : ["0px"];
						four[i] = [ptl, ptr, pbr, pbl][i];
					} else {
						four[i] = "0px";
					}
					any = true;
					continue;
				}
				const first = cssWords(resolved)[0];
				if (first) {
					four[i] = first;
					any = true;
				}
			}
			if (any) st["border-radius"] = four.join(" ");
		}
		// The individual transform properties apply before `transform`.
		const parts = [];
		if (st["-translate"]) parts.push(`translate(${st["-translate"].trim().split(/\s+/).join(",")})`);
		if (st["-rotate"]) parts.push(`rotate(${st["-rotate"]})`);
		if (st["-scale"]) parts.push(`scale(${st["-scale"].trim().split(/\s+/).join(",")})`);
		delete st["-translate"];
		delete st["-rotate"];
		delete st["-scale"];
		if (parts.length) st.transform = [...parts, st.transform && !/^none$/i.test(st.transform) ? st.transform : ""].join(" ").trim();
		if (hasKeyPrefix(decls, "transition")) {
			const m = new Map();
			for (const [k, raw] of decls) if (k.startsWith("transition")) m.set(k, resolveVal(raw));
			const t = transition(m);
			if (t) st.transition = t;
		}
		if (hasKeyPrefix(decls, "animation")) {
			const m = new Map();
			for (const [k, raw] of decls) if (k.startsWith("animation")) m.set(k, resolveVal(raw));
			const a = animation(m);
			if (a) st.animation = a;
		}
		// A relative font size (`91%`, `.9em`) is of the parent's, so nested
		// ones compound, as in a browser: the cotton candy family's `font-
		// size: 91%` on the bar's time and on its wrapper makes the time 91 %
		// of 91 % (11.6 px in TIDAL 2.46.0). Resolved to points against the
		// size the element inherits, TIDAL's 14-point root where none is set.
		if (st["font-size"] !== undefined) {
			const m = /^(\d*\.?\d+)(%|em)\s*(!important)?$/i.exec(String(st["font-size"]).trim());
			if (m) st["font-size"] = `${+(parseFloat(m[1]) * (m[2] === "%" ? 0.01 : 1) * fontPx(parentStyle?.["font-size"])).toFixed(4)}px`;
		}
		if (textFill === undefined && parentStyle?.["-webkit-text-fill-color"] !== undefined) textFill = parentStyle["-webkit-text-fill-color"];
		if (typeof textFill === "string" && textFill) {
			st["-webkit-text-fill-color"] = textFill;
			st.color = textFill;
		} else if (textFill === null) st["-webkit-text-fill-color"] = null;
		return Object.keys(st).length ? st : null;
	};
	// An inherited font size in points: TIDAL's 14-point root for none (or
	// a word), `rem` of that root.
	const fontPx = (v) => {
		const m = /^(\d*\.?\d+)(px|rem|em|%)?\s*(!important)?$/i.exec(String(v ?? "").trim());
		if (!m) return 14;
		const n = parseFloat(m[1]);
		const unit = (m[2] ?? "px").toLowerCase();
		return unit === "px" ? n : unit === "%" ? (n / 100) * 14 : n * 14;
	};
	const hasContent = (decls) => {
		const c = (decls.get("content") ?? "").trim();
		return c !== "" && !/^(none|normal)$/i.test(c);
	};
	// Whether TIDAL's own stylesheet makes no `::before`/`::after` (`kind`)
	// for the anchor `el`: TIDAL's own boxes by name (`tidal_pseudo.json`,
	// the names of `tidal_pseudo::of`: id, `data-test`, each class, the
	// tag). A name with the box says TIDAL makes one; a name without it
	// (`0`, or with neither) that it makes none. A module's name whatever
	// its hash is not asked: it was measured on other modules of that name
	// (the pinned compact header's module was not on the captured pages).
	// Nothing measured: false.
	const PSEUDO = L.tidalPseudo ?? null;
	const PSEUDO_BARE = new Set(PSEUDO?.bare ?? []);
	const tidalMakesNone = (el, kind) => {
		if (!PSEUDO || el._hostKey === undefined) return false;
		const tag = el.localName;
		const at = (n) => el._attrs?.get(n) ?? "";
		const cls = D.elClassList(el);
		const names = [];
		if (at("id")) names.push(`${tag}#${at("id")}`);
		if (at("data-test")) names.push(`${tag}@${at("data-test")}`);
		for (let i = 0; i < cls.length; i++) names.push(`${tag}.${cls[i]}`);
		names.push(tag);
		let none = false;
		for (const n of names) {
			const row = PSEUDO.boxes[n];
			if (row) {
				const side = row[kind];
				if (side && typeof side === "object") return false;
				if (side === 0) none = true;
			} else if (PSEUDO_BARE.has(n)) none = true;
		}
		return none;
	};
	// What a theme's `::before` and `::after` rules say for the anchor `el`.
	const pseudoOf = (ix, el) => {
		D.pseudoRuns = (D.pseudoRuns ?? 0) + 1;
		let o = null;
		for (const kind of ["before", "after", "selection"]) {
			const px = ix.pseudo[kind];
			if (!px.size) continue;
			const decls = pseudoCascade(px, el);
			if (!decls) continue;
			if (kind === "selection") {
				const st = toStyle(decls, el._cc?.myVars ?? baseVars(), null);
				if (st) (o ??= {}).selection = st;
				continue;
			}
			// A pseudo-element exists only with a `content`. TIDAL's own
			// stylesheet gives many anchors theirs (`_dataContainer_::before`,
			// `_smallHeader_::before`), which a theme restyles without one;
			// where TIDAL makes none (the artist header, the shortcut tiles'
			// `::after`) a rule without `content` draws no box, as in Chromium.
			if (!hasContent(decls) && tidalMakesNone(el, kind)) continue;
			const fallbackVars = el._cc?.myVars ?? baseVars();
			let vars = fallbackVars;
			for (const [k, v] of decls)
				if (k.startsWith("--")) {
					if (vars === fallbackVars) vars = new Map(vars);
					vars.set(k, v);
				}
			// The words and/or image URL it draws (`content: "Tabs"`,
			// `content: ""`, or `content: url("data:image/svg+xml,...")`).
			const explicitContent = hasContent(decls);
			const rawContent = explicitContent ? fastResolve(decls.get("content"), vars) : "";
			if (explicitContent && /^(none|normal)$/i.test(rawContent.trim())) continue;
			const resolvedContent = explicitContent;
			const words = resolvedContent ? contentText(rawContent) : "";
			const imgUrl = resolvedContent ? contentUrl(rawContent) : null;
			const pseudoParent = el._cc?.st ? { ...(el._cc.inh ?? {}), ...el._cc.st } : (el._cc?.inh ?? null);
			const st = toStyle(decls, vars, pseudoParent) ?? (words.trim() || imgUrl ? {} : null);
			if (!st) continue;
			if (imgUrl) st["content-image"] = imgUrl;
			if (words.trim()) st.content = words;
			else if (resolvedContent && !imgUrl) st.content = "";
			// `--img: none` on TIDAL's header art box drops the art its
			// own rule paints from that variable.
			if (/^none$/i.test((decls.get("--img") ?? "").trim()) && st["background-image"] === undefined) st["background-image"] = "none";
			(o ??= {})[kind] = st;
		}
		return o;
	};
	// The styles a range input's track and thumb rules give it, with the
	// variables in scope at the input (`--volume-percentage` in its inline
	// style moves HorizontalVolumeSlider's fill). `null` with no such rule.
	const rangeParts = (el) => {
		const ix = buildIndex();
		if (!ix.pseudo.track.size && !ix.pseudo.thumb.size) return null;
		let o = null;
		for (const kind of ["track", "thumb"]) {
			const px = ix.pseudo[kind];
			if (!px.size) continue;
			const decls = pseudoCascade(px, el);
			if (!decls) continue;
			const fallbackVars = el._cc?.myVars ?? baseVars();
			let vars = fallbackVars;
			for (const [k, v] of decls)
				if (k.startsWith("--")) {
					if (vars === fallbackVars) vars = new Map(vars);
					vars.set(k, v);
				}
			const pseudoParent = el._cc?.st ? { ...(el._cc.inh ?? {}), ...el._cc.st } : (el._cc?.inh ?? null);
			const st = toStyle(decls, vars, pseudoParent);
			if (st) (o ??= {})[kind] = st;
		}
		return o;
	};
	// The text a `content` value draws: its quoted strings (`""` is an
	// empty box, a CSS triangle's); anything else draws nothing here.
	// Escapes are CSS's: `\f001` (up to six hex digits, and one white space
	// after them) is that code point, an icon font's glyph; a backslash
	// before a line break is nothing; before anything else, that character.
	const unescapeCss = (t) =>
		t.replace(/\\(?:([0-9a-fA-F]{1,6})[ \t\n\r\f]?|(\r\n|[\n\r\f])|([\s\S]))/g, (_, hex, nl, ch) => {
			if (hex) {
				const cp = parseInt(hex, 16);
				return cp === 0 || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff) ? "�" : String.fromCodePoint(cp);
			}
			return nl ? "" : (ch ?? "");
		});
	const contentText = (v) => {
		let out = "";
		String(v ?? "").replace(
			/url\(\s*(?:"(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\]|\\[\s\S])*'|[^)]*)\s*\)|"((?:[^"\\]|\\[\s\S])*)"|'((?:[^'\\]|\\[\s\S])*)'/gi,
			(_, a, b) => {
				if (a !== undefined || b !== undefined) out += unescapeCss(a ?? b ?? "");
				return "";
			},
		);
		return out;
	};
	const contentUrl = (v) => {
		let found = null;
		String(v ?? "").replace(
			/url\(\s*(?:"((?:[^"\\]|\\[\s\S])*)"|'((?:[^'\\]|\\[\s\S])*)'|([^)\s]+))\s*\)|"(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\]|\\[\s\S])*'/gi,
			(_, dq, sq, bare) => {
				if (found === null && (dq !== undefined || sq !== undefined || bare !== undefined)) {
					const raw = dq !== undefined ? unescapeCss(dq) : sq !== undefined ? unescapeCss(sq) : bare.trim();
					if (raw) found = raw;
				}
				return "";
			},
		);
		return found;
	};
	// A plugin element's own `::before` / `::after` boxes (lyrics-everywhere's
	// speech-bubble tail): drawn as the element's first and last child, so
	// only a box with a `content` that is shown exists, as in CSS.
	const ownPseudoOf = (ix, el) => {
		let o = null;
		for (const kind of ["before", "after"]) {
			const px = ix.pseudo[kind];
			if (!px.size) continue;
			const decls = pseudoCascade(px, el);
			if (!decls || !hasContent(decls)) continue;
			const fallbackVars = el._cc?.myVars ?? baseVars();
			let vars = fallbackVars;
			for (const [k, v] of decls)
				if (k.startsWith("--")) {
					if (vars === fallbackVars) vars = new Map(vars);
					vars.set(k, v);
				}
			const pseudoParent = el._cc?.st ? { ...(el._cc.inh ?? {}), ...el._cc.st } : (el._cc?.inh ?? null);
			const st = toStyle(decls, vars, pseudoParent) ?? {};
			if (/^none$/i.test(String(st.display ?? "").trim())) continue;
			(o ??= {})[kind] = { style: st, text: contentText(fastResolve(decls.get("content"), vars)) };
		}
		return o;
	};
	const ROOTS = () => [g.document.documentElement, g.document.body, D.wimp];
	// Resolved style of every element plugins styled, plus :root variables,
	// the page style and fonts.
	// TIDAL's own `:root` variables, as plugins read them back
	// (`getComputedStyle(document.documentElement)`) or use them in their
	// CSS; measured in TIDAL 2.43.2. They are not a theme's: they never
	// reach the overlay's variables, which recolour Tidalfast.
	// The corner radii are TIDAL 2.46.0's (`:root` in its sheet): CatJam's
	// cat is rounded by `var(--wave-border-radius--extra-small)`, 4 px. The
	// market radii are TIDAL 2.47.0's (`[data-market-theme]`): Lunallena's,
	// Giorgeous' and Sunken Tidal's queue button and search field are
	// rounded by `var(--market-core-radius-100)`, 6 px. The title bar's
	// height is TIDAL 2.47.0's one declaration of it (`:root {
	// --os-title-bar-height: 30px }`, on every platform; only its Windows
	// rules read it): Lunallena's and Giorgeous' `#main { max-height:
	// calc(100svh - var(--os-title-bar-height)) }` keeps the page box
	// above the window's foot.
	const TIDAL_COMMON_VARS = [
		["--os-title-bar-height", "30px"],
		["--wave-border-radius--none", "0"],
		["--wave-border-radius--extra-small", "4px"],
		["--wave-border-radius--small", "8px"],
		["--wave-border-radius--regular", "12px"],
		["--wave-border-radius--full", "1000px"],
		["--market-core-radius-none", "0px"],
		["--market-core-radius-6", "4px"],
		["--market-core-radius-10", "6px"],
		["--market-core-radius-20", "12px"],
		["--market-core-radius-33", "2px"],
		["--market-core-radius-66", "4px"],
		["--market-core-radius-100", "6px"],
		["--market-core-radius-200", "12px"],
		["--market-core-radius-266", "16px"],
		["--market-core-radius-400", "24px"],
		["--market-core-radius-533", "32px"],
		["--market-core-radius-circle", "1000px"],
		["--market-core-radius-forms", "var(--market-core-radius-100)"],
		["--market-core-radius-modals", "var(--market-core-radius-200)"],
		["--market-core-fill-black-color", "#000000"],
		["--market-core-fill-white-color", "#ffffff"],
		["--market-core-type-regular-weight", "400"],
		["--market-core-type-medium-weight", "500"],
		["--market-core-type-semibold-weight", "600"],
		["--market-core-type-bold-weight", "700"],
	];
	const TIDAL_DARK_VARS = [
		["--market-core-fill-10-color", "#ffffff0d"],
		["--market-core-fill-20-color", "#ffffff1a"],
		["--market-core-fill-30-color", "#ffffff26"],
		["--market-core-surface-10-color", "#141414"],
		["--market-core-surface-20-color", "#1c1c1c"],
		["--market-core-surface-30-color", "#282828"],
		["--market-core-divider-10-dark-mode-color", "#ffffff0d"],
		["--market-core-divider-20-dark-mode-color", "#ffffff14"],
		["--market-core-text-10-color", "#ffffff"],
		["--market-core-text-20-color", "#ffffff8c"],
		["--market-core-text-30-color", "#ffffff4d"],
		["--market-core-teal-text-color", "#16d8a7"],
		["--market-core-yellow-text-color", "#ffbf00"],
	];
	const TIDAL_LIGHT_VARS = [
		["--market-core-fill-10-color", "#0000000d"],
		["--market-core-fill-20-color", "#0000001a"],
		["--market-core-fill-30-color", "#00000026"],
		["--market-core-surface-10-color", "#ffffff"],
		["--market-core-surface-20-color", "#f4f4f6"],
		["--market-core-surface-30-color", "#e8e8ec"],
		["--market-core-divider-10-dark-mode-color", "#0000000d"],
		["--market-core-divider-20-dark-mode-color", "#00000014"],
		["--market-core-divider-10-light-mode-color", "#0000000d"],
		["--market-core-divider-20-light-mode-color", "#00000014"],
		["--market-core-text-10-color", "#141414"],
		["--market-core-text-20-color", "#14141499"],
		["--market-core-text-30-color", "#14141459"],
		["--market-core-teal-text-color", "#0d9f7b"],
		["--market-core-yellow-text-color", "#b8860b"],
	];
	const NO_VARS_DARK = new Map([...TIDAL_COMMON_VARS, ...TIDAL_DARK_VARS]);
	const NO_VARS_LIGHT = new Map([...TIDAL_COMMON_VARS, ...TIDAL_LIGHT_VARS]);
	const baseVars = () => (D.colorScheme === "light" ? NO_VARS_LIGHT : NO_VARS_DARK);
	let rootMemo = null;
	// Same declarations, variables and inherited style as last time: the
	// same result, and the same objects, so the children's cache holds too.
	// Only what changed is resolved again.
	// An element no theme colour reaches by a rule of its own shows what it
	// inherits where TIDAL gives it no colour either (`n` or `inherit` in
	// `tidal_cascade.js`): a theme's colour on an element round it, so it
	// is said here for the painter, which colours words by their element's
	// own style. Where TIDAL colours the element itself (or a stand-in's
	// `revert` keeps TIDAL's look), what is inside inherits that, not a
	// theme's colour from further out. Anchors absent from `tidal_cascade.js`
	// default to standard CSS inheritance for `INKS`.
	// An icon's parts are left as they are: the painter colours a glyph by
	// its own and its `svg`'s `fill`, then `color`.
	const inSvg = (el) => {
		for (let x = el; x; x = x.parentElement) if (x.localName === "svg") return true;
		return false;
	};
	const inkOf = (el, decls, st, parentStyle, prop, rules) => {
		if (st?.[prop] !== undefined) return 0;
		if (decls && /^\s*revert(-layer)?\s*$/i.test(String(decls.get(prop) ?? ""))) return -1;
		const f = rules?.get(prop);
		if (!f) {
			if (el._hostKey !== undefined && !el._hostKey.startsWith("theme-roles")) {
				return parentStyle?.[prop] !== undefined && !inSvg(el) ? 1 : 0;
			}
			return 0;
		}
		if (f.none || f.inherit) return parentStyle?.[prop] !== undefined && !inSvg(el) ? 1 : 0;
		return -1;
	};
	// The inherited properties that reach an element this way: its colour
	// and its type (a theme's font on a row shows on the row's words, as in
	// TIDAL, where TIDAL gives them none of their own).
	const INKS = ["color", "font-family", "font-size", "font-weight", "letter-spacing", "line-height", "text-transform", "visibility", "cursor"];
	const resolved = (el, decls, vars, parentStyle) => {
		let needsOwn = false;
		if (decls) {
			for (const [k, raw] of decls) {
				if (!k.startsWith("--") && /^\s*inherit\s*$/i.test(String(raw))) {
					needsOwn = true;
					break;
				}
			}
		}
		const parentOwn = needsOwn ? (D.flatParent(el)?._cc?.st ?? null) : null;
		const cc = el._cc;
		if (cc && cc.decls === decls && cc.vars === vars && cc.parent === parentStyle && cc.parentOwn === parentOwn && cc.cls === el._attrs?.get("class") && cc.sysScheme === D.colorScheme) return cc;
		let myVars = vars;
		if (decls) {
			let own = null;
			for (const [k, v] of decls)
				if (k.startsWith("--")) {
					own ??= new Map(vars);
					own.set(k, v);
				}
			if (own) myVars = own;
		}
		const ownCs = resolveColorSchemeDecl(decls, myVars, parentStyle?.["color-scheme"]);
		const parentForStyle = parentOwn ? { ...(parentStyle ?? {}), ...parentOwn } : parentStyle;
		const skipHostDefault = el._hostKey !== undefined && decls && decls._author === false;
		let st = decls && !skipHostDefault ? toStyle(decls, myVars, parentForStyle) : null;
		let inh = st ? { ...(parentStyle ?? {}), ...pickInherited(st) } : parentStyle;
		if (ownCs !== undefined && ownCs !== inh?.["color-scheme"]) inh = { ...(inh ?? {}), "color-scheme": ownCs };
		if (st?.["-webkit-text-fill-color"] === null) {
			delete st["-webkit-text-fill-color"];
			if (inh && "-webkit-text-fill-color" in inh) {
				inh = { ...inh };
				delete inh["-webkit-text-fill-color"];
			}
			if (!Object.keys(st).length) st = null;
		}
		// TIDAL's rules for the element are looked up once, and only for a
		// property something above it carries: with nothing to inherit or
		// to hold back, there is nothing to decide.
		let rules;
		for (const prop of INKS) {
			if (st?.[prop] !== undefined || (parentStyle?.[prop] === undefined && inh?.[prop] === undefined)) continue;
			rules ??= tidalRulesOf(el);
			const ink = inkOf(el, decls, st, parentStyle, prop, rules);
			if (ink > 0) st = { ...(st ?? {}), [prop]: parentStyle[prop] };
			else if (ink < 0 && inh?.[prop] !== undefined) {
				inh = { ...inh };
				delete inh[prop];
			}
		}
		// Resolve `background-color: currentColor` (e.g. progress-indicator taking
		// `[class^="_progressBarWrapper"] { color }` from its parent).
		if (st && /^\s*currentcolor\s*$/i.test(String(st["background-color"] ?? ""))) {
			const c = st.color ?? parentStyle?.color;
			if (c !== undefined) st = { ...st, "background-color": c };
			else if (el._hostKey !== undefined) {
				st = { ...st };
				delete st["background-color"];
				if (!Object.keys(st).length) st = null;
			}
		}
		if (cc !== undefined && el._hostKey === undefined) D.bumpInjVer?.(el);
		return (el._cc = { decls, vars, parent: parentStyle, parentOwn, cls: el._attrs?.get("class"), sysScheme: D.colorScheme, myVars, st, inh });
	};
	// The last `compute`'s index and what `restyle` keeps up to date in it.
	let computed = null;
	const ownPseudoEls = new Set();
	const noteOwnPseudo = (el, o) => {
		const sig = o ? JSON.stringify(o) : "";
		if ((el._ownPseudoSig ?? "") !== sig) {
			el._ownPseudoSig = sig;
			D.bumpInjVer?.(el);
		}
		if (sig) ownPseudoEls.add(el);
		else ownPseudoEls.delete(el);
	};
	// What the last `compute` would say now that the inline styles of `els`,
	// plugin elements, are all that changed: the new styles by element, each
	// of `els` and whatever inside it inherits differently. Null when that
	// is not all a build would work out again: a rule reads `style`, the page
	// changed in another way since, or an app element, an animation (its
	// keyframes are the overlay's) or a `::before`/`::after` box is involved.
	const restyle = (els) => {
		const ix = buildIndex();
		if (!computed || computed.ix !== ix || ix.styleAttr) return null;
		if (memoIx !== ix || memoGen !== D.domGen() || memoStructGen !== D.structGen() || memoHoverGen !== D.hoverGen() || memoActiveGen !== D.activeGen() || computed.hoverGen !== D.hoverGen() || computed.activeGen !== D.activeGen()) return null;
		const { styles, boxes } = computed;
		const ownPseudo = ix.pseudo.before.size > 0 || ix.pseudo.after.size > 0;
		const roots = ROOTS();
		const changed = new Map();
		const visit = (el, vars, parentStyle) => {
			if (el._hostKey !== undefined || el._before || roots.includes(el)) return false;
			const was = el._cc;
			const next = resolved(el, cascade(ix, el), vars, parentStyle);
			if (next === was) return true;
			const st = next.st;
			if (st?.animation || was?.st?.animation) return false;
			if (ownPseudo && (boxes.has(el) || ownPseudoOf(ix, el))) return false;
			if (st) styles.set(el, st);
			else styles.delete(el);
			changed.set(el, st);
			for (const c of D.flatKids(el)) if (c instanceof g.Element && c.localName !== "head" && c.localName !== "style" && c.localName !== "script" && !visit(c, next.myVars, next.inh)) return false;
			return true;
		};
		for (const el of els) {
			const up = D.flatParent(el)?._cc;
			if (!up || !el.isConnected || !visit(el, up.myVars, up.inh)) return null;
		}
		return changed;
	};
	const compute = () => {
		const t0 = L.stat ? Date.now() : 0;
		const ix = buildIndex();
		if (L.stat) L.stat("css: index", t0);
		const roots = ROOTS();
		const isRootEl = (el) => el === roots[0] || el === roots[1] || el === roots[2];
		const html = g.document.documentElement;
		const beforeForget = hostForgetSeq;
		if (html) cascade(ix, html);
		const framesWith = (frames, vars) =>
			frames.map(([off, decls]) => {
				const frame = toStyle(decls, vars, null) ?? {};
				// `--rotate: 360deg`: a custom property an animation moves.
				for (const [k, v] of decls) if (k.startsWith("--")) (frame.custom ??= {})[k] = String(v).trim();
				// A frame of the `scale` property (folded into `transform`
				// above) scales on top of the box's own `transform`, where
				// a `transform` frame takes its place: kept apart.
				if (decls.has("scale")) (frame.custom ??= {}).scale = fastResolve(String(decls.get("scale")), vars).trim();
				// A keyframe's own easing, for the interval after it.
				if (decls.has("animation-timing-function")) (frame.custom ??= {})["animation-timing-function"] = timingWord(fastResolve(decls.get("animation-timing-function"), vars));
				return [off, frame];
			});
		const hasGoneAncestor = (el, styles) => {
			for (let p = el; p instanceof g.Element; p = D.flatParent(p)) {
				const d = styles.get(p)?.display;
				if (d && /^none$/i.test(String(d).trim())) return true;
			}
			return false;
		};
		const ownPseudo = ix.pseudo.before.size > 0 || ix.pseudo.after.size > 0;
		if (!ownPseudo && ownPseudoEls.size) {
			for (const el of ownPseudoEls) {
				el._ownPseudoSig = "";
				D.bumpInjVer?.(el);
			}
			ownPseudoEls.clear();
		}
		if (
			computed &&
			computed.ix === ix &&
			computed.hostMutGen === D.hostMutGen() &&
			beforeForget === hostForgetSeq &&
			hostForgetSeq === computed.hostForgetSeq &&
			memoGen === D.domGen() &&
			memoHoverGen === D.hoverGen() &&
			memoActiveGen === D.activeGen() &&
			!L.page
		) {
			const injStyles = new Map();
			const injBoxes = new Map();
			const injAnim = [];
			let sawHostInInj = false;
			const walkInjSubtree = (el, vars, parentStyle) => {
				if (el._hostKey !== undefined || isRootEl(el)) {
					sawHostInInj = true;
					return;
				}
				if (L.stat) L.stat("css: visit", Date.now());
				const decls = cascade(ix, el);
				const { myVars, st, inh } = resolved(el, decls, vars, parentStyle);
				if (st) {
					injStyles.set(el, st);
					if (ix.keyframes.size && st.animation) injAnim.push([el, st, (n) => injStyles.set(el, n)]);
				}
				if (ownPseudo) {
					const hit = pmemo.get(el);
					let o;
					if (hit && hit.cc === el._cc) o = hit.o;
					else {
						o = ownPseudoOf(ix, el);
						pmemo.set(el, { cc: el._cc, o });
					}
					noteOwnPseudo(el, o);
					if (o) {
						injBoxes.set(el, o);
						if (ix.keyframes.size)
							for (const kind of ["before", "after"])
								if (o[kind]?.style?.animation) injAnim.push([el, o[kind].style, (n) => injBoxes.set(el, { ...injBoxes.get(el), [kind]: { ...injBoxes.get(el)[kind], style: n } })]);
					}
				}
				for (const c of D.flatKids(el)) if (c instanceof g.Element && c.localName !== "head" && c.localName !== "style" && c.localName !== "script") walkInjSubtree(c, myVars, inh);
			};
			const walkInj = (el, vars, parentStyle) => {
				if (el._hostKey === undefined && !isRootEl(el)) {
					walkInjSubtree(el, vars, parentStyle);
					return;
				}
				const cc = el._cc;
				const myVars = cc ? cc.myVars : vars;
				const inh = cc ? cc.inh : parentStyle;
				for (const c of D.flatKids(el)) {
					if (!(c instanceof g.Element) || c.localName === "head" || c.localName === "style" || c.localName === "script") continue;
					if (c._hostKey === undefined && !isRootEl(c)) walkInjSubtree(c, myVars, inh);
					else if (c._injCount > 0) walkInj(c, myVars, inh);
				}
			};
			if (html && html._injCount > 0) walkInj(html, baseVars(), null);
			if (sawHostInInj) {
				hostForgetSeq++;
			} else {
				let keyframes = computed.hostKeyframes;
				if (injAnim.length) {
					const kfCache = rootMemo.keyframes;
					const rv = computed.rootVars;
					for (const [el, st, setStyle] of injAnim) {
						const list = splitTop(st.animation);
						let renamed = false;
						for (let i = 0; i < list.length; i++) {
							const words = list[i].trim().split(" ");
							const name = words[0];
							const frames = ix.keyframes.get(name);
							if (!frames) continue;
							const own = el._cc?.myVars;
							let key = "";
							if (own && own !== rv)
								for (const v of keyframeVars(frames)) {
									const x = own.get(v);
									if (x !== rv.get(v)) key += `${v}=${x ?? ""};`;
								}
							if (key) {
								const special = `${name}~${hashString(key)}`;
								if (!keyframes[special]) {
									if (keyframes === computed.hostKeyframes) keyframes = { ...keyframes };
									keyframes[special] = framesWith(frames, own);
								}
								words[0] = special;
								list[i] = words.join(" ");
								renamed = true;
								continue;
							}
							if (keyframes[name]) continue;
							if (keyframes === computed.hostKeyframes) keyframes = { ...keyframes };
							const cached = kfCache.get(name);
							if (cached && cached.frames === frames) {
								keyframes[name] = cached.out;
								continue;
							}
							keyframes[name] = framesWith(frames, rv);
							kfCache.set(name, { frames, out: keyframes[name] });
						}
						if (renamed) {
							setStyle({ ...st, animation: list.join(",") });
							if (el._hostKey === undefined) D.bumpInjVer?.(el);
						}
					}
				}
				const hostStyles = computed.hostStyles;
				const styles = {
					get: (el) => injStyles.get(el) ?? hostStyles.get(el),
					set: (el, v) => (el._hostKey === undefined && !isRootEl(el) ? injStyles.set(el, v) : hostStyles.set(el, v)),
					delete: (el) => injStyles.delete(el) || hostStyles.delete(el),
					has: (el) => injStyles.has(el) || hostStyles.has(el),
				};
				const nextAnimated = new Set(computed.hostAnimatedEls);
				for (const [el, st] of injStyles) if (st.animation && !hasGoneAncestor(el, styles)) nextAnimated.add(el);
				animatedEls = nextAnimated;
				animCheckedAt = D.genSum();
				L.css._animOn = animatedEls.size > 0;
				L.css._animAt = animCheckedAt;
				computed.styles = styles;
				computed.injStyles = injStyles;
				computed.boxes = injBoxes;
				computed.hoverGen = D.hoverGen();
				computed.activeGen = D.activeGen();
				return { ix, styles, vars: computed.hostVars, page: computed.hostPage, wimpFill: computed.wimpFill, scrollbar: computed.hostScrollbar, fonts: ix.fonts, bytes: ix.bytes, keyframes, hover: ix.hover, active: ix.active, pseudo: computed.hostPseudo, boxes: injBoxes, selectable: computed.hostSelectable, fastInj: true };
			}
		}
		const hostStyles = new Map();
		const injStyles = new Map();
		const styles = {
			get: (el) => injStyles.get(el) ?? hostStyles.get(el),
			set: (el, v) => (el._hostKey === undefined && !isRootEl(el) ? injStyles.set(el, v) : hostStyles.set(el, v)),
			delete: (el) => injStyles.delete(el) || hostStyles.delete(el),
			has: (el) => injStyles.has(el) || hostStyles.has(el),
		};
		const rootVars = new Map();
		const page = {};
		let wimpFill;
		const boxes = new Map();
		const imgNone = [];
		const walk = (el, vars, parentStyle) => {
			if (L.stat) L.stat("css: visit", Date.now());
			const decls = cascade(ix, el);
			let { myVars, st, inh } = resolved(el, decls, vars, parentStyle);
			const isRoot = isRootEl(el);
			if (st) {
				if (el._hostKey === undefined && !isRoot) injStyles.set(el, st);
				else if (el._hostKey === "main-container" && st["background-image"] === "none") {
					const copy = { ...st };
					delete copy["background-image"];
					hostStyles.set(el, copy);
				} else hostStyles.set(el, st);
			}
			if (decls && el._hostKey !== undefined && /^none$/i.test(String(decls.get("--img") ?? "").trim())) imgNone.push(el);
			if (ownPseudo && el._hostKey === undefined && !isRoot) {
				const hit = pmemo.get(el);
				let o;
				if (hit && hit.cc === el._cc) o = hit.o;
				else {
					o = ownPseudoOf(ix, el);
					pmemo.set(el, { cc: el._cc, o });
				}
				noteOwnPseudo(el, o);
				if (o) boxes.set(el, o);
			}
			if (isRoot) {
				if (decls) for (const [k, v] of decls) if (k.startsWith("--")) rootVars.set(k, v);
				if (st) Object.assign(page, st);
				if (page["background-image"] === "none") delete page["background-image"];
				if (el === D.wimp) wimpFill = st?.["background-color"];
			}
			let childAuthor = false;
			for (const c of D.flatKids(el)) if (c instanceof g.Element && c.localName !== "head" && c.localName !== "style" && c.localName !== "script") if (walk(c, myVars, inh)) childAuthor = true;
			// A hover-only TIDAL overlay container (e.g. `._overlay_91ba65b`) whose
			// own rule only came from `tidalAuthorSheet` (`opacity: 0`) must still
			// publish its opacity gate when an author rule styled a descendant inside it.
			if (childAuthor && el._hostKey !== undefined && !isRoot && decls && decls._author === false && ix.bytes > 0 && decls.has("opacity")) {
				const op = decls.get("opacity");
				const cur = hostStyles.get(el);
				hostStyles.set(el, cur ? { ...cur, opacity: fastResolve(op, myVars).trim() } : { opacity: fastResolve(op, myVars).trim() });
			}
			return !!(decls?._author) || childAuthor;
		};
		const t1 = L.stat ? Date.now() : 0;
		if (html) walk(html, baseVars(), null);
		if (L.stat) L.stat("css: walk", t1);
		const pseudo = new Map();
		if (D.hosts && (ix.pseudo.before.size || ix.pseudo.after.size || ix.pseudo.selection.size)) {
			const t2 = L.stat ? Date.now() : 0;
			for (const el of D.hosts.values()) {
				if (!el.isConnected) continue;
				const hit = pmemo.get(el);
				let o;
				if (hit && hit.cc === el._cc) o = hit.o;
				else {
					o = pseudoOf(ix, el);
					pmemo.set(el, { cc: el._cc, o });
				}
				if (o) pseudo.set(el, o);
			}
			if (L.stat) L.stat("css: pseudo", t2);
		}
		for (const el of imgNone) {
			const o = pseudo.get(el) ?? {};
			if (o.before?.["background-image"] !== undefined) continue;
			pseudo.set(el, { ...o, before: { ...(o.before ?? {}), "background-image": "none" } });
		}
		const t3 = L.stat ? Date.now() : 0;
		const rootScheme = effectiveColorScheme(g.document?.documentElement?._cc?.inh?.["color-scheme"]);
		let vars;
		const last = rootMemo;
		let same = last !== null && last.ix === ix && last.scheme === rootScheme && last.src.size === rootVars.size;
		if (same) for (const [k, v] of rootVars) if (last.src.get(k) !== v) { same = false; break; }
		if (same) vars = last.vars;
		else {
			D.rootResolves = (D.rootResolves ?? 0) + 1;
			vars = {};
			for (const [k, v] of rootVars) vars[k] = resolveLightDark(fastResolve(v, rootVars), rootScheme).trim();
			// `@property` initial values, under a key no custom property can
			// have: the painter's `var()` falls back to them (see
			// `plugin_slots::css::resolve_vars`).
			for (const [k, v] of ix.initials) vars[`@property ${k}`] = resolveLightDark(v, rootScheme).trim();
			rootMemo = { src: rootVars, vars, scheme: rootScheme, keyframes: new Map(), ix };
		}
		if (L.stat) L.stat("css: root vars", t3);
		// The @keyframes the styled elements use, as [offset, style] lists
		// (kept with the variables they were resolved against).
		const t4 = L.stat ? Date.now() : 0;
		const keyframes = {};
		const kfCache = rootMemo.keyframes;
		// What animates: the elements, and their own `::before` /
		// `::after` boxes (each set back where it came from when renamed).
		const animated = [];
		if (ix.keyframes.size) {
			for (const [el, st] of hostStyles) if (st.animation) animated.push([el, st, (n) => hostStyles.set(el, n)]);
			for (const [el, st] of injStyles) if (st.animation) animated.push([el, st, (n) => injStyles.set(el, n)]);
			for (const [el, o] of boxes)
				for (const kind of ["before", "after"])
					if (o[kind]?.style?.animation) animated.push([el, o[kind].style, (n) => boxes.set(el, { ...boxes.get(el), [kind]: { ...boxes.get(el)[kind], style: n } })]);
			for (const [el, o] of pseudo)
				for (const kind of ["before", "after"])
					if (o[kind]?.animation) animated.push([el, o[kind], (n) => pseudo.set(el, { ...pseudo.get(el), [kind]: n })]);
		}
		if (animated.length)
			for (const [el, st, setStyle] of animated) {
				const list = splitTop(st.animation);
				let renamed = false;
				for (let i = 0; i < list.length; i++) {
					const words = list[i].trim().split(" ");
					const name = words[0];
					const frames = ix.keyframes.get(name);
					if (!frames) continue;
					const own = el._cc?.myVars;
					let key = "";
					if (own && own !== rootVars)
						for (const v of keyframeVars(frames)) {
							const x = own.get(v);
							if (x !== rootVars.get(v)) key += `${v}=${x ?? ""};`;
						}
					if (key) {
						const special = `${name}~${hashString(key)}`;
						keyframes[special] ??= framesWith(frames, own);
						words[0] = special;
						list[i] = words.join(" ");
						renamed = true;
						continue;
					}
					if (keyframes[name]) continue;
					const cached = kfCache.get(name);
					if (cached && cached.frames === frames) {
						keyframes[name] = cached.out;
						continue;
					}
					keyframes[name] = framesWith(frames, rootVars);
					kfCache.set(name, { frames, out: keyframes[name] });
				}
				if (renamed) {
					setStyle({ ...st, animation: list.join(",") });
					if (el._hostKey === undefined) D.bumpInjVer?.(el);
				}
			}
		if (L.stat) L.stat("css: keyframes", t4);
		const selectable = new Set();
		if (D.hosts && ix.userSelect) {
			const said = new Map();
			const saysSelectable = (n) => {
				if (!(n instanceof g.Element)) return false;
				let v = said.get(n);
				if (v === undefined) {
					const d = cascade(ix, n);
					const u = String(d?.get("user-select") ?? d?.get("-webkit-user-select") ?? "auto").replace(/!important/i, "").trim().toLowerCase();
					v = u === "auto" ? saysSelectable(n.parentNode) : u !== "none";
					said.set(n, v);
				}
				return v;
			};
			for (const el of D.hosts.values()) if (el.isConnected && saysSelectable(el)) selectable.add(el);
		}
		const hostAnimatedEls = new Set();
		const nextAnimated = new Set();
		for (const [el, st] of hostStyles)
			if (st.animation && !hasGoneAncestor(el, styles)) {
				hostAnimatedEls.add(el);
				nextAnimated.add(el);
			}
		for (const [el, st] of injStyles) if (st.animation && !hasGoneAncestor(el, styles)) nextAnimated.add(el);
		// Global native scrollbar look (`scrollbar-width`, `scrollbar-color`,
		// and `::-webkit-scrollbar` / `-track` / `-thumb` / `-thumb:hover`)
		// sampled once from the main scroll host or document root.
		let scrollbar = null;
		const scrollHosts = [D.hosts?.get("main-content"), D.hosts?.get("main"), D.hosts?.get("main-container"), g.document?.body, html].filter((e) => e?.isConnected);
		if (scrollHosts.length) {
			const sb = {};
			for (const el of scrollHosts) {
				const st = hostStyles.get(el);
				if (!sb.width && st?.["scrollbar-width"]) sb.width = st["scrollbar-width"];
				if (!sb.color && st?.["scrollbar-color"]) sb.color = st["scrollbar-color"];
			}
			if (!sb.width && page["scrollbar-width"]) sb.width = page["scrollbar-width"];
			if (!sb.color && page["scrollbar-color"]) sb.color = page["scrollbar-color"];
			for (const [kind, field] of [
				["scrollbar", "bar"],
				["scrollbar-track", "track"],
				["scrollbar-thumb", "thumb"],
				["scrollbar-thumb-hover", "thumb_hover"],
			]) {
				const px = ix.pseudo[kind];
				if (!px.size) continue;
				for (const el of scrollHosts) {
					const decls = pseudoCascade(px, el);
					if (!decls) continue;
					const st = toStyle(decls, el._cc?.myVars ?? rootVars, null);
					if (st) {
						sb[field] = st;
						break;
					}
				}
			}
			if (Object.keys(sb).length) scrollbar = sb;
		}
		computed = { ix, styles, hostStyles, injStyles, boxes, hostMutGen: D.hostMutGen(), hostForgetSeq, hoverGen: D.hoverGen(), activeGen: D.activeGen(), rootVars, hostVars: vars, hostPage: page, wimpFill, hostScrollbar: scrollbar, hostKeyframes: { ...keyframes }, hostPseudo: pseudo, hostSelectable: selectable, hostAnimatedEls };
		animatedEls = nextAnimated;
		animCheckedAt = D.genSum();
		L.css._animOn = animatedEls.size > 0;
		L.css._animAt = animCheckedAt;
		return { ix, styles, vars, page, wimpFill, scrollbar, fonts: ix.fonts, bytes: ix.bytes, keyframes, hover: ix.hover, active: ix.active, pseudo, boxes, selectable, fastInj: false };
	};
	// For the tests that count what a build works out again.
	D.computeOverlayStyles = compute;
	const pickInherited = (st) => {
		const o = {};
		for (const k of Object.keys(st)) if (INHERITED.has(k) && st[k] !== null) o[k] = st[k];
		return o;
	};

	// ---------------------------------------------------------------- getComputedStyle
	const BLOCK = new Set(["div", "p", "section", "article", "main", "aside", "header", "footer", "nav", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "form", "figure", "html", "body", "pre"]);
	const NONE = new Set(["head", "style", "script", "meta", "link", "title", "template"]);
	// What the cascade declares for `el` (variables resolved, inherited
	// properties carried down), with no used values: nothing here asks for
	// the element's box. Read only: the maps are shared.
	//
	// Worked out from the parent's and kept on the element (`_cs`) while
	// its own declarations and its parent's result are the same objects (the
	// cascade memo hands out the same Map until something that can change it
	// happens), so a script that scans the whole page (`querySelectorAll("*")`
	// and `getComputedStyle` on each, uwu-ifier on every added node) resolves
	// each element once instead of its whole chain of ancestors on every
	// call. While nothing changed at all (`csToken`), not even the chain is
	// checked again.
	// TIDAL's colour tokens on its root (TIDAL 2.47.0, measured), for
	// `getComputedStyle` only: the overlay keeps them unresolved, for the
	// UI's theme.
	const TIDAL_COLOR_VARS_DARK = [
		["--wave-color-solid-accent-fill", "#3fe"],
		["--wave-color-solid-contrast-fill", "#fff"],
		["--wave-color-solid-base-fill", "#000"],
		["--wave-color-opacity-contrast-fill-thick", "#fff9"],
		["--wave-color-opacity-contrast-fill-ultra-thick", "#fffc"],
	];
	const TIDAL_COLOR_VARS_LIGHT = [
		["--wave-color-solid-accent-fill", "#008074"],
		["--wave-color-solid-contrast-fill", "#141414"],
		["--wave-color-solid-base-fill", "#ffffff"],
		["--wave-color-opacity-contrast-fill-thick", "#14141499"],
		["--wave-color-opacity-contrast-fill-ultra-thick", "#141414cc"],
	];
	const ROOT_CS_DARK = { props: new Map(), vars: new Map([...TIDAL_COMMON_VARS, ...TIDAL_DARK_VARS, ...TIDAL_COLOR_VARS_DARK]) };
	const ROOT_CS_LIGHT = { props: new Map(), vars: new Map([...TIDAL_COMMON_VARS, ...TIDAL_LIGHT_VARS, ...TIDAL_COLOR_VARS_LIGHT]) };
	const rootCs = () => (D.colorScheme === "light" ? ROOT_CS_LIGHT : ROOT_CS_DARK);
	let csTok = null;
	let csIx = null;
	let csGens = -1;
	const csToken = (ix) => {
		const gens = D.genSum();
		if (csTok === null || csIx !== ix || csGens !== gens) {
			csTok = {};
			csIx = ix;
			csGens = gens;
		}
		return csTok;
	};
	// What TIDAL 2.46.0's own sheet gives its classes, for `getComputedStyle`
	// only (Tidalfast draws its own elements itself): an element carrying
	// one, TIDAL's or a plugin's copy of it, computes it under every rule a
	// plugin or theme declares, and what is inside inherits it. Its flex
	// and grid boxes (whose items Chromium blockifies: SongReleaseDate's
	// date in the player bar's title reads `flex`) and the text sizes,
	// weights and (dark) colours that differ from the page's. By exact
	// class, else by the class's name without its hash where every one of
	// TIDAL's classes of that name agrees.
	// Measured in TIDAL 2.46.0's own pages (Home, an album, My Collection's
	// albums and tracks, a track's menu, the now-playing view, at its
	// 2137 x 1183 window) for the classes the anchors carry, where its
	// sheets make the class set the property: a box of its own (`flex`,
	// `grid`, and `inline-flex` where its items' boxes made it `flex`),
	// font sizes and weights, and colours only where the class's own colour
	// is the one shown (a state class may change it).
	const TIDAL_LOOK_ENTRIES = {
		_actionContainer_: { display: "flex" },
		_actionText_d77b98b: { display: "flex", "font-weight": "500" },
		_actionTextInner_: { "font-size": "12px", "font-weight": "600", color: "rgb(255, 255, 255)" },
		_albumColumn_: { display: "flex" },
		_artistColumn_: { display: "flex" },
		_artistText_: { display: "block" },
		_artworkContainer_: { "font-size": "14px", "font-weight": "500" },
		_badge_57d1ccb: { display: "inline-flex" },
		_badge_7b2911e: { display: "flex" },
		_badgeCounter_bd84d2f: { color: "rgb(255, 255, 255)" },
		_bar_: { display: "flex" },
		_button_6808704: { display: "flex" },
		_button_98ab3d0: { display: "flex", color: "rgb(255, 255, 255)" },
		_button_a3412d0: { display: "flex" },
		_button_c25ce4d: { color: "rgba(255, 255, 255, 0.6)" },
		_button_c372e89: { display: "flex" },
		_button_wl3o7_17: { "font-size": "14px", "font-weight": "500" },
		_buttonContainer_a07db07: { display: "flex" },
		_buttonContainer_d207640: { display: "flex" },
		_card_38c6c04: { display: "flex" },
		_cardContainer_: { display: "flex" },
		_cellCoverContainer_: { display: "grid" },
		_cellImage_: { display: "flex" },
		_container_080b5dc: { display: "flex" },
		_container_4454af7: { display: "flex" },
		_container_84abbc3: { display: "flex" },
		_container_ad3e54e: { display: "flex" },
		_container_b3e8f28: { display: "flex" },
		_container_bb78f1d: { display: "flex" },
		_container_cb5cbe4: { display: "flex" },
		_container_f1be359: { display: "flex" },
		_containerRow_: { display: "flex" },
		_contentContainer_6f8427a: { display: "flex" },
		_contentItem_: { display: "flex" },
		_contextColumn_: { display: "flex" },
		_contextMenuButton_: { display: "flex" },
		_contextMenuButton_4c9ff38: { display: "flex", color: "rgba(255, 255, 255, 0.6)" },
		_contextMenuButton_9741d3a: { color: "rgba(255, 255, 255, 0.55)" },
		_creatorImageContainer_274e19d: { display: "grid" },
		_creatorImages_6cd6b4e: { display: "inline-flex" },
		_dataContainer_: { display: "flex" },
		_dateAddedColumn_: { display: "flex" },
		_defaultStyles_a1b9da9: { display: "grid" },
		_explicitBadge_b93510b: { display: "flex" },
		_extraIcon_56196ff: { display: "flex" },
		_feed_412931c: { display: "flex" },
		_flexWrapper_: { display: "flex" },
		_fxHoverControls_cb86dc6: { display: "flex" },
		_gray_c82f8e6: { color: "rgba(255, 255, 255, 0.6)" },
		_grid_97562f5: { display: "grid" },
		_header_2f58a49: { display: "flex" },
		_header_d2e600f: { display: "flex" },
		_headerColumn_fed0322: { display: "flex" },
		_headerContainer_5618a8d: { display: "flex" },
		_iconButton_: { display: "flex" },
		_indexColumn_3ac64ab: { display: "flex" },
		_indexNumber_de640b9: { color: "rgb(121, 119, 127)" },
		_link_86815a7: { display: "block" },
		_link_ce56174: { display: "flex" },
		_list_eaac7af: { display: "grid" },
		_listSection_26d6dae: { display: "flex" },
		_main_a5d9f44: { display: "grid" },
		_mainContainer_: { display: "flex" },
		_marketButton_1d16h_1: { display: "inline-flex" },
		// A market button's size sets its type (`._marketButton_1d16h_1.
		// _small_1d16h_3 { font-size: var(--market-button-small-size-text-
		// size); font-weight: ... }`: 14 px at 600, medium and large 16 px
		// at 600), its rank its colour (Play's primary pill reads rgb(16,
		// 16, 16), a secondary one white; measured).
		_small_1d16h_3: { "font-size": "14px", "font-weight": "600" },
		_medium_1d16h_4: { "font-size": "16px", "font-weight": "600" },
		_large_1d16h_5: { "font-size": "16px", "font-weight": "600" },
		_primary_1d16h_6: { color: "rgb(16, 16, 16)" },
		_secondary_1d16h_7: { color: "rgb(255, 255, 255)" },
		_marketPagingTabList_mibfb_1: { display: "flex" },
		_metaContainer_3980a6e: { display: "grid" },
		_navigationItem_: { display: "flex" },
		_nowPlayingContainer_: { display: "flex" },
		// Written for two classes (`._nowPlayingContainer_88d37df.
		// _nowPlayingHidden_7e74506 { visibility: hidden }`): the closed
		// now-playing view (StarryNight's sky in it is hidden there).
		_nowPlayingHidden_: { visibility: "hidden" },
		_occlusion_de6b9d3: { display: "grid" },
		_overflowButtons_: { display: "flex" },
		_overlayIconWrapper_6331eb1: { display: "flex" },
		_overline_70ce5b5: { "font-size": "12px", "font-weight": "600" },
		_playbackControls_: { display: "flex" },
		_player_: { display: "grid" },
		_playerContent_: { display: "contents" },
		_playQueueWrapper_: { display: "flex" },
		_primaryActions_097c7f3: { display: "flex" },
		_profilePicture_1786ea0: { display: "flex" },
		_repeatButton_: { display: "flex", color: "rgba(255, 255, 255, 0.55)" },
		_scrollableContent_4035207: { display: "flex" },
		_scrubberTime_: { color: "rgba(255, 255, 255, 0.35)", "font-size": "12px" },
		_scrubberTimeText_: { color: "rgba(255, 255, 255, 0.35)", "font-size": "12px" },
		_text_518b2d4: { "font-size": "12px" },
		_searchField_d9ef617: { color: "rgb(255, 255, 255)" },
		_searchFieldFilter_0f926aa: { color: "rgb(255, 255, 255)" },
		_sectionHeader_ca54638: { display: "flex" },
		_shortcutItem_6c8e7b4: { display: "flex", "font-weight": "600" },
		_shuffleButton_: { display: "flex", color: "rgba(255, 255, 255, 0.55)" },
		_sidebar_: { display: "flex" },
		_sidebarWrapper_: { display: "flex" },
		_sliderContainer_: { display: "flex" },
		_small_wl3o7_73: { "font-size": "14px", "font-weight": "500" },
		_smallButtons_: { display: "flex" },
		_smallHeader_: { display: "flex" },
		_smallText_a636ed6: { "font-size": "12px" },
		_soundOutputButton_a6d011c: { display: "flex" },
		_subMenuIcon_fbc18e3: { color: "rgb(120, 120, 135)" },
		_tableHeader_: { display: "flex", color: "rgba(255, 255, 255, 0.6)" },
		_tableRow_: { display: "flex", color: "rgb(255, 255, 255)" },
		_textContent_462c76e: { display: "flex" },
		// The now-playing cover's tilting box (2.47.0, computed).
		_tilt_8fda471: { position: "relative" },
		_textWrapper_da25926: { display: "flex" },
		_thumbnail_f82abfa: { display: "flex" },
		_timeColumn_: { display: "flex" },
		_title_2bc5e10: { "font-size": "14px", "font-weight": "600", color: "rgb(255, 255, 255)" },
		_title_3b8740e: { display: "flex" },
		_titleArtistStack_: { display: "flex" },
		_titleColumn_: { display: "flex" },
		_titleContainer_: { display: "flex" },
		_titleGroup_208d294: { display: "flex" },
		_titleText_1d0e44e: { color: "rgba(255, 255, 255, 0.3)" },
		_titleText_51cccae: { display: "block" },
		"_trackcells-sort_ecf19dd": { color: "rgba(255, 255, 255, 0.6)" },
		_trackContent_: { display: "flex" },
		_trackInfo_: { display: "flex" },
		_utilityButtons_: { display: "flex" },
		_utilityContainer_: { display: "flex" },
		// TIDAL's image cell (an emotion class: the same styles wherever it
		// is): the picture's absolutely placed box in a relative one.
		"css-16luxag": { position: "relative" },
		"css-1tk08rl": { position: "absolute" },
		"wave-text-capital-demi": { "font-size": "10px", "font-weight": "600" },
		"wave-text-caption-demi": { "font-size": "12px", "font-weight": "600" },
		"wave-text-description-demi": { "font-size": "14px", "font-weight": "600" },
		"wave-text-headline-bold": { "font-weight": "700" },
		"wave-text-subheadline-bold": { "font-size": "20px", "font-weight": "600" },
		"wave-text-title-bold": { "font-size": "32px", "font-weight": "700" },
	};
	const TIDAL_LOOK = new Map(Object.entries(TIDAL_LOOK_ENTRIES));
	// TIDAL's classes that set a market button's own tokens (index.css),
	// which win over its size and rank whatever the order of the classes:
	// [class, the classes of the rule the token feeds, the look]. The
	// now-playing header's icon buttons (`._iconButton_fe68160`: the
	// tertiary icon colour is `--market-core-text-20-color`, #ffffff8c; a
	// plugin's copy of the full screen button reads 55 % white at 600 in
	// TIDAL). The view's tabs, TIDAL's toggle buttons (`._toggleButton_
	// 934359e`): medium type (`--market-core-type-medium-weight`, 500) in
	// the tertiary grey (text-20), and while pressed (`._toggleButtonActive_
	// b595428`) black (`--market-core-fill-black-color`, #000000e6) on white;
	// what a plugin puts in a tab inherits that. A plugin's copy of a tab
	// keeps the look the sheet above gives it.
	const TIDAL_LOOK_TOKENS = [
		["_iconButton_fe68160", ["_tertiary_1d16h_8", "_iconOnly_1d16h_1"], { color: "rgba(255, 255, 255, 0.55)" }],
		["_toggleButton_934359e", ["_small_1d16h_3"], { "font-weight": "500", color: "rgba(255, 255, 255, 0.55)" }],
		["_toggleButtonActive_b595428", ["_toggleButton_934359e", "_tertiary_1d16h_8"], { color: "rgba(0, 0, 0, 0.9)", "background-color": "rgb(255, 255, 255)" }],
		// The lyrics' lines box (`div[data-test=lyrics-text]`): market text in
		// the `display-20` type, whose tokens `._text_4a89397` sets for the
		// lyrics (bold, `clamp(26px, 7cqw, 48px)` of the now-playing content,
		// 48 at any window wider than about 700 points), and white
		// (`._textWhite_`). A plugin's own lines inside inherit it
		// (radiant-lyrics' word-by-word box reads 48px, 700 in TIDAL).
		["_display20_1lyag_21", ["_marketText_1lyag_1", "_text_4a89397"], { "font-size": "48px", "font-weight": "700" }],
		["_textWhite_1lyag_319", ["_marketText_1lyag_1"], { color: "rgb(255, 255, 255)" }],
	];
	// A form control's own font, from Chromium's sheet (`font:
	// -webkit-small-control`, which TIDAL's normalize sizes back to its
	// parent's): weight 400 whatever its parent's, normal line height, and
	// a field's text in Chromium's field colour (HorizontalVolumeSlider's
	// range reads `rgb(16, 16, 16)` in TIDAL).
	const FORM_LOOK = { "font-weight": "400", "line-height": "normal" };
	const FIELD_LOOK = { ...FORM_LOOK, color: "rgb(16, 16, 16)" };
	const TAG_LOOK = { button: FORM_LOOK, input: FIELD_LOOK, select: FIELD_LOOK, textarea: FIELD_LOOK };
	// TIDAL's `._utilityButtons_4d7aaf9 button { color: var(--market-core-
	// text-20-color); display: flex }`: a plugin's button among the player
	// bar's utility buttons (OneClickLyrics', MusicVideoButton's) is grey.
	const inUtility = (el) => {
		for (let n = el.parentNode, i = 0; n instanceof g.Element && i < 4; n = n.parentNode, i++) if (String(n.getAttribute("class") ?? "").includes("_utilityButtons_")) return true;
		return false;
	};
	const UTILITY_BUTTON = { color: "rgba(255, 255, 255, 0.55)", display: "flex" };
	const lookCache = new Map();
	const pageLooks = new Map();
	const lookOf = (el) => {
		const tag = el.localName;
		// A plugin window's page has Chromium's sheet only.
		if (L.page) {
			const look = TAG_LOOK[tag];
			if (!look) return null;
			let m = pageLooks.get(tag);
			if (!m) pageLooks.set(tag, (m = new Map(Object.entries(look))));
			return m;
		}
		const cls = el.getAttribute?.("class") ?? "";
		const utility = tag === "button" && inUtility(el);
		if (!cls && !(tag in TAG_LOOK)) return null;
		const light = D.colorScheme === "light";
		const key = `${tag in TAG_LOOK ? tag : ""}|${utility ? "u" : ""}|${light ? "l" : ""}|${cls}`;
		const hit = lookCache.get(key);
		if (hit !== undefined) return hit;
		let out = null;
		const put = (look) => {
			for (const k in look) if (!(k === "color" && light)) (out ??= new Map()).set(k, look[k]);
		};
		if (tag in TAG_LOOK) put(TAG_LOOK[tag]);
		if (utility) put(UTILITY_BUTTON);
		const list = D.elClassList(el);
		for (let i = 0; i < list.length; i++) {
			const c = list[i];
			const look = TIDAL_LOOK.get(c) ?? TIDAL_LOOK.get(/^(_[A-Za-z0-9]+_)[0-9a-z]{5,8}(?:_\d+)?$/.exec(c)?.[1] ?? "");
			if (look) put(look);
		}
		for (const [c, needs, look] of TIDAL_LOOK_TOKENS) if (list.includes(c) && needs.every((n) => list.includes(n))) put(look);
		if (lookCache.size > 4096) lookCache.clear();
		lookCache.set(key, out);
		return out;
	};
	const cascadedOf = (ix, tok, el) => {
		const m = el._cs;
		if (m !== undefined && m.tok === tok) return m.res;
		const p = D.flatParent(el);
		const up = p instanceof g.Element ? cascadedOf(ix, tok, p) : rootCs();
		const d = cascade(ix, el);
		const look = lookOf(el);
		if (m !== undefined && m.d === d && m.up === up && m.look === look && m.scheme === D.colorScheme) {
			m.tok = tok;
			return m.res;
		}
		// Counted for the tests that check what a scan works out again.
		D.styleResolves = (D.styleResolves ?? 0) + 1;
		let vars = up.vars;
		const props = new Map();
		for (const [k, v] of up.props) if (INHERITED.has(k)) props.set(k, v);
		if (look) for (const [k, v] of look) props.set(k, v);
		if (d) {
			for (const [k, v] of d)
				if (k.startsWith("--")) {
					if (vars === up.vars) vars = new Map(vars);
					vars.set(k, v);
				}
			if (d.has("color-scheme")) {
				const rcs = fastResolve(d.get("color-scheme"), vars).trim();
				if (/^(initial|unset)$/i.test(rcs)) props.set("color-scheme", "normal");
				else if (rcs && !/^(inherit|revert|revert-layer)$/i.test(rcs)) props.set("color-scheme", rcs);
			}
			const scheme = effectiveColorScheme(props.get("color-scheme"));
			for (const [k, v] of d) {
				if (k.startsWith("--") || k === "color-scheme") continue;
				const r = resolveLightDark(fastResolve(v, vars), scheme);
				// `revert` (TIDAL's own value, which Tidalfast draws) keeps
				// what the element inherits or TIDAL's look gives it.
				if (r !== "inherit" && !/^\s*revert(-layer)?\s*$/i.test(r)) props.set(k, r);
			}
		}
		const res = { props, vars, base: null, look };
		el._cs = { tok, d, up, look, scheme: D.colorScheme, res };
		return res;
	};
	const cascaded = (el) => {
		const ix = buildIndex();
		return cascadedOf(ix, csToken(ix), el);
	};
	// The overlay style `el` has right now, with what it inherits, when it has
	// a `transition` (else null): the style a browser's style pass would
	// give it before the next change, from which a transition starts.
	const styleNow = (el) => {
		const ix = buildIndex();
		const own = cascade(ix, el);
		if (!own || !hasKeyPrefix(own, "transition")) return null;
		const chain = [];
		for (let n = el; n instanceof g.Element; n = D.flatParent(n)) chain.unshift(n);
		let vars = baseVars();
		let parent = null;
		let st = null;
		for (const n of chain) {
			const d = n === el ? own : cascade(ix, n);
			if (d) {
				let mine = null;
				for (const [k, v] of d)
					if (k.startsWith("--")) {
						mine ??= new Map(vars);
						mine.set(k, v);
					}
				if (mine) vars = mine;
			}
			const ownCs = resolveColorSchemeDecl(d, vars, parent?.["color-scheme"]);
			st = d ? toStyle(d, vars, parent) : null;
			parent = st ? { ...(parent ?? {}), ...pickInherited(st) } : parent;
			if (ownCs !== undefined && ownCs !== parent?.["color-scheme"]) parent = { ...(parent ?? {}), "color-scheme": ownCs };
		}
		return st;
	};
	// The declaration `getComputedStyle` hands out for a cascaded result:
	// built once per result and shared (copied only if a script writes to
	// its copy). The box is read when a size or transform is: as in a
	// browser, a script that only reads colours or images does not make the
	// page lay out (each such read waited for the UI's next layout after a
	// style change).
	const v = (value) => ({ value, important: false });
	// The variables resolved, once per set of them (most elements share
	// their parent's).
	const resolvedVars = new WeakMap();
	const varsOut = (vars) => {
		let out = resolvedVars.get(vars);
		if (!out) {
			out = [];
			for (const [k, x] of vars) out.push([k, v(resolveVars(x, vars).trim())]);
			resolvedVars.set(vars, out);
		}
		return out;
	};
	// What TIDAL 2.46.0's page gives everything in it (captured: `html {
	// font-family: "Square Sans Text VF", ...; font-size: calc(var(
	// --baseFontSize) * 1px) }`, 14 px, and `body { font-weight: 500 }`), so
	// an element that sets none of them computes TIDAL's values. A plugin
	// window's page keeps what it had (16 px, 400).
	const ROOT_FONT_PX = L.page ? 16 : 14;
	const BASE_WEIGHT = L.page ? "400" : "500";
	const BASE_FAMILY = L.page ? "nationale, sans-serif" : '"Square Sans Text VF", "Square Sans Text", Helvetica, Arial, sans-serif';
	const FONT_KEYWORDS = { "xx-small": 9, "x-small": 10, small: 13, medium: 16, large: 18, "x-large": 24, "xx-large": 32, "xxx-large": 48 };
	// A declared `font-size` as pixels, against the parent's (`em`, `%`,
	// `smaller`) and the root's (`rem`); null when it cannot be read.
	const declaredFontPx = (value, parent) => {
		const s = String(value).trim().toLowerCase();
		if (s === "inherit" || s === "unset" || s === "initial" || s === "revert") return parent;
		if (s in FONT_KEYWORDS) return FONT_KEYWORDS[s];
		if (s === "smaller") return parent / 1.2;
		if (s === "larger") return parent * 1.2;
		const m = /^(-?[\d.]+)(px|em|rem|%|pt)?$/.exec(s);
		if (m) {
			const n = parseFloat(m[1]);
			return m[2] === "em" ? n * parent : m[2] === "rem" ? n * ROOT_FONT_PX : m[2] === "%" ? (n * parent) / 100 : m[2] === "pt" ? (n * 4) / 3 : n;
		}
		const calc = /^calc\((.*)\)$/.exec(s);
		if (calc) {
			// `calc(14 * 1px)`, as TIDAL's root writes it: a product of numbers
			// and one length.
			let total = 1;
			for (const part of calc[1].split("*")) {
				const p = declaredFontPx(part, parent);
				if (p === null) return null;
				total *= p;
			}
			return total;
		}
		return null;
	};
	// The element's font size in pixels, as a browser computes it: its own
	// declared size against its parent's computed one, else the parent's.
	// Kept with the cascaded result, which changes when anything can.
	const fontSizeOf = (el) => {
		const m = el._cs;
		if (m === undefined) return ROOT_FONT_PX;
		if (m.res.fontPx !== undefined) return m.res.fontPx;
		const p = el.parentNode;
		const parent = p instanceof g.Element && p._cs !== undefined ? fontSizeOf(p) : ROOT_FONT_PX;
		const own = m.d?.get("font-size") ?? m.res.look?.get("font-size");
		const px = own === undefined ? parent : (declaredFontPx(resolveVars(own, m.res.vars), parent) ?? parent);
		m.res.fontPx = px;
		return px;
	};
	const WEIGHTS = { normal: "400", bold: "700" };
	// Blockification (CSS Display 3): the item of a flex or grid container, an
	// absolutely positioned or floated box and the root are block-level, so
	// their `display` computes to the block-level twin of an inline one
	// (Chromium reports `flex` for SongReleaseDate's `inline-flex` date in
	// the player bar's title, a flex box).
	const BLOCKIFIED = { inline: "block", "inline-block": "block", "inline-flex": "flex", "inline-grid": "grid", "inline-table": "table", "inline-list-item": "list-item", "table-row-group": "block", "table-header-group": "block", "table-footer-group": "block", "table-row": "block", "table-cell": "block", "table-column-group": "block", "table-column": "block", "table-caption": "block", "ruby-base": "block", "ruby-text": "block" };
	const FLEX_OR_GRID = /^(inline-)?(flex|grid)$/;
	// An element's `display` before any rule: Chromium's own sheet, and on
	// TIDAL's page its normalize sheet (`audio, canvas, video {
	// display: inline-block }`, `audio:not([controls])` and `[hidden]` not
	// shown, `details`, `summary` and the like blocks). A picture and an
	// SVG are inline in Chromium, a slot `contents`.
	const TAG_DISPLAY = { li: "list-item", table: "table", caption: "table-caption", thead: "table-header-group", tbody: "table-row-group", tfoot: "table-footer-group", tr: "table-row", td: "table-cell", th: "table-cell", col: "table-column", colgroup: "table-column-group", button: "inline-block", input: "inline-block", select: "inline-block", textarea: "inline-block", meter: "inline-block", progress: "inline-block", slot: "contents" };
	const TIDAL_TAG_BLOCK = new Set(["details", "figcaption", "hgroup", "summary", "dialog", "fieldset", "legend", "hr", "address", "blockquote", "dl", "dt", "dd", "menu"]);
	const tagDisplay = (el) => {
		const t = el.localName;
		if (NONE.has(t) || el.hasAttribute?.("hidden")) return "none";
		if (t === "dialog" && !el.hasAttribute?.("open")) return "none";
		if (el.hasAttribute?.("popover") && !el._popoverOpen) return "none";
		if (t === "audio" && !el.hasAttribute?.("controls")) return "none";
		if (BLOCK.has(t)) return "block";
		if (TAG_DISPLAY[t] !== undefined) return TAG_DISPLAY[t];
		if (TIDAL_TAG_BLOCK.has(t)) return "block";
		if (!L.page && (t === "audio" || t === "canvas" || t === "video")) return "inline-block";
		return "inline";
	};
	const word = (x) =>
		String(x ?? "")
			.replace(/!important/i, "")
			.trim()
			.toLowerCase();
	// The element's computed `display`, kept with its cascaded result. A
	// `display: contents` parent passes its own parent's box on: its
	// children are that box's items.
	const displayOf = (el) => {
		const res = el._cs?.res;
		// `hidden`, `dialog[open]`, and `[popover]` open state change display
		// without changing author rules: key the cached answer on all three.
		const hid = (el.hasAttribute?.("hidden") ? 1 : 0) | (el.localName === "dialog" && !el.hasAttribute?.("open") ? 2 : 0) | (el.hasAttribute?.("popover") && !el._popoverOpen ? 4 : 0);
		if (res?.display !== undefined && res.hid === hid) return res.display;
		const props = res?.props;
		const own = word(props?.get("display")) || tagDisplay(el);
		let d = own;
		if (BLOCKIFIED[d] !== undefined) {
			let up = el.parentNode;
			while (up instanceof g.Element && up._cs !== undefined && displayOf(up) === "contents") up = up.parentNode;
			const upDisplay = up instanceof g.Element && up._cs !== undefined ? displayOf(up) : "";
			const out = /^(absolute|fixed)$/.test(word(props?.get("position"))) || /^(left|right|inline-start|inline-end)$/.test(word(props?.get("float")));
			if (FLEX_OR_GRID.test(upDisplay) || out || el === g.document?.documentElement) d = BLOCKIFIED[d];
		}
		if (res) {
			res.display = d;
			res.hid = hid;
		}
		return d;
	};
	// A corner radius as Chromium computes it: lengths in pixels (`0` is
	// `0px`, `em` and `rem` resolved), percentages kept, and the four
	// corners written as briefly as they read (`0 0 12px 12px` is
	// `0px 0px 12px 12px`, `8px 8px` is `8px`).
	const radiusPx = (value, fontPx) => {
		const s = String(value).trim();
		if (s.includes("/") || /var\(|calc\(/i.test(s)) return s;
		const parts = s.split(/\s+/).map((p) => {
			const m = /^(-?[\d.]+)(px|em|rem)?$/i.exec(p);
			if (!m) return p;
			const n = parseFloat(m[1]);
			const px = !m[2] || m[2].toLowerCase() === "px" ? n : m[2].toLowerCase() === "em" ? n * fontPx : n * ROOT_FONT_PX;
			return `${Math.round(px * 1000) / 1000}px`;
		});
		if (parts.length !== 4 && parts.length !== 3 && parts.length !== 2) return parts.join(" ");
		const [a, b, c = a, d = b] = parts;
		if (a === b && b === c && c === d) return a;
		if (a === c && b === d) return `${a} ${b}`;
		if (b === d) return `${a} ${b} ${c}`;
		return `${a} ${b} ${c} ${d}`;
	};
	// A length as pixels (`0`, `px`, `em` against the element's font,
	// `rem`, `vw`, `vh`); null for anything else (`auto`, `%`, `calc()`).
	const lengthPx = (s, fontPx) => {
		const m = /^(-?(?:\d+\.?\d*|\.\d+))(px|em|rem|vw|vh)?$/i.exec(s);
		if (!m || (!m[2] && Number(m[1]) !== 0)) return null;
		const n = Number(m[1]);
		const u = (m[2] ?? "px").toLowerCase();
		return u === "px" ? n : u === "em" ? n * fontPx : u === "rem" ? n * ROOT_FONT_PX : u === "vw" ? (n * g.innerWidth) / 100 : (n * g.innerHeight) / 100;
	};
	const pxText = (n) => `${Math.round(n * 1000) / 1000 || 0}px`;
	// Words apart at the top level (`calc(1px + 2px) 3px` is two).
	const spaceWords = (s) => {
		const out = [];
		let depth = 0;
		let cur = "";
		for (const ch of String(s).trim()) {
			if (ch === "(") depth++;
			if (ch === ")") depth--;
			if (/\s/.test(ch) && depth === 0) {
				if (cur) out.push(cur);
				cur = "";
			} else cur += ch;
		}
		if (cur) out.push(cur);
		return out;
	};
	const SIDES = ["top", "right", "bottom", "left"];
	// The box a positioned element is placed in: the window for a fixed
	// one, the nearest positioned ancestor's (in the flat tree) for an
	// absolute one, else the window.
	const containingBox = (el, pos) => {
		if (pos === "absolute")
			for (let n = el.parentNode ?? null; n; n = n.parentNode ?? n.host ?? null) {
				if (!(n instanceof g.Element)) continue;
				const p = word(cascaded(n).props.get("position"));
				if (p && p !== "static") return n.getBoundingClientRect();
			}
		return { top: 0, left: 0, right: g.innerWidth, bottom: g.innerHeight };
	};
	// The insets as Chromium resolves them (CSSOM): a box positioned
	// `fixed` or `absolute` reports its used values, its box's distance
	// from its containing block's sides; a `relative` one its offsets, an
	// `auto` side the opposite one negated (or 0); any other, and one not
	// shown, its computed values, lengths in pixels (`0` is `0px`) and
	// `auto` kept. `inset` is the four, written as briefly as they read.
	const insetsOf = (el, props, vars, fontPx, box) => {
		const spec = { top: "auto", right: "auto", bottom: "auto", left: "auto" };
		const clean = (x) => resolveVars(String(x), vars).replace(/!important/i, "").trim();
		// In the cascade's order: a later `inset` sets the four again.
		for (const [k, x] of props) {
			if (k === "inset") {
				const p = spaceWords(clean(x));
				if (!p.length) continue;
				const [t, r = t, b = t, l = r] = p;
				Object.assign(spec, { top: t, right: r, bottom: b, left: l });
			} else if (SIDES.includes(k)) spec[k] = clean(x);
		}
		const pos = word(props.get("position"));
		const shown = el.isConnected && displayOf(el) !== "none";
		if (shown && (pos === "fixed" || pos === "absolute")) {
			const r = box();
			const cb = containingBox(el, pos);
			return { top: pxText(r.top - cb.top), right: pxText(cb.right - r.right), bottom: pxText(cb.bottom - r.bottom), left: pxText(r.left - cb.left) };
		}
		if (shown && pos === "relative") {
			let up = null;
			const base = (across) => {
				up ??= el.parentNode instanceof g.Element ? el.parentNode.getBoundingClientRect() : { width: g.innerWidth, height: g.innerHeight };
				return across ? up.width : up.height;
			};
			const at = (side) => {
				const pct = /^(-?[\d.]+)%$/.exec(spec[side]);
				return pct ? (Number(pct[1]) * base(side === "left" || side === "right")) / 100 : lengthPx(spec[side], fontPx);
			};
			const off = (side, other) => at(side) ?? (at(other) === null ? 0 : -at(other));
			return { top: pxText(off("top", "bottom")), right: pxText(off("right", "left")), bottom: pxText(off("bottom", "top")), left: pxText(off("left", "right")) };
		}
		const out = {};
		for (const side of SIDES) {
			const n = lengthPx(spec[side], fontPx);
			out[side] = n === null ? spec[side] : pxText(n);
		}
		return out;
	};
	const computedBase = (el, res) => {
		const { props, vars } = res;
		const m = new Map();
		const box = () => el.getBoundingClientRect();
		m.set("display", v(tagDisplay(el)));
		for (const [k, x] of [
			["visibility", "visible"],
			["opacity", "1"],
			["color", "rgb(255, 255, 255)"],
			["background-color", "rgba(0, 0, 0, 0)"],
			["background-image", "none"],
			["background-position", "0% 0%"],
			["background-size", "auto"],
			["background-repeat", "repeat"],
			["font-weight", BASE_WEIGHT],
			["font-family", BASE_FAMILY],
			["position", "static"],
			["z-index", "auto"],
		])
			m.set(k, v(x));
		const resolveOriginPart = (tok, dim, xAxis) => {
			const s = String(tok ?? "50%").trim().toLowerCase();
			if (s === "center") return dim * 0.5;
			if (xAxis && s === "left") return 0;
			if (xAxis && s === "right") return dim;
			if (!xAxis && s === "top") return 0;
			if (!xAxis && s === "bottom") return dim;
			if (s.endsWith("%")) {
				const p = parseFloat(s);
				return Number.isFinite(p) ? (dim * p) / 100 : dim * 0.5;
			}
			const n = parseFloat(s);
			return Number.isFinite(n) ? n : dim * 0.5;
		};
		m.set("width", { get value() { return `${box().width}px`; }, important: false });
		m.set("height", { get value() { return `${box().height}px`; }, important: false });
		m.set("line-height", v("normal"));
		m.set("transform", v("none"));
		for (const [k, x] of props) {
			if (k === "background") {
				const t = String(x).trim();
				if (/^(inherit|initial|unset|revert|revert-layer)$/i.test(t)) {
					m.set("background-color", v(t));
					m.set("background-image", v("none"));
					m.set("background-position", v("0% 0%"));
					m.set("background-size", v("auto"));
					m.set("background-repeat", v("repeat"));
				} else {
					const bg = parseBackground(t);
					m.set("background-color", v(bg.color));
					m.set("background-image", v(bg.image));
					m.set("background-position", v(bg.position));
					m.set("background-size", v(bg.size));
					m.set("background-repeat", v(bg.repeat));
				}
			} else if (k === "filter" || k === "backdrop-filter") {
				m.set(k, v(normalizeFilter(x)));
			} else {
				m.set(k, v(/radius$/.test(k) ? radiusPx(x, fontSizeOf(el)) : x));
			}
		}
		m.set("display", v(displayOf(el)));
		// Computed values as a browser reports them: the font size in pixels,
		// a weight as its number, a z-index within a 32-bit integer (oneko's
		// `Number.MAX_SAFE_INTEGER` reads 2147483647), an address quoted.
		const size = fontSizeOf(el);
		m.set("font-size", v(`${Math.round(size * 100) / 100}px`));
		m.set("transform-origin", {
			get value() {
				const b = box();
				const cssW = lengthPx(props.get("width"), size);
				const cssH = lengthPx(props.get("height"), size);
				const w = cssW !== null && Number.isFinite(cssW) ? cssW : Number.isFinite(b.width) ? b.width : 0;
				const h = cssH !== null && Number.isFinite(cssH) ? cssH : Number.isFinite(b.height) ? b.height : 0;
				const raw = props.get("transform-origin");
				let parts = raw ? String(raw).trim().split(/\s+/) : [];
				if (parts.length === 1 && (parts[0].toLowerCase() === "top" || parts[0].toLowerCase() === "bottom")) {
					parts = ["50%", parts[0]];
				}
				const ox = resolveOriginPart(parts[0] ?? "50%", w, true);
				const oy = resolveOriginPart(parts[1] ?? "50%", h, false);
				return `${ox}px ${oy}px`;
			},
			important: false,
		});
		const weight = String(props.get("font-weight") ?? "").trim().toLowerCase();
		if (weight in WEIGHTS) m.set("font-weight", v(WEIGHTS[weight]));
		const z = String(props.get("z-index") ?? "").trim();
		if (/^-?\d+$/.test(z)) m.set("z-index", v(String(Math.max(-2147483648, Math.min(2147483647, Number(z))))));
		// An opacity is its number between 0 and 1 (`.75` reads `0.75`).
		const opacity = /^([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)(%?)$/i.exec(String(props.get("opacity") ?? "").trim());
		if (opacity) m.set("opacity", v(String(Math.min(1, Math.max(0, Number(opacity[1]) / (opacity[2] ? 100 : 1))))));
		for (const side of SIDES) m.set(side, { get value() { return insetsOf(el, props, vars, size, box)[side]; }, important: false });
		m.set("inset", {
			get value() {
				const { top: a, right: b, bottom: c, left: d } = insetsOf(el, props, vars, size, box);
				return b === d ? (a === c ? (a === b ? a : `${a} ${b}`) : `${a} ${b} ${c}`) : `${a} ${b} ${c} ${d}`;
			},
			important: false,
			synth: !props.has("inset"),
		});
		const image = m.get("background-image")?.value;
		if (image !== undefined) m.set("background-image", v(String(image).replace(/url\(\s*([^"')\s][^)]*?)\s*\)/g, 'url("$1")')));
		// A transform resolves to the matrix a browser reports.
		if (props.has("transform") && L.parseTransform) {
			const t = props.get("transform");
			m.set("transform", {
				get value() {
					try {
						const r = box();
						const { m: x, is2D } = L.parseTransform(t, [r.width, r.height]);
						return t.trim() === "none" ? "none" : is2D ? `matrix(${[x[0], x[1], x[4], x[5], x[12], x[13]].join(", ")})` : `matrix3d(${x.join(", ")})`;
					} catch {
						return t;
					}
				},
				important: false,
			});
		}
		// Colours as Chromium computes them, `rgb()` or `rgba()`. One whose
		// variable nobody defines is invalid at computed-value time: `color`
		// inherits, a background is transparent. The layer's `initial` for
		// TIDAL's own colour (its sheet's rules above) reads TIDAL's look,
		// else what the element inherits; `currentcolor` the element's colour.
		for (const k of ["color", "background-color"]) {
			const x = m.get(k)?.value;
			if (typeof x !== "string") continue;
			const s = x.trim();
			let c = s;
			if (/^currentcolor$/i.test(s)) c = k === "color" ? parentColor(el) : m.get("color").value;
			else if (/var\(/i.test(s) || /^initial$/i.test(s)) c = k === "color" ? ((/^initial$/i.test(s) && res.look?.get("color")) || parentColor(el)) : "rgba(0, 0, 0, 0)";
			m.set(k, v(rgbOf(c)));
		}
		for (const [k, x] of varsOut(vars)) m.set(k, x);
		return m;
	};
	const baseOf = (el) => {
		const res = cascaded(el);
		return (res.base ??= computedBase(el, res));
	};
	const parentColor = (el) => {
		const p = el.parentNode;
		return p instanceof g.Element ? baseOf(p).get("color").value : "rgb(255, 255, 255)";
	};
	// A colour as Chromium serialises a computed one (left as it is when it
	// cannot be read).
	const rgbOf = (s) => {
		const c = L.media?.parseColor?.(s);
		if (!c) return s;
		const [r, gr, b] = c.slice(0, 3).map((x) => Math.round(x * 255));
		if (c[3] >= 1) return `rgb(${r}, ${gr}, ${b})`;
		const a2 = Math.round(c[3] * 100) / 100;
		const a = Math.round(a2 * 255) === Math.round(c[3] * 255) ? a2 : Math.round(c[3] * 1000) / 1000;
		return `rgba(${r}, ${gr}, ${b}, ${a})`;
	};
	const computedStyle = (el, pseudo) => {
		if (!(el instanceof g.Element) || (pseudo && /::?(before|after|marker|placeholder|selection|-webkit-scrollbar)/.test(String(pseudo)))) return declProxy(new CSSStyleDeclaration());
		return D.computedDecl(el);
	};
	// A read of a computed style: while nothing a cascade depends on has
	// moved since the last one (the generations, the window and its
	// preferences) the element's own result is used without asking the
	// index and the token again.
	// (`D.quick`, read by dom.js's computed style).
	const stateNow = () => [D.genSum(), g.innerWidth, g.innerHeight, D.colorScheme, !!D.reducedMotion];
	let animatedEls = new Set();
	let animCheckedAt = -1;
	let checkingAnim = false;
	const varsForEl = (ix, el) => {
		const chain = [];
		for (let p = D.flatParent(el); p instanceof g.Element; p = D.flatParent(p)) chain.unshift(p);
		const bv = baseVars();
		let vars = bv;
		for (const p of chain) {
			const d = cascade(ix, p);
			if (d)
				for (const [k, v] of d)
					if (k.startsWith("--")) {
						if (vars === bv) vars = new Map(vars);
						vars.set(k, v);
					}
		}
		return vars;
	};
	const hasAnimNow = (ix, el) => {
		if (!el.isConnected) return false;
		for (let p = el; p instanceof g.Element; p = D.flatParent(p)) {
			const dp = cascade(ix, p)?.get("display");
			if (dp && /^none$/i.test(String(dp).trim())) return false;
		}
		const decls = cascade(ix, el);
		if (!decls || !hasKeyPrefix(decls, "animation")) return false;
		const m = new Map();
		let needVars = false;
		for (const [k, raw] of decls)
			if (k.startsWith("animation")) {
				if (String(raw).includes("var(")) needVars = true;
				m.set(k, raw);
			}
		if (needVars) {
			const vars = varsForEl(ix, el);
			for (const [k, raw] of m) m.set(k, resolveVars(raw, vars));
		}
		return !!animation(m);
	};
	const checkAnimReflow = () => {
		if (!animatedEls.size || checkingAnim) return;
		const sum = D.genSum();
		if (sum === animCheckedAt) return;
		animCheckedAt = sum;
		L.css._animAt = sum;
		checkingAnim = true;
		try {
			const ix = buildIndex();
			for (const el of [...animatedEls]) {
				if (!hasAnimNow(ix, el)) {
					el._animGen = (el._animGen ?? 0) + 1;
					animatedEls.delete(el);
				}
			}
		} finally {
			checkingAnim = false;
			L.css._animOn = animatedEls.size > 0;
		}
	};
	D.computedOf = (el) => {
		if (D.freshCount()) D.styleTick();
		checkAnimReflow();
		const q = D.quick;
		const m = el._cs;
		if (m !== undefined && m.tok === q.tok && q.sum === D.genSum() && q.w === g.innerWidth && q.h === g.innerHeight && q.scheme === D.colorScheme && q.rm === !!D.reducedMotion) return (m.res.base ??= computedBase(el, m.res));
		const before = stateNow();
		const base = baseOf(el);
		const after = stateNow();
		const same = before.every((x, i) => x === after[i]);
		q.tok = same ? csTok : null;
		[q.sum, q.w, q.h, q.scheme, q.rm] = after;
		return base;
	};

	// Whether any selector names attribute `k` (from the last index; a sheet
	// change since then resets every cascade anyway). No index yet: yes.
	const attrMatters = (k) => !index || index.attrNames.has(String(k).toLowerCase());
	// The custom properties the rules read, as of the last index (`null`
	// before there is one). A sheet that changes since marks the overlay for
	// a build of its own, which reads every inline style afresh.
	const varsRead = () => index?.varNames ?? null;
	// Whether a rule looks at siblings, children or position: then a changed
	// class can change what matches outside the element's own subtree.
	L.css = { setUserAgentSheet, panelGlass: PANEL_GLASS, panelBorder: PANEL_BORDER, parse: parseRules, sheetOf, documentSheets, treeSheets, styleElementDirty, sheetAttrChanged, checkAnimReflow, _animOn: false, _animAt: -1, compute, restyle, computedStyle, cascaded, styleNow, splitDecls, usesHover, hoverReach, activeReach, tryForgetState, syncStateGen, attrMatters, varsRead, rangeParts };
})();
