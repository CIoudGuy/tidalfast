// The document, as a plugin sees and builds it. The answers in dom.json are
// Microsoft Edge's.
// Waits are longer the second time a case runs (run.js).
let pace = 1;
const wait = (ms = 30) => new Promise((r) => setTimeout(r, ms * pace));
const cases = {};
const err = async (f) => {
	try {
		await f();
		return "no error";
	} catch (e) {
		return e?.name + (e?.code !== void 0 ? ":" + e.code : "");
	}
};
const serr = (f) => {
	try {
		return f();
	} catch (e) {
		return "!" + e?.name;
	}
};
const el = (h) => {
	const d = document.createElement("div");
	d.innerHTML = h;
	return d;
};
const live = (h) => {
	const d = el(h);
	document.body.appendChild(d);
	return d;
};
const tag = (o) => Object.prototype.toString.call(o);

// tree
cases.inner_html_roundtrip = () => el(
	'<p class=a id=x data-n="1&amp;2">a &lt; b &nbsp; c<br><img src=a.png><!--c--><input disabled value="q&quot;"></p><ul><li>1<li>2</ul><table><tr><td>x</table>'
).innerHTML;
cases.outer_html_and_text = () => {
	const d = el("<p>a<b>b</b><script>x<\/script><style>y</style></p>");
	return [d.firstChild.outerHTML, d.textContent, d.firstChild.childElementCount];
};
cases.insert_adjacent = () => {
	const d = el("<b>x</b>");
	const b = d.firstChild;
	b.insertAdjacentHTML("beforebegin", "<i>1</i>");
	b.insertAdjacentHTML("afterbegin", "<i>2</i>");
	b.insertAdjacentHTML("beforeend", "<i>3</i>");
	b.insertAdjacentHTML("afterend", "<i>4</i>");
	b.insertAdjacentText("beforeend", "<t>");
	b.insertAdjacentElement("afterend", document.createElement("u"));
	return d.innerHTML;
};
cases.node_ops = () => {
	const d = el("<a></a><b></b><c></c>");
	const [a, b, c] = d.children;
	d.insertBefore(c, a);
	b.replaceWith("t", document.createElement("z"));
	a.before("p");
	a.after("q");
	d.append("e", document.createElement("f"));
	d.prepend("s");
	const cl = d.cloneNode(true);
	d.replaceChildren(a);
	return [cl.innerHTML, d.innerHTML, c.parentNode, c.isConnected];
};
cases.node_errors = async () => {
	const d = el("<a></a>");
	return [
		await err(() => d.removeChild(document.createElement("q"))),
		await err(() => d.firstChild.appendChild(d)), await err(() => d.querySelector("[")),
		await err(() => d.appendChild("str"))
	];
};
cases.node_props = () => {
	const d = el("a<b>c</b><!--x-->");
	const [t, b, c] = d.childNodes;
	return [
		t.nodeType, t.nodeName, t.data, t.length, b.nodeName, b.localName, b.tagName, c.nodeType,
		c.nodeName, d.firstChild === t, d.lastChild === c, t.nextSibling === b,
		b.previousSibling === t, b.nextElementSibling, b.parentElement === d, d.contains(b),
		d.contains(null), d.compareDocumentPosition(b), b.getRootNode() === d, d.hasChildNodes(),
		b.isEqualNode(b.cloneNode(true)), b.isSameNode(b), t.nodeValue, b.nodeValue
	];
};
cases.text_ops = () => {
	const d = el("hello");
	const t = d.firstChild;
	const u = t.splitText(2);
	t.appendData("!");
	u.insertData(0, "?");
	u.deleteData(1, 1);
	u.replaceData(0, 1, ".");
	const n = d.childNodes.length;
	d.normalize();
	return [n, d.childNodes.length, d.textContent, t.wholeText, t.substringData(1, 2)];
};
cases.fragment = () => {
	const f = document.createDocumentFragment();
	f.append(document.createElement("a"), "t");
	const d = document.createElement("p");
	const n = f.childNodes.length;
	d.appendChild(f);
	return [n, f.childNodes.length, d.innerHTML, f.nodeType, f.nodeName];
};
cases.template = () => {
	const d = el("<template><b>x</b></template>");
	const t = d.firstChild;
	const c = document.importNode(t.content, true);
	return [
		t.innerHTML, t.childNodes.length, t.content.childNodes.length, c.firstChild.outerHTML,
		d.innerHTML
	];
};
cases.nodes_already_beside = () => {
	const o = [];
	const row = (f) => {
		const d = el("<t></t><a></a><b></b><c></c>");
		f(d, ...d.children);
		o.push([...d.childNodes].map((n) => n.localName ?? n.data).join(" "));
	};
	// A bar's buttons are put after the same one each time it is drawn.
	row((d, t, a, b, c) => t.after(a, b, c));
	row((d, t, a, b, c) => t.after(b, a, "x"));
	row((d, t, a, b, c) => c.before(a, b));
	row((d, t, a, b, c) => b.before(b, "x", t));
	row((d, t, a, b) => d.prepend(t, a, b));
	row((d, t, a, b) => t.replaceWith(a, "x", b));
	row((d, t, a, b) => a.replaceWith(b, a));
	row((d, t, a) => d.replaceChild(a, a));
	return o;
};
cases.what_is_no_node_goes_in_as_text = () => {
	const d = el("<a></a><b></b>");
	const [a, b] = d.children;
	a.after(null, undefined, 1);
	b.before(false);
	b.replaceWith(2);
	d.append(null, true);
	d.prepend(undefined);
	return d.innerHTML;
};
cases.clones_hold_more_than_markup = () => {
	const d = el(
		"<template><b>x</b></template><input type=checkbox><input type=checkbox checked>"
	);
	const [t, on, off] = d.children;
	on.checked = true;
	off.checked = false;
	const c = d.cloneNode(true);
	return [
		t.cloneNode(true).innerHTML, t.cloneNode().innerHTML, c.firstChild.content.textContent,
		c.firstChild.content.firstChild !== t.content.firstChild, c.children[1].checked,
		c.children[2].checked
	];
};
cases.text_a_field_holds = () => {
	const o = [];
	for (const name of ["textarea", "title", "style", "script", "p"]) {
		const e = document.createElement(name);
		e.textContent = "<b>&";
		o.push(e.innerHTML);
	}
	return o;
};
cases.character_names = () => {
	const d = el(
		"caf&eacute; &Eacute; &hearts;&star;&check; &ldquo;a&rdquo; it&rsquo;s &euro;5 &divide; &infin; &zwj; &frac12; &there4; &AMP; &#146; &#0; &#xD800; &#x110000; &#128512; &none;"
	);
	return d.textContent;
};
cases.xml_prefixes = () => {
	const d = new DOMParser().parseFromString(
		"<tt xmlns='http://www.w3.org/ns/ttml' xmlns:ttm='http://www.w3.org/ns/ttml#metadata'><head><ttm:agent type='person'/></head><body><p begin='1' ttm:agent='v1'><span>Hi</span> you</p></body></tt>",
		"text/xml"
	);
	const p = d.getElementsByTagName("p");
	const agent = d.getElementsByTagName("ttm:agent");
	return [
		p.length, p[0]?.getAttribute("begin"), p[0]?.getAttribute("ttm:agent"), p[0]?.textContent,
		p[0]?.prefix, p[0]?.tagName, agent.length, agent[0]?.tagName, agent[0]?.localName,
		agent[0]?.prefix, agent[0]?.cloneNode().tagName, d.getElementsByTagName("agent").length,
		d.querySelector("agent")?.getAttribute("type")
	];
};
cases.names_that_start_with_a_digit = () => {
	const h = el("<i id=1a class=2b></i><i id=a1></i>");
	const f = document.createDocumentFragment();
	f.append(...h.cloneNode(true).childNodes);
	const s = el("<div></div>").firstChild.attachShadow({ mode: "open" });
	s.innerHTML = h.innerHTML;
	return [
		h.querySelectorAll(`#${CSS.escape("1a")}`).length, h.querySelector("#\\31 a")?.id,
		h.querySelector(`.${CSS.escape("2b")}`)?.id, h.firstChild.matches("i#\\000031a.\\32 b"),
		f.getElementById("1a")?.id, s.getElementById("1a")?.id, s.getElementById("a1")?.id
	];
};
cases.svg_class_name = () => {
	const d = el('<svg class="a b"><path class="c"/></svg>');
	const s = d.firstChild;
	const o = [s.className.baseVal, s.className.animVal, s.className === s.className];
	s.classList.add("z");
	o.push(s.className.baseVal);
	s.className.baseVal = s.firstChild.className.baseVal;
	o.push(s.getAttribute("class"), String(s.className));
	const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
	return [...o, g.className.baseVal, g.hasAttribute("class"), el("<p class=x></p>").firstChild.className];
};
cases.click_from_a_shadow_tree = () => {
	const d = live("<div></div>");
	const s = d.firstChild.attachShadow({ mode: "open" });
	s.innerHTML = "<button>x</button>";
	let o = null;
	d.addEventListener("click", (e) => {
		o = [
			e.constructor.name, e.target === d.firstChild, e.composed, e.bubbles, e.cancelable,
			e.view === window, e.pointerId, e.pointerType, e.detail, e.isTrusted
		];
	});
	s.firstChild.click();
	d.remove();
	return o;
};
cases.click_on_a_label = () => {
	const d = live(
		"<label>Name <input id=a></label><label for=b>Words</label><textarea id=b></textarea>" +
			"<label id=c for=b>of <b>it</b></label>"
	);
	const o = [];
	for (const k of ["click", "focus", "blur"])
		d.addEventListener(k, (e) => o.push(k + " " + (e.target.id || e.target.localName)), true);
	const [name, words] = d.children;
	name.click();
	o.push(document.activeElement.id);
	words.click();
	o.push(document.activeElement.id);
	d.querySelector("b").click();
	document.activeElement.blur();
	d.remove();
	return o;
};
cases.attributes = () => {
	const e = document.createElement("a");
	e.setAttribute("Foo", 1);
	e.setAttribute("data-x-y", "z");
	const r = [
		e.getAttribute("foo"), e.getAttribute("none"), e.hasAttribute("FOO"),
		e.toggleAttribute("hidden"), e.toggleAttribute("hidden", true), e.toggleAttribute("hidden"),
		[...e.attributes].map((a) => a.name + "=" + a.value), e.attributes.length,
		e.attributes[0].name, e.attributes.getNamedItem("foo")?.value, e.getAttributeNames(),
		e.dataset.xY, e.hasAttributes()
	];
	e.dataset.newKey = 5;
	delete e.dataset.xY;
	e.removeAttribute("foo");
	return [...r, e.outerHTML, Object.keys(e.dataset), "newKey" in e.dataset];
};
cases.reflected = () => {
	const a = document.createElement("a");
	a.href = "/p?q#h";
	const i = document.createElement("img");
	i.src = "x y.png";
	i.width = 5;
	i.alt = "t";
	const l = document.createElement("label");
	l.htmlFor = "z";
	const d = document.createElement("div");
	d.title = "t";
	d.tabIndex = 2;
	d.hidden = true;
	d.dir = "rtl";
	d.lang = "en";
	d.draggable = true;
	d.contentEditable = "true";
	d.ariaLabel = "L";
	d.role = "button";
	d.slot = "s";
	d.inert = true;
	d.popover = "auto";
	return [
		a.getAttribute("href"), a.pathname, a.search, a.hash, a.host === location.host,
		String(a) === a.href, i.getAttribute("src"), i.src.endsWith("x%20y.png"), i.outerHTML,
		l.outerHTML, d.outerHTML, d.isContentEditable, d.ariaLabel
	];
};
cases.class_list = () => {
	const e = document.createElement("a");
	e.className = "a  b a";
	const c = e.classList;
	const r = [
		c.length, c.contains("b"), c.toggle("b"), c.toggle("z", false), c.toggle("q"),
		c.replace("a", "n"), c.replace("no", "x"), [...c], c.value, c.item(0), c.item(9), String(c),
		tag(c)
	];
	c.add("x", "y");
	c.remove("n", "zz");
	return [...r, e.className, [...c.entries()].length, c[0]];
};
cases.selectors = () => {
	const d = live(
		'<div id=r><p class="a b" data-k="v-1" lang=en>1</p><p class=b data-k="v-2">2</p><span><p class=c>3</p></span><input checked type=checkbox><input disabled><a href=x>l</a><i></i></div>'
	);
	const q = (s) => serr(
		() => [...d.querySelectorAll(s)].map((e) => e.textContent || e.localName).join()
	);
	const o = [
		"p", ".a.b", "#r > p", "p + p", "p ~ span", "p:first-child", "p:last-of-type",
		"p:nth-child(2)", "p:nth-child(odd)", "p:nth-of-type(2n+1)", "p:not(.a)", "p:not(.a, .c)",
		":is(.a, .c)", ":where(.a)", "span:has(> .c)", "[data-k]", "[data-k=v-1]", '[data-k^="v"]',
		'[data-k$="2"]', '[data-k*="-"]', "[lang|=en]", '[data-k="V-1" i]', "[class~=b]",
		":checked", ":disabled", "input:enabled", "i:empty", ":only-child", "p, a",
		"#r>*:nth-last-child(1)", ":link", ":any-link", "p:has(+ p)", ":scope > div", "div p.c",
		".x\\:y", "p:nth-child(2 of .b)", "p::before", ":root", ":hover", ":focus",
		"input:not([disabled])", "*"
	].map((s) => s + " => " + q(s));
	d.remove();
	return o;
};
cases.matches_closest = () => {
	const d = el("<p class=o><b><i></i></b></p>");
	const i = d.querySelector("i");
	return [
		i.matches("p i"), i.closest("p").className, i.closest("q"), i.closest("i") === i,
		d.querySelector("p").matches(":has(i)")
	];
};
cases.get_elements = () => {
	const d = live("<p class='x y' name=nn id=gid1></p><p class=x></p>");
	const c = d.getElementsByClassName("x");
	const n = c.length;
	d.appendChild(el("<p class=x></p>").firstChild);
	const r = [
		n, c.length, c.item(0) === c[0], d.getElementsByTagName("P").length,
		d.getElementsByClassName("y x").length, document.getElementById("gid1") === c[0],
		c.namedItem?.("gid1") === c[0], tag(c), tag(d.querySelectorAll("p")), Array.isArray(c),
		document.getElementsByName("nn").length
	];
	d.remove();
	return r;
};
cases.node_list = () => {
	const d = el("<a></a><b></b>");
	const l = d.querySelectorAll("*");
	const o = [];
	l.forEach((e, i, x) => o.push(e.localName + i + (x === l)));
	return [o, [...l.keys()], [...l.entries()].length, l.item(1).localName, l.item(5), l.length];
};
cases.tree_walker = () => {
	const d = el("a<b>c<i>d</i></b>e");
	const w = document.createTreeWalker(d, NodeFilter.SHOW_TEXT);
	const o = [];
	while (w.nextNode()) o.push(w.currentNode.data);
	const it = document.createNodeIterator(
		d, NodeFilter.SHOW_ELEMENT,
		{
			acceptNode: (n2) => n2.localName === "b" ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT
		}
	);
	const p = [];
	let n;
	while (n = it.nextNode()) p.push(n.localName);
	return [o, p];
};
cases.range_selection = () => {
	const d = live("<p>hello <b>world</b></p>");
	const r = document.createRange();
	r.selectNodeContents(d.firstChild);
	const s = getSelection();
	s.removeAllRanges();
	s.addRange(r);
	const o = [
		String(r), String(s), s.rangeCount, r.startOffset, r.endOffset, r.collapsed,
		r.commonAncestorContainer === d.firstChild
	];
	const f = r.cloneContents();
	o.push(f.childNodes.length);
	r.setStart(d.firstChild.firstChild, 2);
	o.push(String(r));
	r.collapse(true);
	o.push(r.collapsed);
	r.insertNode(document.createElement("u"));
	o.push(d.innerHTML);
	s.removeAllRanges();
	o.push(document.createRange().createContextualFragment("<q>1</q>").firstChild.localName);
	d.remove();
	return o;
};

