// Node's `util` for plugins' native code: `inspect` and `format` as Node
// writes them, `promisify`, the type checks, deep equality, `parseArgs`.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const { Buffer } = N;
	const custom = Symbol.for("nodejs.util.inspect.custom");
	const tagged = (v) => Object.prototype.toString.call(v).slice(8, -1);
	const own = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
	const listed = (o, k) => Object.prototype.propertyIsEnumerable.call(o, k);

	// ---- the type checks
	const TypedArray = Object.getPrototypeOf(Uint8Array);
	const sizeOf = (C) => Object.getOwnPropertyDescriptor(C.prototype, "size").get;
	const mapSize = sizeOf(Map);
	const setSize = sizeOf(Set);
	const holds = (fn) => (v) => {
		if (v === null || typeof v !== "object") return false;
		try {
			fn(v);
			return true;
		} catch {
			return false;
		}
	};
	const nameOfFn = (f) => (typeof f === "function" ? (Object.getPrototypeOf(f)?.constructor?.name ?? "") : "");
	const isShared = (v) => typeof SharedArrayBuffer !== "undefined" && v instanceof SharedArrayBuffer;
	const boxed = (C) => holds((v) => C.prototype.valueOf.call(v));
	const types = {
		isMap: holds((v) => mapSize.call(v)),
		isSet: holds((v) => setSize.call(v)),
		isWeakMap: holds((v) => WeakMap.prototype.has.call(v, v)),
		isWeakSet: holds((v) => WeakSet.prototype.has.call(v, v)),
		isDate: holds((v) => Date.prototype.getTime.call(v)),
		isRegExp: (v) => v instanceof RegExp && tagged(v) === "RegExp",
		isPromise: (v) => v instanceof Promise,
		isNativeError: (v) => v instanceof Error,
		isArrayBuffer: (v) => v instanceof ArrayBuffer,
		isSharedArrayBuffer: isShared,
		isAnyArrayBuffer: (v) => v instanceof ArrayBuffer || isShared(v),
		isArrayBufferView: (v) => ArrayBuffer.isView(v),
		isDataView: (v) => v instanceof DataView,
		isTypedArray: (v) => v instanceof TypedArray,
		isAsyncFunction: (f) => /^Async/.test(nameOfFn(f)),
		isGeneratorFunction: (f) => /GeneratorFunction$/.test(nameOfFn(f)),
		isGeneratorObject: (v) => /Generator$/.test(tagged(v)),
		isMapIterator: (v) => tagged(v) === "Map Iterator",
		isSetIterator: (v) => tagged(v) === "Set Iterator",
		isArgumentsObject: (v) => tagged(v) === "Arguments",
		isNumberObject: boxed(Number),
		isStringObject: boxed(String),
		isBooleanObject: boxed(Boolean),
		isBigIntObject: boxed(BigInt),
		isSymbolObject: boxed(Symbol),
		isModuleNamespaceObject: (v) => tagged(v) === "Module",
		// The engine does not tell a proxy from its target.
		isProxy: () => false,
		isExternal: () => false,
		isKeyObject: () => false,
		isCryptoKey: (v) => typeof g.CryptoKey === "function" && v instanceof g.CryptoKey,
	};
	types.isBoxedPrimitive = (v) => types.isNumberObject(v) || types.isStringObject(v) || types.isBooleanObject(v) || types.isBigIntObject(v) || types.isSymbolObject(v);
	for (const C of [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array]) types[`is${C.name}`] = (v) => v instanceof C;

	// ---- inspect
	const OPTIONS = { showHidden: false, depth: 2, colors: false, customInspect: true, showProxy: false, maxArrayLength: 100, maxStringLength: 10000, breakLength: 80, compact: 3, sorted: false, getters: false, numericSeparator: false };
	const STYLES = { special: "cyan", number: "yellow", bigint: "yellow", boolean: "yellow", undefined: "grey", null: "bold", string: "green", symbol: "green", date: "magenta", regexp: "red", module: "underline" };
	const pair = (open, close) => [open, close];
	const COLORS = { reset: pair(0, 0), bold: pair(1, 22), dim: pair(2, 22), italic: pair(3, 23), underline: pair(4, 24), blink: pair(5, 25), inverse: pair(7, 27), hidden: pair(8, 28), strikethrough: pair(9, 29), black: pair(30, 39), red: pair(31, 39), green: pair(32, 39), yellow: pair(33, 39), blue: pair(34, 39), magenta: pair(35, 39), cyan: pair(36, 39), white: pair(37, 39), gray: pair(90, 39), grey: pair(90, 39), redBright: pair(91, 39), greenBright: pair(92, 39), yellowBright: pair(93, 39), blueBright: pair(94, 39), magentaBright: pair(95, 39), cyanBright: pair(96, 39), whiteBright: pair(97, 39), bgBlack: pair(40, 49), bgRed: pair(41, 49), bgGreen: pair(42, 49), bgYellow: pair(43, 49), bgBlue: pair(44, 49), bgMagenta: pair(45, 49), bgCyan: pair(46, 49), bgWhite: pair(47, 49) };
	const plain = (s) => s;
	const coloured = (s, style) => {
		const c = COLORS[STYLES[style]];
		return c ? `\u001b[${c[0]}m${s}\u001b[${c[1]}m` : s;
	};
	const uncoloured = (s) => s.replace(/\u001b\[[0-9;]*m/g, "");
	const spaces = (n) => " ".repeat(n);
	const NAMED = { "\b": "\\b", "\t": "\\t", "\n": "\\n", "\f": "\\f", "\r": "\\r", "\\": "\\\\" };
	const quoted = (s) => {
		let q = "'";
		if (s.includes("'")) {
			if (!s.includes('"')) q = '"';
			else if (!s.includes("`") && !s.includes("${")) q = "`";
		}
		const out = s.replace(/[\x00-\x1f'\\\x7f-\x9f]|[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, (c) => {
			if (c === "'") return q === "'" ? "\\'" : c;
			const code = c.charCodeAt(0);
			return NAMED[c] ?? (code < 256 ? `\\x${code.toString(16).toUpperCase().padStart(2, "0")}` : `\\u${code.toString(16)}`);
		});
		return q + out + q;
	};
	const number = (n) => (Object.is(n, -0) ? "-0" : `${n}`);
	const primitive = (ctx, v) => {
		switch (typeof v) {
			case "string": {
				let more = "";
				if (v.length > ctx.maxStringLength) {
					const left = v.length - ctx.maxStringLength;
					v = v.slice(0, ctx.maxStringLength);
					more = `... ${left} more character${left > 1 ? "s" : ""}`;
				}
				if (ctx.compact !== true && v.length > 16 && v.length > ctx.breakLength - ctx.indent - 4)
					return (
						v
							.split(/(?<=\n)/)
							.map((line) => ctx.style(quoted(line), "string"))
							.join(` +\n${spaces(ctx.indent + 2)}`) + more
					);
				return ctx.style(quoted(v), "string") + more;
			}
			case "number":
				return ctx.style(number(v), "number");
			case "bigint":
				return ctx.style(`${v}n`, "bigint");
			case "symbol":
				return ctx.style(Symbol.prototype.toString.call(v), "symbol");
			case "undefined":
				return ctx.style("undefined", "undefined");
			default:
				return ctx.style(`${v}`, "boolean");
		}
	};
	// The name of what made it; null when nothing did.
	const madeBy = (v) => {
		let o = v;
		while (o !== null && o !== undefined) {
			const d = Object.getOwnPropertyDescriptor(o, "constructor");
			if (d !== undefined && typeof d.value === "function" && d.value.name !== "" && (o !== v || v instanceof d.value)) return String(d.value.name);
			o = Object.getPrototypeOf(o);
		}
		return null;
	};
	const prefix = (maker, tag, fallback, size = "") => {
		if (maker === null) return tag !== "" && fallback !== tag ? `[${fallback}${size}: null prototype] [${tag}] ` : `[${fallback}${size}: null prototype] `;
		return tag !== "" && maker !== tag ? `${maker}${size} [${tag}] ` : `${maker}${size} `;
	};
	const functionBase = (f, maker, tag) => {
		let src = "";
		try {
			src = Function.prototype.toString.call(f);
		} catch {}
		if (/^class\b[^(]*\{[^]*\}$/.test(src)) {
			let s = `class ${(own(f, "name") && f.name) || "(anonymous)"}`;
			if (maker !== "Function" && maker !== null) s += ` [${maker}]`;
			if (tag !== "" && maker !== tag) s += ` [${tag}]`;
			const up = Object.getPrototypeOf(f)?.name;
			return `[${s}${maker === null ? " extends [null prototype]" : up ? ` extends ${up}` : ""}]`;
		}
		const type = `${types.isAsyncFunction(f) ? "Async" : ""}${types.isGeneratorFunction(f) ? "Generator" : ""}Function`;
		let s = `[${type}${maker === null ? " (null prototype)" : ""}${f.name === "" || typeof f.name !== "string" ? " (anonymous)" : `: ${f.name}`}]`;
		if (maker !== type && maker !== null) s += ` ${maker}`;
		if (tag !== "" && maker !== tag) s += ` [${tag}]`;
		return s;
	};
	const errorBase = (ctx, err, maker, tag, keys) => {
		const name = err.name === undefined || err.name === null ? "Error" : String(err.name);
		let stack = err.stack ? String(err.stack) : Error.prototype.toString.call(err);
		if (!ctx.showHidden)
			for (const k of ["name", "message", "stack"]) {
				const i = keys.indexOf(k);
				if (i >= 0 && (typeof err[k] !== "string" || stack.includes(err[k]))) keys.splice(i, 1);
			}
		if ("cause" in err && !keys.includes("cause")) keys.push("cause");
		if (Array.isArray(err.errors) && !keys.includes("errors")) keys.push("errors");
		if (err.code && typeof err.code === "string" && stack.startsWith(`${name}:`) && /^ERR_/.test(err.code)) stack = `${name} [${err.code}]${stack.slice(name.length)}`;
		if (maker === null) stack = `[${name}: null prototype]${stack.startsWith(name) ? stack.slice(name.length) : `: ${stack}`}`;
		else if (!stack.includes(maker) && stack.startsWith(name)) stack = `${maker} [${name}]${stack.slice(name.length)}`.replace(/^(\w+) \[\1\]/, "$1");
		if (tag !== "" && maker !== tag && !stack.includes(tag)) stack = `${stack} [${tag}]`;
		const from = err.message ? stack.indexOf(err.message) + String(err.message).length : 0;
		if (stack.indexOf("\n    at", Math.max(0, from)) < 0) stack = `[${stack}]`;
		return ctx.indent ? stack.replaceAll("\n", `\n${spaces(ctx.indent)}`) : stack;
	};
	const KEY = /^[a-zA-Z_][a-zA-Z_0-9]*$/;
	const property = (ctx, o, depth, key, inList) => {
		const d = Object.getOwnPropertyDescriptor(o, key) ?? { value: o[key], enumerable: false };
		let text;
		if (d.get !== undefined) {
			const label = d.set !== undefined ? "Getter/Setter" : "Getter";
			text = ctx.style(`[${label}]`, "special");
			if (ctx.getters && (ctx.getters === true || (ctx.getters === "get" && d.set === undefined) || (ctx.getters === "set" && d.set !== undefined)))
				try {
					ctx.indent += 2;
					const v = d.get.call(o);
					text = v === null || typeof v !== "object" ? `${ctx.style(`[${label}:`, "special")} ${formatValue(ctx, v, depth)}${ctx.style("]", "special")}` : `${text} ${formatValue(ctx, v, depth)}`;
				} catch (err) {
					text = ctx.style(`[${label}: <Inspection threw (${err.message})>]`, "special");
				} finally {
					ctx.indent -= 2;
				}
		} else if (d.set !== undefined) text = ctx.style("[Setter]", "special");
		else {
			ctx.indent += 2;
			text = formatValue(ctx, d.value, depth);
			ctx.indent -= 2;
		}
		if (inList) return text;
		let name = typeof key === "symbol" ? ctx.style(Symbol.prototype.toString.call(key), "symbol") : key === "__proto__" ? "['__proto__']" : KEY.test(key) ? ctx.style(key, "name") : ctx.style(quoted(key), "string");
		if (d.enumerable === false) name = `[${name}]`;
		return `${name}: ${text}`;
	};
	const moreItems = (n) => `... ${n} more item${n > 1 ? "s" : ""}`;
	const listItems = (ctx, list, depth) => {
		const out = [];
		const most = Math.min(Math.max(0, ctx.maxArrayLength), list.length);
		let i = 0;
		while (i < list.length && out.length < most) {
			if (own(list, i)) {
				out.push(property(ctx, list, depth, i, true));
				i++;
				continue;
			}
			const from = i;
			while (i < list.length && !own(list, i)) i++;
			out.push(ctx.style(`<${i - from} empty item${i - from > 1 ? "s" : ""}>`, "undefined"));
		}
		if (i < list.length) out.push(moreItems(list.length - i));
		return out;
	};
	const typedItems = (ctx, list) => {
		const n = Math.min(Math.max(0, ctx.maxArrayLength), list.length);
		const out = [];
		for (let i = 0; i < n; i++) out.push(primitive(ctx, list[i]));
		if (list.length > n) out.push(moreItems(list.length - n));
		return out;
	};
	const entries = (ctx, list, size, write) => {
		const n = Math.min(Math.max(0, ctx.maxArrayLength), size);
		const out = [];
		ctx.indent += 2;
		for (const v of list) {
			if (out.length >= n) break;
			out.push(write(v));
		}
		ctx.indent -= 2;
		if (size > n) out.push(moreItems(size - n));
		return out;
	};
	const bufferItems = (ctx, b) => {
		const u = new Uint8Array(b);
		const n = Math.min(Math.max(0, ctx.maxArrayLength), u.length);
		const shown = Array.from(u.subarray(0, n), (x) => x.toString(16).padStart(2, "0")).join(" ");
		return [`${ctx.style("[Uint8Contents]", "special")}: <${shown}${u.length > n ? ` ... ${u.length - n} more byte${u.length - n > 1 ? "s" : ""}` : ""}>`];
	};
	// Many short entries of a list stand in columns.
	const inColumns = (ctx, out, list) => {
		let total = 0;
		let longest = 0;
		const n = ctx.maxArrayLength < out.length ? out.length - 1 : out.length;
		const widths = [];
		for (let i = 0; i < n; i++) {
			widths[i] = ctx.colors ? uncoloured(out[i]).length : out[i].length;
			total += widths[i] + 2;
			longest = Math.max(longest, widths[i]);
		}
		const width = longest + 2;
		if (!(width * 3 + ctx.indent < ctx.breakLength && (total / width > 5 || longest <= 6))) return out;
		const biased = Math.max(width - 3 - Math.sqrt(width - total / out.length), 1);
		const columns = Math.min(Math.round(Math.sqrt(2.5 * biased * n) / biased), Math.floor((ctx.breakLength - ctx.indent) / width), ctx.compact * 4, 15);
		if (columns <= 1) return out;
		const across = [];
		for (let i = 0; i < columns; i++) {
			let w = 0;
			for (let j = i; j < n; j += columns) w = Math.max(w, widths[j]);
			across.push(w + 2);
		}
		const numbers = list !== undefined && Array.prototype.every.call(list, (v) => typeof v === "number" || typeof v === "bigint");
		const pad = numbers ? "padStart" : "padEnd";
		const rows = [];
		for (let i = 0; i < n; i += columns) {
			const end = Math.min(i + columns, n);
			let row = "";
			let j = i;
			for (; j < end - 1; j++) row += `${out[j]}, `[pad](across[j - i] + out[j].length - widths[j]);
			row += numbers ? out[j].padStart(across[j - i] + out[j].length - widths[j] - 2) : out[j];
			rows.push(row);
		}
		if (n < out.length) rows.push(out[n]);
		return rows;
	};
	const joined = (ctx, out, base, braces, inList, depth, value) => {
		const fits = (start) => {
			let total = out.length + start;
			if (total + out.length > ctx.breakLength) return false;
			for (const s of out) {
				total += ctx.colors ? uncoloured(s).length : s.length;
				if (total > ctx.breakLength) return false;
			}
			return base === "" || !base.includes("\n");
		};
		const lead = base ? `${base} ` : "";
		if (ctx.compact !== true) {
			if (typeof ctx.compact === "number" && ctx.compact >= 1) {
				const n = out.length;
				if (inList && n > 6) out = inColumns(ctx, out, value);
				if (ctx.current - depth < ctx.compact && n === out.length && fits(out.length + ctx.indent + braces[0].length + base.length + 10)) {
					const line = out.join(", ");
					if (!line.includes("\n")) return `${lead}${braces[0]} ${line} ${braces[1]}`;
				}
			}
			const nl = `\n${spaces(ctx.indent)}`;
			return `${lead}${braces[0]}${nl}  ${out.join(`,${nl}  `)}${nl}${braces[1]}`;
		}
		if (fits(0)) return `${braces[0]}${base ? ` ${base}` : ""} ${out.join(", ")} ${braces[1]}`;
		const nl = `\n${spaces(ctx.indent)}`;
		return `${braces[0]}${base === "" && braces[0].length === 1 ? " " : `${base ? ` ${base}` : ""}${nl}  `}${out.join(`,${nl}  `)} ${braces[1]}`;
	};
	const formatRaw = (ctx, v, depth) => {
		const maker = madeBy(v);
		let tag = v[Symbol.toStringTag];
		if (typeof tag !== "string" || (tag !== "" && (ctx.showHidden ? own : listed)(v, Symbol.toStringTag))) tag = "";
		const isList = Array.isArray(v) || types.isTypedArray(v);
		let keys = ctx.showHidden ? Object.getOwnPropertyNames(v) : Object.keys(v);
		if (isList) keys = keys.filter((k) => !/^(?:0|[1-9]\d*)$/.test(k));
		keys.push(...Object.getOwnPropertySymbols(v).filter((k) => ctx.showHidden || listed(v, k)));
		let base = "";
		let braces = ["{", "}"];
		let items = () => [];
		let inList = false;
		if (Array.isArray(v)) {
			braces = [`${maker !== "Array" || tag !== "" ? prefix(maker, tag, "Array", `(${v.length})`) : ""}[`, "]"];
			if (v.length === 0 && keys.length === 0) return `${braces[0]}]`;
			items = listItems;
			inList = true;
		} else if (types.isSet(v)) {
			const size = setSize.call(v);
			const p = prefix(maker, tag, "Set", `(${size})`);
			if (size === 0 && keys.length === 0) return `${p}{}`;
			braces[0] = `${p}{`;
			items = (ctx, v, depth) => entries(ctx, Set.prototype.values.call(v), size, (x) => formatValue(ctx, x, depth));
		} else if (types.isMap(v)) {
			const size = mapSize.call(v);
			const p = prefix(maker, tag, "Map", `(${size})`);
			if (size === 0 && keys.length === 0) return `${p}{}`;
			braces[0] = `${p}{`;
			items = (ctx, v, depth) => entries(ctx, Map.prototype.entries.call(v), size, ([k, x]) => `${formatValue(ctx, k, depth)} => ${formatValue(ctx, x, depth)}`);
		} else if (types.isTypedArray(v)) {
			braces = [`${prefix(maker, tag, tagged(v), `(${v.length})`)}[`, "]"];
			if (v.length === 0 && keys.length === 0) return `${braces[0]}]`;
			items = typedItems;
			inList = true;
		} else if (types.isMapIterator(v) || types.isSetIterator(v)) braces[0] = `[${tagged(v)}] {`;
		else if (types.isArgumentsObject(v)) {
			keys = keys.filter((k) => !/^\d+$/.test(String(k)));
			braces = ["[Arguments] [", "]"];
			items = (ctx, v, depth) => listItems(ctx, Array.from(v), depth);
			inList = true;
			if (v.length === 0 && keys.length === 0) return `${braces[0]}]`;
		} else if (typeof v === "function") {
			base = functionBase(v, maker, tag);
			if (keys.length === 0) return ctx.style(base, "special");
		} else if (maker === "Object") {
			if (tag !== "") braces[0] = `${prefix(maker, tag, "Object")}{`;
			if (keys.length === 0) return `${braces[0]}}`;
		} else if (types.isRegExp(v)) {
			base = RegExp.prototype.toString.call(v);
			const p = prefix(maker, tag, "RegExp");
			if (p !== "RegExp ") base = p + base;
			if (keys.length === 0) return ctx.style(base, "regexp");
		} else if (types.isDate(v)) {
			const t = Date.prototype.getTime.call(v);
			base = Number.isNaN(t) ? "Invalid Date" : Date.prototype.toISOString.call(v);
			const p = prefix(maker, tag, "Date");
			if (p !== "Date ") base = p + base;
			if (keys.length === 0) return ctx.style(base, "date");
		} else if (v instanceof Error) {
			base = errorBase(ctx, v, maker, tag, keys);
			if (keys.length === 0) return base;
		} else if (types.isAnyArrayBuffer(v)) {
			braces[0] = `${prefix(maker, tag, "ArrayBuffer")}{`;
			keys.unshift("byteLength");
			items = bufferItems;
		} else if (types.isDataView(v)) {
			braces[0] = `${prefix(maker, tag, "DataView")}{`;
			keys.unshift("byteLength", "byteOffset", "buffer");
		} else if (types.isPromise(v)) {
			// The engine does not say what became of it.
			braces[0] = `${prefix(maker, tag, "Promise")}{`;
			if (keys.length === 0) return `${braces[0]} <pending> }`;
		} else if (types.isWeakSet(v) || types.isWeakMap(v)) {
			braces[0] = `${prefix(maker, tag, tagged(v))}{`;
			items = (ctx) => [ctx.style("<items unknown>", "special")];
		} else if (types.isBoxedPrimitive(v)) {
			const kind = tagged(v);
			const text = types.isStringObject(v);
			if (text) keys = keys.filter((k) => !/^\d+$/.test(String(k)));
			const inner = Object.getPrototypeOf(Object(v)) && { Number, String, Boolean, BigInt, Symbol }[kind]?.prototype.valueOf.call(v);
			base = `[${kind}${maker !== kind ? ` (${maker ?? "null prototype"})` : ""}: ${primitive({ ...ctx, style: plain, indent: 0 }, inner)}]`;
			if (tag !== "" && tag !== maker) base += ` [${tag}]`;
			if (keys.length === 0) return ctx.style(base, kind.toLowerCase());
		} else {
			braces[0] = `${prefix(maker, tag, "Object")}{`;
			if (keys.length === 0) return `${braces[0]}}`;
		}
		if (depth > ctx.depth && ctx.depth !== null) return ctx.style(`[${prefix(maker, tag, Array.isArray(v) ? "Array" : "Object").slice(0, -1)}]`, "special");
		depth += 1;
		ctx.seen.push(v);
		ctx.current = depth;
		const out = items(ctx, v, depth);
		for (const k of keys) out.push(property(ctx, v, depth, k, false));
		ctx.seen.pop();
		const ref = ctx.circular?.get(v);
		if (ref !== undefined) {
			const s = ctx.style(`<ref *${ref}>`, "special");
			if (ctx.compact !== true) base = base === "" ? s : `${s} ${base}`;
			else braces[0] = `${s} ${braces[0]}`;
		}
		if (ctx.sorted && !inList) out.sort(ctx.sorted === true ? undefined : ctx.sorted);
		return joined(ctx, out, base, braces, inList, depth, v);
	};
	const formatValue = (ctx, v, depth) => {
		if (v === null) return ctx.style("null", "null");
		if (typeof v !== "object" && typeof v !== "function") return primitive(ctx, v);
		if (ctx.customInspect) {
			const own = v[custom];
			if (typeof own === "function" && own !== inspect && v.constructor?.prototype !== v) {
				const left = ctx.depth === null ? null : ctx.depth - depth;
				const { style, seen, indent, circular, current, ...given } = ctx;
				const said = own.call(v, left, { ...given, stylize: style }, inspect);
				if (said !== v) return typeof said !== "object" ? `${said}` : formatValue(ctx, said, depth).replaceAll("\n", `\n${spaces(ctx.indent)}`);
			}
		}
		if (ctx.seen.includes(v)) {
			ctx.circular ??= new Map();
			if (!ctx.circular.has(v)) ctx.circular.set(v, ctx.circular.size + 1);
			return ctx.style(`[Circular *${ctx.circular.get(v)}]`, "special");
		}
		return formatRaw(ctx, v, depth);
	};
	function inspect(v, opts, depth, colors) {
		const ctx = { ...inspect.defaultOptions, seen: [], indent: 0, current: 0, circular: undefined };
		if (typeof opts === "boolean") {
			ctx.showHidden = opts;
			if (depth !== undefined) ctx.depth = depth;
			if (colors !== undefined) ctx.colors = colors;
		} else if (opts) for (const k of Object.keys(OPTIONS)) if (opts[k] !== undefined) ctx[k] = opts[k];
		ctx.style = ctx.colors ? coloured : plain;
		if (ctx.maxArrayLength === null) ctx.maxArrayLength = Infinity;
		if (ctx.maxStringLength === null) ctx.maxStringLength = Infinity;
		return formatValue(ctx, v, 0);
	}
	inspect.custom = custom;
	inspect.defaultOptions = { ...OPTIONS };
	inspect.colors = COLORS;
	inspect.styles = STYLES;
	N.inspect = inspect;

	// ---- format
	// Whether an object says itself what it is as text: with a `toString`
	// of its own class, not one of the language's.
	const ownText = (v) => {
		const primitive = v[Symbol.toPrimitive];
		if (typeof primitive === "function") return primitive !== Date.prototype[Symbol.toPrimitive];
		if (typeof v.toString !== "function") return false;
		let o = v;
		while (!own(o, "toString")) o = Object.getPrototypeOf(o);
		if (o === v) return true;
		const C = own(o, "constructor") ? Object.getOwnPropertyDescriptor(o, "constructor").value : undefined;
		return !(typeof C === "function" && g[C.name] === C);
	};
	const formatWithOptions = (opts, ...args) => {
		let a = 0;
		let out = "";
		let sep = "";
		const first = args[0];
		if (typeof first === "string") {
			if (args.length === 1) return first;
			let last = 0;
			for (let i = 0; i < first.length - 1; i++) {
				if (first.charCodeAt(i) !== 37) continue;
				const c = first[++i];
				let text;
				if (a + 1 !== args.length) {
					const v = c === "%" ? undefined : args[a + 1];
					if (c === "s") text = typeof v === "number" ? number(v) : typeof v === "bigint" ? `${v}n` : typeof v !== "object" || v === null || ownText(v) ? String(v) : inspect(v, { ...opts, depth: 0, colors: false, compact: 3 });
					else if (c === "j")
						try {
							text = JSON.stringify(v);
						} catch (err) {
							if (!/circular/i.test(err.message)) throw err;
							text = "[Circular]";
						}
					else if (c === "d") text = typeof v === "bigint" ? `${v}n` : typeof v === "symbol" ? "NaN" : number(Number(v));
					else if (c === "i") text = typeof v === "bigint" ? `${v}n` : typeof v === "symbol" ? "NaN" : number(Number.parseInt(v, 10));
					else if (c === "f") text = typeof v === "symbol" ? "NaN" : number(Number.parseFloat(v));
					else if (c === "O") text = inspect(v, opts);
					else if (c === "o") text = inspect(v, { ...opts, showHidden: true, showProxy: true, depth: 4 });
					else if (c === "c") text = "";
					else if (c === "%") {
						out += first.slice(last, i);
						last = i + 1;
						continue;
					} else continue;
					a++;
					out += first.slice(last, i - 1) + text;
					last = i + 1;
				} else if (c === "%") {
					out += first.slice(last, i);
					last = i + 1;
				}
			}
			if (last !== 0) {
				a++;
				sep = " ";
				out += first.slice(last);
			}
		}
		for (; a < args.length; a++) {
			out += sep + (typeof args[a] === "string" ? args[a] : inspect(args[a], opts));
			sep = " ";
		}
		return out;
	};
	const format = (...args) => formatWithOptions(undefined, ...args);

	// ---- equality (`isDeepStrictEqual`, assert's deep checks)
	const deepEqual = (a, b, strict, seen = new Map()) => {
		if (a === b) return a !== 0 || !strict || Object.is(a, b);
		if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) {
			if (typeof a === "number" && typeof b === "number") return Number.isNaN(a) && Number.isNaN(b);
			return !strict && (typeof a !== "object" || a === null) && (typeof b !== "object" || b === null) && a == b;
		}
		if (strict && Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
		if (tagged(a) !== tagged(b) || Array.isArray(a) !== Array.isArray(b)) return false;
		if (types.isDate(a) && a.getTime() !== b.getTime() && !(Number.isNaN(a.getTime()) && Number.isNaN(b.getTime()))) return false;
		if (types.isRegExp(a) && (String(a) !== String(b) || a.lastIndex !== b.lastIndex)) return false;
		if (a instanceof Error && (a.message !== b.message || a.name !== b.name || !deepEqual(a.cause, b.cause, strict, seen))) return false;
		if (types.isBoxedPrimitive(a) && !(types.isBoxedPrimitive(b) && Object.is(a.valueOf(), b.valueOf()))) return false;
		if (types.isAnyArrayBuffer(a)) return deepEqual(new Uint8Array(a), new Uint8Array(b), strict, seen);
		if (types.isDataView(a)) return deepEqual(new Uint8Array(a.buffer, a.byteOffset, a.byteLength), new Uint8Array(b.buffer, b.byteOffset, b.byteLength), strict, seen);
		if (types.isPromise(a) || types.isWeakMap(a) || types.isWeakSet(a)) return false;
		if (seen.get(a) === b) return true;
		seen.set(a, b);
		if (Array.isArray(a) || types.isTypedArray(a)) {
			if (a.length !== b.length) return false;
			if (types.isTypedArray(a)) {
				for (let i = 0; i < a.length; i++) if (!Object.is(a[i], b[i]) && (strict || a[i] !== b[i])) return false;
				return true;
			}
		}
		if (types.isSet(a)) {
			if (a.size !== b.size) return false;
			const left = [...b].filter((x) => !a.has(x));
			for (const x of a) {
				if (b.has(x)) continue;
				const i = left.findIndex((y) => deepEqual(x, y, strict, new Map(seen)));
				if (i < 0) return false;
				left.splice(i, 1);
			}
		}
		if (types.isMap(a)) {
			if (a.size !== b.size) return false;
			const left = [...b.keys()].filter((k) => !a.has(k));
			for (const [k, x] of a) {
				let other = k;
				if (!b.has(k)) {
					const i = left.findIndex((y) => deepEqual(k, y, strict, new Map(seen)));
					if (i < 0) return false;
					[other] = left.splice(i, 1);
				}
				if (!deepEqual(x, b.get(other), strict, seen)) return false;
			}
		}
		const keysOf = (o) => [...Object.keys(o), ...(strict ? Object.getOwnPropertySymbols(o).filter((k) => listed(o, k)) : [])];
		const ka = keysOf(a);
		if (ka.length !== keysOf(b).length) return false;
		return ka.every((k) => listed(b, k) && deepEqual(a[k], b[k], strict, seen));
	};
	N.deepEqual = deepEqual;

	// ---- system errors: libuv's numbers
	const UV = [["E2BIG", 7, -4093], ["EACCES", 13, -4092], ["EADDRINUSE", 98, -4091, 48], ["EADDRNOTAVAIL", 99, -4090, 49], ["EAGAIN", 11, -4088, 35], ["EALREADY", 114, -4084, 37], ["EBADF", 9, -4083], ["EBUSY", 16, -4082], ["ECANCELED", 125, -4081, 89], ["ECONNABORTED", 103, -4079, 53], ["ECONNREFUSED", 111, -4078, 61], ["ECONNRESET", 104, -4077, 54], ["EEXIST", 17, -4075], ["EHOSTUNREACH", 113, -4073, 65], ["EINTR", 4, -4072], ["EINVAL", 22, -4071], ["EIO", 5, -4070], ["EISDIR", 21, -4068], ["EMFILE", 24, -4066], ["EMSGSIZE", 90, -4065, 40], ["ENAMETOOLONG", 36, -4064, 63], ["ENETUNREACH", 101, -4062, 51], ["ENOENT", 2, -4058], ["ENOMEM", 12, -4057], ["ENOSPC", 28, -4055], ["ENOTCONN", 107, -4053, 57], ["ENOTDIR", 20, -4052], ["ENOTEMPTY", 39, -4051, 66], ["EPERM", 1, -4048], ["EPIPE", 32, -4047], ["EROFS", 30, -4043], ["ETIMEDOUT", 110, -4039, 60], ["EXDEV", 18, -4037], ["ENOTFOUND", 3008, -3008]];
	const SAID = { EACCES: "permission denied", EADDRINUSE: "address already in use", EBADF: "bad file descriptor", EBUSY: "resource busy or locked", ECANCELED: "operation canceled", ECONNREFUSED: "connection refused", ECONNRESET: "connection reset by peer", EEXIST: "file already exists", EHOSTUNREACH: "host is unreachable", EINVAL: "invalid argument", EIO: "i/o error", EISDIR: "illegal operation on a directory", EMFILE: "too many open files", ENAMETOOLONG: "name too long", ENOENT: "no such file or directory", ENOSPC: "no space left on device", ENOTDIR: "not a directory", ENOTEMPTY: "directory not empty", EPERM: "operation not permitted", EPIPE: "broken pipe", EROFS: "read-only file system", ETIMEDOUT: "connection timed out", EXDEV: "cross-device link not permitted" };
	const platform = L.callOp("platform", null);
	const unixOf = ([, linux, , mac]) => (platform === "darwin" && mac !== undefined ? mac : linux);
	N.errno = Object.fromEntries(UV.map((r) => [r[0], platform === "win32" ? r[2] : -unixOf(r)]));
	// `os.constants.errno`: the C library's. Windows' has its own from 36 on.
	N.errnoConstants = Object.fromEntries(UV.map((r) => [r[0], unixOf(r)]).filter(([, n]) => n < (platform === "win32" ? 36 : 3000)));
	if (platform === "win32") {
		const ours = "EDEADLK - ENAMETOOLONG ENOLCK ENOSYS ENOTEMPTY EILSEQ".split(" ");
		const posix = "EADDRINUSE EADDRNOTAVAIL EAFNOSUPPORT EALREADY EBADMSG ECANCELED ECONNABORTED ECONNREFUSED ECONNRESET EDESTADDRREQ EHOSTUNREACH EIDRM EINPROGRESS EISCONN ELOOP EMSGSIZE ENETDOWN ENETRESET ENETUNREACH ENOBUFS - ENOLINK ENOMSG ENOPROTOOPT - - ENOTCONN - ENOTSOCK ENOTSUP EOPNOTSUPP - EOVERFLOW - EPROTO EPROTONOSUPPORT EPROTOTYPE - ETIMEDOUT ETXTBSY EWOULDBLOCK".split(" ");
		for (const [first, names] of [[36, ours], [100, posix]]) names.forEach((n, i) => n !== "-" && (N.errnoConstants[n] = first + i));
	}
	N.saysOf = (code) => SAID[code];

	// ---- the rest
	const kPromisify = Symbol.for("nodejs.util.promisify.custom");
	const promisify = (fn) => {
		if (typeof fn !== "function") throw N.argType("original", "of type function", fn);
		if (fn[kPromisify]) return Object.defineProperty(fn[kPromisify], kPromisify, { value: fn[kPromisify], configurable: true });
		const out = function (...args) {
			return new Promise((resolve, reject) => Reflect.apply(fn, this, [...args, (err, ...v) => (err ? reject(err) : resolve(v[0]))]));
		};
		Object.setPrototypeOf(out, Object.getPrototypeOf(fn));
		Object.defineProperty(out, kPromisify, { value: out, configurable: true });
		const d = Object.getOwnPropertyDescriptors(fn);
		for (const k of ["prototype", "arguments", "caller"]) delete d[k];
		return Object.defineProperties(out, d);
	};
	promisify.custom = kPromisify;
	const parseArgs = ({ args = [], options = {}, strict = true, allowPositionals = !strict, tokens: wantTokens = false } = {}) => {
		const values = Object.create(null);
		const positionals = [];
		const tokens = [];
		const long = (short) => Object.entries(options).find(([, o]) => o.short === short)?.[0] ?? short;
		const store = (name, value, raw) => {
			const o = options[name];
			if (strict && !o) throw N.error(TypeError, "ERR_PARSE_ARGS_UNKNOWN_OPTION", `Unknown option '${raw}'`);
			if (strict && o.type === "string" && typeof value !== "string") throw N.error(TypeError, "ERR_PARSE_ARGS_INVALID_OPTION_VALUE", `Option '${raw} <value>' argument missing`);
			if (strict && o.type === "boolean" && value !== undefined && typeof value === "string") throw N.error(TypeError, "ERR_PARSE_ARGS_INVALID_OPTION_VALUE", `Option '${raw}' does not take an argument`);
			const v = value ?? true;
			if (o?.multiple) (values[name] ??= []).push(v);
			else values[name] = v;
		};
		const rest = [...args];
		for (let index = 0; rest.length; index++) {
			const arg = rest.shift();
			if (arg === "--") {
				tokens.push({ kind: "option-terminator", index });
				for (const p of rest.splice(0)) {
					index++;
					tokens.push({ kind: "positional", index, value: p });
					positionals.push(p);
				}
				break;
			}
			const m = /^--([^=]+)(?:=([^]*))?$/.exec(arg);
			const put = (name, rawName, value, inlineValue) => {
				if (value === undefined && options[name]?.type === "string" && rest.length && !(rest[0].length > 1 && rest[0].startsWith("-"))) value = rest.shift();
				tokens.push({ kind: "option", name, rawName, index, value, inlineValue });
				store(name, value, rawName);
			};
			if (m) put(m[1], `--${m[1]}`, m[2], m[2] !== undefined);
			else if (/^-[^-]/.test(arg)) {
				for (let i = 1; i < arg.length; i++) {
					const name = long(arg[i]);
					if (options[name]?.type === "string" && i + 1 < arg.length) {
						put(name, `-${arg[i]}`, arg.slice(i + 1).replace(/^=/, ""), true);
						break;
					}
					put(name, `-${arg[i]}`);
				}
			} else {
				if (!allowPositionals) throw N.error(TypeError, "ERR_PARSE_ARGS_UNEXPECTED_POSITIONAL", `Unexpected argument '${arg}'. This command does not take positional arguments`);
				tokens.push({ kind: "positional", index, value: arg });
				positionals.push(arg);
			}
		}
		for (const [name, o] of Object.entries(options)) if (o.default !== undefined && !(name in values)) values[name] = o.default;
		return wantTokens ? { values, positionals, tokens } : { values, positionals };
	};
	const util = {
		inspect,
		format,
		formatWithOptions,
		promisify,
		callbackify(fn) {
			if (typeof fn !== "function") throw N.argType("original", "of type function", fn);
			return function (...args) {
				const cb = args.pop();
				if (typeof cb !== "function") throw N.argType("last argument", "of type function", cb);
				Reflect.apply(fn, this, args).then(
					(v) => N.nextTick(cb, null, v),
					(e) => N.nextTick(cb, e || N.error(Error, "ERR_FALSY_VALUE_REJECTION", "Promise was rejected with falsy value", { reason: e })),
				);
			};
		},
		inherits(ctor, superCtor) {
			if (typeof ctor !== "function") throw N.argType("ctor", "of type function", ctor);
			if (typeof superCtor !== "function") throw N.argType("superCtor", "of type function", superCtor);
			Object.defineProperty(ctor, "super_", { value: superCtor, writable: true, configurable: true });
			Object.setPrototypeOf(ctor.prototype, superCtor.prototype);
		},
		deprecate: (fn) => fn,
		debuglog: () => Object.assign(() => {}, { enabled: false }),
		debug: () => Object.assign(() => {}, { enabled: false }),
		isDeepStrictEqual: (a, b) => deepEqual(a, b, true),
		parseArgs,
		aborted: (signal) => (signal.aborted ? Promise.resolve() : new Promise((resolve) => N.onAbort(signal, () => resolve()))),
		toUSVString: (s) => String(s).replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, "\ufffd"),
		stripVTControlCharacters: (s) => String(s).replace(/[\u001b\u009b][[\]()#;?]*(?:(?:(?:(?:;[-a-zA-Z\d/#&.:=?%@~_]+)*|[a-zA-Z\d]+(?:;[-a-zA-Z\d/#&.:=?%@~_]*)*)?(?:\u0007|\u001b\\|\u009c))|(?:(?:\d{1,4}(?:;\d{0,4})*)?[\dA-PR-TZcf-ntqry=><~]))/g, ""),
		// The log shows no colours, as a stream that is no terminal.
		styleText: (_format, text) => String(text),
		getSystemErrorName: (n) => Object.entries(N.errno).find(([, v]) => v === n)?.[0],
		getSystemErrorMessage: (n) => SAID[util.getSystemErrorName(n)],
		getSystemErrorMap: () => new Map(Object.entries(N.errno).map(([k, n]) => [n, [k, SAID[k] ?? k]])),
		_extend: (target, source) => Object.assign(target, source),
		TextEncoder: g.TextEncoder,
		TextDecoder: g.TextDecoder,
		types,
		// Of Node's older versions, still asked for by packages.
		isArray: Array.isArray,
		isBuffer: (b) => b instanceof Buffer,
		isString: (s) => typeof s === "string",
		isNumber: (n) => typeof n === "number",
		isBoolean: (b) => typeof b === "boolean",
		isUndefined: (v) => v === undefined,
		isNull: (v) => v === null,
		isNullOrUndefined: (v) => v === null || v === undefined,
		isSymbol: (v) => typeof v === "symbol",
		isFunction: (f) => typeof f === "function",
		isObject: (o) => o !== null && typeof o === "object",
		isPrimitive: (v) => v === null || (typeof v !== "object" && typeof v !== "function"),
		isError: (e) => e instanceof Error,
		isDate: types.isDate,
		isRegExp: types.isRegExp,
	};
	N.util = util;

	// ---- assert
	class AssertionError extends Error {
		constructor(o = {}) {
			const { message, actual, expected, operator = "fail" } = o;
			const said = { strictEqual: "Expected values to be strictly equal:", deepStrictEqual: "Expected values to be strictly deep-equal:", deepEqual: "Expected values to be loosely deep-equal:", notStrictEqual: 'Expected "actual" to be strictly unequal to:', notDeepStrictEqual: 'Expected "actual" not to be strictly deep-equal to:' }[operator];
			super(message !== undefined ? `${message}${operator === "strictEqual" || operator === "deepStrictEqual" ? `\n\n${inspect(actual)} !== ${inspect(expected)}\n` : ""}` : said ? `${said}\n\n${inspect(actual)} !== ${inspect(expected)}\n` : `${inspect(actual)} ${operator} ${inspect(expected)}`);
			Object.assign(this, { generatedMessage: message === undefined, code: "ERR_ASSERTION", actual, expected, operator });
		}
		get name() {
			return "AssertionError";
		}
	}
	const need = (ok, message, actual, expected, operator) => {
		if (ok) return;
		if (message instanceof Error) throw message;
		throw new AssertionError({ message, actual, expected, operator });
	};
	const fits = (err, want, message) => {
		if (want === undefined) return;
		if (want instanceof RegExp) return need(want.test(String(err)), message ?? `The input did not match the regular expression ${inspect(want)}. Input:\n\n${inspect(String(err))}\n`, err, want, "throws");
		if (typeof want === "function") {
			if (want.prototype !== undefined && err instanceof want) return;
			if (Error.isPrototypeOf(want)) throw err;
			return need(want.call({}, err) === true, message ?? `The ${want.name ? `"${want.name}" ` : ""}validation function is expected to return "true".`, err, want, "throws");
		}
		for (const k of [...Object.keys(want), ...(want instanceof Error ? ["name", "message"] : [])]) need(want[k] instanceof RegExp && typeof err[k] === "string" ? want[k].test(err[k]) : deepEqual(err[k], want[k], true), message, err, want, "throws");
	};
	const parted = (want, message) => (typeof want === "string" ? [undefined, want] : [want, message]);
	const makeAssert = (strict) => {
		const assert = (v, m) => need(!!v, m ?? "The expression evaluated to a falsy value", v, true, "==");
		return Object.assign(assert, {
			ok: (v, m) => assert(v, m),
			AssertionError,
			fail: (m) => need(false, m ?? "Failed", undefined, undefined, "fail"),
			equal: (a, b, m) => need(strict ? Object.is(a, b) : a == b || (Number.isNaN(a) && Number.isNaN(b)), m, a, b, strict ? "strictEqual" : "=="),
			notEqual: (a, b, m) => need(strict ? !Object.is(a, b) : a != b, m, a, b, strict ? "notStrictEqual" : "!="),
			strictEqual: (a, b, m) => need(Object.is(a, b), m, a, b, "strictEqual"),
			notStrictEqual: (a, b, m) => need(!Object.is(a, b), m, a, b, "notStrictEqual"),
			deepEqual: (a, b, m) => need(deepEqual(a, b, strict), m, a, b, strict ? "deepStrictEqual" : "deepEqual"),
			notDeepEqual: (a, b, m) => need(!deepEqual(a, b, strict), m, a, b, strict ? "notDeepStrictEqual" : "notDeepEqual"),
			deepStrictEqual: (a, b, m) => need(deepEqual(a, b, true), m, a, b, "deepStrictEqual"),
			notDeepStrictEqual: (a, b, m) => need(!deepEqual(a, b, true), m, a, b, "notDeepStrictEqual"),
			throws(fn, want, m) {
				[want, m] = parted(want, m);
				if (typeof fn !== "function") throw N.argType("fn", "of type function", fn);
				let err;
				try {
					fn();
					err = undefined;
				} catch (e) {
					return fits(e, want, m);
				}
				need(false, m ?? "Missing expected exception.", err, want, "throws");
			},
			doesNotThrow(fn, want, m) {
				[want, m] = parted(want, m);
				try {
					fn();
				} catch (e) {
					need(false, `Got unwanted exception${m ? `: ${m}` : "."}\nActual message: "${e?.message}"`, e, want, "doesNotThrow");
				}
			},
			async rejects(p, want, m) {
				[want, m] = parted(want, m);
				try {
					await (typeof p === "function" ? p() : p);
				} catch (e) {
					return fits(e, want, m);
				}
				need(false, m ?? "Missing expected rejection.", undefined, want, "rejects");
			},
			async doesNotReject(p, want, m) {
				[want, m] = parted(want, m);
				try {
					await (typeof p === "function" ? p() : p);
				} catch (e) {
					need(false, `Got unwanted rejection${m ? `: ${m}` : "."}\nActual message: "${e?.message}"`, e, want, "doesNotReject");
				}
			},
			match: (s, re, m) => need(typeof s === "string" && re.test(s), m ?? `The input did not match the regular expression ${inspect(re)}. Input:\n\n${inspect(s)}\n`, s, re, "match"),
			doesNotMatch: (s, re, m) => need(!re.test(s), m ?? `The input was expected to not match the regular expression ${inspect(re)}. Input:\n\n${inspect(s)}\n`, s, re, "doesNotMatch"),
			ifError(e) {
				if (e === null || e === undefined) return;
				throw new AssertionError({ message: `ifError got unwanted exception: ${e?.message ?? inspect(e)}`, actual: e, expected: null, operator: "ifError" });
			},
		});
	};
	N.assert = makeAssert(false);
	N.assert.strict = makeAssert(true);
	N.assert.strict.strict = N.assert.strict;
})();
