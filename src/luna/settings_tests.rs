//! A plugin's `Settings` must show everything its developer put there:
//! `@luna/ui` components, MUI, plain `<input>`/`<button>`/`<select>`
//! elements, hooks, plugin-made sub-components. Each test installs a small
//! plugin written the way real store plugins write theirs (shapes taken from
//! the sweep: clear-favorites' plain elements, mpv's select with a divider,
//! VolumeScroll's numbers, quickExclusiveMode's keybind field...), renders
//! its settings and drives the controls.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use super::*;

const HEADER: &str = r#"var core = luna?.core?.modules?.["@luna/core"];
var React = luna?.core?.modules?.react;
var ui = luna?.core?.modules?.["@luna/ui"];
var mui = luna?.core?.modules?.["@mui/material"];
const h = React.createElement;
export const unloads = new Set();
const store = await core.ReactiveStore.getPluginStorage("SetTest", { on: false, step: 5, name: "luna", mode: "a", volume: 30 });
"#;

fn serve_plugin(version: u32, hash: &str, body: &str) -> (String, Files) {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(
        "/SetTest.json".into(),
        json!({ "name": "SetTest", "version": format!("{version}.0.0"), "hash": hash })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/SetTest.mjs".into(),
        format!("{HEADER}{body}").into_bytes(),
    );
    (serve(files.clone()), files)
}

/// Installs `body` with the Plugins tab open, where its settings show.
fn start_in(dir: &std::path::Path, body: &str) -> (Luna, String) {
    let (luna, base) = start_in_closed(dir, body);
    luna.set_settings_open(true);
    (luna, base)
}

fn start_in_closed(dir: &std::path::Path, body: &str) -> (Luna, String) {
    let (base, _files) = serve_plugin(1, "s1", body);
    let luna = Luna::start(config(dir), Arc::new(MockHost::default())).unwrap();
    luna.install(&format!("{base}/SetTest.mjs"));
    (luna, base)
}

/// Installs `body` (which defines `Settings`) and waits for its tree.
fn start(body: &str) -> (Luna, PathBuf) {
    let dir = temp_dir("settings");
    let (luna, _) = start_in(&dir, body);
    wait_until(&luna, 30, |s| {
        plugin(s, "SetTest")
            .is_some_and(|p| p.status == PluginStatus::Running && p.settings.is_some())
    });
    (luna, dir)
}

fn tree(luna: &Luna) -> SettingsNode {
    plugin(&luna.snapshot(), "SetTest")
        .and_then(|p| p.settings.clone())
        .expect("settings tree")
}

/// One line per node: `kind:title=value`.
fn describe(t: &SettingsNode) -> Vec<String> {
    let mut out = Vec::new();
    t.walk(&mut |n| {
        let title = |m: &SettingsMeta| m.title.clone().unwrap_or_default();
        match n {
            SettingsNode::Group { meta, .. } => {
                if meta.title.is_some() {
                    out.push(format!("group:{}", title(meta)));
                }
            }
            SettingsNode::Switch { meta, checked, .. } => {
                out.push(format!("switch:{}={checked}", title(meta)))
            }
            SettingsNode::KeyCapture { meta, value, .. } => {
                out.push(format!("keys:{}={value}", title(meta)))
            }
            SettingsNode::Crashed { error } => out.push(format!("crashed:{error}")),
            SettingsNode::Divider => out.push("divider".into()),
            SettingsNode::Number {
                meta,
                value,
                slider,
                ..
            } => out.push(format!(
                "{}:{}={value}",
                if *slider == Some(true) {
                    "slider"
                } else {
                    "number"
                },
                title(meta)
            )),
            SettingsNode::Text {
                meta,
                value,
                secure,
                multiline,
                ..
            } => out.push(format!(
                "{}:{}={value}",
                if *secure {
                    "secure"
                } else if *multiline == Some(true) {
                    "textarea"
                } else {
                    "text"
                },
                title(meta)
            )),
            SettingsNode::Select {
                meta,
                value,
                options,
                ..
            } => out.push(format!(
                "select:{}={}[{}]",
                title(meta),
                value
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or(value.to_string()),
                options
                    .iter()
                    .map(|o| o.label.clone())
                    .collect::<Vec<_>>()
                    .join(",")
            )),
            SettingsNode::Button { label, .. } => out.push(format!("button:{label}")),
            SettingsNode::File { meta, value, .. } => {
                out.push(format!("file:{}={value}", title(meta)))
            }
            SettingsNode::Color { meta, value, .. } => {
                out.push(format!("color:{}={value}", title(meta)))
            }
            SettingsNode::Range { meta, values, .. } => out.push(format!(
                "range:{}={}..{}",
                title(meta),
                values[0],
                values[1]
            )),
            SettingsNode::Link { text, href } => out.push(format!("link:{text}>{href}")),
            SettingsNode::Label { text, title, .. } => out.push(format!(
                "{}:{text}",
                if *title == Some(true) {
                    "title"
                } else {
                    "text"
                }
            )),
        }
    });
    out
}

fn id_of(t: &SettingsNode, title: &str) -> String {
    let mut found = None;
    t.walk(&mut |n| {
        let (meta, id) = match n {
            SettingsNode::Switch { meta, id, .. }
            | SettingsNode::Number { meta, id, .. }
            | SettingsNode::Text { meta, id, .. }
            | SettingsNode::Select { meta, id, .. }
            | SettingsNode::File { meta, id, .. }
            | SettingsNode::Color { meta, id, .. }
            | SettingsNode::Range { meta, id, .. } => (Some(meta), Some(id)),
            SettingsNode::Button { label, id, meta } if meta.title.is_none() => {
                if label == title {
                    found.get_or_insert(id.clone());
                }
                (None, None)
            }
            SettingsNode::Button { meta, id, .. } => (Some(meta), Some(id)),
            _ => (None, None),
        };
        if let (Some(m), Some(id)) = (meta, id)
            && m.title.clone().unwrap_or_default() == title
        {
            found.get_or_insert(id.clone());
        }
    });
    found.unwrap_or_else(|| panic!("no control titled {title} in {:#?}", describe(t)))
}

fn send(luna: &Luna, title: &str, v: SettingValue) {
    let id = id_of(&tree(luna), title);
    luna.settings_input("SetTest", &id, v);
}

