// @luna/lib on top of Tidalfast: PlayState, MediaItem, redux
// intercept/actions, ContextMenu, StyleTag, observe and friends. Track,
// album, artist and playlist data come from the host as TIDAL API JSON.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { callOp, callOpAsync } = L;
	const core = L.core;
	const { Tracer, reduxStore, interceptors, buildActions, Signal } = core;

	const unloads = new Set();
	const { trace: libTrace, errSignal } = Tracer("[@luna/lib]");

	// ---------------------------------------------------------------- helpers
	const memoize = (fn) => {
		const cache = new Map();
		const memo = (...args) => {
			const key = JSON.stringify(args);
			if (cache.has(key)) return cache.get(key);
			const v = fn(...args);
			cache.set(key, v);
			if (v instanceof Promise) v.catch(() => cache.delete(key));
			return v;
		};
		// As TidaLuna's helper: `clear()` forgets every answer, `clear(...args)` that call's.
		memo.clear = (...args) => (args.length === 0 ? cache.clear() : cache.delete(JSON.stringify(args)));
		return memo;
	};
	// An emitter starts its shared listener when the first plugin asks for
	// it. That listener is the library's: while it is set up, no plugin is
	// its owner, or disabling or reloading that plugin would take it from
	// every other one (and from the plugin itself once it is enabled
	// again), and its own dispatches would not reach it.
	let emitterSetup = 0;
	const registerEmitter = (setup) => {
		const listeners = new Set();
		const owners = new WeakMap();
		let started = false;
		return (unloadsSet, cb) => {
			const plugin = L.pluginFromStack() ?? L.running;
			if (!started) {
				started = true;
				emitterSetup++;
				try {
					// As @inrixia/helpers: every listener is called at once and
					// the emit waits for all of them, so a slow listener does
					// not hold back the next plugin's.
					setup(async (value, onErr, onlyPlugin) => {
						const fail = (err) => {
							if (typeof listenerError === "function") listenerError("emitter", onErr ?? L.reportError)(err);
							else (onErr ? onErr(err) : L.reportError(err));
						};
						const pending = [];
						for (const l of listeners) {
							if (onlyPlugin !== undefined && owners.get(l) !== onlyPlugin) continue;
							try {
								const r = l(value);
								if (r instanceof Promise) pending.push(r.catch(fail));
							} catch (err) {
								fail(err);
							}
						}
						await Promise.all(pending);
					});
				} finally {
					emitterSetup--;
				}
			}
			listeners.add(cb);
			if (plugin !== undefined) owners.set(cb, plugin);
			const unload = () => {
				listeners.delete(cb);
				unloadsSet?.delete?.(unload);
			};
			unload.__lunaPlugin = plugin;
			unloadsSet?.add(unload);
			return unload;
		};
	};
	const asyncDebounce = (fn) => {
		let running = null;
		let queued = null;
		return (...args) => {
			if (running) {
				queued = args;
				return running;
			}
			running = Promise.resolve(fn(...args)).finally(() => {
				running = null;
				if (queued) {
					const a = queued;
					queued = null;
					run(...a);
				}
			});
			return running;
		};
		function run(...a) {
			return fn(...a);
		}
	};
	const parseDate = (d) => {
		if (!d) return undefined;
		const date = new Date(d);
		return isNaN(date.getTime()) ? undefined : date;
	};
	const safeTimeout = (u, cb, delay) => {
		const t = setTimeout(cb, delay);
		const unload = () => clearTimeout(t);
		u?.add(unload);
		return unload;
	};
	const safeInterval = (u, cb, delay) => {
		const t = setInterval(cb, delay);
		const unload = () => clearInterval(t);
		u?.add(unload);
		return unload;
	};
	// As Luna's observable.ts: one MutationObserver (child lists,
	// subtree); for each parent the host tree mutated, the callbacks run for
	// it when it matches and for every match inside it, so an element that
	// already matched is reported again when its children change
	// (betterFullscreen finds `.is-fullscreen.is-now-playing` this way).
	// (Created here, outside any plugin, so no plugin's unload disconnects it.)
	const observed = new Set();
	let observing = false;
	const domObserver = new MutationObserver((records) => {
		if (observed.size === 0) return;
		const seen = new Set();
		const visit = (el) => {
			if (!(el instanceof Element) || seen.has(el) || !el.isConnected) return;
			seen.add(el);
			for (const entry of [...observed]) {
				const [sel, cb] = entry;
				try {
					if (el.matches(sel)) cb(el);
					for (const m of el.querySelectorAll(sel)) cb(m);
				} catch (err) {
					L.reportError(err);
				}
			}
		};
		// TIDAL's own changes report the mutated parent, as Luna does. A
		// plugin's own insertions report only what was added: our markup is
		// flatter than TIDAL's, and a callback that re-inserts next to what it
		// matched would otherwise call itself forever.
		for (const r of records) {
			if (r._host) visit(r.target);
			else for (const n of r.addedNodes) visit(n);
		}
	});
	const observe = (u, selector, cb) => {
		document.querySelector(selector);
		const owner = L.pluginFromStack() ?? L.running ?? null;
		const entry = [selector, cb, owner];
		observed.add(entry);
		if (!observing) {
			observing = true;
			domObserver.observe(document.documentElement, { childList: true, subtree: true });
		}
		const unload = () => {
			observed.delete(entry);
			if (observed.size === 0 && observing) {
				domObserver.disconnect();
				observing = false;
			}
		};
		u?.add(unload);
		// In TIDAL, plugins load before its UI mounts, so the mount reports
		// every match. Here the UI is usually there first: what already
		// matches is reported once, on the next tick, as that mount would
		// (quickExclusiveMode's player-bar button, registered after an await).
		const present = [...document.querySelectorAll(selector)];
		if (present.length)
			setTimeout(() => {
				if (!observed.has(entry)) return;
				for (const el of present) {
					if (!el.isConnected) continue;
					try {
						cb(el);
					} catch (err) {
						L.reportError(err);
					}
				}
			}, 0);
		return unload;
	};
	L.sweepObserve = (name) => {
		for (const entry of [...observed]) {
			if (entry[2] === name) observed.delete(entry);
		}
		if (observed.size === 0 && observing) {
			domObserver.disconnect();
			observing = false;
		}
	};
	// TIDAL's DOM is live; here the app's elements arrive with its next
	// drawn frame, which a background window draws less often. A wait that
	// saw no new anchor tree in its time gets more, up to five times as
	// long, so it ends on what the app shows, not on when it last drew.
	const observePromise = (u, selector, timeoutMs = 1000) =>
		new Promise((res) => {
			const found = document.querySelector(selector);
			if (found) return res(found);
			let done = false;
			const stop = observe(u, selector, (el) => {
				if (done) return;
				done = true;
				stop();
				res(el);
			});
			const syncCount = L.dom?.syncCount ?? (() => 0);
			let seen = syncCount();
			let extra = 0;
			const expire = () => {
				if (done) return;
				const now = syncCount();
				if (now - seen < 2 && extra < 4) {
					extra++;
					seen = now;
					safeTimeout(u, expire, timeoutMs);
					return;
				}
				done = true;
				stop();
				res(null);
			};
			safeTimeout(u, expire, timeoutMs);
		});

	// ---------------------------------------------------------------- redux
	const RepeatMode = { Off: 0, All: 1, One: 2, 0: "Off", 1: "All", 2: "One" };
	const interceptedLogged = {};
	let markDeliverable = false;
	const interceptDeliverable = (actionTypes, unloadsSet, cb) => {
		markDeliverable = true;
		try {
			return intercept(actionTypes, unloadsSet, cb);
		} finally {
			markDeliverable = false;
		}
	};
	function intercept(actionTypes, unloadsSet, cb, once) {
		const types = Array.isArray(actionTypes) ? actionTypes : [actionTypes];
		const plugin = emitterSetup > 0 ? undefined : L.currentPlugin();
		const wrapped = once
			? (payload, type, onlyPlugin) => {
					unIntercept();
					return cb(payload, type, onlyPlugin);
				}
			: (payload, type, onlyPlugin) => cb(payload, type, onlyPlugin);
		wrapped.__lunaPlugin = plugin;
		if (markDeliverable && emitterSetup > 0) wrapped.__lunaDeliverable = true;
		const unIntercept = () => {
			for (const t of types) {
				interceptors[t]?.delete(wrapped);
				if (interceptors[t]?.size === 0) delete interceptors[t];
			}
		};
		unIntercept.source = `intercept${JSON.stringify(types)}`;
		for (const t of types) {
			(interceptors[t] ??= new Set()).add(wrapped);
			// Diagnostics: which actions plugins wait for (see redux.rs EMITTED_ACTIONS).
			if (plugin && !(interceptedLogged[plugin] ??= new Set()).has(t)) {
				interceptedLogged[plugin].add(t);
				callOp("log", { plugin, level: "debug", msg: `[luna] intercepts ${t}` });
			}
		}
		unloadsSet?.add(unIntercept);
		return unIntercept;
	}
	const interceptPromise = (type, unloadsSet, cancel) =>
		new Promise((resolve) =>
			intercept(
				type,
				unloadsSet,
				(payload) => {
					resolve(payload);
					return cancel;
				},
				true,
			),
		);
	// One call at a time per first response type, so two callers waiting for
	// the same action do not take each other's answer (Luna's Semaphore).
	const responseLocks = {};
	const obtainResponseLock = async (type) => {
		const before = responseLocks[type] ?? Promise.resolve();
		let release;
		const mine = new Promise((resolve) => (release = resolve));
		responseLocks[type] = before.then(() => mine);
		await before;
		return release;
	};
	class ReduxActionError extends Error {
		constructor(actionType, payload) {
			super(`[interceptActionResp.FAIL] ${actionType}`);
			this.name = "ReduxActionError";
			this.actionType = actionType;
			this.payload = payload;
		}
	}
	const interceptActionResp = async (trigger, unloadsSet, resTypes, rejTypes, { timeoutMs = 5000, cancel } = {}) => {
		rejTypes ??= [];
		const local = new Set();
		local.add(await obtainResponseLock(resTypes[0]));
		const res = resTypes.map((t) => interceptPromise(t, local, cancel));
		const rej = rejTypes.map((t) =>
			interceptPromise(t, local, cancel).then((payload) => {
				throw new ReduxActionError(t, payload);
			}),
		);
		const to = new Promise((_, r) => safeTimeout(local, () => r(`[interceptActionResp.TIMEOUT] ${JSON.stringify([resTypes, rejTypes])}`), timeoutMs));
		if (unloadsSet) for (const u of local) unloadsSet.add(u);
		const p = Promise.race([...res, ...rej, to]).finally(() => L.unloadSet(local));
		setTimeout(trigger);
		return p;
	};
	const isActionType = (type) => typeof type === "string" && (type.includes("/") || /^[A-Z][A-Z0-9_]*$/.test(type));
	const actions = new Proxy(
		{},
		{
			// Action types are "slice/NAME" (or SCREAMING names); anything else
			// (toJSON, then, constructor, ...) is a probe, not an action.
			get: (_, type) => (isActionType(type) ? (payload) => reduxStore.dispatch(buildActions[type](payload)) : undefined),
			has: (_, type) => isActionType(type),
		},
	);
	// Every action type TIDAL's store knows (upstream's list, which it
	// exported from TIDAL with Object.keys(buildActions)); split on first read.
	let actionTypeList;
	const redux = {
		get actionTypes() {
			return (actionTypeList ??= Object.freeze(String(g.__lunaActionTypes ?? "").split(/\r?\n/).filter(Boolean)));
		},
		actions,
		intercept,
		interceptPromise,
		interceptActionResp,
		ReduxActionError,
		store: reduxStore,
		RepeatMode,
	};

	// `mix/LOAD_TRACK_MIX_ID` (track-radio): TIDAL's reply names the track's
	// mix, from the track resource or `/tracks/{id}/mix`.
	intercept("mix/LOAD_TRACK_MIX_ID", null, (payload) => {
		const id = typeof payload === "object" && payload !== null ? (payload.id ?? payload.trackId) : payload;
		(async () => {
			let mixId;
			try {
				const track = await hostGet("host.track", { id: String(id) });
				mixId = track?.mixes?.TRACK_MIX ?? track?.mixes?.trackMix;
				if (!mixId) mixId = await hostGet("host.track_mix", { id: String(id) });
			} catch {}
			L.internalTimeout(() => {
				if (mixId) L.hostDispatch("mix/LOAD_TRACK_MIX_ID_SUCCESS", JSON.stringify({ id, mixId }));
				else L.hostDispatch("mix/LOAD_TRACK_MIX_ID_FAIL", JSON.stringify({ id, error: "No radio available for this track" }));
			}, 0);
		})();
	});

	// `mix/LOAD_TRACK_LIST_FOR_MIX_ID` (DownloadManager): TIDAL reads
	// `mixes/{mixId}/items` and answers with the items as they came, the
	// mix and the action's `reset`; nothing when the read fails.
	intercept("mix/LOAD_TRACK_LIST_FOR_MIX_ID", null, (payload) => {
		const mixId = payload?.mixId;
		if (mixId === undefined || mixId === null || mixId === "") return;
		(async () => {
			const items = await hostGet("host.mix_items", { id: String(mixId) });
			if (!Array.isArray(items) || items.length === 0) return;
			L.internalTimeout(() => L.hostDispatch("mix/LOAD_ALL_MIX_MEDIA_ITEMS_SUCCESS", JSON.stringify({ mediaItems: items, mixId, reset: payload.reset })), 0);
		})();
	});

	// ---------------------------------------------------------------- quality
	class Quality {
		constructor(idx, name, color) {
			this.idx = idx;
			this.name = name;
			this.color = color;
		}
		static HiRes = new Quality(6, "HiRes", "#ffd432");
		static MQA = new Quality(5, "MQA", "#F9BA7A");
		static Atmos = new Quality(4, "Atmos", "#6ab5ff");
		static Sony630 = new Quality(3, "Sony630", "#6ab5ff");
		static High = new Quality(2, "High", "#33FFEE");
		static Low = new Quality(1, "Low", "#b9b9b9");
		static Lowest = new Quality(0, "Lowest", "#b9b9b9");
		static Max = Quality.HiRes;
		static idxLookup = { 0: Quality.Lowest, 1: Quality.Low, 2: Quality.High, 3: Quality.Sony630, 4: Quality.Atmos, 5: Quality.MQA, 6: Quality.HiRes };
		static lookups = {
			metadataTags: { HIRES_LOSSLESS: Quality.HiRes, 6: "HIRES_LOSSLESS", MQA: Quality.MQA, 5: "MQA", DOLBY_ATMOS: Quality.Atmos, 4: "DOLBY_ATMOS", SONY_360RA: Quality.Sony630, 3: "SONY_360RA", LOSSLESS: Quality.High, 2: "LOSSLESS" },
			audioQuality: { HI_RES_LOSSLESS: Quality.HiRes, 6: "HI_RES_LOSSLESS", HI_RES: Quality.MQA, 5: "HI_RES", LOSSLESS: Quality.High, 2: "LOSSLESS", HIGH: Quality.Low, 1: "HIGH", LOW: Quality.Lowest, 0: "LOW" },
		};
		static fromIdx(i) {
			return [Quality.Lowest, Quality.Low, Quality.High, Quality.Sony630, Quality.Atmos, Quality.MQA, Quality.HiRes][i] ?? Quality.Lowest;
		}
		static fromMetaTags(tags) {
			return (tags ?? []).map((t) => Quality.lookups.metadataTags[t]).filter((q) => q instanceof Quality);
		}
		static fromAudioQuality(q) {
			return q === undefined ? undefined : Quality.lookups.audioQuality[q];
		}
		static min(...q) {
			return Quality.fromIdx(Math.min(...q.map(Number)));
		}
		static max(...q) {
			return Quality.fromIdx(Math.max(...q.map(Number)));
		}
		get audioQuality() {
			return Quality.lookups.audioQuality[this.idx];
		}
		get metadataTag() {
			return Quality.lookups.metadataTags[this.idx];
		}
		valueOf() {
			return this.idx;
		}
	}

	// ---------------------------------------------------------------- content
	const formatCoverUrl = (uuid, opts) => {
		if (!uuid) return;
		const type = opts?.type ?? "image";
		const res = opts?.res ?? "1280";
		return `https://resources.tidal.com/${type}s/${uuid.split("-").join("/")}/${res}x${res}.${type === "image" ? "jpg" : "mp4"}`;
	};
	const CACHE_LRU_MAX = 512;
	const instances = { mediaItems: {}, albums: {}, artists: {}, playlists: {} };
	const instanceOrder = { mediaItems: new Map(), albums: new Map(), artists: new Map(), playlists: new Map() };
	const touchInstance = (kind, id) => {
		const order = instanceOrder[kind];
		if (!order) return;
		const key = String(id);
		order.delete(key);
		order.set(key, true);
		while (order.size > CACHE_LRU_MAX) {
			const oldest = order.keys().next().value;
			order.delete(oldest);
			delete instances[kind][oldest];
		}
	};
	const fromStore = async (kind, id, make) => {
		if (instances[kind][id] !== undefined) {
			touchInstance(kind, id);
			return instances[kind][id];
		}
		const fromState = reduxStore.getState().content?.[kind]?.[id];
		const inst = await make(fromState);
		if (inst === undefined) return;
		instances[kind][id] = inst;
		touchInstance(kind, id);
		return inst;
	};
	const hostGet = async (op, arg) => {
		try {
			return (await callOpAsync(op, arg)) ?? undefined;
		} catch (err) {
			libTrace.warn(op, err?.message ?? err);
			return undefined;
		}
	};
	class ContentBase {
		// Luna's instances by store kind, shared by its subclasses.
		static _instances = instances;
		static async fromStore(id, kind, make) {
			return fromStore(kind, id, make);
		}
		static getItemFromStore(kind, id) {
			return reduxStore.getState().content?.[kind]?.[id];
		}
		static normalizeQuotes(text) {
			return String(text).replace(/[‘’‛]/g, "'").replace(/[“”„]/g, '"');
		}
		static formatTitle(tidalTitle, tidalVersion, brainzTitle, brainzCredit) {
			brainzTitle = brainzTitle && ContentBase.normalizeQuotes(brainzTitle);
			let title = brainzTitle ?? tidalTitle;
			if (title === undefined) throw new Error("Title is undefined");
			// A title with "feat." that MusicBrainz also credits with a
			// featured artist keeps TIDAL's spelling.
			if (tidalTitle?.includes("feat. ") && !brainzTitle?.includes("feat. ")) {
				if (brainzCredit && brainzCredit.findIndex((credit) => credit.joinphrase === " feat. ") !== -1) title = tidalTitle;
			}
			if (tidalVersion && !ContentBase.normalizeQuotes(title).toLowerCase().includes(ContentBase.normalizeQuotes(tidalVersion).toLowerCase())) title += ` (${tidalVersion})`;
			return title;
		}
		static getAlbumCoverUrl(album, opts) {
			if (!album) return;
			let type = opts?.type ?? "image";
			if (type === "video" && !album.videoCover && opts?.fallback !== false) type = "image";
			const uuid = type === "image" ? album.cover : album.videoCover;
			if (uuid) return ContentBase.formatCoverUrl(uuid, { ...opts, type });
			// Art from outside TIDAL's image server (local files, demo data).
			if (type === "image" && typeof album._coverUrl === "string") return album._coverUrl;
		}
		static formatCoverUrl(uuid, opts) {
			return formatCoverUrl(uuid, opts);
		}
		static async artistNames(artists) {
			const list = await artists;
			if (!list) return [];
			const out = [];
			for await (const a of list) if (a?.name) out.push(a.name);
			return out;
		}
	}
	class Artist extends ContentBase {
		static trace = libTrace.withSource(".Artist").trace;
		constructor(id, tidalArtist) {
			super();
			this.id = id;
			this.tidalArtist = tidalArtist;
		}
		static async fromId(id) {
			if (id === undefined) return;
			return fromStore("artists", id, async (a) => {
				a ??= await hostGet("host.artist", { id: String(id) });
				if (a) return new Artist(id, a);
			});
		}
		coverUrl(res) {
			return ContentBase.formatCoverUrl(this.tidalArtist.picture, { res });
		}
		get name() {
			return this.tidalArtist.name;
		}
	}
	const brainz = async (path) => {
		try {
			const r = await fetch(`https://musicbrainz.org/ws/2/${path}${path.includes("?") ? "&" : "?"}fmt=json`, { headers: { "User-Agent": "Tidalfast-Luna/1.0 (https://github.com/CIoudGuy/tidalfast)" } });
			if (!r.ok) return undefined;
			return await r.json();
		} catch {
			return undefined;
		}
	};
	// A song's title without what versions add to it ("(Remix)", "[Live]",
	// "feat. X", "- Remastered"), case, accents and punctuation, so that
	// TIDAL's and MusicBrainz's spellings of one song compare equal.
	const baseTitle = (title) => {
		if (typeof title !== "string") return "";
		const plain = (s) =>
			s
				.normalize("NFKD")
				.replace(/\p{M}/gu, "")
				.toLowerCase()
				.replace(/[^\p{L}\p{N}]+/gu, "");
		const base = plain(title.replace(/\s*[([].*?[)\]]/g, "").replace(/\s+(feat\.?|ft\.|featuring)\s.*$/i, "").replace(/\s+-\s.*$/, ""));
		return base || plain(title);
	};
	// Same song, by length: MusicBrainz's milliseconds against TIDAL's
	// seconds, within ten seconds (one recording's lengths differ by a few).
	const SAME_LENGTH_MS = 10000;
	const lengthGap = (tidalItem, length) => {
		const seconds = Number(tidalItem?.duration);
		if (!(seconds > 0) || !(Number(length) > 0)) return undefined;
		return Math.abs(Number(length) - seconds * 1000);
	};
	// The MusicBrainz recording for this TIDAL track among those an ISRC
	// lookup answers. MusicBrainz lets unrelated recordings share an ISRC
	// (Rihanna's "Only Girl (In the World)", USUM71023200, is also chapter
	// 57 of a Pride and Prejudice audiobook) and lists them in no fixed
	// order, so the first one can be another song. A recording counts when
	// its length is the track's or, with no length to compare, its title is;
	// the closest one wins. None counts: undefined, and the title stays
	// TIDAL's.
	const matchingRecording = (tidalItem, recordings) => {
		const title = baseTitle(tidalItem?.title);
		let best;
		let bestScore;
		for (const rec of recordings ?? []) {
			if (rec?.id === undefined) continue;
			const gap = lengthGap(tidalItem, rec.length);
			const sameTitle = title !== "" && baseTitle(rec.title) === title;
			if (gap === undefined ? !sameTitle : gap > SAME_LENGTH_MS) continue;
			const score = (sameTitle ? 0 : SAME_LENGTH_MS + 1) + (gap ?? SAME_LENGTH_MS);
			if (bestScore === undefined || score < bestScore) {
				best = rec;
				bestScore = score;
			}
		}
		return best;
	};
	// Whether a MusicBrainz release track matches this TIDAL track (by duration
	// within SAME_LENGTH_MS or, without duration on either side, by normalized
	// base title), so an album edition/disc mismatch never substitutes another song.
	const matchesBrainzTrack = (tidalItem, candidate) => {
		if (!candidate) return false;
		const length = candidate.length ?? candidate.recording?.length;
		const gap = lengthGap(tidalItem, length);
		if (gap !== undefined) return gap <= SAME_LENGTH_MS;
		const title = baseTitle(tidalItem?.title);
		const candTitle = baseTitle(candidate.title ?? candidate.recording?.title);
		return title !== "" && candTitle === title;
	};
	class Album extends ContentBase {
		static trace = libTrace.withSource(".Album").trace;
		constructor(id, tidalAlbum) {
			super();
			this.id = id;
			this.tidalAlbum = tidalAlbum;
			this.trace = Album.trace.withSource(`[${tidalAlbum.title ?? id}]`).trace;
			this.brainzAlbum = memoize(async () => {
				const upc = this.tidalAlbum.upc;
				if (!upc) return;
				const found = (await brainz(`release/?query=barcode:${upc}`))?.releases?.[0];
				const trackCount = found?.["track-count"] ?? found?.media?.reduce((count, m) => count + (m?.["track-count"] ?? 0), 0);
				// TIDAL sometimes has the wrong UPC: only a release with
				// the album's track count is it.
				if (trackCount !== undefined && this.tidalAlbum.numberOfTracks === trackCount) return found;
				if (found !== undefined) this.trace.warn("Invalid Tidal UPC for album!", found, this);
			});
			this.brainzRelease = memoize(async () => {
				const a = await this.brainzAlbum();
				if (a?.id) return brainz(`release/${a.id}?inc=recordings+isrcs+artist-credits`);
			});
			this.artist = memoize(async () => Artist.fromId(this.tidalAlbum.artist?.id ?? this.tidalAlbum.artists?.[0]?.id));
			this.artists = memoize(() => (this.tidalAlbum.artists ?? []).map((a) => Artist.fromId(a.id)));
			this.tMediaItems = memoize(async () => (await hostGet("host.album_items", { id: String(this.id) })) ?? []);
			this.title = memoize(async () => {
				const b = await this.brainzAlbum();
				return ContentBase.formatTitle(this.tidalAlbum.title, this.tidalAlbum.version ?? undefined, b?.title, b?.["artist-credit"]);
			});
			this.upc = memoize(async () => this.tidalAlbum.upc ?? (await this.brainzAlbum())?.barcode);
		}
		static async fromId(id) {
			if (id === undefined) return;
			return fromStore("albums", id, async (a) => {
				a ??= await hostGet("host.album", { id: String(id) });
				if (a) return new Album(id, a);
			});
		}
		async count() {
			return this.tidalAlbum.numberOfTracks ?? (await this.tMediaItems()).length;
		}
		async mediaItems() {
			return MediaItem.fromTMediaItems(await this.tMediaItems());
		}
		coverUrl(opts) {
			return ContentBase.getAlbumCoverUrl(this.tidalAlbum, opts);
		}
		async brainzId() {
			return (await this.brainzAlbum())?.id;
		}
		get genre() {
			return this.tidalAlbum.genre ?? undefined;
		}
		get recordLabel() {
			return this.tidalAlbum.recordLabel ?? undefined;
		}
		get numberOfTracks() {
			return this.tidalAlbum.numberOfTracks;
		}
		get releaseDate() {
			return this.tidalAlbum.releaseDate ?? this.tidalAlbum.streamStartDate;
		}
		get releaseYear() {
			return this.releaseDate?.slice(0, 4);
		}
	}
	// ---------------------------------------------------------------- trackTable helpers
	const isCurrentFiber = (fiber) => {
		while (fiber?.return) fiber = fiber.return;
		return fiber?.tag === 3 && fiber.stateNode?.current === fiber;
	};
	const trackTableProps = (row, getter) => {
		if (!row || typeof row !== "object") return undefined;
		const fiberKey = Object.keys(row).find((key) => key.startsWith("__reactFiber$"));
		let fiber = fiberKey ? row[fiberKey] : undefined;
		for (let depth = 0; fiber && depth < 10; depth++, fiber = fiber.return ?? undefined) {
			if (typeof fiber.memoizedProps?.[getter] !== "function") continue;
			const current = isCurrentFiber(fiber) ? fiber : fiber.alternate;
			if (typeof current?.memoizedProps?.[getter] === "function") return current.memoizedProps;
			return undefined;
		}
		return undefined;
	};
	const trackTableRows = (scope = "") =>
		[...document.querySelectorAll(`${scope} [data-test="tracklist-row"]`)].filter((row) => row.closest('[data-test="media-table-suggested-items"]') === null);
	const isRowSelected = (row) =>
		row.getAttribute?.("aria-selected") === "true" ||
		row.getAttribute?.("data-test") === "tracklist-row--selected-true" ||
		(typeof row.className === "string" && row.className.includes("_tableRowSelected_"));
	const selectedTrackRows = (scope = "") => {
		const sel = scope
			? `${scope} [data-test="tracklist-row"], ${scope} [data-test="tracklist-row--selected-true"]`
			: '[data-test="tracklist-row"], [data-test="tracklist-row--selected-true"]';
		return [...document.querySelectorAll(sel)].filter(
			(row) => isRowSelected(row) && row.closest('[data-test="media-table-suggested-items"]') === null,
		);
	};

	// ---------------------------------------------------------------- Playlist & MediaItems
	const playlistChangeQueues = new Map();
	const playlistLastChange = new Map();
	const playlistRestoredIds = new Map();
	const currentPlaylistItemId = (itemId) => {
		while (itemId !== undefined && playlistRestoredIds.has(itemId)) itemId = playlistRestoredIds.get(itemId);
		return itemId;
	};
	const groupRemovedPlaylistItems = (order, items) => {
		const byItemId = new Map(items.map((item) => [item.meta.itemId, item]));
		const groups = [];
		let group = [];
		for (const itemId of order) {
			const item = byItemId.get(itemId);
			if (item !== undefined) group.push(item);
			else if (group.length > 0) {
				groups.push({ items: group, before: itemId });
				group = [];
			}
		}
		const inOrder = new Set(order);
		group.push(...items.filter(({ meta }) => !inOrder.has(meta.itemId)));
		if (group.length > 0) groups.push({ items: group });
		const max = TidalApi.maxPlaylistItemsPerRequest;
		return groups.flatMap(({ items: gItems, before }) =>
			Array.from({ length: Math.ceil(gItems.length / max) }, (_, i) => ({ items: gItems.slice(i * max, (i + 1) * max), before })),
		);
	};
	const cachedPlaylistItemRefs = (uuid) => {
		const queries = reduxStore.getState().tidalOpenPlatformApi?.queries;
		const query = Object.values(queries ?? {}).find(
			(q) => q?.endpointName === "getPlaylistsByIdRelationshipsItemsInfinite" && q.originalArgs?.id === uuid && (q.originalArgs.sort?.length ?? 0) === 0,
		);
		if (query?.status !== "fulfilled") return undefined;
		if ((query.startedTimeStamp ?? 0) < (playlistLastChange.get(uuid) ?? 0)) return undefined;
		const pages = query.data?.pages;
		if (pages === undefined) return undefined;
		const items = pages.flatMap((page) => page.data);
		const lastLinks = pages.at(-1)?.links;
		return { items, complete: lastLinks !== undefined && lastLinks.next === undefined };
	};
	class Playlist extends ContentBase {
		static trace = libTrace.withSource(".Playlist").trace;
		constructor(uuid, tidalPlaylist) {
			super();
			this.uuid = uuid;
			this.tidalPlaylist = tidalPlaylist;
			this.trace = Playlist.trace.withSource(`[${tidalPlaylist.title ?? uuid}]`).trace;
			this.tMediaItems = memoize(async () => (await hostGet("host.playlist_items", { id: String(uuid) })) ?? []);
		}
		static async fromId(uuid) {
			if (uuid === undefined) return;
			return fromStore("playlists", uuid, async (p) => {
				p ??= await hostGet("host.playlist", { id: String(uuid) });
				if (p) return new Playlist(uuid, p);
			});
		}
		static async create(title, { description, accessType, mediaItems = [] } = {}) {
			const uuid = await TidalApi.createPlaylist(title, { description, accessType });
			try {
				const items = mediaItems.map(({ id, contentType }) => ({ id: String(id), type: contentType === "video" ? "videos" : "tracks" }));
				const max = TidalApi.maxPlaylistItemsPerRequest;
				for (let i = 0; i < items.length; i += max) await TidalApi.addPlaylistItems(uuid, items.slice(i, i + max));
			} finally {
				actions["folders/LOAD_FOLDER_ITEMS"]({ context: "page", reset: true });
			}
			return Playlist.fromId(uuid);
		}
		static get currentUUID() {
			return /^\/playlist\/([^/?#]+)/.exec(reduxStore.getState().router?.currentPath ?? "")?.[1];
		}
		static selection() {
			const row = trackTableRows('[data-test="playlist-page"]')[0];
			if (row === undefined) return undefined;
			const sel = trackTableProps(row, "getSelectedPlaylistItems");
			if (sel !== undefined) {
				return { items: sel.getSelectedPlaylistItems(), clear: () => sel.clearSelection?.() };
			}
			const selected = selectedTrackRows('[data-test="playlist-page"]');
			if (selected.length === 0) return { items: [], clear: () => {} };
			const uuid = Playlist.currentUUID;
			const cached = uuid ? cachedPlaylistItemRefs(uuid)?.items : undefined;
			const mediaItems = reduxStore.getState().content?.mediaItems;
			const items = [];
			for (const r of selected) {
				const rawId = r.getAttribute("data-track-id") || r.getAttribute("data-item-id");
				if (!rawId) continue;
				const idxAttr = r.getAttribute("data-index");
				const idx = idxAttr !== null && /^\d+$/.test(idxAttr) ? Number(idxAttr) : -1;
				const ref =
					(idx >= 0 && cached?.[idx]?.id === String(rawId) ? cached[idx] : undefined) ??
					cached?.find((it) => String(it?.id) === String(rawId));
				if (ref) {
					items.push(ref);
					continue;
				}
				const kind = mediaItems?.[rawId]?.type ?? mediaItems?.[Number(rawId)]?.type;
				const type = kind === "video" || kind === "videos" ? "videos" : "tracks";
				const itemId = r.getAttribute("data-item-uuid") || r.getAttribute("data-item-id") || String(rawId);
				items.push({ id: String(rawId), type, meta: { itemId } });
			}
			return { items, clear: () => {} };
		}
		get isOwn() {
			return String(this.tidalPlaylist?.creator?.id) === String(reduxStore.getState().session?.userId);
		}
		get canEdit() {
			if (this.isOwn) return true;
			const userId = String(reduxStore.getState().session?.userId);
			const rel = reduxStore.getState().entities?.playlists?.entities?.[this.uuid]?.relationships;
			return [rel?.owners, rel?.collaborators].some((r) => r?.data?.some(({ id }) => String(id) === userId) ?? false);
		}
		get imageIds() {
			return [this.tidalPlaylist?.squareImage, this.tidalPlaylist?.image].filter((id) => typeof id === "string" && id.length > 0);
		}
		_change(fn) {
			const run = (playlistChangeQueues.get(this.uuid) ?? Promise.resolve()).catch(() => {}).then(fn);
			playlistChangeQueues.set(this.uuid, run);
			const forget = () => playlistChangeQueues.get(this.uuid) === run && playlistChangeQueues.delete(this.uuid);
			run.then(forget, forget);
			return run;
		}
		_refresh() {
			playlistLastChange.set(this.uuid, Date.now());
			this.tMediaItems.clear?.();
			reduxStore.dispatch({ type: "etag/REMOVE_PLAYLIST_ETAG", payload: { playlistId: this.uuid } });
			reduxStore.dispatch({ type: "content/INVALIDATE_TRACK_LIST", payload: { key: `playlists/${this.uuid}` } });
			reduxStore.dispatch({ type: "tidalOpenPlatformApi/invalidateTags", payload: ["playlists"] });
		}
		async _itemOrder(items) {
			const itemIds = new Set(items.map(({ meta }) => meta.itemId));
			const cached = cachedPlaylistItemRefs(this.uuid);
			const cachedIds = cached?.items.map(({ meta }) => meta.itemId) ?? [];
			const covers = cachedIds.filter((itemId) => itemIds.has(itemId)).length === itemIds.size && (cached.complete || !itemIds.has(cachedIds.at(-1)));
			return covers ? cachedIds : TidalApi.playlistItemIds(this.uuid);
		}
		removeItems(items) {
			return this._change(async () => {
				if (items.length === 0) return [];
				const order = await this._itemOrder(items);
				const done = [];
				try {
					for (let i = 0; i < items.length; i += TidalApi.maxPlaylistItemsPerRequest) {
						const batch = items.slice(i, i + TidalApi.maxPlaylistItemsPerRequest);
						await TidalApi.removePlaylistItems(this.uuid, batch);
						done.push(...batch);
					}
				} catch (err) {
					if (done.length === 0) throw err;
					throw Object.assign(new Error(`Removed only ${done.length} of ${items.length} items: ${err instanceof Error ? err.message : err}`, { cause: err }), {
						removed: groupRemovedPlaylistItems(order, done),
					});
				} finally {
					if (done.length > 0) this._refresh();
				}
				return groupRemovedPlaylistItems(order, done);
			});
		}
		restoreItems(removed) {
			return this._change(async () => {
				try {
					while (removed.length > 0) {
						const { items } = removed[0];
						const before = currentPlaylistItemId(removed[0].before);
						const added = await TidalApi.addPlaylistItems(this.uuid, items, before).catch((err) => {
							if (before === undefined || err?.status === undefined || err.status < 400 || err.status >= 500) throw err;
							return TidalApi.addPlaylistItems(this.uuid, items);
						});
						let next = 0;
						for (const { id, type, meta } of items) {
							if (added[next]?.id === id && added[next].type === type) playlistRestoredIds.set(meta.itemId, added[next++].meta.itemId);
						}
						removed.shift();
					}
				} finally {
					this._refresh();
				}
			});
		}
		async count() {
			return this.tidalPlaylist.numberOfTracks ?? (await this.tMediaItems()).length;
		}
		async mediaItems() {
			return MediaItem.fromTMediaItems(await this.tMediaItems());
		}
		async title() {
			return this.tidalPlaylist.title;
		}
		coverUrl(opts) {
			return ContentBase.formatCoverUrl(this.imageIds[0], opts);
		}
	}
	class MediaItems {
		constructor(tMediaItems) {
			this.tMediaItems = tMediaItems;
		}
		static fromIds(ids, type = "track") {
			return new MediaItems(ids.map((id) => ({ item: { id }, type })));
		}
		static fromTMediaItems(t) {
			return new MediaItems(t);
		}
		static fromSelection() {
			const getters = new Set();
			for (const row of trackTableRows()) {
				const getSelected = trackTableProps(row, "getSelectedMediaItemIds")?.getSelectedMediaItemIds;
				if (getSelected === undefined || getters.has(getSelected)) continue;
				getters.add(getSelected);
				const ids = getSelected();
				if (!Array.isArray(ids) || ids.length === 0) continue;
				const mediaItems = reduxStore.getState().content?.mediaItems;
				return new this(ids.map((id) => ({ item: { id }, type: mediaItems?.[id]?.type ?? "track" })));
			}
			const selected = selectedTrackRows();
			if (selected.length === 0) return undefined;
			const mediaItems = reduxStore.getState().content?.mediaItems;
			const items = [];
			for (const row of selected) {
				const rawId = row.getAttribute("data-track-id") || row.getAttribute("data-item-id");
				if (!rawId) continue;
				const id = /^\d+$/.test(rawId) ? Number(rawId) : rawId;
				items.push({ item: { id }, type: mediaItems?.[rawId]?.type ?? mediaItems?.[id]?.type ?? "track" });
			}
			return items.length > 0 ? new this(items) : undefined;
		}
		async title() {
			for await (const m of await this.mediaItems()) return m.tidalItem.title;
		}
		async count() {
			return this.tMediaItems.length;
		}
		async mediaItems() {
			return MediaItem.fromTMediaItems(this.tMediaItems);
		}
	}
	let lastTransitionId;
	const qualityCache = {};
	const qualityOrder = new Map();
	const qualityEntry = (id) => {
		const key = String(id);
		let entry = qualityCache[key];
		if (entry === undefined) entry = qualityCache[key] = {};
		qualityOrder.delete(key);
		qualityOrder.set(key, true);
		while (qualityOrder.size > CACHE_LRU_MAX) {
			const oldest = qualityOrder.keys().next().value;
			qualityOrder.delete(oldest);
			delete qualityCache[oldest];
		}
		return entry;
	};
	// Luna's FLAC tags for a song (MediaItem.tags.ts): `download` writes
	// them into a FLAC it saves, and a plugin that tags its own files reads them.
	const makeTags = async (mediaItem) => {
		const tags = {};
		const [title, releaseDate, releaseDateStr, copyright, bpm, artistNames, brainzId, isrc, album, lyrics, coverUrl] = await Promise.all([
			mediaItem.title(),
			mediaItem.releaseDate(),
			mediaItem.releaseDateStr(),
			mediaItem.copyright(),
			mediaItem.bpm(),
			ContentBase.artistNames(mediaItem.artists()),
			mediaItem.brainzId(),
			mediaItem.isrc(),
			mediaItem.album(),
			mediaItem.lyrics(),
			mediaItem.coverUrl(),
		]);
		tags.title = title;
		tags.trackNumber = mediaItem.trackNumber?.toString();
		tags.year = releaseDate?.getFullYear().toString();
		tags.date = releaseDateStr;
		tags.REPLAYGAIN_TRACK_PEAK = mediaItem.replayGainPeak?.toString();
		tags.REPLAYGAIN_TRACK_GAIN = mediaItem.replayGain?.toString();
		tags.comment = mediaItem.url;
		tags.copyright = copyright;
		tags.bpm = bpm?.toString();
		tags.discNumber = mediaItem.volumeNumber?.toString();
		tags.artist = artistNames;
		if (tags.artist.length === 0) tags.artist = ["Unknown Artist"];
		tags.musicbrainz_trackid = brainzId;
		tags.isrc = isrc;
		if (album) {
			const [upc, brainzAlbumId, albumTitle, albumArtists] = await Promise.all([album.upc(), album.brainzId(), album.title(), ContentBase.artistNames(album.artists())]);
			tags.upc = upc;
			tags.musicbrainz_albumid = brainzAlbumId;
			tags.album = albumTitle;
			tags.albumArtist = albumArtists;
			if (tags.albumArtist.length === 0) tags.albumArtist = ["Unknown Artist"];
			tags.genres = album.genre;
			tags.organization = album.recordLabel;
			tags.totalTracks = album.numberOfTracks?.toString();
			tags.date = album.releaseDate ?? tags.date;
			tags.year = album.releaseYear ?? tags.year;
		}
		tags.lyrics = lyrics?.subtitles ?? lyrics?.lyrics;
		tags.album ??= "Unknown Album";
		return { tags, coverUrl };
	};
	class MediaItem extends ContentBase {
		static trace = libTrace.withSource(".MediaItem").trace;
		static availableTags = ["title", "trackNumber", "discNumber", "bpm", "year", "date", "copyright", "REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_TRACK_PEAK", "comment", "isrc", "upc", "musicbrainz_trackid", "musicbrainz_albumid", "artist", "album", "albumArtist", "genres", "organization", "totalTracks", "lyrics"];
		static _supportsSpatialAudio = undefined;
		static get supportsSpatialAudio() {
			return MediaItem._supportsSpatialAudio;
		}
		static cache = L.core.ReactiveStore.getStore("@luna/MediaItemCache");
		// TIDAL's item for an id (`{ item, type }`), fetched when the store
		// does not hold it; undefined when it is gone.
		static async fetchMediaItem(itemId, contentType) {
			contentType ??= "track";
			const m = await hostGet("host.track", { id: String(itemId), type: contentType });
			if (m === undefined || m === null) return;
			const item = m.item ?? m;
			return (L.content.mediaItems[itemId] = { item, type: contentType });
		}
		constructor(id, tidalMediaItem, contentType, cache) {
			super();
			this.id = id;
			this.contentType = contentType;
			this.tidalItem = tidalMediaItem?.item ?? tidalMediaItem;
			if (this.tidalItem === undefined) throw new Error("Tidal media item is undefined!");
			if (this.tidalItem.contentType === undefined) {
				try {
					this.tidalItem.contentType = contentType;
				} catch {}
			}
			this.trace = MediaItem.trace.withSource(`[${this.tidalItem.title ?? id}]`).trace;
			this.fetchTidalMediaItem = memoize(async () => {
				const t = await hostGet("host.track", { id: String(this.id) });
				if (t) Object.assign(this.tidalItem, t);
			});
			this.brainzItem = memoize(async () => {
				// As Luna: the recording for the ISRC, then the track it
				// has on its (English, when there is one) release; failing
				// that, the album release's track at this number.
				const fromRecording = async (recording) => {
					const releases = (await brainz(`recording/${recording.id}?inc=releases+media+artist-credits+isrcs`))?.releases;
					const release = releases?.filter((r) => r["text-representation"]?.language === "eng")[0] ?? releases?.[0];
					const releaseTrack = release?.media?.find((m) => Array.isArray(m?.tracks) && m.tracks.length > 0)?.tracks?.[0];
					if (releaseTrack === undefined) return undefined;
					releaseTrack.recording ??= recording;
					return releaseTrack;
				};
				if (this.tidalItem.isrc) {
					// Not simply the first recording, as Luna takes: see
					// matchingRecording.
					const recordings = (await brainz(`isrc/${encodeURIComponent(this.tidalItem.isrc)}?inc=isrcs`))?.recordings;
					const recording = matchingRecording(this.tidalItem, recordings);
					if (recording !== undefined) return fromRecording(recording);
				}
				const rawTrackNumber = Number(this.tidalItem.trackNumber);
				if (!Number.isInteger(rawTrackNumber) || rawTrackNumber < 1) return;
				const albumRelease = await (await this.album())?.brainzRelease();
				if (albumRelease === undefined) return;
				const media = albumRelease.media;
				if (!Array.isArray(media) || media.length === 0) return;
				let volumeNumber;
				if (this.tidalItem.volumeNumber === undefined || this.tidalItem.volumeNumber === null) {
					if (media.length !== 1) return;
					volumeNumber = 0;
				} else {
					const rawVolumeNumber = Number(this.tidalItem.volumeNumber);
					if (!Number.isInteger(rawVolumeNumber) || rawVolumeNumber < 1) return;
					volumeNumber = rawVolumeNumber - 1;
				}
				const trackNumber = rawTrackNumber - 1;
				const brainzItem = media[volumeNumber]?.tracks?.[trackNumber];
				if (!matchesBrainzTrack(this.tidalItem, brainzItem)) return;
				if (albumRelease["text-representation"]?.language !== "eng" && brainzItem?.recording !== undefined) return (await fromRecording(brainzItem.recording)) ?? brainzItem;
				return brainzItem;
			});
			this.brainzId = memoize(async () => (await this.brainzItem())?.recording?.id);
			this.album = memoize(async () => (this.tidalItem.album?.id ? Album.fromId(this.tidalItem.album.id) : undefined));
			this.artist = memoize(async () => {
				if (this.tidalItem.artist?.id) return Artist.fromId(this.tidalItem.artist.id);
				if (this.tidalItem.artists?.[0]?.id) return Artist.fromId(this.tidalItem.artists[0].id);
				return (await this.album())?.artist();
			});
			this.artists = memoize(async () => {
				if (this.tidalItem.artists) return this.tidalItem.artists.map((a) => Artist.fromId(a.id));
				return (await this.album())?.artists() ?? [];
			});
			this.isrc = memoize(async () => {
				for await (const i of this.isrcs()) return i;
			});
			this.lyrics = memoize(async () => hostGet("host.lyrics", { id: String(this.id) }));
			this.title = memoize(async () => {
				const b = await this.brainzItem().catch(() => undefined);
				return ContentBase.formatTitle(this.tidalItem.title, this.tidalItem.version ?? undefined, b?.title, b?.["artist-credit"]);
			});
			this.releaseDate = memoize(async () => {
				let d = parseDate(this.tidalItem.releaseDate);
				if (d === undefined) d = parseDate((await this.brainzItem().catch(() => undefined))?.recording?.["first-release-date"]);
				if (d === undefined) {
					// As Luna: the album's date, else MusicBrainz's for its
					// barcode release.
					const album = await this.album();
					d = parseDate(album?.releaseDate);
					if (d === undefined) d = parseDate((await album?.brainzAlbum().catch(() => undefined))?.date);
				}
				return d ?? parseDate(this.tidalItem.streamStartDate);
			});
			this.releaseDateStr = memoize(async () => (await this.releaseDate())?.toISOString().slice(0, 10));
			this.coverUrl = memoize(async (opts) => ContentBase.getAlbumCoverUrl(this.tidalItem.album, opts) ?? (await this.album())?.coverUrl(opts));
			// What a spatial-only track really is, once its playback info
			// has been asked for (Luna keeps it in a persistent cache).
			Object.defineProperty(this, "cache", { value: cache ?? qualityEntry(id), enumerable: false });
			this.fetchBestQuality = memoize(async () => {
				const allTags = Quality.fromMetaTags(this.tidalItem.mediaMetadata?.tags);
				const spatialOnly = allTags.some((q) => q === Quality.Atmos || q === Quality.Sony630) && !allTags.some((q) => q !== Quality.Atmos && q !== Quality.Sony630);
				if (spatialOnly && !this.cache.actualAudioQuality) await this.playbackInfo();
				return this.bestQuality;
			});
			// The best version of this song: the same recording (ISRC)
			// with the highest quality, or nothing when this is it.
			this.max = memoize(async () => {
				if (this.bestQuality >= Quality.Max) return;
				let best = this;
				for await (const isrc of this.isrcs()) {
					const m = await MediaItem.fromIsrc(isrc);
					if (m && m.bestQuality > best.bestQuality) {
						best = m;
						if (best.bestQuality >= Quality.Max) break;
					}
				}
				return best.id === this.id ? undefined : best;
			});
			const playbackInfoCache = new Map();
			this.playbackInfo = (audioQuality) => {
				const owner = L.pluginFromStack() ?? L.running ?? null;
				const q = audioQuality ?? Quality.Max.audioQuality;
				const key = `${owner ?? ""}\u0000${q}`;
				if (playbackInfoCache.has(key)) return playbackInfoCache.get(key);
				const p = (async () => {
					const info = await hostGet("host.playback_info", { id: String(this.id), quality: q, plugin: owner });
					if (!info) return undefined;
					if (info.manifestMimeType === "application/vnd.tidal.bts" && typeof info.manifest === "string") {
						try {
							info.manifest = JSON.parse(L.utf8dec(L.b64dec(info.manifest)));
						} catch {}
					}
					if (info.audioQuality) this.cache.actualAudioQuality = info.audioQuality;
					rememberInfoFormat(this, q, info);
					return info;
				})();
				p.catch(() => playbackInfoCache.delete(key));
				playbackInfoCache.set(key, p);
				return p;
			};
			this.playbackInfo.clear = (audioQuality) => {
				if (audioQuality === undefined) playbackInfoCache.clear();
				else {
					const suffix = `\u0000${audioQuality}`;
					for (const k of [...playbackInfoCache.keys()]) {
						if (k.endsWith(suffix)) playbackInfoCache.delete(k);
					}
				}
			};
			this.flacTags = memoize(() => makeTags(this));
			this.formatListeners = new Set();
			// The item's own members, as TidaLuna's. TidaLuna memoises
			// them; here every download asks the plugin's permission
			// again, so a repeated one is not handed the first answer.
			this.download = (...args) => downloadItem.apply(this, args);
			this.updateFormat = (...args) => updateItemFormat.apply(this, args);
		}
		static async fromId(itemId, contentType = "track") {
			if (itemId === undefined || itemId === null) return;
			const mediaItem = await fromStore("mediaItems", itemId, async (m) => {
				m ??= await MediaItem.fetchMediaItem(itemId, contentType);
				if (m === undefined || m === null) return;
				const item = m.item ?? m;
				L.content.mediaItems[itemId] = { item, type: contentType };
				return new MediaItem(itemId, { item }, contentType);
			});
			// A cached MediaItem originally built from a partial queue row can
			// gain fuller metadata once the full track arrives in the store.
			if (mediaItem) {
				const fresh = reduxStore.getState().content?.mediaItems?.[itemId]?.item;
				if (fresh && fresh !== mediaItem.tidalItem) {
					const cur = mediaItem.tidalItem;
					let identityUpdated = false;
					for (const key of ["title", "version", "isrc", "trackNumber", "volumeNumber", "duration", "audioQuality", "releaseDate", "streamStartDate", "album", "artist", "artists", "audioModes"]) {
						const incoming = fresh[key];
						if (incoming === undefined || incoming === null) continue;
						const missing = cur[key] === undefined || cur[key] === null || (Array.isArray(cur[key]) && cur[key].length === 0);
						if (missing) {
							cur[key] = incoming;
							if (key === "title" || key === "version" || key === "isrc" || key === "trackNumber" || key === "volumeNumber") identityUpdated = true;
						}
					}
					if ((!cur.mediaMetadata?.tags || cur.mediaMetadata.tags.length === 0) && fresh.mediaMetadata?.tags?.length > 0) {
						cur.mediaMetadata = fresh.mediaMetadata;
					}
					if (identityUpdated) {
						mediaItem.brainzItem.clear();
						mediaItem.brainzId.clear();
						mediaItem.title.clear();
						mediaItem.isrc.clear();
						mediaItem.releaseDate.clear();
						mediaItem.releaseDateStr.clear();
					}
				}
			}
			// A spatial-only track's real quality comes from its playback info.
			if (mediaItem && contentType === "track") await mediaItem.fetchBestQuality();
			return mediaItem;
		}
		// The best version of a recording: the track with the ISRC whose
		// quality is highest (stops at the first Max).
		static fromIsrc = memoize(async (isrc) => {
			let best;
			for await (const track of TidalApi.isrc(isrc)) {
				const maxTrackQuality = Quality.max(...Quality.fromMetaTags(track.attributes.mediaTags));
				if (!best || maxTrackQuality > best.bestQuality) {
					best = (await MediaItem.fromId(track.id)) ?? best;
					if ((best?.bestQuality ?? Quality.Lowest) >= Quality.Max) return best;
				}
			}
			return best;
		});
		static async fromPlaybackContext(ctx) {
			ctx ??= PlayState.playbackContext;
			if (ctx?.actualProductId === undefined || ctx?.actualProductId === null) return undefined;
			return MediaItem.fromId(ctx.actualProductId, ctx.actualVideoQuality === null || ctx.actualVideoQuality === undefined ? "track" : "video");
		}
		static async *fromIds(ids) {
			if (!ids) return;
			for (const id of ids.filter((x) => x !== undefined)) {
				const m = await MediaItem.fromId(id);
				if (m) yield m;
			}
		}
		static async *fromTMediaItems(t) {
			if (!t) return;
			for (const x of t.filter((y) => y !== undefined)) {
				const m = await MediaItem.fromId(x.item?.id ?? x.id, x.type ?? "track");
				if (m) yield m;
			}
		}
		static onPreload = registerEmitter((emit) =>
			intercept("player/PRELOAD_ITEM", unloads, async (item) => {
				if (item?.productId === undefined) return;
				const m = await MediaItem.fromId(item.productId, item.productType);
				if (m) emit(m, m.trace.err.withContext("preloadItem.runListeners"));
			}),
		);
		static onMediaTransition = registerEmitter((emit) => {
			let transitionSeq = 0;
			return interceptDeliverable("playbackControls/MEDIA_PRODUCT_TRANSITION", unloads, async ({ playbackContext }, _type, onlyPlugin) => {
				const seq = onlyPlugin === undefined ? ++transitionSeq : transitionSeq;
				const m = await MediaItem.fromPlaybackContext(playbackContext);
				if (m === undefined || seq !== transitionSeq) return;
				if (onlyPlugin === undefined) {
					// Whether the output plays spatial audio, learned from a
					// spatial track that played (Tidalfast's engine is stereo).
					if (m.tidalItem.audioModes?.includes("DOLBY_ATMOS") || m.tidalItem.audioModes?.includes("SONY_360RA")) MediaItem._supportsSpatialAudio = playbackContext?.actualAudioMode !== "STEREO";
					lastTransitionId = m.id;
				}
				await emit(m, m.trace.err.withContext("mediaProductTransition.runListeners"), onlyPlugin);
			});
		});
		static onPreMediaTransition = registerEmitter((emit) => {
			let preTransitionSeq = 0;
			return intercept("playbackControls/PREFILL_MEDIA_PRODUCT_TRANSITION", unloads, async ({ mediaProduct }) => {
				const seq = ++preTransitionSeq;
				const m = await MediaItem.fromId(mediaProduct?.productId, mediaProduct?.productType);
				if (m && seq === preTransitionSeq) await emit(m, m.trace.err.withContext("prefillMPT.runListeners"));
			});
		});
		play() {
			return PlayState.play(this.id);
		}
		async *isrcs() {
			if (this.contentType !== "track") return;
			const seen = new Set();
			if (!this.tidalItem.isrc) await this.fetchTidalMediaItem().catch(() => {});
			if (this.tidalItem.isrc) {
				seen.add(this.tidalItem.isrc);
				yield this.tidalItem.isrc;
			}
			const b = await this.brainzItem().catch(() => undefined);
			for (const i of b?.recording?.isrcs ?? []) if (!seen.has(i)) {
				seen.add(i);
				yield i;
			}
		}
		async copyright() {
			if (this.tidalItem.copyright == null) await this.fetchTidalMediaItem().catch(() => {});
			if (this.tidalItem.copyright) return this.tidalItem.copyright;
			const album = await this.album().catch(() => undefined);
			return album?.tidalAlbum?.copyright ?? undefined;
		}
		async bpm() {
			if (this.tidalItem.bpm == null) await this.fetchTidalMediaItem().catch(() => {});
			const n = Number(this.tidalItem.bpm);
			return Number.isFinite(n) && n > 0 ? n : undefined;
		}
		get trackNumber() {
			return this.tidalItem.trackNumber;
		}
		get volumeNumber() {
			return this.tidalItem.volumeNumber;
		}
		get replayGainPeak() {
			return this.tidalItem.peak;
		}
		get replayGain() {
			return this.contentType === "track" ? this.tidalItem.replayGain : 0;
		}
		get url() {
			return this.tidalItem.url ?? `https://tidal.com/browse/${this.contentType}/${this.id}`;
		}
		get qualityTags() {
			if (this.contentType !== "track") return [];
			const tags = Quality.fromMetaTags(this.tidalItem.mediaMetadata?.tags);
			const aq = Quality.fromAudioQuality(this.tidalItem.audioQuality);
			if (tags.length === 0 && aq !== undefined && aq < Quality.High) tags.push(Quality.High);
			return tags;
		}
		get bestQuality() {
			if (this.contentType !== "track") {
				this.trace.warn("MediaItem quality called on non-track!", this);
				return Quality.High;
			}
			const allTags = Quality.fromMetaTags(this.tidalItem.mediaMetadata?.tags);
			const tags = allTags.filter((q) => q !== Quality.Atmos && q !== Quality.Sony630);
			// Spatial audio cannot say what its quality is: a spatial-only
			// track is what its playback info reported, HiRes until then.
			if (tags.length === 0 && allTags.length > 0) return Quality.fromAudioQuality(this.cache.actualAudioQuality) ?? Quality.HiRes;
			return Quality.max(...tags, Quality.fromAudioQuality(this.tidalItem.audioQuality) ?? Quality.Lowest);
		}
		get duration() {
			return this.tidalItem.duration;
		}
		async downloadProgress() {
			const plugin = L.pluginFromStack() ?? L.running ?? null;
			if (plugin === null) return undefined;
			return callOp("audio.progress", { plugin, id: String(this.id) }) ?? undefined;
		}
		async _download(path, audioQuality) {
			// A download needs the user's permission (asked here at first
			// use) and goes only where the user picked for this plugin
			// (otherwise the app asks for a folder first).
			const plugin = L.pluginFromStack() ?? L.running ?? null;
			const target = Array.isArray(path) ? path.filter((p) => p !== undefined && p !== null && p !== "").map(String).join("/") : path;
			if (typeof target !== "string" || target === "") throw new Error("MediaItem.download needs a file path");
			await L.permit({ plugin, kind: "save_audio" });
			// Luna tags the FLAC it writes with flacTags() and the cover
			// (flac-stream-tagger: upper-case keys, one comment per value).
			const { tags, coverUrl } = await this.flacTags();
			const comments = [];
			for (const key in tags) {
				const value = tags[key];
				if (value === undefined || value === null) continue;
				for (const v of Array.isArray(value) ? value : [value]) comments.push(`${key.toUpperCase()}=${v}`);
			}
			let cover = null;
			if (coverUrl !== undefined)
				cover = await fetch(coverUrl)
					.then((res) => (res.ok ? res.arrayBuffer() : undefined))
					.then((buf) => (buf === undefined ? null : L.b64enc(new Uint8Array(buf))))
					.catch(() => null);
			const r = await callOpAsync("audio.save", { plugin, id: String(this.id), quality: audioQuality ?? null, path: target, comments, cover });
			return r?.path;
		}
		// The extension Luna's download has for that quality: what the
		// stream's manifest type makes it (a DASH stream is an MP4).
		async fileExtension(audioQuality) {
			const info = await this.playbackInfo(audioQuality);
			if (!info) throw new Error(`Track ${this.id} is not available`);
			const mime = String(info.stream?.mimeType ?? info.manifest?.mimeType ?? "").toLowerCase();
			const codec = String(info.stream?.codec ?? info.manifest?.codecs ?? "").toLowerCase();
			if (mime.includes("flac") && !mime.includes("mp4")) return "flac";
			if (info.manifestMimeType === "application/dash+xml" || mime.includes("mp4") || codec.startsWith("mp4a") || codec.startsWith("aac")) return "m4a";
			if (info.manifestMimeType === "application/vnd.tidal.bts") return "flac";
			return audioQuality === "LOW" || audioQuality === "HIGH" ? "m4a" : "flac";
		}
		// The stream's format, as Luna's MediaItem reads it from TIDAL's
		// manifest: { audioQuality, bitDepth, sampleRate, codec, bitrate,
		// duration }. Tidalfast never hands plugins a manifest, stream URL
		// or DRM data; the playing track's format comes from the local
		// engine (playbackContext), others from what their quality tier
		// fixes (16-bit 44.1 kHz FLAC for LOSSLESS, AAC 320/96 kb/s) or what
		// was seen when they played.
		withFormat(u, audioQuality, listener) {
			// A listener for the playing song at the quality its
			// playbackContext names (or at none) asks for the format of
			// what plays: it hears the engine's figures once the stream
			// has them, whatever tier the stream turns out to be.
			const ctx = PlayState.playbackContext;
			const playing = ctx && String(ctx.actualProductId) === String(this.id) && (audioQuality === undefined || audioQuality === null || audioQuality === ctx.actualAudioQuality);
			const entry = { audioQuality, listener, playing, trace: this.trace };
			watchFormats();
			formatState();
			this.formatListeners.add(entry);
			const watchers = formatWatchers.get(String(this.id)) ?? new Set();
			formatWatchers.set(String(this.id), watchers);
			watchers.add(entry);
			const unload = () => {
				this.formatListeners.delete(entry);
				watchers.delete(entry);
				if (watchers.size === 0 && formatWatchers.get(String(this.id)) === watchers) formatWatchers.delete(String(this.id));
			};
			u?.add(unload);
			const known = knownFormat(this.id, audioQuality);
			if (known) {
				try {
					listener(known);
				} catch (err) {
					this.trace.err.withContext("withFormat")(err);
				}
			}
			return unload;
		}
		async _updateFormat(audioQuality, force) {
			if (this.contentType !== "track") return undefined;
			const id = String(this.id);
			const playing = () => {
				const ctx = PlayState.playbackContext;
				return ctx && String(ctx.actualProductId) === id ? ctx : undefined;
			};
			// Asked of the playing song at the quality its playbackContext
			// names, or at none: the format of what plays. The context
			// names the expected tier while the stream loads, and the
			// stream may turn out another; its figures are the answer.
			const asked = playing();
			const ofPlaying = asked !== undefined && (audioQuality === undefined || audioQuality === null || asked.actualAudioQuality === audioQuality);
			let fmt;
			let fromEngine = false;
			if (ofPlaying) {
				// The engine reports the decoded format a moment after the
				// song starts; waiting ends if another song plays meanwhile.
				for (let i = 0; i < 20 && playing() && !playing().sampleRate; i++) await new Promise((r) => setTimeout(r, 250));
				const ctx = playing();
				if (ctx?.sampleRate) {
					fmt = engineFormat(ctx);
					fromEngine = true;
				}
			}
			const q = audioQuality ?? PlayState.playbackContext?.actualAudioQuality ?? this.bestQuality.audioQuality;
			// The engine's figures, else what TIDAL's playback info says
			// (asked here as Luna asks it: bit depth, sample rate, and the
			// bit rate from the manifest or the file's size), else what the
			// tier fixes.
			const tier = tierFormat(q, this.duration);
			if (!fmt && (force || !engineKeys.has(`${id}|${q}`))) {
				const info = await this.playbackInfo(q).catch(() => undefined);
				if (info) fmt = formatCache.get(`${id}|${info.audioQuality ?? q}`);
			}
			fmt ??= (!force && knownFormat(id, q)) || formatCache.get(`${id}|${q}`) || tier;
			if (!fmt) return undefined;
			formatCache.set(`${id}|${fmt.audioQuality}`, fmt);
			if (fromEngine) engineKeys.add(`${id}|${fmt.audioQuality}`);
			for (const { audioQuality: want, listener, playing: forPlaying } of this.formatListeners) {
				const hears = want === undefined || want === null || want === fmt.audioQuality || (fromEngine && (forPlaying || want === audioQuality));
				if (!hears) continue;
				try {
					await listener(fmt);
				} catch (err) {
					this.trace.err.withContext("updateFormat.listener")(err);
				}
			}
			return fmt;
		}
	}
	const downloadItem = MediaItem.prototype._download;
	const updateItemFormat = MediaItem.prototype._updateFormat;
	delete MediaItem.prototype._download;
	delete MediaItem.prototype._updateFormat;
	// Formats seen, by `id|audioQuality`.
	const formatCache = new Map();
	// The keys of formats the engine reported (they stay over a playback info's).
	const engineKeys = new Set();
	// `withFormat` listeners by song id, for the engine's figures to reach
	// as the song plays.
	const formatWatchers = new Map();
	// What TIDAL's playback info says of a song (bit depth, sample rate, and
	// the codec and bit rate its manifest names; the manifest itself never
	// reaches plugins) is the song's format for `withFormat` and
	// `updateFormat`, in place of the tier's assumption. The format the
	// engine reported while the song played is kept over it.
	const rememberInfoFormat = (item, asked, info) => {
		const quality = info.audioQuality ?? asked;
		const key = `${item.id}|${quality}`;
		if (!quality || engineKeys.has(key)) return;
		const tier = tierFormat(quality, item.duration);
		const stream = info.stream ?? {};
		formatCache.set(key, {
			...tier,
			audioQuality: quality,
			bitDepth: info.bitDepth ?? tier?.bitDepth,
			sampleRate: info.sampleRate ?? tier?.sampleRate,
			codec: stream.codec ?? tier?.codec,
			bitrate: stream.bitrate ?? (stream.bytes && item.duration ? Math.round((stream.bytes * 8) / item.duration) : tier?.bitrate),
			duration: item.duration,
		});
	};
	const knownFormat = (id, q) => {
		if (q === undefined || q === null) {
			for (const [k, v] of formatCache) if (k.startsWith(`${id}|`)) return v;
			return undefined;
		}
		return formatCache.get(`${id}|${q}`);
	};
	const engineFormat = (ctx) => {
		const codec = ctx.codec ? String(ctx.codec).toLowerCase() : undefined;
		const fmt = { audioQuality: ctx.actualAudioQuality, sampleRate: ctx.sampleRate ?? undefined, bitDepth: ctx.bitDepth ?? undefined, codec, duration: ctx.actualDuration ?? undefined };
		const tier = tierFormat(ctx.actualAudioQuality);
		// The engine's bit rate (the manifest's, else the file's size over
		// its length, as TidaLuna works it out); a lossy tier fixes one.
		if (ctx.bitrate) fmt.bitrate = ctx.bitrate;
		else if (tier?.bitrate && codec !== "flac") fmt.bitrate = tier.bitrate;
		return fmt;
	};
	// What a TIDAL quality tier fixes about its stream.
	const tierFormat = (q, duration) => {
		switch (q) {
			case "LOW":
				return { audioQuality: q, sampleRate: 44100, codec: "aac", bitrate: 96000, duration };
			case "HIGH":
				return { audioQuality: q, sampleRate: 44100, codec: "aac", bitrate: 320000, duration };
			case "LOSSLESS":
				return { audioQuality: q, sampleRate: 44100, bitDepth: 16, codec: "flac", duration };
			case "HI_RES_LOSSLESS":
				return { audioQuality: q, bitDepth: 24, codec: "flac", duration };
			default:
				return undefined;
		}
	};
	// The engine's format reaches songs as they play: listeners of the
	// playing track hear it without asking (Tidal Tags' column of a row).
	let lastFormatKey = "";
	let formatWatch = null;
	const watchFormats = () => {
		if (formatWatch) return;
		const watch = () => formatState();
		formatWatch = reduxStore.subscribe(watch);
		// The first plugin to ask started it, but it serves all of them.
		L.disownSubscriber(watch);
		formatState();
	};
	const formatState = () => {
		const ctx = PlayState.playbackContext;
		if (!ctx?.actualProductId || !ctx.sampleRate) return;
		const key = `${ctx.actualProductId}|${ctx.actualAudioQuality}|${ctx.sampleRate}|${ctx.bitDepth}|${ctx.bitrate}`;
		if (key === lastFormatKey) return;
		lastFormatKey = key;
		const fmt = engineFormat(ctx);
		formatCache.set(`${ctx.actualProductId}|${ctx.actualAudioQuality}`, fmt);
		engineKeys.add(`${ctx.actualProductId}|${ctx.actualAudioQuality}`);
		// However the song started, its listeners hear what it plays at: a
		// listener for that tier, for any, or for the playing song.
		for (const entry of [...(formatWatchers.get(String(ctx.actualProductId)) ?? [])]) {
			const want = entry.audioQuality;
			if (want !== undefined && want !== null && want !== fmt.audioQuality && !entry.playing) continue;
			try {
				const r = entry.listener(fmt);
				if (r instanceof Promise) r.catch((err) => entry.trace.err.withContext("withFormat.listener")(err));
			} catch (err) {
				entry.trace.err.withContext("withFormat.listener")(err);
			}
		}
	};

	// ---------------------------------------------------------------- PlayState
	class PlayState {
		static MIN_SCROBBLE_DURATION = 240000;
		static MIN_SCROBBLE_PERCENTAGE = 0.5;
		static cumulativePlaytime = 0;
		static lastPlayStart = undefined;
		static trace = libTrace.withSource(".PlayState").trace;
		// TIDAL's player object (its web player's nativePlayer). Playback is
		// the app's: the getters read the app's playback state as TIDAL's
		// player reports its own, play/pause/seek drive the app. What only
		// TIDAL's web player can do (load a stream, preload, report to
		// TIDAL's event tracking, pick an output device) fails with
		// NotSupportedError, as a missing feature does, never silently.
		static activePlayer = (() => {
			const st = () => reduxStore.getState();
			const ctx = () => st().playbackControls?.playbackContext ?? null;
			const unsupported = (name) => new DOMException(`activePlayer.${name}: TIDAL's web player is not part of Tidalfast; playback is the app's`, "NotSupportedError");
			const fails = (name, n, isAsync) => {
				const f = isAsync
					? {
							async [name]() {
								throw unsupported(name);
							},
						}[name]
					: {
							[name]() {
								throw unsupported(name);
							},
						}[name];
				Object.defineProperty(f, "length", { value: n });
				return f;
			};
			// TIDAL's base player (shared by its players).
			class BasePlayer {
				get currentTime() {
					const pc = st().playbackControls;
					return L.playbackTime?.(pc) ?? (pc?.latestCurrentTime ?? 0);
				}
				get currentStreamingSessionId() {
					return ctx()?.playbackSessionId ?? st().activePlayer?.currentStreamingSessionId ?? undefined;
				}
				get currentMediaProduct() {
					const c = ctx();
					if (!c?.actualProductId) return null;
					const q = st().playQueue;
					const el = q?.elements?.[q.currentIndex];
					return { productId: String(c.actualProductId), productType: el?.context?.type === "video" ? "video" : "track", referenceId: el?.uid ?? String(c.actualProductId), sourceId: String(el?.context?.id ?? q?.sourceEntityId ?? ""), sourceType: String(el?.context?.type ?? q?.sourceEntityType ?? "").toUpperCase() };
				}
				get duration() {
					return ctx()?.actualDuration ?? null;
				}
				get expired() {
					return false;
				}
				get isActivePlayer() {
					return true;
				}
				get nextItem() {
					return undefined;
				}
				get playbackState() {
					return st().playbackControls?.playbackState;
				}
				get prefetched() {
					return false;
				}
				get preloadedStreamingSessionId() {
					return undefined;
				}
				get startAssetPosition() {
					return ctx()?.assetPosition ?? 0;
				}
				set outputDeviceType(_v) {
					throw unsupported("outputDeviceType");
				}
				// Only on TIDAL's own development hosts does it log anything.
				debugLog() {}
				hasNextItem() {
					return this.preloadedStreamingSessionId;
				}
				hasStarted() {
					return !!this.currentStreamingSessionId && this.playbackState !== "IDLE";
				}
			}
			for (const [name, n, isAsync] of [["adjustedVolume", 1], ["attachPlaybackEngineEndedHandler", 0], ["cleanUpStoredPreloadInfo", 0], ["detachPlaybackEngineEndedHandler", 0], ["eventTrackingStreamingEnded", 2], ["eventTrackingStreamingStarted", 1], ["finishCurrentMediaProduct", 1], ["hardReload", 2, true], ["maybeHardReload", 0, true], ["mediaProductActuallyStarted", 1], ["mediaProductStarted", 1], ["overwriteMediaProduct", 2], ["seekEnd", 1], ["seekStart", 1], ["setStateToXIfNotYInZMs", 3, true], ["updateVolumeLevel", 0], ["updateVolumeLevelForNextProduct", 0]])
				Object.defineProperty(BasePlayer.prototype, name, { value: fails(name, n, isAsync), writable: true, configurable: true });
			class NativePlayer extends BasePlayer {
				name = "nativePlayer";
				playbackEngineHandlerAttached = false;
				get ready() {
					return Promise.resolve();
				}
				get volume() {
					return (st().playbackControls?.volume ?? 100) / 100;
				}
				getPosition() {
					return this.currentTime;
				}
				async play() {
					return PlayState.play();
				}
				pause() {
					PlayState.pause();
				}
				async seek(t) {
					return PlayState.seek(t);
				}
			}
			for (const [name, n, isAsync] of [["abandon", 0], ["handleAutomaticTransitionToPreloadedMediaProduct", 0, true], ["load", 2, true], ["mediaStateChange", 1, true], ["nativeEvent", 1, true], ["next", 1, true], ["playbackEngineEndedHandler", 1, true], ["registerEventListeners", 0], ["reset", 0, true], ["skipToPreloadedMediaProduct", 0, true], ["unloadPreloadedMediaProduct", 0, true], ["updateDeviceMode", 0], ["updateOutputDevice", 0]])
				Object.defineProperty(NativePlayer.prototype, name, { value: fails(name, n, isAsync), writable: true, configurable: true });
			return new NativePlayer();
		})();
		static get playbackControls() {
			return reduxStore.getState().playbackControls;
		}
		static get playbackContext() {
			return this.playbackControls.playbackContext;
		}
		static get playQueue() {
			return reduxStore.getState().playQueue;
		}
		static get currentTime() {
			const pc = this.playbackControls;
			return L.playbackTime?.(pc) ?? (pc.latestCurrentTime ?? 0);
		}
		static nextMediaItem() {
			return MediaItem.fromId(this.playQueue.elements[this.playQueue.currentIndex + 1]?.mediaItemId);
		}
		static previousMediaItem() {
			return MediaItem.fromId(this.playQueue.elements[this.playQueue.currentIndex - 1]?.mediaItemId);
		}
		static get state() {
			return this.playbackControls.playbackState;
		}
		static get desiredState() {
			return this.playbackControls.desiredPlaybackState;
		}
		static get shuffle() {
			return this.playQueue.shuffleModeEnabled;
		}
		static setShuffle(shuffle, shuffleItems = false) {
			if (shuffleItems) return shuffle ? actions["playQueue/ENABLE_SHUFFLE_MODE_AND_SHUFFLE_ITEMS"]({ shuffleSeed: Math.random() }) : actions["playQueue/DISABLE_SHUFFLE_MODE_AND_UNSHUFFLE_ITEMS"]();
			if (shuffle !== this.shuffle) shuffle ? actions["playQueue/ENABLE_SHUFFLE_MODE"]() : actions["playQueue/DISABLE_SHUFFLE_MODE"]();
		}
		static RepeatMode = RepeatMode;
		static get repeatMode() {
			return this.playQueue.repeatMode;
		}
		static setRepeatMode(m) {
			actions["playQueue/SET_REPEAT_MODE"](m);
		}
		static get playing() {
			return this.desiredState === "PLAYING";
		}
		static play(mediaItemId) {
			if (mediaItemId !== undefined) {
				this.playNext(mediaItemId);
				this.next();
			}
			actions["playbackControls/PLAY"]();
		}
		static pause() {
			actions["playbackControls/PAUSE"]();
		}
		static next() {
			actions["playQueue/MOVE_NEXT"]();
		}
		static previous() {
			actions["playQueue/MOVE_PREVIOUS"]();
		}
		static moveTo(i) {
			actions["playQueue/MOVE_TO"](i);
		}
		static playNext(ids) {
			ids = Array.isArray(ids) ? ids : [ids];
			actions["playQueue/ADD_NEXT"]({ mediaItemIds: ids, context: { type: "UNKNOWN" } });
		}
		static updatePlayQueue(q) {
			actions["playQueue/RESET"]({ ...PlayState.playQueue, ...q });
		}
		static get playTime() {
			const pc = this.playbackControls;
			return L.playbackTime?.(pc) ?? (pc.latestCurrentTime ?? 0);
		}
		static seek(t) {
			actions["playbackControls/SEEK"](t);
		}
		static onScrobble = registerEmitter(async (onScrobble) => {
			let current = await MediaItem.fromPlaybackContext();
			let done = false;
			const check = (m) => {
				if (done || m.duration === undefined) return;
				if (PlayState.lastPlayStart !== undefined) {
					PlayState.cumulativePlaytime += Date.now() - PlayState.lastPlayStart;
					PlayState.lastPlayStart = Date.now();
				}
				const enough = PlayState.cumulativePlaytime >= PlayState.MIN_SCROBBLE_DURATION || PlayState.cumulativePlaytime >= m.duration * PlayState.MIN_SCROBBLE_PERCENTAGE * 1000;
				if (enough) {
					done = true;
					onScrobble(m, PlayState.trace.err.withContext("onScrobble"));
				}
			};
			MediaItem.onMediaTransition(unloads, (m) => {
				if (current !== undefined) check(current);
				current = m;
				PlayState.cumulativePlaytime = 0;
				if (PlayState.lastPlayStart !== undefined) PlayState.lastPlayStart = Date.now();
				done = false;
			});
			intercept("playbackControls/SET_PLAYBACK_STATE", unloads, (s) => {
				if (s === "IDLE" && current !== undefined) check(current);
			});
		});
		static onState = registerEmitter((emit) =>
			interceptDeliverable("playbackControls/SET_PLAYBACK_STATE", unloads, (s, _type, onlyPlugin) => emit(s, PlayState.trace.err.withContext("onState"), onlyPlugin)),
		);
	}
	intercept("playbackControls/SET_PLAYBACK_STATE", unloads, (state) => {
		if (state === "PLAYING") PlayState.lastPlayStart ??= Date.now();
		else {
			if (PlayState.lastPlayStart !== undefined) PlayState.cumulativePlaytime += Date.now() - PlayState.lastPlayStart;
			PlayState.lastPlayStart = undefined;
		}
	});

	// ---------------------------------------------------------------- context menu
	// The host opens a menu for some media items; plugins add buttons and
	// call show(); the buttons shown are sent back to the host as menu entries.
	const menuButtons = new Map();
	let buttonSeq = 1;
	// Luna's `contextMenu` is the list in TIDAL's menu.
	const MENU_LIST = '[data-type="list-container__context-menu"]';
	const fakeMenu = () => {
		const el = document.createElement("ul");
		el.setAttribute("data-type", "list-container__context-menu");
		return el;
	};
	let shown = [];
	// What plugins do to their elements while the menu shows their rows: other
	// words, a colour, how far a download is.
	const rowWatch = new MutationObserver(() => {
		for (const s of [...shown]) menuButtons.get(s.id)?._sync();
	});
	const showRows = (rows) => {
		if (!rows.length) rowWatch.disconnect();
		shown = rows;
		callOp("context_menu.items", { items: shown });
	};
	const BLOCKS = /^(div|p|ul|ol|li|section|header|footer|h[1-6])$/;
	// An element's words as they are drawn, each block in it on a line.
	const linesOf = (el) => {
		const lines = [""];
		const read = (n) => {
			for (const c of n.childNodes) {
				if (c.nodeType === 3) lines[lines.length - 1] += c.data;
				else if (c.nodeType !== 1 || c.localName === "svg" || c.localName === "style" || c.style?.display === "none") continue;
				else if (c.localName === "br") lines.push("");
				else {
					const block = BLOCKS.test(c.localName);
					if (block) lines.push("");
					read(c);
					if (block) lines.push("");
				}
			}
		};
		read(el);
		const said = lines.map((l) => l.replace(/\s+/g, " ").trim());
		return said.filter((l) => l !== "").join("\n");
	};
	class ContextMenuButton {
		constructor(plugin) {
			this.id = buttonSeq++;
			this.plugin = plugin;
			this._text = "";
			this._onClick = undefined;
			this._element = undefined;
		}
		get elem() {
			return this._element;
		}
		// As Luna's: a new element takes the button's text and click.
		set elem(e) {
			if (this._element !== undefined && this._element !== e) this._element.parentElement?.parentElement?.remove?.();
			this._element = e;
			if (e === undefined) return;
			e.innerText = this._text;
			e.onclick = (ev) => {
				ev?.preventDefault?.();
				this._onClick?.(ev);
			};
		}
		get text() {
			return this._text;
		}
		set text(t) {
			this._text = String(t);
			if (this._element !== undefined) this._element.innerText = this._text;
			this._sync();
		}
		// What the native menu draws of the element: text, colour, visibility,
		// disabled state, optional inline SVG icon, and optional progress fill.
		_look() {
			const el = this._element;
			const parent = el?.parentElement;
			const st = el?.style;
			const pst = parent?.style;
			const color = typeof st?.color === "string" && st.color.trim() !== "" ? st.color.trim() : null;
			const hidden = !!el && (st?.display === "none" || st?.visibility === "hidden" || el.hidden === true || pst?.display === "none");
			const op = st?.opacity !== undefined && st.opacity !== "" ? Number(st.opacity) : NaN;
			const disabled = !!el && (el.disabled === true || el.getAttribute?.("aria-disabled") === "true" || parent?.disabled === true || parent?.getAttribute?.("aria-disabled") === "true" || st?.pointerEvents === "none" || pst?.pointerEvents === "none" || (Number.isFinite(op) && op > 0 && op <= 0.55));
			const svgEl = el?.querySelector?.("svg") ?? parent?.querySelector?.("svg") ?? null;
			const rawSvg = typeof svgEl?.outerHTML === "string" && svgEl.outerHTML.includes("<svg") ? svgEl.outerHTML.slice(0, 16384) : null;
			let progress = el ? (L.css?.barShare?.(el) ?? null) : null;
			if (progress === null && el) {
				const attr = el.getAttribute?.("data-progress") ?? parent?.getAttribute?.("data-progress");
				if (attr !== null && attr !== undefined && attr !== "") {
					const n = Number(attr);
					if (Number.isFinite(n)) progress = Math.max(0, Math.min(1, n > 1 ? n / 100 : n));
				}
			}
			if (progress === null && el) {
				const progEl = el.querySelector?.("progress") ?? parent?.querySelector?.("progress");
				if (progEl) {
					const v = Number(progEl.value), m = Number(progEl.max) || 1;
					if (Number.isFinite(v) && m > 0) progress = Math.max(0, Math.min(1, v / m));
				}
			}
			if (progress === null && el) {
				const bg = String(st?.backgroundImage || st?.background || pst?.backgroundImage || pst?.background || "");
				const gm = /linear-gradient\([^)]*?(\d+(?:\.\d+)?)%/i.exec(bg);
				if (gm) {
					const pct = Number(gm[1]);
					if (Number.isFinite(pct) && pct >= 0 && pct <= 100) progress = pct / 100;
				}
			}
			return { color, hidden, disabled, iconSvg: rawSvg, progress };
		}
		// The words of its row: a plugin may have put its own in the element.
		_words() {
			return (this._element && linesOf(this._element)) || this._text;
		}
		// What the native menu shows for this button.
		_sync() {
			const s = shown.find((x) => x.id === this.id);
			if (!s) return;
			const text = this._words();
			const look = this._look();
			if (s.text === text && s.color === look.color && s.hidden === look.hidden && s.disabled === look.disabled && s.iconSvg === look.iconSvg && s.progress === look.progress) return;
			s.text = text;
			Object.assign(s, look);
			callOp("context_menu.items", { items: shown });
		}
		async show(contextMenu) {
			if (!contextMenu) return this.elem;
			if (this._element === undefined) {
				// The element Luna hands out: the span of a `contextmenu-item` row.
				const row = document.createElement("div");
				row.setAttribute("data-type", "contextmenu-item");
				const button = document.createElement("button");
				const span = document.createElement("span");
				button.appendChild(span);
				row.appendChild(button);
				this.elem = span;
			} else if (this._element.style.display === "none") {
				this._element.style.display = "";
			}
			const el = this._element;
			rowWatch.observe(el, { attributes: true, childList: true, characterData: true, subtree: true });
			if (el.parentElement) rowWatch.observe(el.parentElement, { attributes: true, childList: true });
			const row = { id: this.id, plugin: this.plugin ?? null, text: this._words(), ...this._look() };
			const at = shown.findIndex((x) => x.id === this.id);
			showRows(at < 0 ? [...shown, row] : shown.with(at, row));
			// The plugin styles and words its element after show() returns.
			L.internalTimeout(() => this._sync(), 0);
			return el;
		}
		hide() {
			if (this._element) this._element.style.display = "none";
			const others = shown.filter((x) => x.id !== this.id);
			if (others.length !== shown.length) showRows(others);
		}
		onClick(cb) {
			this._onClick = cb;
			if (this._element !== undefined) {
				this._element.onclick = (ev) => {
					ev?.preventDefault?.();
					this._onClick?.(ev);
				};
			}
		}
	}
	class ContextMenu {
		static trace = libTrace.withSource(".ContextMenu").trace;
		static buttons = new Set();
		static addButton(u) {
			const b = new ContextMenuButton(L.currentPlugin());
			ContextMenu.buttons.add(b);
			menuButtons.set(b.id, b);
			u?.add(() => {
				ContextMenu.buttons.delete(b);
				menuButtons.delete(b.id);
				b.hide();
			});
			return b;
		}
		static async getCurrent() {
			// Return the real native menu immediately when mounted, otherwise
			// return the active detached menu (whose children are adopted via
			// MutationObserver as soon as the real one mounts).
			const el = document.querySelector(MENU_LIST);
			if (el) {
				adoptMenuChildren(ContextMenu._current, el);
				ContextMenu._current = el;
				return el;
			}
			return ContextMenu._current ?? null;
		}
		static onOpen = registerEmitter((onOpen) => {
			intercept("contextMenu/OPEN", unloads, async (event) => {
				const contextMenu = await ContextMenu.getCurrent();
				if (contextMenu) onOpen({ event, contextMenu }, ContextMenu.trace.msg.err.withContext(".onOpen"));
			});
		});
		static onMediaItem = registerEmitter((onMediaItem) => {
			intercept("contextMenu/OPEN_MEDIA_ITEM", unloads, async (item) => {
				const contextMenu = await ContextMenu.getCurrent();
				if (contextMenu) onMediaItem({ mediaCollection: MediaItems.fromIds([item.id]), contextMenu }, ContextMenu.trace.err.withContext("onMediaItem"));
			});
			intercept("contextMenu/OPEN_MULTI_MEDIA_ITEM", unloads, async (items) => {
				const contextMenu = await ContextMenu.getCurrent();
				if (contextMenu) onMediaItem({ mediaCollection: MediaItems.fromIds(items.ids), contextMenu }, ContextMenu.trace.err.withContext("onMediaItem"));
			});
			intercept("contextMenu/OPEN_PLAYLIST_ITEM_MULTI_SELECT", unloads, async (items) => {
				const contextMenu = await ContextMenu.getCurrent();
				const rawIds = items?.ids ?? items?.mediaItemIds ?? (Array.isArray(items?.items) ? items.items.map((x) => x?.id ?? x?.mediaItemId ?? x) : []);
				if (contextMenu && rawIds.length > 0) onMediaItem({ mediaCollection: MediaItems.fromIds(rawIds), contextMenu }, ContextMenu.trace.err.withContext("onMediaItem"));
			});
			ContextMenu.onOpen(unloads, async ({ event, contextMenu }) => {
				if (event.type === "ALBUM") {
					const a = await Album.fromId(event.id);
					if (a) onMediaItem({ mediaCollection: a, contextMenu });
				} else if (event.type === "PLAYLIST") {
					const p = await Playlist.fromId(event.id);
					if (p) onMediaItem({ mediaCollection: p, contextMenu });
				}
			});
		});
	}
	let menuAdoptStop = null;
	const stopMenuAdopt = () => {
		menuAdoptStop?.();
		menuAdoptStop = null;
	};
	const adoptMenuChildren = (fake, real) => {
		if (!fake || !real || fake === real) return;
		while (fake.firstChild) real.appendChild(fake.firstChild);
		if (fake._adoptedTo !== real) {
			fake._adoptedTo = real;
			for (const m of ["appendChild", "insertBefore", "append", "prepend"]) {
				fake[m] = (...args) => real[m](...args);
			}
		}
	};
	// arg: { kind: "track" | "tracks" | "album" | "playlist" | "artist" | "mix" | "add_to" | "user_profile", ids: [...] }
	L.contextMenuOpen = ({ kind, ids }) => {
		stopMenuAdopt();
		L.menuCloseSaid = false;
		showRows([]);
		const fake = fakeMenu();
		ContextMenu._current = fake;
		if (typeof MutationObserver === "function" && document.body) {
			const tryAdopt = () => {
				if (ContextMenu._current !== fake) return true;
				const real = document.querySelector(MENU_LIST);
				if (!real) return false;
				adoptMenuChildren(fake, real);
				ContextMenu._current = real;
				return true;
			};
			if (!tryAdopt()) {
				const mo = new MutationObserver(() => {
					if (tryAdopt()) stopMenuAdopt();
				});
				mo.observe(document.body, { childList: true, subtree: true });
				const timer = L.internalTimeout(() => stopMenuAdopt(), 1500);
				menuAdoptStop = () => {
					mo.disconnect();
					clearTimeout(timer);
				};
			}
		}
		const coerceId = (v) => (v !== undefined && v !== null && /^\d+$/.test(String(v)) ? Number(v) : v);
		const id = ids?.[0];
		const numId = coerceId(id);
		if (kind === "playlist") L.hostDispatch("contextMenu/OPEN", JSON.stringify({ type: "PLAYLIST", id, position: [0, 0] }));
		else if (kind === "album") L.hostDispatch("contextMenu/OPEN", JSON.stringify({ type: "ALBUM", id: numId, position: [0, 0] }));
		else if (kind === "artist") L.hostDispatch("contextMenu/OPEN", JSON.stringify({ type: "ARTIST", id: numId, position: [0, 0] }));
		else if (kind === "mix") L.hostDispatch("contextMenu/OPEN", JSON.stringify({ type: "MIX", id, position: [0, 0] }));
		else if (kind === "add_to") L.hostDispatch("contextMenu/OPEN", JSON.stringify({ type: "ADD_TO", id: numId, position: [0, 0] }));
		else if (kind === "user_profile") L.hostDispatch("contextMenu/OPEN", JSON.stringify({ type: "USER_PROFILE", position: [0, 0] }));
		else if ((ids?.length ?? 0) > 1) L.hostDispatch("contextMenu/OPEN_MULTI_MEDIA_ITEM", JSON.stringify({ type: "MULTI_MEDIA_ITEM", ids: ids.map(coerceId), position: [0, 0], sourceContext: { type: "UNKNOWN" } }));
		else L.hostDispatch("contextMenu/OPEN_MEDIA_ITEM", JSON.stringify({ type: "MEDIA_ITEM", id: numId, position: [0, 0], canBlock: false, contextMenuLocation: "trackList", sourceContext: { type: "UNKNOWN" } }));
	};
	L.contextMenuClick = ({ id }) => {
		const b = menuButtons.get(id);
		if (!b) return;
		const ev = { preventDefault() {}, stopPropagation() {}, target: b._element, currentTarget: b._element };
		try {
			const r = b._onClick?.(ev);
			if (r instanceof Promise) r.catch(L.reportError);
		} catch (err) {
			L.reportError(err);
		}
	};
	// The menu closed, by a click beside it or a row's, on another page. Not
	// told twice when a plugin's own `contextMenu/CLOSE` closed it.
	L.contextMenuClosed = () => {
		stopMenuAdopt();
		ContextMenu._current = null;
		if (shown.length) showRows([]);
		if (L.menuCloseSaid) L.menuCloseSaid = false;
		else L.hostDispatch("contextMenu/CLOSE", "null");
	};
	L.contextMenuDrop = (plugin) => {
		for (const [id, b] of menuButtons) if (b.plugin === plugin) menuButtons.delete(id);
		const others = shown.filter((s) => s.plugin !== plugin);
		if (others.length !== shown.length) showRows(others);
	};

	// ---------------------------------------------------------------- StyleTag
	class StyleTag {
		constructor(id, u, css) {
			this.id = id;
			this.styleTag = (id ? document.getElementById(id) : null) ?? this.createElement();
			this.css = css;
			u?.add(this.remove.bind(this));
		}
		createElement() {
			const tag = document.createElement("style");
			if (this.id) tag.id = this.id;
			return tag;
		}
		remove() {
			this.styleTag.remove();
		}
		add() {
			document.head.appendChild(this.styleTag);
		}
		get css() {
			return this._css;
		}
		set css(css) {
			this._css = css?.trim();
			if (this._css === undefined || this._css === "") this.remove();
			else {
				this.styleTag.innerHTML = this._css;
				if (!this.styleTag.isConnected) this.add();
			}
		}
	}

	// ---------------------------------------------------------------- TidalApi / misc
	const OPENAPI_BASE = "https://openapi.tidal.com/v2";
	const openApiMiddlewares = [];
	const buildOpenApiUrl = (pathTpl, params) => {
		let p = String(pathTpl ?? "");
		if (params?.path) {
			for (const [k, v] of Object.entries(params.path)) {
				p = p.replaceAll(`{${k}}`, encodeURIComponent(String(v)));
			}
		}
		const base = p.startsWith("http://") || p.startsWith("https://") ? p : `${OPENAPI_BASE}${p.startsWith("/") ? "" : "/"}${p}`;
		const url = new URL(base);
		if (params?.query) {
			for (const [k, v] of Object.entries(params.query)) {
				if (v === undefined || v === null) continue;
				if (Array.isArray(v)) {
					for (const item of v) if (item !== undefined && item !== null) url.searchParams.append(k, String(item));
				} else {
					url.searchParams.set(k, String(v));
				}
			}
		}
		return url.href;
	};
	const openApiRequest = async (method, pathTpl, options = {}) => {
		const owner = L.pluginFromStack() ?? L.running ?? null;
		const url = buildOpenApiUrl(pathTpl, options?.params);
		const headers = new Headers(options?.headers ?? options?.params?.header ?? {});
		if (!headers.has("authorization")) headers.set("Authorization", `Bearer ${ACCOUNT_TOKEN}`);
		if (!headers.has("accept")) headers.set("Accept", "application/vnd.api+json");
		let body = options?.body;
		if (body !== undefined && body !== null && typeof body !== "string" && !(body instanceof Uint8Array) && !(body instanceof ArrayBuffer)) {
			body = JSON.stringify(body);
			if (!headers.has("content-type")) headers.set("Content-Type", "application/vnd.api+json");
		}
		const init = { method, headers, body, signal: options?.signal };
		let req = new Request(url, init);
		for (const mw of openApiMiddlewares) {
			if (typeof mw?.onRequest === "function") {
				const r = await mw.onRequest({ request: req, options });
				if (r instanceof Request) req = r;
			}
		}
		const doFetch = async () => {
			let res = await L.fetchAs(owner, req.url, { method: req.method, headers: req.headers, body, signal: options?.signal });
			if (method === "GET" && (res.status === 429 || res.status >= 500)) {
				await new Promise((r) => setTimeout(r, 500));
				res = await L.fetchAs(owner, req.url, { method: req.method, headers: req.headers, body, signal: options?.signal });
			}
			return res;
		};
		let response;
		try {
			response = await doFetch();
		} catch (err) {
			if (method !== "GET" || options?.signal?.aborted) throw err;
			await new Promise((r) => setTimeout(r, 500));
			response = await L.fetchAs(owner, req.url, { method: req.method, headers: req.headers, body, signal: options?.signal });
		}
		for (const mw of openApiMiddlewares) {
			if (typeof mw?.onResponse === "function") {
				const r = await mw.onResponse({ request: req, response, options });
				if (r instanceof Response) response = r;
			}
		}
		let parsed;
		if (response.status !== 204 && method !== "HEAD") {
			const text = await response.clone().text().catch(() => "");
			if (text) {
				try {
					parsed = JSON.parse(text);
				} catch {
					parsed = text;
				}
			}
		}
		return response.ok ? { data: parsed, response } : { error: parsed, response };
	};
	const openApiClient = {
		GET: (path, opts) => openApiRequest("GET", path, opts),
		POST: (path, opts) => openApiRequest("POST", path, opts),
		PUT: (path, opts) => openApiRequest("PUT", path, opts),
		PATCH: (path, opts) => openApiRequest("PATCH", path, opts),
		DELETE: (path, opts) => openApiRequest("DELETE", path, opts),
		HEAD: (path, opts) => openApiRequest("HEAD", path, opts),
		OPTIONS: (path, opts) => openApiRequest("OPTIONS", path, opts),
		TRACE: (path, opts) => openApiRequest("TRACE", path, opts),
		request: (method, path, opts) => openApiRequest(String(method).toUpperCase(), path, opts),
		use(...mws) {
			for (const mw of mws) if (mw) openApiMiddlewares.push(mw);
		},
		eject(...mws) {
			for (const mw of mws) {
				const i = openApiMiddlewares.indexOf(mw);
				if (i !== -1) openApiMiddlewares.splice(i, 1);
			}
		},
	};
	const tidalApi = {
		trace: libTrace.withSource("TidalApi").trace,
		unavailableTracks: new Set(),
		playbackInfoSemaphore: new L.Semaphore(2),
		maxPlaylistItemsPerRequest: 50,
		openApi: openApiClient,
		track: (id) => hostGet("host.track", { id: String(id) }),
		album: (id) => hostGet("host.album", { id: String(id) }),
		artist: (id) => hostGet("host.artist", { id: String(id) }),
		playlist: (id) => hostGet("host.playlist", { id: String(id) }),
		albumItems: (id) => hostGet("host.album_items", { id: String(id) }),
		// As Luna: a page object with every item, not the bare list.
		playlistItems: async (id) => {
			const items = (await hostGet("host.playlist_items", { id: String(id) })) ?? [];
			return { items, totalNumberOfItems: items.length, offset: 0, limit: -1 };
		},
		createPlaylist: async (name, { description, accessType = "UNLISTED" } = {}) => {
			const { data, response } = await TidalApi.openApi.POST("/playlists", {
				body: { data: { type: "playlists", attributes: { name, description, accessType } } },
			});
			if (!response.ok) TidalApi.trace.err.withContext(response.url).throw(`${response.status} ${response.statusText}`);
			const uuid = data?.data?.id;
			if (uuid === undefined) TidalApi.trace.err.withContext(response.url).throw("No playlist id in the response");
			return uuid;
		},
		playlistItemIds: async (playlistUUID) => {
			const owner = L.pluginFromStack() ?? L.running ?? null;
			const url = `https://desktop.tidal.com/v1/playlists/${playlistUUID}/items?${TidalApi.queryArgs()}&limit=-1&_=${Date.now()}`;
			const res = await L.fetchAs(owner, url, { headers: await TidalApi.getAuthHeaders() });
			if (res.status < 200 || res.status >= 300) TidalApi.trace.err.withContext(url).throw(`${res.status} ${res.statusText}`);
			const body = await res.json();
			return (body?.items ?? []).map(({ item }) => item?.itemUuid).filter((id) => id !== undefined);
		},
		removePlaylistItems: async (playlistUUID, items) => {
			const { response } = await TidalApi.openApi.DELETE("/playlists/{id}/relationships/items", {
				params: { path: { id: String(playlistUUID) } },
				body: { data: items.map(({ id, type, meta }) => ({ id, type, meta: { itemId: meta.itemId } })) },
			});
			if (!response.ok) TidalApi.trace.err.withContext(response.url).throw(`${response.status} ${response.statusText}`);
		},
		addPlaylistItems: async (playlistUUID, items, positionBefore) => {
			const { data, response } = await TidalApi.openApi.POST("/playlists/{id}/relationships/items", {
				params: { path: { id: String(playlistUUID) } },
				body: {
					data: items.map(({ id, type }) => ({ id, type })),
					meta: positionBefore === undefined ? undefined : { onDuplicates: "ADD", positionBefore },
				},
			});
			if (!response.ok) {
				TidalApi.trace.err
					.withContext(response.url)
					.throw(Object.assign(new Error(`${response.status} ${response.statusText}`), { status: response.status }));
			}
			return (data?.data ?? []).flatMap(({ id, type, meta }) => (meta === undefined ? [] : [{ id, type, meta: { itemId: meta.itemId } }]));
		},
		lyrics: async (id) => {
			const tid = String(id);
			const direct = await hostGet("host.lyrics", { id: tid });
			if (direct) return direct;
			try {
				const cc = reduxStore.getState().session?.countryCode ?? "US";
				const { data, response } = await TidalApi.openApi.GET("/tracks/{id}/relationships/lyrics", {
					params: { path: { id: tid }, query: { countryCode: cc, include: ["lyrics"] } },
				});
				if (!response?.ok || !data) return undefined;
				const inc = Array.isArray(data.included) ? data.included.find((x) => x?.type === "lyrics") : undefined;
				const attr = inc?.attributes ?? data.data?.attributes;
				if (!attr || (!attr.text && !attr.lrcText)) return undefined;
				return {
					trackId: Number(tid) || tid,
					lyrics: String(attr.text ?? ""),
					subtitles: String(attr.lrcText ?? ""),
					isRightToLeft: String(attr.direction ?? "").toLowerCase() === "rtl",
					lyricsProvider: attr.provider?.name ?? "TIDAL",
				};
			} catch {
				return undefined;
			}
		},
		playbackInfo: (id, q) => {
			const owner = L.pluginFromStack() ?? L.running ?? null;
			const playingId = reduxStore.getState().playbackControls?.playbackContext?.actualProductId;
			const run = () => hostGet("host.playback_info", { id: String(id), quality: q ?? null, plugin: owner });
			return playingId !== undefined && String(playingId) === String(id) ? TidalApi.playbackInfoSemaphore.withFirst(run) : TidalApi.playbackInfoSemaphore.with(run);
		},
		videoPlaybackInfo: (videoId, videoQuality = "HIGH") => {
			const playingId = reduxStore.getState().playbackControls?.playbackContext?.actualProductId;
			const run = () => hostGet("host.video_playback_info", { id: String(videoId), quality: videoQuality ?? "HIGH" });
			return playingId !== undefined && String(playingId) === String(videoId) ? TidalApi.playbackInfoSemaphore.withFirst(run) : TidalApi.playbackInfoSemaphore.with(run);
		},
		// Every track with the ISRC, in Luna's JSON:API shape. The tracks
		// are also put in the store, so MediaItem.fromId does not ask again.
		async *isrc(isrc) {
			for (const t of (await hostGet("host.isrc_tracks", { isrc })) ?? []) {
				if (t?.id === undefined || t?.id === null) continue;
				L.content.mediaItems[t.id] ??= { item: t, type: "track" };
				yield {
					id: String(t.id),
					type: "tracks",
					attributes: { title: t.title, version: t.version ?? undefined, isrc: t.isrc ?? isrc, explicit: !!t.explicit, popularity: t.popularity, mediaTags: t.mediaMetadata?.tags ?? [] },
				};
			}
		},
		getCredentials: () => getCredentials(),
		// Luna's own statics. Tidalfast never hands plugins the account's
		// token: these headers name the signed-in account, and Tidalfast
		// answers GETs to TIDAL's v1 API that carry them with its own
		// session (read only; see luna_host.rs).
		getAuthHeaders: async () => ({ Authorization: `Bearer ${ACCOUNT_TOKEN}`, "x-tidal-token": ACCOUNT_TOKEN }),
		queryArgs: () => {
			const s = redux.store.getState();
			return `countryCode=${s.session?.countryCode ?? "US"}&deviceType=DESKTOP&locale=${s.settings?.language ?? "en_US"}`;
		},
		// TidaLuna's is memoised: an address asked again gets the first
		// answer until `TidalApi.fetch.clear(url)`. Each plugin remembers
		// its own answers, so none is handed what another's permission got.
		fetch: (...args) => {
			const [url] = args;
			// Whose request it is, before an await leaves only this code on the stack.
			const owner = L.pluginFromStack() ?? L.running ?? null;
			// Stream manifests (playbackinfo, urlpostpaywall, ...) carry ephemeral
			// CDN / DashCache URLs and depend on SaveAudio permit state: coalesce
			// only concurrent in-flight requests for the same URL rather than
			// caching settled manifests permanently across tracks or permit changes.
			if (isTidalStreamUrl(url)) {
				let inflight = streamFetches.get(owner);
				if (!inflight) streamFetches.set(owner, (inflight = new Map()));
				let p = inflight.get(url);
				if (!p) {
					p = (async () => {
						if (owner) {
							await L.permit({ plugin: owner, kind: "save_audio" }).catch((err) => {
								callOp("log", { plugin: owner, level: "warn", msg: `TidalApi.fetch stream access denied (${url}): ${err?.message ?? err}` });
							});
						}
						const res = await L.fetchAs(owner, url, { headers: await TidalApi.getAuthHeaders() });
						if (res.status >= 200 && res.status < 300) return res.json();
						if (res.status === 403 || res.status === 404) return undefined;
						throw new Error(`${res.status} ${res.statusText}`);
					})().finally(() => inflight.delete(url));
					inflight.set(url, p);
				}
				return p;
			}
			let memo = tidalFetches.get(owner);
			if (!memo) {
				memo = memoize(async (u) => {
					const res = await L.fetchAs(owner, u, { headers: await TidalApi.getAuthHeaders() });
					if (res.status >= 200 && res.status < 300) return res.json();
					if (res.status === 403 || res.status === 404) return undefined;
					throw new Error(`${res.status} ${res.statusText}`);
				});
				tidalFetches.set(owner, memo);
			}
			return memo(url);
		},
	};
	// Luna's TidalApi is a class of statics.
	class TidalApi {}
	Object.assign(TidalApi, tidalApi);
	const isTidalStreamUrl = (raw) => {
		let u;
		try {
			u = new URL(raw);
		} catch {
			return false;
		}
		if (u.protocol !== "https:" || !/^(desktop|api|listen)\.tidal\.com$/.test(u.hostname) || !u.pathname.startsWith("/v1/")) return false;
		let decoded = u.pathname;
		try {
			decoded = decodeURIComponent(decoded);
		} catch {}
		return decoded
			.toLowerCase()
			.split(/[/;]/)
			.some((w) => w.includes("playbackinfo") || w.includes("urlpostpaywall") || w.includes("streamurl") || w.includes("offlineurl"));
	};
	const tidalFetches = new Map();
	const streamFetches = new Map();
	L.clearTidalFetches = (name) => {
		if (name) {
			tidalFetches.delete(name);
			streamFetches.delete(name);
		} else {
			tidalFetches.clear();
			streamFetches.clear();
		}
		for (const item of Object.values(instances.mediaItems)) {
			item?.playbackInfo?.clear?.();
		}
	};
	TidalApi.fetch.clear = (...args) => {
		for (const memo of tidalFetches.values()) memo.clear(...args);
	};
	// TidaLuna memoises the query; here it is read each time (the session
	// can arrive after a plugin loads), so there is nothing to forget.
	TidalApi.queryArgs.clear = () => {};
	const ACCOUNT_TOKEN = "tidalfast-account";
	// The TIDAL sign-in, only for a plugin the user allowed to have it
	// (asked at first use): TidaLuna's shape, with the current token.
	const getCredentials = async () => {
		const plugin = L.pluginFromStack() ?? L.running ?? null;
		await L.permit({ plugin, kind: "credentials" });
		const c = await callOpAsync("host.credentials", { plugin });
		if (!c) throw new Error("You are not signed in to TIDAL");
		return c;
	};
	// Luna's `Tidal`: PlayState, and TIDAL's feature flags from the store
	// with the user's overrides applied.
	class Tidal {
		static PlayState = PlayState;
		static get featureFlags() {
			const { flags = {}, userOverrides = {} } = redux.store.getState().featureFlags ?? {};
			const out = {};
			for (const [k, f] of Object.entries(flags)) out[k] = { ...f };
			for (const [k, v] of Object.entries(userOverrides)) out[k] = { ...(out[k] ?? { name: k, type: "BOOLEAN", created: 0 }), value: v };
			return out;
		}
	}
	const ipcRenderer = {
		invoke: (...a) => g.__ipcRenderer.invoke(...a),
		send: (...a) => g.__ipcRenderer.send(...a),
		on: (u, ch, l) => {
			const un = g.__ipcRenderer.on(ch, l);
			u?.add(un);
			return un;
		},
		once: (u, ch, l) => {
			const un = g.__ipcRenderer.once(ch, l);
			u?.add(un);
			return un;
		},
		onOpenUrl: (u, l) => ipcRenderer.on(u, "__Luna.openUrl", l),
	};

	// `parseDasha(text, url)`: Luna's wrapper around the `dasha` parser,
	// for a DASH manifest the plugin already has (Tidalfast's
	// getPlaybackInfo never hands out manifests). The same plain-JSON shape:
	// { duration, tracks: { all, videos, audios, subtitles } }, each track
	// with id, type, codec, bitrate { bps, kbps, mbps, gbps } and segments.
	const DASH_MAX_SEGMENTS = 100_000;
	const parseDasha = async (...args) => {
		let [text, manifestUrl = "", fallbackLanguage] = args;
		text = String(text ?? "");
		if (!text.includes("<MPD")) throw new Error(text.includes("#EXTM3U") ? "HLS manifests are not parsed in Tidalfast's Luna" : "Invalid manifest");
		const root = { tag: "#root", attrs: {}, kids: [] };
		const stack = [root];
		const decode = (s) => s.replace(/&(amp|lt|gt|quot|apos);/g, (_, e) => ({ amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" })[e]);
		const tagRe = /<(\/?)([\w:.-]+)((?:\s+[\w:.-]+\s*=\s*(?:"[^"]*"|'[^']*'))*)\s*(\/?)>|<!--[\s\S]*?-->|<\?[\s\S]*?\?>|<!\[CDATA\[([\s\S]*?)\]\]>|([^<]+)/g;
		for (let m; (m = tagRe.exec(text)); ) {
			const top = stack[stack.length - 1];
			if (m[6] !== undefined || m[5] !== undefined) {
				const t = m[5] ?? decode(m[6]).trim();
				if (t) top.text = (top.text ?? "") + t;
			} else if (m[2]) {
				if (m[1]) {
					if (stack.length > 1) stack.pop();
					continue;
				}
				const el = { tag: m[2].replace(/^.*:/, ""), attrs: {}, kids: [] };
				for (const a of m[3].matchAll(/([\w:.-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) el.attrs[a[1]] = decode(a[2] ?? a[3]);
				top.kids.push(el);
				if (!m[4]) stack.push(el);
			}
		}
		const kid = (el, tag) => el?.kids.find((k) => k.tag === tag);
		const kids = (el, tag) => el?.kids.filter((k) => k.tag === tag) ?? [];
		const mpd = kid(root, "MPD");
		if (!mpd) throw new Error("Invalid manifest");
		const seconds = (s) => {
			const m = /P(?:(\d*)Y)?(?:(\d*)M)?(?:(\d*)D)?(?:T(?:(\d*)H)?(?:(\d*)M)?(?:([\d.]*)S)?)?/.exec(s ?? "");
			if (!m) return 0;
			const [y, mo, d, h, mi, se] = m.slice(1).map((v) => Number(v || 0));
			return y * 31536000 + mo * 2592000 + d * 86400 + h * 3600 + mi * 60 + se;
		};
		const join = (base, rel) => {
			if (!rel) return base;
			try {
				return new URL(rel, base || undefined).toString();
			} catch {
				return rel;
			}
		};
		const bitrate = (bps) => ({ bps, kbps: Math.round(bps / 1000), mbps: Math.round(bps / 1e4) / 100, gbps: Math.round(bps / 1e7) / 100 });
		const audioCodec = (c) => (/^mp4a/.test(c) ? "AAC" : /^flac/i.test(c) ? "FLAC" : /^ec-3/.test(c) ? "DD+" : /^ac-3/.test(c) ? "DD" : /^opus/i.test(c) ? "OPUS" : /^alac/.test(c) ? "ALAC" : /^vorbis/.test(c) ? "VORB" : /^dts/.test(c) ? "DTS" : undefined);
		const videoCodec = (c) => (/^(avc|h264)/.test(c) ? "H.264" : /^(hvc|hev)/.test(c) ? "H.265" : /^vp0?9/.test(c) ? "VP9" : /^vp0?8/.test(c) ? "VP8" : /^av01/.test(c) ? "AV1" : undefined);
		const fill = (tpl, f) =>
			String(tpl).replace(/\$(\w*)(?:%0(\d+)d)?\$/g, (all, k, w) => {
				if (all === "$$") return "$";
				if (f[k] === undefined) return all;
				const v = String(f[k]);
				return k === "RepresentationID" || !w ? v : v.padStart(Number(w), "0");
			});
		const duration = seconds(mpd.attrs.mediaPresentationDuration) || undefined;
		const all = [];
		const mpdBase = join(manifestUrl, kid(mpd, "BaseURL")?.text);
		for (const period of kids(mpd, "Period")) {
			const periodBase = join(mpdBase, kid(period, "BaseURL")?.text);
			const periodDuration = seconds(period.attrs.duration) || duration;
			for (const set of kids(period, "AdaptationSet")) {
				for (const rep of kids(set, "Representation")) {
					const get = (k) => rep.attrs[k] ?? set.attrs[k];
					const base = join(join(periodBase, kid(set, "BaseURL")?.text), kid(rep, "BaseURL")?.text);
					const codecs = get("codecs") ?? "";
					const mime = get("mimeType") ?? "";
					const type = audioCodec(codecs) ? "audio" : videoCodec(codecs) ? "video" : (get("contentType") ?? mime.split("/")[0]) === "text" ? "text" : (get("contentType") ?? mime.split("/")[0]);
					const fields = { RepresentationID: get("id"), Bandwidth: get("bandwidth") };
					const segments = [];
					const tpl = kid(rep, "SegmentTemplate") ?? kid(set, "SegmentTemplate");
					const list = kid(rep, "SegmentList") ?? kid(set, "SegmentList");
					if (tpl) {
						const start = Number(tpl.attrs.startNumber ?? 1);
						const media = join(base, tpl.attrs.media);
						const timeline = kid(tpl, "SegmentTimeline");
						if (timeline) {
							const timescale = Number(tpl.attrs.timescale ?? 1) || 1;
							const totalTicks = periodDuration ? Math.round(periodDuration * timescale) : 0;
							const entries = kids(timeline, "S");
							let t = 0, n = start;
							for (let idx = 0; idx < entries.length; idx++) {
								const s = entries[idx];
								if (s.attrs.t !== undefined) t = Number(s.attrs.t);
								const d = Number(s.attrs.d);
								if (!(d > 0)) continue;
								let repeat = Number(s.attrs.r ?? 0);
								if (repeat < 0) {
									const nextT = entries[idx + 1]?.attrs.t !== undefined ? Number(entries[idx + 1].attrs.t) : totalTicks;
									repeat = nextT > t ? Math.max(0, Math.ceil((nextT - t) / d) - 1) : 0;
								}
								const capped = Math.min(repeat, Math.max(0, DASH_MAX_SEGMENTS - segments.length - 1));
								for (let r = 0; r <= capped; r++, n++, t += d) segments.push({ url: fill(media, { ...fields, Number: n, Time: t }) });
							}
						} else if (tpl.attrs.duration) {
							const count = periodDuration ? Math.ceil(periodDuration / (Number(tpl.attrs.duration) / Number(tpl.attrs.timescale ?? 1))) : 35;
							for (let n = start; n < start + count; n++) segments.push({ url: fill(media, { ...fields, Number: n, Time: n }) });
						}
						if (tpl.attrs.initialization) segments.unshift({ url: fill(join(base, tpl.attrs.initialization), fields), init: true });
					} else if (list) {
						for (const s of kids(list, "SegmentURL")) segments.push({ url: join(base, s.attrs.media) || base, range: s.attrs.mediaRange });
						const init = kid(list, "Initialization");
						if (init) segments.unshift({ url: join(base, init.attrs.sourceURL) || base, range: init.attrs.range, init: true });
					} else if (base) segments.push({ url: base, range: "" });
					const bps = Number(get("bandwidth") ?? 0);
					const track = { id: get("id"), type, segments, bitrate: bitrate(bps), language: get("lang") ?? fallbackLanguage ?? "" };
					if (type === "audio") Object.assign(track, { codec: audioCodec(codecs), channels: Number(kid(rep, "AudioChannelConfiguration")?.attrs.value ?? kid(set, "AudioChannelConfiguration")?.attrs.value) || undefined });
					else if (type === "video") {
						const height = Number(get("height") ?? 0);
						Object.assign(track, { codec: videoCodec(codecs), width: Number(get("width") ?? 0), height, quality: `${height}p`, dynamicRange: "SDR", fps: get("frameRate") });
					} else track.codec = codecs || mime.split("/")[1];
					if (duration && bps) {
						const b = (bps / 8) * duration;
						track.size = { b, kb: b / 1024, mb: b / 1048576, gb: b / 1073741824 };
					}
					all.push(track);
				}
			}
		}
		return JSON.parse(JSON.stringify({ duration, tracks: { all, videos: all.filter((t) => t.type === "video"), audios: all.filter((t) => t.type === "audio"), subtitles: all.filter((t) => t.type === "text") } }));
	};

	// ---------------------------------------------------------------- TidaLuna 1.25.0-beta helpers & classes
	const shortHash = (hash) => (hash === undefined ? "?" : String(hash).slice(0, 12));

	const brainzSema = new L.Semaphore(1);
	const brainzJson = (url) =>
		brainzSema.with(async () => {
			for (let retry = 1; ; retry++) {
				const res = await fetch(url, { headers: { "User-Agent": "Tidalfast-Luna/1.0 (https://github.com/CIoudGuy/tidalfast)" } });
				if (res.status !== 503 || retry > 3) {
					if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
					return res.json();
				}
				await new Promise((r) => setTimeout(r, 500));
			}
		});

	const listenerError = (context, fallback) => (err) => {
		const erroredPlugin = core.LunaPlugin.fromStack(err?.stack);
		if (erroredPlugin === undefined) {
			fallback?.(err);
			return;
		}
		console.error(`[${erroredPlugin.name}] Listener error in ${context}:`, err);
		erroredPlugin.setLoadError(`${context}: ${err?.message ?? String(err)}`);
	};
	L.listenerError = listenerError;

	const dashAudioCodecs = new Map(Object.entries({ mp4a: "AAC", "ac-3": "DD", "ec-3": "DD+", opus: "OPUS", dtsc: "DTS", alac: "ALAC", flac: "FLAC" }));
	const parseDashDuration = (duration = "") => {
		const [, d = 0, h = 0, m = 0, s = 0] = /^P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?)?$/.exec(duration) ?? [];
		return +d * 86400 + +h * 3600 + +m * 60 + +s;
	};
	const fillDashTemplate = (template, values) =>
		template.replace(/\$(\w*)(?:%0(\d+)d)?\$/g, (match, name, width = "0") => {
			if (name === "") return "$";
			if (!Object.hasOwn(values, name)) return match;
			return name === "RepresentationID" ? String(values[name]) : String(values[name]).padStart(+width, "0");
		});
	const parseDashManifest = (text, manifestUrl) => {
		const childrenOf = (el, name) => Array.from(el.children).filter((child) => child.localName === name);
		const childOf = (el, name) => childrenOf(el, name)[0];
		const attrOf = (name, ...els) => els.find((el) => el?.hasAttribute(name))?.getAttribute(name) ?? undefined;
		const baseUrlOf = (els, base) => els.reduce((acc, el) => new URL(childOf(el, "BaseURL")?.textContent?.trim() ?? "", acc).href, base);
		const doc = new DOMParser().parseFromString(String(text ?? ""), "application/xml");
		const mpd = doc.documentElement;
		if (!mpd || mpd.localName !== "MPD" || doc.getElementsByTagName("parsererror").length !== 0) throw new Error("Invalid DASH manifest");
		const period = childOf(mpd, "Period");
		if (period === undefined) throw new Error("DASH manifest has no Period");
		const duration = parseDashDuration(attrOf("duration", period) ?? attrOf("mediaPresentationDuration", mpd));
		const audios = [];
		let segmentCount = 0;
		for (const adaptationSet of childrenOf(period, "AdaptationSet")) {
			for (const rep of childrenOf(adaptationSet, "Representation")) {
				const attr = (name) => attrOf(name, rep, adaptationSet);
				const codecs = attr("codecs") ?? "";
				const codec = codecs
					.split(",")
					.map((c) => dashAudioCodecs.get(c.trim().toLowerCase().split(".")[0]))
					.find((c) => c !== undefined);
				const contentType = attr("contentType") ?? attr("mimeType")?.split("/")[0] ?? (codec && "audio");
				if (contentType !== "audio") continue;
				if (codec === undefined) throw new Error(`Unsupported DASH audio codecs "${codecs}"`);
				const template = childOf(rep, "SegmentTemplate") ?? childOf(adaptationSet, "SegmentTemplate");
				const media = template?.getAttribute("media");
				if (template === undefined || !media) throw new Error("DASH manifest has no SegmentTemplate");
				const base = baseUrlOf([mpd, period, adaptationSet, rep], manifestUrl);
				const bandwidth = Number(attr("bandwidth"));
				const values = { Bandwidth: bandwidth, RepresentationID: attr("id") ?? "" };
				const segments = [];
				const push = (pattern, extra, init) => {
					if (++segmentCount > DASH_MAX_SEGMENTS) throw new Error("DASH manifest has too many segments");
					segments.push({ url: new URL(fillDashTemplate(pattern, { ...values, ...extra }), base).href, ...(init && { init }) });
				};
				const initialization = template.getAttribute("initialization");
				if (initialization !== null) push(initialization, {}, true);
				let number = Number(template.getAttribute("startNumber") ?? 1);
				const timeline = childOf(template, "SegmentTimeline");
				if (timeline !== undefined) {
					const timescale = Number(template.getAttribute("timescale") ?? 1) || 1;
					const totalTicks = duration > 0 ? Math.round(duration * timescale) : 0;
					const entries = childrenOf(timeline, "S");
					let time = 0;
					for (let idx = 0; idx < entries.length; idx++) {
						const s = entries[idx];
						const tAttr = s.getAttribute("t");
						if (tAttr !== null) time = Number(tAttr);
						const d = Number(s.getAttribute("d"));
						const rawRepeat = Number(s.getAttribute("r") ?? 0);
						if (!(d > 0) || Number.isNaN(rawRepeat)) throw new Error("Unsupported DASH SegmentTimeline");
						let repeat = rawRepeat;
						if (repeat < 0) {
							const nextAttr = entries[idx + 1]?.getAttribute("t");
							const endTicks = nextAttr !== null && nextAttr !== undefined ? Number(nextAttr) : totalTicks;
							repeat = endTicks > time ? Math.max(0, Math.ceil((endTicks - time) / d) - 1) : 0;
						}
						if (segmentCount + repeat >= DASH_MAX_SEGMENTS) throw new Error("DASH manifest has too many segments");
						for (let i = 0; i <= repeat; i++, time += d) push(media, { Number: number++, Time: time });
					}
				} else {
					const count = Math.ceil(duration / (Number(template.getAttribute("duration")) / Number(template.getAttribute("timescale") ?? 1)));
					if (!(count > 0)) throw new Error("DASH manifest has no valid segment count");
					if (segmentCount + count > DASH_MAX_SEGMENTS) throw new Error("DASH manifest has too many segments");
					for (const end = number + count; number < end; number++) push(media, { Number: number, Time: number });
				}
				audios.push({ codec, bitrate: { bps: bandwidth }, size: { b: bandwidth * duration }, segments });
			}
		}
		if (audios.length === 0) throw new Error("DASH manifest has no audio track");
		return { duration, tracks: { audios } };
	};

	const getVideoPlaybackInfo = async (videoId, videoQuality) => {
		const playbackInfo = await TidalApi.videoPlaybackInfo(videoId, videoQuality);
		if (playbackInfo === undefined) return undefined;
		if (typeof playbackInfo.manifest === "string" && playbackInfo.manifestMimeType === "application/vnd.tidal.emu") {
			const manifest = JSON.parse(atob(playbackInfo.manifest));
			return { ...playbackInfo, manifest, mimeType: "video/mp4" };
		}
		return { ...playbackInfo, mimeType: playbackInfo.mimeType ?? "video/mp4" };
	};

	// GitUrl (github, gitlab, gitea, gitcafe)
	const RAW_GITHUB = "raw.githubusercontent.com";
	const GIT_REPO = { kind: "repo" };
	const gitDecode = (segments) => {
		try {
			return decodeURIComponent(segments.join("/"));
		} catch {
			return undefined;
		}
	};
	const gitEncodePath = (path) => path.split("/").filter(Boolean).map(encodeURIComponent).join("/");
	const gitHttpUrl = (text) => {
		try {
			const u = new URL(String(text).trim());
			return u.protocol === "https:" || u.protocol === "http:" ? u : undefined;
		} catch {
			return undefined;
		}
	};
	const gitForgeOf = (host, segments) => {
		if (host === "github.com" || host === RAW_GITHUB) return "github";
		if (host === "git.cafe") return "gitcafe";
		if (host === "codeberg.org" || (/^(src|raw)$/.test(segments[2] ?? "") && /^(branch|tag|commit)$/.test(segments[3] ?? ""))) return "gitea";
		if (host === "gitlab.com" || segments.includes("-")) return "gitlab";
		return "gitea";
	};
	const gitLocateRepo = (forge, host, segments) => {
		if (forge === "gitlab") {
			const end = segments.includes("-") ? segments.indexOf("-") : segments.length;
			return { owner: segments.slice(0, end - 1).join("/"), repo: segments[end - 1], route: segments.slice(end + 1) };
		}
		if (forge === "gitcafe" && segments[0] === "api" && segments[1] === "repos") return { owner: segments[2], repo: segments[3], route: ["api", ...segments.slice(4)] };
		if (host === RAW_GITHUB) return { owner: segments[0], repo: segments[1], route: ["raw", ...segments.slice(2)] };
		return { owner: segments[0], repo: segments[1], route: segments.slice(2) };
	};
	const gitFileTarget = (kind, segments) => {
		const refEnd = segments[0] === "refs" && (segments[1] === "heads" || segments[1] === "tags") ? 3 : 1;
		if (segments.length < refEnd) return undefined;
		const ref = gitDecode(segments.slice(refEnd - 1, refEnd));
		const path = gitDecode(segments.slice(refEnd)) || undefined;
		if (ref === undefined || (path === undefined && kind !== "tree")) return undefined;
		return { kind, ref, path };
	};
	const gitReleaseTarget = (tag, asset) => (tag.length === 0 ? GIT_REPO : { kind: "release", tag: gitDecode(tag), asset: asset === undefined ? undefined : gitDecode([asset]) });
	const gitRouteTarget = (forge, [type, ...rest], query) => {
		switch (type) {
			case "src":
			case "raw":
				if (forge === "gitea" && /^(branch|tag|commit)$/.test(rest[0] ?? "")) return gitFileTarget(type === "src" ? "blob" : "raw", rest.slice(1)) ?? GIT_REPO;
				return type === "raw" ? (gitFileTarget("raw", rest) ?? GIT_REPO) : GIT_REPO;
			case "blob":
			case "tree":
				return gitFileTarget(type, rest) ?? GIT_REPO;
			case "commit":
				return rest[0] === undefined ? GIT_REPO : { kind: "commit", sha: rest[0] };
			case "releases":
				if (forge === "gitlab") {
					const downloads = rest.lastIndexOf("downloads");
					return downloads > 0 ? gitReleaseTarget(rest.slice(0, downloads), rest.at(-1)) : gitReleaseTarget(rest);
				}
				if (rest[0] === "tag") return gitReleaseTarget(rest.slice(1));
				if (rest[0] === "download" && rest.length >= 3) return gitReleaseTarget(rest.slice(1, -1), rest.at(-1));
				return GIT_REPO;
			case "api":
				if (forge !== "gitcafe") return GIT_REPO;
				if (rest[0] === "raw") return { kind: "raw", ref: query.get("ref") ?? undefined, path: query.get("path")?.replace(/^\/+/, "") || undefined };
				return rest[0] === "releases" ? { kind: "release" } : GIT_REPO;
			default:
				return GIT_REPO;
		}
	};
	const gitGiteaRef = (ref) => (/^[0-9a-f]{40}$/i.test(ref) ? "commit" : "branch");
	const GIT_ROUTES = {
		github: { pages: "", commits: "commits", compare: "compare", release: "releases/tag", blob: () => "blob", raw: (git, ref, path) => `https://${RAW_GITHUB}/${git.owner}/${git.repo}/${gitEncodePath(ref)}/${gitEncodePath(path)}` },
		gitlab: { pages: "/-", commits: "commits", compare: "compare", release: "releases", blob: () => "blob", raw: (git, ref, path) => `${git.repoUrl}/-/raw/${gitEncodePath(ref)}/${gitEncodePath(path)}` },
		gitea: { pages: "", commits: "commits/branch", compare: "compare", release: "releases/tag", blob: (ref) => `src/${gitGiteaRef(ref)}`, raw: (git, ref, path) => `${git.repoUrl}/raw/${gitGiteaRef(ref)}/${gitEncodePath(ref)}/${gitEncodePath(path)}` },
		gitcafe: { pages: "", commits: "commits", release: "releases/tag", blob: () => "blob", raw: (git, ref, path) => `${git.origin}/api/repos/${git.owner}/${git.repo}/raw?${new URLSearchParams({ ref, path })}` },
	};
	class GitUrl {
		static from = memoize((text) => {
			const url = gitHttpUrl(text);
			if (url === undefined) return undefined;
			const host = url.hostname.toLowerCase();
			const segments = url.pathname.split("/").filter(Boolean);
			const forge = gitForgeOf(host, segments);
			const { owner, repo, route } = gitLocateRepo(forge, host, segments);
			const repoName = repo?.replace(/\.git$/, "");
			if (!owner || !repoName) return undefined;
			const origin = host === RAW_GITHUB ? "https://github.com" : url.origin;
			return new GitUrl({ forge, origin, owner, repo: repoName, ...gitRouteTarget(forge, route, url.searchParams) });
		});
		static fromRepository(repository) {
			const text = typeof repository === "object" && repository !== null ? repository.url : repository;
			if (typeof text !== "string") return undefined;
			const shorthand = text.trim().match(/^(?:github:)?([\w.-]+)\/([\w.-]+)$/);
			if (shorthand !== null) return GitUrl.from(`https://github.com/${shorthand[1]}/${shorthand[2]}`);
			return GitUrl.from(text.trim().replace(/^git\+/, ""));
		}
		constructor(parts) {
			Object.assign(this, parts);
		}
		get host() {
			return new URL(this.origin).host;
		}
		get fileName() {
			return this.path?.split("/").at(-1) ?? this.asset;
		}
		get repoUrl() {
			return `${this.origin}/${this.owner}/${this.repo}`;
		}
		get browseUrl() {
			const file = this._file;
			return file && this.blobUrl(file.ref, file.path);
		}
		get rawUrl() {
			const file = this._file;
			return file && this.rawFileUrl(file.ref, file.path);
		}
		commitUrl(sha) {
			return this._page("commit", encodeURIComponent(sha));
		}
		commitsUrl(ref) {
			return this._page(this._routes.commits, gitEncodePath(ref));
		}
		compareUrl(from, to) {
			const { compare } = this._routes;
			return compare && this._page(compare, `${gitEncodePath(from)}...${gitEncodePath(to)}`);
		}
		releaseUrl(tag) {
			return this._page(this._routes.release, encodeURIComponent(tag));
		}
		blobUrl(ref, path) {
			return this._page(this._routes.blob(ref), gitEncodePath(ref), gitEncodePath(path));
		}
		rawFileUrl(ref, path) {
			return this._routes.raw(this, ref, path);
		}
		get _routes() {
			return GIT_ROUTES[this.forge];
		}
		_page(...route) {
			return [`${this.repoUrl}${this._routes.pages}`, ...route].join("/");
		}
		get _file() {
			if ((this.kind !== "blob" && this.kind !== "raw") || this.ref === undefined || this.path === undefined) return undefined;
			return { ref: this.ref, path: this.path };
		}
	}

	// ImageOverrides: rewrites TIDAL image URLs in DOM elements, inline CSS,
	// MediaSession artwork, AND Tidalfast's native cover painter via DomOverlay.
	const tidalImageUrlRe = /https?:\/\/resources\.tidal\.com\/images\/([0-9a-f]{8}\/[0-9a-f]{4}\/[0-9a-f]{4}\/[0-9a-f]{4}\/[0-9a-f]{12})\/[^\s,"')]+/gi;
	const imgCoverAttrs = ["src", "srcset"];
	const isCoverElement = (elem) => elem instanceof HTMLImageElement || elem instanceof HTMLSourceElement;
	const nativeElSetAttr = Element.prototype.setAttribute;
	const nativeCssSetProp = CSSStyleDeclaration.prototype.setProperty;
	const nativeMediaSessionMeta = g.MediaSession ? Object.getOwnPropertyDescriptor(g.MediaSession.prototype, "metadata") : undefined;
	class ImageOverrides {
		static trace = libTrace.withSource(".ImageOverrides").trace;
		static _overrides = new Set();
		static _replacements = new Map();
		static _originals = new WeakMap();
		static _patchedProps = [];
		static add(unloadsSet, imageIds, url) {
			const ids = (Array.isArray(imageIds) ? imageIds : [imageIds]).filter((id) => typeof id === "string" && id.length > 0);
			const override = { imageIds: ids.map((id) => id.toLowerCase()), url: String(url), owner: L.currentPlugin() ?? null };
			this._overrides.add(override);
			this._update();
			const remove = () => {
				unloadsSet?.delete?.(remove);
				if (!this._overrides.delete(override)) return;
				this._update();
			};
			remove.source = "ImageOverrides";
			unloadsSet?.add?.(remove);
			return remove;
		}
		static replaceUrls(value) {
			const s = String(value);
			if (this._replacements.size === 0 || !s.includes("/images/")) return s;
			return s.replace(tidalImageUrlRe, (url, idPath) => this._replacements.get(idPath.replaceAll("/", "-").toLowerCase()) ?? url);
		}
		static _update() {
			const replacements = new Map();
			for (const { imageIds, url } of this._overrides) for (const id of imageIds) replacements.set(id, url);
			this._replacements = replacements;
			L.setImageOverrides?.(Object.fromEntries(replacements));
			if (replacements.size !== 0) this._patch();
			this._updateRendered();
			this._updateMediaSession();
			if (replacements.size === 0) this._unpatch();
		}
		static _rewrite(owner, name, value) {
			const replaced = this.replaceUrls(value);
			const ownerOriginals = this._originals.get(owner);
			if (replaced !== value) this._originals.set(owner, { ...ownerOriginals, [name]: value });
			else if (ownerOriginals?.[name] !== undefined) delete ownerOriginals[name];
			return replaced;
		}
		static _updateRendered() {
			for (const elem of document.querySelectorAll("img, source")) {
				for (const name of imgCoverAttrs) {
					const current = elem.getAttribute(name);
					if (current === null) continue;
					const replaced = this._rewrite(elem, name, this._originals.get(elem)?.[name] ?? current);
					if (replaced !== current) nativeElSetAttr.call(elem, name, replaced);
				}
			}
			for (const elem of document.querySelectorAll("[style]")) {
				const style = elem.style;
				const names = new Set(Object.keys(this._originals.get(style) ?? {}));
				for (let i = 0; i < style.length; i++) if (style.getPropertyValue(style[i]).includes("url(")) names.add(style[i]);
				for (const name of names) {
					const current = style.getPropertyValue(name);
					const replaced = this._rewrite(style, name, this._originals.get(style)?.[name] ?? current);
					if (replaced !== current) nativeCssSetProp.call(style, name, replaced, style.getPropertyPriority(name));
				}
			}
		}
		static _updateMediaSession() {
			const metadata = g.navigator?.mediaSession?.metadata;
			if (metadata !== null && metadata !== undefined) g.navigator.mediaSession.metadata = metadata;
		}
		static _patch() {
			if (this._patchedProps.length !== 0) return;
			const self = this;
			Element.prototype.setAttribute = function (name, value) {
				if (isCoverElement(this) && imgCoverAttrs.includes(String(name).toLowerCase())) value = self._rewrite(this, String(name).toLowerCase(), String(value));
				return nativeElSetAttr.call(this, name, value);
			};
			CSSStyleDeclaration.prototype.setProperty = function (name, value, priority) {
				if (typeof value === "string" && value.includes("url(")) value = self._rewrite(this, name, value);
				return nativeCssSetProp.call(this, name, value, priority);
			};
			if (nativeMediaSessionMeta?.set && g.MediaSession) {
				Object.defineProperty(g.MediaSession.prototype, "metadata", {
					...nativeMediaSessionMeta,
					set(metadata) {
						if (metadata !== null && metadata !== undefined && Array.isArray(metadata.artwork)) {
							const previous = self._originals.get(metadata);
							const unchanged = previous !== undefined && metadata.artwork.every((img, i) => img.src === previous.replaced[i]?.src);
							const artwork = unchanged ? previous.artwork : metadata.artwork;
							const replaced = artwork.map((img) => ({ ...img, src: self.replaceUrls(img.src) }));
							self._originals.set(metadata, { artwork, replaced });
							metadata.artwork = replaced;
						}
						nativeMediaSessionMeta.set.call(this, metadata);
					},
				});
			}
			for (const proto of [HTMLImageElement.prototype, HTMLSourceElement.prototype]) {
				for (const name of imgCoverAttrs) {
					const descriptor = Object.getOwnPropertyDescriptor(proto, name);
					if (!descriptor?.set) continue;
					this._patchedProps.push([proto, name, descriptor]);
					Object.defineProperty(proto, name, {
						...descriptor,
						set(value) {
							descriptor.set.call(this, self._rewrite(this, name, String(value)));
						},
					});
				}
			}
		}
		static _unpatch() {
			if (this._patchedProps.length === 0) return;
			Element.prototype.setAttribute = nativeElSetAttr;
			CSSStyleDeclaration.prototype.setProperty = nativeCssSetProp;
			if (nativeMediaSessionMeta && g.MediaSession) Object.defineProperty(g.MediaSession.prototype, "metadata", nativeMediaSessionMeta);
			for (const [proto, name, descriptor] of this._patchedProps.splice(0)) Object.defineProperty(proto, name, descriptor);
			this._originals = new WeakMap();
		}
	}

	// Shortcut: global/in-app keyboard shortcuts persisted in `@luna/shortcuts`.
	// Attaches its capturing keydown listener on document ONLY while at least
	// one shortcut is registered, keeping Tidalfast's `keys_first` off when unused.
	const scModifiers = ["Ctrl", "Alt", "Shift", "Meta"];
	const scModifierKeys = new Set(["Control", "Alt", "Shift", "Meta", "OS", "AltGraph"]);
	const scTextRoles = new Set(["textbox", "searchbox", "combobox", "spinbutton"]);
	const scPopupRoles = new Set(["menu", "menubar", "listbox", "dialog", "alertdialog"]);
	const scOpenDialogSelector = 'dialog[open], [aria-modal="true"]';
	const scHasOpenDialog = (root) =>
		[...root.querySelectorAll(scOpenDialogSelector)].some((dialog) => dialog.checkVisibility?.() !== false) ||
		[...root.querySelectorAll("*")].some((el) => el.shadowRoot !== null && el.shadowRoot !== undefined && scHasOpenDialog(el.shadowRoot));
	const scStore = core.ReactiveStore.getStore("@luna/shortcuts");
	let scUserKeys = {};
	let scUserEnabled = {};
	scStore.getReactive("keys", {}).then((v) => (scUserKeys = v)).catch(() => {});
	scStore.getReactive("enabled", {}).then((v) => (scUserEnabled = v)).catch(() => {});
	let scListening = false;
	const scOnKeyDown = (event) => {
		if (event.defaultPrevented || event.repeat) return;
		const keys = Shortcut.fromEvent(event);
		if (keys === undefined) return;
		const matching = [...Shortcut.shortcuts.values()].filter((s) => s.enabled && s.keys.includes(keys));
		if (matching.length === 0 || Shortcut.isTyping(event) || Shortcut.isInPopup(event)) return;
		for (const shortcut of matching) {
			const onError = Shortcut.trace.msg.err.withContext(shortcut.id);
			try {
				const result = shortcut.options.action(event);
				if (result === false) continue;
				if (result instanceof Promise) result.catch(onError);
			} catch (err) {
				onError(err);
			}
			event.preventDefault();
			event.stopPropagation();
			return;
		}
	};
	const scSyncListener = () => {
		const want = Shortcut.shortcuts.size > 0;
		if (want && !scListening) {
			scListening = true;
			document.addEventListener("keydown", scOnKeyDown, { capture: true });
		} else if (!want && scListening) {
			scListening = false;
			document.removeEventListener("keydown", scOnKeyDown, { capture: true });
		}
	};
	class Shortcut {
		static trace = libTrace.withSource(".Shortcut").trace;
		static shortcuts = new Map();
		static version = new Signal(0);
		static _changed() {
			this.version._ = this.version._ + 1;
			try {
				const shortcuts = [...this.shortcuts.values()].map((s) => ({
					id: String(s.id),
					plugin: String(s._plugin ?? ""),
					label: String(s.label),
					keys: s.keys.join(", "),
					enabled: !!s.enabled,
				}));
				callOp("shortcuts.sync", { shortcuts });
			} catch {}
		}
		constructor(options, plugin = "") {
			this.options = options;
			this._plugin = plugin;
			this.defaultKeys = (Array.isArray(options.keys) ? options.keys : [options.keys]).map(Shortcut.normalize);
		}
		get id() {
			return this.options.id;
		}
		get label() {
			return this.options.label ?? this.options.id;
		}
		get keys() {
			return scUserKeys[this.id] ?? this.defaultKeys;
		}
		get isRebound() {
			return scUserKeys[this.id] !== undefined;
		}
		get enabled() {
			return scUserEnabled[this.id] ?? this.options.enabled ?? true;
		}
		setEnabled(enabled) {
			scUserEnabled[this.id] = enabled;
			Shortcut._changed();
			this._warnConflicts();
		}
		setKeys(keys) {
			if (keys === undefined) delete scUserKeys[this.id];
			else scUserKeys[this.id] = keys.map(Shortcut.normalize);
			Shortcut._changed();
			this._warnConflicts();
		}
		get conflicts() {
			if (!this.enabled) return [];
			return [...Shortcut.shortcuts.values()].filter((other) => other !== this && other.enabled && other.keys.some((k) => this.keys.includes(k)));
		}
		_warnConflicts() {
			for (const other of this.conflicts) {
				const keys = other.keys.filter((k) => this.keys.includes(k)).join(", ");
				Shortcut.trace.msg.warn(`Shortcut "${this.label}" uses ${keys}, which is already used by "${other.label}". Change one of them in Luna Settings.`);
			}
		}
		static register(unloadsSet, options) {
			const owner = L.pluginFromStack?.() ?? L.running ?? "";
			const shortcut = new Shortcut(options, owner);
			this.shortcuts.set(options.id, shortcut);
			scSyncListener();
			this._changed();
			shortcut._warnConflicts();
			unloadsSet?.add?.(() => {
				if (this.shortcuts.get(options.id) !== shortcut) return;
				this.shortcuts.delete(options.id);
				scSyncListener();
				this._changed();
			});
			return shortcut;
		}
		static normalize(keys) {
			const parts = String(keys).split("+");
			let key = parts.pop();
			if (key === "" && parts.at(-1) === "") {
				parts.pop();
				key = "+";
			}
			const mods = scModifiers.filter((mod) => parts.some((part) => part.toLowerCase() === mod.toLowerCase()));
			if (key.length === 1) key = key.toUpperCase();
			return [...mods, key].join("+");
		}
		static fromEvent(event) {
			if (scModifierKeys.has(event.key)) return undefined;
			const mods = scModifiers.filter((mod) => event[`${mod.toLowerCase()}Key`]);
			let key = event.key === " " ? "Space" : event.key;
			const latin = /^Key([A-Z])$/.exec(event.code ?? "")?.[1];
			if (latin !== undefined && key.length === 1 && !/[a-z]/i.test(key) && key.toLowerCase() !== key.toUpperCase()) key = latin;
			return this.normalize([...mods, key].join("+"));
		}
		static matches(event, keys) {
			return this.fromEvent(event) === this.normalize(keys);
		}
		static isTyping(event) {
			for (const target of event.composedPath?.() ?? [event.target]) {
				if (!(target instanceof HTMLElement)) continue;
				if (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName)) return true;
				if (scTextRoles.has(target.getAttribute("role") ?? "")) return true;
			}
			return false;
		}
		static isInPopup(event) {
			if (scHasOpenDialog(document)) return true;
			return (event.composedPath?.() ?? [event.target]).some((target) => target instanceof HTMLElement && scPopupRoles.has(target.getAttribute("role") ?? ""));
		}
	}

	// setWindowTitle: updates the title bar element and restores on unload.
	const titleBarSelector = "div[class^='_mainContainer'] > div[class^='_bar'] > div[class^='_title']";
	const setWindowTitle = (unloadsSet, html) => {
		const el = document.querySelector(titleBarSelector);
		const prev = el?.isConnected ? el.innerHTML : undefined;
		if (el?.isConnected) el.innerHTML = String(html);
		const unload = () => {
			unloadsSet?.delete?.(unload);
			if (el?.isConnected && prev !== undefined) el.innerHTML = prev;
		};
		unloadsSet?.add?.(unload);
		return unload;
	};

	// getRouter / matchRoutes: reads React Router fiber when present, otherwise
	// exposes a live DataRouter adapter backed by Tidalfast's redux router slice.
	const defaultRoutes = [
		{ id: "home", path: "/" },
		{ id: "explore", path: "/explore" },
		{ id: "search", path: "/search" },
		{ id: "album", path: "/album/:id" },
		{ id: "artist", path: "/artist/:id" },
		{ id: "playlist", path: "/playlist/:id" },
		{ id: "mix", path: "/mix/:id" },
		{ id: "track", path: "/track/:id" },
		{ id: "video", path: "/video/:id" },
		{ id: "my-collection", path: "/my-collection/*" },
		{ id: "not-found", path: "/not-found" },
	];
	const routerAdapter = {
		routes: defaultRoutes,
		branches: defaultRoutes.map((route) => ({ path: route.path, routesMeta: [{ route }] })),
		get state() {
			const r = reduxStore.getState().router ?? {};
			return {
				location: { pathname: r.currentPath ?? "/", search: r.currentSearch ?? r.search ?? "" },
				navigation: { state: "idle" },
			};
		},
		async navigate(to) {
			const url = new URL(String(to), "https://desktop.tidal.com");
			actions["router/PUSH"]({ pathname: url.pathname, search: url.search });
		},
		async revalidate() {},
		subscribe(listener) {
			let last = `${this.state.location.pathname}${this.state.location.search}`;
			const unsub = reduxStore.subscribe(() => {
				const cur = `${this.state.location.pathname}${this.state.location.search}`;
				if (cur !== last) {
					last = cur;
					listener(this.state);
				}
			});
			return unsub;
		},
	};
	const getRouter = () => {
		for (const element of document.querySelectorAll("body > *, body > * > *")) {
			const containerKey = Object.keys(element).find((key) => key.startsWith("__reactContainer$"));
			if (containerKey === undefined) continue;
			const stack = [element[containerKey]];
			for (let visited = 0; stack.length !== 0 && visited < 10000; visited++) {
				const fiber = stack.pop();
				const candidate = fiber?.memoizedProps?.router;
				if (typeof candidate?.navigate === "function" && typeof candidate.revalidate === "function" && Array.isArray(candidate.branches)) return candidate;
				if (fiber?.sibling) stack.push(fiber.sibling);
				if (fiber?.child) stack.push(fiber.child);
			}
		}
		return routerAdapter;
	};
	const matchRoutePattern = (patternPath, pathname) => {
		const pSegs = String(patternPath).replace(/^\/+|\/+$/g, "").split("/").filter(Boolean);
		const uSegs = String(pathname).replace(/^\/+|\/+$/g, "").split("/").filter(Boolean);
		const params = {};
		for (let i = 0; i < pSegs.length; i++) {
			const seg = pSegs[i];
			if (seg === "*") {
				params["*"] = uSegs.slice(i).join("/");
				return { params };
			}
			if (i >= uSegs.length) return null;
			if (seg.startsWith(":")) params[seg.slice(1)] = decodeURIComponent(uSegs[i]);
			else if (seg.toLowerCase() !== uSegs[i].toLowerCase()) return null;
		}
		return pSegs.length === uSegs.length ? { params } : null;
	};
	const matchRoutes = (router, pathname) => {
		if (!router || !Array.isArray(router.branches)) return undefined;
		const isMatchPath = (_, value) => typeof value === "function" && /\{path:\w+,caseSensitive:/.test(String(value));
		const matchPath = core.findModuleProperty?.(isMatchPath)?.value;
		for (const branch of router.branches) {
			const match = matchPath ? matchPath({ path: branch.path, caseSensitive: false, end: true }, pathname) : matchRoutePattern(branch.path, pathname);
			if (match !== null) return { path: branch.path, routes: branch.routesMeta.map((meta) => meta.route), params: match.params };
		}
		return undefined;
	};

	// AudioCache & OfflineCache (delegate to @luna/lib.native)
	const nativeLib = () => core.modules["@luna/lib.native"];
	class AudioCache {
		static _storage = core.ReactiveStore.getPluginStorage("@luna/lib.AudioCache", { limitBytes: 0 });
		static async url(trackId) {
			const info = await lib.getPlaybackInfo(trackId, reduxStore.getState().settings?.quality?.streaming).catch(() => undefined);
			if (info?.manifestMimeType === "application/vnd.tidal.bts") {
				if (typeof info.manifest === "string") {
					try {
						return JSON.parse(L.utf8dec(L.b64dec(info.manifest)))?.urls?.[0];
					} catch {
						return undefined;
					}
				}
				return info.manifest?.urls?.[0];
			}
			return undefined;
		}
		static async status(trackId) {
			const url = await this.url(trackId);
			if (url === undefined) return undefined;
			const s = await nativeLib().audioCacheStatus(url);
			return s && (s.complete || (s.held ?? 0) > 0) ? s : undefined;
		}
		static async prefetch(trackId) {
			const url = await this.url(trackId);
			if (url !== undefined) await nativeLib().audioCacheHover(url);
		}
		static stats() {
			return nativeLib().audioCacheStats();
		}
		static async setLimit(bytes) {
			(await this._storage).limitBytes = bytes;
			return nativeLib().audioCacheSetLimit(bytes || undefined);
		}
		static openFolder() {
			return nativeLib().audioCacheOpenFolder();
		}
	}
	class OfflineCache {
		static _storage = core.ReactiveStore.getPluginStorage("@luna/lib.OfflineCache", { limitBytes: 0 });
		static stats() {
			return nativeLib().offlineCacheStats();
		}
		static async setLimit(bytes) {
			(await this._storage).limitBytes = bytes;
			return nativeLib().offlineCacheSetLimit(bytes || undefined);
		}
		static openFolder() {
			return nativeLib().offlineCacheOpenFolder();
		}
	}

	L.sweepImageOverrides = (plugin) => {
		if (!plugin || ImageOverrides._overrides.size === 0) return;
		let removed = false;
		for (const o of [...ImageOverrides._overrides]) {
			if (o.owner === plugin) {
				ImageOverrides._overrides.delete(o);
				removed = true;
			}
		}
		if (removed) ImageOverrides._update();
	};
	const lib = {
		unloads,
		parseDasha,
		parseDashManifest,
		libTrace,
		errSignal,
		redux,
		ipcRenderer,
		Album,
		Artist,
		AudioCache,
		ContentBase,
		ContextMenu,
		GitUrl,
		ImageOverrides,
		MediaItem,
		MediaItems,
		OfflineCache,
		Playlist,
		PlayState,
		Quality,
		Shortcut,
		StyleTag,
		Tidal,
		TidalApi,
		brainzJson,
		getRouter,
		getVideoPlaybackInfo,
		listenerError,
		matchRoutes,
		observe,
		observePromise,
		safeTimeout,
		safeInterval,
		parseDate,
		getCredentials,
		getPlaybackInfo: async (id, q) => hostGet("host.playback_info", { id: String(id), quality: q ?? null }),
		setWindowTitle,
		shortHash,
		trackTableProps,
		trackTableRows,
		// Luna saves a text through the browser's download; here the user
		// picks the file in a save dialog (cancelling saves nothing).
		downloadObject: (content, filename, type) => {
			const name = String(filename ?? "download").replace(/[\/]/g, "_");
			const ext = name.includes(".") ? name.split(".").pop() : "";
			L.fileDialog("save", { title: name, defaultPath: name, filters: ext ? [{ name: `${ext.toUpperCase()} file`, extensions: [ext] }] : [], __content: typeof content === "string" ? content : String(content ?? "") }).catch(L.reportError);
		},
	};
	lib.default = lib;
	core.modules["@luna/lib"] = L.guardModule("@luna/lib", lib);
	L.lib = lib;
	if (L.stat) {
		const host = g.__luna_host;
		g.__luna_host = (kind, json) => {
			const t0 = Date.now();
			try {
				return host(kind, json);
			} finally {
				let what = kind;
				if (kind === "event") {
					try {
						const ev = JSON.parse(json);
						what = `event ${ev.type ?? ev.kind ?? Object.keys(ev)[0]}`;
					} catch {}
				}
				L.stat(`host ${what}`, t0);
			}
		};
	}
})();