// style
cases.style_decl = () => {
	const e = document.createElement("p");
	const s = e.style;
	s.color = "red";
	s.backgroundColor = "rgb(1,2,3)";
	s.setProperty("--v", " x ");
	s.setProperty("margin", "1px 2px", "important");
	s.width = "5em";
	s.height = "5px";
	s.cssFloat = "left";
	s["font-size"] = "3em";
	const r = [
		s.color, s.backgroundColor, s.getPropertyValue("--v"), s.marginLeft,
		s.getPropertyPriority("margin"), s.width, s.height, s.getPropertyValue("float"), s.fontSize,
		s.item(0), s[0], s.cssText, e.getAttribute("style"), "color" in s, "nonsense" in s
	];
	s.removeProperty("color");
	s.cssText = "top: 1px; left:2px";
	return [...r, e.outerHTML, s.top];
};
cases.style_shorthands = () => {
	const e = document.createElement("p");
	const s = e.style;
	const o = [];
	for (const [k, v] of [
		["border", "1px solid red"], ["padding", "1px 2px 3px"], ["flex", "2 1 0%"],
		["inset", "1px"], ["font", "italic bold 12px / 2 Arial"], ["borderRadius", "3px"],
		["overflow", "hidden"], ["gap", "4px"], ["transform", "translateX(10px)"],
		["opacity", "0.5"], ["zIndex", "3"], ["display", "none"]
	]) {
		s[k] = v;
		o.push(k + ":" + s[k]);
	}
	o.push(s.borderTopColor, s.paddingLeft, s.flexGrow, s.top, s.fontWeight, s.borderTopLeftRadius);
	return o;
};
cases.computed_style = () => {
	const d = live(
		'<style>.cs1{color:rgb(1,2,3);--k: 5px;padding:4px;display:flex} .cs1 b{font-weight:700}</style><div class=cs1 style="width:50px"><b>x</b></div>'
	);
	const c = getComputedStyle(d.querySelector(".cs1"));
	const b = getComputedStyle(d.querySelector("b"));
	const r = [
		c.color, c.getPropertyValue("--k").trim(), c.paddingLeft, c.display, c.width, b.color,
		b.fontWeight, c.position, c.opacity, c.visibility,
		getComputedStyle(d.querySelector(".cs1"), "::before").content
	];
	d.remove();
	return r;
};
cases.stylesheet_api = () => {
	const s = document.createElement("style");
	s.textContent = ".q1{color:red}@media (min-width:1px){.q2{top:0}}";
	document.head.append(s);
	const sh = s.sheet;
	const r = [
		sh.cssRules.length, sh.cssRules[0].selectorText, sh.cssRules[0].style.color,
		sh.cssRules[0].cssText, sh.cssRules[1].type, sh.cssRules[1].cssRules.length,
		sh.insertRule(".q3{left:1px}", 0), sh.cssRules.length, sh.cssRules[0].cssText,
		sh.ownerNode === s, [...document.styleSheets].includes(sh)
	];
	sh.deleteRule(0);
	r.push(sh.cssRules.length);
	s.remove();
	return r;
};
cases.constructable_sheet = () => {
	const s = new CSSStyleSheet();
	s.replaceSync(".z{color:blue}");
	document.adoptedStyleSheets = [...document.adoptedStyleSheets, s];
	const d = live("<p class=z>x</p>");
	const c = getComputedStyle(d.firstChild).color;
	document.adoptedStyleSheets = document.adoptedStyleSheets.filter((x) => x !== s);
	d.remove();
	return [s.cssRules.length, c];
};
cases.css_api = () => [
	CSS.escape("1a b#"), CSS.supports("display", "grid"), CSS.supports("(display: grid)"),
	CSS.supports("display", "nope"), CSS.supports("selector(:has(a))"), CSS.px?.(3)?.toString()
];
cases.match_media = () => {
	const m = matchMedia("(min-width: 1px)");
	return [
		m.matches, m.media, matchMedia("(max-width: 1px)").matches, matchMedia("not all").matches,
		typeof m.addEventListener, typeof m.addListener, m instanceof EventTarget, tag(m)
	];
};