fn until(luna: &Luna, mut cond: impl FnMut(&[String]) -> bool) -> Vec<String> {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        luna.sync(Duration::from_secs(10));
        let now = plugin(&luna.snapshot(), "SetTest")
            .and_then(|p| p.settings.as_ref())
            .map(describe)
            .unwrap_or_default();
        if cond(&now) {
            return now;
        }
        assert!(Instant::now() < end, "the settings stay {now:#?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn stored(dir: &std::path::Path) -> Value {
    super::storage::read_json(
        &dir.join("settings")
            .join(format!("{}.json", safe_name("SetTest"))),
    )
    .map(|v| v["SetTest"].clone())
    .unwrap_or(Value::Null)
}

#[test]
fn plain_elements_become_native_controls() {
    // Shape of squadgazzz/clear-favorites and meowarex/element-hider: no
    // @luna/ui at all, just React DOM elements and local state.
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const [typed, setTyped] = React.useState("");
	const [busy, setBusy] = React.useState(false);
	const [vol, setVol] = React.useState(30);
	const [on, setOn] = React.useState(true);
	const [color, setColor] = React.useState("b");
	return h("div", { style: { padding: 8 } },
		h("h3", null, "Clear favorites"),
		h("p", { style: { fontSize: 12 } }, "Removes ", h("strong", null, "every"), " favourite."),
		h("div", { style: { marginBottom: "12px" } },
			h("label", null, "Type ", h("strong", null, "DELETE"), " to confirm:"),
			h("input", { type: "text", value: typed, onChange: (e) => setTyped(e.target.value), placeholder: "DELETE", disabled: busy })),
		h("label", null, h("input", { type: "checkbox", checked: on, onChange: (e) => setOn(e.target.checked) }), " Notify me"),
		h("label", { htmlFor: "vol" }, "Volume"),
		h("input", { id: "vol", type: "range", min: 0, max: 100, step: 5, value: vol, onChange: (e) => setVol(Number(e.target.value)) }),
		h("select", { value: color, onChange: (e) => setColor(e.target.value), "aria-label": "Colour" },
			h("option", { value: "a" }, "Amber"), h("option", { value: "b" }, "Blue")),
		h("textarea", { value: "notes", onChange: () => {}, "aria-label": "Notes" }),
		h("div", { style: { display: "flex", gap: 8 } },
			h("button", { onClick: () => setBusy(true), disabled: typed !== "DELETE" }, "Clear All Favorites"),
			busy && h("button", { onClick: () => setBusy(false) }, "Cancel")),
		h("hr"), h("svg", null, h("path", { d: "M0 0" })));
};
"#,
    );
    let d = describe(&tree(&luna));
    assert!(d.contains(&"title:Clear favorites".to_string()), "{d:?}");
    assert!(
        d.contains(&"text:Removes every favourite.".to_string()),
        "{d:?}"
    );
    assert!(
        d.contains(&"text:Type DELETE to confirm:=".to_string()),
        "{d:?}"
    );
    assert!(d.contains(&"switch:Notify me=true".to_string()), "{d:?}");
    assert!(d.contains(&"slider:Volume=30".to_string()), "{d:?}");
    assert!(
        d.contains(&"select:Colour=b[Amber,Blue]".to_string()),
        "{d:?}"
    );
    assert!(d.contains(&"textarea:Notes=notes".to_string()), "{d:?}");
    assert!(
        d.contains(&"button:Clear All Favorites".to_string()),
        "{d:?}"
    );
    assert!(!d.iter().any(|l| l.contains("Cancel")), "{d:?}");

    // The controls reach the component's own handlers.
    send(&luna, "Notify me", SettingValue::Bool(false));
    send(&luna, "Volume", SettingValue::Number(55.0));
    send(&luna, "Colour", SettingValue::Json(json!("a")));
    let d = until(&luna, |d| d.contains(&"slider:Volume=55".to_string()));
    assert!(d.contains(&"switch:Notify me=false".to_string()), "{d:?}");
    assert!(
        d.contains(&"select:Colour=a[Amber,Blue]".to_string()),
        "{d:?}"
    );
}

#[test]
fn a_typed_confirmation_gates_a_button_and_conditional_buttons_come_and_go() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const [typed, setTyped] = React.useState("");
	const [busy, setBusy] = React.useState(false);
	return h("div", null,
		h("input", { type: "text", value: typed, onChange: (e) => setTyped(e.target.value), "aria-label": "Confirm" }),
		h("button", { onClick: () => setBusy(true), disabled: typed !== "DELETE" }, "Clear"),
		busy && h("button", { onClick: () => setBusy(false) }, "Cancel"));
};
"#,
    );
    let t = tree(&luna);
    let mut disabled = None;
    t.walk(&mut |n| {
        if let SettingsNode::Button { label, meta, .. } = n
            && label == "Clear"
        {
            disabled = Some(meta.disabled);
        }
    });
    assert_eq!(disabled, Some(Some(true)));
    send(&luna, "Confirm", SettingValue::Text("DELETE".into()));
    until(&luna, |d| d.contains(&"text:Confirm=DELETE".to_string()));
    let id = id_of(&tree(&luna), "Clear");
    luna.settings_input("SetTest", &id, SettingValue::Click);
    let d = until(&luna, |d| d.contains(&"button:Cancel".to_string()));
    assert!(d.contains(&"button:Clear".to_string()), "{d:?}");
}

/// colorama-lyrics' colour picker is a grid of empty buttons with only a
/// background: they were all labelled "Run".
#[test]
fn a_button_with_only_a_background_is_named_by_it() {
    let (luna, _dir) = start(
        r##"
export const Settings = () => h("div", null,
	h("button", { onClick: () => {}, style: { background: "#ff0000" } }),
	h("button", { onClick: () => {}, style: { backgroundColor: "#00ff00" } }),
	h("button", { onClick: () => {}, "aria-label": "Close" }),
	h("button", { onClick: () => {} }));
"##,
    );
    let t = tree(&luna);
    let mut labels = Vec::new();
    t.walk(&mut |n| {
        if let SettingsNode::Button { label, .. } = n {
            labels.push(label.clone());
        }
    });
    assert_eq!(labels, ["#ff0000", "#00ff00", "Close", "Run"]);
}

