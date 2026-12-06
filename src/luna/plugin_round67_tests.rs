//! Plugin round 67: RuleSet-level stylesheet invalidation, the remaining 63
//! Chromium CSS computed property defaults, and single-task animation restart
//! across forced layout reflows.

use serde_json::json;

use super::dom::{DomEvent, DomOverlay, DomTarget, VNode};
use super::dom_tests::{finish, overlay_until, results_until, start, tree};
use crate::ui::css_motion::{self, Clock};

fn find_vnode<'a>(nodes: &'a [VNode], pred: &dyn Fn(&VNode) -> bool) -> Option<&'a VNode> {
    for n in nodes {
        if pred(n) {
            return Some(n);
        }
        if let Some(hit) = find_vnode(&n.children, pred) {
            return Some(hit);
        }
    }
    None
}

#[test]
fn ruleset_invalidation_scopes_stylesheet_and_cssom_mutations() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const go = () => {
	if (!document.querySelector('[data-test="footer-player"]')) return setTimeout(go, 20);
	const unrelated = [];
	for (let i = 0; i < 60; i++) {
		const p = document.createElement("p");
		p.className = "unrel";
		document.body.append(p);
		unrelated.push(p);
	}
	const box = document.createElement("div");
	box.innerHTML = '<span id="byid" class="hit">a</span><em class="cls">b</em><i data-tag="v">c</i>';
	document.body.append(box);
	const shHost = document.createElement("div");
	shHost.className = "sh-host";
	const slotChild = document.createElement("b");
	slotChild.className = "slotted-b";
	shHost.append(slotChild);
	const sr = shHost.attachShadow({ mode: "open" });
	sr.innerHTML = '<style>.in-sh { color: rgb(1, 1, 1); }</style><slot></slot><span class="in-sh" part="p1">s</span>';
	document.body.append(shHost);
	D.flush();

	const warm = () => {
		for (const p of unrelated) getComputedStyle(p).color;
		getComputedStyle(document.documentElement).getPropertyValue("--root-v");
		for (const e of box.children) getComputedStyle(e).color;
		getComputedStyle(shHost).color;
		getComputedStyle(slotChild).color;
		getComputedStyle(sr.querySelector(".in-sh")).color;
	};
	warm();

	let resets0 = D.cascadeResets ?? 0;
	let runs0 = D.cascadeRuns ?? 0;

	// 1. Insert connected <style> targeting #byid and .cls
	const s1 = document.createElement("style");
	s1.textContent = "#byid { color: rgb(10, 20, 30); } .cls { color: rgb(40, 50, 60); }";
	document.head.append(s1);
	warm();
	const step1 = {
		resets: (D.cascadeResets ?? 0) - resets0,
		runs: (D.cascadeRuns ?? 0) - runs0,
		id: getComputedStyle(box.querySelector("#byid")).color,
		cls: getComputedStyle(box.querySelector(".cls")).color,
	};

	// 2. CSSOM insertRule, selectorText, style mutation, deleteRule
	resets0 = D.cascadeResets ?? 0;
	runs0 = D.cascadeRuns ?? 0;
	const sh1 = s1.sheet;
	sh1.insertRule('[data-tag="v"] { color: rgb(70, 80, 90); }', sh1.cssRules.length);
	warm();
	const attrColor1 = getComputedStyle(box.querySelector("[data-tag]")).color;
	sh1.cssRules[1].style.color = "rgb(11, 22, 33)";
	warm();
	const clsColor2 = getComputedStyle(box.querySelector(".cls")).color;
	sh1.cssRules[2].selectorText = '[data-tag="nope"]';
	warm();
	const attrColor2 = getComputedStyle(box.querySelector("[data-tag]")).color;
	sh1.deleteRule(0);
	warm();
	const idColorAfterDelete = getComputedStyle(box.querySelector("#byid")).color;
	const step2 = {
		resets: (D.cascadeResets ?? 0) - resets0,
		runs: (D.cascadeRuns ?? 0) - runs0,
		attrColor1,
		clsColor2,
		attrColor2,
		idColorAfterDelete,
	};

	// 3. <style>.textContent, Text node CharacterData.data, disabled toggle, and replaceSync on adoptedStyleSheets
	resets0 = D.cascadeResets ?? 0;
	runs0 = D.cascadeRuns ?? 0;
	s1.textContent = ".cls { color: rgb(100, 101, 102); }";
	warm();
	const clsText = getComputedStyle(box.querySelector(".cls")).color;
	s1.firstChild.data = ".cls { color: rgb(103, 104, 105); }";
	warm();
	const clsData = getComputedStyle(box.querySelector(".cls")).color;
	sh1.disabled = true;
	warm();
	const clsDisabled = getComputedStyle(box.querySelector(".cls")).color;
	sh1.disabled = false;
	const adopted = new CSSStyleSheet();
	adopted.replaceSync(":root { --root-v: 42px; }");
	document.adoptedStyleSheets = [adopted];
	warm();
	const rootV = getComputedStyle(document.documentElement).getPropertyValue("--root-v").trim();
	adopted.replaceSync("#byid { color: rgb(9, 8, 7); }");
	warm();
	const idAdopted = getComputedStyle(box.querySelector("#byid")).color;
	const step3 = {
		resets: (D.cascadeResets ?? 0) - resets0,
		runs: (D.cascadeRuns ?? 0) - runs0,
		clsText,
		clsData,
		clsDisabled,
		rootV,
		idAdopted,
	};

	// 4. Shadow DOM <style>, adoptedStyleSheets, :host, ::slotted, ::part
	resets0 = D.cascadeResets ?? 0;
	runs0 = D.cascadeRuns ?? 0;
	const shAdopted = new CSSStyleSheet();
	shAdopted.replaceSync(":host(.sh-host) { color: rgb(1, 2, 3); } ::slotted(.slotted-b) { color: rgb(4, 5, 6); }");
	sr.adoptedStyleSheets = [shAdopted];
	const outerPart = document.createElement("style");
	outerPart.textContent = ".sh-host::part(p1) { color: rgb(7, 8, 9); }";
	document.head.append(outerPart);
	warm();
	const step4 = {
		resets: (D.cascadeResets ?? 0) - resets0,
		runs: (D.cascadeRuns ?? 0) - runs0,
		hostColor: getComputedStyle(shHost).color,
		slottedColor: getComputedStyle(slotChild).color,
		partColor: getComputedStyle(sr.querySelector(".in-sh")).color,
	};

	// 4b. Ancestor-scoped universal rule (#scoped > *) and multi-branch :is()
	box.id = "scopedBox";
	warm();
	resets0 = D.cascadeResets ?? 0;
	runs0 = D.cascadeRuns ?? 0;
	const scopedUniv = document.createElement("style");
	scopedUniv.textContent = "#scopedBox > * { opacity: 0.4; } :is(.hit, .cls) { z-index: 9; }";
	document.head.append(scopedUniv);
	warm();
	const step4b = {
		resets: (D.cascadeResets ?? 0) - resets0,
		runs: (D.cascadeRuns ?? 0) - runs0,
		op: getComputedStyle(box.querySelector(".cls")).opacity,
		z: getComputedStyle(box.querySelector(".cls")).zIndex,
	};
	scopedUniv.remove();
	warm();

	// 5. Fallback full reset for universal rule (*) and @property registration
	resets0 = D.cascadeResets ?? 0;
	const univ = document.createElement("style");
	univ.textContent = "* { outline-offset: 2px; }";
	document.head.append(univ);
	warm();
	const univResets = (D.cascadeResets ?? 0) - resets0;
	univ.remove();
	warm();
	resets0 = D.cascadeResets ?? 0;
	const prop = document.createElement("style");
	prop.textContent = '@property --dyn-p { syntax: "<number>"; inherits: false; initial-value: 1; }';
	document.head.append(prop);
	warm();
	const propResets = (D.cascadeResets ?? 0) - resets0;

	R.step1 = step1;
	R.step2 = step2;
	R.step3 = step3;
	R.step4 = step4;
	R.step4b = step4b;
	R.univResets = univResets;
	R.propResets = propResets;
	R.done = true;
};
go();
"##,
    );
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 30, |r| r["done"] == json!(true));
    assert_eq!(r["step1"]["resets"], json!(0), "{r}");
    assert!(r["step1"]["runs"].as_u64().unwrap() < 10, "{r}");
    assert_eq!(r["step1"]["id"], json!("rgb(10, 20, 30)"), "{r}");
    assert_eq!(r["step1"]["cls"], json!("rgb(40, 50, 60)"), "{r}");

    assert_eq!(r["step2"]["resets"], json!(0), "{r}");
    assert!(r["step2"]["runs"].as_u64().unwrap() < 20, "{r}");
    assert_eq!(r["step2"]["attrColor1"], json!("rgb(70, 80, 90)"), "{r}");
    assert_eq!(r["step2"]["clsColor2"], json!("rgb(11, 22, 33)"), "{r}");
    assert_eq!(r["step2"]["attrColor2"], json!("rgb(255, 255, 255)"), "{r}");
    assert_eq!(
        r["step2"]["idColorAfterDelete"],
        json!("rgb(255, 255, 255)"),
        "{r}"
    );

    assert_eq!(r["step3"]["resets"], json!(0), "{r}");
    assert!(r["step3"]["runs"].as_u64().unwrap() < 25, "{r}");
    assert_eq!(r["step3"]["clsText"], json!("rgb(100, 101, 102)"), "{r}");
    assert_eq!(r["step3"]["clsData"], json!("rgb(103, 104, 105)"), "{r}");
    assert_eq!(
        r["step3"]["clsDisabled"],
        json!("rgb(255, 255, 255)"),
        "{r}"
    );
    assert_eq!(r["step3"]["rootV"], json!("42px"), "{r}");
    assert_eq!(r["step3"]["idAdopted"], json!("rgb(9, 8, 7)"), "{r}");

    assert_eq!(r["step4"]["resets"], json!(0), "{r}");
    assert!(r["step4"]["runs"].as_u64().unwrap() < 15, "{r}");
    assert_eq!(r["step4"]["hostColor"], json!("rgb(1, 2, 3)"), "{r}");
    assert_eq!(r["step4"]["slottedColor"], json!("rgb(4, 5, 6)"), "{r}");
    assert_eq!(r["step4"]["partColor"], json!("rgb(7, 8, 9)"), "{r}");

    assert_eq!(r["step4b"]["resets"], json!(0), "{r}");
    assert!(r["step4b"]["runs"].as_u64().unwrap() < 10, "{r}");
    assert_eq!(r["step4b"]["op"], json!("0.4"), "{r}");
    assert_eq!(r["step4b"]["z"], json!("9"), "{r}");

    assert_eq!(r["univResets"], json!(1), "{r}");
    assert_eq!(r["propResets"], json!(1), "{r}");
    finish(luna, dir);
}