// forms
cases.input_basics = () => {
	const i = document.createElement("input");
	const o = [i.type, i.value, i.checked, i.defaultValue];
	i.setAttribute("value", "d");
	o.push(i.value, i.defaultValue);
	i.value = "v";
	i.setAttribute("value", "e");
	o.push(i.value, i.getAttribute("value"));
	i.type = "number";
	i.value = "12.5";
	o.push(i.valueAsNumber);
	i.value = "zz";
	o.push(i.value);
	i.type = "range";
	i.min = 0;
	i.max = 10;
	i.value = 99;
	o.push(i.value);
	i.stepUp?.();
	i.type = "bogus";
	o.push(i.type);
	return o;
};
cases.slider_values = () => {
	const at = (min, max, step, ...values) => {
		const i = document.createElement("input");
		i.type = "range";
		Object.assign(i, { min, max, step });
		return values.map((v) => {
			i.value = v;
			return i.value;
		});
	};
	return [
		at(0.1, 3, 0.1, 3, 2.9, 0.3, 0.1), at(0.05, 0.95, 0.05, 0.95, 0.9, 1),
		at(0, 1, 0.1, 0.35, 0.15, 0.7), at(0, 1, 0.01, 0.575, 0.29), at(10, 3, 1, 5),
		at(0, 10, 3, 10, 5), at(-12, 12, 0.5, -11.75, 12)
	];
};
cases.number_of_an_empty_field = () => {
	const i = document.createElement("input");
	i.type = "number";
	const o = [i.valueAsNumber];
	i.value = "5";
	o.push(i.valueAsNumber);
	i.value = "";
	o.push(i.valueAsNumber);
	return o.map(String);
};
cases.input_constraints = () => {
	const f = el(
		'<form><input required name=a><input type=email value=x name=b><input type=number min=5 value=3 name=c><input pattern="[0-9]+" value=ab name=d></form>'
	).firstChild;
	const o = [...f.elements].map((i) => [
		i.checkValidity(), i.validity.valueMissing, i.validity.typeMismatch,
		i.validity.rangeUnderflow, i.validity.patternMismatch, i.willValidate
	]);
	f.a.setCustomValidity("bad");
	return [o, f.checkValidity(), f.a.validationMessage, f.elements.length, f.elements.b.value];
};
cases.select_api = () => {
	const s = el(
		"<select><option value=1>a</option><optgroup label=g><option value=2 selected>b</option></optgroup></select>"
	).firstChild;
	const o = [
		s.value, s.selectedIndex, s.options.length, s.options[1].text, s.selectedOptions.length,
		s.type, s.length
	];
	s.add(new Option("t", "3"));
	s.value = "3";
	o.push(s.selectedIndex, s.options[2].selected, s.options[2].label);
	s.value = "none";
	o.push(s.selectedIndex, s.value);
	s.remove(0);
	o.push(s.options.length);
	s.selectedIndex = 0;
	o.push(s.value);
	return o;
};
cases.option_ctor = () => {
	const o = new Option("t", "v", true, true);
	return [
		o.text, o.value, o.defaultSelected, o.selected, o.outerHTML, new Option().outerHTML,
		o instanceof HTMLOptionElement
	];
};
cases.checkbox_events = () => {
	const d = live(
		"<input type=checkbox><input type=radio name=rr value=1 checked><input type=radio name=rr value=2><label><input type=checkbox id=lb>t</label>"
	);
	const log = [];
	const [c, r1, r2] = d.children;
	for (const t of ["click", "input", "change"]) d.addEventListener(
		t,
		(e) => log.push(t + ":" + (
			e.target.localName === "label" ? "label" : e.target.type + ":" + e.target.checked
		))
	);
	c.click();
	r2.click();
	d.querySelector("label").click();
	c.addEventListener("click", (e) => e.preventDefault());
	c.click();
	d.remove();
	return [log, c.checked, r1.checked, r2.checked];
};
cases.form_submit = () => {
	const d = live(
		"<form><input name=q value=1><button>go</button><button type=button>no</button></form>"
	);
	const log = [];
	const f = d.firstChild;
	f.addEventListener("submit", (e) => {
		e.preventDefault();
		log.push(e.submitter?.textContent ?? null);
	});
	f.querySelectorAll("button")[1].click();
	f.querySelector("button").click();
	f.requestSubmit();
	f.q.value = "9";
	f.reset();
	log.push(f.q.value);
	d.remove();
	return log;
};
cases.textarea_selection = () => {
	const t = live("<textarea>abcdef</textarea>").firstChild;
	const o = [t.value, t.textLength];
	t.setSelectionRange(1, 3);
	o.push(t.selectionStart, t.selectionEnd);
	t.setRangeText("XY");
	o.push(t.value);
	t.value = "q";
	t.select();
	o.push(t.selectionStart, t.selectionEnd);
	t.parentNode.remove();
	return o;
};
cases.label_control = () => {
	const d = live(
		"<label for=lc1>x</label><input id=lc1><label><b></b><textarea></textarea></label>"
	);
	const [a, i, b] = d.children;
	const r = [a.control === i, b.control?.localName, i.labels.length, i.form];
	d.remove();
	return r;
};
cases.focus_api = () => {
	const d = live(
		"<input id=fa1><button id=fa2></button><div id=fa3></div><div id=fa4 tabindex=-1></div>"
	);
	const log = [];
	const ids = [...d.children];
	d.addEventListener("focusin", (e) => log.push("in " + e.target.id));
	d.addEventListener(
		"focusout", (e) => log.push("out " + e.target.id + " " + (e.relatedTarget?.id ?? null))
	);
	const o = [];
	for (const e of ids) {
		e.focus();
		o.push(document.activeElement?.id);
	}
	ids[3].blur();
	o.push(document.activeElement === document.body);
	d.remove();
	return [o, log];
};
cases.dialog = () => {
	const d = live(
		"<dialog><form method=dialog><button value=ok>x</button></form></dialog>"
	).firstChild;
	const log = [];
	d.addEventListener("close", () => log.push("close " + d.returnValue));
	d.showModal();
	const o = [d.open, d.hasAttribute("open")];
	d.close("r");
	o.push(d.open, d.returnValue);
	d.show();
	o.push(d.open);
	d.parentNode.remove();
	return o;
};
cases.details = async () => {
	const d = live("<details><summary>s</summary>b</details>").firstChild;
	let n = 0;
	d.addEventListener("toggle", () => n++);
	d.querySelector("summary").click();
	await wait(30);
	const o = [d.open, n];
	d.open = false;
	o.push(d.hasAttribute("open"));
	d.parentNode.remove();
	return o;
};