/// colorama-lyrics' picker is a window-wide fixed backdrop button and a fixed
/// card over it: they must not sit in the list as ordinary rows.
#[test]
fn a_fixed_backdrop_and_card_are_marked_to_draw_over_the_window() {
    let (luna, _dir) = start(
        r##"
export const Settings = () => h("div", null,
	h("button", { onClick: () => {} }, "Open"),
	h("button", { "aria-label": "Close picker", onClick: () => {}, style: { position: "fixed", top: 0, left: 0, right: 0, bottom: 0 } }),
	h("div", { style: { position: "fixed", top: "50%", left: "50%" } },
		h("button", { onClick: () => {}, style: { background: "#ff0000" } })));
"##,
    );
    let t = tree(&luna);
    let (mut scrims, mut overlays, mut plain) = (0, 0, Vec::new());
    t.walk(&mut |n| match n {
        SettingsNode::Button { meta, label, .. } if meta.scrim == Some(true) => {
            assert_eq!(label, "Close picker");
            scrims += 1;
        }
        SettingsNode::Group { meta, children } if meta.overlay == Some(true) => {
            assert_eq!(children.len(), 1);
            overlays += 1;
        }
        SettingsNode::Button { label, .. } => plain.push(label.clone()),
        _ => {}
    });
    assert_eq!((scrims, overlays), (1, 1));
    // The card's swatch is drawn inside the overlay, not among the rows.
    assert_eq!(plain, ["Open", "#ff0000"]);
}

#[test]
fn radio_buttons_of_one_group_become_a_select() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const [v, setV] = React.useState("b");
	return h("div", null, ["a", "b", "c"].map((x) =>
		h("label", { key: x }, h("input", { type: "radio", name: "pick", value: x, checked: v === x, onChange: () => setV(x) }), " Option " + x.toUpperCase())));
};
"#,
    );
    let d = describe(&tree(&luna));
    assert_eq!(d, vec!["select:=b[Option A,Option B,Option C]"], "{d:?}");
    let id = id_of(&tree(&luna), "");
    luna.settings_input("SetTest", &id, SettingValue::Json(json!("c")));
    until(&luna, |d| d == ["select:=c[Option A,Option B,Option C]"]);
}

/// A label around a control names that control, as HTML's implicit label
/// does: its first words are the control's title, the rest its
/// description. Radio rows of a label each holding a title line and a
/// description line gave the second option the first one's description
/// for a name, and left the last option's lines loose under the select.
#[test]
fn a_label_around_a_control_names_that_control_only() {
    let (luna, _dir) = start(
        r#"
const row = (name, value, label, desc, checked, set) =>
	h("label", { key: value }, h("input", { type: "radio", name, checked, onChange: () => set(value) }),
		h("div", null, h("div", null, label), h("div", null, desc)));
export const Settings = () => {
	const [v, setV] = React.useState("closest");
	const [on, setOn] = React.useState(true);
	return h("div", null,
		h("label", null, h("input", { type: "checkbox", checked: on, onChange: () => setOn(!on) }), h("div", null, h("div", null, "Loop"), h("div", null, "Plays the list again"))),
		h("div", null, "Choice"),
		row("pick", "closest", "Closest version", "Same album and length", v === "closest", setV),
		row("pick", "quality", "Best quality", "Hi-Res when there is one", v === "quality", setV));
};
"#,
    );
    let t = tree(&luna);
    let d = describe(&t);
    assert_eq!(
        d,
        vec![
            "switch:Loop=true",
            "text:Choice",
            "select:=0[Closest version,Best quality]"
        ],
        "{d:?}"
    );
    let descs = |t: &SettingsNode| {
        let mut out = Vec::new();
        t.walk(&mut |n| match n {
            SettingsNode::Switch { meta, .. } | SettingsNode::Select { meta, .. } => {
                out.push(meta.desc.clone().unwrap_or_default())
            }
            _ => {}
        });
        out
    };
    assert_eq!(descs(&t), ["Plays the list again", "Same album and length"]);
    // The radios have no `value` (each is "on"): the plugin tells them
    // apart by their own handlers, so each option still picks its own.
    let mut pick = None;
    t.walk(&mut |n| {
        if let SettingsNode::Select { id, options, .. } = n {
            pick = Some((id.clone(), options[1].value.clone()));
        }
    });
    let (id, value) = pick.unwrap();
    luna.settings_input("SetTest", &id, SettingValue::Json(value));
    until(&luna, |d| {
        d.get(2).map(String::as_str) == Some("select:=1[Closest version,Best quality]")
    });
    assert_eq!(
        descs(&tree(&luna)),
        ["Plays the list again", "Hi-Res when there is one"]
    );
}

/// Inline elements side by side run into one line, and a horizontal margin
/// or padding between them is a gap there, as Chromium draws it: a title
/// and its count in spans with `margin-left` read "Favorites 712 tracks",
/// not "Favorites712 tracks". Spans with no room between them still join.
#[test]
fn a_margin_between_inline_words_is_a_gap() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => h("div", null,
	h("div", null, h("span", null, "Favorites"), h("span", { style: { marginLeft: "8px" } }, 712, " tracks")),
	h("div", null, h("span", { style: { paddingRight: 4 } }, "A"), h("span", null, "B")),
	h("div", null, h("span", { style: { margin: "0 0 0 6px" } }, "C"), h("span", { style: { marginLeft: "0px" } }, "D")),
	h("div", null, "1", "/", "63"));
"#,
    );
    let d = describe(&tree(&luna));
    assert_eq!(
        d,
        vec![
            "text:Favorites 712 tracks",
            "text:A B",
            "text:CD",
            "text:1/63"
        ],
        "{d:?}"
    );
}

#[test]
fn bundled_mui_markup_keeps_its_labels() {
    // What MUI's TextField, FormControlLabel+Switch and Slider render.
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const [name, setName] = React.useState("x");
	const [on, setOn] = React.useState(false);
	const [lvl, setLvl] = React.useState(3);
	return h("div", { className: "MuiStack-root" },
		h("div", { className: "MuiFormControl-root MuiTextField-root" },
			h("label", { className: "MuiInputLabel-root" }, "Display name"),
			h("div", { className: "MuiInputBase-root" }, h("input", { className: "MuiInputBase-input", value: name, onChange: (e) => setName(e.target.value) }),
				h("fieldset", { "aria-hidden": "true" }, h("legend", null, h("span", null, "Display name"))))),
		h("label", { className: "MuiFormControlLabel-root" },
			h("span", { className: "MuiSwitch-root" }, h("span", { className: "MuiSwitch-switchBase" }, h("input", { type: "checkbox", className: "MuiSwitch-input", checked: on, onChange: (e) => setOn(e.target.checked) }), h("span", { className: "MuiSwitch-thumb" }))),
			h("span", { className: "MuiTypography-root" }, "Scrobble")),
		h("span", { className: "MuiSlider-root" }, h("input", { type: "range", min: 1, max: 9, value: lvl, "aria-label": "Level", onChange: (e) => setLvl(Number(e.target.value)) })));
};
"#,
    );
    let d = describe(&tree(&luna));
    assert!(d.contains(&"text:Display name=x".to_string()), "{d:?}");
    assert!(d.contains(&"switch:Scrobble=false".to_string()), "{d:?}");
    assert!(d.contains(&"slider:Level=3".to_string()), "{d:?}");
    assert_eq!(d.len(), 3, "{d:?}");
    send(&luna, "Scrobble", SettingValue::Bool(true));
    send(&luna, "Display name", SettingValue::Text("Ada".into()));
    until(&luna, |d| {
        d.contains(&"switch:Scrobble=true".to_string())
            && d.contains(&"text:Display name=Ada".to_string())
    });
}

