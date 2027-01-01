//! Performance regression tests and runtime parity hardening tests.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::dom::{DomEvent, DomTarget, HostNode, HostTree, VNode};
use super::dom_tests::{finish, overlay_until, results_until, start, tree};
use super::*;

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

fn large_host_tree(row_count: usize, rect_offset: f32) -> HostTree {
    let mut t = tree();
    let base_parent = t
        .nodes
        .iter()
        .find(|n| n.key == "footer-player")
        .map(|n| n.key.clone())
        .unwrap_or_else(|| t.nodes[0].key.clone());
    for i in 0..row_count {
        let row_key = format!("perf-row:{i}");
        t.nodes.push(HostNode {
            key: row_key.clone(),
            parent: Some(base_parent.clone()),
            tag: Cow::Borrowed("div"),
            attrs: vec![
                (
                    Cow::Borrowed("class"),
                    format!("_row_a1b2c3d perf-row-{}", i % 8).into(),
                ),
                (Cow::Borrowed("role"), Cow::Borrowed("row")),
                (Cow::Borrowed("data-test"), Cow::Borrowed("perf-row")),
            ],
            text: None,
            rect: Some([0.0, i as f32 * 40.0 + rect_offset, 800.0, 40.0]),
            value: None,
            scroll: None,
            stand_in: false,
        });
        for j in 0..3 {
            t.nodes.push(HostNode {
                key: format!("perf-cell:{i}:{j}"),
                parent: Some(row_key.clone()),
                tag: Cow::Borrowed("span"),
                attrs: vec![(
                    Cow::Borrowed("class"),
                    format!("_cell_e4f5a6b cell-{j}").into(),
                )],
                text: Some(format!("cell-{i}-{j}")),
                rect: Some([j as f32 * 100.0, i as f32 * 40.0 + rect_offset, 100.0, 40.0]),
                value: None,
                scroll: None,
                stand_in: false,
            });
        }
    }
    t
}

#[test]
fn host_tree_wire_fast_path_on_large_aligned_and_shifted_trees() {
    let a = large_host_tree(1200, 0.0);
    assert!(a.nodes.len() >= 4800);
    let b = large_host_tree(1200, 12.0);

    let t0 = Instant::now();
    let wire_aligned = serde_json::to_value(b.wire(Some(&a))).unwrap();
    let dt = t0.elapsed();
    let arr = wire_aligned["nodes"].as_array().unwrap();
    assert_eq!(arr.len(), b.nodes.len());
    assert!(
        arr.iter()
            .all(|n| n.get("same").and_then(|v| v.as_u64()) == Some(1)),
        "expected every unchanged node on aligned tree to serialize via WireNode::Same"
    );
    assert!(
        dt < Duration::from_secs(5),
        "aligned HostTree::wire took unexpectedly long: {dt:?}"
    );

    // Fallback HashMap path when an extra node shifts subsequent indices.
    let mut shifted = b.clone();
    shifted.nodes.insert(
        50,
        HostNode {
            key: "inserted-mid".to_owned(),
            parent: shifted.nodes[0].parent.clone(),
            tag: Cow::Borrowed("div"),
            attrs: vec![(Cow::Borrowed("class"), Cow::Borrowed("new-row"))],
            text: Some("hi".to_owned()),
            rect: Some([0.0, 0.0, 10.0, 10.0]),
            value: None,
            scroll: None,
            stand_in: false,
        },
    );
    let wire_shifted = serde_json::to_value(shifted.wire(Some(&b))).unwrap();
    let s_arr = wire_shifted["nodes"].as_array().unwrap();
    assert_eq!(s_arr.len(), shifted.nodes.len());
    assert!(
        s_arr[50].get("same").is_none(),
        "inserted node must be WireNode::Full"
    );
    assert_eq!(
        s_arr[51].get("same").and_then(|v| v.as_u64()),
        Some(1),
        "shifted existing node must still match via fallback map"
    );
}

#[test]
fn injected_only_mutation_skips_host_cascade_and_host_builds() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `.badge { color: rgb(250, 100, 50); padding: 4px; } .unmatched-row:hover { opacity: 0.9; }`;
document.head.append(st);

const step = () => {
	const host = document.querySelector('[data-test="footer-player"]');
	if (!host || D.hosts.size < 400) return setTimeout(step, 20);
	D.flush();
	const c0 = D.cascadeRuns ?? 0;
	const h0 = D.hostBuilds ?? 0;
	const p0 = D.pseudoRuns ?? 0;
	const r0 = D.cascadeResets ?? 0;

	const wrap = document.createElement("div");
	wrap.id = "perf-wrap";
	const badge = document.createElement("span");
	badge.className = "badge";
	badge.textContent = "A";
	wrap.append(badge);
	host.append(wrap);
	D.flush();

	R.first = {
		cascades: (D.cascadeRuns ?? 0) - c0,
		hostBuilds: (D.hostBuilds ?? 0) - h0,
		pseudoRuns: (D.pseudoRuns ?? 0) - p0,
		resets: (D.cascadeResets ?? 0) - r0,
	};

	const c1 = D.cascadeRuns ?? 0;
	const h1 = D.hostBuilds ?? 0;
	const p1 = D.pseudoRuns ?? 0;
	const r1 = D.cascadeResets ?? 0;
	badge.textContent = "B";
	D.flush();

	R.second = {
		cascades: (D.cascadeRuns ?? 0) - c1,
		hostBuilds: (D.hostBuilds ?? 0) - h1,
		pseudoRuns: (D.pseudoRuns ?? 0) - p1,
		resets: (D.cascadeResets ?? 0) - r1,
	};
};
setTimeout(step, 10);
"##,
    );
    luna.sync_dom(Arc::new(large_host_tree(150, 0.0)));
    let r = results_until(&luna, &dir, 15, |v| v.get("second").is_some());
    assert_eq!(
        r["first"]["hostBuilds"], 0,
        "first injected build touched hosts: {r}"
    );
    assert_eq!(
        r["first"]["pseudoRuns"], 0,
        "first injected build reran host pseudo: {r}"
    );
    assert_eq!(
        r["first"]["resets"], 0,
        "first injected build reset cascade: {r}"
    );
    assert!(
        r["first"]["cascades"].as_u64().unwrap() <= 10,
        "expected only injected elements to cascade, got {r}"
    );
    assert_eq!(
        r["second"]["hostBuilds"], 0,
        "second injected build touched hosts: {r}"
    );
    assert_eq!(
        r["second"]["pseudoRuns"], 0,
        "second injected build reran pseudo: {r}"
    );
    assert_eq!(
        r["second"]["cascades"], 0,
        "text-only update should not recascade: {r}"
    );
    finish(luna, dir);
}

#[test]
fn host_restyled_when_has_or_empty_triggered_by_plugin_injection() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `
	[data-test="footer-player"]:has(.inj-flag) { opacity: 0.5; }
	.empty-box:empty { color: rgb(11, 22, 33); }
`;
document.head.append(st);

const run = () => {
	const footer = document.querySelector('[data-test="footer-player"]');
	const emptyBox = document.querySelector('.empty-box');
	if (!footer || !emptyBox) return setTimeout(run, 20);
	D.flush();
	R.before = {
		footerOpacity: getComputedStyle(footer).opacity,
		emptyColor: getComputedStyle(emptyBox).color,
	};

	const flag = document.createElement("span");
	flag.className = "inj-flag";
	footer.append(flag);
	const filler = document.createElement("span");
	filler.textContent = "x";
	emptyBox.append(filler);
	D.flush();
	R.during = {
		footerOpacity: getComputedStyle(footer).opacity,
		emptyColor: getComputedStyle(emptyBox).color,
	};

	flag.remove();
	filler.remove();
	D.flush();
	R.after = {
		footerOpacity: getComputedStyle(footer).opacity,
		emptyColor: getComputedStyle(emptyBox).color,
	};
};
setTimeout(run, 10);
"##,
    );
    let mut t = tree();
    t.nodes.push(HostNode {
        key: "empty-host".to_owned(),
        parent: None,
        tag: Cow::Borrowed("div"),
        attrs: vec![(Cow::Borrowed("class"), Cow::Borrowed("empty-box"))],
        text: None,
        rect: Some([0.0, 0.0, 40.0, 40.0]),
        value: None,
        scroll: None,
        stand_in: false,
    });
    luna.sync_dom(Arc::new(t));
    let r = results_until(&luna, &dir, 15, |v| v.get("after").is_some());
    assert_eq!(r["before"]["footerOpacity"], "1");
    assert_eq!(r["before"]["emptyColor"], "rgb(11, 22, 33)");
    assert_eq!(r["during"]["footerOpacity"], "0.5");
    assert_ne!(r["during"]["emptyColor"], "rgb(11, 22, 33)");
    assert_eq!(r["after"]["footerOpacity"], "1");
    assert_eq!(r["after"]["emptyColor"], "rgb(11, 22, 33)");
    finish(luna, dir);
}

