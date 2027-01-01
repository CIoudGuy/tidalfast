// The components of `@luna/ui` and MUI as plain elements. ui.js's components
// are markers that carry a kind; `lower` gives a page's document the elements
// for each kind, `lowerSetting` a Settings panel the ones reactsettings.js
// reads its native controls from.
"use strict";
(() => {
	const g = globalThis;
	const L = g.__lunaInternal;
	const { FRAGMENT, MEMO, PORTAL, STRICT, isElement, readContext, schedule } = L.reactCore;
	const { React } = L.react;
	const { createElement, cloneElement } = React;

	// ---------------------------------------------------------------- reading elements
	const TEXT_BLOCK = new Set(["p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "pre", "blockquote", "section", "article", "header", "footer", "tr"]);
	// The words of a title, a label or a description, and its links.
	const textOf = (node) => {
		const parts = [];
		const links = [];
		const pushNl = () => {
			if (parts.length && !parts[parts.length - 1].endsWith("\n")) parts.push("\n");
		};
		const walk = (n) => {
			if (n === null || n === undefined || typeof n === "boolean") return;
			if (typeof n === "string" || typeof n === "number" || typeof n === "bigint") return void parts.push(String(n));
			if (Array.isArray(n)) return void n.forEach(walk);
			if (n.$$typeof === PORTAL) return;
			if (!isElement(n)) return;
			const t = n.type;
			if (t === "br") return void parts.push("\n");
			if (t === "li") {
				pushNl();
				parts.push("• ");
				walk(n.props?.children);
				pushNl();
				return;
			}
			const isBlock = typeof t === "string" && TEXT_BLOCK.has(t);
			if (isBlock) pushNl();
			const href = n.props?.href;
			if (href) links.push({ text: textOnly(n.props.children), href: String(href) });
			if (kindOf(n) === "title") {
				if (n.props?.title !== undefined) walk(n.props.title);
				for (const more of [n.props?.desc, n.props?.children])
					if (more !== undefined) {
						pushNl();
						walk(more);
					}
				return;
			}
			const fn = t?.$$typeof === MEMO ? t.type : t;
			if (typeof fn === "function" && !fn.__luna && !fn.prototype?.isReactComponent) {
				try {
					return void walk(fn(n.props ?? {}));
				} catch {
					return;
				}
			}
			walk(n.props?.children ?? (kindOf(n) === "link" ? n.props?.href : undefined));
			if (isBlock) pushNl();
		};
		walk(node);
		return {
			text: parts.join("").replace(/[ \t]+/g, " ").replace(/ *\n */g, "\n").replace(/\n{3,}/g, "\n\n").trim(),
			links,
		};
	};
	L.textOf = textOf;
	const textOnly = (n) => textOf(n).text;
	const num = (v) => (v === undefined || v === null || v === "" || isNaN(Number(v)) ? undefined : Number(v));
	const sameJson = (a, b) => JSON.stringify(a) === JSON.stringify(b);
	// Children one by one, looking through fragments: select items in one
	// still count.
	const flatItems = (children) => {
		const out = [];
		const walk = (c) => {
			if (Array.isArray(c)) c.forEach(walk);
			else if (isElement(c) && (c.type === FRAGMENT || c.type === STRICT)) walk(c.props.children);
			else if (c !== undefined && c !== null && typeof c !== "boolean") out.push(c);
		};
		walk(children);
		return out;
	};
	const kindOf = (el) => {
		if (!isElement(el)) return undefined;
		const t = el.type;
		return t?.__luna ?? t?.type?.__luna ?? t?.render?.__luna;
	};
	// The options of a select: `{ value, label, disabled }` and the items.
	const optionsOf = (children) => {
		const options = [];
		const items = [];
		const walk = (list) => {
			for (const it of flatItems(list)) {
				if (!isElement(it)) continue;
				const p = it.props ?? {};
				if (it.type === "optgroup") {
					walk(p.children);
					continue;
				}
				const value = p.value === undefined && typeof it.type === "string" ? textOnly(p.children) : p.value;
				if (value === undefined) continue;
				options.push({ value, label: textOnly(p.children) || (value === "" ? "None" : String(value)), disabled: !!p.disabled || undefined });
				items.push(it);
			}
		};
		walk(children);
		return { options, items };
	};
	// The items of tabs or of a group of toggle buttons.
	const choicesOf = (children, kind, disabled) => {
		const items = flatItems(children).filter((c) => kindOf(c) === kind);
		return items.map((it, i) => {
			const p = it.props ?? {};
			const value = p.value !== undefined ? p.value : i;
			const shown = kind === "tab" ? (p.label ?? p.children) : (p.children ?? p.label);
			return { key: it.key ?? i, props: p, value, shown: shown ?? String(value), label: textOnly(shown) || String(value), disabled: !!(disabled || p.disabled) };
		});
	};
	// An Autocomplete's options as MUI names, disables and compares them.
	const completions = (p) => {
		const ask = (fn, ...args) => {
			if (typeof fn !== "function") return undefined;
			try {
				return fn(...args);
			} catch {
				return undefined;
			}
		};
		const labelOf = (o) => {
			const said = ask(p.getOptionLabel, o);
			if (said !== undefined && said !== null) return String(said);
			return o !== null && typeof o === "object" ? String(o.label ?? o.title ?? o.name ?? o.value ?? "") : String(o ?? "");
		};
		const same = (a, b) => (typeof p.isOptionEqualToValue === "function" ? !!ask(p.isOptionEqualToValue, a, b) : sameJson(a, b));
		const options = (Array.isArray(p.options) ? p.options : []).map((value) => ({ value, label: labelOf(value) || String(value), disabled: !!(ask(p.getOptionDisabled, value) ?? value?.disabled) || undefined }));
		return { labelOf, options, find: (v) => options.findIndex((o) => same(o.value, v)) };
	};

	// ---------------------------------------------------------------- state
	// A value the plugin controls (`prop` defined), or the one the user's
	// last input left, as an uncontrolled component keeps.
	const held = (f, prop, initial) => {
		if (prop !== undefined) return prop;
		return (f.local ??= { value: initial }).value;
	};
	const hold = (f, value) => {
		f.local = { value };
		schedule(f);
	};
	const RadioGroup = React.createContext(null);
	const radioGroup = (f, p, extra) => {
		const value = held(f, p.value, p.defaultValue);
		f.name ??= `luna-${f.slot}-${(radioSeq++).toString(36)}`;
		const group = {
			name: p.name ?? f.name,
			value,
			pick(e) {
				if (p.value === undefined) hold(f, e.target.value);
				p.onChange?.(e, e.target.value);
			},
		};
		return createElement(RadioGroup.Provider, { value: group }, extra(p.children));
	};
	let radioSeq = 0;
	const say = (f, p) => {
		if (!p.open) {
			f.local = null;
			return;
		}
		const alert = flatItems(p.children).find((c) => kindOf(c) === "alert" && typeof c.props?.severity === "string");
		const severity = alert?.props.severity ?? (typeof p.severity === "string" ? p.severity : "info");
		const msg = textOnly(p.message) || textOnly(p.children);
		const said = `${severity}:${msg}`;
		if (!msg || f.local?.said === said) return;
		f.local = { said };
		L.internalTimeout(() => L.notify?.(msg, severity), 0);
	};

	// ---------------------------------------------------------------- fields
	const inner = (p) => ({ ...p.slotProps?.htmlInput, ...p.inputProps });
	const HANDLERS = ["onBlur", "onFocus", "onInput", "onKeyDown", "onKeyPress", "onKeyUp", "onPaste", "onSelect", "onWheel"];
	const given = (p, keys) => Object.fromEntries(keys.filter((k) => p[k] !== undefined).map((k) => [k, p[k]]));
	const isReadOnly = (p) => !!(p.readOnly || p.InputProps?.readOnly || p.slotProps?.input?.readOnly || inner(p).readOnly);
	const refOf = (p) => p.inputRef ?? p.ref;
	const switchField = (p) => {
		// Older plugins give a switch its state as `value`.
		const byValue = typeof p.value === "boolean" && p.checked === undefined;
		const heard = typeof p.onChange === "function" || typeof p.onClick === "function";
		return createElement("input", {
			...inner(p),
			...given(p, ["id", "name", "onClick", "onBlur", "onFocus"]),
			ref: refOf(p),
			type: "checkbox",
			checked: byValue && heard ? p.value : p.checked,
			defaultChecked: byValue && !heard ? p.value : p.checked === undefined ? !!p.defaultChecked : undefined,
			value: byValue ? undefined : p.value,
			disabled: !!(p.disabled || p.loading),
			onChange: (e) => p.onChange?.(e, e.target.checked),
		});
	};
	const radioField = (p) => {
		const group = readContext(RadioGroup);
		const value = p.value ?? "on";
		return createElement("input", {
			...inner(p),
			...given(p, ["id", "onClick", "onBlur", "onFocus"]),
			ref: refOf(p),
			type: "radio",
			name: p.name ?? group?.name,
			value,
			checked: p.checked ?? (group ? group.value !== undefined && group.value !== null && String(group.value) === String(value) : undefined),
			defaultChecked: p.checked === undefined && !group ? !!p.defaultChecked : undefined,
			disabled: !!p.disabled,
			onChange: (e) => {
				p.onChange?.(e, e.target.checked);
				group?.pick(e);
			},
		});
	};
	const textField = (kind, p, common) => {
		const multiline = !!(p.multiline || p.rows > 1 || p.minRows > 1);
		return createElement(multiline ? "textarea" : "input", {
			...common,
			...inner(p),
			...given(p, ["id", "name", ...HANDLERS]),
			ref: refOf(p),
			type: multiline ? undefined : kind === "secure" ? "password" : (p.type ?? "text"),
			value: p.value,
			defaultValue: p.defaultValue,
			placeholder: typeof p.placeholder === "string" ? p.placeholder : undefined,
			disabled: !!(p.disabled || p.loading),
			readOnly: isReadOnly(p),
			onChange: p.onChange,
		});
	};
	const numberField = (p, common) => {
		const html = inner(p);
		return createElement("input", {
			...common,
			...html,
			...given(p, ["id", "name", ...HANDLERS]),
			ref: refOf(p),
			type: "number",
			value: p.value !== undefined && Number.isNaN(Number(p.value)) ? "" : p.value,
			defaultValue: p.value === undefined ? (p.defaultValue ?? (p.onNumber ? 0 : undefined)) : undefined,
			min: p.min ?? html.min,
			max: p.max ?? html.max,
			step: p.step ?? html.step,
			disabled: !!(p.disabled || p.loading),
			readOnly: isReadOnly(p),
			onChange: (e) => {
				if (!p.onNumber) return p.onChange?.(e);
				const n = Number(e.target.value);
				if (e.target.value !== "" && !Number.isNaN(n)) p.onNumber(n);
			},
		});
	};
	// MUI's slider hands its event over with a target of its own, whose
	// value is the number.
	const slid = (e, name, value) => Object.assign(Object.create(e), { target: { value, name } });
	const sliderField = (p, common) => {
		const min = num(p.min) ?? 0;
		return createElement("input", {
			...common,
			...given(p, ["id", "name", "onKeyDown", "onBlur", "onFocus"]),
			ref: p.ref,
			type: "range",
			value: num(p.value),
			defaultValue: p.value === undefined ? (num(p.defaultValue) ?? min) : undefined,
			min,
			max: num(p.max) ?? 100,
			step: num(p.step) ?? 1,
			disabled: !!p.disabled,
			onInput: (e) => {
				const n = Number(e.target.value);
				p.onChange?.(slid(e, p.name, n), n, 0);
			},
			onMouseUp: common ? (e) => p.onChangeCommitted?.(e, Number(e.target.value)) : undefined,
		});
	};
	const labelled = (p) => (p.value !== undefined && isElement(p.control) && p.control.props?.value === undefined ? cloneElement(p.control, { value: p.value }) : p.control);
	const CROSS_CUTTING = /^(data-|aria-|on[A-Z])/;
	const buttonField = (p, common, label) => {
		const tag = typeof p.component === "string" ? p.component : !p.onClick && p.href ? "a" : "button";
		return createElement(
			tag,
			{
				...common,
				ref: p.ref,
				...given(p, ["name", "value", "htmlFor", "form"]),
				href: tag === "a" ? p.href : undefined,
				type: tag === "button" ? (p.type ?? "button") : undefined,
				disabled: tag === "button" ? !!(p.disabled || p.loading) : undefined,
			},
			label,
		);
	};
	const commonOf = (p) => {
		const sx = p.sx && typeof p.sx === "object" && !Array.isArray(p.sx) ? p.sx : null;
		const own = p.style && typeof p.style === "object" ? p.style : null;
		const out = { ...given(p, ["id", "className", "role", "tabIndex", "hidden", "dir", "lang"]) };
		if (sx || own) out.style = { ...sx, ...own };
		if (typeof p.title === "string") out.title = p.title;
		for (const k of Object.keys(p)) if (CROSS_CUTTING.test(k)) out[k] = p[k];
		return out;
	};

	// What these MUI components show besides their children.
	const PARTS = { Alert: ["action"], CardHeader: ["title", "subheader", "action"], ListItem: ["secondaryAction"], ListItemText: ["primary", "secondary"] };
	const withParts = (p, name) => {
		const parts = PARTS[name]?.filter((k) => p[k]);
		return parts?.length ? [p.children, ...parts.map((key) => createElement("div", { key }, p[key]))] : p.children;
	};

	// ---------------------------------------------------------------- the page's elements
	const lower = (kind, p, name, f) => {
		const common = commonOf(p);
		const wrap = (tag, extra, children) => createElement(tag, { ...common, ref: p.ref, ...extra }, children);
		switch (kind) {
			case "none":
				return null;
			case "pass":
				return p.children;
			case "divider":
				return wrap("hr", {});
			case "dialog":
				return p.open ? wrap("div", { role: "dialog", "aria-modal": "true" }, p.children) : null;
			case "button":
			case "tab":
				return buttonField(p, common, p.children ?? p.label ?? p.title ?? p.defaultLabel ?? p.href ?? "");
			case "link":
				return wrap("a", { href: p.href }, p.children ?? p.href ?? "");
			case "switch":
				return p.title ? createElement("label", common.style || common.className ? { style: common.style, className: common.className } : null, switchField(p), p.title) : switchField(p);
			case "radiogroup":
				return radioGroup(f, p, (children) => wrap("div", { role: "radiogroup", "data-mui": "RadioGroup", onChange: undefined }, children));
			case "radio":
				return radioField(p);
			case "tabs": {
				const tabs = choicesOf(p.children, "tab");
				if (!tabs.length) return wrap("div", { role: "tablist", onChange: undefined }, p.children);
				const cur = held(f, p.value, tabs[0].value);
				return wrap(
					"div",
					{ role: "tablist", "data-mui": "Tabs", onChange: undefined },
					tabs.map((t) =>
						createElement(
							"button",
							{
								key: t.key,
								type: "button",
								role: "tab",
								"aria-selected": sameJson(cur, t.value),
								disabled: t.disabled,
								onClick: (e) => {
									if (p.value === undefined) hold(f, t.value);
									t.props.onClick?.(e);
									p.onChange?.(e, t.value);
								},
							},
							t.shown,
						),
					),
				);
			}
			case "toggle_group": {
				const buttons = choicesOf(p.children, "toggle_button", p.disabled);
				if (!buttons.length) return wrap("div", { role: "group", "data-mui": "ToggleButtonGroup", onChange: undefined }, p.children);
				const exclusive = !!p.exclusive;
				const cur = held(f, p.value, exclusive ? null : []);
				const isOn = (v) => (exclusive ? sameJson(cur, v) : Array.isArray(cur) && cur.some((x) => sameJson(x, v)));
				return wrap(
					"div",
					{ role: "group", "data-mui": "ToggleButtonGroup", onChange: undefined },
					buttons.map((b) =>
						createElement(
							"button",
							{
								key: b.key,
								type: "button",
								"aria-pressed": isOn(b.value),
								disabled: b.disabled,
								onClick: (e) => {
									const list = Array.isArray(cur) ? cur : [];
									const next = exclusive ? (isOn(b.value) ? null : b.value) : isOn(b.value) ? list.filter((x) => !sameJson(x, b.value)) : [...list, b.value];
									if (p.value === undefined) hold(f, next);
									b.props.onClick?.(e, b.value);
									p.onChange?.(e, next);
								},
							},
							b.shown,
						),
					),
				);
			}
			case "toggle_button":
				return wrap(
					"button",
					{
						type: "button",
						"aria-pressed": !!p.selected,
						disabled: !!p.disabled,
						onChange: undefined,
						onClick: (e) => {
							p.onClick?.(e, p.value);
							p.onChange?.(e, p.value);
						},
					},
					p.children ?? p.label ?? String(p.value ?? ""),
				);
			case "accordion": {
				const expanded = !!held(f, p.expanded, !!p.defaultExpanded);
				const kids = flatItems(p.children);
				const heads = kids.filter((c) => kindOf(c) === "accordion_summary");
				const toggle = (e) => {
					if (p.expanded === undefined) hold(f, !expanded);
					p.onChange?.(e, !expanded);
				};
				const header = createElement("button", { key: "head", type: "button", "aria-expanded": expanded, disabled: !!p.disabled, onClick: toggle }, heads.length ? heads : "Section");
				return wrap("div", { "data-mui": "Accordion", "data-expanded": expanded, onChange: undefined }, expanded ? [header, ...kids.filter((c) => !heads.includes(c))] : [header]);
			}
			case "accordion_summary":
				return wrap("span", { "data-mui": "AccordionSummary" }, p.children);
			case "accordion_details":
				return wrap("div", { "data-mui": "AccordionDetails" }, p.children);
			case "autocomplete": {
				const { options, find } = completions(p);
				const at = find(held(f, p.value, p.defaultValue ?? null));
				return wrap(
					"select",
					{
						"data-mui": "Autocomplete",
						value: at >= 0 ? String(at) : "",
						disabled: !!p.disabled,
						onChange: (e) => {
							const picked = options[Number(e.target.value)]?.value ?? null;
							if (p.value === undefined) hold(f, picked);
							p.onChange?.(e, picked, "selectOption");
						},
					},
					options.map((o, i) => createElement("option", { key: i, value: String(i), disabled: o.disabled }, o.label)),
				);
			}
			case "snackbar":
				say(f, p);
				return p.open && p.children ? wrap("div", { role: "status", "data-mui": "Snackbar" }, p.children) : null;
			case "text":
			case "secure":
				if (p.select) return lower("select", p, name, f);
				return p.type === "number" && p.onNumber ? numberField(p, common) : textField(kind, p, common);
			case "number":
				return numberField(p, common);
			case "slider":
				return sliderField(Array.isArray(p.value) || Array.isArray(p.defaultValue) ? { ...p, value: p.value?.[0], defaultValue: p.defaultValue?.[0] } : p, common);
			case "select":
				return wrap("select", { value: p.value, defaultValue: p.defaultValue, multiple: !!p.multiple, disabled: !!p.disabled, onChange: p.onChange }, p.children);
			case "item":
				return wrap("option", { value: p.value, disabled: !!p.disabled }, p.children);
			case "title":
				return wrap("div", { title: undefined }, [p.title !== undefined ? createElement("h3", { key: "title" }, p.title) : null, p.desc !== undefined ? createElement("p", { key: "desc" }, p.desc) : null, p.children ?? null]);
			case "typo":
			case "subheader": {
				const v = String(p.variant ?? "");
				return wrap(/^h[1-6]$/.test(v) ? v : typeof p.component === "string" ? p.component : kind === "subheader" ? "h4" : "span", {}, p.children);
			}
			case "alert":
				return wrap("div", { role: "alert", "data-severity": p.severity ?? "info" }, withParts(p, name));
			case "chip": {
				const pressed = typeof p.onClick === "function";
				const kids = [p.label ?? p.children ?? ""];
				if (typeof p.onDelete === "function") kids.push(createElement("button", { key: "delete", type: "button", onClick: p.onDelete }, "×"));
				return wrap(pressed ? "button" : "span", { type: pressed ? "button" : undefined, onDelete: undefined }, kids);
			}
			case "progress":
				return wrap("progress", { value: num(p.value), max: 100 });
			case "formlabel":
				return wrap("label", {}, [labelled(p) ?? null, p.label ?? p.children ?? null]);
			case "author": {
				const who = typeof p.author === "string" ? p.author : p.author?.name;
				return who ? wrap("span", {}, `${p.prefix ?? "by "}${who}`) : null;
			}
			default:
				return wrap(typeof p.component === "string" ? p.component : "div", name ? { "data-mui": name } : {}, withParts(p, name));
		}
	};

	// ---------------------------------------------------------------- a Settings panel's
	// What its native controls are read from: containers keep their children,
	// a control is the field a page would have (so its refs, its events and
	// its value are a real field's), and what the panel only names is nothing.
	const lowerSetting = (kind, p, name, f) => {
		switch (kind) {
			case "none":
			case "divider":
			case "item":
			case "author":
			case "link":
			case "title":
			case "subheader":
			case "chip":
			case "progress":
			case "tab":
			case "toggle_button":
			case "select":
			case "autocomplete":
			case "crashed":
				return null;
			case "dialog":
				return p.open ? p.children : null;
			case "snackbar":
				say(f, p);
				return null;
			case "tabs":
				return choicesOf(p.children, "tab").length ? null : p.children;
			case "toggle_group":
				return choicesOf(p.children, "toggle_button").length ? null : p.children;
			case "accordion":
				return held(f, p.expanded, !!p.defaultExpanded) ? flatItems(p.children).filter((c) => kindOf(c) !== "accordion_summary") : null;
			case "radiogroup":
				return radioGroup(f, p, (children) => children);
			case "radio":
				return radioField(p);
			case "switch":
				return switchField(p);
			case "number":
				return numberField(p, null);
			case "slider":
				return Array.isArray(p.value ?? p.defaultValue) ? null : sliderField(p, null);
			case "text":
			case "secure":
				if (p.select) return null;
				return p.type === "number" && p.onNumber ? numberField(p, null) : textField(kind, p, null);
			case "button":
				return !p.onClick && p.href ? null : buttonField(p, commonOf(p), p.children);
			case "formlabel":
				return labelled(p) ?? p.children;
			default:
				return withParts(p, name);
		}
	};
	L.reactLuna = { choicesOf, completions, flatItems, held, hold, isReadOnly, inner, kindOf, lower, lowerSetting, num, optionsOf, sameJson, textOf, textOnly };
})();