#[test]
fn the_mui_module_draws_stack_typography_slider_select_and_friends() {
    let (luna, dir) = start(
        r#"
export const Settings = () => {
	const [mode, setMode] = React.useState(store.mode);
	const [vol, setVol] = React.useState(store.volume);
	const [on, setOn] = React.useState(store.on);
	return h(mui.Stack, { spacing: 2 },
		h(mui.Typography, { variant: "h6" }, "Playback"),
		h(mui.Typography, { variant: "body2" }, "Tune the sound."),
		h(mui.Tooltip, { title: "tip" }, h(mui.FormControlLabel, { label: "Normalise", control: h(mui.Switch, { checked: on, onChange: (e, c) => setOn((store.on = c)) }) })),
		h(mui.Slider, { "aria-label": "Volume", min: 0, max: 100, value: vol, onChange: (e, v) => setVol((store.volume = v)) }),
		h(mui.TextField, { label: "Name", size: "small", defaultValue: "ada" }),
		h(mui.Divider, null),
		h(mui.Select, { value: mode, onChange: (e) => setMode((store.mode = e.target.value)) }, h(mui.MenuItem, { value: "a" }, "Mode A"), h(mui.ListSubheader, null, "More"), h(mui.MenuItem, { value: "b" }, "Mode B")),
		h(mui.Button, { variant: "contained", onClick: () => (store.clicked = true) }, "Reset"),
		h(mui.SomethingNew, null, "still shown"));
};
"#,
    );
    let d = describe(&tree(&luna));
    assert_eq!(
        d,
        vec![
            "title:Playback",
            "text:Tune the sound.",
            "switch:Normalise=false",
            "slider:Volume=30",
            "text:Name=ada",
            "divider",
            "select:=a[Mode A,Mode B]",
            "button:Reset",
            "text:still shown",
        ],
        "{d:?}"
    );
    send(&luna, "Volume", SettingValue::Number(70.0));
    send(&luna, "Normalise", SettingValue::Bool(true));
    send(&luna, "Name", SettingValue::Text("grace".into()));
    let id = id_of(&tree(&luna), "");
    luna.settings_input("SetTest", &id, SettingValue::Json(json!("b")));
    let id = id_of(&tree(&luna), "Reset");
    luna.settings_input("SetTest", &id, SettingValue::Click);
    let d = until(&luna, |d| d.contains(&"slider:Volume=70".to_string()));
    assert!(
        d.contains(&"text:Name=grace".to_string()),
        "uncontrolled field keeps the input: {d:?}"
    );
    assert!(d.contains(&"select:=b[Mode A,Mode B]".to_string()), "{d:?}");
    wait_until(&luna, 10, |_| stored(&dir)["clicked"] == json!(true));
    let s = stored(&dir);
    assert_eq!(
        (s["volume"].as_f64(), s["on"].clone(), s["mode"].clone()),
        (Some(70.0), json!(true), json!("b"))
    );
}

/// Each node says which `@luna/ui` or MUI component made it, and a
/// button its `variant`, so the page draws it in that component's look
/// (TidaLuna's stepper, its contained button); plain HTML says none.
#[test]
fn nodes_name_the_component_that_made_them() {
    let (luna, _dir) = start(
        r#"
export const Settings = () =>
	h(ui.LunaSettings, null,
		h(ui.LunaNumberSetting, { title: "Step", value: 2, onNumber: () => {} }),
		h(mui.Button, { variant: "outlined", onClick: () => {} }, "Go"),
		h(mui.TextField, { label: "Name", value: "", onChange: () => {} }),
		h("input", { type: "text", "aria-label": "Plain", value: "", onChange: () => {} }));
"#,
    );
    let t = tree(&luna);
    let mut seen = Vec::new();
    t.walk(&mut |n| {
        let meta = match n {
            SettingsNode::Group { meta, .. }
            | SettingsNode::Number { meta, .. }
            | SettingsNode::Button { meta, .. }
            | SettingsNode::Text { meta, .. } => meta,
            _ => return,
        };
        seen.push((meta.mui.clone(), meta.variant.clone()));
    });
    let some = |s: &str| Some(s.to_string());
    for want in [
        (some("LunaSettings"), None),
        (some("LunaNumberSetting"), None),
        (some("Button"), some("outlined")),
        (some("TextField"), None),
        (None, None),
    ] {
        assert!(seen.contains(&want), "{want:?} in {seen:?}");
    }
}

