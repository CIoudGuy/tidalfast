// Pictures and sound for plugins: <canvas> 2D contexts and Path2D, a
// WebGL2 context that records what it draws, Image/<img> loading,
// createImageBitmap, and Web Audio (AudioContext, AnalyserNode, channel
// splitters, media stream sources) fed by a tap on Tidalfast's output.
// The document also gets a <video> in <head> standing in for TIDAL's
// player element: its state follows playback and it fires the media
// events TIDAL's element would.
//
// Pixels live on the native side (src/luna/canvas.rs, `__canvas`); paths
// are sent there in device space. A canvas publishes what it shows after
// the animation frame that drew on it, and the UI draws it
// (src/ui/luna_canvas.rs).
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = g.__canvas;
	const WC = g.__webcodecs;
	const M = (L.media = {});
	const activeAnimations = new Set();
	const inWorker = !!g.__lunaWorker;
	const isHtmlImg = (v) => typeof g.HTMLImageElement === "function" && v instanceof g.HTMLImageElement;
	const isHtmlCanvas = (v) => typeof g.HTMLCanvasElement === "function" && v instanceof g.HTMLCanvasElement;
	const TAU = Math.PI * 2;
	const reg = typeof g.FinalizationRegistry === "function" ? new g.FinalizationRegistry((id) => N.free(id)) : null;
	const wcReg = typeof g.FinalizationRegistry === "function" && WC ? new g.FinalizationRegistry((id) => WC.close(id)) : null;
	const domErr = (msg, name) => new (g.DOMException ?? Error)(msg, name);

	// ---------------------------------------------------------------- colours
	const NAMED = {
		aliceblue: "f0f8ff", antiquewhite: "faebd7", aqua: "00ffff", aquamarine: "7fffd4", azure: "f0ffff", beige: "f5f5dc", bisque: "ffe4c4", black: "000000", blanchedalmond: "ffebcd", blue: "0000ff", blueviolet: "8a2be2", brown: "a52a2a", burlywood: "deb887", cadetblue: "5f9ea0", chartreuse: "7fff00", chocolate: "d2691e",
		coral: "ff7f50", cornflowerblue: "6495ed", cornsilk: "fff8dc", crimson: "dc143c", cyan: "00ffff", darkblue: "00008b", darkcyan: "008b8b", darkgoldenrod: "b8860b", darkgray: "a9a9a9", darkgreen: "006400", darkgrey: "a9a9a9", darkkhaki: "bdb76b", darkmagenta: "8b008b", darkolivegreen: "556b2f", darkorange: "ff8c00", darkorchid: "9932cc",
		darkred: "8b0000", darksalmon: "e9967a", darkseagreen: "8fbc8f", darkslateblue: "483d8b", darkslategray: "2f4f4f", darkslategrey: "2f4f4f", darkturquoise: "00ced1", darkviolet: "9400d3", deeppink: "ff1493", deepskyblue: "00bfff", dimgray: "696969", dimgrey: "696969", dodgerblue: "1e90ff", firebrick: "b22222", floralwhite: "fffaf0", forestgreen: "228b22",
		fuchsia: "ff00ff", gainsboro: "dcdcdc", ghostwhite: "f8f8ff", gold: "ffd700", goldenrod: "daa520", gray: "808080", green: "008000", greenyellow: "adff2f", grey: "808080", honeydew: "f0fff0", hotpink: "ff69b4", indianred: "cd5c5c", indigo: "4b0082", ivory: "fffff0", khaki: "f0e68c", lavender: "e6e6fa",
		lavenderblush: "fff0f5", lawngreen: "7cfc00", lemonchiffon: "fffacd", lightblue: "add8e6", lightcoral: "f08080", lightcyan: "e0ffff", lightgoldenrodyellow: "fafad2", lightgray: "d3d3d3", lightgreen: "90ee90", lightgrey: "d3d3d3", lightpink: "ffb6c1", lightsalmon: "ffa07a", lightseagreen: "20b2aa", lightskyblue: "87cefa", lightslategray: "778899", lightslategrey: "778899",
		lightsteelblue: "b0c4de", lightyellow: "ffffe0", lime: "00ff00", limegreen: "32cd32", linen: "faf0e6", magenta: "ff00ff", maroon: "800000", mediumaquamarine: "66cdaa", mediumblue: "0000cd", mediumorchid: "ba55d3", mediumpurple: "9370db", mediumseagreen: "3cb371", mediumslateblue: "7b68ee", mediumspringgreen: "00fa9a", mediumturquoise: "48d1cc", mediumvioletred: "c71585",
		midnightblue: "191970", mintcream: "f5fffa", mistyrose: "ffe4e1", moccasin: "ffe4b5", navajowhite: "ffdead", navy: "000080", oldlace: "fdf5e6", olive: "808000", olivedrab: "6b8e23", orange: "ffa500", orangered: "ff4500", orchid: "da70d6", palegoldenrod: "eee8aa", palegreen: "98fb98", paleturquoise: "afeeee", palevioletred: "db7093",
		papayawhip: "ffefd5", peachpuff: "ffdab9", peru: "cd853f", pink: "ffc0cb", plum: "dda0dd", powderblue: "b0e0e6", purple: "800080", rebeccapurple: "663399", red: "ff0000", rosybrown: "bc8f8f", royalblue: "4169e1", saddlebrown: "8b4513", salmon: "fa8072", sandybrown: "f4a460", seagreen: "2e8b57", seashell: "fff5ee",
		sienna: "a0522d", silver: "c0c0c0", skyblue: "87ceeb", slateblue: "6a5acd", slategray: "708090", slategrey: "708090", snow: "fffafa", springgreen: "00ff7f", steelblue: "4682b4", tan: "d2b48c", teal: "008080", thistle: "d8bfd8", tomato: "ff6347", turquoise: "40e0d0", violet: "ee82ee", wheat: "f5deb3",
		white: "ffffff", whitesmoke: "f5f5f5", yellow: "ffff00", yellowgreen: "9acd32",
	};
	const CSS_NUM_RE = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/;
	const clamp01 = (x) => (x < 0 ? 0 : x > 1 ? 1 : x);
	const num = (s, max) => {
		s = s.trim();
		if (s === "none") return 0;
		if (s.endsWith("%")) {
			const n = s.slice(0, -1);
			return CSS_NUM_RE.test(n) ? (parseFloat(n) / 100) * max : NaN;
		}
		return CSS_NUM_RE.test(s) ? parseFloat(s) : NaN;
	};
	const hue = (s) => {
		s = s.trim();
		if (s === "none") return 0;
		let mul = 1;
		if (s.endsWith("turn")) {
			mul = 360;
			s = s.slice(0, -4);
		} else if (s.endsWith("grad")) {
			mul = 0.9;
			s = s.slice(0, -4);
		} else if (s.endsWith("rad")) {
			mul = 180 / Math.PI;
			s = s.slice(0, -3);
		} else if (s.endsWith("deg")) {
			s = s.slice(0, -3);
		}
		return CSS_NUM_RE.test(s) ? parseFloat(s) * mul : NaN;
	};
	const hsl = (h, s, l) => {
		h = (((h % 360) + 360) % 360) / 360;
		const f = (n) => {
			const k = (n + h * 12) % 12;
			return l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
		};
		return [f(0), f(8), f(4)];
	};
	const hwbToRgb = (h, w, b) => {
		if (w + b >= 1) {
			const gr = w / (w + b);
			return [gr, gr, gr];
		}
		const rgb = hsl(h, 1, 0.5);
		const f = 1 - w - b;
		return [rgb[0] * f + w, rgb[1] * f + w, rgb[2] * f + w];
	};
	const rgbToHsl = (r, g, b) => {
		const max = Math.max(r, g, b);
		const min = Math.min(r, g, b);
		const d = max - min;
		const l = (max + min) / 2;
		if (d === 0) return [NaN, 0, l];
		const s = d / (1 - Math.abs(2 * l - 1));
		const h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
		return [h * 60, s, l];
	};
	const rgbToHwb = (r, g, b) => {
		const max = Math.max(r, g, b);
		const min = Math.min(r, g, b);
		const d = max - min;
		const w = min;
		const bl = 1 - max;
		if (d === 0) return [NaN, w, bl];
		const h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
		return [h * 60, w, bl];
	};
	const srgbToLin = (c) => {
		const a = Math.abs(c);
		return a <= 0.04045 ? c / 12.92 : Math.sign(c) * Math.pow((a + 0.055) / 1.055, 2.4);
	};
	const linToSrgb = (c) => {
		const a = Math.abs(c);
		return a <= 0.0031308 ? 12.92 * c : Math.sign(c) * (1.055 * Math.pow(a, 1 / 2.4) - 0.055);
	};
	const a98ToLin = (c) => Math.sign(c) * Math.pow(Math.abs(c), 563 / 256);
	const prophotoToLin = (c) => {
		const a = Math.abs(c);
		return a <= 16 / 512 ? c / 16 : Math.sign(c) * Math.pow(a, 1.8);
	};
	const REC2020_A = 1.09929682680944;
	const REC2020_B = 0.018053968510807;
	const rec2020ToLin = (c) => {
		const a = Math.abs(c);
		return a < REC2020_B * 4.5 ? c / 4.5 : Math.sign(c) * Math.pow((a + REC2020_A - 1) / REC2020_A, 1 / 0.45);
	};
	const mat3 = (m, v) => [
		m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
		m[3] * v[0] + m[4] * v[1] + m[5] * v[2],
		m[6] * v[0] + m[7] * v[1] + m[8] * v[2],
	];
	// CSS Color 4 exact color-space conversion matrices (Bradford D50/D65).
	const M_D50_TO_D65 = [
		0.9554734527042182, -0.023098536874261423, 0.0632593086610217,
		-0.028369706963208136, 1.0099954580058226, 0.021041398966943008,
		0.012314001688319899, -0.020507696433477912, 1.3303659366080753,
	];
	const M_D65_TO_D50 = [
		1.0479298208405488, 0.022946793341019088, -0.05019222954313557,
		0.029627815688159344, 0.990434484573249, -0.01707382502938514,
		-0.009243058152591178, 0.015055144896577895, 0.7518742899580008,
	];
	const M_XYZ65_TO_LIN_SRGB = [
		3.2409699419045226, -1.537383177570094, -0.4986107602930034,
		-0.9692436362808796, 1.8759675015077202, 0.04155505740717559,
		0.05563007969699366, -0.20397695888897652, 1.0569715142428786,
	];
	const M_LIN_SRGB_TO_XYZ65 = [
		0.41239079926595934, 0.357584339383878, 0.1804807884018343,
		0.21263900587151027, 0.715168678767756, 0.07219231536073371,
		0.01933081871559182, 0.11919477979462598, 0.9505321522496607,
	];
	const M_LIN_P3_TO_XYZ65 = [
		0.4865709486482162, 0.26566769316909306, 0.1982172852343625,
		0.2289745640697488, 0.6917385218365064, 0.079286914093745,
		0.0, 0.04511338185890264, 1.043944368900976,
	];
	const M_LIN_A98_TO_XYZ65 = [
		0.5766690429101305, 0.1855582379065463, 0.1882286462349947,
		0.29734497525053605, 0.6273635662554661, 0.07529145849399788,
		0.02703136138641234, 0.07068885253582723, 0.9913375368376388,
	];
	const M_LIN_PROPHOTO_TO_XYZ50 = [
		0.7977604896723027, 0.13518583717574031, 0.0313493495815248,
		0.2880711282292934, 0.7118432178101014, 0.00008565396060525902,
		0.0, 0.0, 0.8251046025104601,
	];
	const M_LIN_REC2020_TO_XYZ65 = [
		0.6369580483012914, 0.14461690358620832, 0.1688809751641721,
		0.2627002120112671, 0.6779980715188708, 0.05930171646986196,
		0.0, 0.028072693049087428, 1.060985057710791,
	];
	const LAB_E = 216 / 24389;
	const LAB_K = 24389 / 27;
	const D50 = [0.3457 / 0.3585, 1.0, (1 - 0.3457 - 0.3585) / 0.3585];
	const oklabToLinSrgb = (L, a, b) => {
		const l_ = L + 0.3963377774 * a + 0.2158037573 * b;
		const m_ = L - 0.1055613458 * a - 0.0638541728 * b;
		const s_ = L - 0.0894841775 * a - 1.2914855480 * b;
		const l = l_ * l_ * l_;
		const m = m_ * m_ * m_;
		const s = s_ * s_ * s_;
		return [
			4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
			-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
			-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
		];
	};
	const linSrgbToOklab = (r, g, b) => {
		const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
		const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
		const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
		return [
			0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
			1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
			0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
		];
	};
	const labToXyz50 = (L, a, b) => {
		const f1 = (L + 16) / 116;
		const f0 = a / 500 + f1;
		const f2 = f1 - b / 200;
		const f0c = f0 * f0 * f0;
		const f2c = f2 * f2 * f2;
		const x = f0c > LAB_E ? f0c : (116 * f0 - 16) / LAB_K;
		const y = L > LAB_K * LAB_E ? Math.pow((L + 16) / 116, 3) : L / LAB_K;
		const z = f2c > LAB_E ? f2c : (116 * f2 - 16) / LAB_K;
		return [x * D50[0], y * D50[1], z * D50[2]];
	};
	const xyz50ToLab = (X, Y, Z) => {
		const f = (t) => (t > LAB_E ? Math.cbrt(t) : (LAB_K * t + 16) / 116);
		const fx = f(X / D50[0]);
		const fy = f(Y / D50[1]);
		const fz = f(Z / D50[2]);
		return [116 * fy - 16, 500 * (fx - fy), 200 * (fy - fz)];
	};
	const linSrgbToSrgb = (v) => [clamp01(linToSrgb(v[0])), clamp01(linToSrgb(v[1])), clamp01(linToSrgb(v[2]))];
	const xyz65ToSrgb = (xyz) => linSrgbToSrgb(mat3(M_XYZ65_TO_LIN_SRGB, xyz));
	const xyz50ToSrgb = (xyz) => xyz65ToSrgb(mat3(M_D50_TO_D65, xyz));
	const srgbToXyz65 = (r, g, b) => mat3(M_LIN_SRGB_TO_XYZ65, [srgbToLin(r), srgbToLin(g), srgbToLin(b)]);
	const srgbToXyz50 = (r, g, b) => mat3(M_D65_TO_D50, srgbToXyz65(r, g, b));
	const splitColorArgs = (inner, allowComma) => {
		const slashParts = inner.split("/");
		if (slashParts.length > 2) return null;
		const left = slashParts[0].trim();
		const alphaStr = slashParts.length === 2 ? slashParts[1].trim() : null;
		if (slashParts.length === 2 && !alphaStr) return null;
		let chans;
		if (left.includes(",")) {
			if (!allowComma || alphaStr !== null) return null;
			chans = left.split(",").map((x) => x.trim());
			if (chans.some((x) => !x) || (chans.length !== 3 && chans.length !== 4)) return null;
			if (chans.length === 4) return { chans: chans.slice(0, 3), alpha: chans[3] };
			return { chans, alpha: null };
		}
		chans = left.split(/\s+/).filter(Boolean);
		return { chans, alpha: alphaStr };
	};
	const splitTopLevel = (s, sep) => {
		const out = [];
		let depth = 0;
		let start = 0;
		for (let i = 0; i < s.length; i++) {
			const ch = s[i];
			if (ch === "(") depth++;
			else if (ch === ")") depth--;
			else if (ch === sep && depth === 0) {
				out.push(s.slice(start, i).trim());
				start = i + 1;
			}
		}
		if (depth !== 0) return null;
		out.push(s.slice(start).trim());
		return out;
	};
	// Tokenise a `color-mix()` component (`rgb(0, 0, 0)87%` splits at `)`).
	const mixTokens = (s) => {
		const out = [];
		let i = 0;
		while (i < s.length) {
			while (i < s.length && /\s/.test(s[i])) i++;
			if (i >= s.length) break;
			const start = i;
			let depth = 0;
			while (i < s.length) {
				const ch = s[i];
				if (ch === "(") {
					depth++;
					i++;
				} else if (ch === ")") {
					depth--;
					i++;
					if (depth === 0) break;
				} else if (depth === 0 && /\s/.test(ch)) {
					break;
				} else {
					i++;
				}
			}
			out.push(s.slice(start, i));
		}
		return out;
	};
	const parseMixSide = (part, depth) => {
		const toks = mixTokens(part);
		if (!toks.length || toks.length > 2) return null;
		let pct = null;
		let colStr = null;
		for (const tok of toks) {
			if (tok.endsWith("%") && CSS_NUM_RE.test(tok.slice(0, -1))) {
				if (pct !== null) return null;
				pct = parseFloat(tok.slice(0, -1));
			} else if (colStr === null) {
				colStr = tok;
			} else {
				return null;
			}
		}
		if (!colStr) return null;
		const c = parseColorUncached(colStr, depth + 1);
		if (!c) return null;
		return { c, pct };
	};
	const MIX_SPACES = {
		srgb: {
			to: (r, g, b) => [r, g, b],
			from: (v) => [clamp01(v[0]), clamp01(v[1]), clamp01(v[2])],
			hueAt: -1,
		},
		"srgb-linear": {
			to: (r, g, b) => [srgbToLin(r), srgbToLin(g), srgbToLin(b)],
			from: linSrgbToSrgb,
			hueAt: -1,
		},
		lab: {
			to: (r, g, b) => xyz50ToLab(...srgbToXyz50(r, g, b)),
			from: (v) => xyz50ToSrgb(labToXyz50(v[0], v[1], v[2])),
			hueAt: -1,
		},
		oklab: {
			to: (r, g, b) => linSrgbToOklab(srgbToLin(r), srgbToLin(g), srgbToLin(b)),
			from: (v) => linSrgbToSrgb(oklabToLinSrgb(v[0], v[1], v[2])),
			hueAt: -1,
		},
		xyz: {
			to: srgbToXyz65,
			from: xyz65ToSrgb,
			hueAt: -1,
		},
		"xyz-d65": {
			to: srgbToXyz65,
			from: xyz65ToSrgb,
			hueAt: -1,
		},
		"xyz-d50": {
			to: srgbToXyz50,
			from: xyz50ToSrgb,
			hueAt: -1,
		},
		hsl: {
			to: rgbToHsl,
			from: (v) => hsl(v[0], clamp01(v[1]), clamp01(v[2])),
			hueAt: 0,
		},
		hwb: {
			to: rgbToHwb,
			from: (v) => hwbToRgb(v[0], v[1], v[2]),
			hueAt: 0,
		},
		lch: {
			to: (r, g, b) => {
				const [L, a, bb] = xyz50ToLab(...srgbToXyz50(r, g, b));
				const C = Math.hypot(a, bb);
				return [L, C, C < 1e-4 ? NaN : (((Math.atan2(bb, a) * 180) / Math.PI) + 360) % 360];
			},
			from: (v) => {
				const rad = (v[2] * Math.PI) / 180;
				return xyz50ToSrgb(labToXyz50(v[0], v[1] * Math.cos(rad), v[1] * Math.sin(rad)));
			},
			hueAt: 2,
		},
		oklch: {
			to: (r, g, b) => {
				const [L, a, bb] = linSrgbToOklab(srgbToLin(r), srgbToLin(g), srgbToLin(b));
				const C = Math.hypot(a, bb);
				return [L, C, C < 1e-6 ? NaN : (((Math.atan2(bb, a) * 180) / Math.PI) + 360) % 360];
			},
			from: (v) => {
				const rad = (v[2] * Math.PI) / 180;
				return linSrgbToSrgb(oklabToLinSrgb(v[0], v[1] * Math.cos(rad), v[1] * Math.sin(rad)));
			},
			hueAt: 2,
		},
	};
	const parseColorMix = (inner, depth) => {
		if (depth > 8) return null;
		const parts = splitTopLevel(inner, ",");
		if (!parts || parts.length !== 3) return null;
		const head = parts[0].split(/\s+/).filter(Boolean);
		if (head[0] !== "in" || head.length < 2) return null;
		const spaceName = head[1];
		const spec = MIX_SPACES[spaceName];
		if (!spec) return null;
		let hueMethod = "shorter";
		if (head.length === 4 && head[3] === "hue") {
			if (spec.hueAt < 0) return null;
			if (!/^(shorter|longer|increasing|decreasing)$/.test(head[2])) return null;
			hueMethod = head[2];
		} else if (head.length !== 2) {
			return null;
		}
		const sa = parseMixSide(parts[1], depth);
		const sb = parseMixSide(parts[2], depth);
		if (!sa || !sb) return null;
		let p1 = sa.pct;
		let p2 = sb.pct;
		if (p1 === null && p2 === null) {
			p1 = 50;
			p2 = 50;
		} else if (p1 === null) {
			p1 = 100 - p2;
		} else if (p2 === null) {
			p2 = 100 - p1;
		}
		if (p1 < 0 || p2 < 0 || p1 > 100 || p2 > 100) return null;
		const sum = p1 + p2;
		if (sum <= 0) return null;
		const alphaMult = sum < 100 ? sum / 100 : 1;
		const wa = p1 / sum;
		const wb = p2 / sum;
		const aA = sa.c[3];
		const aB = sb.c[3];
		const a = aA * wa + aB * wb;
		if (a <= 0) return [0, 0, 0, 0];
		const x = spec.to(sa.c[0], sa.c[1], sa.c[2]);
		const y = spec.to(sb.c[0], sb.c[1], sb.c[2]);
		const out = [0, 0, 0];
		const hi = spec.hueAt;
		if (hi >= 0) {
			let h1 = x[hi];
			let h2 = y[hi];
			if (Number.isNaN(h1) && Number.isNaN(h2)) out[hi] = 0;
			else if (Number.isNaN(h1)) out[hi] = h2;
			else if (Number.isNaN(h2)) out[hi] = h1;
			else {
				h1 = ((h1 % 360) + 360) % 360;
				h2 = ((h2 % 360) + 360) % 360;
				const diff = h2 - h1;
				if (hueMethod === "shorter") {
					if (diff > 180) h1 += 360;
					else if (diff < -180) h2 += 360;
				} else if (hueMethod === "longer") {
					if (diff > 0 && diff < 180) h1 += 360;
					else if (diff > -180 && diff <= 0) h2 += 360;
				} else if (hueMethod === "increasing") {
					if (h2 < h1) h2 += 360;
				} else if (hueMethod === "decreasing") {
					if (h1 < h2) h1 += 360;
				}
				out[hi] = h1 * wa + h2 * wb;
			}
		}
		for (let i = 0; i < 3; i++) {
			if (i === hi) continue;
			out[i] = (x[i] * aA * wa + y[i] * aB * wb) / a;
		}
		const rgb = spec.from(out);
		return [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2]), clamp01(a * alphaMult)];
	};
	const colorCache = new Map();
	// Fast path for comma-separated `rgba(r,g,b,a)` / `rgb(r,g,b)` without
	// regex or cache churn (hot in per-frame canvas gradient stops).
	const parseRgbFast = (s) => {
		const isA = s.startsWith("rgba(");
		if (!isA && !s.startsWith("rgb(")) return undefined;
		const end = s.length - 1;
		if (s.charCodeAt(end) !== 41) return undefined;
		const start = isA ? 5 : 4;
		const c1 = s.indexOf(",", start);
		if (c1 < 0) return undefined;
		const c2 = s.indexOf(",", c1 + 1);
		if (c2 < 0) return undefined;
		const c3 = s.indexOf(",", c2 + 1);
		if (isA && c3 < 0) return undefined;
		if (c3 >= 0 && s.indexOf(",", c3 + 1) >= 0) return undefined;
		const s0 = s.slice(start, c1);
		const s1 = s.slice(c1 + 1, c2);
		const s2 = s.slice(c2 + 1, c3 >= 0 ? c3 : end);
		if (s0.includes("%") || s1.includes("%") || s2.includes("%") || s2.includes("/")) return undefined;
		if (!s0.trim() || !s1.trim() || !s2.trim()) return undefined;
		const r = +s0;
		const gg = +s1;
		const b = +s2;
		let a = 1;
		if (c3 >= 0) {
			const s3 = s.slice(c3 + 1, end);
			if (s3.includes("%") || !s3.trim()) return undefined;
			a = +s3;
		}
		if (Number.isNaN(r) || Number.isNaN(gg) || Number.isNaN(b) || Number.isNaN(a)) return undefined;
		return [
			Math.max(0, Math.min(255, r)) / 255,
			Math.max(0, Math.min(255, gg)) / 255,
			Math.max(0, Math.min(255, b)) / 255,
			Math.max(0, Math.min(1, a)),
		];
	};
	// A CSS colour as [r, g, b, a] in 0..1, or null.
	const parseColor = (v) => {
		const key = String(v);
		const fast = parseRgbFast(key);
		if (fast !== undefined) return fast;
		let c = colorCache.get(key);
		if (c !== undefined) return c;
		c = parseColorUncached(key.trim().toLowerCase(), 0);
		if (colorCache.size > 512) colorCache.clear();
		colorCache.set(key, c);
		return c;
	};
	const parseColorUncached = (s, depth = 0) => {
		if (s === "transparent") return [0, 0, 0, 0];
		if (s === "currentcolor") return [0, 0, 0, 1];
		if (NAMED[s]) s = "#" + NAMED[s];
		if (s[0] === "#") {
			let h = s.slice(1);
			if (!/^[0-9a-f]+$/.test(h)) return null;
			if (h.length === 3 || h.length === 4) h = [...h].map((x) => x + x).join("");
			if (h.length !== 6 && h.length !== 8) return null;
			const p = (i) => parseInt(h.slice(i, i + 2), 16) / 255;
			return [p(0), p(2), p(4), h.length === 8 ? p(6) : 1];
		}
		const m = /^(rgba?|hsla?|hwba?|oklab|oklch|lab|lch|color-mix|color)\(([\s\S]*)\)$/.exec(s);
		if (!m) return null;
		const fn = m[1];
		const inner = m[2].trim();
		if (fn === "color-mix") return parseColorMix(inner, depth);
		if (fn === "color") {
			const sp = splitColorArgs(inner, false);
			if (!sp || sp.chans.length !== 4) return null;
			const space = sp.chans[0];
			const c0 = num(sp.chans[1], 1);
			const c1 = num(sp.chans[2], 1);
			const c2 = num(sp.chans[3], 1);
			const a = sp.alpha !== null ? clamp01(num(sp.alpha, 1)) : 1;
			if ([c0, c1, c2, a].some(Number.isNaN)) return null;
			let rgb;
			if (space === "srgb") rgb = [clamp01(c0), clamp01(c1), clamp01(c2)];
			else if (space === "srgb-linear") rgb = linSrgbToSrgb([c0, c1, c2]);
			else if (space === "display-p3") rgb = xyz65ToSrgb(mat3(M_LIN_P3_TO_XYZ65, [srgbToLin(c0), srgbToLin(c1), srgbToLin(c2)]));
			else if (space === "a98-rgb") rgb = xyz65ToSrgb(mat3(M_LIN_A98_TO_XYZ65, [a98ToLin(c0), a98ToLin(c1), a98ToLin(c2)]));
			else if (space === "prophoto-rgb") rgb = xyz50ToSrgb(mat3(M_LIN_PROPHOTO_TO_XYZ50, [prophotoToLin(c0), prophotoToLin(c1), prophotoToLin(c2)]));
			else if (space === "rec2020") rgb = xyz65ToSrgb(mat3(M_LIN_REC2020_TO_XYZ65, [rec2020ToLin(c0), rec2020ToLin(c1), rec2020ToLin(c2)]));
			else if (space === "xyz" || space === "xyz-d65") rgb = xyz65ToSrgb([c0, c1, c2]);
			else if (space === "xyz-d50") rgb = xyz50ToSrgb([c0, c1, c2]);
			else return null;
			return [rgb[0], rgb[1], rgb[2], a];
		}
		const allowComma = fn === "rgb" || fn === "rgba" || fn === "hsl" || fn === "hsla";
		const sp = splitColorArgs(inner, allowComma);
		if (!sp || sp.chans.length !== 3) return null;
		const a = sp.alpha !== null ? clamp01(num(sp.alpha, 1)) : 1;
		if (Number.isNaN(a)) return null;
		const p = sp.chans;
		if (fn === "rgb" || fn === "rgba") {
			const r = clamp01(num(p[0], 255) / 255);
			const gg = clamp01(num(p[1], 255) / 255);
			const b = clamp01(num(p[2], 255) / 255);
			return [r, gg, b].some(Number.isNaN) ? null : [r, gg, b, a];
		}
		if (fn === "hsl" || fn === "hsla") {
			const h = hue(p[0]);
			const sat = clamp01(num(p[1], 100) / 100);
			const lig = clamp01(num(p[2], 100) / 100);
			if ([h, sat, lig].some(Number.isNaN)) return null;
			const rgb = hsl(h, sat, lig);
			return [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2]), a];
		}
		if (fn === "hwb" || fn === "hwba") {
			const h = hue(p[0]);
			const w = clamp01(num(p[1], 100) / 100);
			const bl = clamp01(num(p[2], 100) / 100);
			if ([h, w, bl].some(Number.isNaN)) return null;
			const rgb = hwbToRgb(h, w, bl);
			return [clamp01(rgb[0]), clamp01(rgb[1]), clamp01(rgb[2]), a];
		}
		if (fn === "oklab") {
			const L = clamp01(num(p[0], 1));
			const ca = num(p[1], 0.4);
			const cb = num(p[2], 0.4);
			if ([L, ca, cb].some(Number.isNaN)) return null;
			const rgb = linSrgbToSrgb(oklabToLinSrgb(L, ca, cb));
			return [rgb[0], rgb[1], rgb[2], a];
		}
		if (fn === "oklch") {
			const L = clamp01(num(p[0], 1));
			const C = Math.max(0, num(p[1], 0.4));
			const H = hue(p[2]);
			if ([L, C, H].some(Number.isNaN)) return null;
			const rad = (H * Math.PI) / 180;
			const rgb = linSrgbToSrgb(oklabToLinSrgb(L, C * Math.cos(rad), C * Math.sin(rad)));
			return [rgb[0], rgb[1], rgb[2], a];
		}
		if (fn === "lab") {
			const L = Math.max(0, Math.min(100, num(p[0], 100)));
			const ca = num(p[1], 125);
			const cb = num(p[2], 125);
			if ([L, ca, cb].some(Number.isNaN)) return null;
			const rgb = xyz50ToSrgb(labToXyz50(L, ca, cb));
			return [rgb[0], rgb[1], rgb[2], a];
		}
		if (fn === "lch") {
			const L = Math.max(0, Math.min(100, num(p[0], 100)));
			const C = Math.max(0, num(p[1], 150));
			const H = hue(p[2]);
			if ([L, C, H].some(Number.isNaN)) return null;
			const rad = (H * Math.PI) / 180;
			const rgb = xyz50ToSrgb(labToXyz50(L, C * Math.cos(rad), C * Math.sin(rad)));
			return [rgb[0], rgb[1], rgb[2], a];
		}
		return null;
	};
	M.parseColor = parseColor;
	const colorString = (c) => {
		const h = (x) => Math.round(x * 255).toString(16).padStart(2, "0");
		return c[3] >= 1 ? `#${h(c[0])}${h(c[1])}${h(c[2])}` : `rgba(${Math.round(c[0] * 255)}, ${Math.round(c[1] * 255)}, ${Math.round(c[2] * 255)}, ${+c[3].toFixed(3)})`;
	};

	// ---------------------------------------------------------------- matrices
	// [a, b, c, d, e, f]: x' = a x + c y + e, y' = b x + d y + f.
	const mul = (m, n) => [m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3], m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]];
	const ID = [1, 0, 0, 1, 0, 0];
	const finite = (...v) => v.every(Number.isFinite);

	// ---------------------------------------------------------------- paths
	// Ops (numbers): 0 moveTo x y, 1 lineTo x y, 2 quadTo cx cy x y,
	// 3 cubicTo c1x c1y c2x c2y x y, 4 close. Points go through `m` (the
	// context's transform, or none for Path2D) as they are added; the
	// current point is kept in the caller's coordinates.
	class PathRec {
		constructor() {
			this.ops = [];
			this.has = false;
			this.cx = this.cy = this.sx = this.sy = 0;
		}
		pt(m, x, y) {
			return m ? [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]] : [x, y];
		}
		move(m, x, y) {
			if (!finite(x, y)) return;
			const [a, b] = this.pt(m, x, y);
			this.ops.push(0, a, b);
			this.has = true;
			this.cx = this.sx = x;
			this.cy = this.sy = y;
		}
		ensure(m, x, y) {
			if (!this.has) this.move(m, x, y);
		}
		line(m, x, y) {
			if (!finite(x, y)) return;
			if (!this.has) return this.move(m, x, y);
			const [a, b] = this.pt(m, x, y);
			this.ops.push(1, a, b);
			this.cx = x;
			this.cy = y;
		}
		quad(m, cx, cy, x, y) {
			if (!finite(cx, cy, x, y)) return;
			this.ensure(m, cx, cy);
			const [a, b] = this.pt(m, cx, cy);
			const [c, d] = this.pt(m, x, y);
			this.ops.push(2, a, b, c, d);
			this.cx = x;
			this.cy = y;
		}
		cubic(m, c1x, c1y, c2x, c2y, x, y) {
			if (!finite(c1x, c1y, c2x, c2y, x, y)) return;
			this.ensure(m, c1x, c1y);
			const [a, b] = this.pt(m, c1x, c1y);
			const [c, d] = this.pt(m, c2x, c2y);
			const [e, f] = this.pt(m, x, y);
			this.ops.push(3, a, b, c, d, e, f);
			this.cx = x;
			this.cy = y;
		}
		close() {
			if (!this.has) return;
			this.ops.push(4);
			this.cx = this.sx;
			this.cy = this.sy;
		}
		rect(m, x, y, w, h) {
			if (!finite(x, y, w, h)) return;
			this.move(m, x, y);
			this.line(m, x + w, y);
			this.line(m, x + w, y + h);
			this.line(m, x, y + h);
			this.close();
			this.move(m, x, y);
		}
		// Elliptical arc as cubic segments of at most a quarter turn.
		ellipse(m, x, y, rx, ry, rot, a0, a1, ccw) {
			if (!finite(x, y, rx, ry, rot, a0, a1)) return;
			if (rx < 0 || ry < 0) throw domErr("The radius provided is negative.", "IndexSizeError");
			let sweep = a1 - a0;
			if (!ccw) sweep = sweep >= TAU ? TAU : ((sweep % TAU) + TAU) % TAU;
			else sweep = -sweep >= TAU ? -TAU : -((((-sweep) % TAU) + TAU) % TAU);
			const cr = Math.cos(rot),
				sr = Math.sin(rot);
			const at = (t) => {
				const ex = rx * Math.cos(t),
					ey = ry * Math.sin(t);
				return [x + ex * cr - ey * sr, y + ex * sr + ey * cr];
			};
			const d = (t) => {
				const ex = -rx * Math.sin(t),
					ey = ry * Math.cos(t);
				return [ex * cr - ey * sr, ex * sr + ey * cr];
			};
			const [sx, sy] = at(a0);
			if (this.has) this.line(m, sx, sy);
			else this.move(m, sx, sy);
			const n = Math.max(1, Math.ceil(Math.abs(sweep) / (Math.PI / 2) - 1e-9));
			const step = sweep / n;
			const k = (4 / 3) * Math.tan(step / 4);
			let t = a0;
			for (let i = 0; i < n; i++) {
				const t2 = t + step;
				const [p0x, p0y] = at(t),
					[p1x, p1y] = at(t2),
					[d0x, d0y] = d(t),
					[d1x, d1y] = d(t2);
				this.cubic(m, p0x + k * d0x, p0y + k * d0y, p1x - k * d1x, p1y - k * d1y, p1x, p1y);
				t = t2;
			}
		}
		arcTo(m, x1, y1, x2, y2, r) {
			if (!finite(x1, y1, x2, y2, r)) return;
			if (r < 0) throw domErr("The radius provided is negative.", "IndexSizeError");
			if (!this.has) return this.move(m, x1, y1);
			const x0 = this.cx,
				y0 = this.cy;
			const v1x = x0 - x1,
				v1y = y0 - y1,
				v2x = x2 - x1,
				v2y = y2 - y1;
			const l1 = Math.hypot(v1x, v1y),
				l2 = Math.hypot(v2x, v2y);
			const cross = v1x * v2y - v1y * v2x;
			if (r === 0 || l1 === 0 || l2 === 0 || Math.abs(cross) < 1e-9) return this.line(m, x1, y1);
			const cos = (v1x * v2x + v1y * v2y) / (l1 * l2);
			const angle = Math.acos(Math.max(-1, Math.min(1, cos)));
			const dist = r / Math.tan(angle / 2);
			const t1x = x1 + (v1x / l1) * dist,
				t1y = y1 + (v1y / l1) * dist,
				t2x = x1 + (v2x / l2) * dist,
				t2y = y1 + (v2y / l2) * dist;
			// The centre is along the bisector, r / sin(angle/2) from the corner.
			const bx = v1x / l1 + v2x / l2,
				by = v1y / l1 + v2y / l2;
			const bl = Math.hypot(bx, by);
			const cd = r / Math.sin(angle / 2);
			const ccx = x1 + (bx / bl) * cd,
				ccy = y1 + (by / bl) * cd;
			const a0 = Math.atan2(t1y - ccy, t1x - ccx),
				a1 = Math.atan2(t2y - ccy, t2x - ccx);
			this.line(m, t1x, t1y);
			this.ellipse(m, ccx, ccy, r, r, 0, a0, a1, cross > 0);
		}
		roundRect(m, x, y, w, h, radii) {
			if (!finite(x, y, w, h)) return;
			let r = radii === undefined ? [0] : Array.isArray(radii) || (radii && typeof radii === "object" && typeof radii.length === "number") ? [...radii] : [radii];
			r = r.map((v) => (typeof v === "object" && v ? [+v.x || 0, +v.y || 0] : [+v || 0, +v || 0]));
			if (r.length < 1 || r.length > 4) throw domErr("Bad radii", "RangeError");
			const [tl, tr, br, bl] = r.length === 1 ? [r[0], r[0], r[0], r[0]] : r.length === 2 ? [r[0], r[1], r[0], r[1]] : r.length === 3 ? [r[0], r[1], r[2], r[1]] : r;
			// Scale down radii that overlap (as the spec does).
			const aw = Math.abs(w),
				ah = Math.abs(h);
			const f = Math.min(1, aw / (tl[0] + tr[0] || 1), aw / (bl[0] + br[0] || 1), ah / (tl[1] + bl[1] || 1), ah / (tr[1] + br[1] || 1));
			const s = (p) => [p[0] * f, p[1] * f];
			const [a, b, c, d] = [s(tl), s(tr), s(br), s(bl)];
			const sx = Math.sign(w) || 1,
				sy = Math.sign(h) || 1;
			this.move(m, x + a[0] * sx, y);
			this.line(m, x + w - b[0] * sx, y);
			if (b[0] && b[1]) this.ellipse(m, x + w - b[0] * sx, y + b[1] * sy, b[0], b[1], 0, -Math.PI / 2, 0, false);
			this.line(m, x + w, y + h - c[1] * sy);
			if (c[0] && c[1]) this.ellipse(m, x + w - c[0] * sx, y + h - c[1] * sy, c[0], c[1], 0, 0, Math.PI / 2, false);
			this.line(m, x + d[0] * sx, y + h);
			if (d[0] && d[1]) this.ellipse(m, x + d[0] * sx, y + h - d[1] * sy, d[0], d[1], 0, Math.PI / 2, Math.PI, false);
			this.line(m, x, y + a[1] * sy);
			if (a[0] && a[1]) this.ellipse(m, x + a[0] * sx, y + a[1] * sy, a[0], a[1], 0, Math.PI, Math.PI * 1.5, false);
			this.close();
			this.move(m, x, y);
		}
	}
	// Ops through matrix `m` (Path2D drawn by a context).
	const mapOps = (ops, m) => {
		const out = new Float32Array(ops.length);
		for (let i = 0; i < ops.length; ) {
			const op = ops[i];
			out[i] = op;
			const n = op === 0 || op === 1 ? 2 : op === 2 ? 4 : op === 3 ? 6 : 0;
			for (let k = 0; k < n; k += 2) {
				const x = ops[i + 1 + k],
					y = ops[i + 2 + k];
				out[i + 1 + k] = m[0] * x + m[2] * y + m[4];
				out[i + 2 + k] = m[1] * x + m[3] * y + m[5];
			}
			i += 1 + n;
		}
		return out.buffer;
	};

	// SVG path data (for `new Path2D("M ...")`).
	const svgPath = (p, d) => {
		const toks = String(d).match(/[a-df-z]|[-+]?(?:\d*\.\d+|\d+\.?)(?:e[-+]?\d+)?/gi) ?? [];
		let i = 0,
			cmd = "",
			x = 0,
			y = 0,
			lcx = 0,
			lcy = 0,
			lq = null;
		const n = () => parseFloat(toks[i++]);
		const more = () => i < toks.length && !/^[a-z]$/i.test(toks[i]);
		while (i < toks.length) {
			if (/^[a-z]$/i.test(toks[i])) cmd = toks[i++];
			else if (!cmd) break;
			const rel = cmd === cmd.toLowerCase();
			const C = cmd.toUpperCase();
			const ox = rel ? x : 0,
				oy = rel ? y : 0;
			let prevCubic = null;
			switch (C) {
				case "M":
					x = ox + n();
					y = oy + n();
					p.move(null, x, y);
					cmd = rel ? "l" : "L";
					break;
				case "L":
					x = ox + n();
					y = oy + n();
					p.line(null, x, y);
					break;
				case "H":
					x = ox + n();
					p.line(null, x, y);
					break;
				case "V":
					y = oy + n();
					p.line(null, x, y);
					break;
				case "C": {
					const a = ox + n(),
						b = oy + n(),
						c = ox + n(),
						e = oy + n();
					x = ox + n();
					y = oy + n();
					p.cubic(null, a, b, c, e, x, y);
					prevCubic = [c, e];
					break;
				}
				case "S": {
					const a = 2 * x - lcx,
						b = 2 * y - lcy;
					const c = ox + n(),
						e = oy + n();
					x = ox + n();
					y = oy + n();
					p.cubic(null, a, b, c, e, x, y);
					prevCubic = [c, e];
					break;
				}
				case "Q": {
					const a = ox + n(),
						b = oy + n();
					x = ox + n();
					y = oy + n();
					p.quad(null, a, b, x, y);
					lq = [a, b];
					break;
				}
				case "T": {
					const [a, b] = lq ? [2 * x - lq[0], 2 * y - lq[1]] : [x, y];
					x = ox + n();
					y = oy + n();
					p.quad(null, a, b, x, y);
					lq = [a, b];
					break;
				}
				case "A": {
					let rx = Math.abs(n()),
						ry = Math.abs(n());
					const phi = (n() * Math.PI) / 180,
						large = !!n(),
						sweep = !!n();
					const x2 = ox + n(),
						y2 = oy + n();
					if (!rx || !ry) p.line(null, x2, y2);
					else {
						const cp = Math.cos(phi),
							sp = Math.sin(phi);
						const dx = (x - x2) / 2,
							dy = (y - y2) / 2;
						const x1p = cp * dx + sp * dy,
							y1p = -sp * dx + cp * dy;
						const lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
						if (lam > 1) {
							rx *= Math.sqrt(lam);
							ry *= Math.sqrt(lam);
						}
						const num2 = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
						const den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
						let co = Math.sqrt(Math.max(0, num2 / den));
						if (large === sweep) co = -co;
						const cxp = (co * rx * y1p) / ry,
							cyp = (-co * ry * x1p) / rx;
						const cx = cp * cxp - sp * cyp + (x + x2) / 2,
							cy = sp * cxp + cp * cyp + (y + y2) / 2;
						const ang = (ux, uy, vx, vy) => Math.atan2(ux * vy - uy * vx, ux * vx + uy * vy);
						const t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry);
						let dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
						if (!sweep && dt > 0) dt -= TAU;
						if (sweep && dt < 0) dt += TAU;
						p.ellipse(null, cx, cy, rx, ry, phi, t1, t1 + dt, dt < 0);
					}
					x = x2;
					y = y2;
					break;
				}
				case "Z":
					p.close();
					x = p.cx;
					y = p.cy;
					break;
				default:
					i++;
			}
			if (C !== "Q" && C !== "T") lq = null;
			if (prevCubic) [lcx, lcy] = prevCubic;
			else [lcx, lcy] = [x, y];
			if (C === "Z" && !more()) continue;
		}
	};

	class Path2D {
		constructor(src) {
			this._p = new PathRec();
			if (src instanceof Path2D) {
				this._p.ops = src._p.ops.slice();
				Object.assign(this._p, { has: src._p.has, cx: src._p.cx, cy: src._p.cy, sx: src._p.sx, sy: src._p.sy });
			} else if (typeof src === "string") svgPath(this._p, src);
		}
		addPath(p, t) {
			if (!(p instanceof Path2D)) return;
			const m = t ? [t.a ?? 1, t.b ?? 0, t.c ?? 0, t.d ?? 1, t.e ?? 0, t.f ?? 0] : ID;
			for (const v of new Float32Array(mapOps(p._p.ops, m))) this._p.ops.push(v);
			this._p.has ||= p._p.has;
		}
		closePath() {
			this._p.close();
		}
		moveTo(x, y) {
			this._p.move(null, +x, +y);
		}
		lineTo(x, y) {
			this._p.line(null, +x, +y);
		}
		quadraticCurveTo(a, b, x, y) {
			this._p.quad(null, +a, +b, +x, +y);
		}
		bezierCurveTo(a, b, c, d, x, y) {
			this._p.cubic(null, +a, +b, +c, +d, +x, +y);
		}
		arc(x, y, r, a0, a1, ccw) {
			this._p.ellipse(null, +x, +y, +r, +r, 0, +a0, +a1, !!ccw);
		}
		ellipse(x, y, rx, ry, rot, a0, a1, ccw) {
			this._p.ellipse(null, +x, +y, +rx, +ry, +rot, +a0, +a1, !!ccw);
		}
		arcTo(a, b, c, d, r) {
			this._p.arcTo(null, +a, +b, +c, +d, +r);
		}
		rect(x, y, w, h) {
			this._p.rect(null, +x, +y, +w, +h);
		}
		roundRect(x, y, w, h, r) {
			this._p.roundRect(null, +x, +y, +w, +h, r);
		}
	}
	g.Path2D = Path2D;

	// ---------------------------------------------------------------- styles
	class CanvasGradient {
		constructor(kind, args) {
			this._kind = kind;
			this._args = args;
			this._stops = [];
		}
		addColorStop(offset, color) {
			offset = +offset;
			if (!(offset >= 0 && offset <= 1)) throw domErr("The provided value is outside the range [0, 1].", "IndexSizeError");
			const c = parseColor(color);
			if (!c) throw new SyntaxError(`'${color}' could not be parsed as a color.`);
			this._stops.push([offset, c]);
			this._stops.sort((a, b) => a[0] - b[0]);
		}
	}
	class CanvasPattern {
		constructor(src, rep) {
			this._src = src;
			this._rep = { repeat: 0, "repeat-x": 1, "repeat-y": 2, "no-repeat": 3 }[rep || "repeat"] ?? 0;
			this._m = ID;
		}
		setTransform(t) {
			this._m = t ? [t.a ?? 1, t.b ?? 0, t.c ?? 0, t.d ?? 1, t.e ?? 0, t.f ?? 0] : ID;
		}
	}
	g.CanvasGradient = CanvasGradient;
	g.CanvasPattern = CanvasPattern;
	// A fill/stroke style as numbers for the native side (see `shader` in
	// canvas.rs).
	const encodePaint = (style, alpha, m) => {
		if (style instanceof CanvasGradient) {
			const stops = style._stops;
			const n = stops.length;
			if (style._kind === "linear") {
				const out = new Float32Array(12 + n * 5);
				const a = style._args;
				out[0] = 1;
				out[1] = a[0];
				out[2] = a[1];
				out[3] = a[2];
				out[4] = a[3];
				out[5] = m[0];
				out[6] = m[1];
				out[7] = m[2];
				out[8] = m[3];
				out[9] = m[4];
				out[10] = m[5];
				out[11] = n;
				let p = 12;
				for (let i = 0; i < n; i++) {
					const st = stops[i];
					const c = st[1];
					out[p++] = st[0];
					out[p++] = c[0];
					out[p++] = c[1];
					out[p++] = c[2];
					out[p++] = c[3] * alpha;
				}
				return out.buffer;
			}
			if (style._kind === "radial") {
				const out = new Float32Array(14 + n * 5);
				const a = style._args;
				out[0] = 2;
				out[1] = a[0];
				out[2] = a[1];
				out[3] = a[2];
				out[4] = a[3];
				out[5] = a[4];
				out[6] = a[5];
				out[7] = m[0];
				out[8] = m[1];
				out[9] = m[2];
				out[10] = m[3];
				out[11] = m[4];
				out[12] = m[5];
				out[13] = n;
				let p = 14;
				for (let i = 0; i < n; i++) {
					const st = stops[i];
					const c = st[1];
					out[p++] = st[0];
					out[p++] = c[0];
					out[p++] = c[1];
					out[p++] = c[2];
					out[p++] = c[3] * alpha;
				}
				return out.buffer;
			}
			// Conic gradients are drawn as their middle colour.
			const mid = stops[n >> 1]?.[1] ?? [0, 0, 0, 0];
			const out = new Float32Array(5);
			out[0] = 0;
			out[1] = mid[0];
			out[2] = mid[1];
			out[3] = mid[2];
			out[4] = mid[3] * alpha;
			return out.buffer;
		}
		if (style instanceof CanvasPattern) {
			const id = surfOf(style._src);
			if (id == null) return new Float32Array([0, 0, 0, 0, 0]).buffer;
			const pm = mul(m, style._m);
			const out = new Float32Array(10);
			out[0] = 3;
			out[1] = id;
			out[2] = style._rep;
			out[3] = pm[0];
			out[4] = pm[1];
			out[5] = pm[2];
			out[6] = pm[3];
			out[7] = pm[4];
			out[8] = pm[5];
			out[9] = alpha;
			return out.buffer;
		}
		const c = style;
		const out = new Float32Array(5);
		out[0] = 0;
		out[1] = c[0];
		out[2] = c[1];
		out[3] = c[2];
		out[4] = c[3] * alpha;
		return out.buffer;
	};
	const rectScratch = new Float32Array(10);
	const packRect = (x, y, w, h, m) => {
		rectScratch[0] = +x;
		rectScratch[1] = +y;
		rectScratch[2] = +w;
		rectScratch[3] = +h;
		rectScratch[4] = m[0];
		rectScratch[5] = m[1];
		rectScratch[6] = m[2];
		rectScratch[7] = m[3];
		rectScratch[8] = m[4];
		rectScratch[9] = m[5];
		return rectScratch.buffer;
	};
	const COMPOSITE = ["source-over", "source-in", "source-out", "source-atop", "destination-over", "destination-in", "destination-out", "destination-atop", "lighter", "copy", "xor", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity"];

	// The native surface behind an image source, or null.
	const surfOf = (src) => {
		if (!src) return null;
		if (isHtmlImg(src)) return src._surf ?? null;
		if (isHtmlCanvas(src) || src instanceof OffscreenCanvas) {
			const ctx = src._ctx;
			return ctx instanceof CanvasRenderingContext2D ? ctx._id : null;
		}
		if (src instanceof ImageBitmap) return src._surf ?? null;
		return null;
	};
	const sizeOf = (src) => {
		if (isHtmlImg(src)) return [src._nw ?? 0, src._nh ?? 0];
		return [src?.width ?? 0, src?.height ?? 0];
	};

	// ---------------------------------------------------------------- fonts
	const parseFont = (f) => {
		const s = String(f);
		const m = /(?:^|\s)([\d.]+)(px|pt|em|rem|%)(?:\s*\/\s*\S+)?\s+(.+)$/.exec(s);
		if (!m) return null;
		let px = parseFloat(m[1]);
		if (m[2] === "pt") px *= 4 / 3;
		else if (m[2] === "rem") px *= 14;
		else if (m[2] === "em") px *= 16;
		else if (m[2] === "%") px *= 0.16;
		const pre = s.slice(0, m.index + (m[0].startsWith(" ") ? 1 : 0)).toLowerCase();
		let weight = 400;
		const w = /\b([1-9]00)\b/.exec(pre);
		if (w) weight = +w[1];
		else if (/\bbold(er)?\b/.test(pre)) weight = 700;
		else if (/\blighter\b/.test(pre)) weight = 300;
		const italic = /\b(italic|oblique)\b/.test(pre);
		return { px, weight, italic, family: m[3], text: s };
	};

	// ---------------------------------------------------------------- publishing
	// Canvases that drew since their last publish, flushed at the end of the
	// animation frame (see `runFrame` in dom.js) or on the next timer tick
	// when drawn outside rAF.
	const pending = new Set();
	let flushTimer = null;
	const flush = () => {
		if (flushTimer !== null) {
			L.clearInternal?.(flushTimer);
			flushTimer = null;
		}
		if (!pending.size) return;
		const batch = [...pending];
		pending.clear();
		for (const c of batch) {
			try {
				c._present();
			} catch (err) {
				L.reportError(err);
			}
		}
	};
	M.flush = flush;
	const schedule = (ctx) => {
		pending.add(ctx);
		if (flushTimer === null) {
			flushTimer = L.internalTimeout(flush, 0);
		}
	};

	// ---------------------------------------------------------------- 2D context
	const defaults = () => ({
		fill: [0, 0, 0, 1],
		fillStyle: "#000000",
		stroke: [0, 0, 0, 1],
		strokeStyle: "#000000",
		globalAlpha: 1,
		lineWidth: 1,
		lineCap: "butt",
		lineJoin: "miter",
		miterLimit: 10,
		dash: [],
		lineDashOffset: 0,
		font: "10px sans-serif",
		fontInfo: { px: 10, weight: 400, italic: false },
		textAlign: "start",
		textBaseline: "alphabetic",
		direction: "ltr",
		op: 0,
		globalCompositeOperation: "source-over",
		imageSmoothingEnabled: true,
		imageSmoothingQuality: "low",
		shadowBlur: 0,
		shadowColor: "rgba(0, 0, 0, 0)",
		shadowOffsetX: 0,
		shadowOffsetY: 0,
		filter: "none",
		letterSpacing: "0px",
		wordSpacing: "0px",
		fontKerning: "auto",
		m: ID,
	});
	class CanvasRenderingContext2D {
		constructor(canvas, attrs) {
			this._canvas = canvas;
			this._attrs = attrs ?? {};
			this._id = N.create(canvas.width, canvas.height);
			reg?.register(this, this._id);
			this._s = defaults();
			this._stack = [];
			this._path = new PathRec();
		}
		get canvas() {
			return this._canvas instanceof OffscreenCanvas && this._canvas._el ? this._canvas._el : this._canvas;
		}
		_resized() {
			N.resize(this._id, this._canvas.width, this._canvas.height);
			this._s = defaults();
			this._stack = [];
			this._path = new PathRec();
			this._changed();
		}
		_changed() {
			const el = this.canvas;
			if (isHtmlCanvas(el)) schedule(this);
		}
		_present() {
			N.publish(this._id);
		}
		getContextAttributes() {
			return { alpha: true, colorSpace: "srgb", desynchronized: false, willReadFrequently: false, ...this._attrs };
		}
		// state
		save() {
			this._stack.push({ ...this._s, dash: this._s.dash.slice() });
			N.save(this._id);
		}
		restore() {
			const s = this._stack.pop();
			if (!s) return;
			this._s = s;
			N.restore(this._id);
		}
		reset() {
			N.reset(this._id);
			this._s = defaults();
			this._stack = [];
			this._path = new PathRec();
			this._changed();
		}
		isContextLost() {
			return false;
		}
		// transforms
		translate(x, y) {
			if (finite(x, y)) this._s.m = mul(this._s.m, [1, 0, 0, 1, +x, +y]);
		}
		scale(x, y) {
			if (finite(x, y)) this._s.m = mul(this._s.m, [+x, 0, 0, +y, 0, 0]);
		}
		rotate(a) {
			if (!finite(a)) return;
			const c = Math.cos(a),
				s = Math.sin(a);
			this._s.m = mul(this._s.m, [c, s, -s, c, 0, 0]);
		}
		transform(a, b, c, d, e, f) {
			if (finite(a, b, c, d, e, f)) this._s.m = mul(this._s.m, [+a, +b, +c, +d, +e, +f]);
		}
		setTransform(a, b, c, d, e, f) {
			if (a === undefined) return this.resetTransform();
			if (typeof a === "object") {
				const t = a;
				this._s.m = [t.a ?? t.m11 ?? 1, t.b ?? t.m12 ?? 0, t.c ?? t.m21 ?? 0, t.d ?? t.m22 ?? 1, t.e ?? t.m41 ?? 0, t.f ?? t.m42 ?? 0];
				return;
			}
			if (finite(a, b, c, d, e, f)) this._s.m = [+a, +b, +c, +d, +e, +f];
		}
		resetTransform() {
			this._s.m = ID;
		}
		getTransform() {
			const [a, b, c, d, e, f] = this._s.m;
			return g.DOMMatrix ? new g.DOMMatrix([a, b, c, d, e, f]) : { a, b, c, d, e, f, is2D: true, isIdentity: a === 1 && b === 0 && c === 0 && d === 1 && e === 0 && f === 0 };
		}
		// styles
		get fillStyle() {
			return this._s.fillStyle;
		}
		set fillStyle(v) {
			if (v instanceof CanvasGradient || v instanceof CanvasPattern) {
				this._s.fill = v;
				this._s.fillStyle = v;
				return;
			}
			const c = parseColor(v);
			if (!c) return;
			this._s.fill = c;
			this._s.fillStyle = colorString(c);
		}
		get strokeStyle() {
			return this._s.strokeStyle;
		}
		set strokeStyle(v) {
			if (v instanceof CanvasGradient || v instanceof CanvasPattern) {
				this._s.stroke = v;
				this._s.strokeStyle = v;
				return;
			}
			const c = parseColor(v);
			if (!c) return;
			this._s.stroke = c;
			this._s.strokeStyle = colorString(c);
		}
		get globalAlpha() {
			return this._s.globalAlpha;
		}
		set globalAlpha(v) {
			v = +v;
			if (v >= 0 && v <= 1) this._s.globalAlpha = v;
		}
		get globalCompositeOperation() {
			return this._s.globalCompositeOperation;
		}
		set globalCompositeOperation(v) {
			const i = COMPOSITE.indexOf(String(v));
			if (i < 0) return;
			this._s.op = i;
			this._s.globalCompositeOperation = COMPOSITE[i];
		}
		get lineWidth() {
			return this._s.lineWidth;
		}
		set lineWidth(v) {
			v = +v;
			if (v > 0 && Number.isFinite(v)) this._s.lineWidth = v;
		}
		get miterLimit() {
			return this._s.miterLimit;
		}
		set miterLimit(v) {
			v = +v;
			if (v > 0 && Number.isFinite(v)) this._s.miterLimit = v;
		}
		get lineDashOffset() {
			return this._s.lineDashOffset;
		}
		set lineDashOffset(v) {
			if (Number.isFinite(+v)) this._s.lineDashOffset = +v;
		}
		setLineDash(a) {
			if (!a || [...a].some((x) => !(x >= 0) || !Number.isFinite(+x))) return;
			const d = [...a].map(Number);
			this._s.dash = d.length % 2 ? [...d, ...d] : d;
		}
		getLineDash() {
			return this._s.dash.slice();
		}
		get font() {
			return this._s.font;
		}
		set font(v) {
			const f = parseFont(v);
			if (!f) return;
			this._s.font = f.text;
			this._s.fontInfo = f;
		}
		createLinearGradient(x0, y0, x1, y1) {
			return new CanvasGradient("linear", [+x0, +y0, +x1, +y1]);
		}
		createRadialGradient(x0, y0, r0, x1, y1, r1) {
			if (r0 < 0 || r1 < 0) throw domErr("The radius provided is negative.", "IndexSizeError");
			return new CanvasGradient("radial", [+x0, +y0, +r0, +x1, +y1, +r1]);
		}
		createConicGradient(a, x, y) {
			return new CanvasGradient("conic", [+a, +x, +y]);
		}
		createPattern(src, rep) {
			return surfOf(src) == null && !isHtmlImg(src) ? null : new CanvasPattern(src, rep);
		}
		// paths
		beginPath() {
			this._path = new PathRec();
		}
		closePath() {
			this._path.close();
		}
		moveTo(x, y) {
			this._path.move(this._s.m, +x, +y);
		}
		lineTo(x, y) {
			this._path.line(this._s.m, +x, +y);
		}
		quadraticCurveTo(a, b, x, y) {
			this._path.quad(this._s.m, +a, +b, +x, +y);
		}
		bezierCurveTo(a, b, c, d, x, y) {
			this._path.cubic(this._s.m, +a, +b, +c, +d, +x, +y);
		}
		arc(x, y, r, a0, a1, ccw) {
			this._path.ellipse(this._s.m, +x, +y, +r, +r, 0, +a0, +a1, !!ccw);
		}
		ellipse(x, y, rx, ry, rot, a0, a1, ccw) {
			this._path.ellipse(this._s.m, +x, +y, +rx, +ry, +rot, +a0, +a1, !!ccw);
		}
		arcTo(a, b, c, d, r) {
			this._path.arcTo(this._s.m, +a, +b, +c, +d, +r);
		}
		rect(x, y, w, h) {
			this._path.rect(this._s.m, +x, +y, +w, +h);
		}
		roundRect(x, y, w, h, r) {
			this._path.roundRect(this._s.m, +x, +y, +w, +h, r);
		}
		_ops(p) {
			return p instanceof Path2D ? mapOps(p._p.ops, this._s.m) : new Float32Array(this._path.ops).buffer;
		}
		_scale() {
			const m = this._s.m;
			return Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2])) || 0;
		}
		fill(a, b) {
			const p = a instanceof Path2D ? a : null;
			const rule = (p ? b : a) === "evenodd";
			N.fill(this._id, this._ops(p), encodePaint(this._s.fill, this._s.globalAlpha, this._s.m), rule, this._s.op);
			this._changed();
		}
		stroke(p) {
			const s = this._s;
			const k = this._scale();
			const opts = [s.lineWidth * k, s.lineCap === "round" ? 1 : s.lineCap === "square" ? 2 : 0, s.lineJoin === "round" ? 1 : s.lineJoin === "bevel" ? 2 : 0, s.miterLimit, s.op, s.lineDashOffset * k, ...s.dash.map((x) => x * k)];
			N.stroke(this._id, this._ops(p instanceof Path2D ? p : null), encodePaint(s.stroke, s.globalAlpha, s.m), opts);
			this._changed();
		}
		clip(a, b) {
			const p = a instanceof Path2D ? a : null;
			N.clip(this._id, this._ops(p), (p ? b : a) === "evenodd");
		}
		isPointInPath() {
			return false;
		}
		isPointInStroke() {
			return false;
		}
		_rect(x, y, w, h) {
			const r = new PathRec();
			r.rect(this._s.m, +x, +y, +w, +h);
			return new Float32Array(r.ops).buffer;
		}
		fillRect(x, y, w, h) {
			if (!finite(x, y, w, h) || !w || !h) return;
			N.fillRect(this._id, packRect(x, y, w, h, this._s.m), encodePaint(this._s.fill, this._s.globalAlpha, this._s.m), this._s.op);
			this._changed();
		}
		strokeRect(x, y, w, h) {
			if (!finite(x, y, w, h)) return;
			const s = this._s;
			const k = this._scale();
			N.stroke(this._id, this._rect(x, y, w, h), encodePaint(s.stroke, s.globalAlpha, s.m), [s.lineWidth * k, 0, s.lineJoin === "round" ? 1 : s.lineJoin === "bevel" ? 2 : 0, s.miterLimit, s.op, 0]);
			this._changed();
		}
		clearRect(x, y, w, h) {
			if (!finite(x, y, w, h) || !w || !h) return;
			N.clearRect(this._id, packRect(x, y, w, h, this._s.m));
			this._changed();
		}
		// images
		drawImage(src, ...a) {
			if (isHtmlImg(src) && src._nw === undefined && !src._broken) return;
			const id = surfOf(src);
			const [iw, ih] = sizeOf(src);
			if (id == null || !iw || !ih) return;
			let sx = 0,
				sy = 0,
				sw = iw,
				sh = ih,
				dx,
				dy,
				dw,
				dh;
			if (a.length >= 8) [sx, sy, sw, sh, dx, dy, dw, dh] = a;
			else if (a.length >= 4) [dx, dy, dw, dh] = a;
			else {
				[dx, dy] = a;
				dw = iw;
				dh = ih;
			}
			if (!finite(sx, sy, sw, sh, dx, dy, dw, dh)) return;
			N.drawImage(this._id, [id, +sx, +sy, +sw, +sh, +dx, +dy, +dw, +dh, ...this._s.m, this._s.globalAlpha, this._s.op, this._s.imageSmoothingEnabled ? 1 : 0]);
			this._changed();
		}
		createImageData(w, h) {
			if (typeof w === "object") return new ImageData(w.width, w.height);
			return new ImageData(Math.abs(Math.floor(w)), Math.abs(Math.floor(h)));
		}
		getImageData(x, y, w, h) {
			if (!w || !h) throw domErr("The source width is 0.", "IndexSizeError");
			if (w < 0) {
				x += w;
				w = -w;
			}
			if (h < 0) {
				y += h;
				h = -h;
			}
			w = Math.floor(w);
			h = Math.floor(h);
			return new ImageData(new Uint8ClampedArray(N.getData(this._id, x, y, w, h)), w, h);
		}
		putImageData(img, dx, dy, x = 0, y = 0, w = img.width, h = img.height) {
			if (!img?.data) return;
			const d = img.data;
			const buf = d.byteOffset === 0 && d.byteLength === d.buffer.byteLength ? d.buffer : d.slice().buffer;
			N.putData(this._id, buf, [+dx, +dy, img.width, img.height, +x, +y, +w, +h]);
			this._changed();
		}
		// text
		_text(text, x, y, maxWidth, stroke) {
			const s = this._s;
			const f = s.fontInfo;
			const rtl = s.direction === "rtl";
			const align = { left: 0, center: 1, right: 2, start: rtl ? 2 : 0, end: rtl ? 0 : 2 }[s.textAlign] ?? 0;
			const base = { alphabetic: 0, top: 1, middle: 2, bottom: 3, hanging: 4, ideographic: 5 }[s.textBaseline] ?? 0;
			const str = String(text).toWellFormed().replace(/[\t\n\f\r]/g, " ");
			const k = this._scale();
			N.text(this._id, str, [+x, +y, f.px, f.weight, f.italic ? 1 : 0, align, base, maxWidth === undefined ? -1 : +maxWidth, ...s.m], encodePaint(stroke ? s.stroke : s.fill, s.globalAlpha, s.m), [stroke ? 1 : 0, s.lineWidth * k, s.op], f.family ?? "");
			this._changed();
		}
		fillText(t, x, y, mw) {
			if (finite(x, y)) this._text(t, x, y, mw, false);
		}
		strokeText(t, x, y, mw) {
			if (finite(x, y)) this._text(t, x, y, mw, true);
		}
		measureText(t) {
			const f = this._s.fontInfo;
			// A title made shorter until it fits may end in half an emoji.
			const [w, asc, desc] = N.measure(String(t).toWellFormed(), f.px, f.weight, f.family ?? "");
			return { width: w, actualBoundingBoxLeft: 0, actualBoundingBoxRight: w, actualBoundingBoxAscent: asc, actualBoundingBoxDescent: desc, fontBoundingBoxAscent: asc, fontBoundingBoxDescent: desc, emHeightAscent: asc, emHeightDescent: desc, hangingBaseline: asc * 0.8, alphabeticBaseline: 0, ideographicBaseline: -desc };
		}
		drawFocusIfNeeded() {}
		scrollPathIntoView() {}
	}
	for (const k of ["lineCap", "lineJoin", "textAlign", "textBaseline", "direction", "imageSmoothingEnabled", "imageSmoothingQuality", "shadowBlur", "shadowColor", "shadowOffsetX", "shadowOffsetY", "filter", "letterSpacing", "wordSpacing", "fontKerning", "fontStretch", "fontVariantCaps", "textRendering"])
		Object.defineProperty(CanvasRenderingContext2D.prototype, k, {
			get() {
				return this._s[k];
			},
			set(v) {
				this._s[k] = v;
			},
			configurable: true,
		});
	g.CanvasRenderingContext2D = CanvasRenderingContext2D;
	g.OffscreenCanvasRenderingContext2D = CanvasRenderingContext2D;

	// ---------------------------------------------------------------- WebGL2
	// Records state and draw calls; each frame's draws go to the UI, which
	// replays them with OpenGL. Queries answer optimistically (shaders
	// compile, programs link). Textures keep their pixels on the Rust side;
	// draws into a framebuffer name its colour texture, and the UI keeps
	// those as real GL framebuffers. Depth/stencil attachments, 3D textures
	// and blits are not supported.
	const GL = {
		DEPTH_BUFFER_BIT: 0x100, STENCIL_BUFFER_BIT: 0x400, COLOR_BUFFER_BIT: 0x4000, POINTS: 0, LINES: 1, LINE_LOOP: 2, LINE_STRIP: 3, TRIANGLES: 4, TRIANGLE_STRIP: 5, TRIANGLE_FAN: 6,
		ZERO: 0, ONE: 1, SRC_COLOR: 0x300, ONE_MINUS_SRC_COLOR: 0x301, SRC_ALPHA: 0x302, ONE_MINUS_SRC_ALPHA: 0x303, DST_ALPHA: 0x304, ONE_MINUS_DST_ALPHA: 0x305, DST_COLOR: 0x306, ONE_MINUS_DST_COLOR: 0x307, SRC_ALPHA_SATURATE: 0x308,
		CONSTANT_COLOR: 0x8001, ONE_MINUS_CONSTANT_COLOR: 0x8002, CONSTANT_ALPHA: 0x8003, ONE_MINUS_CONSTANT_ALPHA: 0x8004, FUNC_ADD: 0x8006, FUNC_SUBTRACT: 0x800a, FUNC_REVERSE_SUBTRACT: 0x800b, MIN: 0x8007, MAX: 0x8008,
		ARRAY_BUFFER: 0x8892, ELEMENT_ARRAY_BUFFER: 0x8893, UNIFORM_BUFFER: 0x8a11, STREAM_DRAW: 0x88e0, STATIC_DRAW: 0x88e4, DYNAMIC_DRAW: 0x88e8, BUFFER_SIZE: 0x8764, BUFFER_USAGE: 0x8765,
		CULL_FACE: 0xb44, BLEND: 0xbe2, DITHER: 0xbd0, STENCIL_TEST: 0xb90, DEPTH_TEST: 0xb71, SCISSOR_TEST: 0xc11, POLYGON_OFFSET_FILL: 0x8037, SAMPLE_ALPHA_TO_COVERAGE: 0x809e, SAMPLE_COVERAGE: 0x80a0, RASTERIZER_DISCARD: 0x8c89,
		NO_ERROR: 0, INVALID_ENUM: 0x500, INVALID_VALUE: 0x501, INVALID_OPERATION: 0x502, OUT_OF_MEMORY: 0x505, CW: 0x900, CCW: 0x901, FRONT: 0x404, BACK: 0x405, FRONT_AND_BACK: 0x408,
		VIEWPORT: 0xba2, SCISSOR_BOX: 0xc10, COLOR_CLEAR_VALUE: 0xc22, MAX_TEXTURE_SIZE: 0xd33, MAX_VIEWPORT_DIMS: 0xd3a, MAX_VERTEX_ATTRIBS: 0x8869, MAX_VERTEX_UNIFORM_VECTORS: 0x8dfb, MAX_FRAGMENT_UNIFORM_VECTORS: 0x8dfd, MAX_VARYING_VECTORS: 0x8dfc, MAX_TEXTURE_IMAGE_UNITS: 0x8872, MAX_COMBINED_TEXTURE_IMAGE_UNITS: 0x8b4d, MAX_RENDERBUFFER_SIZE: 0x84e8,
		VENDOR: 0x1f00, RENDERER: 0x1f01, VERSION: 0x1f02, SHADING_LANGUAGE_VERSION: 0x8b8c, ALIASED_LINE_WIDTH_RANGE: 0x846e, ALIASED_POINT_SIZE_RANGE: 0x846d, RED_BITS: 0xd52, GREEN_BITS: 0xd53, BLUE_BITS: 0xd54, ALPHA_BITS: 0xd55, DEPTH_BITS: 0xd56, STENCIL_BITS: 0xd57,
		BYTE: 0x1400, UNSIGNED_BYTE: 0x1401, SHORT: 0x1402, UNSIGNED_SHORT: 0x1403, INT: 0x1404, UNSIGNED_INT: 0x1405, FLOAT: 0x1406, HALF_FLOAT: 0x140b,
		DEPTH_COMPONENT: 0x1902, ALPHA: 0x1906, RGB: 0x1907, RGBA: 0x1908, LUMINANCE: 0x1909, LUMINANCE_ALPHA: 0x190a, RED: 0x1903, RGBA8: 0x8058, R8: 0x8229, R32F: 0x822e, RGBA32F: 0x8814, RGBA16F: 0x881a,
		FRAGMENT_SHADER: 0x8b30, VERTEX_SHADER: 0x8b31, COMPILE_STATUS: 0x8b81, LINK_STATUS: 0x8b82, VALIDATE_STATUS: 0x8b83, DELETE_STATUS: 0x8b80, ATTACHED_SHADERS: 0x8b85, ACTIVE_UNIFORMS: 0x8b86, ACTIVE_ATTRIBUTES: 0x8b89, SHADER_TYPE: 0x8b4f, CURRENT_PROGRAM: 0x8b8d,
		TEXTURE_2D: 0xde1, TEXTURE_3D: 0x806f, TEXTURE_2D_ARRAY: 0x8c1a, TEXTURE_CUBE_MAP: 0x8513, ...Object.fromEntries(Array.from({ length: 32 }, (_, i) => [`TEXTURE${i}`, 0x84c0 + i])), ACTIVE_TEXTURE: 0x84e0, TEXTURE_MAG_FILTER: 0x2800, TEXTURE_MIN_FILTER: 0x2801, TEXTURE_WRAP_S: 0x2802, TEXTURE_WRAP_T: 0x2803,
		NEAREST: 0x2600, LINEAR: 0x2601, NEAREST_MIPMAP_NEAREST: 0x2700, LINEAR_MIPMAP_NEAREST: 0x2701, NEAREST_MIPMAP_LINEAR: 0x2702, LINEAR_MIPMAP_LINEAR: 0x2703, REPEAT: 0x2901, CLAMP_TO_EDGE: 0x812f, MIRRORED_REPEAT: 0x8370,
		FRAMEBUFFER: 0x8d40, RENDERBUFFER: 0x8d41, READ_FRAMEBUFFER: 0x8ca8, DRAW_FRAMEBUFFER: 0x8ca9, COLOR_ATTACHMENT0: 0x8ce0, DEPTH_ATTACHMENT: 0x8d00, FRAMEBUFFER_COMPLETE: 0x8cd5, DEPTH_COMPONENT16: 0x81a5,
		UNPACK_FLIP_Y_WEBGL: 0x9240, UNPACK_PREMULTIPLY_ALPHA_WEBGL: 0x9241, UNPACK_ALIGNMENT: 0xcf5, PACK_ALIGNMENT: 0xd05, CONTEXT_LOST_WEBGL: 0x9242, BROWSER_DEFAULT_WEBGL: 0x9244,
		LESS: 0x201, LEQUAL: 0x203, EQUAL: 0x202, GREATER: 0x204, ALWAYS: 0x207, NEVER: 0x200, KEEP: 0x1e00, REPLACE: 0x1e01, INCR: 0x1e02, DECR: 0x1e03,
		FLOAT_VEC2: 0x8b50, FLOAT_VEC3: 0x8b51, FLOAT_VEC4: 0x8b52, INT_VEC2: 0x8b53, BOOL: 0x8b56, FLOAT_MAT2: 0x8b5a, FLOAT_MAT3: 0x8b5b, FLOAT_MAT4: 0x8b5c, SAMPLER_2D: 0x8b5e, VERTEX_ARRAY_BINDING: 0x85b5,
	};
	// Buffer and texture keys live in process-wide maps: unique across
	// runtimes (a Luna restart, tests running side by side).
	let glSeq = (Date.now() % 1e9) * 4096 + Math.floor(Math.random() * 4096);
	class WebGLObject {}
	const glClass = (name) => {
		const C = class extends WebGLObject {};
		Object.defineProperty(C, "name", { value: name });
		g[name] = C;
		return C;
	};
	const WebGLShader = glClass("WebGLShader");
	const WebGLProgram = glClass("WebGLProgram");
	const WebGLBuffer = glClass("WebGLBuffer");
	const WebGLVertexArrayObject = glClass("WebGLVertexArrayObject");
	const WebGLUniformLocation = glClass("WebGLUniformLocation");
	const WebGLTexture = glClass("WebGLTexture");
	const WebGLFramebuffer = glClass("WebGLFramebuffer");
	const WebGLRenderbuffer = glClass("WebGLRenderbuffer");
	glClass("WebGLQuery");
	glClass("WebGLSampler");
	glClass("WebGLSync");
	glClass("WebGLTransformFeedback");
	g.WebGLActiveInfo ??= class WebGLActiveInfo {};
	g.WebGLShaderPrecisionFormat ??= class WebGLShaderPrecisionFormat {};
	const bufReg = typeof g.FinalizationRegistry === "function" ? new g.FinalizationRegistry((k) => N.glBufferFree(k)) : null;
	const texReg = typeof g.FinalizationRegistry === "function" ? new g.FinalizationRegistry((k) => N.glTexFree(k)) : null;
	// A texture source's pixels for N.glTexImage: [size, rgba buffer, surface].
	const texSource = (src) => {
		if (src?.data instanceof Uint8ClampedArray && src.width >= 0) return [[src.width, src.height], src.data.buffer.slice(src.data.byteOffset, src.data.byteOffset + src.data.byteLength), -1];
		const [w, h] = sizeOf(src);
		return [[w, h], null, surfOf(src) ?? -1];
	};
	// Typed pixels of `format`/`type` as straight RGBA bytes (null: none,
	// or not 8-bit).
	const texBytes = (w, h, format, type, px) => {
		if (!px || !ArrayBuffer.isView(px) || type !== GL.UNSIGNED_BYTE) return null;
		const src = new Uint8Array(px.buffer, px.byteOffset, px.byteLength);
		const n = w * h;
		if (format === GL.RGBA) return src.slice(0, n * 4).buffer;
		const out = new Uint8Array(n * 4);
		for (let i = 0; i < n; i++) {
			const o = i * 4;
			if (format === GL.RGB) {
				out[o] = src[i * 3];
				out[o + 1] = src[i * 3 + 1];
				out[o + 2] = src[i * 3 + 2];
				out[o + 3] = 255;
			} else if (format === GL.LUMINANCE || format === GL.RED) {
				out[o] = out[o + 1] = out[o + 2] = src[i];
				out[o + 3] = 255;
			} else if (format === GL.ALPHA) out[o + 3] = src[i];
			else if (format === GL.LUMINANCE_ALPHA) {
				out[o] = out[o + 1] = out[o + 2] = src[i * 2];
				out[o + 3] = src[i * 2 + 1];
			}
		}
		return out.buffer;
	};
	const TEX_PARAMS = [GL.TEXTURE_MIN_FILTER, GL.TEXTURE_MAG_FILTER, GL.TEXTURE_WRAP_S, GL.TEXTURE_WRAP_T];
	const UNIFORM_KINDS = ["1f", "2f", "3f", "4f", "1i", "2i", "3i", "4i", "1ui", "2ui", "3ui", "4ui"];
	class WebGL2RenderingContext {
		constructor(canvas, attrs, version) {
			this._canvas = canvas;
			this._attrs = { alpha: true, antialias: true, depth: true, stencil: false, premultipliedAlpha: true, preserveDrawingBuffer: false, powerPreference: "default", failIfMajorPerformanceCaveat: false, desynchronized: false, ...(attrs ?? {}) };
			this._version = version;
			this._id = N.create(0, 0);
			reg?.register(this, this._id);
			this._cmds = [];
			this._prog = null;
			this._defaultVao = new WebGLVertexArrayObject();
			this._defaultVao._attribs = new Map();
			this._vao = this._defaultVao;
			this._array = null;
			this._blend = false;
			this._factors = [1, 0, 1, 0];
			this._clear = [0, 0, 0, 0];
			this._viewport = [0, 0, canvas.width, canvas.height];
			this._scissor = [0, 0, canvas.width, canvas.height];
			this._caps = new Set([GL.DITHER]);
			this._active = 0;
			this._units = new Map();
			this._fb = null;
			this._flipY = false;
		}
		get canvas() {
			return this._canvas;
		}
		get drawingBufferWidth() {
			return this._canvas.width;
		}
		get drawingBufferHeight() {
			return this._canvas.height;
		}
		get drawingBufferColorSpace() {
			return "srgb";
		}
		_resized() {
			this._viewport = [0, 0, this._canvas.width, this._canvas.height];
		}
		_cmd(c) {
			this._cmds.push(c);
			if (this._cmds.length > 4096) this._cmds.splice(0, this._cmds.length - 4096);
			schedule(this);
		}
		_present() {
			if (!isHtmlCanvas(this._canvas)) return void (this._cmds = []);
			const cmds = this._cmds;
			this._cmds = [];
			// Draws WebGL would refuse (reading past a buffer) are dropped
			// natively; their error is what getError reports next.
			const err = N.glPublish(this._id, this._canvas.width, this._canvas.height, JSON.stringify(cmds));
			if (err > 0 && !this._glErr) this._glErr = err;
		}
		getContextAttributes() {
			return { ...this._attrs };
		}
		isContextLost() {
			return false;
		}
		getError() {
			const e = this._glErr ?? 0;
			this._glErr = 0;
			return e;
		}
		getExtension() {
			return null;
		}
		getSupportedExtensions() {
			return [];
		}
		getParameter(p) {
			switch (p) {
				case GL.VERSION:
					return this._version === 2 ? "WebGL 2.0 (OpenGL ES 3.0)" : "WebGL 1.0 (OpenGL ES 2.0)";
				case GL.SHADING_LANGUAGE_VERSION:
					return this._version === 2 ? "WebGL GLSL ES 3.00" : "WebGL GLSL ES 1.0";
				case GL.VENDOR:
					return "Tidalfast";
				case GL.RENDERER:
					return "Tidalfast WebGL";
				case GL.MAX_TEXTURE_SIZE:
				case GL.MAX_RENDERBUFFER_SIZE:
					return 4096;
				case GL.MAX_VIEWPORT_DIMS:
					return new Int32Array([4096, 4096]);
				case GL.MAX_VERTEX_ATTRIBS:
					return 16;
				case GL.MAX_VERTEX_UNIFORM_VECTORS:
				case GL.MAX_FRAGMENT_UNIFORM_VECTORS:
					return 1024;
				case GL.MAX_VARYING_VECTORS:
					return 15;
				case GL.MAX_TEXTURE_IMAGE_UNITS:
				case GL.MAX_COMBINED_TEXTURE_IMAGE_UNITS:
					return 16;
				case GL.VIEWPORT:
					return new Int32Array(this._viewport);
				case GL.SCISSOR_BOX:
					return new Int32Array(this._scissor);
				case GL.COLOR_CLEAR_VALUE:
					return new Float32Array(this._clear);
				case GL.CURRENT_PROGRAM:
					return this._prog;
				case GL.VERTEX_ARRAY_BINDING:
					return this._vao === this._defaultVao ? null : this._vao;
				case GL.ALIASED_LINE_WIDTH_RANGE:
				case GL.ALIASED_POINT_SIZE_RANGE:
					return new Float32Array([1, 1]);
				case GL.RED_BITS:
				case GL.GREEN_BITS:
				case GL.BLUE_BITS:
				case GL.ALPHA_BITS:
					return 8;
				default:
					return this._caps.has(p) ? true : null;
			}
		}
		getShaderPrecisionFormat() {
			return { rangeMin: 127, rangeMax: 127, precision: 23 };
		}
		// shaders and programs
		createShader(type) {
			const s = new WebGLShader();
			s._type = type;
			s._src = "";
			return s;
		}
		shaderSource(s, src) {
			if (s) s._src = String(src);
		}
		compileShader() {}
		getShaderParameter(s, p) {
			if (p === GL.COMPILE_STATUS) return true;
			if (p === GL.SHADER_TYPE) return s?._type;
			if (p === GL.DELETE_STATUS) return !!s?._deleted;
			return null;
		}
		getShaderInfoLog() {
			return "";
		}
		getShaderSource(s) {
			return s?._src ?? null;
		}
		deleteShader(s) {
			if (s) s._deleted = true;
		}
		isShader(s) {
			return s instanceof WebGLShader;
		}
		createProgram() {
			const p = new WebGLProgram();
			p._shaders = [];
			p._bind = new Map();
			p._uniforms = new Map();
			p._locs = new Map();
			return p;
		}
		attachShader(p, s) {
			if (p && s) p._shaders.push(s);
		}
		detachShader(p, s) {
			if (p) p._shaders = p._shaders.filter((x) => x !== s);
		}
		bindAttribLocation(p, i, name) {
			p?._bind.set(String(name), i);
		}
		linkProgram(p) {
			if (!p) return;
			const vs = p._shaders.find((s) => s._type === GL.VERTEX_SHADER)?._src ?? "";
			const fs = p._shaders.find((s) => s._type === GL.FRAGMENT_SHADER)?._src ?? "";
			const inputs = N.glInputs(vs);
			const names = [];
			for (const [n, i] of p._bind) if (inputs.includes(n) && i >= 0 && i < 16) names[i] = n;
			for (const n of inputs) {
				if (names.includes(n)) continue;
				let i = 0;
				while (names[i] !== undefined) i++;
				names[i] = n;
			}
			for (let i = 0; i < names.length; i++) names[i] ??= "";
			p._attribs = names;
			p._key = N.glProgram(vs, fs, names);
			p._uniforms = new Map();
			p._linked = true;
		}
		getProgramParameter(p, q) {
			if (q === GL.LINK_STATUS || q === GL.VALIDATE_STATUS) return !!p?._linked;
			if (q === GL.DELETE_STATUS) return !!p?._deleted;
			if (q === GL.ATTACHED_SHADERS) return p?._shaders.length ?? 0;
			if (q === GL.ACTIVE_ATTRIBUTES) return p?._attribs?.filter(Boolean).length ?? 0;
			if (q === GL.ACTIVE_UNIFORMS) return 0;
			return null;
		}
		getProgramInfoLog() {
			return "";
		}
		validateProgram() {}
		deleteProgram(p) {
			if (p) p._deleted = true;
		}
		isProgram(p) {
			return p instanceof WebGLProgram;
		}
		useProgram(p) {
			this._prog = p ?? null;
		}
		getAttribLocation(p, name) {
			return p?._attribs ? p._attribs.indexOf(String(name)) : -1;
		}
		getUniformLocation(p, name) {
			if (!p?._linked) return null;
			name = String(name).replace(/\[0\]$/, "");
			let l = p._locs.get(name);
			if (!l) {
				l = new WebGLUniformLocation();
				l._p = p;
				l._name = name;
				p._locs.set(name, l);
			}
			return l;
		}
		getActiveAttrib(p, i) {
			const n = p?._attribs?.filter(Boolean)[i];
			return n ? { name: n, size: 1, type: GL.FLOAT_VEC2 } : null;
		}
		getActiveUniform() {
			return null;
		}
		_u(l, kind, v) {
			if (!l?._p) return;
			for (let i = 0; i < v.length; i++) if (!Number.isFinite(v[i])) v[i] = 0;
			l._p._uniforms.set(l._name, [l._name, kind, v]);
		}
		uniformMatrix2fv(l, t, v) {
			this._u(l, "m2", Array.from(v));
		}
		uniformMatrix3fv(l, t, v) {
			this._u(l, "m3", Array.from(v));
		}
		uniformMatrix4fv(l, t, v) {
			this._u(l, "m4", Array.from(v));
		}
		// buffers and vertex arrays
		createBuffer() {
			const b = new WebGLBuffer();
			b._key = glSeq++;
			b._version = 0;
			b._data = new Uint8Array(0);
			bufReg?.register(b, b._key);
			return b;
		}
		deleteBuffer(b) {
			if (b) N.glBufferFree(b._key);
		}
		isBuffer(b) {
			return b instanceof WebGLBuffer;
		}
		bindBuffer(target, b) {
			if (target === GL.ARRAY_BUFFER) this._array = b ?? null;
			else if (target === GL.ELEMENT_ARRAY_BUFFER) this._vao._elements = b ?? null;
		}
		_bound(target) {
			if (target === GL.ARRAY_BUFFER) return this._array;
			return target === GL.ELEMENT_ARRAY_BUFFER ? (this._vao._elements ?? null) : null;
		}
		bufferData(target, data, usage) {
			const b = this._bound(target);
			if (!b) return;
			if (typeof data === "number") b._data = new Uint8Array(data);
			else if (data instanceof ArrayBuffer) b._data = new Uint8Array(data.slice(0));
			else if (ArrayBuffer.isView(data)) b._data = new Uint8Array(data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength));
			else return;
			N.glBuffer(b._key, ++b._version, b._data.slice().buffer);
		}
		bufferSubData(target, offset, data) {
			const b = this._bound(target);
			if (!b || !data) return;
			const src = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
			if (offset + src.length > b._data.length) return;
			b._data.set(src, offset);
			N.glBuffer(b._key, ++b._version, b._data.slice().buffer);
		}
		createVertexArray() {
			const v = new WebGLVertexArrayObject();
			v._attribs = new Map();
			return v;
		}
		deleteVertexArray() {}
		isVertexArray(v) {
			return v instanceof WebGLVertexArrayObject;
		}
		bindVertexArray(v) {
			this._vao = v ?? this._defaultVao;
		}
		_attrib(i) {
			let a = this._vao._attribs.get(i);
			if (!a) this._vao._attribs.set(i, (a = { on: false, ptr: null }));
			return a;
		}
		enableVertexAttribArray(i) {
			const idx = Number(i);
			if (Number.isInteger(idx) && idx >= 0) this._attrib(idx).on = true;
		}
		disableVertexAttribArray(i) {
			const idx = Number(i);
			if (Number.isInteger(idx) && idx >= 0) this._attrib(idx).on = false;
		}
		vertexAttribPointer(i, size, type, norm, stride, offset) {
			const idx = Number(i);
			if (!Number.isInteger(idx) || idx < 0 || type !== GL.FLOAT || !this._array) return;
			const a = this._attrib(idx);
			a.ptr = {
				loc: idx,
				buffer: this._array._key,
				size: Math.trunc(Number(size) || 0),
				stride: Math.trunc(Number(stride) || 0),
				offset: Math.trunc(Number(offset) || 0),
			};
			// The vertex array holds the buffer, as WebGL's does: one the
			// plugin keeps no reference to is not collected (and freed) while
			// draws still read it.
			a.buf = this._array;
		}
		// state
		enable(cap) {
			this._caps.add(cap);
			if (cap === GL.BLEND) this._blend = true;
		}
		disable(cap) {
			this._caps.delete(cap);
			if (cap === GL.BLEND) this._blend = false;
		}
		isEnabled(cap) {
			return this._caps.has(cap);
		}
		blendFunc(s, d) {
			this.blendFuncSeparate(s, d, s, d);
		}
		blendFuncSeparate(s, d, sa, da) {
			const a = [s, d, sa, da].map((x) => Number(x));
			if (a.every((x) => Number.isFinite(x) && x >= 0)) this._factors = a.map((x) => Math.trunc(x) >>> 0);
		}
		viewport(x, y, w, h) {
			this._viewport = [x, y, w, h].map((n) => Math.trunc(Number(n) || 0));
		}
		scissor(x, y, w, h) {
			this._scissor = [x, y, w, h].map((n) => Math.trunc(Number(n) || 0));
		}
		clearColor(r, gg, b, a) {
			this._clear = [r, gg, b, a].map((n) => (Number.isFinite(+n) ? +n : 0));
		}
		// The bound framebuffer's colour texture key: null for the canvas,
		// undefined for a framebuffer without one (its draws go nowhere).
		_target() {
			if (!this._fb) return null;
			return this._fb._color?._key;
		}
		clear(mask) {
			const fb = this._target();
			if (mask & GL.COLOR_BUFFER_BIT && fb !== undefined) this._cmd({ k: "clear", color: this._clear.slice(), fb });
		}
		_draw(mode, first, count, elements) {
			const p = this._prog;
			const fb = this._target();
			const m = Number(mode);
			const cnt = Math.trunc(Number(count) || 0);
			if (!p?._linked || !Number.isFinite(m) || m < 0 || cnt <= 0 || fb === undefined) return;
			const attribs = [];
			for (const a of this._vao._attribs.values()) if (a.on && a.ptr && a.ptr.loc >= 0) attribs.push(a.ptr);
			const tex = [];
			for (const [unit, t] of this._units) {
				if (t && !t._deleted && Number.isInteger(unit) && unit >= 0) {
					tex.push({ unit, tex: t._key, params: t._params.slice() });
				}
			}
			this._cmd({
				k: "draw",
				prog: p._key,
				mode: Math.trunc(m) >>> 0,
				first: Math.trunc(Number(first) || 0),
				count: cnt,
				uniforms: [...p._uniforms.values()],
				attribs,
				blend: this._blend ? this._factors.slice() : null,
				fb,
				vp: fb === null ? null : this._viewport.slice(),
				tex,
				elements,
			});
		}
		drawArrays(mode, first, count) {
			this._draw(mode, first, count, null);
		}
		drawElements(mode, count, type, offset) {
			const e = this._vao._elements;
			const ty = Number(type);
			const t = Number.isFinite(ty) && ty >= 0 ? Math.trunc(ty) >>> 0 : GL.UNSIGNED_SHORT;
			const off = Math.max(0, Math.trunc(Number(offset) || 0));
			if (e) this._draw(mode, 0, count, [e._key, t, off]);
		}
		drawElementsInstanced(mode, count, type, offset) {
			this.drawElements(mode, count, type, offset);
		}
		// textures
		createTexture() {
			const t = new WebGLTexture();
			t._key = glSeq++;
			t._params = [GL.NEAREST_MIPMAP_LINEAR, GL.LINEAR, GL.REPEAT, GL.REPEAT];
			t._w = t._h = 0;
			texReg?.register(t, t._key);
			return t;
		}
		deleteTexture(t) {
			if (!t || t._deleted) return;
			t._deleted = true;
			N.glTexFree(t._key);
			for (const [u, b] of this._units) if (b === t) this._units.delete(u);
		}
		isTexture(t) {
			return t instanceof WebGLTexture;
		}
		activeTexture(unit) {
			const u = Number(unit) - GL.TEXTURE0;
			if (Number.isInteger(u) && u >= 0 && u < 32) this._active = u;
		}
		bindTexture(target, t) {
			if (target === GL.TEXTURE_2D) this._units.set(this._active, t ?? null);
		}
		_tex(target) {
			return target === GL.TEXTURE_2D ? (this._units.get(this._active) ?? null) : null;
		}
		texParameteri(target, pname, v) {
			const t = this._tex(target);
			const i = TEX_PARAMS.indexOf(pname);
			const iv = Number(v);
			if (t && i >= 0 && Number.isFinite(iv) && iv >= 0) t._params[i] = Math.trunc(iv) >>> 0;
		}
		texParameterf(target, pname, v) {
			this.texParameteri(target, pname, v);
		}
		getTexParameter(target, pname) {
			const t = this._tex(target);
			const i = TEX_PARAMS.indexOf(pname);
			return t && i >= 0 ? t._params[i] : null;
		}
		pixelStorei(pname, v) {
			if (pname === GL.UNPACK_FLIP_Y_WEBGL) this._flipY = !!v;
		}
		_upload(t, size, buf, surf, at) {
			const version = N.glTexImage(t._key, size, buf, surf, this._flipY, at ?? []);
			if (!version) return;
			if (!at) [t._w, t._h] = size;
			this._cmd({ k: "tex", tex: t._key, w: t._w, h: t._h, version });
		}
		texImage2D(target, level, ifmt, ...a) {
			const t = this._tex(target);
			if (!t || level !== 0) return;
			if (a.length >= 6) {
				const [w, h, , format, type, px] = a;
				this._upload(t, [w, h], texBytes(w, h, format, type, px), -1, null);
			} else {
				const [size, buf, surf] = texSource(a[2]);
				this._upload(t, size, buf, surf, null);
			}
		}
		texSubImage2D(target, level, x, y, ...a) {
			const t = this._tex(target);
			if (!t || level !== 0) return;
			if (a.length >= 5) {
				const [w, h, format, type, px] = a;
				const buf = texBytes(w, h, format, type, px);
				if (buf) this._upload(t, [w, h], buf, -1, [x, y]);
			} else {
				const [size, buf, surf] = texSource(a[2]);
				this._upload(t, size, buf, surf, [x, y]);
			}
		}
		texStorage2D(target, levels, ifmt, w, h) {
			const t = this._tex(target);
			if (t) this._upload(t, [w, h], null, -1, null);
		}
		generateMipmap(target) {
			const t = this._tex(target);
			if (t) this._cmd({ k: "mip", tex: t._key });
		}
		// framebuffers
		createFramebuffer() {
			const f = new WebGLFramebuffer();
			f._color = null;
			return f;
		}
		bindFramebuffer(target, f) {
			if (target === GL.FRAMEBUFFER || target === GL.DRAW_FRAMEBUFFER) this._fb = f ?? null;
		}
		framebufferTexture2D(target, attachment, textarget, t, level) {
			if (attachment === GL.COLOR_ATTACHMENT0 && this._fb) this._fb._color = t ?? null;
		}
		deleteFramebuffer(f) {
			if (f && this._fb === f) this._fb = null;
		}
		isFramebuffer(f) {
			return f instanceof WebGLFramebuffer;
		}
		drawArraysInstanced(mode, first, count) {
			this.drawArrays(mode, first, count);
		}
		readPixels(x, y, w, h, f, t, out) {
			out?.fill?.(0);
		}
		createRenderbuffer() {
			return new WebGLRenderbuffer();
		}
		checkFramebufferStatus() {
			return GL.FRAMEBUFFER_COMPLETE;
		}
		fenceSync() {
			return {};
		}
		clientWaitSync() {
			return 0x911a;
		}
	}
	for (const [k, v] of Object.entries(GL)) {
		WebGL2RenderingContext.prototype[k] = v;
		WebGL2RenderingContext[k] = v;
	}
	for (const kind of UNIFORM_KINDS) {
		const n = +kind[0];
		WebGL2RenderingContext.prototype[`uniform${kind}`] = function (l, ...v) {
			this._u(l, kind, v.slice(0, n).map(Number));
		};
		WebGL2RenderingContext.prototype[`uniform${kind}v`] = function (l, v) {
			if (v) this._u(l, `${kind}v`, Array.from(v, Number));
		};
	}
	// Everything else WebGL has does nothing.
	for (const k of ["activeTexture", "bindTexture", "texImage2D", "texSubImage2D", "texImage3D", "texStorage2D", "texParameteri", "texParameterf", "generateMipmap", "deleteTexture", "bindFramebuffer", "framebufferTexture2D", "deleteFramebuffer", "bindRenderbuffer", "renderbufferStorage", "framebufferRenderbuffer", "deleteRenderbuffer", "pixelStorei", "depthFunc", "depthMask", "colorMask", "cullFace", "frontFace", "lineWidth", "polygonOffset", "stencilFunc", "stencilOp", "stencilMask", "blendEquation", "blendEquationSeparate", "blendColor", "clearDepth", "clearStencil", "hint", "flush", "finish", "drawElements", "drawElementsInstanced", "drawBuffers", "vertexAttribDivisor", "vertexAttrib1f", "vertexAttrib2f", "vertexAttrib3f", "vertexAttrib4f", "vertexAttribIPointer", "bindBufferBase", "uniformBlockBinding", "deleteSync", "invalidateFramebuffer", "blitFramebuffer", "readBuffer", "bindSampler", "sampleCoverage"])
		WebGL2RenderingContext.prototype[k] ??= /^(texImage3D|texSubImage3D|texStorage3D|blitFramebuffer)/.test(k)
			? function () {
					// A context that needs 3D textures or blits would draw
					// garbage here: it is not shown at all.
					this._unsupported = true;
				}
			: function () {};
	g.WebGL2RenderingContext = WebGL2RenderingContext;
	g.WebGLRenderingContext = class WebGLRenderingContext extends WebGL2RenderingContext {};

	// ---------------------------------------------------------------- canvas elements
	const contextFor = (canvas, type, attrs) => {
		type = String(type).toLowerCase();
		const want2d = type === "2d";
		const wantGl = type === "webgl2" || type === "webgl" || type === "experimental-webgl";
		if (!want2d && !wantGl) return null;
		const cur = canvas._ctx;
		if (cur) {
			if (want2d) return cur instanceof CanvasRenderingContext2D ? cur : null;
			return cur instanceof WebGL2RenderingContext ? cur : null;
		}
		canvas._ctx = want2d ? new CanvasRenderingContext2D(canvas, attrs) : type === "webgl2" ? new WebGL2RenderingContext(canvas, attrs, 2) : new g.WebGLRenderingContext(canvas, attrs, 1);
		if (isHtmlCanvas(canvas)) L.dom?.markDirty?.();
		return canvas._ctx;
	};
	const canvasMime = (type) => {
		const t = typeof type === "string" ? type.trim().toLowerCase() : "";
		return t === "image/jpeg" || t === "image/webp" ? t : "image/png";
	};
	const encodeCanvas = (ctx, w, h, type, quality) => {
		const mime = canvasMime(type);
		let id = ctx instanceof CanvasRenderingContext2D ? ctx._id : null;
		let tmp = false;
		if (id == null) {
			id = N.create(w, h);
			tmp = true;
		}
		let bytes =
			mime === "image/png"
				? N.png(id)
				: typeof quality === "number"
					? N.encode(id, mime, quality)
					: N.encode(id, mime);
		let outMime = mime;
		if (outMime !== "image/png" && bytes.byteLength === 0) {
			bytes = N.png(id);
			outMime = "image/png";
		}
		if (tmp) N.free(id);
		return { mime: outMime, bytes };
	};
	const dataUrl = (ctx, w, h, type, quality) => {
		if (!w || !h) return "data:,";
		const { mime, bytes } = encodeCanvas(ctx, w, h, type, quality);
		return `data:${mime};base64,` + L.b64encRaw(bytes, 0, bytes.byteLength);
	};
	const canvasBlob = (ctx, w, h, type, quality) => {
		if (!w || !h) return null;
		const { mime, bytes } = encodeCanvas(ctx, w, h, type, quality);
		return new Blob([new Uint8Array(bytes)], { type: mime });
	};
	if (g.HTMLCanvasElement) {
		const CP = g.HTMLCanvasElement.prototype;
		Object.assign(CP, {
			getContext(type, attrs) {
				return contextFor(this, type, attrs);
			},
			toDataURL(type, quality) {
				return dataUrl(this._ctx, this.width, this.height, type, quality);
			},
			toBlob(cb, type, quality) {
				const b = canvasBlob(this._ctx, this.width, this.height, type, quality);
				setTimeout(() => cb(b));
			},
			captureStream() {
				return new MediaStream([new MediaStreamTrack("video")]);
			},
			transferControlToOffscreen() {
				const o = new OffscreenCanvas(this.width, this.height);
				o._el = this;
				return o;
			},
		});
		for (const k of ["width", "height"])
			Object.defineProperty(CP, k, {
				get() {
					const v = parseInt(this.getAttribute(k) ?? "", 10);
					return v >= 0 ? v : k === "width" ? 300 : 150;
				},
				set(v) {
					this.setAttribute(k, String(Math.max(0, Math.floor(Number(v)) || 0)));
				},
				configurable: true,
			});
		const base = g.Element.prototype._setAttr;
		CP._setAttr = function (k, v) {
			base.call(this, k, v);
			if ((k === "width" || k === "height") && this._ctx) this._ctx._resized();
		};
	}
	// The id the UI draws a canvas element by (dom.js puts it in the VNode).
	M.canvasKey = (el) => {
		const ctx = el._ctx;
		if (!ctx || ctx._unsupported) return null;
		if (ctx instanceof CanvasRenderingContext2D) N.publish(ctx._id);
		return ctx._id;
	};

	class OffscreenCanvas extends g.EventTarget {
		constructor(w, h) {
			super();
			this._w = Math.max(0, Math.floor(w) || 0);
			this._h = Math.max(0, Math.floor(h) || 0);
		}
		get width() {
			return this._el ? this._el.width : this._w;
		}
		set width(v) {
			if (this._el) this._el.width = v;
			else this._w = Math.max(0, Math.floor(v) || 0);
			this._ctx?._resized();
		}
		get height() {
			return this._el ? this._el.height : this._h;
		}
		set height(v) {
			if (this._el) this._el.height = v;
			else this._h = Math.max(0, Math.floor(v) || 0);
			this._ctx?._resized();
		}
		getContext(type, attrs) {
			if (this._el) return contextFor(this._el, type, attrs);
			return contextFor(this, type, attrs);
		}
		convertToBlob(opts) {
			return Promise.resolve(canvasBlob(this._el?._ctx ?? this._ctx, this.width, this.height, opts?.type, opts?.quality));
		}
		transferToImageBitmap() {
			return bitmapFrom(this._el ?? this);
		}
	}
	g.OffscreenCanvas = OffscreenCanvas;

	class ImageData {
		constructor(a, b, c) {
			if (a instanceof Uint8ClampedArray) {
				const w = b,
					h = c ?? a.length / 4 / b;
				if (a.length !== w * h * 4) throw domErr("The input data length is not equal to (4 * width * height).", "IndexSizeError");
				Object.assign(this, { data: a, width: w, height: h });
			} else {
				if (!(a > 0) || !(b > 0)) throw domErr("The source width is 0.", "IndexSizeError");
				Object.assign(this, { data: new Uint8ClampedArray(a * b * 4), width: a, height: b });
			}
			this.colorSpace = "srgb";
		}
	}
	g.ImageData = ImageData;

	class ImageBitmap {
		get width() {
			return this._w;
		}
		get height() {
			return this._h;
		}
		close() {
			if (this._surf != null) N.free(this._surf);
			this._surf = null;
			this._w = this._h = 0;
		}
	}
	g.ImageBitmap = ImageBitmap;
	const bitmapFrom = (src) => {
		const bm = new ImageBitmap();
		const [w, h] = src instanceof ImageData ? [src.width, src.height] : sizeOf(src);
		bm._w = w;
		bm._h = h;
		bm._surf = N.create(w, h);
		reg?.register(bm, bm._surf);
		if (src instanceof ImageData) N.putData(bm._surf, src.data.slice().buffer, [0, 0, w, h, 0, 0, w, h]);
		else {
			const id = surfOf(src);
			if (id != null) N.drawImage(bm._surf, [id, 0, 0, w, h, 0, 0, w, h, ...ID, 1, 0, 1]);
		}
		return bm;
	};
	M.readBitmap = (bm) => {
		if (!(bm instanceof ImageBitmap) || bm._surf == null || !(bm._w > 0) || !(bm._h > 0)) return null;
		return { w: bm._w, h: bm._h, rgba: N.getData(bm._surf, 0, 0, bm._w, bm._h) };
	};
	M.makeBitmapFromRgba = (w, h, rgbaBuf) => {
		const bm = new ImageBitmap();
		bm._w = w;
		bm._h = h;
		if (w > 0 && h > 0) {
			bm._surf = N.create(w, h);
			reg?.register(bm, bm._surf);
			if (rgbaBuf && rgbaBuf.byteLength >= w * h * 4) {
				N.putData(bm._surf, rgbaBuf, [0, 0, w, h, 0, 0, w, h]);
			}
		} else {
			bm._surf = null;
		}
		return bm;
	};

	// ---------------------------------------------------------------- images
	const fetchBytes = async (src) => {
		if (src.startsWith("data:")) {
			const comma = src.indexOf(",");
			if (comma < 0) throw new Error("Bad data URL");
			const meta = src.slice(5, comma);
			const body = src.slice(comma + 1);
			if (/;base64$/i.test(meta)) return L.b64decRaw(decodeURIComponent(body).replace(/\s+/g, ""));
			return L.utf8enc(decodeURIComponent(body)).buffer;
		}
		if (src.startsWith("blob:")) {
			const b = L.blobUrls.get(src);
			if (!b) throw new Error("Unknown blob URL");
			return (await b.arrayBuffer());
		}
		if (/^https?:/i.test(src)) {
			const r = await g.fetch(src);
			if (!r.ok) throw new Error(`HTTP ${r.status}`);
			return await r.arrayBuffer();
		}
		throw new Error("Unsupported image URL");
	};
	if (g.HTMLImageElement) {
		const IP = g.HTMLImageElement.prototype;
		const decoded = (img, out) => {
			const [id, w, h] = out;
			const old = img._holder;
			if (old) {
				reg?.unregister(old);
				N.free(old.id);
			}
			img._holder = { id };
			reg?.register(img, id, img._holder);
			img._surf = id;
			img._nw = w;
			img._nh = h;
		};
		IP._load = function () {
			const gen = (this._gen = (this._gen ?? 0) + 1);
			this._loading = true;
			this._broken = false;
			const src = this.getAttribute("src") ? this.src : "";
			const done = (ok) => {
				if (gen !== this._gen) return;
				this._loading = false;
				this._broken = !ok;
				// A drawn <img> without a CSS size takes its natural one.
				if (this.isConnected) L.dom?.loadedDirty?.();
				if (!ok) {
					this._nw = this._nh = 0;
					this._surf = null;
				}
				for (const w of this._waiters?.splice(0) ?? []) ok ? w.resolve() : w.reject(domErr("The source image cannot be decoded.", "EncodingError"));
				this.dispatchEvent(new Event(ok ? "load" : "error"));
				if (ok) this.dispatchEvent(new Event("loadend"));
			};
			if (!src) {
				this._nw = this._nh = 0;
				this._surf = null;
				this._loading = false;
				return;
			}
			(async () => {
				await new Promise((r) => setTimeout(r, 0));
				if (gen !== this._gen) return;
				try {
					const bytes = await fetchBytes(src);
					if (gen !== this._gen) return;
					decoded(this, N.decode(bytes));
					done(true);
				} catch (err) {
					done(false);
				}
			})();
		};
		const base = g.Element.prototype._setAttr;
		IP._setAttr = function (k, v) {
			const old = this.getAttribute(k);
			base.call(this, k, v);
			if (k === "src" && (old !== v || !this._gen)) this._load();
		};
		const baseRemove = g.Element.prototype._removeAttr;
		IP._removeAttr = function (k) {
			baseRemove.call(this, k);
			if (k === "src") this._load();
		};
		Object.defineProperties(IP, {
			complete: {
				get() {
					return !this._loading;
				},
				configurable: true,
			},
			naturalWidth: {
				get() {
					return this._nw ?? 0;
				},
				configurable: true,
			},
			naturalHeight: {
				get() {
					return this._nh ?? 0;
				},
				configurable: true,
			},
			width: {
				get() {
					const v = parseInt(this.getAttribute("width") ?? "", 10);
					return v >= 0 ? v : (this._nw ?? 0);
				},
				set(v) {
					this.setAttribute("width", String(Math.floor(+v) || 0));
				},
				configurable: true,
			},
			height: {
				get() {
					const v = parseInt(this.getAttribute("height") ?? "", 10);
					return v >= 0 ? v : (this._nh ?? 0);
				},
				set(v) {
					this.setAttribute("height", String(Math.floor(+v) || 0));
				},
				configurable: true,
			},
			currentSrc: {
				get() {
					return this._nw ? this.src : "";
				},
				configurable: true,
			},
		});
		IP.decode = function () {
			if (!this._loading) return this._broken || !this._nw ? Promise.reject(domErr("The source image cannot be decoded.", "EncodingError")) : Promise.resolve();
			return new Promise((resolve, reject) => (this._waiters ??= []).push({ resolve, reject }));
		};
	}

	// A bitmap scaled to `resizeWidth`/`resizeHeight` (one alone keeps the
	// aspect): "pixelated" picks pixels, "low" blends neighbours, "medium"
	// and "high" first halve the picture by averaging while it is at least
	// twice the size, as a browser's high-quality scaler does.
	const resized = (bm, o) => {
		let tw = Math.round(Number(o.resizeWidth) || 0);
		let th = Math.round(Number(o.resizeHeight) || 0);
		if (tw <= 0 && th <= 0) return bm;
		if (tw <= 0) tw = Math.max(1, Math.round((bm._w * th) / bm._h));
		if (th <= 0) th = Math.max(1, Math.round((bm._h * tw) / bm._w));
		const quality = String(o.resizeQuality ?? "low");
		const smooth = quality === "pixelated" ? 0 : 1;
		let cur = bm;
		const step = (w, h) => {
			const next = new ImageBitmap();
			next._w = w;
			next._h = h;
			next._surf = N.create(w, h);
			reg?.register(next, next._surf);
			N.drawImage(next._surf, [cur._surf, 0, 0, cur._w, cur._h, 0, 0, w, h, ...ID, 1, 0, smooth]);
			cur.close();
			cur = next;
		};
		if (quality === "medium" || quality === "high") while (cur._w >= tw * 2 && cur._h >= th * 2) step(Math.ceil(cur._w / 2), Math.ceil(cur._h / 2));
		if (cur._w !== tw || cur._h !== th) step(tw, th);
		return cur;
	};
	g.createImageBitmap = async (src, ...rest) => {
		const last = rest.at(-1);
		const opts = last !== null && typeof last === "object" ? rest.pop() : null;
		const bm = await makeBitmap(src, rest);
		return opts ? resized(bm, opts) : bm;
	};
	const makeBitmap = async (src, rest) => {
		if (src instanceof Blob) {
			const out = N.decode(await src.arrayBuffer());
			const bm = new ImageBitmap();
			[bm._surf, bm._w, bm._h] = out;
			reg?.register(bm, bm._surf);
			return bm;
		}
		if (isHtmlImg(src)) await src.decode();
		const bm = bitmapFrom(src);
		if (rest.length >= 4) {
			const [sx, sy, sw, sh] = rest;
			const cut = new ImageBitmap();
			cut._w = Math.abs(sw);
			cut._h = Math.abs(sh);
			cut._surf = N.create(cut._w, cut._h);
			reg?.register(cut, cut._surf);
			N.drawImage(cut._surf, [bm._surf, sx, sy, sw, sh, 0, 0, cut._w, cut._h, ...ID, 1, 0, 1]);
			bm.close();
			return cut;
		}
		return bm;
	};

	// ---------------------------------------------------------------- media streams
	let trackSeq = 1;
	class MediaStreamTrack extends g.EventTarget {
		constructor(kind = "audio", tap = false) {
			super();
			this.kind = kind;
			this.id = `luna-track-${trackSeq++}`;
			this.label = kind === "audio" ? "Tidalfast output" : "";
			this.enabled = true;
			this.muted = false;
			this.readyState = "live";
			this._tap = tap;
		}
		stop() {
			if (this.readyState === "ended") return;
			this.readyState = "ended";
		}
		clone() {
			return new MediaStreamTrack(this.kind, this._tap);
		}
		getSettings() {
			return this.kind === "audio" ? { sampleRate: audioRate(), channelCount: 2 } : {};
		}
		getConstraints() {
			return {};
		}
		applyConstraints() {
			return Promise.resolve();
		}
	}
	class MediaStream extends g.EventTarget {
		constructor(tracks = []) {
			super();
			this.id = `luna-stream-${trackSeq++}`;
			this._t = tracks instanceof MediaStream ? tracks.getTracks() : [...tracks];
		}
		get active() {
			return this._t.some((t) => t.readyState === "live");
		}
		getTracks() {
			return this._t.slice();
		}
		getAudioTracks() {
			return this._t.filter((t) => t.kind === "audio");
		}
		getVideoTracks() {
			return this._t.filter((t) => t.kind === "video");
		}
		getTrackById(id) {
			return this._t.find((t) => t.id === id) ?? null;
		}
		addTrack(t) {
			if (!this._t.includes(t)) this._t.push(t);
		}
		removeTrack(t) {
			this._t = this._t.filter((x) => x !== t);
		}
		clone() {
			return new MediaStream(this._t.map((t) => t.clone()));
		}
	}
	g.MediaStream = MediaStream;
	g.MediaStreamTrack = MediaStreamTrack;

	// ---------------------------------------------------------------- Web Audio
	const audioRate = () => N.audioInfo()[0] || 48000;
	class AudioParam {
		constructor(v, min = -3.4e38, max = 3.4e38) {
			this.value = v;
			this.defaultValue = v;
			this.minValue = min;
			this.maxValue = max;
			this.automationRate = "a-rate";
		}
		setValueAtTime(v) {
			this.value = v;
			return this;
		}
		linearRampToValueAtTime(v) {
			this.value = v;
			return this;
		}
		exponentialRampToValueAtTime(v) {
			this.value = v;
			return this;
		}
		setTargetAtTime(v) {
			this.value = v;
			return this;
		}
		setValueCurveAtTime(c) {
			if (c?.length) this.value = c[c.length - 1];
			return this;
		}
		cancelScheduledValues() {
			return this;
		}
		cancelAndHoldAtTime() {
			return this;
		}
	}
	g.AudioParam = AudioParam;
	class AudioNode extends g.EventTarget {
		constructor(ctx, ins = 1, outs = 1) {
			super();
			this.context = ctx;
			this.numberOfInputs = ins;
			this.numberOfOutputs = outs;
			this.channelCount = 2;
			this.channelCountMode = "max";
			this.channelInterpretation = "speakers";
			this._in = [];
		}
		connect(dest, output = 0) {
			if (dest instanceof AudioNode) {
				if (!dest._in.some((x) => x.node === this && x.output === output)) dest._in.push({ node: this, output });
				return dest;
			}
			return undefined;
		}
		disconnect(dest) {
			const nodes = dest instanceof AudioNode ? [dest] : [...this.context._nodes];
			for (const n of nodes) n._in = n._in.filter((x) => x.node !== this);
		}
		// Which tapped channel reaches this node: 0, 1, -1 (both mixed), or
		// null for none.
		_channel(seen = new Set()) {
			if (seen.has(this)) return null;
			seen.add(this);
			for (const { node, output } of this._in) {
				const c = node._source(output, seen);
				if (c !== null) return c;
			}
			return null;
		}
		_source(output, seen) {
			return this._channel(seen);
		}
	}
	g.AudioNode = AudioNode;
	class AudioScheduledSourceNode extends AudioNode {
		start() {}
		stop() {
			setTimeout(() => this.dispatchEvent(new Event("ended")));
		}
	}
	g.AudioScheduledSourceNode = AudioScheduledSourceNode;
	class ChannelSplitterNode extends AudioNode {
		constructor(ctx, opts = {}) {
			super(ctx, 1, opts.numberOfOutputs ?? 6);
		}
		_source(output, seen) {
			const c = this._channel(seen);
			if (c === null) return null;
			return output === 0 || output === 1 ? output : null;
		}
	}
	class ChannelMergerNode extends AudioNode {
		constructor(ctx, opts = {}) {
			super(ctx, opts.numberOfInputs ?? 6, 1);
		}
	}
	class MediaStreamAudioSourceNode extends AudioNode {
		constructor(ctx, opts = {}) {
			super(ctx, 0, 1);
			this.mediaStream = opts.mediaStream;
			if (!this.mediaStream?.getAudioTracks?.().length) throw domErr("MediaStream has no audio track", "InvalidStateError");
		}
		_source() {
			return this.mediaStream.getAudioTracks().some((t) => t._tap && t.readyState === "live") ? -1 : null;
		}
	}
	class MediaElementAudioSourceNode extends AudioNode {
		constructor(ctx, opts = {}) {
			super(ctx, 0, 1);
			this.mediaElement = opts.mediaElement;
		}
		_source() {
			return this.mediaElement === player ? -1 : null;
		}
	}
	const dbOf = (x) => (x > 0 ? 20 * Math.log10(x) : -Infinity);
	class AnalyserNode extends AudioNode {
		constructor(ctx, opts = {}) {
			super(ctx, 1, 1);
			this._fft = 2048;
			this.minDecibels = opts.minDecibels ?? -100;
			this.maxDecibels = opts.maxDecibels ?? -30;
			this.smoothingTimeConstant = opts.smoothingTimeConstant ?? 0.8;
			if (opts.fftSize) this.fftSize = opts.fftSize;
			this._smooth = null;
			this._at = 0;
		}
		get fftSize() {
			return this._fft;
		}
		set fftSize(v) {
			v = Math.floor(+v);
			if (!(v >= 32 && v <= 32768) || (v & (v - 1)) !== 0) throw domErr(`The value provided (${v}) is not a power of two between 32 and 32768.`, "IndexSizeError");
			this._fft = v;
			this._smooth = null;
		}
		get frequencyBinCount() {
			return this._fft / 2;
		}
		_spectrum() {
			// Computed at most once per few milliseconds (a browser computes
			// once per render quantum), so smoothing does not run twice for
			// two reads in one frame.
			const now = g.performance.now();
			const n = this._fft / 2;
			if (this._smooth && this._smooth.length === n && now - this._at < 8) return this._smooth;
			this._at = now;
			const ch = this._channel();
			const mags = ch === null ? new Float32Array(n) : new Float32Array(N.audioFft(this._fft, ch));
			const t = Math.max(0, Math.min(1, this.smoothingTimeConstant));
			let s = this._smooth;
			if (!s || s.length !== n) s = this._smooth = new Float32Array(n);
			for (let k = 0; k < n; k++) {
				const v = t * s[k] + (1 - t) * (mags[k] || 0);
				s[k] = Number.isFinite(v) ? v : 0;
			}
			return s;
		}
		_time() {
			const ch = this._channel();
			if (ch === null) return new Float32Array(this._fft);
			return new Float32Array(N.audioRead(this._fft, ch));
		}
		getFloatFrequencyData(out) {
			const s = this._spectrum();
			const n = Math.min(out.length, s.length);
			for (let k = 0; k < n; k++) out[k] = dbOf(s[k]);
		}
		getByteFrequencyData(out) {
			const s = this._spectrum();
			const n = Math.min(out.length, s.length);
			const lo = this.minDecibels,
				range = this.maxDecibels - this.minDecibels || 1;
			for (let k = 0; k < n; k++) {
				const v = Math.floor((255 / range) * (dbOf(s[k]) - lo));
				out[k] = v < 0 ? 0 : v > 255 ? 255 : v;
			}
		}
		getFloatTimeDomainData(out) {
			const d = this._time();
			const n = Math.min(out.length, d.length);
			for (let i = 0; i < n; i++) out[i] = d[i];
		}
		getByteTimeDomainData(out) {
			const d = this._time();
			const n = Math.min(out.length, d.length);
			for (let i = 0; i < n; i++) {
				const v = Math.floor(128 * (1 + d[i]));
				out[i] = v < 0 ? 0 : v > 255 ? 255 : v;
			}
		}
	}
	class GainNode extends AudioNode {
		constructor(ctx, opts = {}) {
			super(ctx);
			this.gain = new AudioParam(opts.gain ?? 1);
		}
	}
	class BiquadFilterNode extends AudioNode {
		constructor(ctx) {
			super(ctx);
			this.type = "lowpass";
			this.frequency = new AudioParam(350);
			this.detune = new AudioParam(0);
			this.Q = new AudioParam(1);
			this.gain = new AudioParam(0);
		}
		getFrequencyResponse(frequencyHz, magResponse, phaseResponse) {
			if (!(frequencyHz instanceof Float32Array) || !(magResponse instanceof Float32Array) || !(phaseResponse instanceof Float32Array)) {
				throw new TypeError("getFrequencyResponse requires Float32Array arguments");
			}
			const len = frequencyHz.length;
			if (magResponse.length !== len || phaseResponse.length !== len) {
				throw domErr("The Float32Array parameters must be of the same length.", "InvalidAccessError");
			}
			const fs = this.context?.sampleRate || 48000;
			const nyquist = fs * 0.5;
			const rawFreq = (Number(this.frequency?.value) || 0) * Math.pow(2, (Number(this.detune?.value) || 0) / 1200);
			const f0 = Math.max(0, Math.min(nyquist, Number.isFinite(rawFreq) ? rawFreq : 0));
			const qVal = Number(this.Q?.value) || 0;
			const gainDb = Number(this.gain?.value) || 0;
			const w0 = (TAU * f0) / fs;
			const cosW0 = Math.cos(w0);
			const sinW0 = Math.sin(w0);
			let b0 = 1, b1 = 0, b2 = 0, a0 = 1, a1 = 0, a2 = 0;
			switch (this.type) {
				case "lowpass": {
					if (f0 <= 0) {
						b0 = 0;
					} else if (f0 < nyquist) {
						const alpha = sinW0 / (2 * Math.pow(10, qVal / 20));
						b0 = (1 - cosW0) * 0.5;
						b1 = 1 - cosW0;
						b2 = b0;
						a0 = 1 + alpha;
						a1 = -2 * cosW0;
						a2 = 1 - alpha;
					}
					break;
				}
				case "highpass": {
					if (f0 >= nyquist) {
						b0 = 0;
					} else if (f0 > 0) {
						const alpha = sinW0 / (2 * Math.pow(10, qVal / 20));
						b0 = (1 + cosW0) * 0.5;
						b1 = -(1 + cosW0);
						b2 = b0;
						a0 = 1 + alpha;
						a1 = -2 * cosW0;
						a2 = 1 - alpha;
					}
					break;
				}
				case "bandpass": {
					if (f0 <= 0 || f0 >= nyquist) {
						b0 = 0;
					} else {
						const alpha = sinW0 / (2 * Math.max(1e-6, qVal));
						b0 = alpha;
						b1 = 0;
						b2 = -alpha;
						a0 = 1 + alpha;
						a1 = -2 * cosW0;
						a2 = 1 - alpha;
					}
					break;
				}
				case "notch": {
					if (f0 > 0 && f0 < nyquist) {
						const alpha = sinW0 / (2 * Math.max(1e-6, qVal));
						b0 = 1;
						b1 = -2 * cosW0;
						b2 = 1;
						a0 = 1 + alpha;
						a1 = -2 * cosW0;
						a2 = 1 - alpha;
					}
					break;
				}
				case "allpass": {
					if (f0 > 0 && f0 < nyquist) {
						const alpha = sinW0 / (2 * Math.max(1e-6, qVal));
						b0 = 1 - alpha;
						b1 = -2 * cosW0;
						b2 = 1 + alpha;
						a0 = 1 + alpha;
						a1 = -2 * cosW0;
						a2 = 1 - alpha;
					}
					break;
				}
				case "peaking": {
					const A = Math.pow(10, gainDb / 40);
					if (f0 > 0 && f0 < nyquist && qVal > 0) {
						const alpha = sinW0 / (2 * qVal);
						b0 = 1 + alpha * A;
						b1 = -2 * cosW0;
						b2 = 1 - alpha * A;
						a0 = 1 + alpha / A;
						a1 = -2 * cosW0;
						a2 = 1 - alpha / A;
					}
					break;
				}
				case "lowshelf": {
					const A = Math.pow(10, gainDb / 40);
					if (f0 >= nyquist) {
						b0 = A * A;
					} else if (f0 > 0) {
						const twoSqrtAAlpha = 2 * Math.sqrt(A) * sinW0 * Math.SQRT1_2;
						b0 = A * (A + 1 - (A - 1) * cosW0 + twoSqrtAAlpha);
						b1 = 2 * A * (A - 1 - (A + 1) * cosW0);
						b2 = A * (A + 1 - (A - 1) * cosW0 - twoSqrtAAlpha);
						a0 = A + 1 + (A - 1) * cosW0 + twoSqrtAAlpha;
						a1 = -2 * (A - 1 + (A + 1) * cosW0);
						a2 = A + 1 + (A - 1) * cosW0 - twoSqrtAAlpha;
					}
					break;
				}
				case "highshelf": {
					const A = Math.pow(10, gainDb / 40);
					if (f0 <= 0) {
						b0 = A * A;
					} else if (f0 < nyquist) {
						const twoSqrtAAlpha = 2 * Math.sqrt(A) * sinW0 * Math.SQRT1_2;
						b0 = A * (A + 1 + (A - 1) * cosW0 + twoSqrtAAlpha);
						b1 = -2 * A * (A - 1 + (A + 1) * cosW0);
						b2 = A * (A + 1 + (A - 1) * cosW0 - twoSqrtAAlpha);
						a0 = A + 1 - (A - 1) * cosW0 + twoSqrtAAlpha;
						a1 = 2 * (A - 1 - (A + 1) * cosW0);
						a2 = A + 1 - (A - 1) * cosW0 - twoSqrtAAlpha;
					}
					break;
				}
			}
			const invA0 = a0 !== 0 ? 1 / a0 : 1;
			b0 *= invA0;
			b1 *= invA0;
			b2 *= invA0;
			a1 *= invA0;
			a2 *= invA0;
			for (let i = 0; i < len; i++) {
				const f = frequencyHz[i];
				if (!(f >= 0 && f <= nyquist)) {
					magResponse[i] = NaN;
					phaseResponse[i] = NaN;
					continue;
				}
				const w = (TAU * f) / fs;
				const c1 = Math.cos(w);
				const s1 = Math.sin(w);
				const c2 = Math.cos(2 * w);
				const s2 = Math.sin(2 * w);
				const numRe = b0 + b1 * c1 + b2 * c2;
				const numIm = -(b1 * s1 + b2 * s2);
				const denRe = 1 + a1 * c1 + a2 * c2;
				const denIm = -(a1 * s1 + a2 * s2);
				const den2 = denRe * denRe + denIm * denIm;
				if (den2 === 0) {
					magResponse[i] = Infinity;
					phaseResponse[i] = 0;
				} else {
					const hRe = (numRe * denRe + numIm * denIm) / den2;
					const hIm = (numIm * denRe - numRe * denIm) / den2;
					magResponse[i] = Math.hypot(hRe, hIm);
					phaseResponse[i] = Math.atan2(hIm, hRe);
				}
			}
		}
	}
	class OscillatorNode extends AudioScheduledSourceNode {
		constructor(ctx) {
			super(ctx, 0, 1);
			this.type = "sine";
			this.frequency = new AudioParam(440);
			this.detune = new AudioParam(0);
		}
		setPeriodicWave() {}
	}
	class AudioBuffer {
		constructor(o = {}) {
			this.numberOfChannels = o.numberOfChannels ?? 1;
			this.length = o.length ?? 0;
			this.sampleRate = o.sampleRate ?? 48000;
			this.duration = this.length / this.sampleRate;
			this._d = Array.from({ length: this.numberOfChannels }, () => new Float32Array(this.length));
		}
		getChannelData(c) {
			return this._d[c];
		}
		copyFromChannel(dst, c, o = 0) {
			dst.set(this._d[c].subarray(o, o + dst.length));
		}
		copyToChannel(src, c, o = 0) {
			this._d[c].set(src, o);
		}
	}
	class AudioBufferSourceNode extends AudioScheduledSourceNode {
		constructor(ctx) {
			super(ctx, 0, 1);
			this.buffer = null;
			this.loop = false;
			this.playbackRate = new AudioParam(1);
			this.detune = new AudioParam(0);
		}
	}
	const passthrough = (name, params = {}) => {
		const C = class extends AudioNode {
			constructor(ctx) {
				super(ctx);
				for (const [k, v] of Object.entries(params)) this[k] = new AudioParam(v);
			}
		};
		Object.defineProperty(C, "name", { value: name });
		g[name] = C;
		return C;
	};
	const DynamicsCompressorNode = passthrough("DynamicsCompressorNode", { threshold: -24, knee: 30, ratio: 12, attack: 0.003, release: 0.25 });
	const StereoPannerNode = passthrough("StereoPannerNode", { pan: 0 });
	const DelayNode = passthrough("DelayNode", { delayTime: 0 });
	const ConvolverNode = passthrough("ConvolverNode");
	const WaveShaperNode = passthrough("WaveShaperNode");
	const PannerNode = passthrough("PannerNode", { positionX: 0, positionY: 0, positionZ: 0 });
	class AudioDestinationNode extends AudioNode {
		constructor(ctx) {
			super(ctx, 1, 0);
			this.maxChannelCount = 2;
		}
	}
	class BaseAudioContext extends g.EventTarget {
		constructor() {
			super();
			this._nodes = new Set();
			this._t0 = g.performance.now();
			this.state = "running";
			this.destination = new AudioDestinationNode(this);
			this.listener = { positionX: new AudioParam(0), positionY: new AudioParam(0), positionZ: new AudioParam(0), setPosition() {}, setOrientation() {} };
			this.onstatechange = null;
		}
		get sampleRate() {
			return audioRate();
		}
		get currentTime() {
			return this.state === "closed" ? this._tEnd ?? 0 : (g.performance.now() - this._t0) / 1000;
		}
		_add(n) {
			this._nodes.add(n);
			return n;
		}
		_state(s) {
			if (this.state === s) return;
			this.state = s;
			const ev = new Event("statechange");
			this.dispatchEvent(ev);
			try {
				this.onstatechange?.(ev);
			} catch (err) {
				L.reportError(err);
			}
		}
		createAnalyser() {
			return this._add(new AnalyserNode(this));
		}
		createChannelSplitter(n = 6) {
			return this._add(new ChannelSplitterNode(this, { numberOfOutputs: n }));
		}
		createChannelMerger(n = 6) {
			return this._add(new ChannelMergerNode(this, { numberOfInputs: n }));
		}
		createGain() {
			return this._add(new GainNode(this));
		}
		createBiquadFilter() {
			return this._add(new BiquadFilterNode(this));
		}
		createOscillator() {
			return this._add(new OscillatorNode(this));
		}
		createBufferSource() {
			return this._add(new AudioBufferSourceNode(this));
		}
		createBuffer(c, len, rate) {
			return new AudioBuffer({ numberOfChannels: c, length: len, sampleRate: rate });
		}
		createDynamicsCompressor() {
			return this._add(new DynamicsCompressorNode(this));
		}
		createStereoPanner() {
			return this._add(new StereoPannerNode(this));
		}
		createDelay() {
			return this._add(new DelayNode(this));
		}
		createConvolver() {
			return this._add(new ConvolverNode(this));
		}
		createWaveShaper() {
			return this._add(new WaveShaperNode(this));
		}
		createPanner() {
			return this._add(new PannerNode(this));
		}
		createScriptProcessor() {
			const n = this._add(new AudioNode(this));
			n.onaudioprocess = null;
			return n;
		}
		createPeriodicWave() {
			return {};
		}
		decodeAudioData(buf, ok, fail) {
			const rejectWith = (msg) => {
				const err = domErr(msg || "Unable to decode audio data.", "EncodingError");
				if (typeof fail === "function") setTimeout(() => fail(err), 0);
				return Promise.reject(err);
			};
			let bytes;
			if (buf instanceof ArrayBuffer) {
				bytes = new Uint8Array(buf);
			} else if (ArrayBuffer.isView(buf)) {
				bytes = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
			} else {
				return rejectWith("Failed to execute 'decodeAudioData': argument 1 is not an ArrayBuffer.");
			}
			if (bytes.byteLength === 0) {
				return rejectWith("Unable to decode audio data: empty buffer.");
			}
			return L.callOpAsync("audio.decode", { data: L.b64enc(bytes), rate: this.sampleRate }).then(
				(res) => {
					if (!res || !Array.isArray(res.channels) || !(res.length > 0) || !(res.sampleRate > 0)) {
						throw domErr("Unable to decode audio data.", "EncodingError");
					}
					const chCount = res.numberOfChannels || res.channels.length;
					const out = new AudioBuffer({
						numberOfChannels: chCount,
						length: res.length,
						sampleRate: res.sampleRate,
					});
					for (let c = 0; c < chCount && c < res.channels.length; c++) {
						// Little-endian, as every machine this app runs on.
						const raw = L.b64dec(res.channels[c]);
						const dst = out.getChannelData(c);
						dst.set(new Float32Array(raw.buffer, raw.byteOffset, Math.min(dst.length, raw.byteLength >> 2)));
					}
					if (typeof ok === "function") setTimeout(() => ok(out), 0);
					return out;
				},
				(rawErr) => {
					const err = domErr(String(rawErr?.message ?? rawErr ?? "Unable to decode audio data."), "EncodingError");
					if (typeof fail === "function") setTimeout(() => fail(err), 0);
					throw err;
				},
			);
		}
	}
	const activeAudioContexts = new Set();
	const activeDecoders = new Set();
	class AudioContext extends BaseAudioContext {
		constructor(opts) {
			super();
			this.baseLatency = 0.01;
			this.outputLatency = 0.02;
			this.sinkId = "";
			this._opts = opts;
			this._owner = L.pluginFromStack?.() ?? L.running ?? null;
			this._sourcedEls = new Set();
			activeAudioContexts.add(this);
		}
		createMediaStreamSource(stream) {
			return this._add(new MediaStreamAudioSourceNode(this, { mediaStream: stream }));
		}
		createMediaElementSource(el) {
			if (el?._sourced) throw domErr("HTMLMediaElement already connected previously to a different MediaElementSourceNode.", "InvalidStateError");
			if (el) {
				el._sourced = true;
				this._sourcedEls.add(el);
			}
			return this._add(new MediaElementAudioSourceNode(this, { mediaElement: el }));
		}
		createMediaStreamDestination() {
			const n = this._add(new AudioNode(this, 1, 0));
			n.stream = new MediaStream([new MediaStreamTrack("audio")]);
			return n;
		}
		getOutputTimestamp() {
			return { contextTime: this.currentTime, performanceTime: g.performance.now() };
		}
		resume() {
			if (this.state === "closed") return Promise.reject(domErr("The AudioContext is closed.", "InvalidStateError"));
			this._state("running");
			return Promise.resolve();
		}
		suspend() {
			if (this.state !== "closed") this._state("suspended");
			return Promise.resolve();
		}
		close() {
			this._tEnd = this.currentTime;
			this._state("closed");
			activeAudioContexts.delete(this);
			for (const el of this._sourcedEls) delete el._sourced;
			this._sourcedEls.clear();
			return Promise.resolve();
		}
		setSinkId() {
			return Promise.resolve();
		}
	}
	// Decodes audio at a rate of the plugin's choosing (a waveform needs only
	// a few thousand samples a second). There is no audio graph to render.
	class OfflineAudioContext extends BaseAudioContext {
		constructor(channels, length, sampleRate) {
			super();
			const o = typeof channels === "object" && channels !== null ? channels : { numberOfChannels: channels, length, sampleRate };
			const rate = Number(o.sampleRate);
			if (!(rate >= 3000 && rate <= 768000)) throw domErr(`Failed to construct 'OfflineAudioContext': The hardware sample rate provided (${o.sampleRate}) is outside the range [3000, 768000].`, "NotSupportedError");
			this.length = Number(o.length) >>> 0;
			if (this.length === 0) throw domErr("Failed to construct 'OfflineAudioContext': The number of frames provided (0) is less than or equal to the minimum bound (0).", "NotSupportedError");
			Object.defineProperty(this, "sampleRate", { value: rate, enumerable: true });
			this.state = "suspended";
			this.oncomplete = null;
		}
		get currentTime() {
			return 0;
		}
		startRendering() {
			return Promise.reject(domErr("Tidalfast does not render audio graphs.", "NotSupportedError"));
		}
		suspend() {
			return Promise.reject(domErr("Tidalfast does not render audio graphs.", "NotSupportedError"));
		}
		resume() {
			return Promise.reject(domErr("cannot resume an offline context that has not started", "InvalidStateError"));
		}
	}
	Object.assign(g, { AudioContext, webkitAudioContext: AudioContext, BaseAudioContext, OfflineAudioContext, AnalyserNode, ChannelSplitterNode, ChannelMergerNode, GainNode, BiquadFilterNode, OscillatorNode, AudioBuffer, AudioBufferSourceNode, AudioDestinationNode, MediaStreamAudioSourceNode, MediaElementAudioSourceNode });

	// ---------------------------------------------------------------- <video>
	let player = null;
	if (!inWorker && g.document && g.HTMLVideoElement && g.HTMLAudioElement && g.__video) {
	// A plugin's own <video> (CatJam's dancing cat). Given a src, the clip is
	// fetched and read by __video (src/luna/video.rs); the interface decodes
	// and draws it (src/ui/luna_video.rs). The clock runs here and there from
	// the same anchor: play, pause, seeking and the rate send it over. Only
	// VP9 WebM plays; anything else fails with an "error" event, as in a
	// browser without the codec. Clips play muted (they have no sound track
	// here).
	const V = g.__video;
	const VP = g.HTMLVideoElement.prototype;
	const vreg = typeof g.FinalizationRegistry === "function" ? new g.FinalizationRegistry((id) => V.free(id)) : null;
	const vs = (el) => (el._vs ??= { id: null, holder: null, w: 0, h: 0, dur: NaN, ready: 0, loading: false, paused: true, time: 0, at: 0, rate: 1, gen: 0, ended: false, error: null, endTimer: null, muted: null });
	const vfire = (el, type) => el.dispatchEvent(new Event(type));
	const vnow = (el) => {
		const s = vs(el);
		let t = s.time;
		if (!s.paused) t += ((g.performance.now() - s.at) / 1000) * s.rate;
		if (!(s.dur > 0)) return Math.max(0, t);
		if (el.hasAttribute("loop")) return t >= 0 && t < s.dur ? t : ((t % s.dur) + s.dur) % s.dur;
		return Math.max(0, Math.min(t, s.dur));
	};
	// Re-anchors the clock at now and hands it to the native side.
	const vsync = (el) => {
		const s = vs(el);
		s.time = vnow(el);
		s.at = g.performance.now();
		if (s.endTimer) {
			clearTimeout(s.endTimer);
			s.endTimer = null;
		}
		if (s.id == null) return;
		const loop = el.hasAttribute("loop");
		V.state(s.id, s.paused || !(s.rate > 0), s.time, s.rate > 0 ? s.rate : 1, loop);
		// An unlooped clip ends: paused, "pause" then "ended".
		if (!s.paused && !loop && s.rate > 0 && s.dur > 0)
			s.endTimer = setTimeout(() => {
				s.endTimer = null;
				if (s.paused || el.hasAttribute("loop")) return;
				s.time = s.dur;
				s.paused = true;
				s.ended = true;
				V.state(s.id, true, s.dur, 1, false);
				vfire(el, "timeupdate");
				vfire(el, "pause");
				vfire(el, "ended");
			}, Math.max(0, ((s.dur - s.time) / s.rate) * 1000));
	};
	VP._load = function () {
		if (this._player) return;
		const s = vs(this);
		const gen = ++s.gen;
		if (s.id != null) {
			vreg?.unregister(s.holder);
			V.free(s.id);
			s.id = null;
		}
		const had = s.ready || s.error;
		Object.assign(s, { ready: 0, w: 0, h: 0, dur: NaN, error: null, ended: false, time: 0, at: g.performance.now(), loading: false });
		if (had) vfire(this, "emptied");
		L.dom?.markDirty?.();
		const src = this.getAttribute("src") ? this.src : "";
		if (!src) return;
		s.loading = true;
		(async () => {
			await new Promise((r) => setTimeout(r, 0));
			if (gen !== s.gen) return;
			vfire(this, "loadstart");
			try {
				const bytes = await fetchBytes(src);
				if (gen !== s.gen) return;
				const [id, w, h, dur] = V.load(bytes);
				s.id = id;
				s.holder = { id };
				vreg?.register(this, id, s.holder);
				Object.assign(s, { w, h, dur, ready: 4, loading: false });
				vsync(this);
				L.dom?.markDirty?.();
				const playing = !s.paused;
				for (const t of ["durationchange", "loadedmetadata", "loadeddata", "canplay", "canplaythrough"]) vfire(this, t);
				if (playing) vfire(this, "playing");
				else if (s.paused && this.hasAttribute("autoplay")) this.play();
			} catch (err) {
				if (gen !== s.gen) return;
				s.loading = false;
				s.error = { code: 4, message: String(err?.message ?? err) };
				console.warn(`<video> ${src}: ${s.error.message}`);
				vfire(this, "error");
			}
		})();
	};
	{
		const base = g.Element.prototype._setAttr;
		VP._setAttr = function (k, v) {
			const old = this.getAttribute(k);
			base.call(this, k, v);
			if (this._player) return;
			if (k === "src" && (old !== v || !vs(this).gen)) this._load();
			else if (k === "loop" && old === null) vsync(this);
		};
		const baseRemove = g.Element.prototype._removeAttr;
		VP._removeAttr = function (k) {
			const had = this.hasAttribute(k);
			baseRemove.call(this, k);
			if (this._player || !had) return;
			if (k === "src") this._load();
			else if (k === "loop") vsync(this);
		};
	}
	VP.play = function () {
		if (this._player) return Promise.resolve();
		const s = vs(this);
		if (s.error) return Promise.reject(domErr("The element has no supported sources.", "NotSupportedError"));
		if (s.ended || (!this.hasAttribute("loop") && s.dur > 0 && vnow(this) >= s.dur)) {
			s.time = 0;
			s.at = g.performance.now();
			s.ended = false;
		}
		if (s.paused) {
			s.time = vnow(this);
			s.paused = false;
			vsync(this);
			// As in a browser, after the task that called play().
			const ready = s.ready;
			setTimeout(() => {
				vfire(this, "play");
				if (ready) vfire(this, "playing");
			}, 0);
		}
		return Promise.resolve();
	};
	VP.pause = function () {
		if (this._player) return;
		const s = vs(this);
		if (s.paused) return;
		s.time = vnow(this);
		s.paused = true;
		vsync(this);
		vfire(this, "timeupdate");
		vfire(this, "pause");
	};
	VP.load = function () {
		if (!this._player) this._load();
	};
	VP.canPlayType = function (type) {
		const t = String(type).toLowerCase();
		if (!/^video\/webm\b/.test(t)) return "";
		const codecs = /codecs\s*=\s*"?([^";]*)/.exec(t)?.[1];
		if (!codecs) return "maybe";
		return codecs.split(",").every((c) => /^\s*(vp9|vp09[\w.]*)\s*$/.test(c)) ? "probably" : "";
	};
	VP.getVideoPlaybackQuality = function () {
		return { creationTime: g.performance.now(), totalVideoFrames: 0, droppedVideoFrames: 0, corruptedVideoFrames: 0 };
	};
	const vprop = (name, get, set) => Object.defineProperty(VP, name, { get, set, configurable: true });
	vprop("paused", function () {
		return vs(this).paused;
	});
	vprop("ended", function () {
		return vs(this).ended;
	});
	vprop("readyState", function () {
		return vs(this).ready;
	});
	vprop("networkState", function () {
		const s = vs(this);
		return s.loading ? 2 : s.ready || s.error ? 1 : 0;
	});
	vprop("duration", function () {
		return vs(this).dur;
	});
	vprop("videoWidth", function () {
		return vs(this).w;
	});
	vprop("videoHeight", function () {
		return vs(this).h;
	});
	vprop("error", function () {
		const e = vs(this).error;
		return e ? { code: e.code, message: e.message, MEDIA_ERR_SRC_NOT_SUPPORTED: 4 } : null;
	});
	vprop("currentSrc", function () {
		return vs(this).ready ? this.src : "";
	});
	vprop(
		"currentTime",
		function () {
			return vnow(this);
		},
		function (v) {
			const s = vs(this);
			v = +v;
			if (!Number.isFinite(v)) return;
			s.time = Math.max(0, s.dur > 0 ? Math.min(v, s.dur) : v);
			s.at = g.performance.now();
			s.ended = false;
			vsync(this);
			setTimeout(() => {
				vfire(this, "seeking");
				vfire(this, "seeked");
				vfire(this, "timeupdate");
			}, 0);
		},
	);
	vprop(
		"playbackRate",
		function () {
			return vs(this).rate;
		},
		function (v) {
			const s = vs(this);
			v = +v;
			if (!Number.isFinite(v) || v === s.rate) return;
			s.time = vnow(this);
			s.at = g.performance.now();
			s.rate = v;
			vsync(this);
			vfire(this, "ratechange");
		},
	);
	vprop(
		"defaultPlaybackRate",
		function () {
			return 1;
		},
		function () {},
	);
	vprop(
		"muted",
		function () {
			const s = vs(this);
			return s.muted ?? this.hasAttribute("muted");
		},
		function (v) {
			vs(this).muted = !!v;
		},
	);
	vprop(
		"volume",
		function () {
			return 1;
		},
		function () {},
	);
	for (const name of ["loop", "autoplay", "controls", "playsInline", "defaultMuted"]) {
		const attr = name === "playsInline" ? "playsinline" : name === "defaultMuted" ? "muted" : name;
		vprop(
			name,
			function () {
				return this.hasAttribute(attr);
			},
			function (v) {
				if (v) this.setAttribute(attr, "");
				else this.removeAttribute(attr);
			},
		);
	}
	// The id the interface draws a video by (dom.js puts it in the VNode).
	M.videoKey = (el) => (el._player ? null : (el._vs?.id ?? null));

	// ---------------------------------------------------------------- the player element
	// Stands in for TIDAL's player element: in <head>, so it is never drawn,
	// but querySelector("video, audio") finds it and document capture
	// listeners hear its events.
	player = g.document.createElement("video");
	player.setAttribute("id", "video-one");
	player.setAttribute("data-test", "video");
	player._player = true;
	const demo = !!N.demo();
	const pstate = { paused: !demo, readyState: demo ? 4 : 0, currentTime: 0, duration: NaN, volume: 1, muted: false, ended: false, src: "", sync: g.performance.now() };
	const fire = (type) => player.dispatchEvent(new Event(type));
	// Muted by one or more plugins (`player.muted = true`), tracked per plugin
	// so unloading a plugin releases its mute without affecting others.
	const mutedByPlugins = new Set();
	const isMutedByPlugin = () => mutedByPlugins.size > 0;
	let hostMutedForPlugin = false;
	let userMutedBeforePlugin = false;
	let scheduleSwap = () => {};
	L.setPluginHostMute = (who, muted) => {
		const id = who || "__anon";
		const was = isMutedByPlugin();
		if (muted) mutedByPlugins.add(id);
		else mutedByPlugins.delete(id);
		if (was !== isMutedByPlugin()) scheduleSwap();
	};
	Object.defineProperties(player, {
		paused: { get: () => pstate.paused, configurable: true },
		ended: { get: () => pstate.ended, configurable: true },
		readyState: { get: () => pstate.readyState, configurable: true },
		networkState: { get: () => (pstate.readyState ? 1 : 0), configurable: true },
		currentTime: {
			get: () => pstate.currentTime + (pstate.paused ? 0 : (g.performance.now() - pstate.sync) / 1000),
			set() {},
			configurable: true,
		},
		duration: { get: () => pstate.duration, configurable: true },
		volume: {
			get: () => pstate.volume,
			set() {},
			configurable: true,
		},
		muted: {
			get: () => pstate.muted || isMutedByPlugin(),
			set(v) {
				const who = L.pluginFromStack?.() ?? L.running ?? "__anon";
				const was = isMutedByPlugin();
				if (v) mutedByPlugins.add(who);
				else mutedByPlugins.delete(who);
				if (was !== isMutedByPlugin()) scheduleSwap();
			},
			configurable: true,
		},
		currentSrc: { get: () => pstate.src, configurable: true },
		srcObject: { get: () => null, set() {}, configurable: true },
	});
	player.captureStream = () => new MediaStream([new MediaStreamTrack("audio", true)]);
	player.mozCaptureStream = player.captureStream;
	g.document.head?.appendChild(player);
	M.player = player;
	let lastTrack = null;
	let lastMediaSessionSig = "";
	let timeTimer = null;
	const hearsTime = (n) => !!n._ls?.get("timeupdate")?.some((l) => !l.quiet);
	const wantsTimeUpdate = () => !!(hearsTime(player) || hearsTime(g.document) || player._on?.timeupdate);
	const stopTimeTimer = () => {
		if (timeTimer !== null) {
			clearInterval(timeTimer);
			timeTimer = null;
		}
	};
	const origPlayerRemoveListener = player.removeEventListener.bind(player);
	player.removeEventListener = (type, cb, opts) => {
		origPlayerRemoveListener(type, cb, opts);
		if (type === "timeupdate" && !wantsTimeUpdate()) stopTimeTimer();
	};
	M.sweepPlugin = (plugin) => {
		for (const ctx of [...activeAudioContexts]) {
			if (ctx._owner === plugin) ctx.close().catch?.(() => {});
		}
		for (const dec of [...activeDecoders]) {
			if (dec._owner === plugin) {
				try {
					dec.close();
				} catch {}
			}
		}
		for (const anim of [...activeAnimations]) {
			if (anim._owner === plugin) {
				try {
					anim.cancel();
				} catch {}
			}
		}
		if (mutedByPlugins.delete(plugin)) scheduleSwap();
	};

	// ------------------------------------------------------------ a plugin's <audio> for the song
	// AltPlay mutes TIDAL's player element and plays the song from the
	// listener's own server in an <audio> of its own, kept in step with
	// the player. Here that <audio> is no second player: while a plugin
	// has muted the player and an <audio> was given a src for the
	// playing song, Tidalfast's engine plays that address for the song
	// (src/tidal_engine: the same output, EQ and controls), and the
	// element reports the player's clock and state. A plugin's own
	// loopback proxy is followed to the address it proxies
	// (L.resolveLocalStream). A source that cannot be played gives way
	// to TIDAL's stream and the element fires "error", as a failed
	// <audio> does; the plugin then unmutes the player.
	const AP = g.HTMLAudioElement.prototype;
	const base = Object.getPrototypeOf(AP);
	let swap = null; // { el, track, src, failed }
	let lastSrc = null; // the <audio> given a src last
	let ownLength = NaN; // the length of the plugin's own song, as the engine found it
	let finishedTrack = null; // the song of the plugin's own that has just played out, until it plays or changes
	let endedFired = false;
	let endedCount = 0; // plays of a plugin's own song to its end, as the engine counts
	let queued = false;
	const swapped = (el) => swap !== null && swap.el === el && swap.track === (lastTrack == null ? null : String(lastTrack));
	const syncHostMute = () => {
		const shouldMute = isMutedByPlugin() && swap === null;
		if (shouldMute && !hostMutedForPlugin) {
			hostMutedForPlugin = true;
			userMutedBeforePlugin = !!pstate.muted;
			try {
				L.callOp("redux.dispatch", { type: "playbackControls/SET_MUTE", payload: true, plugin: null });
			} catch {}
		} else if (!shouldMute && hostMutedForPlugin) {
			hostMutedForPlugin = false;
			if (!userMutedBeforePlugin) {
				try {
					L.callOp("redux.dispatch", { type: "playbackControls/SET_MUTE", payload: false, plugin: null });
				} catch {}
			}
		}
	};
	const check = () => {
		queued = false;
		const el = lastSrc?.getAttribute("src") ? lastSrc : null;
		const track = lastTrack == null ? null : String(lastTrack);
		const mutedNow = isMutedByPlugin();
		const want = (mutedNow || el?._own) && el && track && /^\d+$/.test(track) && el._srcTrack === track ? { el, track, src: el.getAttribute("src"), failed: false, own: !!el._own && !mutedNow } : null;
		if (want?.el === swap?.el && want?.track === swap?.track && want?.src === swap?.src && want?.own === swap?.own) {
			syncHostMute();
			return;
		}
		const prev = swap;
		swap = want;
		try {
			if (want) L.callOp("host.replace_audio", { track, url: L.resolveLocalStream?.(want.el.src) ?? want.el.src, own: want.own });
			else if (prev && prev.track === track) L.callOp("host.replace_audio", { track, url: null });
			if (!want && prev?.own) prev.el._own = false;
		} catch (e) {
			if (want) {
				swap = null;
				want.el._audioError = { code: 4, message: String(e?.message ?? e), MEDIA_ERR_SRC_NOT_SUPPORTED: 4 };
				want.el.dispatchEvent(new Event("error"));
			}
		}
		syncHostMute();
	};
	scheduleSwap = () => {
		if (queued) return;
		queued = true;
		queueMicrotask(check);
	};
	const srcChanged = (el) => {
		el._audioError = null;
		if (!el.getAttribute("src")) el._own = false;
		el._srcTrack = lastTrack == null ? null : String(lastTrack);
		if (el.getAttribute("src")) lastSrc = el;
		scheduleSwap();
	};
	AP._setAttr = function (k, v) {
		base._setAttr.call(this, k, v);
		if (k === "src") srcChanged(this);
	};
	AP._removeAttr = function (k) {
		const had = this._attrs.has(k);
		base._removeAttr.call(this, k);
		if (k === "src" && had) srcChanged(this);
	};
	const own = (el) => (el._au ??= { time: 0 });
	Object.defineProperties(AP, {
		paused: {
			get() {
				return swapped(this) ? player.paused : true;
			},
			configurable: true,
		},
		ended: {
			get() {
				return swapped(this) ? player.ended : false;
			},
			configurable: true,
		},
		readyState: {
			get() {
				return swapped(this) ? 4 : 0;
			},
			configurable: true,
		},
		duration: {
			get() {
				// A song of the plugin's own has the length the engine found in it.
				if (swapped(this) && this._own) return ownLength;
				return swapped(this) ? player.duration : NaN;
			},
			configurable: true,
		},
		currentSrc: {
			get() {
				return this.src;
			},
			configurable: true,
		},
		error: {
			get() {
				return this._audioError ?? null;
			},
			configurable: true,
		},
		currentTime: {
			get() {
				return swapped(this) ? player.currentTime : own(this).time;
			},
			// The engine follows TIDAL's clock; a seek is the player's, and a
			// song of the plugin's own takes it.
			set(v) {
				own(this).time = Number(v) || 0;
				if (swapped(this) && this._own && Number.isFinite(+v)) L.reduxStore?.dispatch?.({ type: "playbackControls/SEEK", payload: Math.max(0, +v) });
			},
			configurable: true,
		},
	});
	// An <audio> that plays a song from an address of its own (AltPlay's
	// library) while TIDAL's player is not playing is the plugin's own
	// player: the engine plays that address, and play, pause and seek on
	// the element go to it. TIDAL's player still playing means a sound
	// effect, which is not played.
	AP.play = function () {
		const src = this.getAttribute("src") || "";
		this._wantsPlay = true;
		if (!isMutedByPlugin() && !this._own && /^https?:/i.test(src)) {
			setTimeout(() => {
				if (this._wantsPlay && !this._own && pstate.paused && lastTrack != null && this.getAttribute("src") === src) {
					this._own = true;
					this._srcTrack = String(lastTrack);
					scheduleSwap();
				}
			}, 400);
		}
		if (swapped(this) && this._own && swap.src === src && pstate.paused) L.reduxStore?.dispatch?.({ type: "playbackControls/PLAY" });
		scheduleSwap();
		return Promise.resolve();
	};
	AP.pause = function () {
		this._wantsPlay = false;
		if (swapped(this) && this._own && swap.src === this.getAttribute("src") && !pstate.paused) L.reduxStore?.dispatch?.({ type: "playbackControls/PAUSE" });
	};
	AP.load = function () {
		scheduleSwap();
	};
	const swapFailed = (pc) => {
		if (swap && !swap.failed && swap.track === (lastTrack == null ? null : String(lastTrack)) && pc.tidalfastReplacedAudio === false) {
			swap.failed = true;
			const el = swap.el;
			el._audioError = { code: 2, message: "The source could not be played; TIDAL's stream plays", MEDIA_ERR_NETWORK: 2 };
			el.dispatchEvent(new Event("error"));
		}
	};
	// TIDAL's main process tells the page where the song is, about once a
	// second while it plays (`client.playback.playersignal` with
	// `media.currenttime`, in seconds): Total Play Time, lyrics and
	// miniplayer plugins count from it. Only while something listens.
	const SIGNAL = "client.playback.playersignal";
	let signalled = null;
	const playerSignal = (force) => {
		if (lastTrack == null || !L.ipcListening?.(SIGNAL)) return;
		const time = player.currentTime;
		const at = `${lastTrack}|${Math.floor(time)}`;
		if (!force && at === signalled) return;
		signalled = at;
		L.lunaIpc(SIGNAL, JSON.stringify([{ signal: "media.currenttime", time }]));
	};
	M.playerSignalNow = () => playerSignal(true);
	const update = () => {
		let pc;
		try {
			pc = L.reduxStore?.getState()?.playbackControls;
		} catch {
			return;
		}
		if (!pc) return;
		const playing = demo || pc.playbackState === "PLAYING";
		const track = pc.mediaProduct?.productId ?? null;
		const now = g.performance.now();
		const time = +pc.latestCurrentTime || 0;
		const wasPaused = pstate.paused;
		if (track !== lastTrack) {
			lastTrack = track;
			scheduleSwap();
			pstate.src = track ? `blob:https://desktop.tidal.com/${track}` : "";
			pstate.readyState = track || demo ? 4 : 0;
			pstate.duration = NaN;
			if (track) for (const t of ["loadstart", "durationchange", "loadedmetadata", "loadeddata", "canplay", "canplaythrough"]) fire(t);
			else fire("emptied");
		}
		const items = L.reduxStore?.getState()?.content?.mediaItems;
		const d = track && items ? +(items[track]?.item?.duration ?? NaN) : NaN;
		if (d !== pstate.duration && !(Number.isNaN(d) && Number.isNaN(pstate.duration))) {
			pstate.duration = d;
			fire("durationchange");
		}
		swapFailed(pc);
		ownLength = pc.tidalfastReplacedDuration > 0 ? +pc.tidalfastReplacedDuration : NaN;
		const ended = +pc.tidalfastReplaceEnded || 0;
		if (ended !== endedCount) {
			endedCount = ended;
			if (swap?.own) {
				finishedTrack = track;
				swap.el.dispatchEvent(new Event("ended"));
			}
		}
		// A song has ended when the engine says it played out, not when it
		// is paused near its end: TIDAL's store says NOT_PLAYING for both.
		if (playing || finishedTrack !== track) finishedTrack = null;
		pstate.volume = Math.max(0, Math.min(1, (+pc.volume || 0) / 100));
		pstate.muted = !!pc.muted;
		const timeChanged = Math.abs(time - pstate.currentTime) > 0.001;
		pstate.currentTime = time;
		pstate.sync = now;
		pstate.paused = !playing;
		pstate.ended = !playing && finishedTrack !== null;
		if (wasPaused && playing) {
			fire("play");
			fire("playing");
		} else if (!wasPaused && !playing) {
			fire("pause");
		}
		if (pstate.ended !== endedFired) {
			endedFired = pstate.ended;
			if (endedFired) fire("ended");
		}
		if (timeChanged) {
			fire("timeupdate");
			playerSignal(false);
		}
		const ms = g.navigator?.mediaSession;
		if (ms) {
			const nextState = track ? (playing ? "playing" : "paused") : "none";
			if (ms.playbackState !== nextState) ms.playbackState = nextState;
			const item = track && items ? items[track]?.item : null;
			const title = item?.title ? String(item.title) : "";
			const artist =
				Array.isArray(item?.artists) && item.artists.length
					? item.artists.map((a) => a?.name).filter(Boolean).join(", ")
					: String(item?.artist?.name ?? "");
			const album = String(item?.album?.title ?? "");
			const cover = item?.album?.cover;
			const artworkUrl = cover
				? `https://resources.tidal.com/images/${String(cover).replace(/-/g, "/")}/640x640.jpg`
				: (item?.album?._coverUrl ?? null);
			const sig = `${track ?? ""}|${title}|${artist}|${album}|${artworkUrl ?? ""}`;
			if (sig !== lastMediaSessionSig) {
				lastMediaSessionSig = sig;
				if (!track || !item) {
					ms.metadata = null;
				} else {
					const artwork = artworkUrl ? [{ src: artworkUrl, sizes: "640x640", type: "image/jpeg" }] : [];
					ms.metadata = typeof g.MediaMetadata === "function" ? new g.MediaMetadata({ title, artist, album, artwork }) : { title, artist, album, artwork };
				}
			}
		}
		// While playing, TIDAL's element reports the time about four times a
		// second; only kept up while someone listens for it.
		const wants = wantsTimeUpdate();
		if (playing && wants && !timeTimer) {
			timeTimer = L.sharedInterval(() => {
				if (pstate.paused || !wantsTimeUpdate()) {
					stopTimeTimer();
					return;
				}
				fire("timeupdate");
			}, 250);
		} else if ((!playing || !wants) && timeTimer) {
			stopTimeTimer();
		}
	};
	L.reduxStore?.subscribe?.(update);
	setTimeout(() => {
		update();
		if (demo) {
			fire("play");
			fire("playing");
		}
	}, 0);
	}

	// ---------------------------------------------------------------- WebCodecs audio
	// Standard W3C EncodedAudioChunk, AudioData, and AudioDecoder backed by
	// native decoding in src/luna/webcodecs.rs (`__webcodecs`). Lives on
	// globalThis so both window code and Web Workers inherit it.
	if (WC) {
		const viewSlice = (src, name = "data") => {
			if (src instanceof ArrayBuffer) return { buffer: src, byteOffset: 0, byteLength: src.byteLength };
			if (ArrayBuffer.isView(src)) return { buffer: src.buffer, byteOffset: src.byteOffset, byteLength: src.byteLength };
			throw new TypeError(`${name} must be an ArrayBuffer or ArrayBufferView`);
		};
		const copyBytes = (src, name = "data") => {
			const v = viewSlice(src, name);
			return new Uint8Array(v.buffer, v.byteOffset, v.byteLength).slice();
		};
		const AUDIO_FORMATS = {
			u8: { bps: 1, planar: false },
			s16: { bps: 2, planar: false },
			s32: { bps: 4, planar: false },
			f32: { bps: 4, planar: false },
			"u8-planar": { bps: 1, planar: true },
			"s16-planar": { bps: 2, planar: true },
			"s32-planar": { bps: 4, planar: true },
			"f32-planar": { bps: 4, planar: true },
		};
		const clamp = (x) => (x < -1 ? -1 : x > 1 ? 1 : x);
		const toPlanarF32 = (format, bytes, channels, frames) => {
			const out = new Float32Array(channels * frames);
			const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
			const meta = AUDIO_FORMATS[format];
			const readSample = (off) => {
				if (format.startsWith("f32")) return dv.getFloat32(off, true);
				if (format.startsWith("s16")) return dv.getInt16(off, true) / 32768;
				if (format.startsWith("s32")) return dv.getInt32(off, true) / 2147483648;
				return (dv.getUint8(off) - 128) / 128;
			};
			if (meta.planar) {
				if (format === "f32-planar" && bytes.byteOffset % 4 === 0) {
					out.set(new Float32Array(bytes.buffer, bytes.byteOffset, channels * frames));
					return out;
				}
				for (let ch = 0; ch < channels; ch++) {
					const base = ch * frames;
					for (let i = 0; i < frames; i++) out[base + i] = readSample((base + i) * meta.bps);
				}
			} else {
				for (let i = 0; i < frames; i++) {
					for (let ch = 0; ch < channels; ch++) {
						out[ch * frames + i] = readSample((i * channels + ch) * meta.bps);
					}
				}
			}
			return out;
		};

		class EncodedAudioChunk {
			constructor(init) {
				if (!init || typeof init !== "object") throw new TypeError("EncodedAudioChunkInit must be an object");
				if (init.type !== "key" && init.type !== "delta") throw new TypeError(`Invalid EncodedAudioChunk type '${init.type}'`);
				const ts = Number(init.timestamp);
				if (!Number.isFinite(ts)) throw new TypeError("EncodedAudioChunk timestamp must be a finite number");
				this._type = init.type;
				this._timestamp = Math.trunc(ts);
				this._duration = init.duration === undefined || init.duration === null ? null : Math.max(0, Math.trunc(Number(init.duration)));
				this._data = copyBytes(init.data, "EncodedAudioChunk.data");
			}
			get type() {
				return this._type;
			}
			get timestamp() {
				return this._timestamp;
			}
			get duration() {
				return this._duration;
			}
			get byteLength() {
				return this._data.byteLength;
			}
			copyTo(destination) {
				const d = viewSlice(destination, "destination");
				if (d.byteLength < this._data.byteLength) throw new TypeError("Destination buffer is too small");
				new Uint8Array(d.buffer, d.byteOffset, this._data.byteLength).set(this._data);
			}
		}

		class AudioData {
			constructor(init) {
				if (!init || typeof init !== "object") throw new TypeError("AudioDataInit must be an object");
				const fmt = String(init.format ?? "");
				const meta = AUDIO_FORMATS[fmt];
				if (!meta) throw new TypeError(`Unsupported AudioSampleFormat '${fmt}'`);
				const sr = Number(init.sampleRate);
				const frames = Math.trunc(Number(init.numberOfFrames));
				const channels = Math.trunc(Number(init.numberOfChannels));
				const ts = Math.trunc(Number(init.timestamp));
				if (!(sr > 0 && Number.isFinite(sr)) || !(frames > 0) || !(channels > 0) || !Number.isFinite(ts)) {
					throw new TypeError("Invalid AudioData dimensions or sampleRate");
				}
				const need = channels * frames * meta.bps;
				let planar;
				if (init._planar instanceof Float32Array && init._planar.length === channels * frames) {
					planar = init._planar;
				} else {
					const v = viewSlice(init.data, "AudioData.data");
					if (v.byteLength < need) throw new TypeError("AudioData.data is smaller than required");
					planar = toPlanarF32(fmt, new Uint8Array(v.buffer, v.byteOffset, need), channels, frames);
				}
				this._format = fmt;
				this._sampleRate = sr;
				this._frames = frames;
				this._channels = channels;
				this._timestamp = ts;
				this._planar = planar;
				this._closed = false;
			}
			get format() {
				return this._closed ? null : this._format;
			}
			get sampleRate() {
				return this._closed ? 0 : this._sampleRate;
			}
			get numberOfFrames() {
				return this._closed ? 0 : this._frames;
			}
			get numberOfChannels() {
				return this._closed ? 0 : this._channels;
			}
			get duration() {
				return this._closed ? 0 : Math.round((this._frames * 1e6) / this._sampleRate);
			}
			get timestamp() {
				return this._closed ? 0 : this._timestamp;
			}
			_copyBounds(options) {
				if (this._closed) throw domErr("AudioData is closed.", "InvalidStateError");
				if (!options || typeof options !== "object") throw new TypeError("AudioDataCopyToOptions must be an object");
				const fmt = options.format ?? this._format;
				const meta = AUDIO_FORMATS[fmt];
				if (!meta) throw new TypeError(`Unsupported AudioSampleFormat '${fmt}'`);
				const planeIndex = Math.trunc(Number(options.planeIndex));
				const maxPlane = meta.planar ? this._channels : 1;
				if (!Number.isInteger(planeIndex) || planeIndex < 0 || planeIndex >= maxPlane) {
					throw new RangeError(`planeIndex ${options.planeIndex} out of range`);
				}
				const frameOffset = options.frameOffset === undefined ? 0 : Math.trunc(Number(options.frameOffset));
				if (!Number.isInteger(frameOffset) || frameOffset < 0 || frameOffset > this._frames) {
					throw new RangeError(`frameOffset ${options.frameOffset} out of range`);
				}
				const avail = this._frames - frameOffset;
				const frameCount = options.frameCount === undefined ? avail : Math.trunc(Number(options.frameCount));
				if (!Number.isInteger(frameCount) || frameCount < 0 || frameCount > avail) {
					throw new RangeError(`frameCount ${options.frameCount} out of range`);
				}
				const stride = meta.planar ? 1 : this._channels;
				return { fmt, meta, planeIndex, frameOffset, frameCount, bytes: frameCount * stride * meta.bps };
			}
			allocationSize(options) {
				return this._copyBounds(options).bytes;
			}
			copyTo(destination, options) {
				const { fmt, meta, planeIndex, frameOffset, frameCount, bytes } = this._copyBounds(options);
				const d = viewSlice(destination, "destination");
				if (d.byteLength < bytes) throw new RangeError("Destination buffer is too small");
				if (frameCount === 0) return;
				const src = this._planar;
				// Fast path for planar float32 (zero conversion, single typed copy).
				if (fmt === "f32-planar") {
					const start = planeIndex * this._frames + frameOffset;
					const sub = src.subarray(start, start + frameCount);
					if (d.byteOffset % 4 === 0) {
						new Float32Array(d.buffer, d.byteOffset, frameCount).set(sub);
					} else {
						new Uint8Array(d.buffer, d.byteOffset, bytes).set(new Uint8Array(sub.buffer, sub.byteOffset, bytes));
					}
					return;
				}
				const dv = new DataView(d.buffer, d.byteOffset, bytes);
				const writeSample = (off, v) => {
					if (fmt.startsWith("f32")) dv.setFloat32(off, v, true);
					else if (fmt.startsWith("s16")) dv.setInt16(off, Math.round(clamp(v) * 32767), true);
					else if (fmt.startsWith("s32")) dv.setInt32(off, Math.round(clamp(v) * 2147483647), true);
					else dv.setUint8(off, Math.round((clamp(v) + 1) * 127.5));
				};
				if (meta.planar) {
					const base = planeIndex * this._frames + frameOffset;
					for (let i = 0; i < frameCount; i++) writeSample(i * meta.bps, src[base + i]);
				} else {
					const chs = this._channels;
					const f = this._frames;
					for (let i = 0; i < frameCount; i++) {
						for (let ch = 0; ch < chs; ch++) {
							writeSample((i * chs + ch) * meta.bps, src[ch * f + frameOffset + i]);
						}
					}
				}
			}
			clone() {
				if (this._closed) throw domErr("AudioData is closed.", "InvalidStateError");
				return new AudioData({
					format: this._format,
					sampleRate: this._sampleRate,
					numberOfFrames: this._frames,
					numberOfChannels: this._channels,
					timestamp: this._timestamp,
					_planar: this._planar.slice(),
				});
			}
			close() {
				this._closed = true;
				this._planar = null;
			}
		}

		class AudioDecoder extends g.EventTarget {
			constructor(init) {
				super();
				if (!init || typeof init.output !== "function" || typeof init.error !== "function") {
					throw new TypeError("AudioDecoderInit requires output and error callbacks");
				}
				this._output = init.output;
				this._error = init.error;
				this._state = "unconfigured";
				this._id = null;
				this._queue = [];
				this._qHead = 0;
				this._flushes = [];
				this._scheduled = false;
				this._ondequeue = null;
				this._decodedBytes = 0;
				const heapLimit = Number(L.callOp?.("heap.limit", null)) || 0;
				this._gcBytes = heapLimit > 0 ? Math.max(512 * 1024, Math.min(8 * 1024 * 1024, Math.floor(heapLimit / 16))) : 4 * 1024 * 1024;
				this._owner = L.pluginFromStack?.() ?? L.running ?? null;
				activeDecoders.add(this);
			}
			get state() {
				return this._state;
			}
			get decodeQueueSize() {
				return this._queue.length - this._qHead;
			}
			get ondequeue() {
				return this._ondequeue;
			}
			set ondequeue(fn) {
				if (this._ondequeue) this.removeEventListener("dequeue", this._ondequeue);
				this._ondequeue = typeof fn === "function" ? fn : null;
				if (this._ondequeue) this.addEventListener("dequeue", this._ondequeue);
			}
			static async isConfigSupported(config) {
				if (!config || typeof config !== "object" || typeof config.codec !== "string" || !config.codec.trim()) {
					throw new TypeError("AudioDecoderConfig requires a non-empty codec string");
				}
				const sr = Number(config.sampleRate);
				const ch = Number(config.numberOfChannels);
				if (!(sr > 0 && Number.isFinite(sr)) || !(ch > 0 && Number.isFinite(ch))) {
					throw new TypeError("AudioDecoderConfig requires positive sampleRate and numberOfChannels");
				}
				let desc = null;
				let dBuf = null;
				let dOff = 0;
				let dLen = 0;
				if (config.description !== undefined && config.description !== null) {
					desc = copyBytes(config.description, "AudioDecoderConfig.description");
					dBuf = desc.buffer;
					dOff = desc.byteOffset;
					dLen = desc.byteLength;
				}
				const supported = !!WC.isSupported(config.codec, sr, ch, dBuf, dOff, dLen);
				const out = { codec: config.codec, sampleRate: sr, numberOfChannels: ch };
				if (desc) out.description = desc.buffer;
				return { supported, config: out };
			}
			configure(config) {
				if (this._state === "closed") throw domErr("Cannot configure a closed AudioDecoder.", "InvalidStateError");
				if (!config || typeof config !== "object" || typeof config.codec !== "string" || !config.codec.trim()) {
					throw new TypeError("AudioDecoderConfig requires a non-empty codec string");
				}
				const sr = Number(config.sampleRate);
				const ch = Number(config.numberOfChannels);
				if (!(sr > 0 && Number.isFinite(sr)) || !(ch > 0 && Number.isFinite(ch))) {
					throw new TypeError("AudioDecoderConfig requires positive sampleRate and numberOfChannels");
				}
				let dBuf = null;
				let dOff = 0;
				let dLen = 0;
				if (config.description !== undefined && config.description !== null) {
					const v = viewSlice(config.description, "AudioDecoderConfig.description");
					dBuf = v.buffer;
					dOff = v.byteOffset;
					dLen = v.byteLength;
				}
				this._releaseNative();
				try {
					this._id = WC.open(config.codec, sr, ch, dBuf, dOff, dLen);
					wcReg?.register(this, this._id, this);
					this._state = "configured";
				} catch (err) {
					this._fail(domErr(String(err?.message ?? err), "NotSupportedError"));
				}
			}
			decode(chunk) {
				if (this._state !== "configured") throw domErr("AudioDecoder is not configured.", "InvalidStateError");
				if (!(chunk instanceof EncodedAudioChunk)) throw new TypeError("chunk must be an EncodedAudioChunk");
				this._queue.push(chunk);
				this._schedule();
			}
			flush() {
				if (this._state !== "configured") {
					return Promise.reject(domErr("AudioDecoder is not configured.", "InvalidStateError"));
				}
				if (this._queue.length === this._qHead) return Promise.resolve();
				return new Promise((resolve, reject) => {
					this._flushes.push({ resolve, reject });
					this._schedule();
				});
			}
			reset() {
				if (this._state === "closed") throw domErr("Cannot reset a closed AudioDecoder.", "InvalidStateError");
				this._queue.length = 0;
				this._qHead = 0;
				const err = domErr("AudioDecoder was reset.", "AbortError");
				for (const f of this._flushes.splice(0)) f.reject(err);
				this._releaseNative();
				this._state = "unconfigured";
			}
			close() {
				activeDecoders.delete(this);
				if (this._state === "closed") return;
				this._state = "closed";
				this._queue.length = 0;
				this._qHead = 0;
				const err = domErr("AudioDecoder was closed.", "AbortError");
				for (const f of this._flushes.splice(0)) f.reject(err);
				this._releaseNative();
			}
			_releaseNative() {
				if (this._id !== null) {
					wcReg?.unregister(this);
					WC.close(this._id);
					this._id = null;
				}
			}
			_fail(err) {
				activeDecoders.delete(this);
				if (this._state === "closed") return;
				this._state = "closed";
				this._queue.length = 0;
				this._qHead = 0;
				for (const f of this._flushes.splice(0)) f.reject(err);
				this._releaseNative();
				L.internalTimeout(() => {
					try {
						this._error(err);
					} catch (e) {
						L.reportError(e);
					}
				}, 0);
			}
			_schedule() {
				if (this._scheduled || this._state !== "configured") return;
				this._scheduled = true;
				L.internalTimeout(() => this._drain(), 0);
			}
			_drain() {
				this._scheduled = false;
				if (this._state !== "configured" || this._id === null) return;
				// Yield periodically so UI frames stay smooth on the main thread and
				// worker cancel/terminate messages are checked promptly off-thread.
				const deadline = g.performance.now() + (inWorker ? 20 : 6);
				const maxChunks = inWorker ? 64 : 16;
				let count = 0;
				while (this._state === "configured" && this._qHead < this._queue.length && (count === 0 || (count < maxChunks && g.performance.now() < deadline))) {
					let chunk = this._queue[this._qHead];
					this._queue[this._qHead++] = undefined;
					count++;
					let decoded;
					try {
						const bytes = chunk._data;
						decoded = WC.decode(this._id, bytes.buffer, bytes.byteOffset, bytes.byteLength);
					} catch (err) {
						this._fail(domErr(String(err?.message ?? err), "EncodingError"));
						return;
					}
					if (decoded && decoded.frames > 0 && this._state === "configured") {
						this._decodedBytes += decoded.data?.byteLength ?? 0;
						let ad = new AudioData({
							format: "f32-planar",
							sampleRate: decoded.sampleRate,
							numberOfFrames: decoded.frames,
							numberOfChannels: decoded.channels,
							timestamp: chunk._timestamp,
							_planar: new Float32Array(decoded.data),
						});
						decoded = null;
						try {
							this._output(ad);
						} catch (err) {
							L.reportError(err);
						}
						ad = null;
					}
					chunk = null;
					decoded = null;
					if (this._decodedBytes >= this._gcBytes) {
						this._decodedBytes = 0;
						L.maybeGc?.();
					}
				}
				if (this._qHead === this._queue.length) {
					this._queue.length = 0;
					this._qHead = 0;
				} else if (this._qHead >= 64 && this._qHead * 2 >= this._queue.length) {
					this._queue = this._queue.slice(this._qHead);
					this._qHead = 0;
				}
				if (count > 0 && this._state === "configured") {
					this.dispatchEvent(new g.Event("dequeue"));
				}
				if (this._state === "configured" && this._qHead < this._queue.length) {
					this._schedule();
				} else if (this._state === "configured" && this._qHead === this._queue.length && this._flushes.length > 0) {
					if (this._decodedBytes > 0) {
						this._decodedBytes = 0;
						L.maybeGc?.();
					}
					for (const f of this._flushes.splice(0)) f.resolve();
				}
			}
		}

		g.EncodedAudioChunk ??= EncodedAudioChunk;
		g.AudioData ??= AudioData;
		g.AudioDecoder ??= AudioDecoder;
	}

	// ---------------------------------------------------------------- WAAPI
	// Lightweight Web Animations API (`Element.prototype.animate`, `Animation`,
	// `KeyframeEffect`, `document.getAnimations()` / `element.getAnimations()`)
	// so plugins like Radiant Lyrics and Optimizer can inspect, pause, finish,
	// or cancel animations without silent no-op stubs.
	if (!inWorker && typeof g.Element === "function" && typeof g.Document === "function") {
		const elAnimations = new WeakMap();
		const toCssProp = (k) => (k.startsWith("--") ? k : k.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`));
		const normalizeKeyframes = (kf) => {
			if (!kf) return [];
			if (Array.isArray(kf)) return kf.filter((x) => x && typeof x === "object").map((x) => ({ ...x }));
			if (typeof kf === "object") {
				const entries = Object.entries(kf).filter(([k]) => !["offset", "easing", "composite"].includes(k));
				const len = Math.max(1, ...entries.map(([, v]) => (Array.isArray(v) ? v.length : 1)));
				const out = Array.from({ length: len }, () => ({}));
				for (const [k, v] of entries) {
					if (Array.isArray(v)) v.forEach((val, i) => (out[i][k] = val));
					else out[len - 1][k] = v;
				}
				return out;
			}
			return [];
		};
		const normalizeTiming = (opts) => {
			const o = typeof opts === "number" ? { duration: opts } : (opts && typeof opts === "object" ? opts : {});
			const duration = typeof o.duration === "number" && Number.isFinite(o.duration) ? Math.max(0, o.duration) : 0;
			const delay = typeof o.delay === "number" && Number.isFinite(o.delay) ? o.delay : 0;
			const endDelay = typeof o.endDelay === "number" && Number.isFinite(o.endDelay) ? o.endDelay : 0;
			const iterations = o.iterations === Infinity ? Infinity : typeof o.iterations === "number" && Number.isFinite(o.iterations) ? Math.max(0, o.iterations) : 1;
			return {
				id: typeof o.id === "string" ? o.id : "",
				delay,
				endDelay,
				fill: o.fill ?? "none",
				iterationStart: Number(o.iterationStart) || 0,
				iterations,
				duration,
				direction: o.direction ?? "normal",
				easing: o.easing ?? "linear",
				composite: o.composite ?? "replace",
			};
		};
		const applyFrame = (target, frame) => {
			if (!target?.style || !frame) return;
			for (const [k, v] of Object.entries(frame)) {
				if (k === "offset" || k === "easing" || k === "composite" || v === undefined || v === null) continue;
				target.style.setProperty(toCssProp(k), String(v));
			}
		};
		class KeyframeEffect {
			constructor(target, keyframes, options) {
				if (target instanceof KeyframeEffect) {
					this.target = target.target;
					this._keyframes = target._keyframes.map((f) => ({ ...f }));
					this._timing = { ...target._timing };
					this.pseudoElement = target.pseudoElement;
					this.composite = target.composite;
				} else {
					this.target = target ?? null;
					this._keyframes = normalizeKeyframes(keyframes);
					this._timing = normalizeTiming(options);
					this.pseudoElement = options?.pseudoElement ?? null;
					this.composite = this._timing.composite;
				}
			}
			getKeyframes() {
				return this._keyframes.map((f) => ({ ...f }));
			}
			setKeyframes(kf) {
				this._keyframes = normalizeKeyframes(kf);
			}
			getTiming() {
				return { ...this._timing };
			}
			getComputedTiming() {
				const t = this._timing;
				const activeDuration = t.iterations === Infinity ? Infinity : t.duration * t.iterations;
				return { ...t, activeDuration, endTime: t.delay + activeDuration + t.endDelay };
			}
			updateTiming(patch = {}) {
				if (patch && typeof patch === "object") Object.assign(this._timing, patch);
			}
		}
		const timeline = {
			get currentTime() {
				return g.performance.now();
			},
		};
		class Animation extends g.EventTarget {
			constructor(effect = null, tl = timeline) {
				super();
				this.effect = effect;
				this.timeline = tl ?? timeline;
				this.id = effect?._timing?.id ?? "";
				this.playbackRate = 1;
				this.pending = false;
				this.replaceState = "active";
				this.playState = "idle";
				this.startTime = null;
				this.currentTime = null;
				this.onfinish = null;
				this.oncancel = null;
				this.onremove = null;
				this._timer = null;
				this._owner = L.pluginFromStack?.() ?? L.running ?? null;
				this._resetPromises();
			}
			_resetPromises() {
				this.ready = Promise.resolve(this);
				this.finished = new Promise((res, rej) => {
					this._resolveFinished = res;
					this._rejectFinished = rej;
				});
				// Prevent unhandled rejection noise when caller ignores `.finished` on cancel().
				this.finished.catch(() => {});
			}
			_register() {
				activeAnimations.add(this);
				const target = this.effect?.target;
				if (target) {
					let list = elAnimations.get(target);
					if (!list) elAnimations.set(target, (list = new Set()));
					list.add(this);
				}
			}
			_unregister() {
				activeAnimations.delete(this);
				const target = this.effect?.target;
				if (target) elAnimations.get(target)?.delete(this);
			}
			_clearTimer() {
				if (this._timer !== null) {
					clearTimeout(this._timer);
					this._timer = null;
				}
			}
			_finalFrame() {
				const kfs = this.effect?._keyframes ?? [];
				if (kfs.length === 0) return null;
				const dir = this.effect?._timing?.direction ?? "normal";
				const rev = this.playbackRate < 0 || dir === "reverse";
				return rev ? kfs[0] : kfs[kfs.length - 1];
			}
			play() {
				if (this.playState === "running") return;
				this._clearTimer();
				if (this.playState === "idle" || this.playState === "finished") {
					this._resetPromises();
					this.currentTime = 0;
				}
				this.playState = "running";
				this.startTime = timeline.currentTime - (this.currentTime ?? 0);
				this._register();
				const kfs = this.effect?._keyframes ?? [];
				const timing = this.effect?._timing ?? normalizeTiming(0);
				if (kfs.length > 0 && (timing.fill === "backwards" || timing.fill === "both")) {
					applyFrame(this.effect.target, kfs[0]);
				}
				if (timing.iterations !== Infinity) {
					const totalMs = Math.max(0, (timing.delay + timing.duration * timing.iterations + timing.endDelay) / Math.max(0.001, Math.abs(this.playbackRate)));
					const remaining = Math.max(0, totalMs - (this.currentTime ?? 0));
					this._timer = setTimeout(() => {
						this._timer = null;
						if (this.playState === "running") this.finish();
					}, Math.min(remaining, 2147483647));
				}
			}
			pause() {
				if (this.playState === "paused") return;
				this._clearTimer();
				if (this.startTime !== null) this.currentTime = (timeline.currentTime - this.startTime) * this.playbackRate;
				this.playState = "paused";
			}
			finish() {
				this._clearTimer();
				const timing = this.effect?._timing ?? normalizeTiming(0);
				if (timing.fill === "forwards" || timing.fill === "both") {
					applyFrame(this.effect?.target, this._finalFrame());
				}
				this.currentTime = timing.iterations === Infinity ? 0 : timing.duration * timing.iterations;
				this.playState = "finished";
				if (timing.fill !== "forwards" && timing.fill !== "both") this._unregister();
				this._resolveFinished?.(this);
				const ev = Object.assign(new g.Event("finish"), { currentTime: this.currentTime, timelineTime: timeline.currentTime });
				this.onfinish?.(ev);
				this.dispatchEvent(ev);
			}
			cancel() {
				if (this.playState === "idle") return;
				this._clearTimer();
				this.playState = "idle";
				this.startTime = null;
				this.currentTime = null;
				this._unregister();
				this._rejectFinished?.(domErr("The user aborted a request.", "AbortError"));
				const ev = Object.assign(new g.Event("cancel"), { currentTime: null, timelineTime: timeline.currentTime });
				this.oncancel?.(ev);
				this.dispatchEvent(ev);
			}
			reverse() {
				this.playbackRate = -this.playbackRate;
				this.play();
			}
			updatePlaybackRate(rate) {
				if (typeof rate === "number" && Number.isFinite(rate)) this.playbackRate = rate;
			}
			commitStyles() {
				applyFrame(this.effect?.target, this._finalFrame());
			}
			persist() {
				this.replaceState = "persisted";
			}
		}
		g.KeyframeEffect ??= KeyframeEffect;
		g.Animation ??= Animation;
		Object.defineProperty(g.Document.prototype, "timeline", {
			get() {
				return timeline;
			},
			configurable: true,
		});
		g.Element.prototype.animate = function animate(keyframes, options) {
			const effect = new KeyframeEffect(this, keyframes, options);
			const anim = new Animation(effect, timeline);
			anim.play();
			return anim;
		};
		g.Element.prototype.getAnimations = function getAnimations(opts) {
			const subtree = !!opts?.subtree;
			if (!subtree) return [...(elAnimations.get(this) ?? [])].filter((a) => a.playState !== "idle");
			const out = [];
			for (const anim of activeAnimations) {
				const t = anim.effect?.target;
				if (anim.playState !== "idle" && t && (t === this || this.contains?.(t))) out.push(anim);
			}
			return out;
		};
		g.Document.prototype.getAnimations = function getAnimations() {
			return [...activeAnimations].filter((a) => a.playState !== "idle");
		};
	}
})();