#[test]
fn kept_cascades_equal_fresh_ones_after_stylesheet_and_shadow_mutations() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
let seed = 67;
const rnd = (n) => {
	seed = (seed * 1103515245 + 12345) % 2147483648;
	return seed % n;
};
const TAGS = ["div", "span", "b", "i", "p"];
const CLS = ["a", "b", "c", "x"];
const IDS = ["i1", "i2", ""];
const make = () => {
	const e = document.createElement(TAGS[rnd(TAGS.length)]);
	for (const c of CLS) if (rnd(3) === 0) e.classList.add(c);
	const id = IDS[rnd(IDS.length)];
	if (id) e.id = id;
	if (rnd(3) === 0) e.setAttribute("data-k", String(rnd(3)));
	return e;
};
const root = document.createElement("div");
root.className = "t";
document.body.append(root);
const shHost = document.createElement("div");
shHost.className = "sh";
const slottedEl = document.createElement("span");
slottedEl.className = "a";
shHost.append(slottedEl);
const sr = shHost.attachShadow({ mode: "open" });
const srBox = document.createElement("div");
srBox.innerHTML = '<span class="a" part="p">x</span><b class="b">y</b>';
const srStyle = document.createElement("style");
srStyle.textContent = ".a { color: rgb(1, 1, 1); }";
sr.append(srStyle, document.createElement("slot"), srBox);
root.append(shHost);

