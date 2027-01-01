// Node's `path` for plugins' native code, in both kinds: Windows's and
// POSIX's. A plugin's current folder is its own (`process.cwd()`).
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const text = (value, name) => {
		if (typeof value !== "string") throw N.argType(name, "of type string", value);
		return value;
	};
	const cwd = () => g.process?.cwd() ?? "/";
	// The last part of a path without its trailing separators: where it
	// starts and ends.
	const last = (p, isSep, from) => {
		let end = p.length;
		while (end > from && isSep(p[end - 1])) end--;
		let start = end;
		while (start > from && !isSep(p[start - 1])) start--;
		return [start, end];
	};
	const dotOf = (base) => (base === ".." ? 0 : Math.max(0, base.lastIndexOf(".")));
	// "." and ".." worked off.
	const parts = (p, isSep, above) => {
		const out = [];
		let at = 0;
		for (let i = 0; i <= p.length; i++) {
			if (i < p.length && !isSep(p[i])) continue;
			const s = p.slice(at, i);
			at = i + 1;
			if (s === "" || s === ".") continue;
			if (s !== "..") out.push(s);
			else if (out.length && out.at(-1) !== "..") out.pop();
			else if (above) out.push("..");
		}
		return out;
	};
	const formatOf = (sep) => (o) => {
		if (o === null || typeof o !== "object") throw N.argType("pathObject", "of type object", o);
		const dir = o.dir || o.root;
		const base = o.base || `${o.name || ""}${o.ext ? `${o.ext[0] === "." ? "" : "."}${o.ext}` : ""}`;
		return !dir ? base : dir === o.root ? `${dir}${base}` : `${dir}${sep}${base}`;
	};
	// A shell pattern ("**/*.js", "a{b,c}?") as an expression.
	const globOf = (pattern, isWin) => {
		const cls = isWin ? "[^\\\\/]" : "[^/]";
		const sep = isWin ? "[\\\\/]" : "/";
		let out = "";
		let depth = 0;
		for (let i = 0; i < pattern.length; i++) {
			const c = pattern[i];
			if (c === "*" && pattern[i + 1] === "*") {
				i++;
				if (/[\\/]/.test(pattern[i + 1] ?? "")) {
					i++;
					out += `(?:${cls}+${sep})*`;
				} else out += ".*";
			} else if (c === "*") out += `${cls}*`;
			else if (c === "?") out += cls;
			else if (c === "[" && pattern.indexOf("]", i + 2) > 0) {
				const e = pattern.indexOf("]", i + 2);
				out += `[${pattern.slice(i + 1, e).replace(/^!/, "^").replace(/\\/g, "\\\\")}]`;
				i = e;
			} else if (c === "{") {
				depth++;
				out += "(?:";
			} else if (c === "}" && depth > 0) {
				depth--;
				out += ")";
			} else if (c === "," && depth > 0) out += "|";
			else if (c === "/" || (isWin && c === "\\")) out += sep;
			else out += c.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
		}
		return new RegExp(`^${out}$`, isWin ? "i" : "");
	};

	// ---- POSIX
	const slash = (c) => c === "/";
	// (A Windows folder as a POSIX path: without its drive.)
	const posixCwd = () => {
		const p = cwd().replace(/\\/g, "/");
		return isDrive(p) ? p.slice(2) : p;
	};
	const posix = {
		resolve(...args) {
			let out = "";
			for (let i = args.length - 1; i >= -1 && !out.startsWith("/"); i--) {
				const p = i >= 0 ? text(args[i], `paths[${i}]`) : posixCwd();
				if (p !== "") out = `${p}/${out}`;
			}
			const abs = out.startsWith("/");
			return `${abs ? "/" : ""}${parts(out, slash, !abs).join("/")}` || ".";
		},
		normalize(p) {
			if (text(p, "path") === "") return ".";
			const abs = p[0] === "/";
			let out = parts(p, slash, !abs).join("/");
			if (out === "" && !abs) out = ".";
			if (out !== "" && p.endsWith("/")) out += "/";
			return abs ? `/${out}` : out;
		},
		isAbsolute: (p) => text(p, "path").startsWith("/"),
		join(...args) {
			const all = args.filter((a) => text(a, "path") !== "");
			return all.length ? posix.normalize(all.join("/")) : ".";
		},
		relative(from, to) {
			text(from, "from");
			text(to, "to");
			if (from === to) return "";
			const a = parts(posix.resolve(from), slash, false);
			const b = parts(posix.resolve(to), slash, false);
			let i = 0;
			while (i < a.length && i < b.length && a[i] === b[i]) i++;
			return [...a.slice(i).fill(".."), ...b.slice(i)].join("/");
		},
		toNamespacedPath: (p) => p,
		dirname(p) {
			if (text(p, "path") === "") return ".";
			const abs = p[0] === "/";
			const [start] = last(p, slash, 1);
			// The separators before the last part go with it, all but the root.
			let end = start - 1;
			if (start <= 1) return abs ? "/" : ".";
			if (abs && end === 1) return "//";
			return p.slice(0, end);
		},
		basename(p, suffix) {
			if (suffix !== undefined) text(suffix, "suffix");
			text(p, "path");
			if (suffix && suffix === p) return "";
			const base = p.slice(...last(p, slash, 0));
			return suffix && base !== suffix && base.endsWith(suffix) ? base.slice(0, -suffix.length) : base;
		},
		extname(p) {
			const base = text(p, "path").slice(...last(p, slash, 0));
			const dot = dotOf(base);
			return dot ? base.slice(dot) : "";
		},
		format: formatOf("/"),
		parse(p) {
			text(p, "path");
			const root = p[0] === "/" ? "/" : "";
			const [start, end] = last(p, slash, root.length);
			const base = p.slice(start, end);
			const dot = dotOf(base);
			return { root, dir: start > root.length ? p.slice(0, start - 1) : root, base, ext: dot ? base.slice(dot) : "", name: dot ? base.slice(0, dot) : base };
		},
		matchesGlob: (p, pattern) => globOf(text(pattern, "pattern"), false).test(text(p, "path")),
		sep: "/",
		delimiter: ":",
	};

	// ---- Windows
	const either = (c) => c === "/" || c === "\\";
	const isDrive = (p) => /^[a-zA-Z]:/.test(p);
	// What a path starts with: the drive or the share, how far that goes,
	// and whether the rest starts at its root.
	const rootOf = (p) => {
		if (isDrive(p)) return p.length > 2 && either(p[2]) ? { device: p.slice(0, 2), end: 3, abs: true } : { device: p.slice(0, 2), end: 2, abs: false };
		if (p === "" || !either(p[0])) return { device: "", end: 0, abs: false };
		const m = p.length > 1 && either(p[1]) ? /^[\\/]{2}([^\\/]+)[\\/]+([^\\/]+)?/.exec(p) : null;
		if (m && (m[1] === "." || m[1] === "?")) return { device: `\\\\${m[1]}`, end: 4, abs: true, raw: true };
		if (m && m[2] !== undefined) return { device: `\\\\${m[1]}\\${m[2]}`, end: m[0].length, abs: true, share: true };
		return { device: "", end: 1, abs: true };
	};
	const win32 = {
		resolve(...args) {
			let device = "";
			let tail = "";
			let abs = false;
			for (let i = args.length - 1; i >= -1; i--) {
				let p;
				if (i >= 0) {
					p = text(args[i], `paths[${i}]`);
					if (p === "") continue;
				} else {
					p = cwd();
					// Another drive than the current folder's: its root.
					if (device !== "" && p.slice(0, 2).toLowerCase() !== device.toLowerCase() && p[2] === "\\") p = `${device}\\`;
				}
				const r = rootOf(p);
				if (r.device !== "") {
					if (device === "") device = r.device;
					else if (r.device.toLowerCase() !== device.toLowerCase()) continue;
				}
				if (abs) {
					if (device !== "") break;
				} else {
					tail = `${p.slice(r.end)}\\${tail}`;
					abs = r.abs;
					if (abs && device !== "") break;
				}
			}
			return `${device}${abs ? "\\" : ""}${parts(tail, either, !abs).join("\\")}` || ".";
		},
		normalize(p) {
			if (text(p, "path") === "") return ".";
			if (p.length === 1) return p === "/" ? "\\" : p;
			const { device, end, abs, share } = rootOf(p);
			if (share && end === p.length) return `${device}\\`;
			let tail = parts(p.slice(end), either, !abs).join("\\");
			if (tail === "" && !abs) tail = ".";
			if (tail !== "" && either(p.at(-1))) tail += "\\";
			// "a/../C:x" is no path on drive C, and "aux:" no device.
			if (!abs && device === "" && (isDrive(tail) || /:(?:$|[\\/])/.test(p))) tail = `.\\${tail}`;
			return `${device}${abs ? "\\" : ""}${tail}`;
		},
		isAbsolute(p) {
			text(p, "path");
			return either(p[0]) || (isDrive(p) && either(p[2]));
		},
		join(...args) {
			const all = args.filter((a) => text(a, "path") !== "");
			if (all.length === 0) return ".";
			let joined = all.join("\\");
			// Only what the first part says is a share's name.
			if (!/^[\\/]{2}[^\\/]/.test(all[0])) joined = joined.replace(/^[\\/]{2,}/, "\\");
			return win32.normalize(joined);
		},
		relative(from, to) {
			text(from, "from");
			text(to, "to");
			if (from === to) return "";
			const fromAll = win32.resolve(from);
			const toAll = win32.resolve(to);
			if (fromAll.toLowerCase() === toAll.toLowerCase()) return "";
			const a = parts(fromAll, either, false);
			const b = parts(toAll, either, false);
			let i = 0;
			while (i < a.length && i < b.length && a[i].toLowerCase() === b[i].toLowerCase()) i++;
			// Another drive or share.
			if (i === 0 || (fromAll.startsWith("\\\\") && i < 2 && fromAll !== toAll)) return toAll;
			return [...a.slice(i).fill(".."), ...b.slice(i)].join("\\");
		},
		toNamespacedPath(p) {
			if (typeof p !== "string" || p.length === 0) return p;
			const all = win32.resolve(p);
			if (all.length <= 2) return p;
			if (all.startsWith("\\\\")) return all[2] !== "?" && all[2] !== "." ? `\\\\?\\UNC\\${all.slice(2)}` : all;
			return isDrive(all) && all[2] === "\\" ? `\\\\?\\${all}` : all;
		},
		dirname(p) {
			if (text(p, "path") === "") return ".";
			if (p.length === 1) return either(p) ? p : ".";
			const r = rootOf(p);
			let from = r.end;
			let share = r.share;
			if (r.raw) {
				const m = /^[\\/]{2}[^\\/]+[\\/]+([^\\/]+)/.exec(p);
				share = m !== null;
				from = m ? m[0].length : 1;
			}
			if (share) {
				if (from === p.length) return p;
				// The separator after a share's name is its root's.
				from++;
			}
			const [start] = last(p, either, from);
			let end = start - 1;
			if (start <= from) end = from;
			if (end <= 0) return ".";
			return p.slice(0, Math.max(end, from));
		},
		basename(p, suffix) {
			if (suffix !== undefined) text(suffix, "suffix");
			text(p, "path");
			if (suffix && suffix === p) return "";
			const base = p.slice(...last(p, either, isDrive(p) ? 2 : 0));
			return suffix && base !== suffix && base.endsWith(suffix) ? base.slice(0, -suffix.length) : base;
		},
		extname(p) {
			const base = text(p, "path").slice(...last(p, either, isDrive(p) ? 2 : 0));
			const dot = dotOf(base);
			return dot ? base.slice(dot) : "";
		},
		format: formatOf("\\"),
		parse(p) {
			text(p, "path");
			if (p === "") return { root: "", dir: "", base: "", ext: "", name: "" };
			const r = rootOf(p);
			let from = r.end;
			if (r.raw) from = /^[\\/]{2}[^\\/]+[\\/]+[^\\/]+/.exec(p)?.[0].length ?? 1;
			if (r.share || (r.raw && from > 1)) from = Math.min(p.length, from + 1);
			const root = p.slice(0, from);
			const [start, end] = last(p, either, from);
			const base = p.slice(start, end);
			const dot = dotOf(base);
			return { root, dir: start > from ? p.slice(0, start - 1) : root, base, ext: dot ? base.slice(dot) : "", name: dot ? base.slice(0, dot) : base };
		},
		matchesGlob: (p, pattern) => globOf(text(pattern, "pattern"), true).test(text(p, "path")),
		sep: "\\",
		delimiter: ";",
	};
	posix.win32 = win32.win32 = win32;
	posix.posix = win32.posix = posix;
	N.path = L.callOp("platform", null) === "win32" ? win32 : posix;
})();