#[test]
fn luna_ui_components_keep_titles_descriptions_ranges_and_options() {
    let (luna, _dir) = start(
        r#"
const Row = ({ n }) => h(ui.LunaSwitchSetting, { title: "Row " + n, desc: "sub " + n, checked: n % 2 === 0 });
export const Settings = () => {
	const [step, setStep] = React.useState(store.step);
	const [items, setItems] = React.useState([1, 2, 3]);
	return h(ui.LunaSettings, { title: "Group", desc: "About it" },
		h(ui.LunaNumberSetting, { title: "Step", desc: h(React.Fragment, null, "See ", h(ui.LunaLink, { href: "https://example.com/doc" }, "docs")), value: step, min: 1, max: 10, onNumber: (n) => setStep((store.step = n)) }),
		h(ui.LunaSecureTextSetting, { title: "Token", value: "s3cret", onChange: () => {} }),
		h(ui.LunaTextSetting, { title: "Keybind", value: "Click to set", onFocus() {}, onKeyDown() {} }),
		h(ui.LunaTextSetting, { title: "Notes", multiline: true, rows: 3, defaultValue: "n" }),
		h(ui.LunaSelectSetting, { title: "Device", value: "auto", onChange: () => {} }, h(ui.LunaSelectItem, { value: "auto" }, "Default"), h(mui.Divider, { key: "d" }), h(React.Fragment, { key: "f" }, h(ui.LunaSelectItem, { value: "usb" }, "USB DAC"))),
		h(ui.LunaSwitchSetting, { title: "Uncontrolled", value: true }),
		h(ui.LunaSwitchSetting, { title: "Busy", loading: true, checked: false }),
		h(ui.LunaButtonSetting, { title: "Wipe", desc: "careful", onClick: () => (store.wiped = true) }),
		h(ui.SpinningButton, { title: "Rescan", onClick: () => {} }),
		h(ui.LunaTrashButton, { onClick: () => {} }),
		h(ui.LunaAuthorDisplay, { author: { name: "Ada" } }),
		h(ui.LunaSetting, { title: "Custom", desc: "wraps a child" }, h("input", { type: "number", min: 0, max: 3, defaultValue: 2 })),
		items.map((n) => h(Row, { key: n, n })));
};
"#,
    );
    let t = tree(&luna);
    let d = describe(&t);
    for want in [
        "group:Group",
        "number:Step=5",
        "secure:Token=s3cret",
        // onKeyDown without onChange: a key recorder (quickExclusiveMode).
        "keys:Keybind=Click to set",
        "textarea:Notes=n",
        "select:Device=auto[Default,USB DAC]",
        "switch:Uncontrolled=true",
        "switch:Busy=false",
        "button:Rescan",
        "button:Delete",
        "text:by Ada",
        "group:Custom",
        "number:=2",
        "switch:Row 1=false",
        "switch:Row 2=true",
        "switch:Row 3=false",
    ] {
        assert!(
            d.iter().any(|l| l.starts_with(want) || l == want),
            "missing {want} in {d:?}"
        );
    }
    let mut meta = None;
    t.walk(&mut |n| {
        if let SettingsNode::Number {
            meta: m, min, max, ..
        } = n
            && m.title.as_deref() == Some("Step")
        {
            meta = Some((m.clone(), *min, *max));
        }
        if let SettingsNode::Switch { meta, .. } = n
            && meta.title.as_deref() == Some("Busy")
        {
            assert_eq!(meta.disabled, Some(true));
        }
    });
    let (m, min, max) = meta.unwrap();
    assert_eq!((min, max), (Some(1.0), Some(10.0)));
    assert_eq!(m.links.unwrap()[0].href, "https://example.com/doc");
    // A number outside min/max is refused, as LunaNumber refuses it.
    send(&luna, "Step", SettingValue::Number(99.0));
    send(&luna, "Step", SettingValue::Number(7.0));
    until(&luna, |d| d.contains(&"number:Step=7".to_string()));
    // An uncontrolled switch follows the user.
    send(&luna, "Uncontrolled", SettingValue::Bool(false));
    until(&luna, |d| {
        d.contains(&"switch:Uncontrolled=false".to_string())
    });
}

#[test]
fn hooks_context_reducers_lazy_parts_and_class_components_render() {
    let (luna, _dir) = start(
        r#"
const Ctx = React.createContext("dflt");
const reducer = (s, a) => (a === "inc" ? s + 1 : s);
class Legacy extends React.Component {
	constructor(p) { super(p); this.state = { n: 1 }; }
	render() { return h(ui.LunaSwitchSetting, { title: "Legacy " + this.props.tag, checked: this.state.n > 0, onChange: () => this.setState({ n: 0 }) }); }
}
const Themed = React.memo(() => h(ui.LunaButtonSetting, { title: "Ctx " + React.useContext(Ctx) }));
const Fwd = React.forwardRef((p, ref) => h("div", { ref }, p.children));
const Lazy = React.lazy(() => Promise.resolve({ default: () => h(ui.LunaButtonSetting, { title: "Lazy loaded" }) }));
export const Settings = () => {
	const [n, dispatch] = React.useReducer(reducer, 0);
	const ref = React.useRef(7);
	const memo = React.useMemo(() => ref.current * 2, []);
	const [derived, setDerived] = React.useState(0);
	if (derived === 0) setDerived(1); // setState during render
	const [ready, setReady] = React.useState(false);
	React.useEffect(() => { setReady(true); return () => {}; }, []);
	const cb = React.useCallback(() => dispatch("inc"), []);
	return h(React.Fragment, null,
		h(ui.LunaButtonSetting, { title: "Count " + n, onClick: cb }),
		h(ui.LunaTitle, { title: "memo " + memo + " derived " + derived + " ready " + ready }),
		h(Ctx.Provider, { value: "from provider" }, h(Themed)),
		h(Fwd, null, h(Legacy, { tag: "A" })),
		h(React.Suspense, { fallback: null }, h(Lazy)),
		[h(ui.LunaButton, { key: "x" }, "In array")],
		null, false, undefined);
};
"#,
    );
    let d = until(&luna, |d| {
        d.contains(&"title:memo 14 derived 1 ready true".to_string())
            && d.contains(&"button:Lazy loaded".to_string())
    });
    for want in [
        "button:Count 0",
        "button:Ctx from provider",
        "switch:Legacy A=true",
        "button:In array",
    ] {
        assert!(
            d.iter().any(|l| l.starts_with(want)),
            "missing {want} in {d:?}"
        );
    }
    send(&luna, "Count 0", SettingValue::Click);
    until(&luna, |d| d.contains(&"button:Count 1".to_string()));
    send(&luna, "Legacy A", SettingValue::Bool(false));
    until(&luna, |d| d.contains(&"switch:Legacy A=false".to_string()));
}

#[test]
fn a_component_that_throws_does_not_empty_the_panel() {
    let (luna, _dir) = start(
        r#"
const Broken = () => { throw new Error("kaput"); };
const Wrapper = ({ children }) => { throw new Error("wrapper"); };
export const Settings = () => h(ui.LunaSettings, null,
	h(ui.LunaSwitchSetting, { title: "Before", checked: true }),
	h(Broken),
	h(Wrapper, null, h(ui.LunaSwitchSetting, { title: "Inside wrapper", checked: true })),
	h({ $$typeof: Symbol.for("react.something_new") , nope: 1 }, null, "unknown thing text"),
	h(ui.LunaSwitchSetting, { title: "After", checked: false }));
"#,
    );
    let d = describe(&tree(&luna));
    assert!(d.contains(&"switch:Before=true".to_string()), "{d:?}");
    assert!(d.contains(&"switch:After=false".to_string()), "{d:?}");
    assert!(
        d.contains(&"switch:Inside wrapper=true".to_string()),
        "children survive a throwing wrapper: {d:?}"
    );
    assert!(d.iter().any(|l| l.contains("kaput")), "{d:?}");
    assert!(d.iter().any(|l| l.contains("unknown thing text")), "{d:?}");
}