for (let i = 0; i < 45; i++) {
	const all = [root, ...root.querySelectorAll("*")];
	all[rnd(all.length)].append(make());
}
const sMain = document.createElement("style");
sMain.textContent = ".t .a { color: rgb(2, 0, 0); } #i1 { opacity: 0.7; }";
document.head.append(sMain);
const extraSheets = [];
const adoptedDoc = new CSSStyleSheet();
document.adoptedStyleSheets = [adoptedDoc];
const adoptedSh = new CSSStyleSheet();
sr.adoptedStyleSheets = [adoptedSh];

const allEls = () => [document.documentElement, root, ...root.querySelectorAll("*"), ...sr.querySelectorAll("*")];
const show = (m) => (m ? JSON.stringify([...m]) : "null");
let checks = 0;
let differ = 0;
const check = (step) => {
	for (const e of allEls()) {
		checks++;
		const kept = show(D.cascadeOf(e, false));
		const fresh = show(D.cascadeOf(e, true));
		if (kept !== fresh) {
			differ++;
			R.first ??= `step ${step}: <${e.localName} class="${e.className}"> kept ${kept}, fresh ${fresh}`;
		}
	}
};
check(-1);
const resets0 = D.cascadeResets ?? 0;

const SELS = [".a", ".b", ".c", "#i1", "#i2", "span", "b", "[data-k='1']", ".t > .a", ":root", ".a + .b", "div.x > span"];
const SHADOW_SELS = [".a", ".b", ":host(.sh)", "::slotted(.a)", "::part(p)"];
for (let step = 0; step < 260; step++) {
	const op = rnd(12);
	if (op === 0) {
		const s = document.createElement("style");
		s.textContent = `${SELS[rnd(SELS.length)]} { color: rgb(${rnd(200)}, ${rnd(200)}, ${rnd(200)}); }`;
		document.head.append(s);
		extraSheets.push(s);
	} else if (op === 1 && extraSheets.length) {
		const idx = rnd(extraSheets.length);
		extraSheets.splice(idx, 1)[0].remove();
	} else if (op === 2) {
		sMain.textContent = `${SELS[rnd(SELS.length)]} { background-color: rgb(${rnd(200)}, 1, 2); } ${SELS[rnd(SELS.length)]} { z-index: ${rnd(10)}; }`;
	} else if (op === 3 && sMain.firstChild) {
		sMain.firstChild.data = `${SELS[rnd(SELS.length)]} { opacity: 0.${rnd(9) + 1}; }`;
	} else if (op === 4) {
		const sh = sMain.sheet;
		if (rnd(2) === 0 || !sh.cssRules.length) {
			sh.insertRule(`${SELS[rnd(SELS.length)]} { font-size: ${10 + rnd(10)}px; }`, rnd(sh.cssRules.length + 1));
		} else {
			sh.deleteRule(rnd(sh.cssRules.length));
		}
	} else if (op === 5 && sMain.sheet.cssRules.length) {
		const r = sMain.sheet.cssRules[rnd(sMain.sheet.cssRules.length)];
		if (r.type === 1) {
			if (rnd(2)) r.selectorText = SELS[rnd(SELS.length)];
			else r.style.color = `rgb(${rnd(250)}, 3, 4)`;
		}
	} else if (op === 6) {
		sMain.sheet.disabled = !sMain.sheet.disabled;
	} else if (op === 7) {
		adoptedDoc.replaceSync(`${SELS[rnd(SELS.length)]} { margin-left: ${rnd(20)}px; }`);
	} else if (op === 8) {
		if (rnd(2)) srStyle.textContent = `${SHADOW_SELS[rnd(SHADOW_SELS.length)]} { color: rgb(${rnd(200)}, 9, 9); }`;
		else adoptedSh.replaceSync(`${SHADOW_SELS[rnd(SHADOW_SELS.length)]} { padding-top: ${rnd(10)}px; }`);
	} else if (op === 9) {
		const list = [...root.querySelectorAll("*")].filter((e) => e !== shHost && e !== slottedEl);
		if (list.length) list[rnd(list.length)].classList.toggle(CLS[rnd(CLS.length)]);
	} else if (op === 10) {
		const list = [...root.querySelectorAll("*")].filter((e) => e !== shHost && e !== slottedEl);
		if (list.length && rnd(2)) {
			list[rnd(list.length)].append(make());
		} else if (list.length > 10) {
			const victim = list[rnd(list.length)];
			if (victim !== shHost && !victim.contains(shHost)) victim.remove();
		}
	} else if (op === 11) {
		shHost.classList.toggle("x");
		slottedEl.classList.toggle("b");
	}
	check(step);
	if (step % 15 === 14) await new Promise((r) => setTimeout(r, 0));
}
R.checks = checks;
R.differ = differ;
R.resets = (D.cascadeResets ?? 0) - resets0;
R.done = true;
"##,
    );
    let r = results_until(&luna, &dir, 60, |r| r["done"] == json!(true));
    assert!(r["checks"].as_u64().unwrap() > 10_000, "{r}");
    assert_eq!(r["differ"], json!(0), "{r}");
    assert_eq!(r["resets"], json!(0), "{r}");
    finish(luna, dir);
}

