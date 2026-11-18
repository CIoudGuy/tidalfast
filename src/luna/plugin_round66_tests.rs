//! Plugin round 66: what made-up plugins show the generic layer did
//! slower than Chromium with many plugins at once.

use serde_json::json;

use super::dom::{DomEvent, DomOverlay, DomTarget};
use super::dom_tests::{finish, overlay_until, results_until, start, tree};

/// A plugin that changes the page at random, one step per click: plugin
/// elements added, moved, removed, restyled, rewritten, listened to, next
/// to the app's elements and inside them; the app's own classes, styles
/// and attributes; the page's variables and rules. `WHOLE` makes the
/// runtime send every overlay whole.
const RANDOM_PAGE: &str = r##"
const D = globalThis.__lunaTestDom;
D.wholeOverlays = WHOLE;
let seed = 66;
const rnd = (n) => {
	seed = (seed * 48271) % 2147483647;
	return seed % n;
};
const pick = (list) => list[rnd(list.length)];
const sheet = document.createElement("style");
document.head.append(sheet);
const rules = [];
const mine = [];
const apps = () => [...document.querySelectorAll("#wimp *")].filter((e) => e._hostKey !== undefined);
const TAGS = ["div", "span", "button", "img", "input", "svg", "p"];
const make = () => {
	const tag = pick(TAGS);
	const e = tag === "svg" ? document.createElementNS("http://www.w3.org/2000/svg", "svg") : document.createElement(tag);
	e.setAttribute("class", `r66 c${rnd(5)}`);
	if (tag === "img") e.setAttribute("src", `x${rnd(9)}.png`);
	if (tag === "svg") e.innerHTML = `<rect width="${rnd(20)}" height="4" fill="var(--r66-${rnd(3)}, red)"/>`;
	if (tag !== "img" && tag !== "input" && tag !== "svg") e.textContent = `t${rnd(100)}`;
	mine.push(e);
	return e;
};
const live = () => mine.filter((e) => e.isConnected);
const OPS = [
	() => document.body.append(make()),
	() => pick(apps()).append(make()),
	() => {
		const a = pick(apps());
		a.parentNode?.insertBefore(make(), a);
	},
	() => {
		const a = pick(apps());
		a.after(make());
	},
	() => {
		const p = pick(live());
		if (p && !/^(img|input|svg)$/.test(p.localName)) p.append(make());
	},
	() => pick(live())?.remove(),
	() => pick(live())?.setAttribute("class", `r66 c${rnd(5)}`),
	() => {
		const e = pick(live());
		if (e) e.style.cssText = `color: rgb(${rnd(255)}, 0, 0); width: ${rnd(90)}px`;
	},
	() => {
		const e = pick(live());
		if (e && !/^(img|input|svg)$/.test(e.localName)) e.textContent = `w${rnd(100)}`;
	},
	() => pick(live())?.addEventListener(pick(["click", "mouseover", "keydown"]), () => {}),
	() => pick(apps()).classList.toggle(`r66a${rnd(3)}`),
	() => {
		const a = pick(apps());
		a.style.opacity = String(rnd(10) / 10);
	},
	() => pick(apps()).setAttribute("data-r66", String(rnd(4))),
	() => {
		const a = pick(apps());
		a.removeAttribute("style");
		a.removeAttribute("data-r66");
		for (let i = 0; i < 3; i++) a.classList.remove(`r66a${i}`);
	},
	() => {
		rules.push(pick([
			`:root { --r66-${rnd(3)}: rgb(0, ${rnd(255)}, 0) }`,
			`.c${rnd(5)} { color: var(--r66-${rnd(3)}); padding: ${rnd(9)}px }`,
			`.r66a${rnd(3)} { background: rgb(${rnd(255)}, 1, 1) }`,
			`[data-r66="${rnd(4)}"] { display: none }`,
			`.c${rnd(5)} { position: fixed; top: ${rnd(50)}px }`,
			`.c${rnd(5)}::before { content: "b${rnd(9)}" }`,
		]));
		if (rules.length > 8) rules.splice(rnd(rules.length), 1);
		sheet.textContent = rules.join("\n");
	},
	() => {
		const i = live().find((e) => e.localName === "input");
		if (i) i.value = `v${rnd(9)}`;
	},
];
let step = 0;
// The key goes to an element of the plugin's own, so that the app's
// elements carry no listener of it.
const go = document.createElement("div");
go.className = "r66-go";
go.style.cssText = "position: fixed; left: 0; top: 0; width: 5px; height: 5px";
document.body.append(go);
go.addEventListener("click", () => {
	for (let k = 0; k < 1 + rnd(4); k++) pick(OPS)();
	D.flush();
	step++;
	R.patches = D.overlayPatches ?? 0;
	R.step = step;
});
"##;

