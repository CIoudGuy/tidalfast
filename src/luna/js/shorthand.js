// What a CSS shorthand says of one of its longhands: `padding: 4px 8px` of
// `padding-left`. A style declaration keeps its properties as they were
// written, so a script that reads the longhand asks here.
"use strict";
(() => {
	const L = globalThis.__lunaInternal;
	const SIDES = ["top", "right", "bottom", "left"];
	const CORNERS = ["top-left", "top-right", "bottom-right", "bottom-left"];
	const LINE = /^(none|hidden|dotted|dashed|solid|double|groove|ridge|inset|outset|auto)$/i;
	const WIDTH = /^(thin|medium|thick|[+.\d]|calc\(|min\(|max\(|clamp\()/i;
	const TIME = /^[+-]?[\d.]+m?s$/i;
	const EASING = /^(linear|ease|ease-in|ease-out|ease-in-out|step-start|step-end|(cubic-bezier|steps|linear)\(.*\))$/i;
	// Splits at `by` (a space or a comma) outside parentheses and quotes.
	const split = (text, by) => {
		const out = [];
		let depth = 0;
		let quote = "";
		let cur = "";
		for (const c of text) {
			if (quote !== "") quote = c === quote ? "" : quote;
			else if (c === '"' || c === "'") quote = c;
			else if (c === "(") depth++;
			else if (c === ")") depth--;
			else if (depth === 0 && (by === "," ? c === "," : c === " " || c === "\t" || c === "\n")) {
				if (cur.trim() !== "") out.push(cur.trim());
				cur = "";
				continue;
			}
			cur += c;
		}
		if (cur.trim() !== "") out.push(cur.trim());
		return out;
	};
	const words = (v) => split(v, " ");
	// One value of up to four, as `margin` gives its sides.
	const side = (v, i) => {
		const w = words(v);
		return w.length === 0 || w.length > 4 ? undefined : (w[i] ?? w[i === 3 ? 1 : 0] ?? w[0]);
	};
	const line = (v, part) => {
		const w = words(v);
		if (part === "style") return w.find((x) => LINE.test(x)) ?? "none";
		if (part === "width") return w.find((x) => WIDTH.test(x)) ?? "medium";
		return w.find((x) => !LINE.test(x) && !WIDTH.test(x)) ?? "currentcolor";
	};
	const list = (v, read) => split(v, ",").map((layer) => read(words(layer))).join(", ");
	const transition = (part) => (v) =>
		list(v, (w) => {
			const times = w.filter((x) => TIME.test(x));
			if (part === "duration") return times[0] ?? "0s";
			if (part === "delay") return times[1] ?? "0s";
			if (part === "timing-function") return w.find((x) => EASING.test(x)) ?? "ease";
			return w.find((x) => !TIME.test(x) && !EASING.test(x) && !/^(normal|allow-discrete)$/i.test(x)) ?? "all";
		});
	const ANIMATION = {
		"iteration-count": [/^(infinite|[\d.]+)$/i, "1"],
		direction: [/^(normal|reverse|alternate|alternate-reverse)$/i, "normal"],
		"fill-mode": [/^(none|forwards|backwards|both)$/i, "none"],
		"play-state": [/^(running|paused)$/i, "running"],
	};
	const animation = (part) => (v) =>
		list(v, (w) => {
			const times = w.filter((x) => TIME.test(x));
			if (part === "duration") return times[0] ?? "0s";
			if (part === "delay") return times[1] ?? "0s";
			if (part === "timing-function") return w.find((x) => EASING.test(x)) ?? "ease";
			if (part !== "name") return w.find((x) => ANIMATION[part][0].test(x)) ?? ANIMATION[part][1];
			return w.find((x) => !TIME.test(x) && !EASING.test(x) && !Object.values(ANIMATION).some(([re]) => re.test(x))) ?? "none";
		});
	const flex = (part) => (v) => {
		if (/^none$/i.test(v)) return { grow: "0", shrink: "0", basis: "auto" }[part];
		if (/^auto$/i.test(v)) return { grow: "1", shrink: "1", basis: "auto" }[part];
		if (/^initial$/i.test(v)) return { grow: "0", shrink: "1", basis: "auto" }[part];
		const w = words(v);
		const numbers = w.filter((x) => /^[\d.]+$/.test(x));
		if (part === "grow") return numbers[0] ?? "1";
		if (part === "shrink") return numbers[1] ?? "1";
		return w.find((x) => !/^[\d.]+$/.test(x)) ?? "0%";
	};
	const FONT = /^((?:(?:normal|italic|oblique|small-caps|bold|bolder|lighter|[1-9]\d{0,3}|(?:ultra-|extra-|semi-)?(?:condensed|expanded))\s+)*)([^\s/]+)(?:\s*\/\s*(\S+))?\s+(.+)$/i;
	const font = (part) => (v) => {
		const m = FONT.exec(v);
		if (m === null) return undefined;
		if (part === "size") return m[2];
		if (part === "line") return m[3] ?? "normal";
		if (part === "family") return m[4];
		const lead = words(m[1]);
		return lead.find((x) => (part === "weight" ? /^(bold|bolder|lighter|\d+)$/i : /^(italic|oblique)$/i).test(x)) ?? (part === "weight" ? "400" : "normal");
	};
	const pair = (i) => (v) => {
		const w = words(v);
		return w.length > 2 ? undefined : (w[i] ?? w[0]);
	};
	// longhand -> [[shorthand, what it says], …]
	const FROM = new Map();
	const from = (longhand, shorthand, read) => FROM.set(longhand, [...(FROM.get(longhand) ?? []), [shorthand, read]]);
	SIDES.forEach((s, i) => {
		for (const box of ["margin", "padding", "scroll-margin", "scroll-padding"]) from(`${box}-${s}`, box, (v) => side(v, i));
		from(s, "inset", (v) => side(v, i));
		for (const box of ["margin", "padding"]) from(`${box}-${s}`, `${box}-${i % 2 === 0 ? "block" : "inline"}`, pair(i === 0 || i === 3 ? 0 : 1));
		for (const part of ["width", "style", "color"]) {
			from(`border-${s}-${part}`, "border", (v) => line(v, part));
			from(`border-${s}-${part}`, `border-${part}`, (v) => side(v, i));
			from(`border-${s}-${part}`, `border-${s}`, (v) => line(v, part));
		}
		from(`border-${s}`, "border", (v) => v);
	});
	for (const part of ["width", "style", "color"]) {
		from(`border-${part}`, "border", (v) => line(v, part));
		from(`outline-${part}`, "outline", (v) => line(v, part));
	}
	CORNERS.forEach((c, i) =>
		from(`border-${c}-radius`, "border-radius", (v) => {
			const [x, y] = v.split("/");
			const [a, b] = [side(x, i), y === undefined ? undefined : side(y, i)];
			return b === undefined || a === b ? a : `${a} ${b}`;
		}),
	);
	["row", "column"].forEach((d, i) => from(`${d}-gap`, "gap", pair(i)));
	["x", "y"].forEach((d, i) => {
		from(`overflow-${d}`, "overflow", pair(i));
		from(`overscroll-behavior-${d}`, "overscroll-behavior", pair(i));
	});
	["align", "justify"].forEach((d, i) => ["content", "items", "self"].forEach((what) => from(`${d}-${what}`, `place-${what}`, pair(i))));
	for (const part of ["grow", "shrink", "basis"]) from(`flex-${part}`, "flex", flex(part));
	from("flex-wrap", "flex-flow", (v) => words(v).find((x) => /wrap/i.test(x)) ?? "nowrap");
	from("flex-direction", "flex-flow", (v) => words(v).find((x) => !/wrap/i.test(x)) ?? "row");
	for (const part of ["property", "duration", "delay", "timing-function"]) from(`transition-${part}`, "transition", transition(part));
	for (const part of ["name", "duration", "delay", "timing-function", ...Object.keys(ANIMATION)]) from(`animation-${part}`, "animation", animation(part));
	for (const part of ["size", "family", "weight", "style"]) from(`font-${part}`, "font", font(part));
	from("line-height", "font", font("line"));
	const DECORATION = /^(none|underline|overline|line-through|blink)$/i;
	const DRAWN = /^(solid|double|dotted|dashed|wavy)$/i;
	from("text-decoration-line", "text-decoration", (v) => words(v).filter((x) => DECORATION.test(x)).join(" ") || "none");
	from("text-decoration-style", "text-decoration", (v) => words(v).find((x) => DRAWN.test(x)) ?? "solid");
	from("text-decoration-color", "text-decoration", (v) => words(v).find((x) => !DECORATION.test(x) && !DRAWN.test(x) && !WIDTH.test(x)) ?? "currentcolor");
	from("list-style-type", "list-style", (v) => words(v).find((x) => !/^(inside|outside|url\(.*)$/i.test(x)) ?? "disc");

	const WIDE = /^(inherit|initial|unset|revert|revert-layer)$/i;
	// `key`'s value in the declarations `m` (name -> { value }) by the last
	// shorthand there that sets it; undefined when none does.
	L.longhand = (m, key) => {
		const all = FROM.get(key);
		if (all === undefined) return undefined;
		let best;
		if (all.length === 1) best = m.has(all[0][0]) ? all[0] : undefined;
		else for (const name of m.keys()) best = all.find((a) => a[0] === name) ?? best;
		if (best === undefined) return undefined;
		const { value } = m.get(best[0]);
		// What a variable holds is not known here.
		return /var\(/i.test(value) ? undefined : WIDE.test(value) ? value : best[1](value);
	};
})();
