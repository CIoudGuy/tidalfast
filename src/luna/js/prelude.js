// Luna compatibility runtime: browser-ish globals for QuickJS.
// Runs once per runtime before any other shim. Rust provides:
//   __op(name, json, plugin) -> json    synchronous host operations
//   __op_async(name, json, id, plugin)  asynchronous host operations, resolved through __luna_resolve
//   __caller() -> plugin name           the plugin whose code is innermost on the live stack
//   __eval(code, filename)              evaluate shim-made code under a module name
//   __utf8_enc(str) -> ArrayBuffer, __utf8_dec(ArrayBuffer, offset, length) -> string
//   __b64_enc(ArrayBuffer, offset, length) -> string, __b64_dec(string) -> ArrayBuffer
//   __fetch_take(token) -> ArrayBuffer   a large fetched body, read once from its file
//   __fetch_drop(token)                  a large fetched body nobody will read: its file goes
//   __fs_bytes(json, plugin, ArrayBuffer?) -> ArrayBuffer | undefined   fs read/write without base64
// The shims keep them (and `__lunaInternal`) in closures; Rust deletes the
// globals before any plugin code runs, so plugins reach the host only
// through the shims, and Rust checks every identity a shim passes against
// the live frames.
"use strict";
(() => {
	const g = globalThis;
	if (!g.__lunaWorker) g.window = g;
	g.self = g;
	g.global = g;
	// QuickJS has no Intl: its Number#toLocaleString is toString. TIDAL's
	// Chromium groups thousands ("1,530", Tidal Tags' "1,530kb/s") and
	// keeps at most three decimals unless the options say otherwise.
	Object.defineProperty(Number.prototype, "toLocaleString", {
		configurable: true,
		writable: true,
		value: function toLocaleString(_locales, options) {
			const n = Number(this);
			if (Number.isNaN(n)) return "NaN";
			if (!Number.isFinite(n)) return n > 0 ? "∞" : "-∞";
			const o = options ?? {};
			const minF = Math.min(20, Math.max(0, Number(o.minimumFractionDigits ?? 0) || 0));
			const maxF = Math.min(20, Math.max(minF, Number(o.maximumFractionDigits ?? Math.max(minF, 3)) || 0));
			const fixed = Math.abs(n).toFixed(maxF);
			let [whole, frac = ""] = fixed.split(".");
			frac = frac.replace(/0+$/, "");
			while (frac.length < minF) frac += "0";
			if (o.useGrouping !== false) whole = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
			return (n < 0 && Number(fixed) !== 0 ? "-" : "") + whole + (frac ? `.${frac}` : "");
		},
	});
	// Nor are its dates' toLocale*String options read: TIDAL's Chromium
	// (en-US) writes `{ hour: "2-digit", minute: "2-digit" }` as "02:29 PM"
	// where QuickJS gave "14:29:07" with seconds (DownloadManager's taskbar
	// clock). The en-US forms of the options plugins use: hour, minute,
	// second, hour12/hourCycle, weekday, day, month, year, timeZone UTC.
	{
		const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
		const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
		const parts = (d, o) => {
			const utc = /^(utc|gmt|etc\/utc)$/i.test(String(o?.timeZone ?? ""));
			return utc
				? { y: d.getUTCFullYear(), mo: d.getUTCMonth(), da: d.getUTCDate(), wd: d.getUTCDay(), h: d.getUTCHours(), mi: d.getUTCMinutes(), s: d.getUTCSeconds() }
				: { y: d.getFullYear(), mo: d.getMonth(), da: d.getDate(), wd: d.getDay(), h: d.getHours(), mi: d.getMinutes(), s: d.getSeconds() };
		};
		const pad = (n) => String(n).padStart(2, "0");
		const num = (n, style) => (style === "2-digit" ? pad(n % 100) : String(n));
		const timeOf = (p, o) => {
			let { hour, minute, second } = o;
			if (hour === undefined && minute === undefined && second === undefined) [hour, minute, second] = ["numeric", "2-digit", "2-digit"];
			const twelve = o.hour12 !== undefined ? !!o.hour12 : !/^h(23|24)$/.test(String(o.hourCycle ?? ""));
			const out = [];
			if (hour !== undefined) {
				const h = twelve ? p.h % 12 || 12 : p.h;
				out.push(twelve ? num(h, hour) : pad(h));
			}
			if (minute !== undefined) out.push(hour !== undefined || second !== undefined ? pad(p.mi) : num(p.mi, minute));
			if (second !== undefined) out.push(out.length ? pad(p.s) : num(p.s, second));
			let text = out.join(":");
			if (hour !== undefined && twelve) text += p.h < 12 ? " AM" : " PM";
			return text;
		};
		const dateOf = (p, o) => {
			let { weekday, day, month, year } = o;
			if (weekday === undefined && day === undefined && month === undefined && year === undefined) [day, month, year] = ["numeric", "numeric", "numeric"];
			const y = year === undefined ? "" : year === "2-digit" ? pad(p.y % 100) : String(p.y);
			let text;
			if (month === "long" || month === "short" || month === "narrow") {
				const name = month === "long" ? MONTHS[p.mo] : month === "short" ? MONTHS[p.mo].slice(0, 3) : MONTHS[p.mo][0];
				text = [name, day === undefined ? "" : ` ${num(p.da, day)}`, y === "" ? "" : day === undefined ? ` ${y}` : `, ${y}`].join("");
			} else {
				text = [month === undefined ? null : num(p.mo + 1, month), day === undefined ? null : num(p.da, day), y === "" ? null : y].filter((v) => v !== null).join("/");
			}
			if (weekday !== undefined) {
				const w = weekday === "long" ? DAYS[p.wd] : weekday === "short" ? DAYS[p.wd].slice(0, 3) : DAYS[p.wd][0];
				text = text ? `${w}, ${text}` : w;
			}
			return text;
		};
		const define = (name, fn) =>
			Object.defineProperty(Date.prototype, name, {
				configurable: true,
				writable: true,
				value: {
					[name](_locales, options) {
						if (Number.isNaN(this.getTime())) return "Invalid Date";
						return fn(parts(this, options), options ?? {});
					},
				}[name],
			});
		const hasTime = (o) => o.hour !== undefined || o.minute !== undefined || o.second !== undefined;
		const hasDate = (o) => o.weekday !== undefined || o.day !== undefined || o.month !== undefined || o.year !== undefined;
		define("toLocaleTimeString", (p, o) => (hasDate(o) ? `${dateOf(p, o)}, ` : "") + timeOf(p, o));
		define("toLocaleDateString", (p, o) => dateOf(p, o) + (hasTime(o) ? `, ${timeOf(p, o)}` : ""));
		define("toLocaleString", (p, o) => {
			if (!hasTime(o) && !hasDate(o)) return `${dateOf(p, o)}, ${timeOf(p, o)}`;
			const parts = [];
			if (hasDate(o)) parts.push(dateOf(p, o));
			if (hasTime(o)) parts.push(timeOf(p, o));
			return parts.join(", ");
		});
		// Lightweight Intl shim for QuickJS (NumberFormat, DateTimeFormat,
		// RelativeTimeFormat, Collator, Segmenter, DisplayNames, PluralRules, ListFormat).
		if (typeof g.Intl === "undefined") {
			const canonicalLocale = (loc) => {
				if (!loc) return "en-US";
				const raw = Array.isArray(loc) ? loc[0] : loc;
				const s = String(raw ?? "en-US").replace(/_/g, "-").trim();
				if (!s) return "en-US";
				const segs = s.split("-");
				return segs
					.map((p, i) => (i === 0 ? p.toLowerCase() : p.length === 2 ? p.toUpperCase() : p.length === 4 ? p[0].toUpperCase() + p.slice(1).toLowerCase() : p))
					.join("-");
			};
			const CURRENCY_SYM = { USD: "$", EUR: "€", GBP: "£", JPY: "¥", CNY: "¥", CAD: "CA$", AUD: "A$", KRW: "₩", INR: "₹", BRL: "R$", CHF: "CHF\u00a0", SEK: "kr\u00a0", NOK: "kr\u00a0", PLN: "zł\u00a0" };
			const UNIT_LABEL = {
				second: ["second", "seconds", "sec", "s"],
				minute: ["minute", "minutes", "min", "m"],
				hour: ["hour", "hours", "hr", "h"],
				day: ["day", "days", "day", "d"],
				week: ["week", "weeks", "wk", "w"],
				month: ["month", "months", "mo", "mo"],
				quarter: ["quarter", "quarters", "qtr", "q"],
				year: ["year", "years", "yr", "y"],
				byte: ["byte", "bytes", "byte", "B"],
				kilobyte: ["kilobyte", "kilobytes", "kB", "kB"],
				megabyte: ["megabyte", "megabytes", "MB", "MB"],
				gigabyte: ["gigabyte", "gigabytes", "GB", "GB"],
				percent: ["percent", "percent", "%", "%"],
			};
			class NumberFormat {
				constructor(locales, options = {}) {
					this._locale = canonicalLocale(locales);
					this._opts = { style: "decimal", useGrouping: true, ...options };
				}
				static supportedLocalesOf(locales) {
					return (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale);
				}
				resolvedOptions() {
					const o = this._opts;
					return {
						locale: this._locale,
						numberingSystem: "latn",
						style: o.style ?? "decimal",
						currency: o.currency,
						unit: o.unit,
						useGrouping: o.useGrouping !== false,
						minimumIntegerDigits: o.minimumIntegerDigits ?? 1,
						minimumFractionDigits: o.minimumFractionDigits ?? (o.style === "currency" ? 2 : 0),
						maximumFractionDigits: o.maximumFractionDigits ?? (o.style === "currency" ? 2 : o.style === "percent" ? 0 : 3),
						notation: o.notation ?? "standard",
						signDisplay: o.signDisplay ?? "auto",
					};
				}
				format(value) {
					let n = Number(value);
					if (Number.isNaN(n)) return "NaN";
					if (!Number.isFinite(n)) return n > 0 ? "∞" : "-∞";
					const o = this._opts;
					if (o.style === "percent") n *= 100;
					let suffix = "";
					if (o.notation === "compact") {
						const abs = Math.abs(n);
						if (abs >= 1e12) { n /= 1e12; suffix = o.compactDisplay === "long" ? " trillion" : "T"; }
						else if (abs >= 1e9) { n /= 1e9; suffix = o.compactDisplay === "long" ? " billion" : "B"; }
						else if (abs >= 1e6) { n /= 1e6; suffix = o.compactDisplay === "long" ? " million" : "M"; }
						else if (abs >= 1e3) { n /= 1e3; suffix = o.compactDisplay === "long" ? " thousand" : "K"; }
					} else if (o.notation === "scientific") {
						return n.toExponential(o.maximumFractionDigits ?? 3).replace("e", "E");
					}
					const defaultMin = o.style === "currency" ? 2 : 0;
					const defaultMax = o.style === "currency" ? 2 : o.style === "percent" ? 0 : o.notation === "compact" ? 1 : 3;
					const minF = Math.min(20, Math.max(0, Number(o.minimumFractionDigits ?? defaultMin) || 0));
					const maxF = Math.min(20, Math.max(minF, Number(o.maximumFractionDigits ?? Math.max(minF, defaultMax)) || 0));
					const fixed = Math.abs(n).toFixed(maxF);
					let [whole, frac = ""] = fixed.split(".");
					frac = frac.replace(/0+$/, "");
					while (frac.length < minF) frac += "0";
					const minInt = Math.max(1, Number(o.minimumIntegerDigits ?? 1) || 1);
					while (whole.length < minInt) whole = `0${whole}`;
					if (o.useGrouping !== false) whole = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
					const isNeg = n < 0 && Number(fixed) !== 0;
					const sign = o.signDisplay === "never" ? "" : isNeg ? "-" : o.signDisplay === "always" || (o.signDisplay === "exceptZero" && Number(fixed) !== 0) ? "+" : "";
					const body = whole + (frac ? `.${frac}` : "") + suffix;
					if (o.style === "percent") return `${sign}${body}%`;
					if (o.style === "currency") {
						const code = String(o.currency ?? "USD").toUpperCase();
						const sym = o.currencyDisplay === "code" ? `${code}\u00a0` : (CURRENCY_SYM[code] ?? `${code}\u00a0`);
						return `${sign}${sym}${body}`;
					}
					if (o.style === "unit" && o.unit) {
						const info = UNIT_LABEL[String(o.unit).toLowerCase()];
						const disp = o.unitDisplay ?? "short";
						const u = info ? (disp === "long" ? (Math.abs(n) === 1 ? info[0] : info[1]) : disp === "narrow" ? info[3] : info[2]) : String(o.unit);
						return disp === "narrow" ? `${sign}${body}${u}` : `${sign}${body} ${u}`;
					}
					return `${sign}${body}`;
				}
				formatToParts(value) {
					const formatted = this.format(value);
					return [{ type: "literal", value: formatted }];
				}
			}
			class DateTimeFormat {
				constructor(locales, options = {}) {
					this._locale = canonicalLocale(locales);
					const o = { ...options };
					if (o.dateStyle) {
						if (o.dateStyle === "full") Object.assign(o, { weekday: "long", year: "numeric", month: "long", day: "numeric" });
						else if (o.dateStyle === "long") Object.assign(o, { year: "numeric", month: "long", day: "numeric" });
						else if (o.dateStyle === "medium") Object.assign(o, { year: "numeric", month: "short", day: "numeric" });
						else if (o.dateStyle === "short") Object.assign(o, { year: "2-digit", month: "numeric", day: "numeric" });
					}
					if (o.timeStyle) {
						if (o.timeStyle === "short") Object.assign(o, { hour: "numeric", minute: "2-digit" });
						else Object.assign(o, { hour: "numeric", minute: "2-digit", second: "2-digit" });
					}
					this._opts = o;
				}
				static supportedLocalesOf(locales) {
					return (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale);
				}
				resolvedOptions() {
					return {
						locale: this._locale,
						calendar: "gregory",
						numberingSystem: "latn",
						timeZone: this._opts.timeZone ?? "UTC",
						...this._opts,
					};
				}
				format(date = Date.now()) {
					const d = date instanceof Date ? date : new Date(date);
					if (Number.isNaN(d.getTime())) throw new RangeError("Invalid time value");
					const p = parts(d, this._opts);
					const o = this._opts;
					if (!hasTime(o) && !hasDate(o)) return dateOf(p, { month: "numeric", day: "numeric", year: "numeric" });
					const out = [];
					if (hasDate(o)) out.push(dateOf(p, o));
					if (hasTime(o)) out.push(timeOf(p, o));
					return out.join(", ");
				}
				formatRange(start, end) {
					return `${this.format(start)} – ${this.format(end)}`;
				}
				formatToParts(date = Date.now()) {
					return [{ type: "literal", value: this.format(date) }];
				}
			}
			class RelativeTimeFormat {
				constructor(locales, options = {}) {
					this._locale = canonicalLocale(locales);
					this._opts = { numeric: options.numeric ?? "always", style: options.style ?? "long" };
				}
				static supportedLocalesOf(locales) {
					return (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale);
				}
				resolvedOptions() {
					return { locale: this._locale, style: this._opts.style, numeric: this._opts.numeric, numberingSystem: "latn" };
				}
				format(value, unit) {
					const v = Number(value);
					const u = String(unit).replace(/s$/, "").toLowerCase();
					if (this._opts.numeric === "auto" && v === 0) {
						if (u === "day") return "today";
						if (u === "second") return "now";
						return `this ${u}`;
					}
					if (this._opts.numeric === "auto" && Math.abs(v) === 1) {
						if (u === "day") return v < 0 ? "yesterday" : "tomorrow";
						return v < 0 ? `last ${u}` : `next ${u}`;
					}
					const info = UNIT_LABEL[u] ?? [u, `${u}s`, u, u[0] ?? u];
					const abs = Math.abs(v);
					const label = this._opts.style === "narrow" ? info[3] : this._opts.style === "short" ? `${info[2]}.` : abs === 1 ? info[0] : info[1];
					const numStr = this._opts.style === "narrow" ? `${abs}${label}` : `${abs} ${label}`;
					return v < 0 ? `${numStr} ago` : `in ${numStr}`;
				}
				formatToParts(value, unit) {
					return [{ type: "literal", value: this.format(value, unit) }];
				}
			}
			class Collator {
				constructor(locales, options = {}) {
					this._locale = canonicalLocale(locales);
					this._opts = { usage: "sort", sensitivity: "variant", ignorePunctuation: false, numeric: false, caseFirst: "false", ...options };
					this.compare = this.compare.bind(this);
				}
				static supportedLocalesOf(locales) {
					return (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale);
				}
				resolvedOptions() {
					return { locale: this._locale, collation: "default", ...this._opts };
				}
				compare(a, b) {
					let sa = String(a ?? "");
					let sb = String(b ?? "");
					const { sensitivity, ignorePunctuation, numeric } = this._opts;
					const norm = (s) => {
						if (ignorePunctuation) s = s.replace(/[\p{P}\p{S}\s]+/gu, "");
						if (sensitivity === "base" || sensitivity === "case") s = s.normalize("NFD").replace(/[\u0300-\u036f]/g, "");
						if (sensitivity === "base" || sensitivity === "accent") s = s.toLowerCase();
						return s;
					};
					sa = norm(sa);
					sb = norm(sb);
					if (numeric) {
						const pa = sa.split(/(\d+)/);
						const pb = sb.split(/(\d+)/);
						const len = Math.max(pa.length, pb.length);
						for (let i = 0; i < len; i++) {
							const xa = pa[i] ?? "";
							const xb = pb[i] ?? "";
							if (xa === xb) continue;
							if (/^\d+$/.test(xa) && /^\d+$/.test(xb)) {
								const diff = Number(xa) - Number(xb);
								if (diff !== 0) return diff < 0 ? -1 : 1;
							}
							return xa < xb ? -1 : 1;
						}
						return 0;
					}
					return sa < sb ? -1 : sa > sb ? 1 : 0;
				}
			}
			class Segmenter {
				constructor(locales, options = {}) {
					this._locale = canonicalLocale(locales);
					this._granularity = options.granularity ?? "grapheme";
				}
				static supportedLocalesOf(locales) {
					return (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale);
				}
				resolvedOptions() {
					return { locale: this._locale, granularity: this._granularity };
				}
				segment(input) {
					const str = String(input ?? "");
					const g = this._granularity;
					const list = [];
					if (g === "word") {
						const re = /[\p{L}\p{N}_]+|[^\p{L}\p{N}_]+/gu;
						for (let m; (m = re.exec(str)); ) {
							list.push({ segment: m[0], index: m.index, input: str, isWordLike: /[\p{L}\p{N}]/u.test(m[0]) });
						}
					} else if (g === "sentence") {
						const re = /[^.!?]+[.!?]*\s*/g;
						for (let m; (m = re.exec(str)); ) {
							list.push({ segment: m[0], index: m.index, input: str });
						}
					} else {
						let idx = 0;
						for (const ch of str) {
							list.push({ segment: ch, index: idx, input: str });
							idx += ch.length;
						}
					}
					return {
						[Symbol.iterator]() {
							return list[Symbol.iterator]();
						},
						containing(i) {
							const pos = Math.trunc(Number(i) || 0);
							if (pos < 0 || pos >= str.length) return undefined;
							return list.find((s) => pos >= s.index && pos < s.index + s.segment.length);
						},
					};
				}
			}
			const DISPLAY_LANG = { en: "English", es: "Spanish", fr: "French", de: "German", it: "Italian", pt: "Portuguese", ja: "Japanese", ko: "Korean", zh: "Chinese", ru: "Russian", pl: "Polish", nl: "Dutch", sv: "Swedish", no: "Norwegian", da: "Danish", fi: "Finnish", tr: "Turkish", ar: "Arabic", hi: "Hindi", uk: "Ukrainian" };
			const DISPLAY_REGION = { US: "United States", GB: "United Kingdom", CA: "Canada", AU: "Australia", NZ: "New Zealand", DE: "Germany", FR: "France", JP: "Japan", KR: "South Korea", CN: "China", BR: "Brazil", ES: "Spain", IT: "Italy", NL: "Netherlands", SE: "Sweden", NO: "Norway", PL: "Poland", MX: "Mexico" };
			class DisplayNames {
				constructor(locales, options) {
					if (!options || !options.type) throw new TypeError("Intl.DisplayNames requires options.type");
					this._locale = canonicalLocale(locales);
					this._opts = { style: "long", fallback: "code", ...options };
				}
				static supportedLocalesOf(locales) {
					return (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale);
				}
				resolvedOptions() {
					return { locale: this._locale, ...this._opts };
				}
				of(code) {
					const s = String(code ?? "").trim();
					if (!s) return this._opts.fallback === "none" ? undefined : s;
					if (this._opts.type === "language") {
						const base = s.split(/[-_]/)[0].toLowerCase();
						if (DISPLAY_LANG[base]) return DISPLAY_LANG[base];
					} else if (this._opts.type === "region") {
						const upper = s.toUpperCase();
						if (DISPLAY_REGION[upper]) return DISPLAY_REGION[upper];
					} else if (this._opts.type === "currency") {
						return s.toUpperCase();
					}
					return this._opts.fallback === "none" ? undefined : s;
				}
			}
			class PluralRules {
				constructor(locales, options = {}) {
					this._locale = canonicalLocale(locales);
					this._opts = { type: options.type ?? "cardinal", ...options };
				}
				static supportedLocalesOf(locales) {
					return (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale);
				}
				resolvedOptions() {
					return { locale: this._locale, type: this._opts.type, pluralCategories: this._opts.type === "ordinal" ? ["one", "two", "few", "other"] : ["one", "other"] };
				}
				select(value) {
					const n = Math.abs(Number(value));
					if (this._opts.type === "ordinal") {
						const m10 = n % 10, m100 = n % 100;
						if (m10 === 1 && m100 !== 11) return "one";
						if (m10 === 2 && m100 !== 12) return "two";
						if (m10 === 3 && m100 !== 13) return "few";
						return "other";
					}
					return n === 1 ? "one" : "other";
				}
			}
			class ListFormat {
				constructor(locales, options = {}) {
					this._locale = canonicalLocale(locales);
					this._opts = { type: options.type ?? "conjunction", style: options.style ?? "long" };
				}
				static supportedLocalesOf(locales) {
					return (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale);
				}
				resolvedOptions() {
					return { locale: this._locale, ...this._opts };
				}
				format(list) {
					const arr = Array.from(list ?? [], String);
					if (arr.length <= 1) return arr[0] ?? "";
					const conj = this._opts.type === "disjunction" ? "or" : this._opts.type === "unit" ? "" : this._opts.style === "short" ? "&" : "and";
					if (arr.length === 2) return conj ? `${arr[0]} ${conj} ${arr[1]}` : `${arr[0]}, ${arr[1]}`;
					const tail = conj ? `, ${conj} ${arr[arr.length - 1]}` : `, ${arr[arr.length - 1]}`;
					return `${arr.slice(0, -1).join(", ")}${tail}`;
				}
				formatToParts(list) {
					return [{ type: "element", value: this.format(list) }];
				}
			}
			g.Intl = {
				NumberFormat,
				DateTimeFormat,
				RelativeTimeFormat,
				Collator,
				Segmenter,
				DisplayNames,
				PluralRules,
				ListFormat,
				getCanonicalLocales: (locales) => (Array.isArray(locales) ? locales : [locales]).filter(Boolean).map(canonicalLocale),
			};
		}
	}
	const native = {
		op: g.__op,
		opAsync: g.__op_async,
		caller: g.__caller,
		eval: g.__eval,
		utf8enc: g.__utf8_enc,
		utf8dec: g.__utf8_dec,
		b64enc: g.__b64_enc,
		b64dec: g.__b64_dec,
		fetchTake: g.__fetch_take,
		fetchDrop: g.__fetch_drop,
		fsBytes: g.__fs_bytes,
		gcMaybe: g.__gc_maybe,
		blobPut: g.__blob_put,
		blobDel: g.__blob_del,
	};
	const stringify = JSON.stringify;
	const parse = JSON.parse;
	const hasOwn = Object.prototype.hasOwnProperty;

	// ---------------------------------------------------------------- ops
	// The plugin an op acts for goes as its own argument (read from the
	// shim's own object, never from the serialised JSON), and Rust checks it.
	const actor = (arg) => (arg !== null && typeof arg === "object" && typeof arg.plugin === "string" ? arg.plugin : null);
	const callOp = (name, arg) => {
		const out = parse(native.op(name, stringify(arg ?? null), actor(arg)));
		if (out && hasOwn.call(out, "err")) throw new Error(out.err);
		return out?.ok;
	};
	// `callOp` with its argument already serialised (the overlay, made into
	// JSON once to compare with the last one sent).
	const callOpJson = (name, json) => {
		const out = parse(native.op(name, json, null));
		if (out && hasOwn.call(out, "err")) throw new Error(out.err);
		return out?.ok;
	};
	const pending = new Map();
	let opSeq = 1;
	const callOpAsync = (name, arg) =>
		new Promise((resolve, reject) => {
			const id = opSeq++;
			pending.set(id, { resolve, reject });
			native.opAsync(name, stringify(arg ?? null), id, actor(arg));
		});
	g.__luna_resolve = (id, ok, json) => {
		const p = pending.get(id);
		if (p === undefined) return;
		pending.delete(id);
		const value = json === undefined || json === "" ? undefined : parse(json);
		if (ok) p.resolve(value);
		else p.reject(new Error(typeof value === "string" ? value : stringify(value)));
	};
	const lunaInternal = (g.__lunaInternal = { callOp, callOpJson, callOpAsync, stringify, blobUrls: new Map(), blobModules: new Map() });
	// Async ops still in flight (a forked process lives while it waits for one).
	lunaInternal.pendingOps = () => pending.size;
	lunaInternal.evalAs = native.eval;
	lunaInternal.b64encRaw = native.b64enc;
	lunaInternal.b64decRaw = native.b64dec;
	// fs reads and writes with the bytes as they are (node.js's fs shim).
	lunaInternal.fsBytes = (arg, data) => native.fsBytes(stringify(arg), actor(arg), data);

	// Which plugin is running the current code. Without a stack: the
	// innermost plugin on the live call stack, which Rust reads from the
	// engine's frames (module "plugin:<name>@<gen>" for plugin code,
	// "native:<name>@<file>" for .native code); no plugin can shape it. With
	// a stack string (an error's): the first plugin frame in it, for logs.
	lunaInternal.pluginFromStack = (stack) => {
		if (stack === undefined || stack === null) return native.caller() ?? undefined;
		for (const line of String(stack).split("\n")) {
			const m = / \((?:plugin|native):([^@\s():]+)@[^()]*\)\s*$/.exec(line);
			if (m) return decodeURIComponent(m[1]);
		}
		return undefined;
	};
	// Active plugin identity: live stack first, falling back to `L.running`
	// across async continuations (timers, rAF, Workers, observers, listeners).
	lunaInternal.currentPlugin = () => lunaInternal.pluginFromStack() ?? lunaInternal.running;

	// ---------------------------------------------------------------- bytes
	const toU8 = (v) => {
		if (v instanceof Uint8Array) return v;
		if (v instanceof ArrayBuffer) return new Uint8Array(v);
		if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
		if (Array.isArray(v)) return Uint8Array.from(v);
		throw new TypeError("Expected bytes");
	};
	lunaInternal.toU8 = toU8;
	lunaInternal.b64enc = (bytes) => {
		const u = toU8(bytes);
		return native.b64enc(u.buffer, u.byteOffset, u.byteLength);
	};
	lunaInternal.b64dec = (s) => new Uint8Array(native.b64dec(s ?? ""));
	lunaInternal.utf8enc = (s) => new Uint8Array(native.utf8enc(String(s)));
	lunaInternal.utf8dec = (bytes) => {
		const u = toU8(bytes);
		return native.utf8dec(u.buffer, u.byteOffset, u.byteLength);
	};

	class TextEncoder {
		get encoding() {
			return "utf-8";
		}
		encode(s = "") {
			return lunaInternal.utf8enc(s);
		}
		encodeInto(s, dest) {
			const b = lunaInternal.utf8enc(s);
			const n = Math.min(b.length, dest.length);
			dest.set(b.subarray(0, n));
			return { read: s.length, written: n };
		}
	}
	class TextDecoder {
		constructor(encoding = "utf-8", options = {}) {
			const e = String(encoding).trim().toLowerCase();
			this.encoding = e === "utf8" || e === "unicode-1-1-utf-8" ? "utf-8" : e;
			this.fatal = !!options?.fatal;
			this.ignoreBOM = !!options?.ignoreBOM;
		}
		decode(bytes) {
			if (bytes === undefined) return "";
			if (this.encoding === "utf-8") {
				let u = toU8(bytes);
				if (!this.ignoreBOM && u.length >= 3 && u[0] === 0xef && u[1] === 0xbb && u[2] === 0xbf) u = u.subarray(3);
				const s = lunaInternal.utf8dec(u);
				// A replacement character the bytes did not spell is a decoding
				// error, which a fatal decoder reports.
				if (this.fatal && s.includes("\ufffd") && lunaInternal.utf8enc(s).length !== u.length) throw new TypeError("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid.");
				return s;
			}
			if (this.encoding === "latin1" || this.encoding === "ascii" || this.encoding === "iso-8859-1") {
				let s = "";
				for (const c of toU8(bytes)) s += String.fromCharCode(c);
				return s;
			}
			return lunaInternal.utf8dec(bytes);
		}
	}
	g.TextEncoder = TextEncoder;
	g.TextDecoder = TextDecoder;
	g.btoa = (s) => {
		s = String(s);
		const u = new Uint8Array(s.length);
		for (let i = 0; i < s.length; i++) {
			const c = s.charCodeAt(i);
			if (c > 255) throw new g.DOMException("Failed to execute 'btoa' on 'Window': The string to be encoded contains characters outside of the Latin1 range.", "InvalidCharacterError");
			u[i] = c;
		}
		return lunaInternal.b64enc(u);
	};
	g.atob = (s) => {
		let t = String(s).replace(/[\t\n\f\r ]+/g, "");
		if (t.length % 4 === 0) t = t.replace(/==?$/, "");
		if (t.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(t)) throw new g.DOMException("Failed to execute 'atob' on 'Window': The string to be decoded is not correctly encoded.", "InvalidCharacterError");
		let out = "";
		for (const c of lunaInternal.b64dec(t + "===".slice((t.length + 3) % 4))) out += String.fromCharCode(c);
		return out;
	};

	// ---------------------------------------------------------------- console
	const fmt = (a, depth = 0) => {
		if (typeof a === "string") return a;
		if (a instanceof Error) return a.stack ? `${a.name}: ${a.message}\n${a.stack}` : `${a.name}: ${a.message}`;
		if (typeof a === "function") return `[Function ${a.name || "anonymous"}]`;
		if (typeof a === "bigint") return `${a}n`;
		if (typeof a === "symbol") return a.toString();
		if (a === undefined) return "undefined";
		if (a === null || typeof a !== "object") return String(a);
		if (depth > 2) return Array.isArray(a) ? "[Array]" : "[Object]";
		try {
			const seen = new WeakSet();
			return JSON.stringify(a, (k, v) => {
				if (typeof v === "bigint") return `${v}n`;
				if (typeof v === "function") return `[Function ${v.name || "anonymous"}]`;
				if (v && typeof v === "object") {
					if (seen.has(v)) return "[Circular]";
					seen.add(v);
				}
				return v;
			});
		} catch {
			return Object.prototype.toString.call(a);
		}
	};
	lunaInternal.format = (...args) => {
		if (typeof args[0] === "string" && /%[sdifjoO%]/.test(args[0])) {
			let i = 1;
			const first = args[0].replace(/%([sdifjoO%])/g, (m, c) => {
				if (c === "%") return "%";
				if (i >= args.length) return m;
				const v = args[i++];
				switch (c) {
					case "s":
						return typeof v === "string" ? v : fmt(v);
					case "d":
					case "i":
						return String(parseInt(v));
					case "f":
						return String(parseFloat(v));
					default:
						return fmt(v);
				}
			});
			return [first, ...args.slice(i).map((a) => fmt(a))].join(" ");
		}
		return args.map((a) => fmt(a)).join(" ");
	};
	const log =
		(level) =>
		(...args) => {
			try {
				callOp("log", { plugin: lunaInternal.pluginFromStack(), level, msg: lunaInternal.format(...args) });
			} catch {}
		};
	const counts = {};
	const timersLabel = {};
	g.console = {
		log: log("info"),
		info: log("info"),
		warn: log("warn"),
		error: log("error"),
		debug: log("debug"),
		trace: log("debug"),
		dir: log("info"),
		table: log("info"),
		group: () => {},
		groupCollapsed: () => {},
		groupEnd: () => {},
		assert: (cond, ...a) => {
			if (!cond) log("error")("Assertion failed", ...a);
		},
		count: (l = "default") => log("info")(`${l}: ${(counts[l] = (counts[l] ?? 0) + 1)}`),
		countReset: (l = "default") => delete counts[l],
		time: (l = "default") => (timersLabel[l] = Date.now()),
		timeEnd: (l = "default") => log("info")(`${l}: ${Date.now() - (timersLabel[l] ?? Date.now())}ms`),
		timeLog: (l = "default") => log("info")(`${l}: ${Date.now() - (timersLabel[l] ?? Date.now())}ms`),
	};

	// ---------------------------------------------------------------- timers
	// All timers live here; Rust calls __luna_tick() and sleeps until the next due time.
	const timers = new Map();
	let timerSeq = 1;
	// The plugin whose timer or animation-frame callback is running: timers it
	// sets belong to it without reading a stack trace (which costs far more
	// than the timer itself for a 60 Hz animation loop).
	lunaInternal.running = undefined;
	// Nested timers are clamped as in browsers: a timer set by a timer task
	// (or by the promise jobs that follow it) more than 5 levels deep waits
	// at least 4 ms, and intervals repeat at most every 4 ms, so a
	// `setTimeout(f, 0)` / `setImmediate` chain cannot spin a core. While the
	// window is not focused the floor is one frame (16 ms).
	const NEST_LEVELS = 5;
	let nestNow = 0;
	let nestGen = 0;
	lunaInternal.focused = true;
	lunaInternal.setTimersFocused = (focused) => {
		lunaInternal.focused = !!focused;
	};
	const clampFloor = () => (lunaInternal.focused ? 4 : 16);
	const addTimer = (cb, ms, args, repeat, internal, shared) => {
		const id = timerSeq++;
		let delay = Math.max(0, Number(ms) || 0);
		const rawEvery = repeat ? Math.max(1, delay) : 0;
		const nesting = internal ? 0 : nestNow + 1;
		if (!internal && (repeat || nesting > NEST_LEVELS)) delay = Math.max(delay, clampFloor());
		const plugin = internal || shared ? undefined : lunaInternal.currentPlugin();
		timers.set(id, { cb, args, due: Date.now() + delay, every: rawEvery, plugin, internal: !!internal, nesting });
		return id;
	};
	// While the window is hidden (minimized, closed to the tray) plugin timers
	// run at most once a second, together, as in a browser's background tab;
	// the runtime's own timers keep their time.
	const HIDDEN_STEP = 1000;
	let hiddenRun = 0;
	lunaInternal.hidden = false;
	const dueOf = (t) => (lunaInternal.hidden && !t.internal ? Math.max(t.due, hiddenRun + HIDDEN_STEP) : t.due);
	lunaInternal.setTimersHidden = (hidden) => {
		lunaInternal.hidden = hidden;
		hiddenRun = Date.now();
	};
	// Runtime bookkeeping timers: never cleared with a plugin's own timers.
	lunaInternal.internalTimeout = (cb, ms) => addTimer(cb, ms, [], false, true);
	lunaInternal.clearInternal = (id) => void timers.delete(id);
	lunaInternal.maybeGc = () => native.gcMaybe?.();
	// A timer of the runtime's shared state (the player element's
	// `timeupdate`), started by whichever plugin's action happened to be on
	// the stack: no plugin owns it, so disabling that plugin does not stop
	// it. It keeps a plugin timer's clamps and the hidden window's pace.
	lunaInternal.sharedInterval = (cb, ms) => addTimer(cb, ms, [], true, false, true);
	const timerId = (t) => (typeof t === "object" && t !== null ? t[Symbol.toPrimitive]?.() ?? t.id : t);
	g.setTimeout = (cb, ms, ...args) => addTimer(cb, ms, args, false);
	g.setInterval = (cb, ms, ...args) => addTimer(cb, ms, args, true);
	g.setImmediate = (cb, ...args) => addTimer(cb, 0, args, false);
	g.clearTimeout = g.clearInterval = g.clearImmediate = (t) => void timers.delete(timerId(t));
	g.requestAnimationFrame = (cb) => addTimer(() => cb(g.performance.now()), 16, [], false);
	g.cancelAnimationFrame = g.clearTimeout;
	g.requestIdleCallback = (cb) => addTimer(() => cb({ didTimeout: false, timeRemaining: () => 10 }), 1, [], false);
	g.cancelIdleCallback = g.clearTimeout;
	lunaInternal.clearTimersOf = (plugin) => {
		for (const [id, t] of timers) if (t.plugin === plugin) timers.delete(id);
	};
	// `TIDALFAST_LUNA_STATS`: what ran, summed per 10 s (see LoopStats in runtime.rs).
	const stats = new Map();
	let statsSince = Date.now();
	const stat = g.__lunaStatsOn
		? (key, t0) => {
				const s = stats.get(key) ?? { n: 0, ms: 0 };
				s.n++;
				s.ms += Date.now() - t0;
				stats.set(key, s);
			}
		: null;
	lunaInternal.stat = stat;
	// The time to the next timer (-1: none).
	const nextDue = () => {
		let next = -1;
		for (const t of timers.values()) {
			const d = Math.max(0, dueOf(t) - Date.now());
			if (next < 0 || d < next) next = d;
		}
		return next;
	};
	// `peek`: only the time to the next timer, nothing run.
	g.__luna_tick = (mode) => {
		if (mode === "peek") {
			nestNow = 0;
			return nextDue();
		}
		const now = Date.now();
		const due = [];
		for (const [id, t] of timers) if (dueOf(t) <= now) due.push([id, t]);
		due.sort((a, b) => a[1].due - b[1].due || a[0] - b[0]);
		if (lunaInternal.hidden && due.some(([, t]) => !t.internal)) hiddenRun = now;
		// The deepest nesting that runs now carries over to the promise jobs
		// that follow this tick (they belong to the same timer task), then resets
		// at the end of that microtask turn.
		let deepest = 0;
		let prevPlugin = Symbol();
		try {
			for (const [id, t] of due) {
				if (!timers.has(id)) continue;
				if (t.every) {
					const step = t.internal ? t.every : Math.max(t.every, clampFloor());
					t.due = now + step;
				} else timers.delete(id);
				if (t.plugin !== prevPlugin) {
					prevPlugin = t.plugin;
					try {
						callOp("watchdog.reset", null);
					} catch {}
				}
				const t0 = stat ? Date.now() : 0;
				lunaInternal.running = t.plugin;
				nestNow = t.nesting ?? 0;
				if (nestNow > deepest) deepest = nestNow;
				try {
					if (typeof t.cb === "function") t.cb(...t.args);
				} catch (err) {
					lunaInternal.reportError(err);
				} finally {
					lunaInternal.running = undefined;
					nestNow = 0;
				}
				if (stat) stat(`timer ${t.plugin ?? "luna"}${t.every ? ` every ${t.every}ms` : ""}`, t0);
			}
		} finally {
			if (deepest > 0) {
				const gen = ++nestGen;
				nestNow = deepest;
				Promise.resolve().then(() => {
					if (nestGen === gen) nestNow = 0;
				});
			} else {
				nestNow = 0;
			}
		}
		if (stat && now - statsSince >= 10000) {
			const parts = [...stats].sort((a, b) => b[1].ms - a[1].ms || b[1].n - a[1].n).map(([k, s]) => `${k}: ${s.n}x ${s.ms}ms`);
			callOp("log", { plugin: null, level: "info", msg: `js stats ${Math.round((now - statsSince) / 1000)}s: ${parts.join("; ")}` });
			stats.clear();
			statsSince = now;
		}
		return nextDue();
	};
	lunaInternal.reportError = (err) => {
		const stack = err?.stack ?? "";
		try {
			callOp("log", { plugin: lunaInternal.pluginFromStack(stack), level: "error", msg: `Uncaught ${fmt(err)}` });
		} catch {}
	};

	// V8 stack API (`Error.captureStackTrace` + `Error.prepareStackTrace`
	// receiving CallSites), which libraries such as depd use while loading.
	// QuickJS's CallSites lack some of V8's methods; fill them in.
	{
		const callSiteDefaults = {
			getFileName: () => undefined,
			getLineNumber: () => null,
			getColumnNumber: () => null,
			getFunctionName: () => null,
			getFunction: () => undefined,
			getThis: () => undefined,
			getTypeName: () => null,
			getMethodName: () => null,
			getEvalOrigin: () => undefined,
			getScriptNameOrSourceURL() {
				return this.getFileName();
			},
			getScriptHash: () => "",
			getEnclosingLineNumber: () => null,
			getEnclosingColumnNumber: () => null,
			getPosition: () => 0,
			getPromiseIndex: () => null,
			isEval: () => false,
			isNative: () => false,
			isToplevel: () => true,
			isConstructor: () => false,
			isAsync: () => false,
			isPromiseAll: () => false,
			toString() {
				return `${this.getFunctionName() ?? "<anonymous>"} (${this.getFileName() ?? "<anonymous>"}:${this.getLineNumber()}:${this.getColumnNumber()})`;
			},
		};
		class CallSite {
			constructor(fn, file, line, col) {
				Object.assign(this, { fn, file, line, col });
			}
			getFileName() {
				return this.file;
			}
			getLineNumber() {
				return this.line;
			}
			getColumnNumber() {
				return this.col;
			}
			getFunctionName() {
				return this.fn;
			}
		}
		for (const [k, v] of Object.entries(callSiteDefaults)) if (!(k in CallSite.prototype)) CallSite.prototype[k] = v;
		const parseSites = (stack) =>
			String(stack ?? "")
				.split("\n")
				.map((l) => /^\s*at (?:(.*?) \()?(.*?)(?::(\d+):(\d+))?\)?$/.exec(l))
				.filter(Boolean)
				.map((m) => new CallSite(m[1] ?? null, m[2], m[3] ? +m[3] : null, m[4] ? +m[4] : null));
		const native = Error.captureStackTrace;
		let patched = false;
		const patchNativeSites = (sites) => {
			if (patched || !Array.isArray(sites) || !sites[0]) return;
			patched = true;
			const proto = Object.getPrototypeOf(sites[0]);
			if (proto && proto !== Object.prototype) for (const [k, v] of Object.entries(callSiteDefaults)) if (typeof proto[k] !== "function") Object.defineProperty(proto, k, { value: v, configurable: true, writable: true });
		};
		Error.stackTraceLimit ??= 10;
		Error.captureStackTrace = function captureStackTrace(obj, fn) {
			if (typeof native === "function") {
				const prep = Error.prepareStackTrace;
				if (typeof prep === "function") {
					// Let the engine build its CallSites, complete them, then hand over.
					let sites;
					Error.prepareStackTrace = (e, s) => ((sites = s), "");
					try {
						native.call(this, obj, fn);
						void obj.stack;
					} finally {
						Error.prepareStackTrace = prep;
					}
					if (Array.isArray(sites)) {
						patchNativeSites(sites);
						const v = prep(obj, sites);
						Object.defineProperty(obj, "stack", { value: v, configurable: true, writable: true });
						return;
					}
				}
				try {
					return native.call(this, obj, fn);
				} catch {}
			}
			const raw = new Error().stack ?? "";
			const prep = Error.prepareStackTrace;
			const value = typeof prep === "function" ? prep(obj, parseSites(raw).slice(1)) : raw.split("\n").slice(1).join("\n");
			Object.defineProperty(obj, "stack", { value, configurable: true, writable: true });
		};
	}

	g.queueMicrotask ??= (cb) => Promise.resolve().then(cb).catch(lunaInternal.reportError);
	Promise.withResolvers ??= function () {
		let resolve, reject;
		const promise = new this((a, b) => ((resolve = a), (reject = b)));
		return { promise, resolve, reject };
	};
	g.structuredClone ??= (v) => {
		const seen = new Map();
		const clone = (x) => {
			if (x === null || typeof x !== "object") return x;
			if (seen.has(x)) return seen.get(x);
			if (x instanceof Date) return new Date(x.getTime());
			if (x instanceof RegExp) return new RegExp(x.source, x.flags);
			if (ArrayBuffer.isView(x)) return x.slice();
			if (x instanceof ArrayBuffer) return x.slice(0);
			if (x instanceof Map) {
				const m = new Map();
				seen.set(x, m);
				for (const [k, val] of x) m.set(clone(k), clone(val));
				return m;
			}
			if (x instanceof Set) {
				const s = new Set();
				seen.set(x, s);
				for (const val of x) s.add(clone(val));
				return s;
			}
			const out = Array.isArray(x) ? [] : {};
			seen.set(x, out);
			for (const k of Object.keys(x)) out[k] = clone(x[k]);
			return out;
		};
		return clone(v);
	};

	// ---------------------------------------------------------------- performance / crypto
	const t0 = Date.now();
	g.performance = { now: () => Date.now() - t0, timeOrigin: t0, mark: () => {}, measure: () => {}, getEntriesByName: () => [] };
	const randomBytes = (n) => lunaInternal.b64dec(callOp("crypto.random", { n }));
	lunaInternal.randomBytes = randomBytes;
	g.crypto = {
		getRandomValues(arr) {
			const u = toU8(arr);
			u.set(randomBytes(u.length));
			return arr;
		},
		randomUUID() {
			const b = randomBytes(16);
			b[6] = (b[6] & 0x0f) | 0x40;
			b[8] = (b[8] & 0x3f) | 0x80;
			const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
			return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
		},
		subtle: {
			async digest(alg, data) {
				const name = (typeof alg === "string" ? alg : alg.name).toLowerCase().replace("-", "");
				return lunaInternal.b64dec(callOp("crypto.hash", { alg: name, data: lunaInternal.b64enc(data) })).buffer;
			},
		},
	};

	// ---------------------------------------------------------------- events
	class Event {
		constructor(type, init = {}) {
			// As Chromium's: the type is required, `isTrusted` is false for
			// an event a script makes (the app's input sets it true), the
			// time is milliseconds since the page started.
			if (arguments.length === 0) throw new TypeError(`Failed to construct '${new.target?.name ?? "Event"}': 1 argument required, but only 0 present.`);
			this.type = String(type);
			this.bubbles = !!init?.bubbles;
			this.cancelable = !!init?.cancelable;
			this.composed = !!init?.composed;
			this.defaultPrevented = false;
			this.eventPhase = 0;
			this.timeStamp = g.performance?.now?.() ?? Date.now();
			this.target = null;
			this.currentTarget = null;
			Object.defineProperty(this, "isTrusted", { value: false, enumerable: true, configurable: true });
		}
		// A passive listener cannot cancel the event.
		preventDefault() {
			if (this.cancelable && !this._inPassive) this.defaultPrevented = true;
		}
		stopPropagation() {}
		stopImmediatePropagation() {
			this._stop = true;
		}
	}
	class CustomEvent extends Event {
		constructor(type, init = {}) {
			super(type, init);
			this.detail = init.detail ?? null;
		}
	}
	class EventTarget {
		#l = new Map();
		addEventListener(type, cb, opts) {
			if (!cb) return;
			const capture = typeof opts === "boolean" ? opts : !!opts?.capture;
			const once = typeof opts === "object" && !!opts?.once;
			const signal = typeof opts === "object" ? opts?.signal : undefined;
			if (signal?.aborted) return;
			let list = this.#l.get(type);
			if (!list) {
				list = [];
				this.#l.set(type, list);
			}
			if (list.some((x) => x.cb === cb && x.capture === capture)) return;
			const entry = { cb, once, capture, signal: null, onAbort: null };
			if (signal && typeof signal.addEventListener === "function") {
				entry.signal = signal;
				entry.onAbort = () => this.removeEventListener(type, cb, capture);
				signal.addEventListener("abort", entry.onAbort, { once: true });
			}
			list.push(entry);
		}
		removeEventListener(type, cb, opts) {
			const list = this.#l.get(type);
			if (!list) return;
			const capture = typeof opts === "boolean" ? opts : !!opts?.capture;
			const next = [];
			for (const x of list) {
				if (x.cb === cb && x.capture === capture) {
					if (x.signal && x.onAbort) x.signal.removeEventListener("abort", x.onAbort);
					continue;
				}
				next.push(x);
			}
			if (next.length) this.#l.set(type, next);
			else this.#l.delete(type);
		}
		dispatchEvent(ev) {
			ev.target ??= this;
			ev.currentTarget = this;
			for (const x of [...(this.#l.get(ev.type) ?? [])]) {
				if (x.once) this.removeEventListener(ev.type, x.cb, x.capture);
				try {
					typeof x.cb === "function" ? x.cb.call(this, ev) : x.cb.handleEvent(ev);
				} catch (err) {
					lunaInternal.reportError(err);
				}
				if (ev._stop) break;
			}
			return !ev.defaultPrevented;
		}
	}
	g.Event = Event;
	g.CustomEvent = CustomEvent;
	g.EventTarget = EventTarget;
	// `code`: the legacy number browsers still give each named exception
	// (a full store is QuotaExceededError, 22, which code checks for).
	const DOM_CODES = { IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5, NoModificationAllowedError: 7, NotFoundError: 8, NotSupportedError: 9, InvalidStateError: 11, SyntaxError: 12, InvalidModificationError: 13, NamespaceError: 14, InvalidAccessError: 15, TypeMismatchError: 17, SecurityError: 18, NetworkError: 19, AbortError: 20, URLMismatchError: 21, QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24, DataCloneError: 25 };
	g.DOMException ??= class DOMException extends Error {
		constructor(message = "", name = "Error") {
			super(message);
			this.name = name;
		}
		get code() {
			return DOM_CODES[this.name] ?? 0;
		}
	};
	class AbortSignal extends EventTarget {
		constructor() {
			super();
			this.aborted = false;
			this.reason = undefined;
			this.onabort = null;
		}
		throwIfAborted() {
			if (this.aborted) throw this.reason;
		}
		static abort(reason) {
			const c = new AbortController();
			c.abort(reason);
			return c.signal;
		}
		static timeout(ms) {
			const c = new AbortController();
			setTimeout(() => c.abort(new DOMException("The operation timed out.", "TimeoutError")), ms);
			return c.signal;
		}
		static any(signals) {
			const c = new AbortController();
			const list = [...signals];
			for (const s of list) {
				if (s?.aborted) {
					c.abort(s.reason);
					return c.signal;
				}
			}
			const bindings = [];
			const cleanup = () => {
				for (const [sig, fn] of bindings) sig.removeEventListener("abort", fn);
				bindings.length = 0;
			};
			for (const s of list) {
				if (!s || typeof s.addEventListener !== "function") continue;
				const onAbort = () => {
					cleanup();
					c.abort(s.reason);
				};
				bindings.push([s, onAbort]);
				s.addEventListener("abort", onAbort, { once: true });
			}
			return c.signal;
		}
	}
	class AbortController {
		constructor() {
			this.signal = new AbortSignal();
		}
		abort(reason) {
			const s = this.signal;
			if (s.aborted) return;
			s.aborted = true;
			s.reason = reason ?? new DOMException("This operation was aborted", "AbortError");
			const ev = new Event("abort");
			s.onabort?.(ev);
			s.dispatchEvent(ev);
		}
	}
	g.AbortController = AbortController;
	g.AbortSignal = AbortSignal;

	// ---------------------------------------------------------------- URL
	class URLSearchParams {
		#p = [];
		constructor(init) {
			if (init === undefined || init === null) return;
			if (typeof init === "string") {
				const s = init.startsWith("?") ? init.slice(1) : init;
				for (const part of s.split("&")) {
					if (part === "") continue;
					const i = part.indexOf("=");
					const dec = (x) => decodeURIComponent(x.replace(/\+/g, " "));
					this.#p.push(i < 0 ? [dec(part), ""] : [dec(part.slice(0, i)), dec(part.slice(i + 1))]);
				}
			} else if (init instanceof URLSearchParams || Array.isArray(init) || typeof init[Symbol.iterator] === "function") {
				for (const [k, v] of init) this.#p.push([String(k), String(v)]);
			} else for (const k of Object.keys(init)) if (init[k] !== undefined) this.#p.push([k, String(init[k])]);
		}
		append(k, v) {
			this.#p.push([String(k), String(v)]);
			this._changed?.();
		}
		delete(k) {
			this.#p = this.#p.filter(([x]) => x !== k);
			this._changed?.();
		}
		get(k) {
			return this.#p.find(([x]) => x === k)?.[1] ?? null;
		}
		getAll(k) {
			return this.#p.filter(([x]) => x === k).map(([, v]) => v);
		}
		has(k) {
			return this.#p.some(([x]) => x === k);
		}
		set(k, v) {
			const i = this.#p.findIndex(([x]) => x === k);
			if (i < 0) this.#p.push([String(k), String(v)]);
			else {
				this.#p[i] = [String(k), String(v)];
				this.#p = this.#p.filter(([x], j) => x !== k || j === i);
			}
			this._changed?.();
		}
		sort() {
			this.#p.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
			this._changed?.();
		}
		forEach(cb, thisArg) {
			for (const [k, v] of this.#p) cb.call(thisArg, v, k, this);
		}
		keys() {
			return this.#p.map(([k]) => k)[Symbol.iterator]();
		}
		values() {
			return this.#p.map(([, v]) => v)[Symbol.iterator]();
		}
		entries() {
			return this.#p.map((x) => [...x])[Symbol.iterator]();
		}
		[Symbol.iterator]() {
			return this.entries();
		}
		get size() {
			return this.#p.length;
		}
		toString() {
			const enc = (s) => encodeURIComponent(s).replace(/%20/g, "+").replace(/[!'()~]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());
			return this.#p.map(([k, v]) => `${enc(k)}=${enc(v)}`).join("&");
		}
	}
	g.URLSearchParams = URLSearchParams;
	class URL {
		#c;
		#sp;
		constructor(href, base) {
			this.#set(callOp("url.parse", { href: String(href), base: base === undefined ? null : String(base) }));
		}
		#set(c) {
			this.#c = c;
			this.#sp = new URLSearchParams(c.search);
			this.#sp._changed = () => {
				const s = this.#sp.toString();
				this.#c = callOp("url.set", { href: this.#c.href, part: "search", value: s });
			};
		}
		#upd(part, value) {
			this.#set(callOp("url.set", { href: this.#c.href, part, value: String(value) }));
		}
		static canParse(h, b) {
			try {
				new URL(h, b);
				return true;
			} catch {
				return false;
			}
		}
		static parse(h, b) {
			try {
				return new URL(h, b);
			} catch {
				return null;
			}
		}
		// Blob URLs remember their blob, so an <img> or Image can load one.
		// A blob of JavaScript can be imported (a module, a Worker's script)
		// as the plugin that made the URL: its bytes are kept as they were
		// then (js/ml.js).
		static createObjectURL(blob) {
			const url = "blob:luna/" + crypto.randomUUID();
			if (blob && typeof blob === "object") {
				const owner = lunaInternal.pluginFromStack() ?? lunaInternal.running ?? null;
				lunaInternal.blobUrls.set(url, blob);
				blobOwners.set(url, owner);
				if (blob._bytes instanceof Uint8Array && /^(text|application)\/(x-)?(java|ecma)script\b/i.test(String(blob.type ?? ""))) {
					const copy = blob._bytes.slice();
					lunaInternal.blobModules.set(url, { owner, bytes: copy });
					native.blobPut?.(url, copy.buffer, copy.byteOffset, copy.byteLength, owner);
				}
			}
			return url;
		}
		static revokeObjectURL(url) {
			const k = String(url);
			blobOwners.delete(k);
			lunaInternal.blobUrls.delete(k);
			lunaInternal.blobModules.delete(k);
			native.blobDel?.(k);
		}
		get href() {
			return this.#c.href;
		}
		set href(v) {
			this.#set(callOp("url.parse", { href: String(v), base: null }));
		}
		get origin() {
			return this.#c.origin;
		}
		get protocol() {
			return this.#c.protocol;
		}
		set protocol(v) {
			this.#upd("protocol", v);
		}
		get username() {
			return this.#c.username;
		}
		set username(v) {
			this.#upd("username", v);
		}
		get password() {
			return this.#c.password;
		}
		set password(v) {
			this.#upd("password", v);
		}
		get host() {
			return this.#c.host;
		}
		set host(v) {
			this.#upd("host", v);
		}
		get hostname() {
			return this.#c.hostname;
		}
		set hostname(v) {
			this.#upd("hostname", v);
		}
		get port() {
			return this.#c.port;
		}
		set port(v) {
			this.#upd("port", v);
		}
		get pathname() {
			return this.#c.pathname;
		}
		set pathname(v) {
			this.#upd("pathname", v);
		}
		get search() {
			return this.#c.search;
		}
		set search(v) {
			this.#upd("search", v);
		}
		get searchParams() {
			return this.#sp;
		}
		get hash() {
			return this.#c.hash;
		}
		set hash(v) {
			this.#upd("hash", v);
		}
		toString() {
			return this.href;
		}
		toJSON() {
			return this.href;
		}
	}
	const blobOwners = new Map();
	lunaInternal.sweepBlobs = (plugin) => {
		for (const [url, owner] of [...blobOwners]) {
			if (owner !== plugin) continue;
			blobOwners.delete(url);
			lunaInternal.blobUrls.delete(url);
			lunaInternal.blobModules.delete(url);
			native.blobDel?.(url);
		}
	};
	g.URL = URL;

	// ---------------------------------------------------------------- Blob / fetch
	class Blob {
		constructor(parts = [], opts = {}) {
			const chunks = parts.map((p) => (typeof p === "string" ? lunaInternal.utf8enc(p) : p instanceof Blob ? p._bytes : toU8(p)));
			const len = chunks.reduce((n, c) => n + c.length, 0);
			this._bytes = new Uint8Array(len);
			let o = 0;
			for (const c of chunks) {
				this._bytes.set(c, o);
				o += c.length;
			}
			const type = String(opts?.type ?? "");
			this.type = /^[\x20-\x7e]*$/.test(type) ? type.toLowerCase() : "";
		}
		get size() {
			return this._bytes.length;
		}
		stream() {
			const bytes = this._bytes.slice();
			return new g.ReadableStream({
				start(c) {
					if (bytes.length) c.enqueue(bytes);
					c.close();
				},
			});
		}
		async text() {
			return lunaInternal.utf8dec(this._bytes);
		}
		async arrayBuffer() {
			return this._bytes.slice().buffer;
		}
		async bytes() {
			return this._bytes.slice();
		}
		slice(a, b, type) {
			return new Blob([this._bytes.slice(a, b)], { type });
		}
	}
	g.Blob = Blob;
	g.File ??= class File extends Blob {
		constructor(parts, name, opts) {
			super(parts, opts);
			this.name = name;
			this.lastModified = Date.now();
		}
	};
	class Headers {
		#h = new Map();
		constructor(init) {
			if (!init) return;
			if (init instanceof Headers || Array.isArray(init)) for (const [k, v] of init) this.append(k, v);
			else for (const k of Object.keys(init)) this.append(k, init[k]);
		}
		#cookies = [];
		static #name(k, what) {
			k = String(k);
			if (!/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(k)) throw new TypeError(`Failed to execute '${what}' on 'Headers': Invalid name`);
			return k.toLowerCase();
		}
		static #value(v) {
			return String(v).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
		}
		append(k, v) {
			k = Headers.#name(k, "append");
			v = Headers.#value(v);
			if (k === "set-cookie") this.#cookies.push(v);
			const old = this.#h.get(k);
			this.#h.set(k, old === undefined ? v : `${old}, ${v}`);
		}
		set(k, v) {
			k = Headers.#name(k, "set");
			v = Headers.#value(v);
			if (k === "set-cookie") this.#cookies = [v];
			this.#h.set(k, v);
		}
		get(k) {
			return this.#h.get(String(k).toLowerCase()) ?? null;
		}
		has(k) {
			return this.#h.has(String(k).toLowerCase());
		}
		delete(k) {
			k = String(k).toLowerCase();
			if (k === "set-cookie") this.#cookies = [];
			this.#h.delete(k);
		}
		// Sorted by name, each Set-Cookie on its own, as the Fetch standard
		// iterates them.
		#list() {
			const out = [];
			for (const k of [...this.#h.keys()].sort()) {
				if (k === "set-cookie") for (const c of this.#cookies) out.push([k, c]);
				else out.push([k, this.#h.get(k)]);
			}
			return out;
		}
		forEach(cb, t) {
			for (const [k, v] of this.#list()) cb.call(t, v, k, this);
		}
		keys() {
			return this.#list().map((e) => e[0])[Symbol.iterator]();
		}
		values() {
			return this.#list().map((e) => e[1])[Symbol.iterator]();
		}
		entries() {
			return this.#list()[Symbol.iterator]();
		}
		getSetCookie() {
			return this.#cookies.slice();
		}
		[Symbol.iterator]() {
			return this.entries();
		}
	}
	g.Headers = Headers;
	const bodyBytes = (body) => {
		if (body === undefined || body === null) return undefined;
		if (typeof body === "string") return lunaInternal.utf8enc(body);
		if (body instanceof URLSearchParams) return lunaInternal.utf8enc(body.toString());
		if (body instanceof Blob) return body._bytes;
		return toU8(body);
	};
	// A large fetched body waits in its file for its reader; when its
	// Response is collected unread, the file goes (Chromium drops an
	// unread body with its response). Only `fetch` makes such a Response
	// (`spooled`, which plugins cannot name). The registry holds an
	// unregister token strongly, so the token is an object of its own.
	const unreadBodies = typeof g.FinalizationRegistry === "function" ? new g.FinalizationRegistry((token) => native.fetchDrop?.(token)) : null;
	const spooled = Symbol("spooled");
	const internalResponse = Symbol("internal");
	const takeBody = Symbol("takeBody");
	const dropBody = Symbol("dropBody");
	class Response {
		#unread;
		constructor(body, init = {}) {
			if (!init?.[internalResponse] && !init?.[spooled]) {
				const st = init?.status ?? 200;
				if (st < 200 || st > 599) throw new RangeError(`Failed to construct 'Response': The status provided (${st}) is outside the range [200, 599].`);
				if ((body !== undefined && body !== null) && [101, 103, 204, 205, 304].includes(st)) throw new TypeError("Failed to construct 'Response': Response with null body status cannot have body");
			}
			this._null = body === undefined || body === null;
			this._bytes = bodyBytes(body) ?? new Uint8Array(0);
			// A large fetched body waits in a file until it is read.
			this._file = init._file;
			if (init[spooled] === true && typeof this._file === "string" && unreadBodies) {
				this.#unread = {};
				unreadBodies.register(this, this._file, this.#unread);
			}
			this.status = init.status ?? 200;
			this.statusText = init.statusText ?? "";
			this.headers = new Headers(init.headers);
			this.url = init.url ?? "";
			this.redirected = !!init?._redirected;
			this.type = init?.[internalResponse] ?? (init?.[spooled] || init?._fetched ? "basic" : "default");
			this.bodyUsed = false;
			if (!this.headers.has("content-type") && typeof body === "string") this.headers.set("content-type", "text/plain;charset=UTF-8");
		}
		get ok() {
			return this.status >= 200 && this.status < 300;
		}
		#use() {
			if (this.bodyUsed || this._stream?.locked) throw new TypeError("Body has already been consumed.");
			this.bodyUsed = true;
			return this.#load();
		}
		#drop() {
			this.bodyUsed = true;
			if (this._file !== undefined) {
				const token = this._file;
				this._file = undefined;
				if (this.#unread) unreadBodies.unregister(this.#unread);
				this.#unread = undefined;
				native.fetchDrop?.(token);
			}
			this._bytes = new Uint8Array(0);
		}
		[takeBody]() {
			if (this.bodyUsed) throw new TypeError("Body has already been consumed.");
			this.bodyUsed = true;
			return this.#load();
		}
		[dropBody]() {
			this.#drop();
		}
		#load() {
			if (this._file !== undefined) {
				const token = this._file;
				this._file = undefined;
				if (this.#unread) unreadBodies.unregister(this.#unread);
				this.#unread = undefined;
				this._bytes = new Uint8Array(native.fetchTake(token));
			}
			return this._bytes;
		}
		async text() {
			return lunaInternal.utf8dec(this.#use());
		}
		async json() {
			return JSON.parse(await this.text());
		}
		async arrayBuffer() {
			const b = this.#use();
			// A whole buffer read from its file is the plugin's alone: no copy.
			return this._fromFile && b.byteOffset === 0 && b.byteLength === b.buffer.byteLength ? b.buffer : b.slice().buffer;
		}
		async bytes() {
			return this.#use().slice();
		}
		async blob() {
			return new Blob([this.#use()], { type: this.headers.get("content-type") ?? "" });
		}
		clone() {
			if (this.bodyUsed || this._stream?.locked) throw new TypeError("Failed to execute 'clone' on 'Response': Response body is already used");
			return new Response(this._null ? null : this.#load().slice(), { status: this.status, statusText: this.statusText, headers: this.headers, url: this.url, [internalResponse]: this.type });
		}
		static json(data, init = {}) {
			const h = new Headers(init.headers);
			if (!h.has("content-type")) h.set("content-type", "application/json");
			return new Response(JSON.stringify(data), { ...init, headers: h });
		}
		static error() {
			return new Response(null, { status: 0, [internalResponse]: "error" });
		}
		static redirect(url, status = 302) {
			if (![301, 302, 303, 307, 308].includes(status)) throw new RangeError("Failed to execute 'redirect' on 'Response': Invalid status code");
			const u = new URL(url, g.location?.href).href;
			return new Response(null, { status, headers: { location: u }, [internalResponse]: "default" });
		}
	}
	g.Response = Response;
	class Request {
		constructor(input, init = {}) {
			if (arguments.length === 0) throw new TypeError("Failed to construct 'Request': 1 argument required, but only 0 present.");
			init ??= {};
			const base = input instanceof Request ? input : {};
			this.url = input instanceof Request ? input.url : new URL(String(input), g.location?.href).href;
			const m = String(init.method ?? base.method ?? "GET");
			this.method = /^(delete|get|head|options|post|put|patch)$/i.test(m) ? m.toUpperCase() : m;
			this.headers = new Headers(init.headers ?? base.headers);
			this._body = init.body ?? base._body;
			if (this._body !== undefined && this._body !== null && (this.method === "GET" || this.method === "HEAD")) throw new TypeError("Failed to construct 'Request': Request with GET/HEAD method cannot have body.");
			if (typeof this._body === "string" && !this.headers.has("content-type")) this.headers.set("content-type", "text/plain;charset=UTF-8");
			this.signal = init.signal ?? base.signal ?? new g.AbortController().signal;
			const pick = (k, d) => init[k] ?? base[k] ?? d;
			Object.assign(this, { mode: pick("mode", "cors"), credentials: pick("credentials", "same-origin"), cache: pick("cache", "default"), redirect: pick("redirect", "follow"), referrer: init.referrer === "" ? "" : (base.referrer ?? "about:client"), referrerPolicy: pick("referrerPolicy", ""), integrity: pick("integrity", ""), keepalive: !!pick("keepalive", false), destination: "", isHistoryNavigation: false, isReloadNavigation: false, duplex: "half" });
			this.bodyUsed = false;
		}
		#take() {
			if (this.bodyUsed) throw new TypeError("Body has already been consumed.");
			this.bodyUsed = true;
			return bodyBytes(this._body) ?? new Uint8Array(0);
		}
		get body() {
			if (this._body === undefined || this._body === null) return null;
			const bytes = bodyBytes(this._body);
			return new ReadableStream({
				start(c) {
					if (bytes.length) c.enqueue(bytes);
					c.close();
				},
			});
		}
		async text() {
			return lunaInternal.utf8dec(this.#take());
		}
		async json() {
			return JSON.parse(await this.text());
		}
		async arrayBuffer() {
			return this.#take().slice().buffer;
		}
		async bytes() {
			return this.#take().slice();
		}
		async blob() {
			return new Blob([this.#take()], { type: this.headers.get("content-type") ?? "" });
		}
		async formData() {
			const type = this.headers.get("content-type") ?? "";
			const text = lunaInternal.utf8dec(this.#take());
			if (!/application\/x-www-form-urlencoded/i.test(type)) throw new TypeError("Failed to execute 'formData' on 'Request': Failed to fetch");
			const f = new g.FormData();
			for (const [k, v] of new URLSearchParams(text)) f.append(k, v);
			return f;
		}
		clone() {
			if (this.bodyUsed) throw new TypeError("Failed to execute 'clone' on 'Request': Request body is already used");
			return new Request(this);
		}
	}
	g.Request = Request;
	// The requests that change the signed-in account: not a read, to TIDAL's
	// API, as the account (`TidalApi.getAuthHeaders()`).
	lunaInternal.isAccountWrite = (method, url, headers) => {
		if (/^(GET|HEAD|OPTIONS)$/.test(method)) return false;
		let u;
		try {
			u = new URL(url);
		} catch {
			return false;
		}
		// v1, and v2's playlist folders (`/v2/my-collection/...`).
		if (u.protocol !== "https:" || !/^(desktop|api|listen)\.tidal\.com$/.test(u.hostname) || !(u.pathname.startsWith("/v1/") || u.pathname.startsWith("/v2/my-collection/"))) return false;
		return Object.entries(headers).some(([k, v]) => k.toLowerCase() === "authorization" && v === "Bearer tidalfast-account");
	};
	// A call to TIDAL's official API as the signed-in account: the app makes
	// it with its own session, once the user allowed that plugin (permits.rs).
	lunaInternal.isOpenApiCall = (url, headers) => {
		let u;
		try {
			u = new URL(url);
		} catch {
			return false;
		}
		// Home's feed and home page view-all sections are on TIDAL's own API, behind the same permission.
		const homeFeed =
			u.protocol === "https:" &&
			/^(desktop|api|listen)\.tidal\.com$/.test(u.hostname) &&
			(/^\/v2\/home\/feed\/[^/]+$/.test(u.pathname) ||
				(/^\/v2\/home\/pages\/[^/]+\/view-all$/.test(u.pathname) && !/(?:\.\.|%2e|%2f|%5c|;)/i.test(u.pathname)));
		if (!homeFeed && (u.protocol !== "https:" || u.host !== "openapi.tidal.com" || !u.pathname.startsWith("/v2/"))) return false;
		return Object.entries(headers).some(([k, v]) => k.toLowerCase() === "authorization" && v === "Bearer tidalfast-account");
	};
	// `owner`: the plugin a library call fetches for, taken as that call
	// began (`TidalApi.fetch` awaits the account's headers first, and after
	// an await only the library's own code is on the stack).
	const fetchFor = async (owner, input, init = {}) => {
		const req = new Request(input, init);
		const url = new URL(req.url).href;
		const signal = req.signal;
		if (signal?.aborted) throw signal.reason;
		const headers = {};
		for (const [k, v] of req.headers) headers[k] = v;
		// L.resolveLocalStream asking a plugin's proxy what it fetches.
		if (lunaInternal.captureFetch) {
			lunaInternal.captureFetch.push({ url, method: req.method });
			throw Object.assign(new Error("The operation was aborted."), { name: "AbortError" });
		}
		// Local playback probes must never fall through to the real network or
		// TIDAL API unintercepted: abort immediately if native fetch is reached.
		if (
			lunaInternal.localPlaybackProbes?.has(url) ||
			Object.entries(headers).some(([k, v]) => k.toLowerCase() === "x-tidal-streamingsessionid" && v === "tidalfast-local")
		) {
			throw Object.assign(new Error("Unintercepted local playback probe aborted"), { name: "AbortError" });
		}
		// If a plugin's `fetch` or `L.fetchAs` call was routed through another
		// plugin's `window.fetch` wrapper that forwarded the same `(url, method)`
		// (synchronously or after `await`s), consume the single-use handoff and
		// unwind the wrapper's stack frame so the runtime attributes prompts and
		// requests to the original caller instead of the wrapper.
		const delegatedOwner = owner === undefined ? takeFetchHandoff(url, req.method, isAccountAuthValue(headers)) : null;
		const plugin = delegatedOwner ?? lunaInternal.pluginFromStack() ?? owner ?? lunaInternal.running ?? null;
		// Unwind any passive `window.fetch` wrapper frame before permission
		// checks run so `who.acting()` attributes the prompt to `plugin`.
		if (delegatedOwner) await Promise.resolve();
		// A write to the signed-in account (playlist-tools removing
		// duplicates) goes ahead only after the user said yes to that plugin;
		// the runtime checks the answer again before the host carries it out.
		if (lunaInternal.isAccountWrite(req.method, url, headers) && !(await lunaInternal.allowAccountWrite(plugin, req.method, url))) {
			throw new TypeError("fetch failed: you did not allow this plugin to change your TIDAL account");
		}
		if (lunaInternal.isOpenApiCall(url, headers) && !(await lunaInternal.allowOpenApi(plugin))) {
			throw new TypeError("fetch failed: you did not allow this plugin to use TIDAL's official API as your account");
		}
		const body = bodyBytes(req._body);
		if (body !== undefined && !req.headers.has("content-type") && typeof req._body === "string") headers["content-type"] = "text/plain;charset=UTF-8";
		if (req._body instanceof URLSearchParams && !req.headers.has("content-type")) headers["content-type"] = "application/x-www-form-urlencoded;charset=UTF-8";
		const work = callOpAsync("fetch", {
			plugin,
			url,
			method: req.method,
			headers,
			body: body === undefined ? null : lunaInternal.b64enc(body),
			redirect: init.redirect ?? "follow",
		});
		// Aborted before it arrived: nobody gets its body.
		if (signal) work.then((res) => signal.aborted && typeof res.file === "string" && native.fetchDrop?.(res.file), () => {});
		const res = await (signal
			? Promise.race([work, new Promise((_, rej) => signal.addEventListener("abort", () => rej(signal.reason)))])
			: work);
		if (typeof res.file === "string") {
			const r = new Response(null, { status: res.status, statusText: res.statusText, headers: res.headers, url: res.url, _file: res.file, [spooled]: true });
			r._null = false;
			r._fromFile = true;
			return r;
		}
		return new Response(lunaInternal.b64dec(res.body), { status: res.status, statusText: res.statusText, headers: res.headers, url: res.url, [internalResponse]: "basic" });
	};
	let fetchHook = null;
	const FETCH_HANDOFF_TTL_MS = 10000;
	const fetchHandoffs = new Map();
	const fetchTrampolines = new WeakSet();
	const fetchWrapperPlugins = new Set();
	let activeFetchOwner = null;
	const isAccountAuthValue = (headersLike) => {
		if (!headersLike) return false;
		if (headersLike instanceof Headers) return headersLike.get("authorization") === "Bearer tidalfast-account";
		if (Array.isArray(headersLike)) return headersLike.some(([k, v]) => String(k).toLowerCase() === "authorization" && String(v) === "Bearer tidalfast-account");
		if (typeof headersLike === "object") return Object.entries(headersLike).some(([k, v]) => k.toLowerCase() === "authorization" && String(v) === "Bearer tidalfast-account");
		return false;
	};
	const extractFetchMeta = (input, init) => {
		try {
			const isReq = input instanceof Request;
			const rawUrl = isReq ? input.url : String(input);
			const url = new URL(rawUrl, g.location?.href).href;
			const m = String(init?.method ?? (isReq ? input.method : "GET"));
			const method = /^(delete|get|head|options|post|put|patch)$/i.test(m) ? m.toUpperCase() : m;
			const hdrs = init?.headers !== undefined ? init.headers : isReq ? input.headers : undefined;
			return { key: `${method}\u0000${url}`, accountAuth: isAccountAuthValue(hdrs) };
		} catch {
			return null;
		}
	};
	const pruneFetchHandoffs = (now) => {
		for (const [k, list] of fetchHandoffs) {
			let write = 0;
			for (let i = 0; i < list.length; i++) {
				const t = list[i];
				if (!t.consumed && t.expiresAt > now) list[write++] = t;
			}
			if (write === 0) fetchHandoffs.delete(k);
			else list.length = write;
		}
	};
	const peekFetchHandoff = (key) => {
		const now = Date.now();
		const list = fetchHandoffs.get(key);
		if (!list) return undefined;
		for (let i = 0; i < list.length; i++) {
			const t = list[i];
			if (!t.consumed && t.expiresAt > now) return t;
		}
		return undefined;
	};
	const pushFetchHandoff = (owner, meta) => {
		if (!owner || !meta) return null;
		const now = Date.now();
		if (fetchHandoffs.size > 64) pruneFetchHandoffs(now);
		const ticket = { key: meta.key, owner, accountAuth: meta.accountAuth, expiresAt: now + FETCH_HANDOFF_TTL_MS, consumed: false };
		let list = fetchHandoffs.get(meta.key);
		if (!list) fetchHandoffs.set(meta.key, (list = []));
		list.push(ticket);
		return ticket;
	};
	const expireFetchHandoff = (ticket) => {
		if (!ticket || ticket.consumed) return;
		ticket.consumed = true;
		const list = fetchHandoffs.get(ticket.key);
		if (!list) return;
		const idx = list.indexOf(ticket);
		if (idx >= 0) list.splice(idx, 1);
		if (list.length === 0) fetchHandoffs.delete(ticket.key);
	};
	const takeFetchHandoff = (url, method, reqHasAccountAuth) => {
		const key = `${method}\u0000${url}`;
		const list = fetchHandoffs.get(key);
		if (!list || list.length === 0) return null;
		const now = Date.now();
		for (let i = 0; i < list.length; i++) {
			const t = list[i];
			if (t.consumed || t.expiresAt <= now) {
				list.splice(i--, 1);
				continue;
			}
			// Never allow a wrapper to escalate an unauthenticated request into
			// an account-authenticated request under the original caller's name.
			if (!t.accountAuth && reqHasAccountAuth) continue;
			t.consumed = true;
			list.splice(i, 1);
			if (list.length === 0) fetchHandoffs.delete(key);
			return t.owner;
		}
		if (list.length === 0) fetchHandoffs.delete(key);
		return null;
	};
	const baseFetch = (owner, input, init) => (fetchHook ? fetchHook(owner, input, init, (i, o) => fetchFor(owner, i, o)) : fetchFor(owner, input, init));
	const shimFetch = (input, ...rest) => baseFetch(undefined, input, rest[0]);
	const makeFetchTrampoline = (fn) => {
		const trampoline = function (input, ...rest) {
			const init = rest[0];
			const caller = activeFetchOwner ?? lunaInternal.pluginFromStack() ?? lunaInternal.running ?? null;
			const meta = caller ? extractFetchMeta(input, init) : null;
			const forwarding = !!(caller && meta && fetchWrapperPlugins.has(caller) && peekFetchHandoff(meta.key));
			const ticket = caller && meta && !forwarding ? pushFetchHandoff(caller, meta) : null;
			const prevOwner = activeFetchOwner;
			activeFetchOwner = null;
			let res;
			try {
				res = Reflect.apply(fn, this, [input, ...rest]);
			} catch (err) {
				expireFetchHandoff(ticket);
				throw err;
			} finally {
				activeFetchOwner = prevOwner;
			}
			if (ticket) {
				if (res && typeof res.then === "function") {
					const done = () => expireFetchHandoff(ticket);
					res.then(done, done);
				} else {
					expireFetchHandoff(ticket);
				}
			}
			return res;
		};
		fetchTrampolines.add(trampoline);
		return trampoline;
	};
	let currentFetch = shimFetch;
	Object.defineProperty(g, "fetch", {
		configurable: true,
		enumerable: true,
		get() {
			return currentFetch;
		},
		set(fn) {
			if (fn === shimFetch || typeof fn !== "function" || fetchTrampolines.has(fn)) {
				currentFetch = fn;
				return;
			}
			const installer = lunaInternal.pluginFromStack() ?? lunaInternal.running ?? null;
			if (installer) fetchWrapperPlugins.add(installer);
			currentFetch = makeFetchTrampoline(fn);
		},
	});
	lunaInternal.nativeFetch = shimFetch;
	lunaInternal.nativeFetchFor = (owner, input, init) => fetchFor(owner, input, init);
	lunaInternal.setFetchHook = (fn) => {
		fetchHook = fn;
	};
	// The library's fetch for `owner`, through a `fetch` a plugin put in
	// place of the global one if there is one (as TidaLuna's library calls
	// the global), while preserving `owner` across sync and async wrappers.
	lunaInternal.fetchAs = (owner, input, init) => {
		if (currentFetch === shimFetch) return baseFetch(owner, input, init);
		if (!owner) return currentFetch(input, init);
		const prevOwner = activeFetchOwner;
		activeFetchOwner = owner;
		const needsDirectTicket = !fetchTrampolines.has(currentFetch);
		const ticket = needsDirectTicket ? pushFetchHandoff(owner, extractFetchMeta(input, init)) : null;
		let res;
		try {
			res = currentFetch(input, init);
		} catch (err) {
			expireFetchHandoff(ticket);
			throw err;
		} finally {
			activeFetchOwner = prevOwner;
		}
		if (ticket) {
			if (res && typeof res.then === "function") {
				const done = () => expireFetchHandoff(ticket);
				res.then(done, done);
			} else {
				expireFetchHandoff(ticket);
			}
		}
		return res;
	};

	// ---------------------------------------------------------------- web streams (minimal)
	// Enough for libraries that build on them at load time (undici); not a
	// full implementation.
	class ReadableStream {
		constructor(source = {}, strategy) {
			this._queue = [];
			this._closed = false;
			this._errored = false;
			this._error = undefined;
			this._waiters = [];
			this.locked = false;
			this._source = source;
			const controller = {
				enqueue: (c) => {
					if (this._closed || this._errored) return;
					const w = this._waiters.shift();
					w ? w.resolve({ value: c, done: false }) : this._queue.push(c);
				},
				close: () => {
					if (this._closed || this._errored) return;
					this._closed = true;
					for (const w of this._waiters.splice(0)) w.resolve({ value: undefined, done: true });
				},
				error: (e) => {
					if (this._closed || this._errored) return;
					this._errored = true;
					this._error = e;
					this._queue.length = 0;
					for (const w of this._waiters.splice(0)) w.reject(e);
				},
				desiredSize: 1,
			};
			try {
				const started = source.start?.(controller);
				if (started && typeof started.then === "function") started.catch((e) => controller.error(e));
			} catch (e) {
				controller.error(e);
			}
			this._pull = () => source.pull?.(controller);
		}
		getReader() {
			if (this.locked) throw new TypeError("ReadableStream is locked");
			this.locked = true;
			const self = this;
			return {
				read: async () => {
					if (self._errored) throw self._error;
					if (self._queue.length) return { value: self._queue.shift(), done: false };
					if (self._closed) return { value: undefined, done: true };
					await self._pull();
					if (self._errored) throw self._error;
					if (self._queue.length) return { value: self._queue.shift(), done: false };
					if (self._closed) return { value: undefined, done: true };
					return new Promise((resolve, reject) => self._waiters.push({ resolve, reject }));
				},
				releaseLock: () => (self.locked = false),
				cancel: async (reason) => self.cancel(reason),
				closed: Promise.resolve(),
			};
		}
		async cancel(reason) {
			if (this._closed || this._errored) return;
			this._closed = true;
			this._queue.length = 0;
			for (const w of this._waiters.splice(0)) w.resolve({ value: undefined, done: true });
			await this._source?.cancel?.(reason);
		}
		tee() {
			const reader = this.getReader();
			let reading = false;
			let closedOrErrored = false;
			let canceled1 = false;
			let canceled2 = false;
			let reason1;
			let reason2;
			let c1;
			let c2;
			const pull = async () => {
				if (reading || closedOrErrored) return;
				reading = true;
				try {
					const { value, done } = await reader.read();
					reading = false;
					if (done) {
						closedOrErrored = true;
						if (!canceled1) c1.close();
						if (!canceled2) c2.close();
						return;
					}
					if (!canceled1) c1.enqueue(value);
					if (!canceled2) c2.enqueue(value);
				} catch (err) {
					reading = false;
					closedOrErrored = true;
					if (!canceled1) c1.error(err);
					if (!canceled2) c2.error(err);
				}
			};
			const b1 = new ReadableStream({
				start(c) {
					c1 = c;
				},
				pull,
				cancel(reason) {
					canceled1 = true;
					reason1 = reason;
					if (canceled2) return reader.cancel([reason1, reason2]);
				},
			});
			const b2 = new ReadableStream({
				start(c) {
					c2 = c;
				},
				pull,
				cancel(reason) {
					canceled2 = true;
					reason2 = reason;
					if (canceled1) return reader.cancel([reason1, reason2]);
				},
			});
			return [b1, b2];
		}
		async *[Symbol.asyncIterator]() {
			const r = this.getReader();
			while (true) {
				const { value, done } = await r.read();
				if (done) return;
				yield value;
			}
		}
		static from(it) {
			return new ReadableStream({
				async start(c) {
					for await (const x of it) c.enqueue(x);
					c.close();
				},
			});
		}
	}
	class WritableStream {
		constructor(sink = {}) {
			this._sink = sink;
			this.locked = false;
		}
		getWriter() {
			return { write: async (c) => this._sink.write?.(c), close: async () => this._sink.close?.(), abort: async (e) => this._sink.abort?.(e), releaseLock() {}, ready: Promise.resolve(), closed: Promise.resolve() };
		}
	}
	class TransformStream {
		constructor() {
			this.readable = new ReadableStream();
			this.writable = new WritableStream();
		}
	}
	// Response bodies are fully buffered (or spooled on disk until read);
	// `body` lazily pulls them as one chunk so reading a spooled body takes
	// its bytes and marks `bodyUsed`, while merely inspecting `res.body` does
	// not prematurely consume the response.
	Object.defineProperty(Response.prototype, "body", {
		get() {
			if (this._null || this.status === 204 || this.status === 304) return null;
			if (!this._stream) {
				const self = this;
				let pulled = false;
				this._stream = new ReadableStream({
					pull(c) {
						if (pulled) {
							c.close();
							return;
						}
						pulled = true;
						if (self.bodyUsed) {
							c.close();
							return;
						}
						try {
							const bytes = self[takeBody]();
							if (bytes.length) c.enqueue(bytes);
							c.close();
						} catch (e) {
							c.error(e);
						}
					},
					cancel() {
						if (!pulled && !self.bodyUsed) self[dropBody]();
					},
				});
			}
			return this._stream;
		},
		configurable: true,
	});
	g.ReadableStream ??= ReadableStream;
	g.WritableStream ??= WritableStream;
	g.TransformStream ??= TransformStream;
	g.ReadableStreamDefaultReader ??= class ReadableStreamDefaultReader {};
	g.ByteLengthQueuingStrategy ??= class ByteLengthQueuingStrategy {};
	g.CountQueuingStrategy ??= class CountQueuingStrategy {};
	// An entry's value is a string or a File (a Blob becomes a File named
	// "blob"), as the standard's form data has them.
	const formValue = (v, name) => {
		if (v instanceof Blob) return v instanceof g.File && name === undefined ? v : new g.File([v], name ?? (v instanceof g.File ? v.name : "blob"), { type: v.type });
		return String(v);
	};
	g.FormData ??= class FormData {
		constructor(form, submitter) {
			this._e = [];
			if (form === undefined || form === null) return;
			if (form.localName !== "form") throw new TypeError("Failed to construct 'FormData': parameter 1 is not of type 'HTMLFormElement'.");
			for (const el of form.elements ?? form.querySelectorAll("input, select, textarea, button")) {
				const name = el.getAttribute?.("name");
				if (!name || el.disabled || el.closest?.("datalist")) continue;
				const type = el.localName === "input" ? el.type : el.localName;
				if (["button", "reset", "image"].includes(type) || ((type === "submit" || el.localName === "button") && el !== submitter)) continue;
				if ((type === "checkbox" || type === "radio") && !el.checked) continue;
				if (el.localName === "select") {
					for (const o of el.querySelectorAll("option")) if (o.selected && !o.disabled) this.append(name, o.value);
					continue;
				}
				if (type === "file") {
					const files = el.files ?? [];
					if (!files.length) this.append(name, new g.File([], "", { type: "application/octet-stream" }));
					for (const f of files) this.append(name, f);
					continue;
				}
				this.append(name, el.value);
			}
		}
		append(k, v, filename) {
			this._e.push([String(k), formValue(v, filename)]);
		}
		set(k, v, filename) {
			k = String(k);
			const i = this._e.findIndex((e) => e[0] === k);
			const entry = [k, formValue(v, filename)];
			if (i < 0) this._e.push(entry);
			else this._e = this._e.filter((e, j) => j === i || e[0] !== k).map((e, j) => (j === i ? entry : e));
		}
		get(k) {
			return this._e.find((e) => e[0] === String(k))?.[1] ?? null;
		}
		getAll(k) {
			return this._e.filter((e) => e[0] === String(k)).map((e) => e[1]);
		}
		has(k) {
			return this._e.some((e) => e[0] === String(k));
		}
		delete(k) {
			this._e = this._e.filter((e) => e[0] !== String(k));
		}
		forEach(cb, t) {
			for (const [k, v] of this._e.slice()) cb.call(t, v, k, this);
		}
		keys() {
			return this._e.map((e) => e[0])[Symbol.iterator]();
		}
		values() {
			return this._e.map((e) => e[1])[Symbol.iterator]();
		}
		entries() {
			return this._e.slice()[Symbol.iterator]();
		}
		[Symbol.iterator]() {
			return this.entries();
		}
	};
	class MessagePort extends EventTarget {
		constructor() {
			super();
			this._peer = null;
			this._queue = [];
			this._started = false;
			this._closed = false;
			this._scheduled = false;
			this._onmessage = null;
			this._onmessageerror = null;
		}
		get onmessage() {
			return this._onmessage;
		}
		set onmessage(fn) {
			this._onmessage = typeof fn === "function" ? fn : null;
			if (this._onmessage) this.start();
		}
		get onmessageerror() {
			return this._onmessageerror;
		}
		set onmessageerror(fn) {
			this._onmessageerror = typeof fn === "function" ? fn : null;
		}
		start() {
			if (this._closed || this._started) return;
			this._started = true;
			this._scheduleFlush();
		}
		close() {
			if (this._closed) return;
			this._closed = true;
			this._queue.length = 0;
			const peer = this._peer;
			this._peer = null;
			if (peer && peer._peer === this) peer._peer = null;
		}
		postMessage(data, transfer) {
			const peer = this._peer;
			if (this._closed || !peer || peer._closed) return;
			const ports = Array.isArray(transfer) ? transfer.filter((x) => x instanceof MessagePort) : [];
			let cloned = data;
			try {
				cloned = g.structuredClone(data);
			} catch {}
			peer._queue.push({ data: cloned, ports });
			if (peer._started) peer._scheduleFlush();
		}
		_scheduleFlush() {
			if (this._scheduled || !this._started || this._closed || this._queue.length === 0) return;
			this._scheduled = true;
			g.setTimeout(() => {
				this._scheduled = false;
				while (this._started && !this._closed && this._queue.length > 0) {
					const item = this._queue.shift();
					const ev = Object.assign(new Event("message"), {
						data: item.data,
						ports: item.ports,
						origin: "",
						lastEventId: "",
						source: null,
					});
					try {
						this._onmessage?.call(this, ev);
					} catch (err) {
						lunaInternal.reportError(err);
					}
					this.dispatchEvent(ev);
				}
			}, 0);
		}
	}
	g.MessagePort ??= MessagePort;
	g.MessageChannel ??= class MessageChannel {
		constructor() {
			this.port1 = new MessagePort();
			this.port2 = new MessagePort();
			this.port1._peer = this.port2;
			this.port2._peer = this.port1;
		}
	};
	// ---------------------------------------------------------------- DOMMatrix
	// 4x4 matrices in CSS's column order (m11, m12, m13, m14, m21, ...), built
	// from arrays or CSS transform lists, as `getComputedStyle(el).transform`
	// gives them (3d-cover reads TIDAL's cover tilt this way).
	const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
	const mul4 = (a, b) => {
		const out = new Array(16);
		for (let c = 0; c < 4; c++)
			for (let r = 0; r < 4; r++) {
				let s = 0;
				for (let k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k];
				out[c * 4 + r] = s;
			}
		return out;
	};
	const ANGLE = { deg: Math.PI / 180, rad: 1, grad: Math.PI / 200, turn: 2 * Math.PI };
	// One CSS transform list as a matrix and whether it is 2-D; `box` sizes
	// percentages (none: a percentage is a syntax error, as for DOMMatrix).
	const parseTransform = (text, box) => {
		const s = String(text ?? "").trim();
		if (s === "" || s === "none") return { m: IDENTITY.slice(), is2D: true };
		let m = IDENTITY.slice();
		let is2D = true;
		const re = /([a-zA-Z0-9]+)\(([^)]*)\)/gy;
		let at = 0;
		const bad = () => {
			throw new DOMException(`Failed to parse '${s}' as a transform list`, "SyntaxError");
		};
		while (at < s.length) {
			while (s[at] === " " || s[at] === "\t" || s[at] === "\n") at++;
			if (at >= s.length) break;
			re.lastIndex = at;
			const hit = re.exec(s);
			if (!hit) bad();
			at = re.lastIndex;
			const fn = hit[1].toLowerCase();
			const args = hit[2].split(",").map((a) => a.trim()).filter((a) => a !== "");
			const len = (a, axis) => {
				const v = /^(-?[\d.]+(?:e[+-]?\d+)?)(px|%)?$/i.exec(a);
				if (!v) bad();
				if (v[2] === "%") return box ? (parseFloat(v[1]) / 100) * (axis === 1 ? box[1] : box[0]) : bad();
				if (!v[2] && parseFloat(v[1]) !== 0 && fn !== "matrix" && fn !== "matrix3d") bad();
				return parseFloat(v[1]);
			};
			const num = (a) => {
				const v = Number(a);
				if (!Number.isFinite(v)) bad();
				return v;
			};
			const ang = (a) => {
				const v = /^(-?[\d.]+(?:e[+-]?\d+)?)(deg|rad|grad|turn)?$/i.exec(a);
				if (!v || (!v[2] && parseFloat(v[1]) !== 0)) bad();
				return parseFloat(v[1]) * ANGLE[(v[2] ?? "rad").toLowerCase()];
			};
			const f = IDENTITY.slice();
			const rot = (x, y, z, a) => {
				const n = Math.hypot(x, y, z) || 1;
				[x, y, z] = [x / n, y / n, z / n];
				const c = Math.cos(a);
				const sn = Math.sin(a);
				const t = 1 - c;
				f.splice(0, 16, t * x * x + c, t * x * y + sn * z, t * x * z - sn * y, 0, t * x * y - sn * z, t * y * y + c, t * y * z + sn * x, 0, t * x * z + sn * y, t * y * z - sn * x, t * z * z + c, 0, 0, 0, 0, 1);
			};
			switch (fn) {
				case "matrix":
					if (args.length !== 6) bad();
					[f[0], f[1], f[4], f[5], f[12], f[13]] = args.map(num);
					break;
				case "matrix3d":
					if (args.length !== 16) bad();
					f.splice(0, 16, ...args.map(num));
					is2D = false;
					break;
				case "translate":
					f[12] = len(args[0] ?? "0", 0);
					f[13] = len(args[1] ?? "0", 1);
					break;
				case "translatex":
					f[12] = len(args[0], 0);
					break;
				case "translatey":
					f[13] = len(args[0], 1);
					break;
				case "translatez":
					f[14] = len(args[0], 2);
					is2D = false;
					break;
				case "translate3d":
					[f[12], f[13], f[14]] = [len(args[0], 0), len(args[1], 1), len(args[2], 2)];
					is2D = false;
					break;
				case "scale":
					f[0] = num(args[0]);
					f[5] = num(args[1] ?? args[0]);
					break;
				case "scalex":
					f[0] = num(args[0]);
					break;
				case "scaley":
					f[5] = num(args[0]);
					break;
				case "scalez":
					f[10] = num(args[0]);
					is2D = false;
					break;
				case "scale3d":
					[f[0], f[5], f[10]] = args.map(num);
					is2D = false;
					break;
				case "rotate":
				case "rotatez":
					rot(0, 0, 1, ang(args[0]));
					if (fn === "rotatez") is2D = false;
					break;
				case "rotatex":
					rot(1, 0, 0, ang(args[0]));
					is2D = false;
					break;
				case "rotatey":
					rot(0, 1, 0, ang(args[0]));
					is2D = false;
					break;
				case "rotate3d":
					rot(num(args[0]), num(args[1]), num(args[2]), ang(args[3]));
					is2D = false;
					break;
				case "skew":
					f[4] = Math.tan(ang(args[0]));
					f[1] = Math.tan(ang(args[1] ?? "0"));
					break;
				case "skewx":
					f[4] = Math.tan(ang(args[0]));
					break;
				case "skewy":
					f[1] = Math.tan(ang(args[0]));
					break;
				case "perspective": {
					const d = args[0] === "none" ? 0 : len(args[0], 2);
					if (d > 0) f[11] = -1 / d;
					is2D = false;
					break;
				}
				default:
					bad();
			}
			m = mul4(m, f);
		}
		return { m, is2D };
	};
	lunaInternal.parseTransform = parseTransform;
	const NAMES = [];
	for (let c = 1; c <= 4; c++) for (let r = 1; r <= 4; r++) NAMES.push(`m${c}${r}`);
	const ALIAS = { a: 0, b: 1, c: 4, d: 5, e: 12, f: 13 };
	const inverse4 = (m) => {
		const inv = new Array(16);
		inv[0] = m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15] + m[9] * m[7] * m[14] + m[13] * m[6] * m[11] - m[13] * m[7] * m[10];
		inv[4] = -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15] - m[8] * m[7] * m[14] - m[12] * m[6] * m[11] + m[12] * m[7] * m[10];
		inv[8] = m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15] + m[8] * m[7] * m[13] + m[12] * m[5] * m[11] - m[12] * m[7] * m[9];
		inv[12] = -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14] - m[8] * m[6] * m[13] - m[12] * m[5] * m[10] + m[12] * m[6] * m[9];
		inv[1] = -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15] - m[9] * m[3] * m[14] - m[13] * m[2] * m[11] + m[13] * m[3] * m[10];
		inv[5] = m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15] + m[8] * m[3] * m[14] + m[12] * m[2] * m[11] - m[12] * m[3] * m[10];
		inv[9] = -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15] - m[8] * m[3] * m[13] - m[12] * m[1] * m[11] + m[12] * m[3] * m[9];
		inv[13] = m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14] + m[8] * m[2] * m[13] + m[12] * m[1] * m[10] - m[12] * m[2] * m[9];
		inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15] + m[5] * m[3] * m[14] + m[13] * m[2] * m[7] - m[13] * m[3] * m[6];
		inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15] - m[4] * m[3] * m[14] - m[12] * m[2] * m[7] + m[12] * m[3] * m[6];
		inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15] + m[4] * m[3] * m[13] + m[12] * m[1] * m[7] - m[12] * m[3] * m[5];
		inv[14] = -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14] - m[4] * m[2] * m[13] - m[12] * m[1] * m[6] + m[12] * m[2] * m[5];
		inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11] - m[5] * m[3] * m[10] - m[9] * m[2] * m[7] + m[9] * m[3] * m[6];
		inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11] + m[4] * m[3] * m[10] + m[8] * m[2] * m[7] - m[8] * m[3] * m[6];
		inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11] - m[4] * m[3] * m[9] - m[8] * m[1] * m[7] + m[8] * m[3] * m[5];
		inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10] + m[4] * m[2] * m[9] + m[8] * m[1] * m[6] - m[8] * m[2] * m[5];
		const det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
		return det === 0 ? null : inv.map((v) => v / det);
	};
	class DOMMatrixReadOnly {
		constructor(init) {
			let m = IDENTITY.slice();
			let is2D = true;
			if (typeof init === "string") ({ m, is2D } = parseTransform(init));
			else if (init != null && typeof init.length === "number") {
				const a = Array.from(init, Number);
				if (a.length === 6) m = [a[0], a[1], 0, 0, a[2], a[3], 0, 0, 0, 0, 1, 0, a[4], a[5], 0, 1];
				else if (a.length === 16) {
					m = a;
					is2D = false;
				} else throw new TypeError("A DOMMatrix needs 6 or 16 values");
			} else if (init !== undefined) throw new TypeError("Unsupported DOMMatrix init");
			Object.defineProperty(this, "_m", { value: m, writable: true });
			Object.defineProperty(this, "_2d", { value: is2D, writable: true });
		}
		static fromMatrix(o) {
			if (o instanceof DOMMatrixReadOnly) return new this(o._m.slice());
			const v = o ?? {};
			return new this([v.m11 ?? v.a ?? 1, v.m12 ?? v.b ?? 0, v.m13 ?? 0, v.m14 ?? 0, v.m21 ?? v.c ?? 0, v.m22 ?? v.d ?? 1, v.m23 ?? 0, v.m24 ?? 0, v.m31 ?? 0, v.m32 ?? 0, v.m33 ?? 1, v.m34 ?? 0, v.m41 ?? v.e ?? 0, v.m42 ?? v.f ?? 0, v.m43 ?? 0, v.m44 ?? 1]);
		}
		static fromFloat32Array(a) {
			return new this(a);
		}
		static fromFloat64Array(a) {
			return new this(a);
		}
		get is2D() {
			return this._2d;
		}
		get isIdentity() {
			return this._m.every((v, i) => v === IDENTITY[i]);
		}
		multiply(o) {
			return new DOMMatrix(this._m.slice()).multiplySelf(o);
		}
		translate(x = 0, y = 0, z = 0) {
			return new DOMMatrix(this._m.slice()).translateSelf(x, y, z);
		}
		scale(x = 1, y = x, z = 1) {
			return new DOMMatrix(this._m.slice()).scaleSelf(x, y, z);
		}
		rotate(x = 0, y, z) {
			return new DOMMatrix(this._m.slice()).rotateSelf(x, y, z);
		}
		rotateAxisAngle(x = 0, y = 0, z = 0, a = 0) {
			return new DOMMatrix(this._m.slice()).multiplySelf(new DOMMatrix(`rotate3d(${x}, ${y}, ${z}, ${a}deg)`));
		}
		skewX(a = 0) {
			return this.multiply(new DOMMatrix(`skewX(${a}deg)`));
		}
		skewY(a = 0) {
			return this.multiply(new DOMMatrix(`skewY(${a}deg)`));
		}
		inverse() {
			return new DOMMatrix(this._m.slice()).invertSelf();
		}
		flipX() {
			return this.multiply(new DOMMatrix([-1, 0, 0, 1, 0, 0]));
		}
		flipY() {
			return this.multiply(new DOMMatrix([1, 0, 0, -1, 0, 0]));
		}
		transformPoint(p = {}) {
			const [x, y, z, w] = [p.x ?? 0, p.y ?? 0, p.z ?? 0, p.w ?? 1];
			const m = this._m;
			const rx = m[0] * x + m[4] * y + m[8] * z + m[12] * w;
			const ry = m[1] * x + m[5] * y + m[9] * z + m[13] * w;
			const rz = m[2] * x + m[6] * y + m[10] * z + m[14] * w;
			const rw = m[3] * x + m[7] * y + m[11] * z + m[15] * w;
			return g.DOMPoint ? new g.DOMPoint(rx, ry, rz, rw) : { x: rx, y: ry, z: rz, w: rw };
		}
		toFloat32Array() {
			return Float32Array.from(this._m);
		}
		toFloat64Array() {
			return Float64Array.from(this._m);
		}
		toString() {
			const m = this._m;
			return this._2d ? `matrix(${[m[0], m[1], m[4], m[5], m[12], m[13]].join(", ")})` : `matrix3d(${m.join(", ")})`;
		}
		toJSON() {
			const o = { is2D: this.is2D, isIdentity: this.isIdentity };
			for (const [k, i] of Object.entries(ALIAS)) o[k] = this._m[i];
			NAMES.forEach((k, i) => (o[k] = this._m[i]));
			return o;
		}
	}
	for (const [i, k] of NAMES.entries()) Object.defineProperty(DOMMatrixReadOnly.prototype, k, { get() { return this._m[i]; }, configurable: true });
	for (const [k, i] of Object.entries(ALIAS)) Object.defineProperty(DOMMatrixReadOnly.prototype, k, { get() { return this._m[i]; }, configurable: true });
	class DOMMatrix extends DOMMatrixReadOnly {
		multiplySelf(o) {
			const b = o instanceof DOMMatrixReadOnly ? o : DOMMatrixReadOnly.fromMatrix(o);
			this._m = mul4(this._m, b._m);
			this._2d = this._2d && b._2d;
			return this;
		}
		preMultiplySelf(o) {
			const b = o instanceof DOMMatrixReadOnly ? o : DOMMatrixReadOnly.fromMatrix(o);
			this._m = mul4(b._m, this._m);
			this._2d = this._2d && b._2d;
			return this;
		}
		translateSelf(x = 0, y = 0, z = 0) {
			return this.multiplySelf(new DOMMatrixReadOnly(z ? [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1] : [1, 0, 0, 1, x, y]));
		}
		scaleSelf(x = 1, y = x, z = 1) {
			return this.multiplySelf(new DOMMatrixReadOnly(z !== 1 ? [x, 0, 0, 0, 0, y, 0, 0, 0, 0, z, 0, 0, 0, 0, 1] : [x, 0, 0, y, 0, 0]));
		}
		rotateSelf(x = 0, y, z) {
			// One angle turns about z; three are x, then y, then z.
			if (y === undefined && z === undefined) return this.multiplySelf(new DOMMatrixReadOnly(`rotate(${x}deg)`));
			return this.multiplySelf(new DOMMatrixReadOnly(`rotateZ(${z ?? 0}deg) rotateY(${y ?? 0}deg) rotateX(${x}deg)`));
		}
		invertSelf() {
			const inv = inverse4(this._m);
			this._m = inv ?? new Array(16).fill(NaN);
			if (!inv) this._2d = false;
			return this;
		}
		setMatrixValue(text) {
			const { m, is2D } = parseTransform(text);
			this._m = m;
			this._2d = is2D;
			return this;
		}
	}
	for (const [i, k] of NAMES.entries())
		Object.defineProperty(DOMMatrix.prototype, k, {
			get() {
				return this._m[i];
			},
			set(v) {
				this._m[i] = Number(v);
				if (![0, 1, 4, 5, 12, 13].includes(i)) this._2d = false;
			},
			configurable: true,
		});
	for (const [k, i] of Object.entries(ALIAS))
		Object.defineProperty(DOMMatrix.prototype, k, {
			get() {
				return this._m[i];
			},
			set(v) {
				this._m[i] = Number(v);
			},
			configurable: true,
		});
	g.DOMMatrixReadOnly ??= DOMMatrixReadOnly;
	g.DOMMatrix ??= DOMMatrix;
	g.WebKitCSSMatrix ??= DOMMatrix;
	// ---------------------------------------------------------------- DOMRect
	// Geometry's rectangles, as Chromium has them: a plugin builds one from a
	// measured box (`new DOMRect(left, top, width, height)`). The edges are
	// worked out from a negative width or height as the spec says.
	class DOMRectReadOnly {
		constructor(x = 0, y = 0, width = 0, height = 0) {
			// Not an own enumerable property: Chromium's rect has none.
			Object.defineProperty(this, "_r", { value: [+x, +y, +width, +height] });
		}
		static fromRect(o = {}) {
			return new this(o.x ?? 0, o.y ?? 0, o.width ?? 0, o.height ?? 0);
		}
		get x() { return this._r[0]; }
		get y() { return this._r[1]; }
		get width() { return this._r[2]; }
		get height() { return this._r[3]; }
		get top() { return Math.min(this._r[1], this._r[1] + this._r[3]); }
		get bottom() { return Math.max(this._r[1], this._r[1] + this._r[3]); }
		get left() { return Math.min(this._r[0], this._r[0] + this._r[2]); }
		get right() { return Math.max(this._r[0], this._r[0] + this._r[2]); }
		toJSON() {
			const { x, y, width, height, top, right, bottom, left } = this;
			return { x, y, width, height, top, right, bottom, left };
		}
	}
	class DOMRect extends DOMRectReadOnly {
		get x() { return this._r[0]; }
		set x(v) { this._r[0] = +v; }
		get y() { return this._r[1]; }
		set y(v) { this._r[1] = +v; }
		get width() { return this._r[2]; }
		set width(v) { this._r[2] = +v; }
		get height() { return this._r[3]; }
		set height(v) { this._r[3] = +v; }
	}
	g.DOMRectReadOnly ??= DOMRectReadOnly;
	g.DOMRect ??= DOMRect;

	// ---------------------------------------------------------------- DOMPoint
	class DOMPointReadOnly {
		constructor(x = 0, y = 0, z = 0, w = 1) {
			Object.defineProperty(this, "_p", { value: [+x, +y, +z, +w] });
		}
		static fromPoint(o = {}) {
			return new this(o.x ?? 0, o.y ?? 0, o.z ?? 0, o.w ?? 1);
		}
		get x() { return this._p[0]; }
		get y() { return this._p[1]; }
		get z() { return this._p[2]; }
		get w() { return this._p[3]; }
		matrixTransform(matrix) {
			const m = matrix instanceof DOMMatrixReadOnly ? matrix : DOMMatrixReadOnly.fromMatrix(matrix);
			return m.transformPoint(this);
		}
		toJSON() {
			return { x: this.x, y: this.y, z: this.z, w: this.w };
		}
	}
	class DOMPoint extends DOMPointReadOnly {
		get x() { return this._p[0]; }
		set x(v) { this._p[0] = +v; }
		get y() { return this._p[1]; }
		set y(v) { this._p[1] = +v; }
		get z() { return this._p[2]; }
		set z(v) { this._p[2] = +v; }
		get w() { return this._p[3]; }
		set w(v) { this._p[3] = +v; }
	}
	g.DOMPointReadOnly ??= DOMPointReadOnly;
	g.DOMPoint ??= DOMPoint;

	// ---------------------------------------------------------------- FileReader
	class FileReader extends g.EventTarget {
		static EMPTY = 0;
		static LOADING = 1;
		static DONE = 2;
		EMPTY = 0;
		LOADING = 1;
		DONE = 2;
		constructor() {
			super();
			this.readyState = 0;
			this.result = null;
			this.error = null;
			this.onloadstart = null;
			this.onprogress = null;
			this.onload = null;
			this.onabort = null;
			this.onerror = null;
			this.onloadend = null;
			this._aborted = false;
			this._seq = 0;
		}
		_fire(type, loaded = 0, total = 0) {
			const ev = new g.Event(type);
			Object.defineProperties(ev, {
				loaded: { value: loaded, enumerable: true },
				total: { value: total, enumerable: true },
				lengthComputable: { value: total > 0, enumerable: true },
			});
			this[`on${type}`]?.(ev);
			this.dispatchEvent(ev);
		}
		_read(blob, mode, encoding) {
			if (this.readyState === 1) throw new g.DOMException("The object is already busy reading Blobs.", "InvalidStateError");
			if (!blob || typeof blob.arrayBuffer !== "function") throw new TypeError("Failed to execute read on 'FileReader': parameter 1 is not of type 'Blob'.");
			const seq = ++this._seq;
			this._aborted = false;
			this.readyState = 1;
			this.result = null;
			this.error = null;
			Promise.resolve()
				.then(async () => {
					if (this._aborted || seq !== this._seq) return;
					const total = Number(blob.size) || 0;
					this._fire("loadstart", 0, total);
					const buf = await blob.arrayBuffer();
					if (this._aborted || seq !== this._seq) return;
					const bytes = new Uint8Array(buf);
					if (mode === "arrayBuffer") this.result = buf;
					else if (mode === "text") this.result = new g.TextDecoder(encoding || "utf-8").decode(bytes);
					else if (mode === "dataURL") {
						const mime = blob.type || "application/octet-stream";
						this.result = `data:${mime};base64,${lunaInternal.b64enc(bytes)}`;
					} else if (mode === "binaryString") {
						let s = "";
						for (let i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
						this.result = s;
					}
					this.readyState = 2;
					this._fire("progress", bytes.byteLength, total || bytes.byteLength);
					this._fire("load", bytes.byteLength, total || bytes.byteLength);
					this._fire("loadend", bytes.byteLength, total || bytes.byteLength);
				})
				.catch((err) => {
					if (this._aborted || seq !== this._seq) return;
					this.error = err instanceof g.DOMException ? err : new g.DOMException(String(err?.message ?? err), "NotReadableError");
					this.readyState = 2;
					this._fire("error");
					this._fire("loadend");
				});
		}
		readAsArrayBuffer(blob) {
			this._read(blob, "arrayBuffer");
		}
		readAsText(blob, encoding = "utf-8") {
			this._read(blob, "text", encoding);
		}
		readAsDataURL(blob) {
			this._read(blob, "dataURL");
		}
		readAsBinaryString(blob) {
			this._read(blob, "binaryString");
		}
		abort() {
			if (this.readyState !== 1) return;
			this._aborted = true;
			this._seq++;
			this.readyState = 2;
			this.result = null;
			this._fire("abort");
			this._fire("loadend");
		}
	}
	g.FileReader ??= FileReader;

	// ---------------------------------------------------------------- IDBKeyRange
	class IDBKeyRange {
		constructor(lower, upper, lowerOpen = false, upperOpen = false) {
			this.lower = lower;
			this.upper = upper;
			this.lowerOpen = !!lowerOpen;
			this.upperOpen = !!upperOpen;
		}
		static only(value) {
			return new IDBKeyRange(value, value, false, false);
		}
		static lowerBound(lower, open = false) {
			return new IDBKeyRange(lower, undefined, open, false);
		}
		static upperBound(upper, open = false) {
			return new IDBKeyRange(undefined, upper, false, open);
		}
		static bound(lower, upper, lowerOpen = false, upperOpen = false) {
			return new IDBKeyRange(lower, upper, lowerOpen, upperOpen);
		}
		includes(key) {
			if (typeof lunaInternal.idbInRange === "function") return lunaInternal.idbInRange(key, this);
			return true;
		}
	}
	g.IDBKeyRange ??= IDBKeyRange;

	// WebAssembly: js/wasm.js (on src/luna/wasm.rs).

	// ---------------------------------------------------------------- misc
	// The browser identity TIDAL's Electron gives on the same system: its
	// default user agent (the system as Chromium names it, the app's name
	// and version, Chrome's and Electron's versions from `process.versions`)
	// and the user-agent client hints.
	const os = callOp("platform", null);
	const versions = g.__lunaVersions ?? {};
	const chrome = String(versions.chrome);
	const uaSystem = os === "win32" ? "Windows NT 10.0; Win64; x64" : os === "darwin" ? "Macintosh; Intel Mac OS X 10_15_7" : "X11; Linux x86_64";
	const userAgent = `Mozilla/5.0 (${uaSystem}) AppleWebKit/537.36 (KHTML, like Gecko) Tidalfast/${versions.tidal} Chrome/${chrome} Electron/${versions.electron} Safari/537.36`;
	const hintBrands = (full) => [
		{ brand: "Not/A)Brand", version: full ? "8.0.0.0" : "8" },
		{ brand: "Chromium", version: full ? chrome : chrome.split(".")[0] },
	];
	const hintPlatform = os === "win32" ? "Windows" : os === "darwin" ? "macOS" : "Linux";
	const userAgentData = {
		brands: hintBrands(false),
		mobile: false,
		platform: hintPlatform,
		getHighEntropyValues: async (hints) => {
			const arch = callOp("arch", null);
			const all = {
				architecture: arch === "arm64" ? "arm" : "x86",
				bitness: arch === "ia32" ? "32" : "64",
				fullVersionList: hintBrands(true),
				model: "",
				uaFullVersion: chrome,
				wow64: false,
			};
			const out = { brands: hintBrands(false), mobile: false, platform: hintPlatform };
			for (const h of Array.isArray(hints) ? hints : []) if (h in all) out[h] = all[h];
			return out;
		},
		toJSON() {
			return { brands: this.brands, mobile: this.mobile, platform: this.platform };
		},
	};
	g.navigator = {
		userAgent,
		appVersion: userAgent.slice("Mozilla/".length),
		appName: "Netscape",
		appCodeName: "Mozilla",
		product: "Gecko",
		productSub: "20030107",
		vendor: "Google Inc.",
		vendorSub: "",
		userAgentData,
		language: "en-US",
		languages: ["en-US", "en"],
		platform: os === "win32" ? "Win32" : os === "darwin" ? "MacIntel" : "Linux x86_64",
		maxTouchPoints: 0,
		cookieEnabled: true,
		webdriver: false,
		onLine: true,
		clipboard: { writeText: async (text) => callOp("clipboard", { text: String(text) }), readText: async () => callOp("clipboard.read", null) ?? "" },
		mediaSession: { metadata: null, setActionHandler: () => {}, playbackState: "none", setPositionState: () => {} },
		sendBeacon: () => true,
		hardwareConcurrency: 4,
	};
	g.alert = (msg) => callOp("notify", { plugin: lunaInternal.pluginFromStack(), level: "info", msg: String(msg) });
	g.confirm = () => false;
	g.prompt = () => null;
	g.open = (url) => {
		callOp("open_url", { url: String(url) });
		return null;
	};
	g.reportError = lunaInternal.reportError;
})();