#[test]
fn remaining_chromium_css_computed_defaults_and_shorthands() {
    let (luna, _host, dir) = start(
        r##"
const parent = document.createElement("div");
const child = document.createElement("span");
parent.append(child);
document.body.append(parent);
const cs = getComputedStyle(child);

const EXPECTED = [
	// 55 non-inherited
	["animation-trigger", "none"],
	["border-shape", "none"],
	["column-height", "auto"],
	["column-rule-break", "normal"],
	["column-rule-inset-cap-end", "0px"],
	["column-rule-inset-cap-start", "0px"],
	["column-rule-inset-junction-end", "0px"],
	["column-rule-inset-junction-start", "0px"],
	["column-rule-visibility-items", "normal"],
	["column-wrap", "auto"],
	["corner-bottom-left-shape", "superellipse(1)"],
	["corner-bottom-right-shape", "superellipse(1)"],
	["corner-end-end-shape", "superellipse(1)"],
	["corner-end-start-shape", "superellipse(1)"],
	["corner-start-end-shape", "superellipse(1)"],
	["corner-start-start-shape", "superellipse(1)"],
	["corner-top-left-shape", "superellipse(1)"],
	["corner-top-right-shape", "superellipse(1)"],
	["flex-line-count", "1"],
	["frame-sizing", "auto"],
	["inset-block-end", "auto"],
	["inset-block-start", "auto"],
	["inset-inline-end", "auto"],
	["inset-inline-start", "auto"],
	["interest-delay-end", "normal"],
	["interest-delay-start", "normal"],
	["margin-trim", "none"],
	["min-block-size", "0px"],
	["min-height", "0px"],
	["min-inline-size", "0px"],
	["min-width", "0px"],
	["row-rule-break", "normal"],
	["row-rule-inset-cap-end", "0px"],
	["row-rule-inset-cap-start", "0px"],
	["row-rule-inset-junction-end", "0px"],
	["row-rule-inset-junction-start", "0px"],
	["row-rule-style", "none"],
	["row-rule-visibility-items", "normal"],
	["row-rule-width", "3px"],
	["rule-overlap", "row-over-column"],
	["scroll-axis-lock", "auto"],
	["scroll-initial-target", "none"],
	["scroll-marker-group", "none"],
	["scroll-target-group", "none"],
	["text-box-trim", "none"],
	["text-decoration-inset", "0px"],
	["timeline-trigger-activation-range-end", "normal"],
	["timeline-trigger-activation-range-start", "normal"],
	["timeline-trigger-active-range-end", "auto"],
	["timeline-trigger-active-range-start", "auto"],
	["timeline-trigger-name", "none"],
	["timeline-trigger-source", "auto"],
	["trigger-scope", "none"],
	["view-transition-scope", "none"],
	["window-drag", "none"],
	// 8 inherited
	["caret-animation", "auto"],
	["caret-shape", "auto"],
	["dynamic-range-limit", "no-limit"],
	["font-variant", "normal"],
	["interactivity", "auto"],
	["ruby-overhang", "auto"],
	["text-box-edge", "auto"],
	["text-fit", "none"],
];

const mismatches = [];
for (const [k, v] of EXPECTED) {
	const got = cs.getPropertyValue(k);
	if (got !== v) mismatches.push(`${k}: got=${JSON.stringify(got)} want=${JSON.stringify(v)}`);
}

// Inherited vs non-inherited check
parent.style.setProperty("caret-shape", "block");
parent.style.setProperty("interactivity", "inert");
parent.style.setProperty("min-width", "120px");
R.inherited = [cs.getPropertyValue("caret-shape"), cs.getPropertyValue("interactivity"), cs.getPropertyValue("min-width")];

// Shorthand non-reset vs reset checks
const sh = document.createElement("div");
document.body.append(sh);
sh.style.cssText = "border: 1px solid red; flex: 1; text-decoration: underline; column-rule: 2px solid red; row-rule: 2px solid blue;";
const shCs = getComputedStyle(sh);
R.notReset = [
	shCs.getPropertyValue("border-shape"),
	shCs.getPropertyValue("flex-line-count"),
	shCs.getPropertyValue("text-decoration-inset"),
	shCs.getPropertyValue("column-rule-break"),
	shCs.getPropertyValue("column-rule-visibility-items"),
	shCs.getPropertyValue("column-rule-inset-cap-start"),
	shCs.getPropertyValue("row-rule-break"),
	shCs.getPropertyValue("row-rule-visibility-items"),
	shCs.getPropertyValue("row-rule-inset-junction-end"),
];

sh.style.cssText = "inset: 5px; corner-shape: round; text-box: trim-both cap alphabetic; font-variant-caps: small-caps;";
const sh2 = getComputedStyle(sh);
R.covered = [
	sh2.getPropertyValue("inset-block-start"),
	sh2.getPropertyValue("corner-top-left-shape"),
	sh2.getPropertyValue("corner-end-end-shape"),
	sh2.getPropertyValue("text-box-trim"),
	sh2.getPropertyValue("text-box-edge"),
	sh2.getPropertyValue("font-variant"),
];
R.mismatches = mismatches;
R.done = true;
"##,
    );
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["mismatches"], json!([]), "{r}");
    assert_eq!(r["inherited"], json!(["block", "inert", "0px"]), "{r}");
    assert_eq!(
        r["notReset"],
        json!([
            "none", "1", "0px", "normal", "normal", "0px", "normal", "normal", "0px"
        ]),
        "{r}"
    );
    assert_eq!(r["covered"], json!(["", "", "", "", "", ""]), "{r}");
    finish(luna, dir);
}