/// Rows with the same key, and a button without one beside rows with a key
/// like its place: each control still acts for itself, as on a page.
#[test]
fn rows_with_the_same_key_are_each_their_own_control() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const [on, setOn] = React.useState([false, false]);
	const [last, say] = React.useState("none");
	const flip = (i) => setOn((v) => v.map((x, n) => (n === i ? !x : x)));
	return h("div", null,
		on.map((checked, i) => h(ui.LunaSwitchSetting, { key: "same", title: "Switch " + i, checked, onChange: () => flip(i) })),
		h("button", { onClick: () => say("clear") }, "Clear"),
		...["a", "b"].map((name, i) => h("button", { key: i + 1, onClick: () => say(name) }, "Row " + name)),
		h("p", null, "last " + last));
};
"#,
    );
    send(&luna, "Switch 0", SettingValue::Bool(true));
    until(&luna, |d| {
        d.contains(&"switch:Switch 0=true".to_string())
            && d.contains(&"switch:Switch 1=false".to_string())
    });
    send(&luna, "Clear", SettingValue::Click);
    until(&luna, |d| d.iter().any(|l| l.contains("last clear")));
}

/// `placeholder={30}` is words as well: the field stays a field.
#[test]
fn a_number_as_placeholder_or_title_keeps_the_field() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => h("div", null,
	h("input", { type: "number", title: 5, placeholder: 30, defaultValue: 7 }),
	h(ui.LunaTextSetting, { title: "Limit", placeholder: 100, defaultValue: "x" }));
"#,
    );
    let d = describe(&tree(&luna));
    assert_eq!(d, vec!["number:5=7", "text:Limit=x"], "{d:?}");
}

/// Words that are not an element's children: HTML put in as it is, a label
/// that is an element, and what MUI's parts take as `title` or `primary`.
#[test]
fn words_that_are_not_children_reach_the_panel() {
    let (luna, _dir) = start(
        r#"
const html = (__html) => ({ dangerouslySetInnerHTML: { __html } });
export const Settings = () => h("div", null,
	h("p", html("<b>Bold</b> &amp; plain<style>.a {}</style>")),
	h("button", { onClick() {}, ...html("<i>Go</i>") }),
	h(mui.TextField, { label: h("span", null, "API ", h("b", null, "key")), defaultValue: "x" }),
	h(mui.CardHeader, { title: "Sync", subheader: "Every hour", action: h("button", { onClick() {} }, "Now") }),
	h(mui.List, null,
		h(mui.ListItem, { secondaryAction: h("button", { onClick() {} }, "Remove") },
			h(mui.ListItemText, { primary: "One", secondary: "first" }))),
	h(mui.Alert, { action: h("button", { onClick() {} }, "Undo") }, "Gone"));
"#,
    );
    let d = describe(&tree(&luna));
    assert_eq!(
        d,
        vec![
            "text:Bold & plain",
            "button:Go",
            "text:API key=x",
            "text:Sync",
            "text:Every hour",
            "button:Now",
            "text:One",
            "text:first",
            "button:Remove",
            "text:Gone",
            "button:Undo",
        ],
        "{d:?}"
    );
}

/// A field's helper text is shown under what the setting itself says.
#[test]
fn a_helper_text_goes_with_the_description() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => h(ui.LunaTextSetting, { title: "Cover", desc: "Its address", helperText: "Enter an http(s) link", value: "x" });
"#,
    );
    let mut desc = None;
    tree(&luna).walk(&mut |n| {
        if let SettingsNode::Text { meta, .. } = n {
            desc = meta.desc.clone();
        }
    });
    assert_eq!(desc.as_deref(), Some("Its address\nEnter an http(s) link"));
}

#[test]
fn settings_survive_a_restart_and_a_plugin_update() {
    let body = r#"
export const Settings = () => {
	const [step, setStep] = React.useState(store.step);
	const [name, setName] = React.useState(store.name);
	return h(ui.LunaSettings, null,
		h(ui.LunaNumberSetting, { title: "Step", value: step, onNumber: (n) => setStep((store.step = n)) }),
		h(ui.LunaTextSetting, { title: "Name", value: name, onChange: (e) => setName((store.name = e.target.value)) }));
};
"#;
    let dir = temp_dir("settings-persist");
    let (base, files) = serve_plugin(1, "s1", body);
    let luna = Luna::start(config(&dir), Arc::new(MockHost::default())).unwrap();
    luna.set_settings_open(true);
    luna.install(&format!("{base}/SetTest.mjs"));
    wait_until(&luna, 30, |s| {
        plugin(s, "SetTest").is_some_and(|p| p.settings.is_some())
    });
    send(&luna, "Step", SettingValue::Number(9.0));
    send(&luna, "Name", SettingValue::Text("kept".into()));
    until(&luna, |d| {
        d.contains(&"number:Step=9".to_string()) && d.contains(&"text:Name=kept".to_string())
    });
    wait_until(&luna, 10, |_| stored(&dir)["step"].as_f64() == Some(9.0));
    drop(luna);

    // Restart: same data directory, nothing installed again.
    let luna = Luna::start(config(&dir), Arc::new(MockHost::default())).unwrap();
    luna.set_settings_open(true);
    wait_until(&luna, 30, |s| {
        plugin(s, "SetTest").is_some_and(|p| p.settings.is_some())
    });
    let d = until(&luna, |d| d.contains(&"number:Step=9".to_string()));
    assert!(d.contains(&"text:Name=kept".to_string()), "{d:?}");

    // Update: new version and hash, the values stay under the same key.
    files.lock().unwrap().insert(
        "/SetTest.json".into(),
        json!({ "name": "SetTest", "version": "2.0.0", "hash": "s2" })
            .to_string()
            .into_bytes(),
    );
    files.lock().unwrap().insert(
        "/SetTest.mjs".into(),
        format!("{HEADER}{body}\nstore.updated = true;").into_bytes(),
    );
    luna.install(&format!("{base}/SetTest.mjs"));
    wait_until(&luna, 30, |_| stored(&dir)["updated"] == json!(true));
    let d = until(&luna, |d| d.contains(&"number:Step=9".to_string()));
    assert!(d.contains(&"text:Name=kept".to_string()), "{d:?}");
    assert_eq!(stored(&dir)["name"], json!("kept"));
}

