// @luna/ui: the settings components plugins build their Settings from. Each
// is a marker the settings renderer (react.js) turns into a native node.
"use strict";
(() => {
	const L = globalThis.__lunaInternal;
	const { React } = L.react;
	const mark = (name, kind) => {
		const C = (props) => React.createElement(C, props);
		Object.defineProperty(C, "name", { value: name });
		C.__luna = kind;
		C.displayName = name;
		return C;
	};
	// As TidaLuna's: React.memo components (LunaSelectItem a forwardRef);
	// the renderer unwraps them to the marker inside.
	const memoMark = (name, kind) => React.memo(mark(name, kind));
	// A marker that also supplies default props (a label for icon buttons).
	const markWith = (name, kind, defaults) => {
		const C = mark(name, kind);
		C.defaultProps = defaults;
		return C;
	};
	// TidaLuna's MUI theme (`lunaMuiTheme`, the result of MUI's `createTheme`
	// with Luna's palette, typography and component overrides), built here
	// with MUI's defaults, so a plugin that bundles MUI and hands the theme to
	// its own `ThemeProvider` finds every field it reads (palette, typography,
	// spacing, breakpoints, transitions, shadows, z-index, mixins).
	const buildLunaTheme = (light = false, custom = null) => {
		const grey = { 50: "#fafafa", 100: "#f5f5f5", 200: "#eeeeee", 300: "#e0e0e0", 400: "#bdbdbd", 500: "#9e9e9e", 600: "#757575", 700: "#616161", 800: "#424242", 900: "#212121", A100: "#f5f5f5", A200: "#eeeeee", A400: "#bdbdbd", A700: "#616161" };
		const safeHex = (v, fb) => (typeof v === "string" && /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i.test(v.trim()) ? v.trim() : fb);
		const rgb = (h) => (h.length === 4 ? [1, 2, 3].map((i) => parseInt(h[i] + h[i], 16)) : [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)));
		const hex = (c) => `#${c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;
		const darken = (h, k) => hex(rgb(h).map((v) => v * (1 - k)));
		const lighten = (h, k) => hex(rgb(h).map((v) => v + (255 - v) * k));
		const luminance = (h) => {
			const [r, g, b] = rgb(h).map((v) => {
				v /= 255;
				return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
			});
			return 0.2126 * r + 0.7152 * g + 0.0722 * b;
		};
		const contrast = (a, b) => {
			const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
			return (x + 0.05) / (y + 0.05);
		};
		const textPrimary = safeHex(custom?.text, light ? "#212121" : grey.A200);
		const textSecondary = safeHex(custom?.secondary, light ? "#616161" : "#a7a7a9");
		const text = light
			? { primary: custom?.text ? textPrimary : "rgba(0, 0, 0, 0.87)", secondary: custom?.secondary ? textSecondary : "rgba(0, 0, 0, 0.6)", disabled: "rgba(0, 0, 0, 0.38)" }
			: { primary: textPrimary, secondary: textSecondary, disabled: "rgba(255, 255, 255, 0.5)" };
		const getContrastText = (bg) => (contrast(bg, "#ffffff") >= 3 ? "#fff" : "rgba(0, 0, 0, 0.87)");
		const augmentColor = ({ color: c, mainShade = 500, lightShade = 300, darkShade = 700 }) => {
			const b = { ...c };
			if (!b.main && b[mainShade]) b.main = b[mainShade];
			b.light ??= b[lightShade] ?? lighten(b.main, 0.2);
			b.dark ??= b[darkShade] ?? darken(b.main, 0.3);
			b.contrastText ??= getContrastText(b.main);
			return b;
		};
		const color = (c) => augmentColor({ color: typeof c === "string" ? { main: c } : c });
		const accentMain = safeHex(custom?.accent, light ? "#00786e" : "#31d8ff");
		const bgPaper = safeHex(custom?.panel, light ? "#ffffff" : "#121212");
		const bgDefault = safeHex(custom?.window, light ? "#fafafa" : "#121212");
		const paperBg = safeHex(custom?.panel, light ? "#ffffff" : grey[900]);
		const palette = {
			mode: light ? "light" : "dark",
			common: { black: "#000", white: "#fff" },
			primary: color(safeHex(custom?.text, light ? grey[900] : grey.A200)),
			secondary: color(accentMain),
			error: color({ main: "#d32f2f", light: "#ef5350", dark: "#c62828" }),
			warning: color({ main: "#ed6c02", light: "#ff9800", dark: "#e65100" }),
			info: color({ main: "#0288d1", light: "#03a9f4", dark: "#01579b" }),
			success: color({ main: "#2e7d32", light: "#4caf50", dark: "#1b5e20" }),
			grey,
			contrastThreshold: 3,
			tonalOffset: 0.2,
			text,
			divider: light ? "rgba(0, 0, 0, 0.12)" : "rgba(255, 255, 255, 0.12)",
			background: { paper: bgPaper, default: bgDefault },
			action: light
				? { active: "rgba(0, 0, 0, 0.54)", hover: "rgba(0, 0, 0, 0.04)", hoverOpacity: 0.04, selected: "rgba(0, 0, 0, 0.08)", selectedOpacity: 0.08, disabled: "rgba(0, 0, 0, 0.26)", disabledBackground: "rgba(0, 0, 0, 0.12)", disabledOpacity: 0.38, focus: "rgba(0, 0, 0, 0.12)", focusOpacity: 0.12, activatedOpacity: 0.12 }
				: { active: "#fff", hover: "rgba(255, 255, 255, 0.08)", hoverOpacity: 0.08, selected: "rgba(255, 255, 255, 0.16)", selectedOpacity: 0.16, disabled: "rgba(255, 255, 255, 0.3)", disabledBackground: "rgba(255, 255, 255, 0.12)", disabledOpacity: 0.38, focus: "rgba(255, 255, 255, 0.12)", focusOpacity: 0.12, activatedOpacity: 0.24 },
			getContrastText,
			augmentColor,
		};
		const family = '"Roboto", "Helvetica", "Arial", sans-serif';
		const face = (fontWeight, size, lineHeight, letterSpacing, extra) => ({ fontFamily: family, fontWeight, fontSize: `${size}rem`, lineHeight, letterSpacing, ...extra });
		const h6 = face(500, 1.25, 1.6, "0.0075em");
		const typography = {
			htmlFontSize: 16,
			pxToRem: (px) => `${px / 16}rem`,
			fontFamily: family,
			fontSize: 14,
			fontWeightLight: 300,
			fontWeightRegular: 400,
			fontWeightMedium: 500,
			fontWeightBold: 700,
			h1: face(300, 6, 1.167, "-0.01562em"),
			h2: face(300, 3.75, 1.2, "-0.00833em"),
			h3: face(400, 3, 1.167, "0em"),
			h4: face(400, 2.125, 1.235, "0.00735em"),
			h5: face(400, 1.5, 1.334, "0em"),
			h6,
			subtitle1: face(400, 1, 1.75, "0.00938em"),
			subtitle2: { ...face(500, 0.875, 1.57, "0.00714em"), color: grey.A400 },
			body1: face(400, 1, 1.5, "0.00938em"),
			body2: face(400, 0.875, 1.43, "0.01071em"),
			button: face(500, 0.875, 1.75, "0.02857em", { textTransform: "uppercase" }),
			caption: face(400, 0.75, 1.66, "0.03333em"),
			overline: face(400, 0.75, 2.66, "0.08333em", { textTransform: "uppercase" }),
			inherit: { fontFamily: "inherit", fontWeight: "inherit", fontSize: "inherit", lineHeight: "inherit", letterSpacing: "inherit" },
			h7: { ...h6, fontSize: "1.2rem" },
			h8: { ...h6, fontSize: "1.075rem" },
			h9: { ...h6, fontSize: "1.05rem" },
		};
		const spacing = (...args) => (args.length === 0 ? "8px" : args.map((n) => (typeof n === "number" ? `${8 * n}px` : n)).join(" "));
		spacing.mui = true;
		const values = { xs: 0, sm: 600, md: 900, lg: 1200, xl: 1536 };
		const val = (k) => (typeof k === "number" ? k : values[k]);
		const keys = Object.keys(values);
		const breakpoints = {
			keys,
			values,
			unit: "px",
			step: 5,
			up: (k) => `@media (min-width:${val(k)}px)`,
			down: (k) => `@media (max-width:${val(k) - 0.05}px)`,
			between: (a, b) => `@media (min-width:${val(a)}px) and (max-width:${val(b) - 0.05}px)`,
			only: (k) => {
				const i = keys.indexOf(k);
				return i === keys.length - 1 ? `@media (min-width:${val(k)}px)` : `@media (min-width:${val(k)}px) and (max-width:${val(keys[i + 1]) - 0.05}px)`;
			},
			not: (k) => {
				const i = keys.indexOf(k);
				return i === 0 ? `@media (min-width:${val(keys[1])}px)` : `@media (max-width:${val(k) - 0.05}px), (min-width:${val(keys[i + 1] ?? k)}px)`;
			},
		};
		breakpoints.internal_mediaKeys = keys.map((k) => breakpoints.up(k));
		// MUI's container queries: `theme.containerQueries(name).up("sm")`,
		// or unnamed through its own up/down/between/only/not.
		const containerQueriesOf = (name) => {
			const toContainer = (q) => q.replace(/^@media ?/, name ? `@container ${name} ` : "@container ");
			return Object.fromEntries(["up", "down", "between", "only", "not"].map((m) => [m, (...a) => toContainer(breakpoints[m](...a))]));
		};
		const containerQueries = Object.assign((name) => containerQueriesOf(name), containerQueriesOf(""));
		// MUI's colour manipulators (`theme.alpha`, `lighten`, `darken`).
		const decompose = (c) => {
			c = String(c).trim();
			if (c[0] === "#") {
				const h = c.slice(1);
				const parts = h.length <= 4 ? [...h].map((x) => x + x) : h.match(/.{2}/g);
				const v = parts.map((x, i) => (i < 3 ? parseInt(x, 16) : Math.round((parseInt(x, 16) / 255) * 1000) / 1000));
				return { type: v.length === 4 ? "rgba" : "rgb", values: v };
			}
			const m = c.match(/^(rgba?|hsla?|color)\((.*)\)$/);
			if (!m) throw new Error(`MUI: Unsupported \`${c}\` color.`);
			return { type: m[1], values: m[2].split(/[\s,/]+/).filter(Boolean).map((x) => parseFloat(x)) };
		};
		const recompose = ({ type, values }) => {
			let v = values;
			if (type.startsWith("rgb")) v = v.map((n, i) => (i < 3 ? parseInt(n, 10) : n));
			else if (type.startsWith("hsl")) v = v.map((n, i) => (i === 1 || i === 2 ? `${n}%` : n));
			return `${type}(${v.join(", ")})`;
		};
		const clamp01 = (n) => Math.min(Math.max(Number(n), 0), 1);
		const muiAlpha = (color, value) => {
			const c = decompose(color);
			if (c.type === "rgb" || c.type === "hsl") c.type += "a";
			c.values[3] = clamp01(value);
			return recompose(c);
		};
		const muiDarken = (color, k) => {
			const c = decompose(color);
			k = clamp01(k);
			if (c.type.startsWith("hsl")) c.values[2] *= 1 - k;
			else for (let i = 0; i < 3; i++) c.values[i] *= 1 - k;
			return recompose(c);
		};
		const muiLighten = (color, k) => {
			const c = decompose(color);
			k = clamp01(k);
			if (c.type.startsWith("hsl")) c.values[2] += (100 - c.values[2]) * k;
			else for (let i = 0; i < 3; i++) c.values[i] += (255 - c.values[i]) * k;
			return recompose(c);
		};
		// MUI's `toRuntimeSource`: the theme as module source, without its
		// functions and its unstable_/internal_ fields.
		const toRuntimeSource = function () {
			const plain = (o) => {
				if (Array.isArray(o)) return o.filter((x) => typeof x !== "function").map(plain);
				if (o === null || typeof o !== "object") return o;
				const out = {};
				for (const [k, v] of Object.entries(o)) if (typeof v !== "function" && v !== undefined && !k.startsWith("unstable_") && !k.startsWith("internal_")) out[k] = plain(v);
				return out;
			};
			return `import { unstable_createBreakpoints as createBreakpoints, createTransitions } from '@mui/material/styles';

const theme = ${JSON.stringify(plain(this ?? theme), null, 2)};

theme.breakpoints = createBreakpoints(theme.breakpoints || {});
theme.transitions = createTransitions(theme.transitions || {});

export default theme;`;
		};
		const shadow = (a, b, c) => `0px ${a}px ${b}px ${c < 0 ? c : 0}px rgba(0,0,0,0.2),0px ${a}px ${a * 2}px 0px rgba(0,0,0,0.14),0px 1px ${a + 2}px 0px rgba(0,0,0,0.12)`;
		const shadows = ["none", ...Array.from({ length: 24 }, (_, i) => shadow(Math.ceil((i + 1) / 2), i + 2, -1))];
		const duration = { shortest: 150, shorter: 200, short: 250, standard: 300, complex: 375, enteringScreen: 225, leavingScreen: 195 };
		const easing = { easeInOut: "cubic-bezier(0.4, 0, 0.2, 1)", easeOut: "cubic-bezier(0.0, 0, 0.2, 1)", easeIn: "cubic-bezier(0.4, 0, 1, 1)", sharp: "cubic-bezier(0.4, 0, 0.6, 1)" };
		const ms = (v) => (typeof v === "string" ? v : `${Math.round(v)}ms`);
		const transitions = {
			easing,
			duration,
			create: (props = ["all"], options = {}) => (Array.isArray(props) ? props : [props]).map((p) => `${p} ${typeof options.duration === "string" ? options.duration : ms(options.duration ?? duration.standard)} ${options.easing ?? easing.easeInOut} ${typeof options.delay === "string" ? options.delay : ms(options.delay ?? 0)}`).join(","),
			getAutoHeightDuration: (h) => {
				if (!h) return 0;
				const c = h / 36;
				return Math.min(Math.round((4 + 15 * c ** 0.25 + c / 5) * 10), 3000);
			},
		};
		const mixins = {
			toolbar: { minHeight: 56, "@media (min-width:0px)": { "@media (orientation: landscape)": { minHeight: 48 } }, "@media (min-width:600px)": { minHeight: 64 } },
			gutters: (styles = {}) => ({ paddingLeft: spacing(2), paddingRight: spacing(2), ...styles, [breakpoints.up("sm")]: { paddingLeft: spacing(3), paddingRight: spacing(3), ...styles[breakpoints.up("sm")] } }),
		};
		const theme = {
			breakpoints,
			direction: "ltr",
			components: {},
			palette,
			spacing,
			shape: { borderRadius: 4 },
			mixins,
			shadows,
			typography,
			transitions,
			zIndex: { mobileStepper: 1000, fab: 1050, speedDial: 1050, appBar: 1100, drawer: 1200, modal: 1300, snackbar: 1400, tooltip: 1500 },
			applyStyles: (mode, styles) => (mode === theme.palette.mode ? styles : {}),
			unstable_sxConfig: {},
			// MUI's sx resolver: function values get the theme.
			unstable_sx: (styles) => (typeof styles === "function" ? styles(theme) : Object.fromEntries(Object.entries(styles ?? {}).map(([k, v]) => [k, typeof v === "function" ? v(theme) : v]))),
			internal_cache: {},
			motion: { reducedMotion: "never" },
			containerQueries,
			toRuntimeSource,
			alpha: (color, value) => muiAlpha(color, value),
			lighten: (color, k) => muiLighten(color, k),
			darken: (color, k) => muiDarken(color, k),
			vars: undefined,
		};
		// Luna's overrides, as the settings page sets them.
		const tab = (t) => ({
			minHeight: 0,
			transition: t.transitions.create("color", { duration: t.transitions.duration.short }),
			"&.Mui-selected": { color: t.palette.text.primary, "& .MuiTab-icon": { color: t.palette.secondary.main, transition: t.transitions.create("color", { duration: t.transitions.duration.short }), zIndex: 1 } },
			"&:hover:not(.Mui-selected)": { color: t.palette.text.primary },
		});
		theme.components = {
			MuiTabs: { styleOverrides: { indicator: ({ theme: t }) => ({ display: "flex", justifyContent: "center", backgroundColor: t.palette.primary.main }) } },
			MuiTab: { styleOverrides: { root: ({ theme: t }) => tab(t) } },
			MuiSwitch: {
				styleOverrides: {
					root: { padding: 7 },
					switchBase: { "& + .MuiSwitch-track": { opacity: 0.5 }, "&.Mui-checked": { "& + .MuiSwitch-track": { opacity: 1 } } },
					track: { opacity: 1, borderRadius: 12 },
				},
			},
			MuiSelect: { styleOverrides: { select: { backgroundColor: light ? "rgba(0, 0, 0, 0.06)" : "rgba(0, 0, 0, 0.20)" } } },
			MuiMenu: { styleOverrides: { paper: { backgroundColor: paperBg } } },
			MuiPaper: { styleOverrides: { root: { backgroundColor: paperBg } } },
		};
		return theme;
	};
	const isPlainObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v) && Object.getPrototypeOf(v) === Object.prototype;
	const deepMerge = (target, source) => {
		if (!isPlainObj(source)) return source === undefined ? target : source;
		const out = isPlainObj(target) ? { ...target } : {};
		for (const [k, v] of Object.entries(source)) {
			if (v === undefined) continue;
			out[k] = isPlainObj(v) && isPlainObj(out[k]) ? deepMerge(out[k], v) : v;
		}
		return out;
	};
	const createLunaStack = (name, defaultVariant, _contentStyles) => {
		const C = mark(name, "group");
		C.defaultProps = defaultVariant ? { variant: defaultVariant } : undefined;
		const M = React.memo(C);
		M.displayName = name;
		return M;
	};
	const isCommitHash = (commit) => typeof commit === "string" && /^[0-9a-f]{7,40}$/i.test(commit);
	const updateLinks = (from = {}, to = {}, git, releaseTag) => {
		const isVersionTag = releaseTag !== undefined && to.version !== undefined && (releaseTag === to.version || releaseTag === `v${to.version}`);
		const releasePage = releaseTag && !isVersionTag ? git?.releaseUrl?.(releaseTag) : undefined;
		return {
			from: isCommitHash(from.commit) ? git?.commitUrl?.(from.commit) : undefined,
			to: (isCommitHash(to.commit) ? git?.commitUrl?.(to.commit) : undefined) ?? (isVersionTag ? git?.releaseUrl?.(releaseTag) : undefined),
			compare: isCommitHash(from.commit) && isCommitHash(to.commit) && from.commit !== to.commit ? git?.compareUrl?.(from.commit, to.commit) : undefined,
			release: releasePage !== undefined && releaseTag !== undefined ? { tag: releaseTag, page: releasePage } : undefined,
		};
	};
	const baseLunaTheme = buildLunaTheme();
	const ui = {
		LunaSettings: memoMark("LunaSettings", "group"),
		LunaStack: memoMark("LunaStack", "group"),
		createLunaStack,
		LunaSetting: memoMark("LunaSetting", "setting"),
		LunaSwitchSetting: memoMark("LunaSwitchSetting", "switch"),
		LunaSwitch: memoMark("LunaSwitch", "switch"),
		LunaNumberSetting: memoMark("LunaNumberSetting", "number"),
		LunaNumber: memoMark("LunaNumber", "number"),
		LunaTextSetting: memoMark("LunaTextSetting", "text"),
		LunaSecureTextSetting: memoMark("LunaSecureTextSetting", "secure"),
		LunaSecureText: memoMark("LunaSecureText", "secure"),
		LunaSelectSetting: memoMark("LunaSelectSetting", "select"),
		LunaSelectItem: React.forwardRef(Object.defineProperty(mark("LunaSelectItem", "item"), "length", { value: 2 })),
		LunaButtonSetting: memoMark("LunaButtonSetting", "button"),
		LunaButton: memoMark("LunaButton", "button"),
		SpinningButton: markWith("SpinningButton", "button", { defaultLabel: "Refresh" }),
		LunaTrashButton: React.memo(markWith("LunaTrashButton", "button", { defaultLabel: "Delete" })),
		LunaLink: memoMark("LunaLink", "link"),
		LunaTitle: memoMark("LunaTitle", "title"),
		LunaAuthor: mark("LunaAuthor", "author"),
		LunaAuthorDisplay: memoMark("LunaAuthorDisplay", "author"),
		updateLinks,
		UpdateDetails: ({ from = {}, to = {}, git, releaseTag, trustUrl, trustHref, children }) => {
			const links = updateLinks(from, to, git, releaseTag);
			const short = (h) => (h === undefined ? "?" : String(h).slice(0, 12));
			const h = React.createElement;
			return h(
				React.Fragment,
				null,
				h(
					L.mui.Typography,
					{ variant: "body2", gutterBottom: true },
					h(ui.LunaLink, { href: links.from }, h("b", null, from.version ?? "?")),
					" → ",
					h(ui.LunaLink, { href: links.to }, h("b", null, to.version ?? "?")),
					links.release !== undefined ? [" (", h(ui.LunaLink, { href: links.release.page }, `release ${links.release.tag}`), ")"] : null,
				),
				from.sha256 !== undefined || to.sha256 !== undefined
					? h(
							L.mui.Typography,
							{ variant: "body2", gutterBottom: true, title: `sha256 ${from.sha256 ?? "?"} → ${to.sha256 ?? "?"}` },
							"Code sha256: ",
							h("code", null, short(from.sha256)),
							" → ",
							h("code", null, short(to.sha256)),
							links.compare !== undefined ? [" (", h(ui.LunaLink, { href: links.compare }, "changes"), ")"] : null,
						)
					: null,
				h(L.mui.Typography, { variant: "body2" }, "Update only if you trust the author and ", h(ui.LunaLink, { href: trustHref ?? trustUrl }, trustUrl)),
				children,
			);
		},
		lunaMuiTheme: baseLunaTheme,
		// The sx LunaSettings applies to its stack (plugins reuse it on
		// their own MUI boxes; the settings renderer ignores styling).
		settingsSx: { borderRadius: 2, backgroundColor: "rgba(0, 0, 0, 0.20)", boxShadow: 5, padding: 2, paddingBottom: 1 },
		unloads: new Set(),
		// material-ui-confirm's `confirm(options)`: a dialog over the app that
		// resolves { confirmed, reason } (Esc and the cancel button are "cancel").
		confirm: async (options) => {
			const o = options ?? {};
			const flattenTree = (node, lines = []) => {
				if (!node) return lines;
				if (Array.isArray(node)) {
					for (const n of node) flattenTree(n, lines);
					return lines;
				}
				if (node.kind === "text" && node.text) {
					lines.push(node.desc ? `${node.text}\n${node.desc}` : node.text);
				} else if (node.kind === "link" && (node.text || node.href)) {
					lines.push(node.text && node.href && node.text !== node.href ? `${node.text} (${node.href})` : (node.text || node.href));
				} else if (node.kind === "group") {
					if (node.title) lines.push(node.title);
					if (node.desc) lines.push(node.desc);
					if (Array.isArray(node.children)) flattenTree(node.children, lines);
				} else if (node.title || node.label || node.value !== undefined) {
					const head = node.title || node.label || "";
					const val = node.kind === "switch" ? (node.checked ? "On" : "Off") : node.value !== undefined && node.value !== "" ? String(node.value) : "";
					if (head && val) lines.push(`${head}: ${val}`);
					else if (head) lines.push(head);
					else if (val) lines.push(val);
					if (node.desc) lines.push(node.desc);
				}
				return lines;
			};
			const renderContent = (content) => {
				if (content == null || typeof content === "boolean") return "";
				if (typeof content === "string" || typeof content === "number") return String(content);
				if (React.isValidElement(content) || typeof content === "function") {
					try {
						const Comp = typeof content === "function" ? content : () => content;
						const root = new L.SettingsRoot("confirm", Comp);
						const tree = root.render();
						root.unmount();
						const rendered = flattenTree(tree).join("\n").trim();
						if (rendered) return rendered;
					} catch {}
				}
				return L.textOf ? L.textOf(content).text : "";
			};
			const text = (n) => {
				if (n == null || typeof n === "boolean") return "";
				if (typeof n === "string" || typeof n === "number") return String(n);
				if (L.textOf) return L.textOf(n).text;
				return Array.isArray(n) ? n.map(text).join("") : typeof n === "object" ? text(n.props?.children) : String(n);
			};
			const descParts = [];
			const desc = text(o.description);
			if (desc) descParts.push(desc);
			const body = renderContent(o.content);
			if (body) descParts.push(body);
			const buttons = [text(o.confirmationText ?? "Ok") || "Ok"];
			if (!o.hideCancelButton) buttons.unshift(text(o.cancellationText ?? "Cancel") || "Cancel");
			const { response } = await L.askUser({ title: text(o.title), message: descParts.join("\n\n"), buttons, defaultId: buttons.length - 1, cancelId: 0 });
			const confirmed = response === buttons.length - 1;
			return { confirmed, reason: confirmed ? "confirm" : "cancel" };
		},
		// A page of a plugin, opened as a route of TIDAL's router: `open()` pushes
		// `/not-found?<name>` (as Luna's does) and the page's root element joins
		// `main` while the app shows that route; any other route takes it out.
		Page: class Page {
			static openPage = undefined;
			static pages = {};
			static hooked = false;
			static register(name, unloads, component) {
				Page.hook();
				return (Page.pages[name] ??= new Page(name, unloads, component));
			}
			// Once, for every plugin's pages: a route change shows or removes a page.
			// (Not a plugin's interceptor: it must outlive whichever plugin registered first.)
			static hook() {
				if (Page.hooked) return;
				Page.hooked = true;
				const onNavigated = (payload) => {
					const pageName = String(payload?.search ?? "").slice(1);
					if (pageName === Page.openPage?.name) return;
					Page.openPage?.removeFromDOM();
					if (Object.prototype.hasOwnProperty.call(Page.pages, pageName)) {
						const page = Page.pages[pageName];
						L.internalTimeout(() => page.addtoDOM(), 0);
					}
				};
				(L.interceptors["router/NAVIGATED"] ??= new Set()).add(onNavigated);
			}
			constructor(name, unloads, component) {
				this.name = name;
				this.unloads = unloads;
				this.component = component;
				this.rootId = `luna-page-${name}`;
				this.root = document.getElementById(this.rootId) ?? document.createElement("div");
				this.root.id = this.rootId;
				this.reactRoot = undefined;
				unloads?.add(() => {
					if (Page.openPage === this) this.removeFromDOM();
					this.root.remove();
					delete Page.pages[name];
				});
				// Styles for the area the page fills (Luna sets them on its container).
				this.pageStyles = new Proxy(
					{},
					{
						set: (t, k, v) => {
							t[k] = v;
							if (this.root.parentElement && typeof k === "string") this.root.parentElement.style[k] = v;
							return true;
						},
					},
				);
			}
			removeFromDOM() {
				const parent = this.root.parentElement;
				if (parent) for (const k of Object.keys(this.pageStyles)) parent.style[k] = "";
				this.root.remove();
				if (Page.openPage === this) Page.openPage = undefined;
			}
			addtoDOM() {
				const main = document.getElementById("main");
				if (!main) return;
				main.prepend(this.root);
				Object.assign(main.style, this.pageStyles);
				Page.openPage = this;
				this.render();
			}
			// Creates the React root on first use and draws the component.
			render() {
				if (this.component === undefined || this.reactRoot !== undefined) return;
				this.reactRoot = L.react.reactDomClient.createRoot(this.root);
				this.unloads?.add(() => this.reactRoot?.unmount());
				this.reactRoot.render(this.component);
			}
			open() {
				L.reduxStore.dispatch({ type: "router/PUSH", payload: { pathname: "/not-found", search: this.name, replace: true } });
			}
		},
	};
	const buildWaveTokens = (light = false, custom = null) => {
		const win = custom?.window || (light ? "#ffffff" : "#000000");
		const panel = custom?.panel || (light ? "#f5f5f7" : "#0a0a0c");
		const surface = custom?.surface || (light ? "#ebebef" : "#18181b");
		const text = custom?.text || (light ? "#000000" : "#ffffff");
		const secondary = custom?.secondary || (light ? "#66666d" : "#8c8c8c");
		const accent = custom?.accent || (light ? "#00786e" : "#e4e4e7");
		return {
			"--wave-color-solid-base-fill": win,
			"--wave-color-solid-base-base": win,
			"--wave-color-solid-base-darkest": win,
			"--wave-color-solid-base-bright": panel,
			"--wave-color-solid-base-brighter": surface,
			"--wave-color-solid-accent-fill": accent,
			"--wave-color-solid-accent-base": accent,
			"--wave-color-text-main": text,
			"--wave-color-text-secondary": secondary,
			"--market-core-fill-black-color": win,
			"--market-core-text-10-color": text,
			"--market-core-text-20-color": secondary,
		};
	};
	L.notify = (msg, level = "info") => {
		const text = String(msg ?? "").trim();
		if (!text) return;
		const lvl = level === "error" ? "error" : level === "warn" || level === "warning" ? "warn" : "info";
		L.callOp?.("notify", { plugin: L.currentPlugin?.() ?? null, level: lvl, msg: text });
	};
	let pendingPalette = null;
	globalThis.__luna_theme = (json) => {
		const pal = json ? JSON.parse(json) : null;
		if (typeof L.syncThemePalette === "function") L.syncThemePalette(pal);
		else pendingPalette = pal;
	};
	// Initialized once core.js defines Signal & L.interceptors.
	L.initUi = () => {
		const Signal = L.Signal;
		let polarityLight = false;
		let activeCustomPalette = null;
		let lastPaletteSig = "";
		let activeBaseTheme = baseLunaTheme;
		const themeOverrides = [];
		const resolveTheme = () =>
			themeOverrides.reduce((theme, { override }) => {
				try {
					const patch = typeof override === "function" ? override(theme) : override;
					return deepMerge(theme, patch);
				} catch (err) {
					console.error("[@luna/ui] Failed to apply theme override", err);
					return theme;
				}
			}, activeBaseTheme);
		const currentTheme = new Signal(activeBaseTheme);
		const applyThemeBase = (nextLight, custom) => {
			polarityLight = nextLight;
			activeCustomPalette = custom;
			activeBaseTheme = buildLunaTheme(nextLight, custom);
			ui.lunaMuiTheme = activeBaseTheme;
			L.waveTokens = buildWaveTokens(nextLight, custom);
			currentTheme._ = resolveTheme();
		};
		L.waveTokens = buildWaveTokens(false, null);
		Object.defineProperty(ui, "waveTokens", {
			get: () => L.waveTokens,
			enumerable: false,
			configurable: true,
		});
		L.syncMuiThemePolarity = (light) => {
			const nextLight = !!light;
			if (nextLight === polarityLight) return;
			const nextCustom = activeCustomPalette && Boolean(activeCustomPalette.dark) === !nextLight ? activeCustomPalette : null;
			lastPaletteSig = "";
			applyThemeBase(nextLight, nextCustom);
		};
		L.syncThemePalette = (pal) => {
			const custom = pal && typeof pal === "object" ? pal : null;
			const nextLight = custom ? !custom.dark : polarityLight;
			const sig = custom ? JSON.stringify(custom) : `stock:${nextLight}`;
			if (sig === lastPaletteSig) return;
			lastPaletteSig = sig;
			applyThemeBase(nextLight, custom);
		};
		if (pendingPalette !== null) {
			const queued = pendingPalette;
			pendingPalette = null;
			L.syncThemePalette(queued);
		}
		const MuiTheme = {
			override(unloads, override) {
				const entry = { override };
				themeOverrides.push(entry);
				currentTheme._ = resolveTheme();
				unloads?.add(() => {
					const index = themeOverrides.indexOf(entry);
					if (index === -1) return;
					themeOverrides.splice(index, 1);
					currentTheme._ = resolveTheme();
				});
			},
			get current() {
				return currentTheme._;
			},
			onChange(listener) {
				return currentTheme.onValue(listener);
			},
		};
		const LunaMuiThemeProvider = ({ children }) => {
			const theme = React.useSyncExternalStore(MuiTheme.onChange, () => currentTheme._);
			return React.createElement(L.mui.ThemeProvider, { theme }, children);
		};
		const BUILTIN_TABS = new Set(["Plugins", "Plugin Store", "Themes", "Settings", "Supporters"]);
		const tabMap = new Map([
			["Plugins", { id: "Plugins", label: "Plugins", order: 100, content: null, keepAlive: true }],
			["Plugin Store", { id: "Plugin Store", label: "Plugin Store", order: 200, content: null }],
			["Themes", { id: "Themes", label: "Themes", order: 300, content: null }],
			["Settings", { id: "Settings", label: "Settings", order: 400, content: null }],
			["Supporters", { id: "Supporters", label: "Supporters", order: 500, content: null }],
		]);
		const tabOverrides = [];
		const customTabRoots = new Map();
		const pushCustomTabs = () => {
			try {
				const tabs = [];
				for (const tab of SettingsTabs.list()) {
					if (BUILTIN_TABS.has(tab.id)) continue;
					const entry = customTabRoots.get(tab.id);
					tabs.push({
						id: String(tab.id),
						label: String(tab.label ?? tab.id),
						plugin: String(tab._plugin ?? entry?.plugin ?? ""),
						tree: Array.isArray(entry?.tree) ? entry.tree : [],
					});
				}
				L.callOp?.("settings.custom_tabs", { tabs });
			} catch {}
		};
		const syncCustomTabRoots = () => {
			const activeIds = new Set();
			for (const tab of SettingsTabs.list()) {
				if (BUILTIN_TABS.has(tab.id)) continue;
				activeIds.add(tab.id);
				const prev = customTabRoots.get(tab.id);
				if (!prev || prev.content !== tab.content) {
					prev?.root?.unmount();
					const content = tab.content;
					const Comp = typeof content === "function" ? content : React.isValidElement(content) ? () => content : null;
					const entry = { plugin: tab._plugin ?? "", content, root: null, tree: [] };
					customTabRoots.set(tab.id, entry);
					if (Comp) {
						const root = new L.SettingsRoot(`tab:${tab.id}`, Comp);
						entry.root = root;
						root.onTree = (t) => {
							entry.tree = Array.isArray(t?.children) ? t.children : [];
							pushCustomTabs();
						};
						try {
							root.render();
						} catch (err) {
							L.reportError?.(err);
						}
					}
				}
			}
			for (const [id, entry] of customTabRoots) {
				if (!activeIds.has(id)) {
					entry.root?.unmount();
					customTabRoots.delete(id);
				}
			}
			pushCustomTabs();
		};
		L.customTabInput = (nameOrTabId, settingId, value) => {
			let entry = customTabRoots.get(nameOrTabId);
			if (!entry && typeof nameOrTabId === "string" && nameOrTabId.startsWith("tab:")) {
				entry = customTabRoots.get(nameOrTabId.slice(4));
			}
			if (!entry) {
				for (const candidate of customTabRoots.values()) {
					if (candidate.root?.handlers?.has(settingId)) {
						entry = candidate;
						break;
					}
				}
			}
			if (!entry?.root) return false;
			const r = entry.root.input(settingId, value);
			if (r instanceof Promise) r.catch(L.reportError).finally(() => entry.root.invalidate());
			entry.root.invalidate();
			return true;
		};
		const settingsTabsVersion = new Signal(0);
		const tabsChanged = () => {
			settingsTabsVersion._ = settingsTabsVersion._ + 1;
			syncCustomTabRoots();
		};
		const currentSettingsTab = new Signal("Plugins");
		const SettingsTabs = {
			register(unloads, tab) {
				if (tabMap.has(tab.id)) throw new Error(`Settings tab "${tab.id}" is already registered`);
				const owner = L.pluginFromStack?.() ?? L.running ?? "";
				const stored = { ...tab, _plugin: owner };
				tabMap.set(tab.id, stored);
				tabsChanged();
				unloads?.add(() => {
					if (tabMap.get(tab.id) !== stored) return;
					tabMap.delete(tab.id);
					tabsChanged();
				});
			},
			override(unloads, id, override) {
				const entry = { id, override };
				tabOverrides.push(entry);
				tabsChanged();
				unloads?.add(() => {
					const index = tabOverrides.indexOf(entry);
					if (index === -1) return;
					tabOverrides.splice(index, 1);
					tabsChanged();
				});
			},
			list() {
				const resolved = [...tabMap.values()].map((tab) => {
					let next = tab;
					for (const { id, override } of tabOverrides) if (id === tab.id) next = { ...next, ...override, id: tab.id };
					return next;
				});
				return resolved.sort((a, b) => a.order - b.order);
			},
			get current() {
				return currentSettingsTab._;
			},
			open(id) {
				currentSettingsTab._ = id;
			},
			onChange(unloads, cb) {
				const unload = currentSettingsTab.onValue(cb);
				unloads?.add(unload);
				return unload;
			},
			onUpdate(unloads, cb) {
				const unload = settingsTabsVersion.onValue(() => cb());
				unloads?.add(unload);
				return unload;
			},
		};
		const settingsPage = ui.Page.register("LunaSettings", ui.unloads, React.createElement(LunaMuiThemeProvider, null));
		settingsPage.pageStyles.background = `\nradial-gradient(ellipse at top left, rgba(88, 10, 82, 0.5), transparent 70%),\nradial-gradient(ellipse at center left, rgba(18, 234, 246, 0.5), transparent 70%),\nradial-gradient(ellipse at bottom left, rgba(205, 172, 191, 0.5), transparent 70%),\nradial-gradient(ellipse at top right, rgba(139, 203, 235, 0.5), transparent 70%),\nradial-gradient(ellipse at center right, rgba(98, 103, 145, 0.5), transparent 70%),\nradial-gradient(ellipse at bottom right, rgba(47, 48, 78, 0.5), transparent 70%)`;
		ui.MuiTheme = MuiTheme;
		ui.LunaMuiThemeProvider = LunaMuiThemeProvider;
		ui.currentSettingsTab = currentSettingsTab;
		ui.SettingsTabs = SettingsTabs;
		ui.settingsPage = settingsPage;
	};
	L.ui = ui;

	// The MUI pieces plugins commonly build settings from, for plugins that
	// reach for `luna.core.modules["@mui/material"]`. Unknown names draw
	// their children, so a missing component never empties the panel.
	const known = {
		Stack: "block", Box: "block", Paper: "block", Card: "block", CardContent: "block", CardHeader: "block", CardActions: "block", Container: "block", Grid: "block", Grid2: "block",
		FormControl: "block", FormGroup: "block", List: "block", ListItem: "block", ListItemText: "block", ListItemIcon: "pass", ListItemAvatar: "pass", ListItemSecondaryAction: "block",
		Dialog: "dialog", Modal: "dialog", Drawer: "dialog", Popover: "dialog", Popper: "dialog", Menu: "dialog",
		DialogTitle: "typo", DialogContent: "block", DialogContentText: "typo", DialogActions: "block",
		Tabs: "tabs", Tab: "tab", Accordion: "accordion", AccordionSummary: "accordion_summary", AccordionDetails: "accordion_details",
		RadioGroup: "radiogroup", Radio: "radio",
		ToggleButtonGroup: "toggle_group", ToggleButton: "toggle_button", Autocomplete: "autocomplete", Snackbar: "snackbar",
		Alert: "alert", AlertTitle: "typo", Chip: "chip",
		Collapse: "pass", Fade: "pass", Grow: "pass", Slide: "pass", Zoom: "pass", Tooltip: "pass", ThemeProvider: "pass", StyledEngineProvider: "pass", CssBaseline: "none",
		Typography: "typo", InputLabel: "typo", FormLabel: "typo", FormHelperText: "typo", ListSubheader: "subheader",
		Button: "button", IconButton: "button", Fab: "button", LoadingButton: "button", ListItemButton: "button",
		Switch: "switch", Checkbox: "switch", FormControlLabel: "formlabel", Slider: "slider",
		TextField: "text", OutlinedInput: "text", Input: "text", InputBase: "text", FilledInput: "text", Select: "select", NativeSelect: "select", MenuItem: "item",
		Divider: "divider", Link: "link", CircularProgress: "progress", LinearProgress: "progress", Skeleton: "none", Avatar: "none", Icon: "none", SvgIcon: "none",
	};
	const mui = {};
	for (const [name, kind] of Object.entries(known)) mui[name] = mark(name, kind);
	const muiModule = new Proxy(mui, {
		get(target, key) {
			if (key in target || typeof key !== "string" || !/^[A-Z]/.test(key)) return target[key];
			return (target[key] = mark(key, "block"));
		},
	});
	L.mui = muiModule;
})();