// observers
cases.mutation_observer = async () => {
	const d = el("<p a=1></p>");
	const log = [];
	const m = new MutationObserver((l, me) => log.push(...l.map((r) => [
		r.type, r.target.localName ?? r.target.nodeName, r.attributeName, r.oldValue,
		r.addedNodes.length, r.removedNodes.length, me === m
	])));
	m.observe(
		d,
		{
			childList: true, subtree: true, attributes: true, attributeOldValue: true,
			characterData: true, characterDataOldValue: true
		}
	);
	d.firstChild.setAttribute("a", "2");
	d.firstChild.append("t");
	d.firstChild.firstChild.data = "u";
	d.innerHTML = "<b></b>";
	await wait(10);
	d.append("x");
	const t = m.takeRecords().length;
	m.disconnect();
	d.append("y");
	await wait(10);
	return [log, t];
};
cases.mutation_filter = async () => {
	const d = el("<p></p>");
	let n = 0;
	const m = new MutationObserver((l) => n += l.length);
	m.observe(d.firstChild, { attributes: true, attributeFilter: ["b"] });
	d.firstChild.setAttribute("a", 1);
	d.firstChild.setAttribute("b", 1);
	await wait(10);
	return [n, await err(() => m.observe(d, {}))];
};
cases.resize_observer = async () => {
	const d = live("<div style='width:30px;height:20px'></div>");
	const log = [];
	const r = new ResizeObserver((l) => {
		for (const e of l) log.push([
			Math.round(e.contentRect.width), Math.round(e.contentRect.height),
			e.target === d.firstChild, !!e.borderBoxSize?.[0]
		]);
	});
	r.observe(d.firstChild);
	await wait(80);
	r.disconnect();
	d.remove();
	return log;
};
cases.intersection_observer = async () => {
	const d = live("<div style='width:30px;height:20px;position:fixed;top:0;left:0'></div>");
	const log = [];
	const r = new IntersectionObserver((l) => {
		for (const e of l) log.push(
			[e.isIntersecting, e.intersectionRatio, e.target === d.firstChild]
		);
	}, { threshold: [0, 1] });
	r.observe(d.firstChild);
	await wait(100);
	r.disconnect();
	d.remove();
	return [log, r.thresholds, r.rootMargin];
};