/// TidaLuna renders a plugin's `Settings` only on its Plugins tab
/// (LunaPluginSettings): never at load, unmounted when the tab closes, and
/// not while the user folded them away. A Settings component that fetches
/// at mount (playlist-tools lists the user's playlists) must not run before
/// the tab opens.
#[test]
fn settings_mount_only_while_the_plugins_tab_shows_them() {
    let dir = temp_dir("settings-mount");
    let (luna, _) = start_in_closed(
        &dir,
        r#"
export const Settings = () => {
	React.useEffect(() => {
		store.mounts = (store.mounts ?? 0) + 1;
		return () => void (store.unmounts = (store.unmounts ?? 0) + 1);
	}, []);
	return h(ui.LunaSettings, null, h(ui.LunaSwitchSetting, { title: "On", checked: store.on }));
};
setTimeout(() => void (store.later = true), 300);
"#,
    );
    // Loaded and settled, the tab never opened: nothing mounted.
    wait_until(&luna, 30, |s| {
        plugin(s, "SetTest").is_some_and(|p| p.status == PluginStatus::Running && p.has_settings)
    });
    wait_until(&luna, 10, |_| stored(&dir)["later"] == json!(true));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(stored(&dir)["mounts"], Value::Null, "{:?}", stored(&dir));
    assert!(
        plugin(&luna.snapshot(), "SetTest")
            .unwrap()
            .settings
            .is_none()
    );

    // The tab opens: mounted and drawn once.
    luna.set_settings_open(true);
    wait_until(&luna, 10, |s| {
        plugin(s, "SetTest").is_some_and(|p| p.settings.is_some())
    });
    wait_until(&luna, 10, |_| stored(&dir)["mounts"] == json!(1));
    assert_eq!(describe(&tree(&luna)), ["switch:On=false"]);

    // It closes: unmounted (the effect's cleanup runs).
    luna.set_settings_open(false);
    wait_until(&luna, 10, |_| stored(&dir)["unmounts"] == json!(1));

    // Folded away, the tab opening does not mount them; unfolded, it does.
    luna.set_hide_settings("SetTest", true);
    luna.set_settings_open(true);
    std::thread::sleep(std::time::Duration::from_millis(500));
    luna.sync(std::time::Duration::from_secs(5));
    assert_eq!(stored(&dir)["mounts"], json!(1));
    luna.set_hide_settings("SetTest", false);
    wait_until(&luna, 10, |_| stored(&dir)["mounts"] == json!(2));
}

/// Every control kind store plugins use, written the way they write it:
/// a change reaches the plugin's own store value (read by the plugin from
/// elsewhere, not from the control), is kept across a restart, and the page
/// draws it again from that value.
#[test]
fn every_control_kind_reaches_the_plugins_value_live_and_survives_a_restart() {
    let body = r#"
export const Settings = () => {
	const [on, setOn] = React.useState(store.on);
	const [n, setN] = React.useState(store.step);
	const [name, setName] = React.useState(store.name);
	const [mode, setMode] = React.useState(store.mode);
	const [tok, setTok] = React.useState(store.token ?? "");
	const [chk, setChk] = React.useState(!!store.chk);
	const [num, setNum] = React.useState(store.raw ?? 1);
	return h(ui.LunaSettings, { title: "All" },
		h(ui.LunaSwitchSetting, { title: "Switch", checked: on, onChange: (_, checked) => setOn((store.on = checked)) }),
		h(ui.LunaNumberSetting, { title: "Number", value: n, min: 0, max: 100, onNumber: (v) => setN((store.step = v)) }),
		h(ui.LunaTextSetting, { title: "Text", value: name, onChange: (e) => setName((store.name = e.target.value)) }),
		h(ui.LunaSecureTextSetting, { title: "Secret", value: tok, onChange: (e) => setTok((store.token = e.target.value)) }),
		h(ui.LunaSelectSetting, { title: "Select", value: mode, onChange: (e) => setMode((store.mode = e.target.value)) }, h(ui.LunaSelectItem, { value: "a" }, "A"), h(ui.LunaSelectItem, { value: "b" }, "B")),
		h(ui.LunaSetting, { title: "Custom check" }, h("input", { type: "checkbox", "aria-label": "Chk", checked: chk, onChange: (e) => setChk((store.chk = e.target.checked)) })),
		h(ui.LunaSetting, { title: "Custom number" }, h("input", { type: "number", "aria-label": "Raw", value: num, onChange: (e) => setNum((store.raw = Number(e.target.value))) })));
};
// The plugin reads its values from elsewhere, as an event handler would.
setInterval(() => void (store.seen = [store.on, store.step, store.name, store.token, store.mode, store.chk, store.raw].join("|")), 40);
"#;
    let dir = temp_dir("settings-kinds");
    let (luna, _) = start_in(&dir, body);
    wait_until(&luna, 30, |s| {
        plugin(s, "SetTest").is_some_and(|p| p.settings.is_some())
    });
    send(&luna, "Switch", SettingValue::Bool(true));
    send(&luna, "Number", SettingValue::Number(42.0));
    send(&luna, "Text", SettingValue::Text("hello".into()));
    send(&luna, "Secret", SettingValue::Text("tok".into()));
    send(&luna, "Select", SettingValue::Json(json!("b")));
    send(&luna, "Chk", SettingValue::Bool(true));
    send(&luna, "Raw", SettingValue::Number(7.0));
    wait_until(&luna, 10, |_| {
        stored(&dir)["seen"] == json!("true|42|hello|tok|b|true|7")
    });
    let want = |d: &[String]| {
        [
            "switch:Switch=true",
            "number:Number=42",
            "text:Text=hello",
            "secure:Secret=tok",
            "select:Select=b[A,B]",
            "switch:Chk=true",
            "number:Raw=7",
        ]
        .iter()
        .all(|w| d.contains(&w.to_string()))
    };
    let d = until(&luna, |d| want(d));
    drop(luna);

    let luna = Luna::start(config(&dir), Arc::new(MockHost::default())).unwrap();
    luna.set_settings_open(true);
    wait_until(&luna, 30, |s| {
        plugin(s, "SetTest").is_some_and(|p| p.settings.is_some())
    });
    let d2 = until(&luna, |d| want(d));
    assert_eq!(d, d2);
}