#[test]
fn single_task_animation_restart_via_reflow_updates_anim_gen_and_motion() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `
@keyframes shoot { from { opacity: 0; } to { opacity: 1; } }
.star { animation: shoot 1s linear; animation-delay: 0.5s; }
`;
document.head.append(st);
const star = document.createElement("span");
star.id = "star";
star.className = "star";
star.addEventListener("animationstart", () => {});
star.addEventListener("animationend", () => {});
let step = 0;
star.addEventListener("click", () => {
	step++;
	if (step === 1) {
		star.style.animation = "none";
		star.style.animation = "shoot 2s linear";
	} else if (step === 2) {
		star.style.animation = "none";
		void star.offsetWidth;
		star.style.animation = "";
		star.style.setProperty("animation-duration", "2.5s", "important");
	} else if (step === 3) {
		star.style.animation = "none";
		void getComputedStyle(star).animationName;
		star.style.animation = "shoot 3s linear";
	}
	D.flush();
	R.step = step;
});
document.body.append(star);
D.flush();
"##,
    );
    luna.sync_dom(tree());

    let find_star = |o: &DomOverlay| {
        o.injected
            .iter()
            .find_map(|g| {
                find_vnode(&g.nodes, &|n| {
                    n.attrs.iter().any(|(k, v)| k == "id" && v == "star")
                })
            })
            .cloned()
    };

    let ov1 = overlay_until(&luna, 15, |o| find_star(o).is_some());
    let s1 = find_star(&ov1).unwrap();
    assert_eq!(s1.anim_gen, 0, "{s1:?}");

    let click_star = |want_step: u64| {
        luna.dom_event(DomEvent {
            target: DomTarget::Node(s1.id),
            kind: "click".into(),
            data: json!({ "clientX": 1, "clientY": 1 }),
        });
        results_until(&luna, &dir, 15, |r| r["step"] == json!(want_step));
    };

    // Step 1: Without reflow in the same JS task, anim_gen does NOT advance.
    click_star(1);
    let ov2 = overlay_until(&luna, 15, |o| {
        o.version > ov1.version
            && find_star(o)
                .and_then(|n| n.style.animation)
                .is_some_and(|a| a.starts_with("shoot 2 "))
    });
    let s2 = find_star(&ov2).unwrap();
    assert_eq!(s2.anim_gen, 0, "{s2:?}");

    // Step 2: With offsetWidth reflow (`animation: none` -> `offsetWidth` -> restore + !important duration), anim_gen increments!
    click_star(2);
    let ov3 = overlay_until(&luna, 15, |o| {
        o.version > ov2.version && find_star(o).is_some_and(|n| n.anim_gen == 1)
    });
    let s3 = find_star(&ov3).unwrap();
    assert_eq!(s3.anim_gen, 1, "{s3:?}");
    assert_eq!(
        s3.style.animation.as_deref(),
        Some("shoot 2.5 0.5 1 normal linear running none"),
        "{s3:?}"
    );

    // Step 3: Reading getComputedStyle during `animation: none` also acts as reflow and increments anim_gen again.
    click_star(3);
    let ov4 = overlay_until(&luna, 15, |o| {
        o.version > ov3.version && find_star(o).is_some_and(|n| n.anim_gen == 2)
    });
    let s4 = find_star(&ov4).unwrap();
    assert_eq!(s4.anim_gen, 2, "{s4:?}");

    // Verify css_motion::Clock reset for the restarted animation.
    let anims3 = css_motion::animations(&s3.style);
    assert_eq!(anims3.len(), 1);
    let mut clock = Clock::default();
    assert_eq!(clock.elapsed(&anims3, 10.0, false), vec![0.0]);
    let t = clock.elapsed(&anims3, 11.2, false);
    assert_eq!(t.len(), 1);
    assert!((t[0] - 1.2).abs() < 1e-9, "{t:?}");
    clock.reset();
    assert_eq!(clock.elapsed(&anims3, 11.2, false), vec![0.0]);

    finish(luna, dir);
}