// scheduling
cases.timers_order = async () => {
	const log = [];
	setTimeout(() => log.push("t0"), 0);
	queueMicrotask(() => log.push("m"));
	Promise.resolve().then(() => log.push("p"));
	const id = setTimeout(() => log.push("no"), 1);
	clearTimeout(id);
	setTimeout((a, b) => log.push(a + b), 2, "x", "y");
	await wait(25);
	let n = 0;
	const iv = setInterval(() => {
		if (++n === 3) clearInterval(iv);
	}, 1);
	await wait(40);
	return [log, n, typeof id];
};
cases.raf = async () => {
	const o = [];
	await new Promise((r) => requestAnimationFrame((t) => {
		o.push(typeof t, Math.abs(t - performance.now()) < 200);
		r();
	}));
	const id = requestAnimationFrame(() => o.push("no"));
	cancelAnimationFrame(id);
	await wait(40);
	return o;
};
cases.idle_callback = async () => new Promise(
	(r) => requestIdleCallback((d) => r([typeof d.timeRemaining(), d.didTimeout]))
);
cases.performance_api = () => {
	performance.mark("a");
	performance.mark("b");
	const m = performance.measure("m", "a", "b");
	const r = [
		m.name, m.duration >= 0, performance.getEntriesByName("a").length,
		performance.getEntriesByType("mark").length >= 2,
		performance.getEntriesByType("measure").length >= 1, typeof performance.timeOrigin,
		performance.now() < 1e9
	];
	performance.clearMarks();
	performance.clearMeasures();
	r.push(performance.getEntriesByType("mark").length);
	return r;
};
cases.message_channel = async () => {
	const c = new MessageChannel();
	const log = [];
	const p = new Promise((r) => c.port2.onmessage = (e) => {
		log.push(e.data, e instanceof MessageEvent);
		r();
	});
	c.port1.postMessage({ a: [1] });
	await p;
	c.port1.close();
	return log;
};
cases.window_post_message = async () => new Promise((r) => {
	addEventListener("message", function h(e) {
		if (e.data !== "wpm") return;
		removeEventListener("message", h);
		r([e.source === window, typeof e.origin]);
	});
	postMessage("wpm", "*");
});
cases.structured_clone = async () => {
	const m = new Map([["a", new Set([1])]]);
	const o = {
		d: new Date(5), m, r: /x/g, u: void 0, n: null, b: new Uint8Array([1, 2]),
		e: new RangeError("q")
	};
	o.self = o;
	const c = structuredClone(o);
	return [
		c.d.getTime(), c.m.get("a").has(1), c.r.flags, "u" in c, c.b.length, c.self === c, c.e.name,
		c.e.message, await err(() => structuredClone(() => {}))
	];
};

// window
cases.window_shape = () => [
	window === globalThis, self === window, top === window, parent === window,
	window.window === window, frames === window, window.name, window.closed, window.length,
	isSecureContext, typeof origin, typeof devicePixelRatio, innerWidth > 0, innerHeight > 0,
	outerWidth > 0, typeof scrollX, typeof pageYOffset, typeof screenX, typeof screenLeft,
	window.opener, frameElement, typeof window.focus, typeof window.blur, typeof window.close,
	typeof window.stop, typeof window.print, typeof window.moveTo, typeof window.resizeTo,
	typeof window.postMessage, typeof window.getSelection, window.event === void 0, tag(window)
];
cases.screen_and_nav = () => [
	screen.width > 0, screen.availWidth > 0, screen.colorDepth, typeof screen.orientation?.type,
	navigator.onLine, typeof navigator.language, Array.isArray(navigator.languages),
	navigator.hardwareConcurrency > 0, typeof navigator.userAgent, navigator.cookieEnabled,
	typeof navigator.maxTouchPoints, typeof navigator.vendor, navigator.product, navigator.appName,
	navigator.webdriver === void 0 ? "undef" : typeof navigator.webdriver,
	typeof navigator.sendBeacon, typeof navigator.clipboard?.writeText,
	typeof navigator.mediaSession, typeof navigator.userAgentData?.platform,
	typeof navigator.mediaDevices?.enumerateDevices, tag(navigator), navigator instanceof Navigator
];
cases.history_location = () => {
	const o = [
		typeof history.length, typeof history.pushState, history.state, typeof location.reload,
		location.protocol.endsWith(":"), String(location) === location.href, typeof location.assign,
		location.origin.length > 5, tag(location), tag(history)
	];
	return o;
};
cases.document_shape = () => [
	document.nodeType, document.nodeName, document.documentElement.localName,
	document.head.localName, document.body.localName, document.contentType, document.compatMode,
	document.characterSet, document.readyState, document.hidden, document.visibilityState,
	document.defaultView === window, document.scrollingElement?.localName, document.doctype?.name,
	typeof document.cookie, typeof document.referrer, document.implementation?.hasFeature?.(),
	document.fullscreenElement, typeof document.exitFullscreen, document.pictureInPictureElement,
	typeof document.execCommand, typeof document.hasFocus(), document.images.length >= 0,
	document.forms.length >= 0, document.links.length >= 0, document.scripts.length >= 0,
	typeof document.fonts?.ready?.then, document.currentScript, typeof document.elementFromPoint,
	document.title === String(document.title), document.URL === location.href,
	document.baseURI === location.href
];
cases.document_create = () => [
	document.createElement("DIV").localName,
	document.createElementNS("http://www.w3.org/2000/svg", "svg").namespaceURI,
	document.createElementNS("http://www.w3.org/2000/svg", "linearGradient").localName,
	document.createTextNode("x").data, document.createComment("c").data,
	document.createAttribute("q").name, document.createEvent("Event").type,
	document.createElement("a", { is: "x" }).localName,
	document.adoptNode(document.createElement("b")).localName,
	document.implementation.createHTMLDocument("t").title
];
cases.dom_parser = () => {
	const h = new DOMParser().parseFromString("<title>T</title><p>x", "text/html");
	const x = new DOMParser().parseFromString("<r a='1'><c>v</c><c/></r>", "text/xml");
	const bad = new DOMParser().parseFromString("<r>", "application/xml");
	return [
		h.title, h.body.innerHTML, h.querySelector("p").textContent, x.documentElement.nodeName,
		x.getElementsByTagName("c").length, x.documentElement.getAttribute("a"),
		!!bad.querySelector("parsererror"),
		new XMLSerializer().serializeToString(document.createTextNode("<"))
	];
};
cases.shadow_dom = () => {
	const h = live("<div><b slot=s>l</b></div>").firstChild;
	const s = h.attachShadow({ mode: "open" });
	s.innerHTML = "<style>p{color:red}</style><p><slot name=s></slot></p>";
	const o = [
		h.shadowRoot === s, s.host === h, s.mode, s.querySelector("p") !== null,
		document.querySelector("div > p > slot"), h.innerHTML,
		s.querySelector("slot").assignedNodes().length, s.nodeType, s.getRootNode() === s,
		s.querySelector("p").getRootNode({ composed: true }) === document
	];
	h.parentNode.remove();
	return o;
};

