// Intl and the toLocale* methods, which QuickJS does not have. Words are
// English, as TIDAL's own client speaks to plugins; numbers and numeric dates
// take the form of the locale asked for.
"use strict";
(() => {
	const g = globalThis;
	const { callOp } = g.__lunaInternal;
	const canonical = (locale) => {
		const raw = Array.isArray(locale) ? locale[0] : locale;
		if (raw === undefined || raw === null || raw === "") return "en-US";
		const tag = String(raw).replace(/_/g, "-").trim();
		if (!/^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$/.test(tag)) throw new RangeError(`Incorrect locale information provided`);
		return tag
			.split("-")
			.map((p, i) => (i === 0 ? p.toLowerCase() : p.length === 2 ? p.toUpperCase() : p.length === 4 ? p[0].toUpperCase() + p.slice(1).toLowerCase() : p))
			.join("-");
	};
	const canonicals = (locales) => (locales === undefined ? [] : Array.isArray(locales) ? locales : [locales]).map(canonical);
	const languageOf = (locale) => locale.split("-")[0];
	class Formatter {
		constructor(locales) {
			Object.defineProperty(this, "_locale", { value: canonical(locales) });
		}
		static supportedLocalesOf(locales) {
			return canonicals(locales);
		}
	}

	// ---------------------------------------------------------------- numbers
	// The marks between thousands and before decimals.
	const POINT = [",", "."];
	const COMMA = [".", ","];
	const SPACE = ["\u00a0", ","];
	const SEPARATORS = {
		...Object.fromEntries(["ca", "da", "de", "el", "es", "hr", "id", "it", "nl", "pt", "ro", "sl", "sr", "tr", "vi"].map((l) => [l, COMMA])),
		...Object.fromEntries(["bg", "cs", "et", "fi", "hu", "lt", "lv", "nb", "nn", "no", "pl", "ru", "sk", "sv", "uk"].map((l) => [l, SPACE])),
		fr: ["\u202f", ","],
		"de-AT": SPACE,
		"de-CH": ["’", "."],
		"es-MX": POINT,
		"es-US": POINT,
		"pt-PT": SPACE,
	};
	// Four digits stay together there.
	const LATE_GROUPING = new Set(["es", "pl", "pt-PT"]);
	const CURRENCY = { USD: "$", EUR: "€", GBP: "£", JPY: "¥", CNY: "CN¥", CAD: "CA$", AUD: "A$", NZD: "NZ$", MXN: "MX$", KRW: "₩", INR: "₹", BRL: "R$", ILS: "₪", VND: "₫" };
	const WHOLE_CURRENCY = new Set(["JPY", "KRW", "VND", "CLP", "ISK"]);
	const COMPACT = [
		["T", " trillion"],
		["B", " billion"],
		["M", " million"],
		["K", " thousand"],
	];
	// long (one, more), short (one, more), narrow
	const UNITS = {
		second: ["second", "seconds", "sec", "sec", "s"],
		minute: ["minute", "minutes", "min", "min", "m"],
		hour: ["hour", "hours", "hr", "hr", "h"],
		day: ["day", "days", "day", "days", "d"],
		week: ["week", "weeks", "wk", "wks", "w"],
		month: ["month", "months", "mth", "mths", "m"],
		year: ["year", "years", "yr", "yrs", "y"],
		millisecond: ["millisecond", "milliseconds", "ms", "ms", "ms"],
		bit: ["bit", "bits", "bit", "bit", "bit"],
		kilobit: ["kilobit", "kilobits", "kb", "kb", "kb"],
		megabit: ["megabit", "megabits", "Mb", "Mb", "Mb"],
		byte: ["byte", "bytes", "byte", "byte", "B"],
		kilobyte: ["kilobyte", "kilobytes", "kB", "kB", "kB"],
		megabyte: ["megabyte", "megabytes", "MB", "MB", "MB"],
		gigabyte: ["gigabyte", "gigabytes", "GB", "GB", "GB"],
		terabyte: ["terabyte", "terabytes", "TB", "TB", "TB"],
		percent: ["percent", "percent", "%", "%", "%"],
	};
	const digits = (v, name, min, max, or) => {
		if (v === undefined) return or;
		const n = Number(v);
		if (!(n >= min && n <= max)) throw new RangeError(`${name} value is out of range.`);
		return Math.floor(n);
	};
	// A positive number's decimal digits, [whole, fraction], its point moved
	// `by` places: 1.005 is what it reads as, not the double a little below.
	const decimal = (n, by) => {
		const [, int, frac = "", exponent = "0"] = /^(\d+)(?:\.(\d+))?(?:e([+-]\d+))?$/.exec(String(n));
		const digits = int + frac;
		const point = int.length + Number(exponent) + by;
		if (point <= 0) return ["0", "0".repeat(-point) + digits];
		return [digits.slice(0, point).padEnd(point, "0"), digits.slice(point)];
	};
	// Where its first digit that counts is: 1 for ones, 2 for tens, 0 for tenths.
	const leading = ([whole, frac]) => {
		const w = whole.replace(/^0+/, "");
		return w !== "" ? w.length : /[1-9]/.test(frac) ? -frac.search(/[1-9]/) : 1;
	};
	// Rounded to `places` after the point, halves away from zero.
	const rounded = ([whole, frac], places) => {
		if (places >= frac.length) return [whole, frac];
		const all = whole + frac;
		const cut = whole.length + places;
		if (cut < 0) return ["0", ""];
		const kept = String(BigInt(all.slice(0, cut) || "0") + (all[cut] >= "5" ? 1n : 0n));
		if (places <= 0) return [kept + "0".repeat(-places), ""];
		const text = kept.padStart(places + 1, "0");
		return [text.slice(0, -places), text.slice(-places)];
	};
	class NumberFormat extends Formatter {
		constructor(locales, options = {}) {
			super(locales);
			const o = options ?? {};
			const style = o.style ?? "decimal";
			if (style === "currency" && o.currency === undefined) throw new TypeError("Currency code is required with currency style.");
			if (style === "unit" && o.unit === undefined) throw new TypeError("Unit is required with unit style.");
			const currency = o.currency === undefined ? undefined : String(o.currency).toUpperCase();
			const notation = o.notation ?? "standard";
			const least = style === "currency" && !WHOLE_CURRENCY.has(currency) ? 2 : 0;
			let minimum = digits(o.minimumFractionDigits, "minimumFractionDigits", 0, 100);
			let maximum = digits(o.maximumFractionDigits, "maximumFractionDigits", 0, 100);
			if (minimum !== undefined && maximum !== undefined && minimum > maximum) throw new RangeError("maximumFractionDigits value is out of range.");
			// Two significant digits, unless told otherwise.
			const round = notation === "compact" && minimum === undefined && maximum === undefined && o.maximumSignificantDigits === undefined && o.minimumSignificantDigits === undefined;
			minimum ??= Math.min(least, maximum ?? least);
			maximum ??= Math.max(minimum, style === "currency" ? least : style === "percent" ? 0 : 3);
			const significant = o.minimumSignificantDigits !== undefined || o.maximumSignificantDigits !== undefined;
			const minSignificant = digits(o.minimumSignificantDigits, "minimumSignificantDigits", 1, 21, 1);
			Object.defineProperty(this, "_o", {
				value: {
					style,
					currency,
					currencyDisplay: o.currencyDisplay ?? "symbol",
					unit: o.unit === undefined ? undefined : String(o.unit),
					unitDisplay: o.unitDisplay ?? "short",
					notation,
					compactDisplay: o.compactDisplay ?? "short",
					signDisplay: o.signDisplay ?? "auto",
					grouping: o.useGrouping ?? true,
					integer: digits(o.minimumIntegerDigits, "minimumIntegerDigits", 1, 21, 1),
					minimum,
					maximum,
					round,
					significant: significant ? [minSignificant, digits(o.maximumSignificantDigits, "maximumSignificantDigits", minSignificant, 21, 21)] : null,
				},
			});
			// A getter bound to the formatter, so `.map(nf.format)` works.
			Object.defineProperty(this, "format", { value: (n) => this.formatToParts(n).map((p) => p.value).join(""), configurable: true });
		}
		resolvedOptions() {
			const o = this._o;
			return {
				locale: this._locale,
				numberingSystem: "latn",
				style: o.style,
				...(o.currency === undefined ? {} : { currency: o.currency, currencyDisplay: o.currencyDisplay, currencySign: "standard" }),
				...(o.unit === undefined ? {} : { unit: o.unit, unitDisplay: o.unitDisplay }),
				minimumIntegerDigits: o.integer,
				...(o.significant === null ? { minimumFractionDigits: o.minimum, maximumFractionDigits: o.maximum } : { minimumSignificantDigits: o.significant[0], maximumSignificantDigits: o.significant[1] }),
				useGrouping: o.grouping === true ? "auto" : o.grouping,
				notation: o.notation,
				...(o.notation === "compact" ? { compactDisplay: o.compactDisplay } : {}),
				signDisplay: o.signDisplay,
				roundingIncrement: 1,
				roundingMode: "halfExpand",
				roundingPriority: "auto",
				trailingZeroDisplay: "auto",
			};
		}
		// A number's digits as they show: [whole, fraction].
		_digits(number) {
			const o = this._o;
			let least = o.minimum;
			let places = o.maximum;
			const lead = leading(number);
			if (o.round) places = lead >= 2 ? 0 : 2 - lead;
			else if (o.significant !== null) {
				places = o.significant[1] - lead;
				least = Math.max(0, o.significant[0] - lead);
			}
			const [whole, frac] = rounded(number, places);
			return [whole.replace(/^0+(?=\d)/, ""), frac.replace(/0+$/, "").padEnd(least, "0")];
		}
		formatToParts(value) {
			const o = this._o;
			const big = typeof value === "bigint";
			const n = big ? value : Number(value);
			const parts = [];
			const add = (type, value) => value !== "" && parts.push({ type, value });
			let negative = n < 0 || Object.is(n, -0);
			const positive = n < 0 ? -n : n;
			const finite = big || Number.isFinite(n);
			let suffix = "";
			let exponent;
			let shown;
			if (finite) {
				const by = o.style === "percent" ? 2 : 0;
				shown = decimal(positive, by);
				if (o.notation === "compact") {
					// 999,999 rounds up to a million.
					const at = leading(shown);
					let step = Math.min(4, Math.max(0, Math.floor((at - 1) / 3)));
					let digits = this._digits(decimal(positive, by - step * 3));
					if (digits[0].length > 3 && step < 4) digits = this._digits(decimal(positive, by - ++step * 3));
					shown = digits;
					if (step > 0) suffix = COMPACT[4 - step][o.compactDisplay === "long" ? 1 : 0];
				} else if (o.notation === "scientific" || o.notation === "engineering") {
					const each = o.notation === "engineering" ? 3 : 1;
					const at = () => Math.floor((leading(shown) - 1) / each) * each;
					exponent = at();
					const digits = this._digits(decimal(positive, by - exponent));
					if (digits[0].length > each) {
						exponent += each;
						shown = this._digits(decimal(positive, by - exponent));
					} else shown = digits;
				} else shown = this._digits(shown);
			}
			const number = [];
			let zero = false;
			if (!big && Number.isNaN(n)) {
				negative = false;
				number.push(["nan", "NaN"]);
			} else if (!finite) number.push(["infinity", "∞"]);
			else {
				let [whole, frac] = shown;
				zero = /^0*$/.test(whole + frac);
				whole = whole.padStart(o.integer, "0");
				const language = languageOf(this._locale);
				const [group, decimal] = SEPARATORS[this._locale] ?? SEPARATORS[language] ?? POINT;
				const from = LATE_GROUPING.has(this._locale) || LATE_GROUPING.has(language) || o.grouping === "min2" || o.notation === "compact" ? 5 : 4;
				if (o.grouping !== false && o.grouping !== "false" && whole.length >= (o.grouping === "always" ? 4 : from))
					whole.split(/(?=(?:\d{3})+$)/).forEach((run, i) => {
						if (i > 0) number.push(["group", group]);
						number.push(["integer", run]);
					});
				else number.push(["integer", whole]);
				if (frac !== "") number.push(["decimal", decimal], ["fraction", frac]);
			}
			const sign = o.signDisplay === "never" ? "" : negative && !(zero && (o.signDisplay === "exceptZero" || o.signDisplay === "negative")) ? "-" : !negative && (o.signDisplay === "always" || (o.signDisplay === "exceptZero" && !zero)) ? "+" : "";
			add(sign === "+" ? "plusSign" : "minusSign", sign);
			const after = SEPARATORS[languageOf(this._locale)] !== undefined;
			let money = "";
			if (o.style === "currency") money = o.currencyDisplay === "code" || o.currencyDisplay === "name" ? o.currency : ((o.currencyDisplay === "narrowSymbol" ? CURRENCY[o.currency]?.slice(-1) : CURRENCY[o.currency]) ?? o.currency);
			if (money !== "" && !after) {
				add("currency", money);
				if (/[A-Za-z]$/.test(money)) add("literal", "\u00a0");
			}
			for (const [type, text] of number) add(type, text);
			if (suffix !== "") {
				if (suffix.startsWith(" ")) add("literal", " ");
				add("compact", suffix.trim());
			}
			if (exponent !== undefined) {
				add("exponentSeparator", "E");
				if (exponent < 0) add("exponentMinusSign", "-");
				add("exponentInteger", String(Math.abs(exponent)));
			}
			if (money !== "" && after) {
				add("literal", "\u00a0");
				add("currency", money);
			}
			if (o.style === "percent") {
				if (after && !["it", "nl", "pt", "tr", "id", "el", "vi"].includes(languageOf(this._locale))) add("literal", "\u00a0");
				add("percentSign", "%");
			}
			if (o.style === "unit") {
				const [name, per] = o.unit.split("-per-");
				const label = (unit, one) => {
					const l = UNITS[unit];
					return l === undefined ? unit : o.unitDisplay === "long" ? l[one ? 0 : 1] : o.unitDisplay === "narrow" ? l[4] : l[one ? 2 : 3];
				};
				const text = label(name, positive == 1);
				if (o.unitDisplay !== "narrow" && text !== "%") add("literal", " ");
				add("unit", per === undefined ? text : o.unitDisplay === "long" ? `${text} per ${label(per, true)}` : `${text}/${UNITS[per]?.[4] ?? per}`);
			}
			return parts;
		}
		formatRange(a, b) {
			return `${this.format(a)}–${this.format(b)}`;
		}
	}

	// ---------------------------------------------------------------- dates
	const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
	const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
	const pad = (n, to = 2) => String(n).padStart(to, "0");
	// The numeric date: `d`/`m` as asked, `dd`/`mm` always two digits.
	const NUMERIC = {
		"en-US": "m/d/y", "en-PH": "m/d/y", "en-CA": "y-mm-dd", "en-IN": "d/m/y", "en-IE": "d/m/y", "en-ZA": "y/mm/dd", en: "dd/mm/y",
		cs: "d. m. y", da: "d.m.y", de: "d.m.y", el: "d/m/y", es: "d/m/y", fi: "d.m.y", fr: "dd/mm/y", "fr-CA": "y-mm-dd", hu: "y. mm. dd.", id: "d/m/y", it: "dd/mm/y", ja: "y/m/d", ko: "y. m. d.", lt: "y-mm-dd", nb: "d.m.y", nl: "d-m-y", nn: "d.m.y", no: "d.m.y", pl: "d.mm.y", pt: "dd/mm/y", ro: "dd.mm.y", ru: "dd.mm.y", sk: "d. m. y", sv: "y-mm-dd", tr: "dd.mm.y", uk: "dd.mm.y", vi: "d/m/y", zh: "y/m/d",
	};
	const DOTTED = new Set(["da", "fi", "id"]);
	// Whose clocks have twelve hours, and how they write the halves.
	const TWELVE = { "en-US": ["AM", "PM"], "en-PH": ["AM", "PM"], "en-CA": ["a.m.", "p.m."], "en-AU": ["am", "pm"], "en-NZ": ["am", "pm"], "en-IN": ["am", "pm"], ko: ["AM", "PM"], hi: ["am", "pm"], "es-MX": ["a.m.", "p.m."], "es-US": ["a.m.", "p.m."] };
	const DATE_FIELDS = ["weekday", "era", "year", "month", "day"];
	const TIME_FIELDS = ["hour", "minute", "second", "fractionalSecondDigits", "dayPeriod"];
	const STYLES = {
		date: { full: { weekday: "long", year: "numeric", month: "long", day: "numeric" }, long: { year: "numeric", month: "long", day: "numeric" }, medium: { year: "numeric", month: "short", day: "numeric" }, short: { year: "2-digit", month: "numeric", day: "numeric" } },
		time: { full: { hour: "numeric", minute: "2-digit", second: "2-digit", timeZoneName: "long" }, long: { hour: "numeric", minute: "2-digit", second: "2-digit", timeZoneName: "short" }, medium: { hour: "numeric", minute: "2-digit", second: "2-digit" }, short: { hour: "numeric", minute: "2-digit" } },
	};
	// Minutes ahead of UTC in `zone` at `at`: a name of the time zone
	// database, or an offset of its own.
	const offsetOf = (zone, at) => {
		if (/^(utc|gmt|etc\/(utc|gmt))$/i.test(zone)) return 0;
		const m = /^([+-])(\d{2}):?(\d{2})$/.exec(zone);
		if (m !== null) return (m[1] === "-" ? -1 : 1) * (Number(m[2]) * 60 + Number(m[3]));
		const minutes = callOp("time.offset", { zone, at });
		if (typeof minutes !== "number") throw new RangeError(`Invalid time zone specified: ${zone}`);
		return minutes;
	};
	let systemZone;
	class DateTimeFormat extends Formatter {
		constructor(locales, options = undefined, needs = "date", defaults = "date") {
			super(locales);
			const o = { ...options };
			const styled = o.dateStyle !== undefined || o.timeStyle !== undefined;
			if (styled) {
				if ([...DATE_FIELDS, ...TIME_FIELDS, "timeZoneName"].some((k) => o[k] !== undefined)) throw new TypeError("Can't set option month when dateStyle is used");
				Object.assign(o, STYLES.date[o.dateStyle], STYLES.time[o.timeStyle]);
			} else {
				const has = (fields) => fields.some((k) => o[k] !== undefined);
				const asked = (needs !== "time" && has(DATE_FIELDS)) || (needs !== "date" && has(TIME_FIELDS)) || (needs === "date" && defaults === "date" && options !== undefined && has(TIME_FIELDS) && arguments.length <= 2);
				if (!asked) {
					if (defaults !== "time") Object.assign(o, { year: "numeric", month: "numeric", day: "numeric" });
					if (defaults !== "date") Object.assign(o, { hour: "numeric", minute: "2-digit", second: "2-digit" });
				}
			}
			const halves = TWELVE[this._locale] ?? TWELVE[languageOf(this._locale)] ?? (this._locale === "en" ? TWELVE["en-US"] : undefined);
			const twelve = o.hour12 !== undefined ? !!o.hour12 : o.hourCycle !== undefined ? /^h1[12]$/.test(String(o.hourCycle)) : halves !== undefined;
			Object.defineProperty(this, "_o", { value: { ...o, twelve, halves: halves ?? ["am", "pm"] } });
			if (o.timeZone !== undefined) offsetOf(String(o.timeZone), 0);
			Object.defineProperty(this, "format", { value: (d) => this.formatToParts(d).map((p) => p.value).join(""), configurable: true });
		}
		resolvedOptions() {
			const o = this._o;
			const out = { locale: this._locale, calendar: "gregory", numberingSystem: "latn", timeZone: o.timeZone === undefined ? (systemZone ??= callOp("time.zone") ?? "UTC") : /^(utc|gmt)$/i.test(o.timeZone) ? "UTC" : String(o.timeZone) };
			if (o.hour !== undefined) Object.assign(out, { hourCycle: o.twelve ? "h12" : "h23", hour12: o.twelve });
			if (o.dateStyle !== undefined || o.timeStyle !== undefined) for (const k of ["dateStyle", "timeStyle"]) o[k] !== undefined && (out[k] = o[k]);
			else for (const k of [...DATE_FIELDS, ...TIME_FIELDS, "timeZoneName"]) if (o[k] !== undefined) out[k] = k === "minute" || k === "second" ? "2-digit" : o[k];
			return out;
		}
		formatToParts(date = Date.now()) {
			const t = date instanceof Date ? date.getTime() : Number(date);
			if (!(Math.abs(t) <= 8.64e15)) throw new RangeError("Invalid time value");
			const o = this._o;
			const minutes = o.timeZone === undefined ? -new Date(t).getTimezoneOffset() : offsetOf(String(o.timeZone), t);
			const d = new Date(t + minutes * 60000);
			const parts = [];
			const add = (type, value) => (type === "literal" && parts.at(-1)?.type === "literal" ? (parts.at(-1).value += value) : parts.push({ type, value: String(value) }));
			this._date(d, add, parts);
			const timed = o.hour !== undefined || o.minute !== undefined || o.second !== undefined;
			if (timed) {
				if (parts.length > 0) add("literal", o.dateStyle === "full" || o.dateStyle === "long" ? " at " : parts.length === 1 && parts[0].type === "weekday" ? " " : ", ");
				this._time(d, add);
			}
			if (o.timeZoneName !== undefined) {
				if (parts.length > 0) add("literal", timed ? " " : ", ");
				const [h, m] = [Math.floor(Math.abs(minutes) / 60), Math.abs(minutes) % 60];
				const long = o.timeZoneName === "long" || o.timeZoneName === "longOffset";
				add("timeZoneName", minutes === 0 ? (/utc/i.test(o.timeZone ?? "") ? (long ? "Coordinated Universal Time" : "UTC") : "GMT") : `GMT${minutes < 0 ? "-" : "+"}${long ? pad(h) : h}${m > 0 || long ? `:${pad(m)}` : ""}`);
			}
			return parts;
		}
		_date(d, add, parts) {
			const o = this._o;
			const [y, m, day] = [d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()];
			const year = o.year === undefined ? "" : o.year === "2-digit" ? pad(((y % 100) + 100) % 100) : String(y);
			const dayText = o.day === undefined ? "" : o.day === "2-digit" ? pad(day) : String(day);
			const us = /^en(-(US|CA|PH))?$/.test(this._locale) || languageOf(this._locale) !== "en" && NUMERIC[languageOf(this._locale)] === undefined;
			const worded = o.month === "long" || o.month === "short" || o.month === "narrow";
			let more = false;
			if (o.weekday !== undefined) {
				const name = DAYS[d.getUTCDay()];
				add("weekday", o.weekday === "long" ? name : name.slice(0, o.weekday === "narrow" ? 1 : 3));
				more = true;
			}
			if (worded) {
				const month = o.month === "long" ? MONTHS[m] : MONTHS[m].slice(0, o.month === "narrow" ? 1 : 3);
				if (more) add("literal", us || (o.weekday === "long" && this._locale !== "en-AU") || year !== "" ? ", " : " ");
				if (us) {
					add("month", month);
					if (dayText !== "") {
						add("literal", " ");
						add("day", dayText);
					}
					if (year !== "") {
						add("literal", dayText !== "" ? ", " : " ");
						add("year", year);
					}
				} else {
					if (dayText !== "") {
						add("day", dayText);
						add("literal", " ");
					}
					add("month", month);
					if (year !== "") {
						add("literal", " ");
						add("year", year);
					}
				}
				return;
			}
			const month = o.month === undefined ? "" : o.month === "2-digit" ? pad(m + 1) : String(m + 1);
			if (month === "" && dayText === "" && year === "") return;
			if (us && more && month === "" && year === "") {
				parts.unshift({ type: "day", value: dayText }, { type: "literal", value: " " });
				return;
			}
			if (more) add("literal", ", ");
			const pattern = NUMERIC[this._locale] ?? (this._locale === "en" ? NUMERIC["en-US"] : (NUMERIC[languageOf(this._locale)] ?? NUMERIC["en-US"]));
			let gap = "";
			let any = false;
			for (const [, field, after] of pattern.matchAll(/(y|mm?|dd?)([^ymd]*)/g)) {
				const [type, value] = field === "y" ? ["year", year] : field[0] === "m" ? ["month", month] : ["day", dayText];
				if (value === "") continue;
				if (any) add("literal", gap);
				// Two digits where the locale writes them, in a whole date.
				add(type, field.length === 2 && month !== "" && dayText !== "" && (year !== "" || this._locale !== "en-AU") ? pad(value) : value);
				any = true;
				gap = after;
			}
			if (any && pattern.endsWith(".") && dayText !== "") add("literal", ".");
		}
		_time(d, add) {
			const o = this._o;
			const [h, m, s] = [d.getUTCHours(), d.getUTCMinutes(), d.getUTCSeconds()];
			let any = false;
			const colon = () => any && add("literal", DOTTED.has(languageOf(this._locale)) ? "." : ":");
			if (o.hour !== undefined) {
				const n = o.twelve ? h % 12 || 12 : h;
				const two = o.hour === "2-digit" || (!o.twelve && !["es", "it", "fi", "cs", "sk", "ja", "zh"].includes(languageOf(this._locale)));
				add("hour", two ? pad(n) : n);
				any = true;
			}
			if (o.minute !== undefined) {
				colon();
				add("minute", any || o.second !== undefined || o.minute === "2-digit" && o.hour !== undefined ? pad(m) : m);
				any = true;
			}
			if (o.second !== undefined) {
				colon();
				add("second", any ? pad(s) : s);
				any = true;
				if (o.fractionalSecondDigits !== undefined) {
					add("literal", ".");
					add("fractionalSecond", pad(d.getUTCMilliseconds(), 3).slice(0, o.fractionalSecondDigits));
				}
			}
			if (o.hour !== undefined && o.twelve) {
				add("literal", " ");
				add("dayPeriod", o.halves[h < 12 ? 0 : 1]);
			}
		}
		formatRange(a, b) {
			const [from, to] = [this.format(a), this.format(b)];
			return from === to ? from : `${from} – ${to}`;
		}
	}
	const replace = (proto, name, value) => Object.defineProperty(proto, name, { value, writable: true, configurable: true });
	const dates = { toLocaleString: ["any", "all"], toLocaleDateString: ["date", "date"], toLocaleTimeString: ["time", "time"] };
	for (const [name, [needs, defaults]] of Object.entries(dates))
		replace(Date.prototype, name, {
			[name](locales, options) {
				if (Number.isNaN(this.getTime())) return "Invalid Date";
				const o = { ...options };
				// A date's fields always show in a date, and a clock's in a time.
				const has = (fields) => fields.some((k) => o[k] !== undefined);
				if (o.dateStyle === undefined && o.timeStyle === undefined) {
					if (needs === "date" && !has(DATE_FIELDS)) Object.assign(o, { year: "numeric", month: "numeric", day: "numeric" });
					if (needs === "time" && !has(TIME_FIELDS)) Object.assign(o, { hour: "numeric", minute: "2-digit", second: "2-digit" });
				}
				return new DateTimeFormat(locales, o, "any", defaults).format(this);
			},
		}[name]);
	replace(Number.prototype, "toLocaleString", function toLocaleString(locales, options) {
		return new NumberFormat(locales, options).format(Number(this));
	});
	replace(BigInt.prototype, "toLocaleString", function toLocaleString(locales, options) {
		return new NumberFormat(locales, options).format(BigInt(this));
	});

	const BRIEF = { second: ["sec.", "s"], minute: ["min.", "min"], hour: ["hr.", "h"], week: ["wk.", "w"], month: ["mo.", "mo"], quarter: ["qtr.", "q"], year: ["yr.", "y"] };
	class RelativeTimeFormat extends Formatter {
		constructor(locales, options = {}) {
			super(locales);
			Object.defineProperty(this, "_o", { value: { numeric: options?.numeric ?? "always", style: options?.style ?? "long" } });
		}
		resolvedOptions() {
			return { locale: this._locale, style: this._o.style, numeric: this._o.numeric, numberingSystem: "latn" };
		}
		format(value, unit) {
			return this.formatToParts(value, unit).map((p) => p.value).join("");
		}
		formatToParts(value, unit) {
			const v = Number(value);
			const u = String(unit).replace(/s$/, "");
			if (!["second", "minute", "hour", "day", "week", "month", "quarter", "year"].includes(u)) throw new RangeError(`Invalid unit argument for format() '${unit}'`);
			if (!Number.isFinite(v)) throw new RangeError("Invalid time value");
			const { numeric, style } = this._o;
			const past = v < 0 || Object.is(v, -0);
			if (numeric === "auto") {
				const word = v === 0 ? { day: "today", second: "now" }[u] ?? `this ${style === "long" || u === "hour" || u === "minute" ? u : BRIEF[u][0]}` : Math.abs(v) !== 1 || u === "second" || u === "minute" || u === "hour" ? undefined : u === "day" ? (past ? "yesterday" : "tomorrow") : `${past ? "last" : "next"} ${style === "long" ? u : (BRIEF[u]?.[0] ?? u)}`;
				if (word !== undefined) return [{ type: "literal", value: word }];
			}
			const n = Math.abs(v);
			const count = new NumberFormat(this._locale).formatToParts(n).map((p) => ({ ...p, unit: u }));
			const brief = style === "long" ? undefined : u === "quarter" && style === "short" && n !== 1 ? "qtrs." : BRIEF[u]?.[style === "short" ? 0 : 1];
			const label = brief === undefined ? ` ${u}${n === 1 ? "" : "s"}` : style === "short" ? ` ${brief}` : brief;
			return past ? [...count, { type: "literal", value: `${label} ago` }] : [{ type: "literal", value: "in " }, ...count, { type: "literal", value: label }];
		}
	}

	// ---------------------------------------------------------------- collation
	// The order of the Unicode root collation: spaces, punctuation, symbols,
	// digits, letters; then accents; then lower case before upper.
	const MARKS = " _-–—,;:!¡?¿.…'‘’\"“”«»()[]{}§¶@*/\\&#%‰†‡•`´˜^¨°©®+±÷×<=>|¦~¤¢$£¥€";
	const WEIGHT = new Map();
	[...MARKS].forEach((c, i) => WEIGHT.set(c, String.fromCharCode(1 + i)));
	for (const c of "\t\n\v\f\r\u00a0\u2009\u202f\u3000") WEIGHT.set(c, "\u0001");
	for (let i = 0; i < 10; i++) WEIGHT.set(String(i), String.fromCharCode(0x100 + i));
	for (let i = 0; i < 26; i++) WEIGHT.set(String.fromCharCode(97 + i), String.fromCharCode(0x110 + i));
	// Letters that Unicode does not take apart.
	const LIKE = { ß: "ss", æ: "ae", œ: "oe", ø: "o", đ: "d", ð: "d", ł: "l", ħ: "h", ı: "i", ŧ: "t", ĸ: "q", ŋ: "ng", þ: "th" };
	const LATER = /[\p{P}\p{S}\p{Z}]/u;
	const IGNORED = /[\p{Cc}\p{Cf}]/u;
	const ACCENT = /\p{M}/u;
	// A string's key: its letters, its accents and its cases. Sorting asks for
	// the same strings again and again.
	const keep = (max) => {
		const known = new Map();
		return (s, make) => {
			let v = known.get(s);
			if (v === undefined) {
				if (known.size >= max) known.clear();
				known.set(s, (v = make(s)));
			}
			return v;
		};
	};
	const keyOf = (s, numeric, noMarks) => {
		let [base, accents, cases] = ["", "", ""];
		// Decomposed; compatibility forms (full width, ligatures) as their own.
		const text = /^[\x20-\x7e]*$/.test(s) ? s : s.normalize("NFKD");
		const chars = [...text];
		for (let i = 0; i < chars.length; i++) {
			const c = chars[i];
			if (numeric && c >= "0" && c <= "9") {
				let run = "";
				for (; i < chars.length && chars[i] >= "0" && chars[i] <= "9"; i++) if (run !== "" || chars[i] !== "0") run += chars[i];
				i--;
				base += `\u0100${String.fromCharCode(0x100 + Math.min(run.length, 0xff00))}${run}`;
				accents += "\u0001";
				cases += "0";
				continue;
			}
			if (c > "\x7e" && ACCENT.test(c)) {
				accents += c;
				continue;
			}
			const low = c.toLowerCase();
			const like = LIKE[low];
			for (const l of like ?? low) {
				let w = WEIGHT.get(l);
				if (w === undefined) {
					if (IGNORED.test(l)) continue;
					// Katakana with its hiragana; other marks before digits.
					w = l >= "ァ" && l <= "ヶ" ? String.fromCharCode(l.charCodeAt(0) - 0x60) : LATER.test(l) ? `\u00ff${l}` : l;
				}
				if (noMarks && (w < "\u0100" || w[0] === "\u00ff")) continue;
				base += w;
				accents += like !== undefined ? "\u0002" : "\u0001";
				cases += low !== c || (l >= "ァ" && l <= "ヶ") ? "1" : "0";
			}
		}
		return [base, accents, cases];
	};
	const order = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
	class Collator extends Formatter {
		constructor(locales, options = {}) {
			super(locales);
			const o = options ?? {};
			// `de-u-kn-true` asks for numbers in order too.
			const numeric = o.numeric !== undefined ? !!o.numeric : /-u-(?:.*-)?kn(?!-false)/.test(this._locale);
			const opts = { usage: o.usage ?? "sort", sensitivity: o.sensitivity ?? "variant", ignorePunctuation: !!o.ignorePunctuation, numeric, caseFirst: String(o.caseFirst ?? "false") };
			if (!["base", "accent", "case", "variant"].includes(opts.sensitivity)) throw new RangeError(`Value ${opts.sensitivity} out of range for Intl.Collator options property sensitivity`);
			Object.defineProperty(this, "_o", { value: opts });
			const known = keep(20000);
			const make = (s) => keyOf(s, numeric, opts.ignorePunctuation);
			const byCase = opts.caseFirst === "upper" ? (a, b) => order(b, a) : order;
			const { sensitivity } = opts;
			Object.defineProperty(this, "compare", {
				value: (a, b) => {
					a = String(a);
					b = String(b);
					if (a === b) return 0;
					const x = known(a, make);
					const y = known(b, make);
					return order(x[0], y[0]) || (sensitivity === "accent" || sensitivity === "variant" ? order(x[1], y[1]) : 0) || (sensitivity === "case" || sensitivity === "variant" ? byCase(x[2], y[2]) : 0);
				},
				configurable: true,
			});
		}
		resolvedOptions() {
			return { locale: this._locale, usage: this._o.usage, sensitivity: this._o.sensitivity, ignorePunctuation: this._o.ignorePunctuation, collation: "default", numeric: this._o.numeric, caseFirst: this._o.caseFirst };
		}
	}
	const collators = new Map();
	replace(String.prototype, "localeCompare", function localeCompare(that, locales, options) {
		const o = options ?? {};
		const key = `${Array.isArray(locales) ? locales[0] : locales}|${o.sensitivity}|${o.numeric}|${o.ignorePunctuation}|${o.caseFirst}`;
		let collator = collators.get(key);
		if (collator === undefined) {
			if (collators.size >= 32) collators.clear();
			collators.set(key, (collator = new Collator(locales, options)));
		}
		return collator.compare(this, that);
	});

	// ---------------------------------------------------------------- segments
	const CLUSTER = /\r\n|\p{RI}\p{RI}|\p{ExtPict}(?:\p{EMod}|\ufe0f|\u20e3|[\u{e0020}-\u{e007f}])*(?:\u200d\p{ExtPict}(?:\p{EMod}|\ufe0f)*)*\p{M}*|[\u1100-\u115f]+[\u1160-\u11a7]*[\u11a8-\u11ff]*|[^](?:\p{M}|[\u200c\u200d\ufe0e\ufe0f])*/gu;
	// Han and kana have no spaces: each character is a word there.
	const WORD = /[\p{L}\p{N}\p{M}_]+(?:['’.][\p{L}\p{N}\p{M}_]+)*/uy;
	const ALONE = /[\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}]/u;
	const SENTENCE = /[^.!?。！？\n]*[.!?。！？\n]*["'”’)\]]*\s*/gu;
	const segments = (text, granularity) => {
		const out = [];
		const add = (segment, more) => {
			out.push({ segment, index: out.length === 0 ? 0 : out.at(-1).index + out.at(-1).segment.length, input: text, ...more });
		};
		if (granularity === "grapheme") for (const [c] of text.matchAll(CLUSTER)) add(c);
		else if (granularity === "sentence") {
			for (const [s] of text.matchAll(SENTENCE)) if (s !== "") add(s);
		} else
			for (let i = 0; i < text.length; ) {
				const c = String.fromCodePoint(text.codePointAt(i));
				WORD.lastIndex = i;
				let word = ALONE.test(c) ? c : WORD.exec(text)?.[0];
				if (word !== undefined && word !== c) {
					const at = [...word].findIndex((x) => ALONE.test(x));
					if (at > 0) word = [...word].slice(0, at).join("");
				}
				const text1 = word ?? (/\s/.test(c) ? /^\s+/.exec(text.slice(i))[0] : c);
				add(text1, { isWordLike: word !== undefined });
				i += text1.length;
			}
		return out;
	};
	class Segmenter extends Formatter {
		constructor(locales, options = {}) {
			super(locales);
			const granularity = options?.granularity ?? "grapheme";
			if (!["grapheme", "word", "sentence"].includes(granularity)) throw new RangeError(`Value ${granularity} out of range for Intl.Segmenter options property granularity`);
			Object.defineProperty(this, "_granularity", { value: granularity });
		}
		resolvedOptions() {
			return { locale: this._locale, granularity: this._granularity };
		}
		segment(input) {
			const text = String(input);
			let list;
			const all = () => (list ??= segments(text, this._granularity));
			return {
				[Symbol.iterator]: () => all().map((s) => ({ ...s }))[Symbol.iterator](),
				containing(at = 0) {
					const i = Math.trunc(Number(at) || 0);
					return all().find((s) => i >= s.index && i < s.index + s.segment.length);
				},
			};
		}
	}

	// ---------------------------------------------------------------- names, plurals, lists
	const LANGUAGES = "af Afrikaans|am Amharic|ar Arabic|az Azerbaijani|be Belarusian|bg Bulgarian|bn Bangla|bs Bosnian|ca Catalan|cs Czech|cy Welsh|da Danish|de German|el Greek|en English|es Spanish|et Estonian|eu Basque|fa Persian|fi Finnish|fil Filipino|fr French|ga Irish|gl Galician|gu Gujarati|he Hebrew|hi Hindi|hr Croatian|hu Hungarian|hy Armenian|id Indonesian|is Icelandic|it Italian|ja Japanese|ka Georgian|kk Kazakh|km Khmer|kn Kannada|ko Korean|ku Kurdish|ky Kyrgyz|la Latin|lb Luxembourgish|lo Lao|lt Lithuanian|lv Latvian|mk Macedonian|ml Malayalam|mn Mongolian|mr Marathi|ms Malay|my Burmese|nb Norwegian Bokmål|ne Nepali|nl Dutch|nn Norwegian Nynorsk|no Norwegian|pa Punjabi|pl Polish|ps Pashto|pt Portuguese|ro Romanian|ru Russian|si Sinhala|sk Slovak|sl Slovenian|so Somali|sq Albanian|sr Serbian|sv Swedish|sw Swahili|ta Tamil|te Telugu|th Thai|tl Filipino|tr Turkish|uk Ukrainian|ur Urdu|uz Uzbek|vi Vietnamese|xh Xhosa|yi Yiddish|yo Yoruba|yue Cantonese|zh Chinese|zu Zulu";
	// ISO 639-2 codes, which TIDAL's and file tags use, by their short form.
	const LONG_CODES = "ara ar|bul bg|cat ca|ces cs|cze cs|dan da|deu de|ger de|ell el|gre el|eng en|spa es|est et|fas fa|per fa|fin fi|fra fr|fre fr|heb he|hin hi|hrv hr|hun hu|ind id|isl is|ice is|ita it|jpn ja|kor ko|lav lv|lit lt|msa ms|may ms|nld nl|dut nl|nob nb|nno nn|nor no|pol pl|por pt|ron ro|rum ro|rus ru|slk sk|slo sk|slv sl|srp sr|swe sv|tam ta|tel te|tha th|tur tr|ukr uk|urd ur|vie vi|zho zh|chi zh";
	const REGIONS = "AE United Arab Emirates|AR Argentina|AT Austria|AU Australia|BE Belgium|BG Bulgaria|BR Brazil|CA Canada|CH Switzerland|CL Chile|CN China|CO Colombia|CY Cyprus|CZ Czechia|DE Germany|DK Denmark|EE Estonia|EG Egypt|ES Spain|FI Finland|FR France|GB United Kingdom|GR Greece|HK Hong Kong SAR China|HR Croatia|HU Hungary|ID Indonesia|IE Ireland|IL Israel|IN India|IS Iceland|IT Italy|JM Jamaica|JP Japan|KR South Korea|LT Lithuania|LU Luxembourg|LV Latvia|MA Morocco|MX Mexico|MY Malaysia|NG Nigeria|NL Netherlands|NO Norway|NZ New Zealand|PE Peru|PH Philippines|PL Poland|PT Portugal|RO Romania|RS Serbia|RU Russia|SA Saudi Arabia|SE Sweden|SG Singapore|SI Slovenia|SK Slovakia|TH Thailand|TR Türkiye|TW Taiwan|UA Ukraine|US United States|UY Uruguay|VN Vietnam|ZA South Africa";
	const SCRIPTS = { Hans: "Simplified", Hant: "Traditional", Latn: "Latin", Cyrl: "Cyrillic" };
	const CURRENCIES = "AUD Australian Dollar|BRL Brazilian Real|CAD Canadian Dollar|CHF Swiss Franc|CNY Chinese Yuan|DKK Danish Krone|EUR Euro|GBP British Pound|INR Indian Rupee|JPY Japanese Yen|KRW South Korean Won|MXN Mexican Peso|NOK Norwegian Krone|NZD New Zealand Dollar|PLN Polish Zloty|SEK Swedish Krona|USD US Dollar";
	const table = (text) => {
		let made;
		return (code) => (made ??= new Map(text.split("|").map((e) => [e.slice(0, e.indexOf(" ")), e.slice(e.indexOf(" ") + 1)]))).get(code);
	};
	const [languageName, shortCode, regionName, currencyName] = [LANGUAGES, LONG_CODES, REGIONS, CURRENCIES].map(table);
	class DisplayNames extends Formatter {
		constructor(locales, options) {
			super(locales);
			if (options?.type === undefined) throw new TypeError("Required option \"type\" must not be undefined");
			Object.defineProperty(this, "_o", { value: { style: "long", fallback: "code", ...options } });
		}
		resolvedOptions() {
			return { locale: this._locale, ...this._o };
		}
		of(code) {
			const { type, fallback } = this._o;
			const s = String(code);
			let name;
			if (type === "language") {
				const [first, ...rest] = canonical(s).split("-");
				const base = shortCode(first) ?? first;
				name = languageName(base);
				if (name !== undefined && rest.length > 0) name = { "en-US": "American English", "en-GB": "British English", "zh-Hans": "Simplified Chinese", "zh-Hant": "Traditional Chinese", "pt-BR": "Brazilian Portuguese", "pt-PT": "European Portuguese", "es-ES": "European Spanish", "fr-CA": "Canadian French", "fr-CH": "Swiss French", "en-AU": "Australian English", "en-CA": "Canadian English", "es-MX": "Mexican Spanish", "de-AT": "Austrian German", "de-CH": "Swiss High German" }[[base, ...rest].join("-")] ?? `${name} (${rest.map((r) => regionName(r) ?? SCRIPTS[r] ?? r).join(", ")})`;
			} else if (type === "region") {
				if (!/^([A-Za-z]{2}|\d{3})$/.test(s)) throw new RangeError("Invalid argument to Intl.DisplayNames.prototype.of");
				name = regionName(s.toUpperCase());
			} else if (type === "currency") name = currencyName(s.toUpperCase());
			else if (type === "script") name = SCRIPTS[s];
			return name ?? (fallback === "none" ? undefined : type === "language" ? s : s.toUpperCase());
		}
	}
	class PluralRules extends Formatter {
		constructor(locales, options = {}) {
			super(locales);
			Object.defineProperty(this, "_o", { value: { type: options?.type ?? "cardinal" } });
		}
		resolvedOptions() {
			return { locale: this._locale, type: this._o.type, pluralCategories: this._o.type === "ordinal" ? ["few", "one", "two", "other"] : ["one", "other"] };
		}
		select(value) {
			const n = Math.abs(Number(value));
			if (this._o.type !== "ordinal") return n === 1 ? "one" : "other";
			const [ten, hundred] = [n % 10, n % 100];
			return ten === 1 && hundred !== 11 ? "one" : ten === 2 && hundred !== 12 ? "two" : ten === 3 && hundred !== 13 ? "few" : "other";
		}
	}
	class ListFormat extends Formatter {
		constructor(locales, options = {}) {
			super(locales);
			Object.defineProperty(this, "_o", { value: { type: options?.type ?? "conjunction", style: options?.style ?? "long" } });
		}
		resolvedOptions() {
			return { locale: this._locale, ...this._o };
		}
		formatToParts(list) {
			const items = [...(list ?? [])];
			const { type, style } = this._o;
			const word = type === "disjunction" ? "or" : type === "unit" ? "" : style === "long" ? "and" : style === "short" ? "&" : "";
			const comma = type === "unit" && style === "narrow" ? " " : ", ";
			const parts = [];
			items.forEach((value, i) => {
				if (typeof value !== "string") throw new TypeError("Iterable yielded a non-String value");
				const last = i === items.length - 1;
				if (i > 0) parts.push({ type: "literal", value: !last || word === "" ? comma : items.length === 2 ? ` ${word} ` : `, ${word} ` });
				parts.push({ type: "element", value });
			});
			return parts;
		}
		format(list) {
			return this.formatToParts(list).map((p) => p.value).join("");
		}
	}

	class Locale {
		constructor(tag) {
			this.baseName = canonical(tag);
			const [language, ...rest] = this.baseName.split("-");
			this.language = language;
			this.script = rest.find((r) => r.length === 4);
			this.region = rest.find((r) => r.length === 2 || /^\d{3}$/.test(r));
		}
		toString() {
			return this.baseName;
		}
	}
	const all = { NumberFormat, DateTimeFormat, RelativeTimeFormat, Collator, Segmenter, DisplayNames, PluralRules, ListFormat, Locale };
	for (const [name, C] of Object.entries(all)) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: `Intl.${name}`, configurable: true });
	// These three are also called without `new`.
	for (const name of ["NumberFormat", "DateTimeFormat", "Collator"]) {
		const C = all[name];
		all[name] = new Proxy(C, { apply: (_target, _self, [locales, options]) => new C(locales, options), construct: (_target, [locales, options]) => new C(locales, options) });
		C.prototype.constructor = all[name];
	}
	g.Intl = Object.defineProperty(
		{
			...all,
			getCanonicalLocales: canonicals,
			supportedValuesOf: (key) => (key === "currency" ? CURRENCIES.split("|").map((c) => c.slice(0, 3)) : key === "unit" ? Object.keys(UNITS).sort() : key === "calendar" ? ["gregory"] : key === "numberingSystem" ? ["latn"] : []),
		},
		Symbol.toStringTag,
		{ value: "Intl", configurable: true },
	);
})();