#[test]
fn media_session_prototype_and_context_menu_hide_work() {
    let (luna, _host, dir) = start(
        r##"
import { ContextMenu } from "@luna/lib";
const desc = Object.getOwnPropertyDescriptor(MediaSession.prototype, "metadata");
const seen = [];
Object.defineProperty(MediaSession.prototype, "metadata", {
	...desc,
	set(v) {
		if (v) {
			v = new MediaMetadata({
				title: v.title,
				artist: v.artist,
				album: v.album,
				artwork: (v.artwork ?? []).map((a) => ({ ...a, src: "https://override.test/img.jpg" })),
			});
		}
		seen.push(v?.artwork?.[0]?.src ?? null);
		desc.set.call(this, v);
	},
});
navigator.mediaSession.metadata = new MediaMetadata({
	title: "T",
	artist: "A",
	artwork: [{ src: "https://resources.tidal.com/images/a/b/c/d/e/640x640.jpg" }],
});
R.metaSrc = navigator.mediaSession.metadata?.artwork?.[0]?.src ?? null;
R.seen = seen;
const u = new Set();
const btn = ContextMenu.addButton(u);
btn.text = "Demo";
R.hasHide = typeof btn.hide === "function";
btn.hide();
R.done = true;
"##,
    );
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["metaSrc"], json!("https://override.test/img.jpg"), "{r}");
    assert_eq!(r["seen"], json!(["https://override.test/img.jpg"]), "{r}");
    assert_eq!(r["hasHide"], json!(true), "{r}");
    finish(luna, dir);
}