#[test]
fn pseudo_and_scoped_is_where_invalidation_avoids_full_resets() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const go = () => {
	const host = document.querySelector('[data-test="footer-player"]');
	if (!host) return setTimeout(go, 20);
	const unrel = [];
	for (let i = 0; i < 40; i++) {
		const p = document.createElement("p");
		p.className = "unrel";
		document.body.append(p);
		unrel.push(p);
	}
	const cardA = document.createElement("div");
	cardA.className = "card-a";
	const childA = document.createElement("span");
	childA.className = "item";
	cardA.append(childA);
	const cardB = document.createElement("div");
	cardB.className = "card-b";
	const childB = document.createElement("span");
	childB.className = "item";
	cardB.append(childB);
	document.body.append(cardA, cardB);

	const dyn = document.createElement("style");
	dyn.textContent = `.card-a > .item { color: rgb(1, 2, 3); } .warm-ps::before { content: "w"; }`;
	document.head.append(dyn);
	D.flush();

	for (const p of unrel) getComputedStyle(p).color;
	getComputedStyle(childA).color;
	getComputedStyle(childB).color;

	const res0 = D.cascadeResets ?? 0;
	const runs0 = D.cascadeRuns ?? 0;
	const ps0 = D.pseudoRuns ?? 0;

	const s2 = document.createElement("style");
	s2.textContent = `
		#ps-target::before { content: "ok"; color: rgb(255, 0, 0); }
		:is(.card-a, .card-b) > .item { color: rgb(10, 200, 30); }
		:where(.unrel-tag) { opacity: 0.7; }
	`;
	document.head.append(s2);
	D.flush();

	R.add = {
		resets: (D.cascadeResets ?? 0) - res0,
		runs: (D.cascadeRuns ?? 0) - runs0,
		pseudoRuns: (D.pseudoRuns ?? 0) - ps0,
		childAColor: getComputedStyle(childA).color,
		childBColor: getComputedStyle(childB).color,
		unrelColor: getComputedStyle(unrel[0]).color,
	};

	const res1 = D.cascadeResets ?? 0;
	const ps1 = D.pseudoRuns ?? 0;
	s2.remove();
	D.flush();
	R.removed = {
		resets: (D.cascadeResets ?? 0) - res1,
		pseudoRuns: (D.pseudoRuns ?? 0) - ps1,
		childAColor: getComputedStyle(childA).color,
	};
};
setTimeout(go, 10);
"##,
    );
    let mut t = tree();
    t.nodes.push(HostNode {
        key: "ps-target".to_owned(),
        parent: None,
        tag: Cow::Borrowed("div"),
        attrs: vec![(Cow::Borrowed("id"), Cow::Borrowed("ps-target"))],
        text: None,
        rect: Some([0.0, 0.0, 20.0, 20.0]),
        value: None,
        scroll: None,
        stand_in: false,
    });
    luna.sync_dom(Arc::new(t));
    let r = results_until(&luna, &dir, 15, |v| v.get("removed").is_some());
    assert_eq!(
        r["add"]["resets"], 0,
        "scoped :is/:where and ::before must not reset cascade: {r}"
    );
    assert_eq!(
        r["add"]["pseudoRuns"], 1,
        "only targeted footer-player pseudo should evaluate: {r}"
    );
    assert!(
        r["add"]["runs"].as_u64().unwrap() < 15,
        "unrelated 40 <p> elements must not recascade: {r}"
    );
    assert_eq!(r["add"]["childAColor"], "rgb(10, 200, 30)");
    assert_eq!(r["add"]["childBColor"], "rgb(10, 200, 30)");
    assert_eq!(r["removed"]["resets"], 0);
    assert_eq!(r["removed"]["pseudoRuns"], 1);
    assert_eq!(r["removed"]["childAColor"], "rgb(1, 2, 3)");
    finish(luna, dir);
}

#[test]
fn cached_vnode_preserved_on_sibling_injected_mutation() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const go = () => {
	const host = document.querySelector('[data-test="footer-player"]');
	if (!host) return setTimeout(go, 20);
	const panelA = document.createElement("div");
	panelA.id = "panel-a";
	for (let i = 0; i < 60; i++) {
		const row = document.createElement("span");
		row.textContent = `item-${i}`;
		panelA.append(row);
	}
	const panelB = document.createElement("div");
	panelB.id = "panel-b";
	panelB.textContent = "v1";
	panelB.addEventListener("click", () => {
		const b0 = D.hostBuilds ?? 0;
		panelB.textContent = "v2";
		D.flush();
		R.built2 = { hostBuilds: (D.hostBuilds ?? 0) - b0 };
	});
	host.append(panelA, panelB);
	D.flush();
	R.built1 = true;
};
setTimeout(go, 10);
"##,
    );
    luna.sync_dom(Arc::new(tree()));
    let ov1 = overlay_until(&luna, 15, |o| {
        o.injected.iter().any(|g| {
            find_vnode(&g.nodes, &|n| {
                n.attrs.iter().any(|(k, v)| k == "id" && v == "panel-b")
                    && n.children.iter().any(|c| c.text.as_deref() == Some("v1"))
            })
            .is_some()
        })
    });
    assert!(ov1.injected.iter().any(|g| {
        find_vnode(&g.nodes, &|n| {
            n.attrs.iter().any(|(k, v)| k == "id" && v == "panel-a") && n.children.len() == 60
        })
        .is_some()
    }));
    let panel_b_id = ov1
        .injected
        .iter()
        .find_map(|g| {
            find_vnode(&g.nodes, &|n| {
                n.attrs.iter().any(|(k, v)| k == "id" && v == "panel-b")
            })
            .map(|n| n.id)
        })
        .expect("panel-b vnode id");
    luna.dom_event(super::dom::DomEvent {
        target: super::dom::DomTarget::Node(panel_b_id),
        kind: "click".into(),
        data: json!({}),
    });
    let ov2 = overlay_until(&luna, 15, |o| {
        o.injected.iter().any(|g| {
            find_vnode(&g.nodes, &|n| {
                n.attrs.iter().any(|(k, v)| k == "id" && v == "panel-b")
                    && n.children.iter().any(|c| c.text.as_deref() == Some("v2"))
            })
            .is_some()
        })
    });
    assert!(ov2.injected.iter().any(|g| {
        find_vnode(&g.nodes, &|n| {
            n.attrs.iter().any(|(k, v)| k == "id" && v == "panel-a") && n.children.len() == 60
        })
        .is_some()
    }));
    let r = results_until(&luna, &dir, 15, |v| v.get("built2").is_some());
    assert_eq!(r["built2"]["hostBuilds"], 0);
    finish(luna, dir);
}

