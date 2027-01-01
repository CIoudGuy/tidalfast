// What pages expect of `window` and `navigator` beside the DOM. What
// Tidalfast cannot do is absent, or fails as in a browser on a machine
// without the device.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { DOMException, Event, EventTarget } = g;
	const { handlers, runAs } = L;
	const show = (C) => {
		Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
		Object.defineProperty(g, C.name, { value: C, writable: true, configurable: true });
	};
	const define = (obj, props) => {
		for (const [k, value] of Object.entries(props)) if (!(k in obj)) Object.defineProperty(obj, k, { value, writable: true, enumerable: true, configurable: true });
	};

	// ---------------------------------------------------------------- navigator
	if (g.navigator !== undefined) {
		// No microphone, camera or screen for a plugin: as on a machine that
		// has none.
		const none = async (what) => {
			throw new DOMException(what, "NotFoundError");
		};
		class MediaDevices extends EventTarget {
			async enumerateDevices() {
				return [];
			}
			getSupportedConstraints() {
				return {};
			}
			getUserMedia() {
				return none("Requested device not found");
			}
			async getDisplayMedia() {
				throw new DOMException("Permission denied", "NotAllowedError");
			}
		}
		handlers(MediaDevices, ["ondevicechange"]);
		show(MediaDevices);
		define(g.navigator, { mediaDevices: new MediaDevices(), product: "Gecko" });
	}

	// ---------------------------------------------------------------- speech
	// There are no voices, so anything said fails at once.
	class SpeechSynthesisUtterance extends EventTarget {
		constructor(text = "") {
			super();
			Object.assign(this, { text: String(text), lang: "", voice: null, volume: 1, rate: 1, pitch: 1 });
		}
	}
	handlers(SpeechSynthesisUtterance, ["onstart", "onend", "onerror", "onpause", "onresume", "onmark", "onboundary"]);
	class SpeechSynthesis extends EventTarget {
		pending = false;
		speaking = false;
		paused = false;
		getVoices() {
			return [];
		}
		speak(utterance) {
			const owner = L.currentPlugin();
			L.internalTimeout(() => runAs(owner, () => utterance.dispatchEvent(Object.assign(new Event("error"), { error: "synthesis-unavailable", utterance, charIndex: 0, elapsedTime: 0, name: "" }))), 0);
		}
		cancel() {}
		pause() {}
		resume() {}
	}
	handlers(SpeechSynthesis, ["onvoiceschanged"]);
	for (const C of [SpeechSynthesisUtterance, SpeechSynthesis]) show(C);
	define(g, { speechSynthesis: new SpeechSynthesis() });

	// ---------------------------------------------------------------- window
	class BarProp {
		visible = true;
	}
	define(g, {
		name: "",
		status: "",
		closed: false,
		opener: null,
		isSecureContext: true,
		crossOriginIsolated: false,
		screenX: 0,
		screenY: 0,
		screenLeft: 0,
		screenTop: 0,
		length: 0,
		locationbar: new BarProp(),
		menubar: new BarProp(),
		personalbar: new BarProp(),
		scrollbars: new BarProp(),
		statusbar: new BarProp(),
		toolbar: new BarProp(),
	});
	if (!("origin" in g)) Object.defineProperty(g, "origin", { get: () => g.location?.origin ?? "null", configurable: true, enumerable: true });
	// The app's window is not a plugin's to move, close or print; pages may
	// call these and see nothing happen.
	for (const name of ["blur", "close", "focus", "moveBy", "moveTo", "print", "resizeBy", "resizeTo", "stop"]) if (typeof g[name] !== "function") define(g, { [name]: { [name]() {} }[name] });
	if (typeof g.postMessage !== "function") {
		define(g, {
			postMessage(message, target = undefined, transfer = undefined) {
				const options = target !== null && typeof target === "object" ? target : { targetOrigin: target, transfer };
				const data = g.structuredClone(message, options.transfer !== undefined ? { transfer: options.transfer } : undefined);
				const to = options.targetOrigin ?? "/";
				const { origin } = g;
				if (to !== "*" && to !== "/") {
					let wanted;
					try {
						wanted = new g.URL(to).origin;
					} catch {
						throw new DOMException(`Failed to execute 'postMessage' on 'Window': Invalid target origin '${to}' in a call to 'postMessage'.`, "SyntaxError");
					}
					if (wanted !== origin) return;
				}
				const ports = Array.from(options.transfer ?? []).filter((t) => t instanceof g.MessagePort);
				L.internalTimeout(() => g.dispatchEvent(new g.MessageEvent("message", { data, origin, source: g, ports })), 0);
			},
		});
	}

	// ---------------------------------------------------------------- interfaces
	// The classes of what stands in the page once, for `instanceof` and for
	// `Object.prototype.toString`, which names each interface.
	const illegal = () => {
		throw new TypeError("Illegal constructor");
	};
	// The page's window: the global object itself.
	class Window extends EventTarget {
		constructor() {
			illegal();
		}
	}
	show(Window);
	Object.setPrototypeOf(g, Window.prototype);
	// The engine's own says "global".
	delete g[Symbol.toStringTag];
	if (!("frameElement" in g)) Object.defineProperty(g, "frameElement", { value: null, writable: true, configurable: true });
	const nav = g.navigator;
	for (const [name, obj] of Object.entries({ Navigator: nav, Location: g.location, History: g.history, Screen: g.screen, Clipboard: nav?.clipboard, Selection: g.getSelection?.(), CustomElementRegistry: g.customElements, FontFaceSet: g.document?.fonts, VisualViewport: g.visualViewport })) {
		if (!obj || typeof g[name] === "function" || Object.getPrototypeOf(obj) !== Object.prototype) continue;
		const C = { [name]: class { constructor() { illegal(); } } }[name];
		Object.setPrototypeOf(obj, C.prototype);
		show(C);
	}
	for (const name of Object.getOwnPropertyNames(g)) {
		const proto = L.engineGlobals.has(name) || !/^[A-Z]/.test(name) || typeof g[name] !== "function" ? null : g[name].prototype;
		if (proto && !Object.hasOwn(proto, Symbol.toStringTag)) Object.defineProperty(proto, Symbol.toStringTag, { value: name, configurable: true });
	}
})();