#[test]
fn document_adopted_stylesheets_and_sheet_attrs_invalidate_immediately() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const go = () => {
	if (!document.querySelector('[data-test="footer-player"]')) return setTimeout(go, 20);
	const base = document.createElement("style");
	base.textContent = ".r67base { color: red; }";
	document.head.append(base);
	const el = document.createElement("div");
	el.id = "adp";
	const un = document.createElement("span");
	un.className = "unrel67";
	document.body.append(el, un);

	// Warm indexAt and memo cache
	R.initColor = getComputedStyle(el).color;
	getComputedStyle(un).color;
	let resets0 = D.cascadeResets ?? 0;

	// Bug #1: Document.prototype.adoptedStyleSheets setter
	const sh = new CSSStyleSheet();
	sh.replaceSync("#adp { color: rgb(12, 34, 56); }");
	document.adoptedStyleSheets = [sh];
	R.adoptedOn = getComputedStyle(el).color;
	document.adoptedStyleSheets = [];
	R.adoptedOff = getComputedStyle(el).color;
	R.adoptedResets = (D.cascadeResets ?? 0) - resets0;

	// Bug #2: <style> media and <link> media/rel/href attrChanged
	resets0 = D.cascadeResets ?? 0;
	const st = document.createElement("style");
	st.setAttribute("media", "not all");
	st.textContent = "#adp { color: rgb(90, 80, 70); }";
	document.head.append(st);
	R.mediaOff = getComputedStyle(el).color;
	st.setAttribute("media", "screen");
	R.mediaOn = getComputedStyle(el).color;
	st.setAttribute("media", "print");
	R.mediaPrint = getComputedStyle(el).color;

	const lnk = document.createElement("link");
	lnk.setAttribute("rel", "stylesheet");
	lnk.setAttribute("href", "https://example.test/a.css");
	lnk.setAttribute("media", "screen");
	document.head.append(lnk);
	const v0 = D.cssVersion();
	lnk.setAttribute("media", "print");
	const v1 = D.cssVersion();
	lnk.setAttribute("href", "https://example.test/b.css");
	const v2 = D.cssVersion();
	lnk.setAttribute("rel", "preload");
	const v3 = D.cssVersion();
	R.linkCssVers = [v1 > v0, v2 > v1, v3 > v2];
	R.attrResets = (D.cascadeResets ?? 0) - resets0;
	R.done = true;
};
go();
"##,
    );
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["adoptedOn"], json!("rgb(12, 34, 56)"), "{r}");
    assert_eq!(r["adoptedOff"], r["initColor"], "{r}");
    assert_eq!(r["adoptedResets"], json!(0), "{r}");
    assert_eq!(r["mediaOff"], r["initColor"], "{r}");
    assert_eq!(r["mediaOn"], json!("rgb(90, 80, 70)"), "{r}");
    assert_eq!(r["mediaPrint"], r["initColor"], "{r}");
    assert_eq!(r["linkCssVers"], json!([true, true, true]), "{r}");
    assert_eq!(r["attrResets"], json!(0), "{r}");
    finish(luna, dir);
}