/// A select's `disabled` item is a placeholder: MUI's menu shows it dimmed
/// and never picks it, and with `displayEmpty` the empty value shows that
/// item's words (TidalEQ's "Choose a preset..." over its presets). The
/// page gets both, and an input naming the disabled item changes nothing.
#[test]
fn a_disabled_item_is_shown_and_never_picked() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const [picked, setPicked] = React.useState("none");
	return h(ui.LunaSettings, null,
		h(ui.LunaSelectSetting, { title: "Preset", value: "", displayEmpty: true, onChange: (e) => setPicked(String(e.target.value)) },
			h(ui.LunaSelectItem, { value: "", disabled: true }, "Choose one"),
			h(ui.LunaSelectItem, { value: "flat" }, "Flat")),
		h(ui.LunaTextSetting, { title: "Picked", value: picked }));
};
"#,
    );
    let t = tree(&luna);
    let mut select = None;
    t.walk(&mut |n| {
        if let SettingsNode::Select {
            id,
            options,
            display_empty,
            ..
        } = n
        {
            select = Some((id.clone(), options.clone(), *display_empty));
        }
    });
    let (id, options, display_empty) = select.expect("the select");
    assert_eq!(display_empty, Some(true));
    assert_eq!(
        options.iter().map(|o| o.disabled).collect::<Vec<_>>(),
        [Some(true), None]
    );
    luna.settings_input("SetTest", &id, SettingValue::Json(json!("")));
    luna.sync(std::time::Duration::from_secs(5));
    let d = describe(&tree(&luna));
    assert!(d.contains(&"text:Picked=none".to_string()), "{d:?}");
    luna.settings_input("SetTest", &id, SettingValue::Json(json!("flat")));
    let d = until(&luna, |d| d.contains(&"text:Picked=flat".to_string()));
    assert!(d.contains(&"text:Picked=flat".to_string()), "{d:?}");
}

/// A plugin hears of its text field what it hears in TidaLuna: each edit as
/// it is made, Enter (TiDLoad adds the link then, tidal-remote the device)
/// and that it was left. What it makes of the text comes back, and the field
/// stays the same one when a row comes in above it. It heard of the text
/// only once the field was left, and of no key.
#[test]
fn a_text_field_is_heard_as_the_user_is_in_it() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const [name, setName] = React.useState("");
	const [added, setAdded] = React.useState([]);
	const [log, setLog] = React.useState("");
	const note = (e) => setLog((l) => `${l} ${e.type}${e.key ? `:${e.key}` : ""}`);
	return h("div", null,
		added.map((n) => h("p", { key: n }, `Added ${n}`)),
		h("input", {
			"aria-label": "Device",
			value: name,
			onFocus: note,
			onBlur: note,
			onChange: (e) => {
				note(e);
				setName(e.target.value.toUpperCase());
			},
			onKeyDown: (e) => {
				note(e);
				if (e.key !== "Enter") return;
				setAdded([...added, name]);
				setName("");
			},
		}),
		h("p", null, `Heard${log}`));
};
"#,
    );
    let id = id_of(&tree(&luna), "Device");
    let field = || {
        let mut at = None;
        tree(&luna).walk(&mut |n| {
            if let SettingsNode::Text {
                id, value, heard, ..
            } = n
            {
                at = Some((id.clone(), value.clone(), *heard));
            }
        });
        at.expect("the field")
    };
    let did = |input| luna.settings_input("SetTest", &id, SettingValue::Field(input));
    let typed = |text: &str, edit| FieldInput::Typed {
        text: text.into(),
        edit,
    };
    did(typed("a", 4));
    until(&luna, |d| d.contains(&"text:Device=A".to_string()));
    assert_eq!(field(), (id.clone(), "A".into(), 4));
    did(typed("Ab", 9));
    did(FieldInput::Key("Enter".into()));
    until(&luna, |d| d.contains(&"text:Added AB".to_string()));
    assert_eq!(field(), (id.clone(), String::new(), 9));
    did(FieldInput::Left);
    let d = until(&luna, |d| d.iter().any(|l| l.contains("blur")));
    let heard = "text:Heard focus change change keydown:Enter blur";
    assert!(d.contains(&heard.to_string()), "{d:?}");
}

/// A panel's elements are elements to the plugin that made them: a `ref`
/// holds one, and an event's target is asked for its row or measured. The
/// refs stayed empty and the targets had only a value.
#[test]
fn a_panels_refs_and_event_targets_are_elements() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const own = React.useRef(null);
	const field = React.useRef(null);
	const [said, say] = React.useState("");
	const press = (e) => {
		e.preventDefault();
		field.current.value = "set";
		say([
			e.target === own.current,
			e.currentTarget.closest(".row").dataset.id,
			e.target.closest(".row").querySelector("input") === field.current,
			own.current.tagName,
			typeof own.current.getBoundingClientRect().width,
			e.nativeEvent instanceof MouseEvent,
			field.current.value,
		].join());
	};
	return h("div", null,
		h("div", { className: "row", "data-id": "7" },
			h("input", { ref: field, defaultValue: "first", "aria-label": "Name" }),
			h("button", { ref: own, onClick: press }, "Press")),
		h("p", null, `Said ${said}`));
};
"#,
    );
    let mut button = None;
    tree(&luna).walk(&mut |n| {
        if let SettingsNode::Button { id, .. } = n {
            button = Some(id.clone());
        }
    });
    luna.settings_input("SetTest", &button.expect("the button"), SettingValue::Click);
    until(&luna, |d| {
        d.contains(&"text:Said true,7,true,BUTTON,number,true,set".to_string())
    });
}

/// Drawing a panel does not count as changing the app's page, nor does what a
/// plugin does with the panel's own elements: the page is listed among what a
/// plugin does only once its own code touches it.
#[test]
fn a_panel_alone_does_not_use_the_page() {
    let (luna, _dir) = start(
        r#"
export const Settings = () => {
	const [on, setOn] = React.useState(false);
	const box = React.useRef(null);
	React.useEffect(() => {
		const el = box.current;
		el.getBoundingClientRect();
		el.classList.toggle("on", on);
		el.style.opacity = on ? "1" : ".5";
		el.querySelector("p").title = "state";
		el.onscroll = () => {};
		const seen = new ResizeObserver(() => {});
		seen.observe(el);
		return () => seen.disconnect();
	}, [on]);
	return h("div", { ref: box },
		h("button", { onClick: () => setOn(!on) }, "Turn"),
		h("p", null, on ? "It is on" : "It is off"),
		h("button", { onClick: () => document.body.appendChild(document.createElement("i")) }, "Mark"));
};
"#,
    );
    let buttons = || {
        let mut ids = Vec::new();
        tree(&luna).walk(&mut |n| {
            if let SettingsNode::Button { id, .. } = n {
                ids.push(id.clone());
            }
        });
        ids
    };
    let uses = || plugin(&luna.snapshot(), "SetTest").unwrap().uses_dom;
    let press = |i: usize| luna.settings_input("SetTest", &buttons()[i], SettingValue::Click);
    press(0);
    until(&luna, |d| d.contains(&"text:It is on".to_string()));
    luna.sync(std::time::Duration::from_secs(5));
    let logs = plugin(&luna.snapshot(), "SetTest").unwrap().logs.clone();
    assert!(!uses(), "only its own panel: {logs:#?}");
    press(1);
    wait_until(&luna, 15, |s| plugin(s, "SetTest").unwrap().uses_dom);
}