/// The overlay goes to the runtime as the parts that changed since the last
/// one (the app's elements whose entry changed, the groups of plugin
/// elements that changed, the page's other parts), and the runtime's
/// overlay after each change is the one a whole send gives. It went whole
/// on every change: about 1.2 MB of JSON made, parsed and compared ten
/// times a second with 60 plugins, for a counter or a row's class.
#[test]
fn an_overlay_sent_as_changes_is_the_overlay_built_whole() {
    let (a, _ha, da) = start(&RANDOM_PAGE.replace("WHOLE", "false"));
    let (b, _hb, db) = start(&RANDOM_PAGE.replace("WHOLE", "true"));
    a.sync_dom(tree());
    b.sync_dom(tree());
    let plain = |o: &DomOverlay| DomOverlay {
        version: 0,
        theme_version: 0,
        ..o.clone()
    };
    let go = |luna: &super::Luna| {
        let o = overlay_until(luna, 10, |o| {
            o.injected
                .iter()
                .flat_map(|g| &g.nodes)
                .any(|n| n.attrs.iter().any(|(_, v)| v == "r66-go"))
        });
        o.injected
            .iter()
            .flat_map(|g| &g.nodes)
            .find(|n| n.attrs.iter().any(|(_, v)| v == "r66-go"))
            .unwrap()
            .id
    };
    let (ga, gb) = (go(&a), go(&b));
    let steps = 60;
    for step in 1..=steps {
        for (luna, id) in [(&a, ga), (&b, gb)] {
            luna.dom_event(DomEvent {
                target: DomTarget::Node(id),
                kind: "click".into(),
                data: json!({ "clientX": 2, "clientY": 2 }),
            });
        }
        results_until(&a, &da, 20, |r| r["step"] == json!(step));
        results_until(&b, &db, 20, |r| r["step"] == json!(step));
        // Both settle on the same overlay (a timer's flush may still be
        // due in one of them).
        let mut tries = 0;
        let (oa, ob) = loop {
            a.sync(std::time::Duration::from_secs(10));
            b.sync(std::time::Duration::from_secs(10));
            let (oa, ob) = (plain(&a.dom_overlay()), plain(&b.dom_overlay()));
            tries += 1;
            if oa == ob || tries == 100 {
                break (oa, ob);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(
            oa == ob,
            "step {step}: sent as changes\n{}\nsent whole\n{}",
            serde_json::to_string(&oa).unwrap(),
            serde_json::to_string(&ob).unwrap()
        );
    }
    let ra = results_until(&a, &da, 20, |r| r["step"] == json!(steps));
    let rb = results_until(&b, &db, 20, |r| r["step"] == json!(steps));
    let o = a.dom_overlay();
    assert!(!o.injected.is_empty() && !o.hosts.is_empty(), "{o:?}");
    assert!(
        ra["patches"].as_u64().unwrap_or(0) >= steps / 2,
        "most changes go as changes: {ra}"
    );
    assert_eq!(rb["patches"], json!(0), "{rb}");
    finish(a, da);
    finish(b, db);
}