#[test]
fn character_data_empty_transitions_and_style_text_reset_after_insert_rule() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const go = () => {
	if (!document.querySelector('[data-test="footer-player"]')) return setTimeout(go, 20);
	const st = document.createElement("style");
	st.textContent = ".box67:empty { color: rgb(1, 2, 3); } .a67 { color: rgb(10, 20, 30); }";
	document.head.append(st);

	const box = document.createElement("div");
	box.className = "box67";
	const txt = document.createTextNode("");
	box.append(txt);
	const aEl = document.createElement("span");
	aEl.className = "a67";
	const bEl = document.createElement("span");
	bEl.className = "b67";
	document.body.append(box, aEl, bEl);

	// Warm cascades
	const emptyInit = getComputedStyle(box).color;
	getComputedStyle(aEl).color;
	const bInit = getComputedStyle(bEl).color;
	const resets0 = D.cascadeResets ?? 0;

	// Bug #4: CharacterData.data transitions "" <-> non-empty
	txt.data = "hello";
	const emptyNonEmpty = getComputedStyle(box).color;
	txt.data = "";
	const emptyBack = getComputedStyle(box).color;
	const emptyResets = (D.cascadeResets ?? 0) - resets0;

	// Bug #5: insertRule followed by resetting textContent (via "" or directly)
	st.sheet.insertRule(".b67 { color: rgb(40, 50, 60); }", st.sheet.cssRules.length);
	const bInserted = getComputedStyle(bEl).color;
	// Direct reset to exact original text
	st.textContent = ".box67:empty { color: rgb(1, 2, 3); } .a67 { color: rgb(10, 20, 30); }";
	const bAfterDirect = getComputedStyle(bEl).color;
	// Clear then restore to original text
	st.sheet.insertRule(".b67 { color: rgb(70, 80, 90); }", st.sheet.cssRules.length);
	const bInserted2 = getComputedStyle(bEl).color;
	st.textContent = "";
	st.textContent = ".box67:empty { color: rgb(1, 2, 3); } .a67 { color: rgb(10, 20, 30); }";
	const bAfterClearRestore = getComputedStyle(bEl).color;

	R.emptyInit = emptyInit;
	R.emptyNonEmpty = emptyNonEmpty;
	R.emptyBack = emptyBack;
	R.emptyResets = emptyResets;
	R.bInit = bInit;
	R.bInserted = bInserted;
	R.bAfterDirect = bAfterDirect;
	R.bInserted2 = bInserted2;
	R.bAfterClearRestore = bAfterClearRestore;
	R.done = true;
};
go();
"##,
    );
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["emptyInit"], json!("rgb(1, 2, 3)"), "{r}");
    assert_ne!(r["emptyNonEmpty"], json!("rgb(1, 2, 3)"), "{r}");
    assert_eq!(r["emptyBack"], json!("rgb(1, 2, 3)"), "{r}");
    assert_eq!(r["emptyResets"], json!(0), "{r}");
    assert_eq!(r["bInserted"], json!("rgb(40, 50, 60)"), "{r}");
    assert_eq!(r["bAfterDirect"], r["bInit"], "{r}");
    assert_eq!(r["bInserted2"], json!("rgb(70, 80, 90)"), "{r}");
    assert_eq!(r["bAfterClearRestore"], r["bInit"], "{r}");
    finish(luna, dir);
}

#[test]
fn computed_defaults_not_clobbered_and_url_content_trailing_space() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `
@keyframes spin67 { from { opacity: 0; } to { opacity: 1; } }
#x67::before { content: url("a)b.png" ) "label"; }
`;
document.head.append(st);

const el = document.createElement("div");
el.id = "x67";
el.style.cssText = "font-size: 14px; margin: 10px; animation: spin67 1s linear;";
document.body.append(el);
D.flush();

const cs = getComputedStyle(el);
R.fontSizeAdjust = cs.fontSizeAdjust;
R.marginTrim = cs.marginTrim;
R.animationTrigger = cs.animationTrigger;
R.done = true;
"##,
    );
    luna.sync_dom(tree());
    let r = results_until(&luna, &dir, 15, |r| r["done"] == json!(true));
    assert_eq!(r["fontSizeAdjust"], json!("none"), "{r}");
    assert_eq!(r["marginTrim"], json!("none"), "{r}");
    assert_eq!(r["animationTrigger"], json!("none"), "{r}");
    let ov = overlay_until(&luna, 15, |o| {
        o.injected.iter().any(|g| {
            find_vnode(&g.nodes, &|n| {
                n.attrs.iter().any(|(k, v)| k == "id" && v == "x67")
            })
            .is_some()
        })
    });
    let x = ov
        .injected
        .iter()
        .find_map(|g| {
            find_vnode(&g.nodes, &|n| {
                n.attrs.iter().any(|(k, v)| k == "id" && v == "x67")
            })
        })
        .unwrap();
    let before = x
        .children
        .iter()
        .find(|c| c.tag == "::before")
        .expect("::before child");
    assert_eq!(
        before.children.first().and_then(|c| c.text.as_deref()),
        Some("label"),
        "{before:?}"
    );
    finish(luna, dir);
}
