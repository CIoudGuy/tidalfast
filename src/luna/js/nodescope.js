// What a plugin's native code finds around it. TIDAL runs that code in Node,
// with Node's globals; here it shares the page's runtime. A library that
// finds `window` or `document` takes itself to be in a browser: an SDK then
// refuses the key it was given, another sends with XMLHttpRequest. So native
// code is compiled in a scope where the page's names hold nothing, the timers
// are Node's (`setInterval(...).unref()`) and `navigator` is Node's own. The
// last of the shims: it reads which names the page has before any plugin adds
// one.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const N = L.nodeLib;

	// Node 24's globals.
	const NODE = new Set(
		`
			AbortController AbortSignal AggregateError Array ArrayBuffer AsyncDisposableStack Atomics BigInt BigInt64Array BigUint64Array Blob Boolean
			BroadcastChannel Buffer ByteLengthQueuingStrategy CloseEvent CompressionStream CountQueuingStrategy Crypto CryptoKey CustomEvent DOMException DataView
			Date DecompressionStream DisposableStack Error EvalError Event EventTarget File FinalizationRegistry Float16Array Float32Array Float64Array FormData
			Function Headers Infinity Int16Array Int32Array Int8Array Intl Iterator JSON Map Math MessageChannel MessageEvent MessagePort NaN Navigator Number
			Object Performance PerformanceEntry PerformanceMark PerformanceMeasure PerformanceObserver PerformanceObserverEntryList PerformanceResourceTiming
			Promise Proxy RangeError ReadableByteStreamController ReadableStream ReadableStreamBYOBReader ReadableStreamBYOBRequest
			ReadableStreamDefaultController ReadableStreamDefaultReader ReferenceError Reflect RegExp Request Response Set SharedArrayBuffer String SubtleCrypto
			SuppressedError Symbol SyntaxError Temporal TextDecoder TextDecoderStream TextEncoder TextEncoderStream TransformStream
			TransformStreamDefaultController TypeError URIError URL URLPattern URLSearchParams Uint16Array Uint32Array Uint8Array Uint8ClampedArray WeakMap
			WeakRef WeakSet WebAssembly WebSocket WritableStream WritableStreamDefaultController WritableStreamDefaultWriter atob btoa clearImmediate
			clearInterval clearTimeout console crypto decodeURI decodeURIComponent encodeURI encodeURIComponent escape eval fetch global globalThis isFinite isNaN
			navigator parseFloat parseInt performance process queueMicrotask setImmediate setInterval setTimeout structuredClone undefined unescape
		`
			.trim()
			.split(/\s+/),
	);
	// `_...` are the runtime's own.
	const page = Object.getOwnPropertyNames(g).filter((n) => !NODE.has(n) && /^[A-Za-z$][\w$]*$/.test(n));

	const nav = g.navigator ?? {};
	const own = {
		navigator: {
			hardwareConcurrency: nav.hardwareConcurrency ?? 1,
			language: nav.language ?? "en-US",
			languages: nav.languages ?? ["en-US"],
			platform: nav.platform ?? "",
			userAgent: `Node.js/${L.node.core.process.versions.node.split(".")[0]}`,
		},
	};
	for (const k of ["setTimeout", "setInterval", "setImmediate", "clearTimeout", "clearInterval", "clearImmediate"]) own[k] = N.timers[k];
	const names = [...Object.keys(own), ...page].join(",");
	const values = Object.values(own);

	// The function whose source is `fn`, compiled in that scope as `file`.
	// Its first line stays the file's first line.
	N.inScope = (fn, file) => L.evalAs(`(function(${names}){return ${fn}})`, file)(...values);

	// A forked process has no page beside it: the names go.
	N.leavePage = () => {
		for (const n of page) delete g[n];
		Object.assign(g, own);
	};
})();
