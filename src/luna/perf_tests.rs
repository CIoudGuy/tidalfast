//! Performance regression tests and runtime parity hardening tests.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::dom::{HostNode, HostTree, VNode};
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
                    format!("_row_a1b2c3d perf-row-{}", i % 8),
                ),
                (Cow::Borrowed("role"), "row".to_owned()),
                (Cow::Borrowed("data-test"), "perf-row".to_owned()),
            ],
            text: None,
            rect: Some([0.0, i as f32 * 40.0 + rect_offset, 800.0, 40.0]),
            value: None,
            scroll: None,
        });
        for j in 0..3 {
            t.nodes.push(HostNode {
                key: format!("perf-cell:{i}:{j}"),
                parent: Some(row_key.clone()),
                tag: Cow::Borrowed("span"),
                attrs: vec![(Cow::Borrowed("class"), format!("_cell_e4f5a6b cell-{j}"))],
                text: Some(format!("cell-{i}-{j}")),
                rect: Some([j as f32 * 100.0, i as f32 * 40.0 + rect_offset, 100.0, 40.0]),
                value: None,
                scroll: None,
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
            attrs: vec![(Cow::Borrowed("class"), "new-row".to_owned())],
            text: Some("hi".to_owned()),
            rect: Some([0.0, 0.0, 10.0, 10.0]),
            value: None,
            scroll: None,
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
        attrs: vec![(Cow::Borrowed("class"), "empty-box".to_owned())],
        text: None,
        rect: Some([0.0, 0.0, 40.0, 40.0]),
        value: None,
        scroll: None,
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
        attrs: vec![(Cow::Borrowed("id"), "ps-target".to_owned())],
        text: None,
        rect: Some([0.0, 0.0, 20.0, 20.0]),
        value: None,
        scroll: None,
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
	host.append(panelA, panelB);
	D.flush();
	R.built1 = true;

	setTimeout(() => {
		const b0 = D.hostBuilds ?? 0;
		panelB.textContent = "v2";
		D.flush();
		R.built2 = { hostBuilds: (D.hostBuilds ?? 0) - b0 };
	}, 60);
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
	if (core?.redux?.store?.subscribe) {
		core.redux.store.subscribe(() => {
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
const snap = () => ({
	el: !!document.querySelector("#clean-me-el"),
	style: !!document.querySelector("#clean-me-style"),
	fonts: document.fonts.size,
	adopted: document.adoptedStyleSheets.length,
});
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
            if v.get("state").and_then(|s| s.get("el")) == Some(&json!(true)) {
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