// interfaces
cases.interfaces = () => {
	const names = `
		Node Element HTMLElement HTMLDivElement HTMLSpanElement HTMLInputElement HTMLButtonElement
		HTMLAnchorElement HTMLImageElement HTMLCanvasElement HTMLVideoElement HTMLAudioElement
		HTMLMediaElement HTMLSelectElement HTMLOptionElement HTMLTextAreaElement HTMLFormElement
		HTMLLabelElement HTMLStyleElement HTMLLinkElement HTMLScriptElement HTMLTemplateElement
		HTMLIFrameElement HTMLUListElement HTMLLIElement HTMLParagraphElement HTMLHeadingElement
		HTMLTableElement HTMLDialogElement HTMLSlotElement HTMLBodyElement HTMLHeadElement
		HTMLHtmlElement HTMLUnknownElement SVGElement SVGSVGElement SVGPathElement
		SVGGraphicsElement Text Comment CharacterData Document HTMLDocument DocumentFragment
		ShadowRoot Attr NodeList HTMLCollection NamedNodeMap DOMTokenList DOMStringMap
		CSSStyleDeclaration CSSStyleSheet CSSStyleRule CSSRule MediaQueryList Range Selection
		TreeWalker NodeIterator Event UIEvent MouseEvent PointerEvent KeyboardEvent WheelEvent
		InputEvent FocusEvent DragEvent ClipboardEvent CompositionEvent AnimationEvent
		TransitionEvent ProgressEvent MessageEvent ErrorEvent PromiseRejectionEvent PopStateEvent
		HashChangeEvent StorageEvent CloseEvent SubmitEvent CustomEvent EventTarget DataTransfer
		File Blob FileReader FormData Headers Request Response URL URLSearchParams AbortController
		AbortSignal DOMException DOMRect DOMRectReadOnly DOMPoint DOMMatrix DOMMatrixReadOnly
		DOMParser XMLSerializer MutationObserver MutationRecord ResizeObserver ResizeObserverEntry
		IntersectionObserver IntersectionObserverEntry PerformanceObserver Performance
		PerformanceEntry WebSocket Worker MessageChannel MessagePort EventSource XMLHttpRequest
		XMLHttpRequestUpload Storage History Location Navigator Screen Window Crypto SubtleCrypto
		CryptoKey ReadableStream WritableStream TransformStream CompressionStream
		DecompressionStream TextDecoderStream TextEncoderStream TextEncoder TextDecoder ImageData
		ImageBitmap Path2D OffscreenCanvas CanvasRenderingContext2D CanvasGradient CanvasPattern
		WebGLRenderingContext WebGL2RenderingContext AudioContext OfflineAudioContext
		BaseAudioContext AudioNode GainNode AnalyserNode AudioBuffer AudioBufferSourceNode
		BiquadFilterNode MediaElementAudioSourceNode AudioParam MediaStream MediaStreamTrack
		MediaMetadata MediaSession TimeRanges IDBFactory IDBDatabase IDBObjectStore IDBTransaction
		IDBRequest IDBOpenDBRequest IDBCursor IDBCursorWithValue IDBIndex IDBKeyRange
		IDBVersionChangeEvent Notification Animation KeyframeEffect CustomElementRegistry Option
		Image Audio SpeechSynthesisUtterance SpeechSynthesis FontFace FontFaceSet Clipboard
		ValidityState
	`;
	return names.trim().split(/\s+/).filter((n) => typeof globalThis[n] !== "function");
};
cases.instance_of = () => {
	const d = live("<p></p><svg><path/></svg>");
	const q = document.querySelectorAll("p");
	const s = document.createElement("style");
	document.head.append(s);
	const o = {
		nl: q instanceof NodeList, hc: d.children instanceof HTMLCollection,
		tl: d.classList instanceof DOMTokenList, st: d.style instanceof CSSStyleDeclaration,
		w: window instanceof Window, doc: document instanceof Document,
		hd: document instanceof HTMLDocument, nv: navigator instanceof Navigator,
		loc: location instanceof Location, hi: history instanceof History,
		pf: performance instanceof Performance, cr: crypto instanceof Crypto,
		sc: crypto.subtle instanceof SubtleCrypto, scr: screen instanceof Screen,
		ls: localStorage instanceof Storage, mq: matchMedia("all") instanceof MediaQueryList,
		svg: d.querySelector("svg") instanceof SVGElement,
		svgs: d.querySelector("svg") instanceof SVGSVGElement,
		pth: d.querySelector("path") instanceof SVGPathElement,
		sh: s.sheet instanceof CSSStyleSheet, r: document.createRange() instanceof Range,
		sel: getSelection() instanceof Selection, wev: window instanceof EventTarget,
		cbd: d instanceof HTMLDivElement, tx: document.createTextNode("") instanceof CharacterData,
		ds: d.dataset instanceof DOMStringMap, at: d.attributes instanceof NamedNodeMap,
		idb: indexedDB instanceof IDBFactory
	};
	d.remove();
	s.remove();
	return Object.entries(o).filter(([, v]) => !v).map(([k]) => k);
};
cases.proto_patching = () => {
	const o = [];
	const d = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value");
	o.push(typeof d?.get, typeof d?.set);
	const i = document.createElement("input");
	d?.set?.call(i, "v");
	o.push(i.value);
	o.push(
		typeof Object.getOwnPropertyDescriptor(Element.prototype, "innerHTML")?.set,
		typeof Element.prototype.matches, typeof EventTarget.prototype.addEventListener,
		typeof Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, "src")?.set,
		typeof Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, "volume")?.set,
		typeof Node.prototype.appendChild, typeof Storage.prototype.setItem,
		typeof HTMLMediaElement.prototype.play,
		typeof Object.getOwnPropertyDescriptor(Node.prototype, "textContent")?.get
	);
	return o;
};