#[test]
fn plugin_disable_cleans_dom_styles_fonts_and_redux_listeners() {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/CleanMe.json".into(),
        json!({ "name": "CleanMe", "version": "1.0.0", "hash": "cm1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/CleanMe.mjs".into(),
        r##"
var core = luna?.core?.modules?.["@luna/core"];
export const unloads = new Set();
const go = () => {
	const box = document.createElement("div");
	box.id = "clean-me-el";
	document.body.append(box);
	const st = document.createElement("style");
	st.id = "clean-me-style";
	st.textContent = "#clean-me-el { color: rgb(1, 2, 3); }";
	document.head.append(st);
	const ff = new FontFace("CleanMeFont", "url(https://example.com/a.woff2)");
	document.fonts.add(ff);
	const sh = new CSSStyleSheet();
	sh.replaceSync("#clean-me-el { opacity: 0.8; }");
	document.adoptedStyleSheets = [...document.adoptedStyleSheets, sh];
	if (core?.reduxStore?.subscribe) {
		core.reduxStore.subscribe(() => {
			globalThis.__cleanMeReduxHits = (globalThis.__cleanMeReduxHits ?? 0) + 1;
		});
	}
};
go();
"##
        .as_bytes()
        .to_vec(),
    );
    files.lock().unwrap().insert(
        "/Observer.json".into(),
        json!({ "name": "Observer", "version": "1.0.0", "hash": "ob1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/Observer.mjs".into(),
        r##"
var core = luna?.core?.modules?.["@luna/core"];
export const unloads = new Set();
const R = await core.ReactiveStore.getPluginStorage("Clean.results", {});
let didBefore = false;
let didAfter = false;
let beforeHits = 0;
let afterDelta = -1;
const snap = () => {
	const hasEl = !!document.querySelector("#clean-me-el");
	if (hasEl && !didBefore) {
		didBefore = true;
		core.reduxStore.dispatch({ type: "test/CLEAN_BEFORE" });
		beforeHits = globalThis.__cleanMeReduxHits ?? 0;
	}
	if (!hasEl && didBefore && !didAfter) {
		didAfter = true;
		const h0 = globalThis.__cleanMeReduxHits ?? 0;
		core.reduxStore.dispatch({ type: "test/CLEAN_AFTER" });
		afterDelta = (globalThis.__cleanMeReduxHits ?? 0) - h0;
	}
	return {
		el: hasEl,
		style: !!document.querySelector("#clean-me-style"),
		fonts: document.fonts.size,
		adopted: document.adoptedStyleSheets.length,
		beforeHits,
		afterDelta,
	};
};
setInterval(() => {
	R.state = snap();
}, 30);
"##
        .as_bytes()
        .to_vec(),
    );
    let base = serve(files);
    let dir = temp_dir("clean");
    let host = Arc::new(MockHost::default());
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.install(&format!("{base}/CleanMe.mjs"));
    luna.install(&format!("{base}/Observer.mjs"));
    wait_until(&luna, 30, |s| {
        plugin(s, "CleanMe").is_some_and(|p| p.status == PluginStatus::Running)
            && plugin(s, "Observer").is_some_and(|p| p.status == PluginStatus::Running)
    });
    let before = {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            luna.sync(Duration::from_secs(10));
            let v = super::storage::read_json(&dir.join("settings").join(format!(
                "{}.json",
                super::storage::safe_name("Clean.results")
            )))
            .and_then(|j| j.get("Clean.results").cloned())
            .unwrap_or(serde_json::Value::Null);
            if v.get("state").and_then(|s| s.get("el")) == Some(&json!(true))
                && v.get("state")
                    .and_then(|s| s.get("beforeHits"))
                    .and_then(|n| n.as_u64())
                    .is_some_and(|n| n >= 1)
            {
                break v;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for CleanMe mount: {v}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(before["state"]["style"], true);
    assert_eq!(before["state"]["fonts"], 1);
    assert_eq!(before["state"]["adopted"], 1);
    assert!(before["state"]["beforeHits"].as_u64().unwrap() >= 1);

    luna.set_enabled("CleanMe", false);
    wait_until(&luna, 15, |s| {
        plugin(s, "CleanMe").is_some_and(|p| p.status == PluginStatus::Disabled)
    });
    let after = {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            luna.sync(Duration::from_secs(10));
            let v = super::storage::read_json(&dir.join("settings").join(format!(
                "{}.json",
                super::storage::safe_name("Clean.results")
            )))
            .and_then(|j| j.get("Clean.results").cloned())
            .unwrap_or(serde_json::Value::Null);
            if v.get("state").and_then(|s| s.get("el")) == Some(&json!(false))
                && v.get("state").and_then(|s| s.get("fonts")) == Some(&json!(0))
                && v.get("state").and_then(|s| s.get("adopted")) == Some(&json!(0))
                && v.get("state").and_then(|s| s.get("afterDelta")) == Some(&json!(0))
            {
                break v;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for CleanMe cleanup: {v}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(after["state"]["style"], false);
    assert_eq!(after["state"]["afterDelta"], 0);
    finish(luna, dir);
}

#[test]
fn nested_zero_timer_clamp_and_microtask_watchdog_keep_runtime_responsive() {
    let (luna, _host, dir) = start(
        r##"
const times = [];
let n = 0;
const tick = () => {
	times.push(performance.now());
	n++;
	if (n < 9) return setTimeout(tick, 0);
	const gaps = [];
	for (let i = 1; i < times.length; i++) gaps.push(times[i] - times[i - 1]);
	R.gaps = gaps;
	// Verify canvas putImageData ignores huge out-of-range offsets safely.
	const c = document.createElement("canvas");
	c.width = 4;
	c.height = 4;
	const ctx = c.getContext("2d");
	const img = ctx.createImageData(2, 2);
	ctx.putImageData(img, -1e15, 1e15);
	ctx.putImageData(img, NaN, 0);
	R.canvasOk = true;
};
setTimeout(tick, 0);
"##,
    );
    let r = results_until(&luna, &dir, 15, |v| v.get("canvasOk") == Some(&json!(true)));
    let gaps = r["gaps"].as_array().unwrap();
    assert_eq!(gaps.len(), 8);
    // Levels > 5 must be clamped to >= 4ms (allow 3.5ms timer jitter margin).
    let tail_total: f64 = gaps[5..].iter().filter_map(|v| v.as_f64()).sum();
    assert!(
        tail_total >= 10.5,
        "expected >= 4ms clamp across nested zero-delay timers > 5 levels, gaps={gaps:?}"
    );

    // Now test that an infinite microtask loop trips the pump watchdog without hanging Luna.
    finish(luna, dir);
    let dir2 = temp_dir("micro_wd");
    let mut cfg = config(&dir2);
    cfg.watchdog = Duration::from_secs(1);
    let host2 = Arc::new(MockHost::default());
    let luna2 = Luna::start(cfg, host2).unwrap();
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/SpinMicro.json".into(),
        json!({ "name": "SpinMicro", "version": "1.0.0", "hash": "sm1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/SpinMicro.mjs".into(),
        r#"
export const unloads = new Set();
setTimeout(() => {
	const spin = () => Promise.resolve().then(spin);
	spin();
}, 10);
"#
        .as_bytes()
        .to_vec(),
    );
    let base = serve(files);
    luna2.install(&format!("{base}/SpinMicro.mjs"));
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        luna2.sync(Duration::from_secs(10));
        let s = luna2.snapshot();
        if plugin(&s, "SpinMicro").is_some_and(|p| matches!(p.status, PluginStatus::Failed(_))) {
            break;
        }
        assert!(
            Instant::now() < end,
            "SpinMicro did not fail; plugins={:#?}, runtime_log={:#?}",
            s.plugins
                .iter()
                .map(|p| (&p.name, &p.status, &p.logs))
                .collect::<Vec<_>>(),
            s.runtime_log
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    finish(luna2, dir2);
}

fn overlay_vnode<'a>(o: &'a super::dom::DomOverlay, id: &str) -> Option<&'a VNode> {
    o.injected.iter().find_map(|inj| {
        find_vnode(&inj.nodes, &|v| {
            v.attrs.iter().any(|(k, val)| k == "id" && val == id)
        })
    })
}

fn tree_with_step(step: &str) -> HostTree {
    let mut t = tree();
    if let Some(n) = t.nodes.iter_mut().find(|n| n.key == "footer-player") {
        n.attrs
            .push((Cow::Borrowed("data-step"), step.to_owned().into()));
    }
    t
}

#[test]
fn has_pseudo_element_triggers_host_restyle_on_injection() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `[data-test="footer-player"]:has(.inj-flag)::before { content: "x"; color: rgb(9, 8, 7); }`;
document.head.append(st);

let flag = null;
const apply = (step) => {
	const footer = document.querySelector('[data-test="footer-player"]');
	if (!footer) return;
	if (step === "add" && !flag) {
		flag = document.createElement("span");
		flag.className = "inj-flag";
		footer.append(flag);
		D.flush();
	} else if (step === "remove" && flag) {
		flag.remove();
		flag = null;
		D.flush();
	}
};
const waitHost = () => {
	const footer = document.querySelector('[data-test="footer-player"]');
	if (!footer) return setTimeout(waitHost, 10);
	new MutationObserver(() => apply(footer.getAttribute("data-step")))
		.observe(footer, { attributes: true, attributeFilter: ["data-step"] });
	apply(footer.getAttribute("data-step"));
};
waitHost();
"##,
    );
    luna.sync_dom(Arc::new(tree_with_step("add")));
    let o1 = overlay_until(&luna, 15, |o| {
        o.hosts
            .get("footer-player")
            .and_then(|h| h.before.as_ref())
            .and_then(|b| b.color.as_deref())
            == Some("rgb(9, 8, 7)")
    });
    assert_eq!(
        o1.hosts["footer-player"]
            .before
            .as_ref()
            .and_then(|b| b.color.as_deref()),
        Some("rgb(9, 8, 7)")
    );

    luna.sync_dom(Arc::new(tree_with_step("remove")));
    let o2 = overlay_until(&luna, 15, |o| {
        o.hosts
            .get("footer-player")
            .and_then(|h| h.before.as_ref())
            .is_none()
    });
    assert!(
        o2.hosts
            .get("footer-player")
            .and_then(|h| h.before.as_ref())
            .is_none()
    );
    finish(luna, dir);
}

#[test]
fn dynamic_style_pseudo_and_keyframe_updates_invalidate_vnode_memo() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.id = "dyn-s";
document.head.append(st);

const card = document.createElement("div");
card.id = "inj-card";
card.className = "inj-card";
const inner = document.createElement("span");
inner.id = "inj-inner";
inner.textContent = "x";
card.append(inner);
document.body.append(card);

const apply = (step) => {
	if (step === "1") {
		st.textContent = `.inj-card::before { content: "A"; color: rgb(1, 2, 3); }`;
	} else if (step === "2") {
		st.textContent = `.inj-card::before { content: "B"; color: rgb(4, 5, 6); }`;
	} else if (step === "3") {
		st.textContent = "";
	} else if (step === "4") {
		st.textContent = `@keyframes pulse { from { opacity: var(--from-op); } to { opacity: 1; } } .inj-card { --from-op: 0.2; animation: pulse 1s linear; }`;
	} else if (step === "5") {
		st.textContent = `@keyframes pulse { from { opacity: var(--from-op); } to { opacity: 1; } } .inj-card { --from-op: 0.6; animation: pulse 1s linear; }`;
	}
	D.flush();
};
const waitHost = () => {
	const footer = document.querySelector('[data-test="footer-player"]');
	if (!footer) return setTimeout(waitHost, 10);
	new MutationObserver(() => apply(footer.getAttribute("data-step")))
		.observe(footer, { attributes: true, attributeFilter: ["data-step"] });
};
waitHost();
"##,
    );
    luna.sync_dom(Arc::new(tree_with_step("0")));
    let o0 = overlay_until(&luna, 15, |o| overlay_vnode(o, "inj-card").is_some());
    assert_eq!(overlay_vnode(&o0, "inj-card").unwrap().children.len(), 1);

    luna.sync_dom(Arc::new(tree_with_step("1")));
    let o1 = overlay_until(&luna, 15, |o| {
        overlay_vnode(o, "inj-card").is_some_and(|v| {
            v.children.first().is_some_and(|c| {
                c.tag == "::before"
                    && c.style.color.as_deref() == Some("rgb(1, 2, 3)")
                    && c.children.first().and_then(|t| t.text.as_deref()) == Some("A")
            })
        })
    });
    assert_eq!(overlay_vnode(&o1, "inj-card").unwrap().children.len(), 2);

    luna.sync_dom(Arc::new(tree_with_step("2")));
    let _o2 = overlay_until(&luna, 15, |o| {
        overlay_vnode(o, "inj-card").is_some_and(|v| {
            v.children.first().is_some_and(|c| {
                c.tag == "::before"
                    && c.style.color.as_deref() == Some("rgb(4, 5, 6)")
                    && c.children.first().and_then(|t| t.text.as_deref()) == Some("B")
            })
        })
    });

    luna.sync_dom(Arc::new(tree_with_step("3")));
    let o3 = overlay_until(&luna, 15, |o| {
        overlay_vnode(o, "inj-card")
            .is_some_and(|v| v.children.len() == 1 && v.children[0].tag == "span")
    });
    assert_eq!(overlay_vnode(&o3, "inj-card").unwrap().children.len(), 1);

    luna.sync_dom(Arc::new(tree_with_step("4")));
    let o4 = overlay_until(&luna, 15, |o| {
        overlay_vnode(o, "inj-card").is_some_and(|v| {
            v.style
                .animation
                .as_deref()
                .is_some_and(|a| a.starts_with("pulse~"))
        })
    });
    let anim4 = overlay_vnode(&o4, "inj-card")
        .unwrap()
        .style
        .animation
        .clone()
        .unwrap();

    luna.sync_dom(Arc::new(tree_with_step("5")));
    let _o5 = overlay_until(&luna, 15, |o| {
        overlay_vnode(o, "inj-card").is_some_and(|v| {
            v.style
                .animation
                .as_deref()
                .is_some_and(|a| a.starts_with("pulse~") && a != anim4)
        })
    });
    finish(luna, dir);
}

#[test]
fn slotted_vnode_shallow_copy_preserves_memoized_vnode_style() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const sh = document.createElement("div");
sh.id = "slot-host";
const sr = sh.attachShadow({ mode: "open" });
sr.innerHTML = `<style>slot { color: rgb(11, 22, 33); }</style><slot></slot>`;
const item = document.createElement("span");
item.id = "slotted-item";
item.textContent = "hi";
sh.append(item);
document.body.append(sh);

const waitHost = () => {
	const footer = document.querySelector('[data-test="footer-player"]');
	if (!footer) return setTimeout(waitHost, 10);
	new MutationObserver(() => {
		if (footer.getAttribute("data-step") === "unslot") {
			document.body.append(item);
			D.flush();
		}
	}).observe(footer, { attributes: true, attributeFilter: ["data-step"] });
};
waitHost();
"##,
    );
    luna.sync_dom(Arc::new(tree_with_step("slotted")));
    let _o1 = overlay_until(&luna, 15, |o| {
        overlay_vnode(o, "slotted-item")
            .is_some_and(|v| v.style.color.as_deref() == Some("rgb(11, 22, 33)"))
    });

    luna.sync_dom(Arc::new(tree_with_step("unslot")));
    let o2 = overlay_until(&luna, 15, |o| {
        overlay_vnode(o, "slot-host").is_some_and(|h| h.children.is_empty())
            && overlay_vnode(o, "slotted-item").is_some()
    });
    let item = overlay_vnode(&o2, "slotted-item").unwrap();
    assert_eq!(
        item.style.color, None,
        "slotted style leaked into unslotted VNode: {item:?}"
    );
    finish(luna, dir);
}

#[test]
fn inj_count_text_content_and_inner_html_shadow_drop_cleanup() {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/ShadowPlug.json".into(),
        json!({ "name": "ShadowPlug", "version": "1.0.0", "hash": "sp1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/ShadowPlug.mjs".into(),
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `#after-text { color: rgb(7, 8, 9); }`;
document.head.append(st);

const box = document.createElement("div");
box.id = "html-wrap";
document.body.append(box);
box.innerHTML = `<div id="in-html"><span>hi</span></div>`;

const attach = () => {
	const footer = document.querySelector('[data-test="footer-player"]');
	if (!footer) return setTimeout(attach, 10);
	footer.textContent = "alpha";
	footer.textContent = "";
	const badge = document.createElement("span");
	badge.id = "after-text";
	badge.textContent = "ok";
	footer.append(badge);

	const sr = footer.attachShadow({ mode: "open" });
	sr.innerHTML = `<style id="sr-style">.sr-p { color: rgb(31, 41, 51); }</style><div id="sr-inj" class="sr-p">inside</div><slot></slot>`;
	sr.addEventListener("click", () => {
		globalThis.__srClicks = (globalThis.__srClicks ?? 0) + 1;
	});
	globalThis.__srDocLeak = document.querySelectorAll("#sr-inj").length;
	D.flush();
};
attach();
"##
        .as_bytes()
        .to_vec(),
    );
    files.lock().unwrap().insert(
        "/Watcher.json".into(),
        json!({ "name": "Watcher", "version": "1.0.0", "hash": "wt1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/Watcher.mjs".into(),
        r##"
var core = luna?.core?.modules?.["@luna/core"];
export const unloads = new Set();
const R = await core.ReactiveStore.getPluginStorage("ShadowDrop.results", {});
let didClickBefore = false;
let didClickAfter = false;
let beforeClicks = 0;
let afterDelta = -1;
setInterval(() => {
	const footer = document.querySelector('[data-test="footer-player"]');
	const sr = footer?.shadowRoot;
	const inHtml = !!document.querySelector("#in-html");
	const srEl = !!sr?.querySelector("#sr-inj");
	const srStyle = !!sr?.querySelector("#sr-style");
	if (sr && srEl && !didClickBefore) {
		didClickBefore = true;
		sr.dispatchEvent(new Event("click"));
		beforeClicks = globalThis.__srClicks ?? 0;
	}
	if (sr && !srEl && didClickBefore && !didClickAfter) {
		didClickAfter = true;
		const c0 = globalThis.__srClicks ?? 0;
		sr.dispatchEvent(new Event("click"));
		afterDelta = (globalThis.__srClicks ?? 0) - c0;
	}
	R.state = {
		inHtml,
		srEl,
		srStyle,
		docLeak: globalThis.__srDocLeak ?? -1,
		beforeClicks,
		afterDelta,
	};
}, 30);
"##
        .as_bytes()
        .to_vec(),
    );
    let base = serve(files);
    let dir = temp_dir("shadow_drop");
    let host = Arc::new(MockHost::default());
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.sync_dom(Arc::new(tree()));
    luna.install(&format!("{base}/ShadowPlug.mjs"));
    luna.install(&format!("{base}/Watcher.mjs"));
    wait_until(&luna, 30, |s| {
        plugin(s, "ShadowPlug").is_some_and(|p| p.status == PluginStatus::Running)
            && plugin(s, "Watcher").is_some_and(|p| p.status == PluginStatus::Running)
    });

    // Verify _injCount did not underflow after textContent mutations on un-reconciled host.
    let o1 = overlay_until(&luna, 15, |o| {
        overlay_vnode(o, "after-text")
            .is_some_and(|v| v.style.color.as_deref() == Some("rgb(7, 8, 9)"))
    });
    assert!(overlay_vnode(&o1, "after-text").is_some());

    let before = {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            luna.sync(Duration::from_secs(10));
            let v = super::storage::read_json(&dir.join("settings").join(format!(
                "{}.json",
                super::storage::safe_name("ShadowDrop.results")
            )))
            .and_then(|j| j.get("ShadowDrop.results").cloned())
            .unwrap_or(serde_json::Value::Null);
            if v.get("state").and_then(|s| s.get("srEl")) == Some(&json!(true))
                && v.get("state").and_then(|s| s.get("beforeClicks")) == Some(&json!(1))
            {
                break v;
            }
            assert!(Instant::now() < end, "timed out before disable: {v}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(before["state"]["inHtml"], true);
    assert_eq!(before["state"]["srStyle"], true);
    assert_eq!(before["state"]["docLeak"], 0);

    luna.set_enabled("ShadowPlug", false);
    wait_until(&luna, 15, |s| {
        plugin(s, "ShadowPlug").is_some_and(|p| p.status == PluginStatus::Disabled)
    });
    let after = {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            luna.sync(Duration::from_secs(10));
            let v = super::storage::read_json(&dir.join("settings").join(format!(
                "{}.json",
                super::storage::safe_name("ShadowDrop.results")
            )))
            .and_then(|j| j.get("ShadowDrop.results").cloned())
            .unwrap_or(serde_json::Value::Null);
            if v.get("state").and_then(|s| s.get("inHtml")) == Some(&json!(false))
                && v.get("state").and_then(|s| s.get("srEl")) == Some(&json!(false))
                && v.get("state").and_then(|s| s.get("srStyle")) == Some(&json!(false))
                && v.get("state").and_then(|s| s.get("afterDelta")) == Some(&json!(0))
            {
                break v;
            }
            assert!(Instant::now() < end, "timed out after disable: {v}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(after["state"]["afterDelta"], 0);
    finish(luna, dir);
}

#[test]
fn moved_host_style_siblings_and_has_style_removal_restyle_accurately() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `
	#inj-wrap [data-test="footer-track-title"] { color: var(--wrap-c); }
	.sib-a[style] + .sib-b .sib-host { background-color: rgb(77, 88, 99); }
	[data-test="footer-player"]:has(.has-style-child[style]) { border-color: rgb(9, 19, 29); }
`;
document.head.append(st);

let injWrap = null;
let sibA = null;
let hasStyleChild = null;
const setup = () => {
	const footer = document.querySelector('[data-test="footer-player"]');
	const title = document.querySelector('[data-test="footer-track-title"]');
	const sibHost = document.querySelector('.sib-host');
	if (!footer || !title || !sibHost) return setTimeout(setup, 10);

	injWrap = document.createElement("div");
	injWrap.id = "inj-wrap";
	injWrap.append(title);
	document.body.append(injWrap);

	sibA = document.createElement("div");
	sibA.className = "sib-a";
	const sibB = document.createElement("div");
	sibB.className = "sib-b";
	sibB.append(sibHost);
	document.body.append(sibA, sibB);

	hasStyleChild = document.createElement("span");
	hasStyleChild.className = "has-style-child";
	hasStyleChild.setAttribute("style", "color: red;");
	footer.append(hasStyleChild);

	D.flush();
	new MutationObserver(() => {
		const step = footer.getAttribute("data-step");
		if (step === "1") {
			injWrap.style.setProperty("--wrap-c", "rgb(55, 66, 77)");
			sibA.setAttribute("style", "color: blue;");
			D.flush();
		} else if (step === "2") {
			hasStyleChild.removeAttribute("style");
			D.flush();
		}
	}).observe(footer, { attributes: true, attributeFilter: ["data-step"] });
};
setup();
"##,
    );
    let mut t0 = tree_with_step("0");
    t0.nodes.push(HostNode {
        key: "sib-host".to_owned(),
        parent: None,
        tag: Cow::Borrowed("span"),
        attrs: vec![(Cow::Borrowed("class"), Cow::Borrowed("sib-host"))],
        text: None,
        rect: Some([0.0, 0.0, 40.0, 20.0]),
        value: None,
        scroll: None,
        stand_in: false,
    });
    luna.sync_dom(Arc::new(t0));
    let _o0 = overlay_until(&luna, 15, |o| {
        o.hosts
            .get("footer-player")
            .and_then(|h| h.style.border_color.as_deref())
            == Some("rgb(9, 19, 29)")
            && overlay_vnode(o, "inj-wrap").is_some()
    });

    let mut t1 = tree_with_step("1");
    t1.nodes.push(HostNode {
        key: "sib-host".to_owned(),
        parent: None,
        tag: Cow::Borrowed("span"),
        attrs: vec![(Cow::Borrowed("class"), Cow::Borrowed("sib-host"))],
        text: None,
        rect: Some([0.0, 0.0, 40.0, 20.0]),
        value: None,
        scroll: None,
        stand_in: false,
    });
    luna.sync_dom(Arc::new(t1));
    let _o1 = overlay_until(&luna, 15, |o| {
        o.hosts
            .get("footer-track-title")
            .and_then(|h| h.style.color.as_deref())
            == Some("rgb(55, 66, 77)")
            && o.hosts
                .get("sib-host")
                .and_then(|h| h.style.background_color.as_deref())
                == Some("rgb(77, 88, 99)")
    });

    let mut t2 = tree_with_step("2");
    t2.nodes.push(HostNode {
        key: "sib-host".to_owned(),
        parent: None,
        tag: Cow::Borrowed("span"),
        attrs: vec![(Cow::Borrowed("class"), Cow::Borrowed("sib-host"))],
        text: None,
        rect: Some([0.0, 0.0, 40.0, 20.0]),
        value: None,
        scroll: None,
        stand_in: false,
    });
    luna.sync_dom(Arc::new(t2));
    let o2 = overlay_until(&luna, 15, |o| {
        o.hosts
            .get("footer-player")
            .is_none_or(|h| h.style.border_color.is_none())
    });
    assert!(
        o2.hosts
            .get("footer-player")
            .is_none_or(|h| h.style.border_color.is_none())
    );
    finish(luna, dir);
}

#[test]
fn load_plugin_race_cancel_and_same_spec_reload_discard_stale() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let files: Files = Arc::default();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    {
        let files = files.clone();
        std::thread::spawn(move || {
            for s in listener.incoming() {
                let Ok(mut s) = s else { continue };
                let files = files.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                    if path == "/slow" {
                        std::thread::sleep(Duration::from_millis(250));
                        let _ = s.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        );
                        return;
                    }
                    let body = files.lock().unwrap().get(&path).cloned();
                    let resp = match body {
                        Some(b) => [
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                b.len()
                            )
                            .into_bytes(),
                            b,
                        ]
                        .concat(),
                        None => {
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                .to_vec()
                        }
                    };
                    let _ = s.write_all(&resp);
                });
            }
        });
    }

    files.lock().unwrap().insert(
        "/RacePlug.json".into(),
        json!({ "name": "RacePlug", "version": "1.0.0", "hash": "rp1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/RacePlug.mjs".into(),
        format!(
            r##"
var core = luna?.core?.modules?.["@luna/core"];
export const unloads = new Set();
const R = await core.ReactiveStore.getPluginStorage("Race.results", {{}});
const seq = (globalThis.__raceSeq = (globalThis.__raceSeq ?? 0) + 1);
R.seqStarted = seq;
let el = null;
unloads.add(() => {{
	if (seq > 1) el?.remove();
	R.unloadedSeqs = [...(R.unloadedSeqs ?? []), seq];
}});
await fetch("{base}/slow");
el = document.createElement("div");
el.id = `race-el-${{seq}}`;
document.body.append(el);
R.finishedSeqs = [...(R.finishedSeqs ?? []), seq];
"##
        )
        .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/RaceWatch.json".into(),
        json!({ "name": "RaceWatch", "version": "1.0.0", "hash": "rw1" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/RaceWatch.mjs".into(),
        r##"
var core = luna?.core?.modules?.["@luna/core"];
export const unloads = new Set();
const R = await core.ReactiveStore.getPluginStorage("Race.results", {});
setInterval(() => {
	R.dom = {
		el1: !!document.querySelector("#race-el-1"),
		el2: !!document.querySelector("#race-el-2"),
		el3: !!document.querySelector("#race-el-3"),
	};
}, 25);
"##
        .as_bytes()
        .to_vec(),
    );
    let dir = temp_dir("race_load");
    let host = Arc::new(super::compat_tests::CompatHost::default());
    let luna = Luna::start(config(&dir), host).unwrap();
    luna.install(&format!("{base}/RaceWatch.mjs"));
    wait_until(&luna, 15, |s| {
        plugin(s, "RaceWatch").is_some_and(|p| p.status == PluginStatus::Running)
    });

    let read_race = || {
        super::storage::read_json(&dir.join("settings").join(format!(
            "{}.json",
            super::storage::safe_name("Race.results")
        )))
        .and_then(|j| j.get("Race.results").cloned())
        .unwrap_or(serde_json::Value::Null)
    };

    // 1) Disable while import() is suspended on fetch(/slow); seq 1 does not
    // remove `el` in its own `unloads`, verifying sweepPlugin cleans `#race-el-1`.
    luna.install(&format!("{base}/RacePlug.mjs"));
    let end1 = Instant::now() + Duration::from_secs(15);
    loop {
        luna.sync(Duration::from_secs(10));
        if read_race().get("seqStarted") == Some(&json!(1)) {
            break;
        }
        assert!(Instant::now() < end1, "RacePlug seq 1 never started");
        std::thread::sleep(Duration::from_millis(10));
    }
    luna.set_enabled("RacePlug", false);
    wait_until(&luna, 15, |s| {
        plugin(s, "RacePlug").is_some_and(|p| p.status == PluginStatus::Disabled)
    });
    let end_wait1 = Instant::now() + Duration::from_secs(10);
    loop {
        luna.sync(Duration::from_secs(10));
        let v = read_race();
        if v.get("unloadedSeqs")
            .and_then(|a| a.as_array())
            .is_some_and(|a| a.contains(&json!(1)))
        {
            assert_eq!(v["dom"]["el1"], false, "stale disabled load left DOM: {v}");
            break;
        }
        assert!(
            Instant::now() < end_wait1,
            "stale seq 1 did not unload: {v}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // 2) Rapid disable+re-enable while seq 2 is suspended on fetch(/slow).
    luna.set_enabled("RacePlug", true);
    let end2 = Instant::now() + Duration::from_secs(15);
    loop {
        luna.sync(Duration::from_secs(10));
        if read_race().get("seqStarted") == Some(&json!(2)) {
            break;
        }
        assert!(Instant::now() < end2, "RacePlug seq 2 never started");
        std::thread::sleep(Duration::from_millis(10));
    }
    luna.set_enabled("RacePlug", false);
    luna.set_enabled("RacePlug", true);
    wait_until(&luna, 15, |s| {
        plugin(s, "RacePlug").is_some_and(|p| p.status == PluginStatus::Running)
    });
    let end3 = Instant::now() + Duration::from_secs(15);
    loop {
        luna.sync(Duration::from_secs(10));
        let v = read_race();
        if v.get("dom").and_then(|d| d.get("el3")) == Some(&json!(true)) {
            assert_eq!(v["dom"]["el1"], false, "seq 1 leaked: {v}");
            assert_eq!(v["dom"]["el2"], false, "stale seq 2 leaked: {v}");
            break;
        }
        assert!(Instant::now() < end3, "seq 3 did not finish: {v}");
        std::thread::sleep(Duration::from_millis(20));
    }
    finish(luna, dir);
}

#[test]
fn unfocused_interval_clamps_to_16ms_without_mutating_every_and_nest_resets() {
    let (luna, _host, dir) = start(
        r##"
const startTest = () => {
	const footer = document.querySelector('[data-test="footer-player"]');
	if (!footer) return setTimeout(startTest, 10);

	let deep = 0;
	const deepChain = () => {
		deep++;
		if (deep < 7) return setTimeout(deepChain, 0);
		R.deepDone = true;
	};
	setTimeout(deepChain, 0);

	let phase = "init";
	const ticks = [];
	const iv = setInterval(() => {
		ticks.push({ t: performance.now(), step: phase });
		if (ticks.length > 400) clearInterval(iv);
	}, 8);
	new MutationObserver(() => {
		const ph = footer.getAttribute("data-step");
		if (!ph || ph === phase) return;
		phase = ph;
		if (ph === "fresh") {
			const freshTimes = [];
			let f = 0;
			const fresh = () => {
				freshTimes.push(performance.now());
				f++;
				if (f < 4) return setTimeout(fresh, 0);
				R.freshTotal = freshTimes[3] - freshTimes[0];
			};
			setTimeout(fresh, 0);
		} else if (ph === "done") {
			clearInterval(iv);
			const gapsOf = (label) => {
				const pts = ticks.filter((x) => x.step === label).map((x) => x.t);
				const out = [];
				for (let i = 1; i < pts.length; i++) out.push(pts[i] - pts[i - 1]);
				return out;
			};
			R.unfocusedGaps = gapsOf("unfocused");
			R.refocusedGaps = gapsOf("refocused");
		}
	}).observe(footer, { attributes: true, attributeFilter: ["data-step"] });
};
startTest();
"##,
    );
    luna.set_focused(true);
    luna.sync_dom(Arc::new(tree_with_step("0")));
    let _r_deep = results_until(&luna, &dir, 15, |v| v.get("deepDone") == Some(&json!(true)));

    luna.sync_dom(Arc::new(tree_with_step("fresh")));
    let r_fresh = results_until(&luna, &dir, 15, |v| v.get("freshTotal").is_some());
    assert!(
        r_fresh["freshTotal"].as_f64().unwrap() < 12.0,
        "nestNow leaked into fresh chain: {r_fresh}"
    );

    luna.set_focused(false);
    luna.sync_dom(Arc::new(tree_with_step("unfocused")));
    std::thread::sleep(Duration::from_millis(260));

    luna.set_focused(true);
    luna.sync_dom(Arc::new(tree_with_step("refocused")));
    std::thread::sleep(Duration::from_millis(200));
    luna.sync_dom(Arc::new(tree_with_step("done")));

    let r = results_until(&luna, &dir, 15, |v| v.get("refocusedGaps").is_some());
    let unf: Vec<f64> = r["unfocusedGaps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_f64())
        .collect();
    let refoc: Vec<f64> = r["refocusedGaps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_f64())
        .collect();
    assert!(unf.len() >= 3 && refoc.len() >= 3, "missing gaps: {r}");
    let unf_avg = unf.iter().sum::<f64>() / unf.len() as f64;
    let refoc_avg = refoc.iter().sum::<f64>() / refoc.len() as f64;
    assert!(
        unf_avg >= 15.0,
        "expected >=16ms unfocused clamp, got avg={unf_avg} in {unf:?}"
    );
    assert!(
        refoc_avg < unf_avg * 0.75,
        "t.every stayed mutated after refocus: unf_avg={unf_avg} ({unf:?}), refoc_avg={refoc_avg} ({refoc:?})"
    );
    finish(luna, dir);
}

#[test]
fn active_and_hover_clicks_keep_cascade_and_skip_unmatched_hosts() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `
	.dj-btn:active .dj-orb { opacity: 0.4; transform: scale(0.9); }
	.special-hover:hover { color: rgb(1, 2, 3); }
	.host-press-target:active { opacity: 0.5; }
`;
document.head.append(st);

const ready = () => {
	const footer = document.querySelector('[data-test="footer-player"]');
	if (!footer || D.hosts.size < 400) return setTimeout(ready, 15);
	const btn = document.createElement("div");
	btn.className = "dj-btn";
	const orb = document.createElement("span");
	orb.className = "dj-orb";
	orb.textContent = "orb";
	btn.append(orb);
	footer.append(btn);
	D.flush();

	// Phase 1: spam-clicking non-matching host rows must not reset cascade or rebuild hosts.
	const c0 = D.cascadeRuns ?? 0;
	const r0 = D.cascadeResets ?? 0;
	const h0 = D.hostBuilds ?? 0;
	const p0 = D.overlayPatches ?? 0;
	for (let i = 0; i < 20; i++) {
		D.event({ target: { kind: "host", id: `perf-row:${i}` }, type: "active", data: { down: true } });
		D.flush();
		D.event({ target: { kind: "host", id: "" }, type: "active", data: { down: false } });
		D.flush();
	}
	R.unmatchedActive = {
		resets: (D.cascadeResets ?? 0) - r0,
		cascades: (D.cascadeRuns ?? 0) - c0,
		hostBuilds: (D.hostBuilds ?? 0) - h0,
		patches: (D.overlayPatches ?? 0) - p0,
	};

	// Phase 2: moving hover across non-matching host rows must not bump hoverGen or rebuild hosts.
	const hc0 = D.cascadeRuns ?? 0;
	const hr0 = D.cascadeResets ?? 0;
	const hh0 = D.hostBuilds ?? 0;
	const hg0 = D.hoverGen();
	for (let i = 0; i < 20; i++) {
		D.event({ target: { kind: "host", id: `perf-row:${i}` }, type: "hover", data: {} });
		D.flush();
	}
	D.event({ target: { kind: "host", id: "" }, type: "hover", data: {} });
	D.flush();
	R.unmatchedHover = {
		resets: (D.cascadeResets ?? 0) - hr0,
		cascades: (D.cascadeRuns ?? 0) - hc0,
		hostBuilds: (D.hostBuilds ?? 0) - hh0,
		hoverGenDelta: D.hoverGen() - hg0,
	};

	// Phase 3: pressing the injected .dj-btn must style .dj-orb via fastInj with 0 resets and 0 hostBuilds.
	const btnId = btn._vid;
	const mc0 = D.cascadeRuns ?? 0;
	const mr0 = D.cascadeResets ?? 0;
	const mh0 = D.hostBuilds ?? 0;
	D.event({ target: { kind: "node", id: btnId }, type: "active", data: { down: true } });
	D.flush();
	const downOpacity = getComputedStyle(orb).opacity;
	const downTransform = getComputedStyle(orb).transform;
	D.event({ target: { kind: "host", id: "" }, type: "active", data: { down: false } });
	D.flush();
	const upOpacity = getComputedStyle(orb).opacity;
	R.matchingInjectedActive = {
		resets: (D.cascadeResets ?? 0) - mr0,
		cascades: (D.cascadeRuns ?? 0) - mc0,
		hostBuilds: (D.hostBuilds ?? 0) - mh0,
		downOpacity,
		downTransform,
		upOpacity,
	};

	// Phase 4: pressing a host element with a matching :active rule styles it without resetting the page.
	const pressHost = document.querySelector(".host-press-target");
	const ph0 = D.cascadeResets ?? 0;
	const pc0 = D.cascadeRuns ?? 0;
	D.event({ target: { kind: "host", id: "press-host" }, type: "active", data: { down: true } });
	D.flush();
	const hostDownOpacity = getComputedStyle(pressHost).opacity;
	D.event({ target: { kind: "host", id: "" }, type: "active", data: { down: false } });
	D.flush();
	const hostUpOpacity = getComputedStyle(pressHost).opacity;
	R.matchingHostActive = {
		resets: (D.cascadeResets ?? 0) - ph0,
		cascades: (D.cascadeRuns ?? 0) - pc0,
		hostDownOpacity,
		hostUpOpacity,
	};

	// Phase 5: pressing a TIDAL host button listed in CASCADE.states.active
	// without any author rule styling it must skip invalidation cleanly.
	const tc0 = D.cascadeRuns ?? 0;
	const tr0 = D.cascadeResets ?? 0;
	const th0 = D.hostBuilds ?? 0;
	for (let i = 0; i < 10; i++) {
		D.event({ target: { kind: "host", id: "tidal-plain-btn" }, type: "active", data: { down: true } });
		D.flush();
		D.event({ target: { kind: "host", id: "" }, type: "active", data: { down: false } });
		D.flush();
	}
	R.tidalPlainActive = {
		resets: (D.cascadeResets ?? 0) - tr0,
		cascades: (D.cascadeRuns ?? 0) - tc0,
		hostBuilds: (D.hostBuilds ?? 0) - th0,
	};

	// Phase 6: detaching a pressed element cleanly clears :active without resetting the page.
	const dr0 = D.cascadeResets ?? 0;
	D.event({ target: { kind: "node", id: btnId }, type: "active", data: { down: true } });
	D.flush();
	btn.remove();
	D.flush();
	R.detachedActive = {
		resets: (D.cascadeResets ?? 0) - dr0,
		orbOpacityAfterRemove: getComputedStyle(orb).opacity,
	};
};
setTimeout(ready, 10);
"##,
    );
    let mut t = large_host_tree(150, 0.0);
    t.nodes.push(HostNode {
        key: "press-host".into(),
        parent: Some("footer-player".into()),
        tag: Cow::Borrowed("button"),
        attrs: vec![(Cow::Borrowed("class"), Cow::Borrowed("host-press-target"))],
        text: Some("Press".into()),
        rect: Some([10.0, 10.0, 80.0, 30.0]),
        value: None,
        scroll: None,
        stand_in: false,
    });
    t.nodes.push(HostNode {
        key: "tidal-plain-btn".into(),
        parent: Some("footer-player".into()),
        tag: Cow::Borrowed("a"),
        attrs: vec![(Cow::Borrowed("class"), Cow::Borrowed("_button_11682af"))],
        text: Some("Plain".into()),
        rect: Some([100.0, 10.0, 80.0, 30.0]),
        value: None,
        scroll: None,
        stand_in: false,
    });
    luna.sync_dom(Arc::new(t));
    let r = results_until(&luna, &dir, 15, |v| v.get("detachedActive").is_some());

    assert_eq!(
        r["unmatchedActive"]["resets"], 0,
        "unmatched clicks wiped cascade cache: {r}"
    );
    assert_eq!(
        r["unmatchedActive"]["cascades"], 0,
        "unmatched clicks ran cascades: {r}"
    );
    assert_eq!(
        r["unmatchedActive"]["hostBuilds"], 0,
        "unmatched clicks rebuilt hosts: {r}"
    );
    assert_eq!(
        r["unmatchedActive"]["patches"], 0,
        "unmatched clicks sent overlay patches: {r}"
    );

    assert_eq!(
        r["unmatchedHover"]["resets"], 0,
        "unmatched hover reset cascade: {r}"
    );
    assert_eq!(
        r["unmatchedHover"]["cascades"], 0,
        "unmatched hover ran cascades: {r}"
    );
    assert_eq!(
        r["unmatchedHover"]["hoverGenDelta"], 0,
        "unmatched hover bumped hoverGen: {r}"
    );
    assert_eq!(
        r["unmatchedHover"]["hostBuilds"], 0,
        "unmatched hover rebuilt hosts: {r}"
    );

    assert_eq!(r["matchingInjectedActive"]["downOpacity"], "0.4", "{r}");
    assert_eq!(r["matchingInjectedActive"]["upOpacity"], "1", "{r}");
    assert_eq!(
        r["matchingInjectedActive"]["resets"], 0,
        "matching injected :active reset cascade: {r}"
    );
    assert_eq!(
        r["matchingInjectedActive"]["hostBuilds"], 0,
        "matching injected :active broke fastInj: {r}"
    );
    assert!(
        r["matchingInjectedActive"]["cascades"].as_u64().unwrap() <= 8,
        "matching injected :active cascaded too many elements: {r}"
    );

    assert_eq!(r["matchingHostActive"]["hostDownOpacity"], "0.5", "{r}");
    assert_eq!(r["matchingHostActive"]["hostUpOpacity"], "1", "{r}");
    assert_eq!(
        r["matchingHostActive"]["resets"], 0,
        "matching host :active reset cascade: {r}"
    );
    assert!(
        r["matchingHostActive"]["cascades"].as_u64().unwrap() <= 8,
        "matching host :active cascaded too many elements: {r}"
    );

    assert_eq!(
        r["tidalPlainActive"]["resets"], 0,
        "plain TIDAL button click reset cascade: {r}"
    );
    assert_eq!(
        r["tidalPlainActive"]["cascades"], 0,
        "plain TIDAL button click ran cascades: {r}"
    );
    assert_eq!(
        r["tidalPlainActive"]["hostBuilds"], 0,
        "plain TIDAL button click rebuilt hosts: {r}"
    );

    assert_eq!(r["detachedActive"]["resets"], 0, "{r}");
    assert_eq!(
        r["detachedActive"]["orbOpacityAfterRemove"], "1",
        "detached pressed element kept stale :active style: {r}"
    );
    finish(luna, dir);
}

#[test]
fn spam_click_burst_does_not_starve_animation_frames() {
    let (luna, _host, dir) = start(
        r##"
const D = globalThis.__lunaTestDom;
const st = document.createElement("style");
st.textContent = `.dj-btn:active .dj-orb { transform: scale(0.9); }`;
document.head.append(st);

const canvas = document.createElement("canvas");
canvas.width = 64;
canvas.height = 64;
Object.assign(canvas.style, {
	position: "fixed",
	inset: "0",
	pointerEvents: "none",
	mixBlendMode: "screen",
});
document.body.append(canvas);
const ctx = canvas.getContext("2d");

let clicks = 0;
document.addEventListener("mousedown", () => { clicks++; }, true);

let frames = 0;
let resetsAtStart = 0;
let measuring = false;
let lastT = 0;
let maxGap = 0;
const draw = (t) => {
	ctx.clearRect(0, 0, 64, 64);
	ctx.fillStyle = `rgba(255, 255, 255, ${(frames % 10 + 1) / 10})`;
	ctx.fillRect(0, 0, 16, 16);
	if (measuring) {
		frames++;
		if (lastT > 0) maxGap = Math.max(maxGap, t - lastT);
		lastT = t;
	}
	requestAnimationFrame(draw);
};
requestAnimationFrame(draw);

window.addEventListener("click", (ev) => {
	if (ev.detail === 99) {
		D.flush();
		measuring = true;
		frames = 0;
		lastT = 0;
		maxGap = 0;
		resetsAtStart = D.cascadeResets ?? 0;
		R.started = true;
	} else if (ev.detail === 100) {
		measuring = false;
		R.done = {
			frames,
			maxGap,
			clicks,
			resets: (D.cascadeResets ?? 0) - resetsAtStart,
		};
	}
});
"##,
    );
    luna.set_focused(true);
    luna.sync_dom(Arc::new(large_host_tree(150, 0.0)));
    overlay_until(&luna, 10, |o| o.active);
    luna.dom_event(DomEvent {
        target: DomTarget::Host(String::new()),
        kind: "click".into(),
        data: json!({ "detail": 99 }),
    });
    results_until(&luna, &dir, 10, |v| v.get("started") == Some(&json!(true)));

    // Spam 20 rapid clicks (active down + mousedown + active up + mouseup + click)
    // spaced over ~300 ms while the 60 FPS canvas rAF loop runs.
    for i in 0..20 {
        let row = format!("perf-row:{i}");
        luna.dom_event(DomEvent {
            target: DomTarget::Host(row.clone()),
            kind: "active".into(),
            data: json!({ "down": true }),
        });
        luna.dom_event(DomEvent {
            target: DomTarget::Host(row.clone()),
            kind: "mousedown".into(),
            data: json!({ "button": 0 }),
        });
        std::thread::sleep(Duration::from_millis(8));
        luna.dom_event(DomEvent {
            target: DomTarget::Host(String::new()),
            kind: "active".into(),
            data: json!({ "down": false }),
        });
        luna.dom_event(DomEvent {
            target: DomTarget::Host(row.clone()),
            kind: "mouseup".into(),
            data: json!({ "button": 0 }),
        });
        luna.dom_event(DomEvent {
            target: DomTarget::Host(row),
            kind: "click".into(),
            data: json!({ "detail": 1 }),
        });
        std::thread::sleep(Duration::from_millis(8));
    }
    luna.dom_event(DomEvent {
        target: DomTarget::Host(String::new()),
        kind: "click".into(),
        data: json!({ "detail": 100 }),
    });
    let r = results_until(&luna, &dir, 15, |v| v.get("done").is_some());
    assert_eq!(
        r["done"]["resets"], 0,
        "spam clicks caused full CSS cascade resets: {r}"
    );
    assert!(
        r["done"]["frames"].as_u64().unwrap() >= 8,
        "animation frames starved during spam clicks: {r}"
    );
    assert!(
        r["done"]["maxGap"].as_f64().unwrap() < 120.0,
        "animation frame stalled during spam clicks: {r}"
    );
    finish(luna, dir);
}
