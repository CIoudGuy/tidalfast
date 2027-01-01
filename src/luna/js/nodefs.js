// Node's `fs` for plugins' native code, over the `fs` ops: the plugin's
// data folder and what the user picked in a file dialog. A descriptor is a
// path and a position here; the file itself is opened for each operation.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = (L.nodeLib ??= {});
	const { Buffer, EventEmitter, nextTick, errno } = N;
	const { Readable, Writable } = N.stream;
	const { callOp } = L;
	const PLATFORM = callOp("platform", null);
	const WINDOWS = PLATFORM === "win32";
	const only = (win, mac, linux) => (WINDOWS ? win : PLATFORM === "darwin" ? mac : linux);
	const constants = {
		F_OK: 0,
		R_OK: 4,
		W_OK: 2,
		X_OK: 1,
		COPYFILE_EXCL: 1,
		COPYFILE_FICLONE: 2,
		COPYFILE_FICLONE_FORCE: 4,
		UV_FS_COPYFILE_EXCL: 1,
		UV_FS_COPYFILE_FICLONE: 2,
		UV_FS_COPYFILE_FICLONE_FORCE: 4,
		O_RDONLY: 0,
		O_WRONLY: 1,
		O_RDWR: 2,
		O_CREAT: only(256, 512, 64),
		O_EXCL: only(1024, 2048, 128),
		O_TRUNC: only(512, 1024, 512),
		O_APPEND: only(8, 8, 1024),
		S_IFMT: 61440,
		S_IFREG: 32768,
		S_IFDIR: 16384,
		S_IFCHR: 8192,
		S_IFLNK: 40960,
		S_IRUSR: 256,
		S_IWUSR: 128,
		UV_DIRENT_UNKNOWN: 0,
		UV_DIRENT_FILE: 1,
		UV_DIRENT_DIR: 2,
		UV_DIRENT_LINK: 3,
		UV_FS_SYMLINK_DIR: 1,
		UV_FS_SYMLINK_JUNCTION: 2,
	};

	// ---- errors in Node's words
	const problem = (code, syscall, path, dest, note) => {
		const e = new Error(`${code}: ${N.saysOf(code) ?? "unknown error"}, ${syscall}${path === undefined ? "" : ` '${path}'`}${dest === undefined ? "" : ` -> '${dest}'`}${note ? ` (${note})` : ""}`);
		Object.assign(e, { errno: errno[code] ?? -1, code, syscall });
		if (path !== undefined) e.path = path;
		if (dest !== undefined) e.dest = dest;
		return e;
	};
	const refused = (e, syscall, path, dest) => {
		const code = /^(E[A-Z]+):/.exec(e?.message)?.[1];
		if (!code) return e;
		// What only this app says (the plugin's folder, its quota) is kept.
		const note = /outside this plugin's data folder/.test(e.message) ? "outside this plugin's data folder" : /\((a plugin may [^)]*)\)/.exec(e.message)?.[1];
		return problem(code, syscall, path, dest, note);
	};
	const pathOf = (p, name = "path") => {
		if (p instanceof URL) p = N.url.fileURLToPath(p);
		else if (p instanceof Uint8Array) p = Buffer.from(p.buffer, p.byteOffset, p.byteLength).toString();
		if (typeof p !== "string") throw N.argType(name, "of type string or an instance of Buffer or URL", p);
		if (p.includes("\0")) throw N.error(TypeError, "ERR_INVALID_ARG_VALUE", `The argument '${name}' must be a string, Uint8Array, or URL without null bytes. Received ${N.inspect(p)}`);
		return p;
	};
	const isFd = (p) => typeof p === "number";
	const encodingOf = (o) => (typeof o === "string" ? o : o?.encoding);

	// ---- what a file is
	const isKind = (s, kind) => (Number(s.mode) & constants.S_IFMT) === kind;
	class StatsBase {
		constructor(s, big) {
			const n = big ? (v) => BigInt(Math.trunc(v)) : (v) => v;
			const times = { atimeMs: s.atimeMs ?? s.mtimeMs, mtimeMs: s.mtimeMs, ctimeMs: s.mtimeMs, birthtimeMs: s.birthtimeMs ?? s.mtimeMs };
			Object.assign(this, { dev: n(0), mode: n(s.mode), nlink: n(1), uid: n(0), gid: n(0), rdev: n(0), blksize: n(4096), ino: n(0), size: n(s.size), blocks: n(Math.ceil(s.size / 512)) });
			for (const [k, v] of Object.entries(times)) this[k] = n(v);
			if (big) for (const [k, v] of Object.entries(times)) this[k.replace("Ms", "Ns")] = BigInt(Math.round(v * 1000)) * 1000n;
		}
		isDirectory() {
			return isKind(this, constants.S_IFDIR);
		}
		isFile() {
			return isKind(this, constants.S_IFREG);
		}
		isBlockDevice() {
			return false;
		}
		isCharacterDevice() {
			return false;
		}
		isSymbolicLink() {
			return false;
		}
		isFIFO() {
			return false;
		}
		isSocket() {
			return false;
		}
	}
	for (const k of ["atime", "mtime", "ctime", "birthtime"])
		Object.defineProperty(StatsBase.prototype, k, {
			configurable: true,
			enumerable: true,
			get() {
				return new Date(Number(this[`${k}Ms`]));
			},
			set(v) {
				Object.defineProperty(this, k, { value: v, writable: true, enumerable: true, configurable: true });
			},
		});
	class Stats extends StatsBase {}
	class BigIntStats extends StatsBase {}
	const kType = Symbol("type");
	class Dirent {
		constructor(name, dir, parentPath) {
			this.name = name;
			this.parentPath = parentPath;
			this[kType] = dir ? constants.UV_DIRENT_DIR : constants.UV_DIRENT_FILE;
			// Older Node versions called it `path`.
			Object.defineProperty(this, "path", { value: parentPath, writable: true, configurable: true });
		}
		isDirectory() {
			return this[kType] === constants.UV_DIRENT_DIR;
		}
		isFile() {
			return this[kType] === constants.UV_DIRENT_FILE;
		}
		isBlockDevice() {
			return false;
		}
		isCharacterDevice() {
			return false;
		}
		isSymbolicLink() {
			return false;
		}
		isFIFO() {
			return false;
		}
		isSocket() {
			return false;
		}
	}

	// ---- open modes
	const MODES = { r: [1, 0], "r+": [1, 1], w: [0, 1, "ct"], "w+": [1, 1, "ct"], a: [0, 1, "ca"], "a+": [1, 1, "ca"] };
	const modeOf = (flags) => {
		flags ??= "r";
		if (typeof flags === "number") {
			const has = (f) => (flags & constants[f]) !== 0;
			const way = flags & 3;
			return { read: way !== 1, write: way !== 0, create: has("O_CREAT"), excl: has("O_EXCL"), trunc: has("O_TRUNC"), append: has("O_APPEND") };
		}
		const text = String(flags);
		const m = MODES[text.replace(/[xs]/, "")];
		if (!m || (text.includes("x") && !m[2])) throw N.error(TypeError, "ERR_INVALID_ARG_VALUE", `The argument 'flags' is invalid. Received ${N.inspect(flags)}`);
		const [read, write, more = ""] = m;
		return { read: !!read, write: !!write, create: more.includes("c"), trunc: more.includes("t"), append: more.includes("a"), excl: text.includes("x") };
	};

	// Open files of every plugin, by number: a number counts for its own
	// plugin only.
	const fds = new Map();
	let nextFd = 3;
	N.closeFiles = (plugin) => {
		for (const [fd, f] of fds) if (f.plugin === plugin) fds.delete(fd);
	};
	const badFd = (syscall) => problem("EBADF", syscall);

	// Answers of the asynchronous functions. Now and then one waits for the
	// timers' turn, so that a long loop over a file does not hold up the rest.
	let answers = 0;
	const soon = (fn) => {
		if (++answers % 16 === 0) L.internalTimeout(fn, 0);
		else nextTick(fn);
	};

	N.makeFs = (plugin) => {
		const op = (name, syscall, p, extra, dest) => {
			try {
				return callOp("fs", { op: name, path: p, ...extra, plugin });
			} catch (e) {
				throw refused(e, syscall, p, dest);
			}
		};
		// Reads and writes carry the bytes beside the JSON, not as base64: a
		// 100 MB model's base64 copies would not fit the plugins' memory.
		const bytesOp = (name, syscall, p, extra, data) => {
			try {
				return L.fsBytes({ op: name, path: p, ...extra, plugin }, data);
			} catch (e) {
				throw refused(e, syscall, p);
			}
		};
		const whole = (u8) => (u8.byteOffset === 0 && u8.byteLength === u8.buffer.byteLength && u8.buffer instanceof ArrayBuffer ? u8.buffer : new Uint8Array(u8).buffer);
		const viewOf = (d, enc, name = "data") => {
			if (typeof d === "string") return Buffer.from(d, enc && enc !== "buffer" ? enc : "utf8");
			if (ArrayBuffer.isView(d)) return new Uint8Array(d.buffer, d.byteOffset, d.byteLength);
			if (d instanceof ArrayBuffer) return new Uint8Array(d);
			throw N.argType(name, "of type string or an instance of Buffer, TypedArray, or DataView", d);
		};
		const statNow = (p, syscall = "stat") => op("stat", syscall, p);
		const there = (p) => {
			try {
				return !!callOp("fs", { op: "exists", path: p, plugin });
			} catch {
				return false;
			}
		};
		const file = (fd, syscall) => {
			if (!Number.isInteger(fd)) throw N.argType("fd", "of type number", fd);
			const f = fds.get(fd);
			if (!f || f.plugin !== plugin) throw badFd(syscall);
			return f;
		};

		// ---- whole files
		const openSync = (p, flags, _mode) => {
			p = pathOf(p);
			const m = modeOf(flags);
			if (m.create && m.excl && there(p)) throw problem("EEXIST", "open", p);
			if (!m.create || !m.trunc || there(p)) {
				let s;
				try {
					s = statNow(p, "open");
				} catch (e) {
					if (!m.create || e.code !== "ENOENT") throw e;
				}
				if (s?.dir && m.write) throw problem("EISDIR", "open", p);
				if (!s || (m.trunc && s.size > 0)) bytesOp("write", "open", p, { append: false }, new ArrayBuffer(0));
			} else bytesOp("write", "open", p, { append: false }, new ArrayBuffer(0));
			const fd = nextFd++;
			fds.set(fd, { plugin, path: p, pos: 0, ...m });
			return fd;
		};
		const closeSync = (fd) => {
			file(fd, "close");
			fds.delete(fd);
		};
		const PIECE = 4 * 1024 * 1024;
		const readAt = (f, into, pos) => {
			if (!f.read) throw badFd("read");
			const own = pos === null || pos === undefined || pos < 0;
			const from = own ? f.pos : Number(pos);
			let got = 0;
			while (got < into.byteLength) {
				const want = Math.min(PIECE, into.byteLength - got);
				let chunk;
				try {
					chunk = new Uint8Array(bytesOp("read", "read", f.path, { offset: from + got, length: want }));
				} catch (e) {
					if (["EACCES", "EPERM", "EIO"].includes(e.code) && statNow(f.path, "read").dir) throw problem("EISDIR", "read");
					throw e;
				}
				into.set(chunk, got);
				got += chunk.byteLength;
				if (chunk.byteLength < want) break;
			}
			if (own) f.pos = from + got;
			return got;
		};
		const writeAt = (f, data, pos) => {
			if (!f.write) throw badFd("write");
			if (data.byteLength === 0) return 0;
			const own = pos === null || pos === undefined || pos < 0;
			if (f.append) bytesOp("write", "write", f.path, { append: true }, whole(data));
			else {
				const at = own ? f.pos : Number(pos);
				bytesOp("writeAt", "write", f.path, { offset: at }, whole(data));
				if (own) f.pos = at + data.byteLength;
			}
			return data.byteLength;
		};
		const readAll = (p, o) => {
			const enc = encodingOf(o);
			if (enc && enc !== "buffer" && !Buffer.isEncoding(enc)) throw N.error(TypeError, "ERR_INVALID_ARG_VALUE", `The argument 'encoding' is invalid encoding. Received ${N.inspect(enc)}`);
			let b;
			if (isFd(p)) {
				const f = file(p, "read");
				b = Buffer.alloc(Math.max(0, statNow(f.path, "read").size - f.pos));
				b = b.subarray(0, readAt(f, b));
			} else {
				p = pathOf(p);
				try {
					b = Buffer.from(bytesOp("read", "open", p, {}));
				} catch (e) {
					if (e.code !== "ENOENT" && there(p) && statNow(p).dir) throw problem("EISDIR", "read");
					throw e;
				}
			}
			return enc && enc !== "buffer" ? b.toString(enc) : b;
		};
		const writeAll = (p, data, o, flag) => {
			flag = (typeof o === "object" && o?.flag) || flag;
			const bytes = viewOf(data, encodingOf(o));
			if (isFd(p)) return void writeAt(file(p, "write"), bytes);
			p = pathOf(p);
			const m = modeOf(flag);
			if (!m.write) throw badFd("write");
			if (m.excl && there(p)) throw problem("EEXIST", "open", p);
			if (m.append || m.trunc) {
				if (there(p) && statNow(p, "open").dir) throw problem("EISDIR", "open", p);
				return void bytesOp("write", "open", p, { append: m.append }, whole(bytes));
			}
			const fd = openSync(p, flag);
			try {
				writeAt(file(fd, "write"), bytes);
			} finally {
				fds.delete(fd);
			}
		};
		const statSync = (p, o, syscall = "stat") => {
			p = pathOf(p);
			let s;
			try {
				s = statNow(p, syscall);
			} catch (e) {
				if (o?.throwIfNoEntry === false && (e.code === "ENOENT" || e.code === "ENOTDIR")) return undefined;
				throw e;
			}
			return o?.bigint ? new BigIntStats(s, true) : new Stats(s);
		};
		const joinPath = (a, b) => (a.endsWith("/") || a.endsWith(N.path.sep) ? a + b : a + N.path.sep + b);
		const readdirSync = (p, o) => {
			p = pathOf(p);
			const out = [];
			const enc = encodingOf(o);
			const named = (s) => (enc === "buffer" ? Buffer.from(s) : s);
			const list = (dir, lead) => {
				let found;
				try {
					found = op("readdir", "scandir", dir);
				} catch (e) {
					if (e.code !== "ENOENT" && there(dir) && !statNow(dir).dir) throw problem("ENOTDIR", "scandir", dir);
					throw e;
				}
				for (const e of found) {
					out.push(o?.withFileTypes ? new Dirent(named(e.name), e.dir, dir) : named(lead ? joinPath(lead, e.name) : e.name));
					if (o?.recursive && e.dir) list(joinPath(dir, e.name), lead ? joinPath(lead, e.name) : e.name);
				}
			};
			list(p, "");
			return out;
		};
		const mkdirSync = (p, o) => {
			p = pathOf(p);
			const recursive = !!(o && typeof o === "object" && o.recursive);
			const first = op("mkdir", "mkdir", p, { recursive });
			return recursive && typeof first === "string" ? first : undefined;
		};
		const unlinkSync = (p) => {
			p = pathOf(p);
			if (there(p) && statNow(p, "unlink").dir) throw problem(PLATFORM === "linux" ? "EISDIR" : "EPERM", "unlink", p);
			op("remove", "unlink", p, { recursive: false });
		};
		const rmdirSync = (p, o) => {
			p = pathOf(p);
			if (there(p) && !statNow(p, "rmdir").dir) throw problem(WINDOWS ? "ENOENT" : "ENOTDIR", "rmdir", p);
			op("remove", "rmdir", p, { recursive: !!o?.recursive });
		};
		const rmSync = (p, o) => {
			p = pathOf(p);
			let s;
			try {
				s = statNow(p, "lstat");
			} catch (e) {
				if (o?.force && e.code === "ENOENT") return;
				throw e;
			}
			if (s.dir && !o?.recursive) throw Object.assign(N.error(Error, "ERR_FS_EISDIR", `Path is a directory: rm returned EISDIR (is a directory) ${p}`), { name: "SystemError", errno: 21, syscall: "rm", path: p });
			op("remove", "rm", p, { recursive: !!o?.recursive });
		};
		const renameSync = (a, b) => {
			a = pathOf(a, "oldPath");
			b = pathOf(b, "newPath");
			op("rename", "rename", a, { to: b }, b);
		};
		const copyFileSync = (a, b, mode = 0) => {
			a = pathOf(a, "src");
			b = pathOf(b, "dest");
			if (mode & constants.COPYFILE_EXCL && there(b)) throw problem("EEXIST", "copyfile", a, b);
			op("copy", "copyfile", a, { to: b }, b);
		};
		const realOrNorm = (p) => {
			try {
				return realpathSync(p);
			} catch {
				const d = N.path.dirname(p);
				if (d === p) return N.path.resolve(p);
				return N.path.join(realOrNorm(d), N.path.basename(p));
			}
		};
		const isSameOrInside = (src, dest) => {
			const clean = (p) => {
				const s = N.path.resolve(realOrNorm(N.path.normalize(p)));
				return WINDOWS ? s.toLowerCase() : s;
			};
			const s = clean(src);
			const d = clean(dest);
			if (s === d) return true;
			const rel = N.path.relative(s, d);
			return rel === "" || (rel !== ".." && !rel.startsWith(`..${N.path.sep}`) && !rel.startsWith("../") && !N.path.isAbsolute(rel));
		};
		const cpSync = (a, b, o = {}) => {
			a = pathOf(a, "src");
			b = pathOf(b, "dest");
			if (o.filter && !o.filter(a, b)) return;
			if (!statNow(a, "cp").dir) {
				if (there(b) && o.force === false) {
					if (o.errorOnExist) throw N.error(Error, "ERR_FS_CP_EEXIST", `Target already exists: cp returned EEXIST (${b} already exists) ${b}`);
					return;
				}
				mkdirSync(N.path.dirname(b), { recursive: true });
				return copyFileSync(a, b);
			}
			if (!o.recursive) throw N.error(Error, "ERR_FS_EISDIR", `Recursive option not enabled, cannot copy a directory: cp returned EISDIR (${a} is a directory (not copied)) ${a}`);
			if (isSameOrInside(a, b)) throw N.error(Error, "ERR_FS_CP_EINVAL", `Invalid src or dest: cp returned EINVAL (cannot copy ${a} to a subdirectory of self ${b})`);
			mkdirSync(b, { recursive: true });
			for (const name of readdirSync(a)) cpSync(joinPath(a, name), joinPath(b, name), o);
		};
		const realpathSync = (p) => op("realpath", "realpath", pathOf(p));
		realpathSync.native = realpathSync;
		const accessSync = (p, _mode) => {
			p = pathOf(p);
			let found;
			try {
				found = callOp("fs", { op: "exists", path: p, plugin });
			} catch (e) {
				throw refused(e, "access", p);
			}
			if (!found) throw problem("ENOENT", "access", p);
		};
		const secondsOf = (t) => (t instanceof Date ? t.getTime() : (typeof t === "bigint" ? Number(t) : Number.isFinite(+t) ? +t : Date.parse(t) / 1000) * 1000);
		const utimesSync = (p, atime, mtime) => void op("utimes", "utime", pathOf(p), { atime: secondsOf(atime), mtime: secondsOf(mtime) });
		// A length that is no whole number is refused, as in Node: taken for
		// 0 it would empty the file.
		const lengthOf = (len) => {
			if (typeof len !== "number") throw N.argType("len", "of type number", len);
			if (!Number.isSafeInteger(len)) throw N.error(RangeError, "ERR_OUT_OF_RANGE", `The value of "len" is out of range. It must be ${Number.isInteger(len) ? ">= -9007199254740991 && <= 9007199254740991" : "an integer"}. Received ${len}`);
			return Math.max(0, len);
		};
		const truncateSync = (p, len = 0) => {
			if (isFd(p)) return ftruncateSync(p, len);
			op("truncate", "open", pathOf(p), { size: lengthOf(len) });
		};
		const ftruncateSync = (fd, len = 0) => {
			const f = file(fd, "ftruncate");
			if (!f.write) throw problem("EINVAL", "ftruncate");
			op("truncate", "ftruncate", f.path, { size: lengthOf(len) });
		};

		// ---- descriptors: `read(fd, buffer, offset, length, position)` and
		// its other forms
		const span = (buffer, offset, length, name) => {
			const view = ArrayBuffer.isView(buffer) ? new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength) : buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : null;
			if (!view) throw N.argType("buffer", "an instance of Buffer, TypedArray, or DataView", buffer);
			offset = Number(offset ?? 0);
			length = length === undefined || length === null ? view.byteLength - offset : Number(length);
			if (!(offset >= 0 && offset <= view.byteLength)) throw N.error(RangeError, "ERR_OUT_OF_RANGE", `The value of "offset" is out of range. It must be >= 0 && <= ${view.byteLength}. Received ${offset}`);
			if (!(length >= 0 && length <= view.byteLength - offset)) throw N.error(RangeError, "ERR_OUT_OF_RANGE", `The value of "length" is out of range. It must be >= 0 && <= ${view.byteLength - offset}. Received ${length}`);
			return view.subarray(offset, offset + length);
		};
		const readSync = (fd, buffer, offset, length, position) => {
			if (offset !== null && typeof offset === "object") ({ offset, length, position } = offset);
			const f = file(fd, "read");
			const into = span(buffer, offset, length);
			return into.byteLength === 0 ? 0 : readAt(f, into, position);
		};
		const writeSync = (fd, data, offset, length, position) => {
			const f = file(fd, "write");
			// (fd, string, position, encoding)
			if (typeof data === "string") return writeAt(f, viewOf(data, length), offset);
			if (offset !== null && typeof offset === "object") ({ offset, length, position } = offset);
			return writeAt(f, span(data, offset, length), position);
		};
		const each = (list, position, run) => {
			let total = 0;
			for (const b of list) {
				const n = run(b, typeof position === "number" ? position + total : null);
				total += n;
				if (n < b.byteLength) break;
			}
			return total;
		};
		const readvSync = (fd, list, position) => each(list, position, (b, at) => readSync(fd, b, 0, b.byteLength, at));
		const writevSync = (fd, list, position) => each(list, position, (b, at) => writeSync(fd, b, 0, b.byteLength, at));
		const fstatSync = (fd, o) => statSync(file(fd, "fstat").path, o, "fstat");
		const checked = (syscall, then) => (fd, ...a) => {
			file(fd, syscall);
			return then?.(fd, ...a);
		};
		const noLinks = (syscall) => (a, b) => {
			throw problem("EPERM", syscall, pathOf(a), b === undefined ? undefined : pathOf(b));
		};
		const sync = {
			openSync,
			closeSync,
			readSync,
			readvSync,
			writeSync,
			writevSync,
			fstatSync,
			ftruncateSync,
			fsyncSync: checked("fsync"),
			fdatasyncSync: checked("fdatasync"),
			futimesSync: checked("futime", (fd, a, m) => utimesSync(file(fd, "futime").path, a, m)),
			fchmodSync: checked("fchmod", (fd, mode) => sync.chmodSync(file(fd, "fchmod").path, mode)),
			fchownSync: checked("fchown"),
			existsSync: (p) => {
				try {
					return there(pathOf(p));
				} catch {
					return false;
				}
			},
			readFileSync: readAll,
			writeFileSync: (p, d, o) => writeAll(p, d, o, "w"),
			appendFileSync: (p, d, o) => writeAll(p, d, o, "a"),
			mkdirSync,
			mkdtempSync: (prefix, o) => {
				const p = `${pathOf(prefix, "prefix")}${Array.from({ length: 6 }, () => "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"[Math.floor(Math.random() * 62)]).join("")}`;
				op("mkdir", "mkdtemp", p, { recursive: true });
				return encodingOf(o) === "buffer" ? Buffer.from(realpathSync(p)) : realpathSync(p);
			},
			readdirSync,
			opendirSync: (p) => new Dir(pathOf(p), readdirSync(p, { withFileTypes: true })),
			statSync,
			lstatSync: (p, o) => statSync(p, o, "lstat"),
			unlinkSync,
			rmdirSync,
			rmSync,
			renameSync,
			copyFileSync,
			cpSync,
			realpathSync,
			accessSync,
			chmodSync: (p, mode) => void op("chmod", "chmod", pathOf(p), { mode: typeof mode === "string" ? Number.parseInt(mode, 8) : Number(mode) || 0 }),
			lchmodSync: () => {},
			chownSync: (p) => accessSync(p),
			lchownSync: (p) => accessSync(p),
			utimesSync,
			lutimesSync: utimesSync,
			truncateSync,
			readlinkSync: (p) => {
				p = pathOf(p);
				statNow(p, "readlink");
				throw problem(WINDOWS ? "UNKNOWN" : "EINVAL", "readlink", p);
			},
			// Links could lead out of the plugin's folder.
			symlinkSync: noLinks("symlink"),
			linkSync: noLinks("link"),
		};
		if (PLATFORM !== "darwin") delete sync.lchmodSync;
		class Dir {
			constructor(path, list) {
				this.path = path;
				Object.defineProperty(this, "_list", { value: list });
			}
			readSync() {
				return this._list.shift() ?? null;
			}
			read(cb) {
				if (typeof cb === "function") return void soon(() => cb(null, this.readSync()));
				return new Promise((r) => soon(() => r(this.readSync())));
			}
			closeSync() {}
			close(cb) {
				if (typeof cb === "function") return void soon(() => cb(null));
				return new Promise((r) => soon(r));
			}
			async *entries() {
				for (let e; (e = await this.read()) !== null; ) yield e;
			}
			[Symbol.asyncIterator]() {
				return this.entries();
			}
		}

		// ---- streams
		const kFs = Symbol("kFs");
		const openIt = function (cb) {
			const { flags, mode } = this;
			if (this.fd !== null) return void cb();
			this[kFs].open(this.path, flags, mode, (e, fd) => {
				if (e) return void cb(e);
				this.fd = fd;
				cb();
				this.emit("open", fd);
				this.emit("ready");
			});
		};
		const closeIt = function (e, cb) {
			if (this.fd === null || this.handle) {
				this.handle?.close().then(
					() => cb(e),
					(e2) => cb(e ?? e2),
				);
				if (!this.handle) cb(e);
				return;
			}
			const fd = this.fd;
			this.fd = null;
			this[kFs].close(fd, (e2) => cb(e ?? e2));
		};
		const setUp = (s, p, o, flags) => {
			s.fd = o.fd === undefined || o.fd === null ? null : typeof o.fd === "number" ? o.fd : o.fd.fd;
			if (o.fd && typeof o.fd === "object") s.handle = o.fd;
			s.path = s.fd === null ? (p instanceof Uint8Array ? p : pathOf(p)) : undefined;
			s.flags = o.flags ?? o.flag ?? flags;
			s.mode = o.mode ?? 0o666;
			s.start = o.start;
			s.pos = o.start;
			s[kFs] = { open: callbacks.open, close: callbacks.close, read: callbacks.read, write: callbacks.write, ...o.fs };
			for (const k of ["start", "end"]) {
				const v = o[k];
				if (v === undefined || (k === "end" && v === Infinity)) continue;
				if (typeof v !== "number") throw N.argType(k, "of type number", v);
				if (!Number.isSafeInteger(v) || v < 0) throw N.error(RangeError, "ERR_OUT_OF_RANGE", `The value of "${k}" is out of range. It must be ${Number.isInteger(v) ? ">= 0 && <= 9007199254740991" : "an integer"}. Received ${v}`);
			}
		};
		const optionsOf = (o) => (typeof o === "string" ? { encoding: o } : { ...o });
		function ReadStream(p, o) {
			if (!(this instanceof ReadStream)) return new ReadStream(p, o);
			o = optionsOf(o);
			o.highWaterMark ??= 64 * 1024;
			setUp(this, p, o, "r");
			this.end = o.end ?? Infinity;
			this.bytesRead = 0;
			if (this.start !== undefined && this.end !== Infinity && this.start > this.end) throw N.error(RangeError, "ERR_OUT_OF_RANGE", `The value of "start" is out of range. It must be <= "end" (here: ${this.end}). Received ${this.start}`);
			Readable.call(this, { highWaterMark: o.highWaterMark, encoding: o.encoding, emitClose: o.emitClose, autoDestroy: o.autoClose !== false, signal: o.signal });
		}
		Object.setPrototypeOf(ReadStream.prototype, Readable.prototype);
		Object.setPrototypeOf(ReadStream, Readable);
		Object.assign(ReadStream.prototype, {
			_construct: openIt,
			_destroy: closeIt,
			_read(n) {
				n = this.pos !== undefined ? Math.min(this.end - this.pos + 1, n) : Math.min(this.end - this.bytesRead + 1, n);
				if (n <= 0) return void this.push(null);
				const buf = Buffer.alloc(n);
				this[kFs].read(this.fd, buf, 0, n, this.pos ?? null, (e, got) => {
					if (this.destroyed) return;
					if (e) return void this.destroy(e);
					this.bytesRead += got;
					if (this.pos !== undefined) this.pos += got;
					this.push(got > 0 ? buf.subarray(0, got) : null);
				});
			},
			close(cb) {
				if (typeof cb === "function") N.stream.finished(this, () => cb());
				this.destroy(null);
			},
		});
		function WriteStream(p, o) {
			if (!(this instanceof WriteStream)) return new WriteStream(p, o);
			o = optionsOf(o);
			setUp(this, p, o, "w");
			this.bytesWritten = 0;
			Writable.call(this, { highWaterMark: o.highWaterMark, emitClose: o.emitClose, autoDestroy: o.autoClose !== false, signal: o.signal, decodeStrings: true });
			this._noClose = o.autoClose === false;
			if (o.encoding) this.setDefaultEncoding(o.encoding);
		}
		Object.setPrototypeOf(WriteStream.prototype, Writable.prototype);
		Object.setPrototypeOf(WriteStream, Writable);
		const wrote = (s, cb) => (e, n) => {
			if (e) return void cb(e);
			s.bytesWritten += n;
			if (s.pos !== undefined) s.pos += n;
			cb();
		};
		Object.assign(WriteStream.prototype, {
			_construct: openIt,
			_destroy: closeIt,
			_write(chunk, _encoding, cb) {
				this[kFs].write(this.fd, chunk, 0, chunk.length, this.pos ?? null, wrote(this, cb));
			},
			_writev(chunks, cb) {
				const all = Buffer.concat(chunks.map((c) => c.chunk));
				this[kFs].write(this.fd, all, 0, all.length, this.pos ?? null, wrote(this, cb));
			},
			close(cb) {
				if (typeof cb === "function") {
					if (this.closed) return void nextTick(cb);
					this.on("close", cb);
				}
				if (this._noClose) this.on("finish", this.destroy);
				this.end();
			},
			destroySoon: Writable.prototype.end,
		});
		for (const C of [ReadStream, WriteStream])
			Object.defineProperty(C.prototype, "pending", {
				configurable: true,
				get() {
					return this.fd === null;
				},
			});

		// ---- the callback functions, and the promises
		const callbacks = {};
		const promises = { constants };
		const kPromisify = Symbol.for("nodejs.util.promisify.custom");
		// What a callback gets beside its value (`read` also hands the buffer).
		const beside = { read: (a) => [a[1]], readv: (a) => [a[1]], write: (a) => [a[1]], writev: (a) => [a[1]] };
		const later = (base, fn) => (...a) => {
			const cb = typeof a.at(-1) === "function" ? a.pop() : () => {};
			let r;
			try {
				r = fn(...a);
			} catch (e) {
				if (e.code === "ERR_INVALID_ARG_TYPE" || e.code === "ERR_OUT_OF_RANGE" || e.code === "ERR_INVALID_ARG_VALUE") throw e;
				return void soon(() => cb(e));
			}
			soon(() => (r === undefined ? cb(null) : cb(null, r, ...(beside[base]?.(a) ?? []))));
		};
		const promised = (fn) => (...a) =>
			new Promise((resolve, reject) => {
				let r;
				try {
					r = fn(...a);
				} catch (e) {
					return void soon(() => reject(e));
				}
				soon(() => resolve(r));
			});
		for (const [name, fn] of Object.entries(sync)) {
			const base = name.slice(0, -4);
			callbacks[base] = later(base, fn);
			if (!/^(?:exists|open|close|read|readv|write|writev|f[a-z]*)$/.test(base)) promises[base] = promised(fn);
		}
		// The descriptor first, then what `read(fd[, buffer][, options], cb)` left out.
		callbacks.read = (fd, buffer, offset, length, position, cb) => {
			if (typeof buffer === "function") [cb, buffer, offset] = [buffer, undefined, undefined];
			else if (typeof offset === "function") {
				cb = offset;
				offset = undefined;
				if (!ArrayBuffer.isView(buffer)) ({ buffer, offset, length, position } = buffer ?? {});
			} else if (typeof length === "function") {
				cb = length;
				({ offset, length, position } = offset ?? {});
			} else if (typeof position === "function") [cb, position] = [position, null];
			buffer ??= Buffer.alloc(16384);
			callbacks._read(fd, buffer, offset, length, position, cb);
		};
		callbacks._read = later("read", readSync);
		Object.defineProperty(callbacks, "_read", { enumerable: false });
		callbacks.exists = (p, cb) => {
			const r = sync.existsSync(p);
			soon(() => cb(r));
		};
		callbacks.exists[kPromisify] = (p) => new Promise((r) => callbacks.exists(p, r));
		const named = (base, field) => {
			callbacks[base][kPromisify] = (...a) => new Promise((resolve, reject) => callbacks[base](...a, (e, n, b) => (e ? reject(e) : resolve({ [field]: n, [base.endsWith("v") ? "buffers" : "buffer"]: b }))));
		};
		named("read", "bytesRead");
		named("readv", "bytesRead");
		named("write", "bytesWritten");
		named("writev", "bytesWritten");
		callbacks.realpath.native = callbacks.realpath;

		// Data that comes in pieces: a stream, an iterable, a web stream.
		const pieces = (d) => d !== null && typeof d === "object" && !ArrayBuffer.isView(d) && !(d instanceof ArrayBuffer) && (typeof d[Symbol.asyncIterator] === "function" || typeof d[Symbol.iterator] === "function");
		const stopIf = (signal) => {
			if (signal?.aborted) throw N.abortError(signal.reason);
		};
		const pour = async (handle, data, o) => {
			for await (const chunk of data) {
				stopIf(o?.signal);
				await handle.write(viewOf(chunk, encodingOf(o)));
			}
		};
		const writePromised = (flag) => async (p, data, o) => {
			stopIf(o?.signal);
			if (p instanceof FileHandle) return flag === "a" ? p.appendFile(data, o) : p.writeFile(data, o);
			if (!pieces(data)) return void (await promised(writeAll)(p, data, o, flag));
			const handle = await promises.open(p, o?.flag ?? flag);
			try {
				await pour(handle, data, o);
			} finally {
				await handle.close();
			}
		};
		promises.writeFile = writePromised("w");
		promises.appendFile = writePromised("a");
		promises.readFile = async (p, o) => {
			stopIf(o?.signal);
			return p instanceof FileHandle ? p.readFile(o) : promised(readAll)(p, o);
		};
		promises.stat = promised((p, o) => statSync(p, o));
		promises.open = (p, flags, mode) => promised(openSync)(p, flags ?? "r", mode).then((fd) => new FileHandle(fd));
		promises.watch = async function* () {};
		class FileHandle extends EventEmitter {
			constructor(fd) {
				super();
				Object.defineProperty(this, "_fd", { value: fd, writable: true });
			}
			get fd() {
				return this._fd;
			}
			getAsyncId() {
				return 0;
			}
			read(buffer, offset, length, position) {
				if (buffer === undefined || buffer === null || (!ArrayBuffer.isView(buffer) && typeof buffer === "object" && !(buffer instanceof ArrayBuffer))) ({ buffer = Buffer.alloc(16384), offset, length, position } = buffer ?? {});
				else if (offset !== null && typeof offset === "object") ({ offset, length, position } = offset);
				return promised(readSync)(this._fd, buffer, offset, length, position).then((bytesRead) => ({ bytesRead, buffer }));
			}
			readv(buffers, position) {
				return promised(readvSync)(this._fd, buffers, position).then((bytesRead) => ({ bytesRead, buffers }));
			}
			write(buffer, offset, length, position) {
				return promised(writeSync)(this._fd, buffer, offset, length, position).then((bytesWritten) => ({ bytesWritten, buffer }));
			}
			writev(buffers, position) {
				return promised(writevSync)(this._fd, buffers, position).then((bytesWritten) => ({ bytesWritten, buffers }));
			}
			readFile(o) {
				return promised(readAll)(this._fd, o);
			}
			async writeFile(data, o) {
				if (pieces(data)) await pour(this, data, o);
				else await promised(writeAll)(this._fd, data, o, "w");
			}
			appendFile(data, o) {
				return this.writeFile(data, o);
			}
			stat(o) {
				return promised(fstatSync)(this._fd, o);
			}
			truncate(len) {
				return promised(ftruncateSync)(this._fd, len);
			}
			sync() {
				return promised(sync.fsyncSync)(this._fd);
			}
			datasync() {
				return promised(sync.fdatasyncSync)(this._fd);
			}
			utimes(a, m) {
				return promised(sync.futimesSync)(this._fd, a, m);
			}
			chmod(mode) {
				return promised(sync.fchmodSync)(this._fd, mode);
			}
			chown() {
				return promised(sync.fchownSync)(this._fd);
			}
			async close() {
				if (this._fd === -1) return;
				const fd = this._fd;
				this._fd = -1;
				await promised(closeSync)(fd);
				this.emit("close");
			}
			createReadStream(o) {
				return new ReadStream(undefined, { ...optionsOf(o), fd: this });
			}
			createWriteStream(o) {
				return new WriteStream(undefined, { ...optionsOf(o), fd: this });
			}
			readLines(o) {
				return N.readline.createInterface({ input: this.createReadStream(o), crlfDelay: Infinity });
			}
			readableWebStream() {
				return Readable.toWeb(this.createReadStream());
			}
			[Symbol.asyncDispose ?? "asyncDispose"]() {
				return this.close();
			}
		}
		// Nothing tells of changes; what waits for one waits.
		const watcher = () => Object.assign(new EventEmitter(), { close() {}, ref() { return this; }, unref() { return this; }, start() {}, stop() {} });
		const fs = {
			...sync,
			...callbacks,
			promises,
			constants,
			F_OK: 0,
			R_OK: 4,
			W_OK: 2,
			X_OK: 1,
			Stats,
			Dirent,
			Dir,
			ReadStream,
			WriteStream,
			FileReadStream: ReadStream,
			FileWriteStream: WriteStream,
			createReadStream: (p, o) => new ReadStream(p, o),
			createWriteStream: (p, o) => new WriteStream(p, o),
			openAsBlob: async (p, o) => new g.Blob([await promises.readFile(p)], { type: o?.type ?? "" }),
			watch: watcher,
			watchFile: watcher,
			unwatchFile: () => {},
			_toUnixTimestamp: (t) => secondsOf(t) / 1000,
		};
		fs.default = fs;
		promises.default = promises;
		return fs;
	};
})();
