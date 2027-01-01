// TIDAL's own custom properties (`tidal_tokens.json`): what its page gives
// them, for the rules and scripts of plugins that name them. Its sizes, radii
// and the rest are one value each; its market colours have one for dark and
// one for light. A plugin window's page is not TIDAL's and has none.
(() => {
	"use strict";
	const L = globalThis.__lunaInternal;
	const colors = new Map(Object.entries(L.tidalTokens?.colors ?? {}));
	const other = new Map(Object.entries(L.tidalTokens?.other ?? {}));
	delete L.tidalTokens;
	// Each market colour's two values also have a name of their own.
	const FIXED = /^(--market-core-(?!constant-).+)-(dark|light)-mode-color$/;
	const color = (name, light = L.dom.colorScheme === "light") => {
		const fixed = FIXED.exec(name);
		const value = colors.get(fixed ? `${fixed[1]}-color` : name);
		return Array.isArray(value) ? value[(fixed ? fixed[2] === "light" : light) ? 1 : 0] : value;
	};
	const T = (L.tokens = {
		// While a theme or the light look is on, the window's own colours for
		// TIDAL's (`plugin_dom::palette_tokens`).
		shown: null,
		show(tokens) {
			T.shown = tokens ? new Map(Object.entries(tokens)) : null;
			L.dom.tokensChanged?.();
		},
		isColor: (name) => color(name) !== undefined,
	});
	// An element's custom properties: its own and those it inherits. TIDAL's
	// lie under them and are not copied with them. A colour is not answered:
	// the window draws `var(--wave-color-...)` in its own colour for it.
	T.Vars = class extends Map {
		get(name) {
			return super.get(name) ?? other.get(name);
		}
	};
	// The same for what a script reads, which is told the colours too.
	T.ReadVars = class extends Map {
		get(name) {
			return super.get(name) ?? T.shown?.get(name) ?? other.get(name) ?? color(name);
		}
	};
})();