// geometry
cases.rects = () => {
	const d = live("<div style='position:fixed;left:10px;top:20px;width:30px;height:40px'></div>");
	const e = d.firstChild;
	const r = e.getBoundingClientRect();
	const o = [
		r.x, r.y, r.width, r.height, r.right, r.bottom, r instanceof DOMRect, e.offsetWidth,
		e.offsetHeight, e.clientWidth, e.getClientRects().length, JSON.stringify(r)
	];
	d.remove();
	return o;
};
cases.dom_matrix_point = () => {
	const m = new DOMMatrix("translate(3px, 4px) scale(2)");
	const p = new DOMPoint(1, 1).matrixTransform(m);
	return [
		m.a, m.e, m.f, m.is2D, p.x, p.y, String(m), new DOMMatrix([1, 0, 0, 1, 5, 6]).inverse().e,
		new DOMRect(1, 2, -3, 4).left, DOMRect.fromRect({ x: 1, width: 5 }).right,
		String(new DOMMatrix().rotate(90)).slice(0, 7)
	];
};
cases.scroll_api = () => {
	const d = live(
		"<div style='height:20px;overflow:auto;width:50px'><p style='height:200px;margin:0'></p></div>"
	);
	const e = d.firstChild;
	const o = [
		typeof e.scrollTop, typeof e.scrollTo, typeof e.scrollBy, typeof e.scrollIntoView,
		typeof e.scroll, typeof scrollTo
	];
	e.scrollTop = 30;
	o.push(e.scrollTop);
	e.scrollTo({ top: 10 });
	o.push(e.scrollTop);
	e.scrollBy(0, 5);
	o.push(e.scrollTop, e.clientHeight);
	d.remove();
	return o;
};
cases.animate = async () => {
	const d = live("<p></p>");
	const a = d.firstChild.animate(
		[{ opacity: 0 }, { opacity: 1 }], { duration: 20, fill: "forwards" }
	);
	const o = [a.playState, a instanceof Animation, d.firstChild.getAnimations().length];
	let f = 0;
	a.onfinish = () => f++;
	await a.finished;
	await wait(20);
	o.push(a.playState, f);
	a.cancel();
	o.push(a.playState);
	d.remove();
	return o;
};

// storage
cases.local_storage = () => {
	localStorage.clear();
	localStorage.setItem("a", 1);
	localStorage.b = "x";
	const o = [
		localStorage.getItem("a"), localStorage.a, localStorage.length,
		localStorage.key(0) !== null, localStorage.getItem("no"), Object.keys(localStorage).sort(),
		"a" in localStorage
	];
	delete localStorage.b;
	localStorage.removeItem("a");
	o.push(localStorage.length, tag(localStorage));
	sessionStorage.setItem("s", "1");
	o.push(sessionStorage.length >= 1);
	return o;
};
cases.indexed_db = async () => {
	const rq = (r) => new Promise((a, b) => {
		r.onsuccess = () => a(r.result);
		r.onerror = () => b(r.error);
	});
	await rq(indexedDB.deleteDatabase("conf"));
	const log = [];
	const op = indexedDB.open("conf", 2);
	op.onupgradeneeded = (e) => {
		log.push(e.oldVersion, e.newVersion);
		const s2 = op.result.createObjectStore("s", { keyPath: "id", autoIncrement: true });
		s2.createIndex("n", "n");
		op.result.createObjectStore("k");
	};
	const db = await rq(op);
	log.push(db.version, [...db.objectStoreNames], db instanceof IDBDatabase);
	const tx = db.transaction(["s", "k"], "readwrite");
	const s = tx.objectStore("s");
	log.push(
		await rq(s.add({ n: "b" })), await rq(s.put({ n: "a", id: 7 })),
		await rq(tx.objectStore("k").put({ d: new Date(5) }, "key"))
	);
	await new Promise((r) => tx.oncomplete = r);
	const t2 = db.transaction("s");
	const st = t2.objectStore("s");
	log.push(
		await rq(st.getAll()), await rq(st.count()), await rq(st.index("n").get("a")),
		await rq(st.getAllKeys())
	);
	const cur = [];
	await new Promise((r) => {
		const c = st.index("n").openCursor(null, "prev");
		c.onsuccess = () => {
			if (!c.result) return r();
			cur.push(c.result.key);
			c.result.continue();
		};
	});
	log.push(cur, await rq(st.getAll(IDBKeyRange.lowerBound(2))));
	db.close();
	return log;
};
cases.idb_errors = async () => {
	const rq = (r) => new Promise((a2, b) => {
		r.onsuccess = () => a2(r.result);
		r.onerror = (e) => {
			e.preventDefault();
			b(r.error);
		};
	});
	const op = indexedDB.open("conf2", 1);
	op.onupgradeneeded = () => op.result.createObjectStore("s", { keyPath: "id" });
	const db = await rq(op);
	const w = db.transaction("s", "readwrite").objectStore("s");
	await rq(w.add({ id: 1 }));
	const a = await err(() => rq(w.add({ id: 1 })));
	const o = [
		a, await err(() => db.transaction("none")),
		await err(() => db.transaction("s").objectStore("s").put({ id: 2 }))
	];
	db.close();
	await rq(indexedDB.deleteDatabase("conf2"));
	return o;
};

// misc globals
cases.console_api = () => [
	"log", "info", "warn", "error", "debug", "trace", "table", "group", "groupCollapsed",
	"groupEnd", "time", "timeEnd", "timeLog", "count", "countReset", "assert", "dir", "dirxml",
	"clear", "profile", "profileEnd", "timeStamp"
].filter((k) => typeof console[k] !== "function");
cases.intl_api = () => serr(() => [
	new Intl.NumberFormat("en-US").format(1234567891e-3),
	new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(5),
	new Intl.NumberFormat("en-US", { notation: "compact" }).format(12345),
	new Intl.DateTimeFormat("en-US", { timeZone: "UTC" }).format(new Date(0)),
	new Intl.DateTimeFormat(
		"en-US", { timeZone: "UTC", dateStyle: "medium", timeStyle: "short" }
	).format(new Date(0)),
	new Intl.RelativeTimeFormat("en", { numeric: "auto" }).format(-1, "day"),
	new Intl.PluralRules("en").select(1), new Intl.ListFormat("en").format(["a", "b", "c"]),
	new Intl.Collator("en").compare("a", "B"),
	typeof Intl.DateTimeFormat().resolvedOptions().timeZone
]);
cases.to_locale = () => [
	1234567891e-3.toLocaleString("en-US"), 0.256.toLocaleString("en-US", { style: "percent" }),
	(new Date(0)).toLocaleDateString("en-US", { timeZone: "UTC" }),
	(new Date(0)).toLocaleTimeString("en-US", { timeZone: "UTC" }),
	(new Date(0)).toLocaleDateString(
		"en-US",
		{ timeZone: "UTC", weekday: "long", month: "short", day: "numeric", year: "numeric" }
	),
	(new Date(0)).toLocaleString("en-GB", { timeZone: "UTC" }), "I".toLocaleLowerCase("en"),
	["b", "a", "C"].sort((a, b) => a.localeCompare(b)),
	"a".localeCompare("A", void 0, { sensitivity: "base" })
];
cases.intl_segmenter = () => serr(() => [
	...new Intl.Segmenter("en", { granularity: "word" }).segment("Hi there, you")
].filter((s) => s.isWordLike).map((s) => s.segment));
cases.regex_features = () => serr(() => [
	"aBc".replace(/(?<x>b)/i, "[$<x>]"), "a1b2".match(/(?<=[a-z])\d/g),
	[..."x1y2".matchAll(/([a-z])(\d)/g)].map((m) => m[2]), /\p{L}+/u.exec("éa1")[0],
	"2020-01".replace(/(\d+)-(\d+)/, (_, a, b) => b + a), /^.$/su.test("😀"),
	/[\p{L}--[a-z]]/v.test("é")
]);
cases.modern_js = () => serr(() => [
	[1, 2, 3].at(-1), Object.groupBy([1, 2, 3], (x) => x % 2 ? "o" : "e").o, [3, 1].toSorted(),
	"a-b".replaceAll("-", "+"), structuredClone([1]), Array.fromAsync ? "fa" : "no",
	Object.fromEntries([["a", 1]]), [1, [2, [3]]].flat(Infinity),
	(new Set([1, 2])).union(new Set([3])).size, Promise.withResolvers ? "wr" : "no",
	[1, 2, 3].findLast((x) => x < 3), "abc".at(-1), "a".isWellFormed(),
	Iterator.from([1, 2]).map((x) => x * 2).toArray(), Promise.try ? "try" : "no",
	new Uint8Array([1, 2]).toHex?.() ?? "nohex", RegExp.escape?.("a.b") ?? "noesc",
	Math.sumPrecise?.([1, 2]) ?? "nosum", Map.groupBy([1], () => 1).size
]);
cases.error_shape = async () => {
	let e;
	try {
		null.x;
	} catch (x) {
		e = x;
	}
	const d = new DOMException("m", "AbortError");
	return [
		e instanceof TypeError, typeof e.stack, d.name, d.code, d instanceof Error,
		new Error("a", { cause: 1 }).cause, new AggregateError([1], "z").errors.length,
		typeof Error.captureStackTrace, tag(d), String(d)
	];
};
cases.clipboard_event = () => {
	const d = new DataTransfer();
	d.setData("text/plain", "x");
	const e = new ClipboardEvent("copy", { clipboardData: d, bubbles: true });
	return [
		e.clipboardData?.getData("text/plain"), d.types, d.items.length, d.files.length,
		d.dropEffect
	];
};
cases.media_session = () => {
	const s = navigator.mediaSession;
	s.metadata = new MediaMetadata(
		{ title: "t", artist: "a", artwork: [{ src: "https://a/b.png" }] }
	);
	const o = [
		s.metadata.title, s.metadata.artwork.length, s.playbackState, typeof s.setActionHandler,
		typeof s.setPositionState
	];
	s.metadata = null;
	return o;
};
cases.image_load = async () => {
	const i = new Image();
	const p = new Promise((r) => {
		i.onload = () => r("load");
		i.onerror = () => r("error");
	});
	i.src = BASE + "/png";
	const a = await p;
	const j = new Image();
	const q = new Promise((r) => {
		j.onload = () => r("load");
		j.onerror = () => r("error");
	});
	j.src = BASE + "/status/404";
	return [a, i.complete, i.naturalWidth, i.naturalHeight, await q, j.naturalWidth, await err(() => {
		const k = new Image();
		k.src = BASE + "/png";
		return k.decode();
	})];
};
cases.canvas_2d = () => {
	const c = document.createElement("canvas");
	const o = [c.width, c.height];
	c.width = c.height = 4;
	const x = c.getContext("2d");
	x.fillStyle = "#f00";
	x.fillRect(0, 0, 2, 4);
	x.globalAlpha = 0.2;
	x.fillStyle = "rgb(0 0 255)";
	x.fillRect(2, 0, 2, 4);
	o.push(
		[...x.getImageData(0, 0, 1, 1).data], [...x.getImageData(3, 0, 1, 1).data], x.fillStyle,
		c.toDataURL().startsWith("data:image/png;base64,"), c.getContext("2d") === x,
		c.getContext("nope"), x.measureText("a").width > 0, x.canvas === c, x.font,
		x.globalCompositeOperation, x.isPointInPath(1, 1)
	);
	x.save();
	x.translate(1, 0);
	o.push(x.getTransform().e);
	x.restore();
	const d = x.createImageData(2, 2);
	o.push(d.data.length, new ImageData(new Uint8ClampedArray(16), 2).height);
	return o;
};
cases.canvas_blob = async () => {
	const c = document.createElement("canvas");
	c.width = c.height = 2;
	const b = await new Promise((r) => c.toBlob(r, "image/png"));
	const bm = await createImageBitmap(b);
	const o = new OffscreenCanvas(3, 3);
	o.getContext("2d").drawImage(bm, 0, 0);
	return [
		b.type, b.size > 20, bm.width, (await o.convertToBlob()).type,
		o.transferToImageBitmap().width
	];
};
cases.audio_decode = async () => {
	const n = 400;
	const b = new ArrayBuffer(44 + n * 2);
	const v = new DataView(b);
	const w = (o, s) => {
		for (let i = 0; i < s.length; i++) v.setUint8(o + i, s.charCodeAt(i));
	};
	w(0, "RIFF");
	v.setUint32(4, 36 + n * 2, true);
	w(8, "WAVEfmt ");
	v.setUint32(16, 16, true);
	v.setUint16(20, 1, true);
	v.setUint16(22, 1, true);
	v.setUint32(24, 44100, true);
	v.setUint32(28, 88200, true);
	v.setUint16(32, 2, true);
	v.setUint16(34, 16, true);
	w(36, "data");
	v.setUint32(40, n * 2, true);
	for (let i = 0; i < n; i++) v.setInt16(44 + i * 2, 16384, true);
	const x = new OfflineAudioContext(1, 100, 44100);
	const r = await x.decodeAudioData(b);
	return [
		r.length, r.numberOfChannels, r.sampleRate, Math.round(r.getChannelData(0)[200] * 100) / 100
	];
};
cases.speech_api = async () => {
	const u = new SpeechSynthesisUtterance("hi");
	return [
		u.text, u.rate, u.pitch, u.volume, u.voice, typeof speechSynthesis.speak,
		typeof speechSynthesis.cancel, Array.isArray(speechSynthesis.getVoices()),
		speechSynthesis.speaking, speechSynthesis.pending, speechSynthesis.paused
	];
};
cases.worker_blob = async () => {
	const u = URL.createObjectURL(
		new Blob(
			[
				"onmessage=(e)=>postMessage([e.data*2,typeof fetch,typeof ReadableStream,typeof DecompressionStream,typeof XMLHttpRequest,typeof document,typeof TransformStream,typeof FileReader,typeof WorkerGlobalScope,self instanceof EventTarget])"
			],
			{ type: "text/javascript" }
		)
	);
	const w = new Worker(u);
	const r = await new Promise((a) => {
		w.onmessage = (e) => a(e.data);
		w.postMessage(21);
	});
	w.terminate();
	return r;
};
cases.url_object = async () => {
	const b = new Blob(["x"]);
	const u = URL.createObjectURL(b);
	return [u.startsWith("blob:"), await (await fetch(u)).text(), URL.revokeObjectURL(u)];
};
cases.font_face = () => {
	const f = new FontFace("Conf", "url(x.woff2)", { weight: "700" });
	return [
		f.family, f.weight, f.status, typeof f.load, document.fonts.check("12px serif"),
		typeof document.fonts.add
	];
};
cases.notification_api = () => [
	typeof Notification.requestPermission, typeof Notification.permission
];
