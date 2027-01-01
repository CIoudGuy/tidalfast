//! TIDAL's own custom properties (`tidal_tokens.json`): plugins' scripts read
//! TIDAL's values, their CSS is drawn with them, the window's colours take
//! their place in another look, and a token draws as its colour does.

use egui::{Align2, Pos2, Rect, vec2};
use serde_json::{Value, json};

use super::dom::{DomOverlay, Injected, Position, VNode};
use super::dom_tests::{finish, overlay_until, results_until, start, tree};
use super::tidal_tokens::page;
use crate::theme::Palette;
use crate::ui::plugin_dom as pd;
use crate::ui::plugin_slots::{self, css};

/// Every token of `page(dark)` as a script reads it: variables filled in.
fn read(dark: bool) -> Value {
    let page = page(dark);
    let value = |v: &String| Value::from(css::resolve_vars(v, page));
    page.iter().map(|(k, v)| (k.clone(), value(v))).collect()
}

/// `getComputedStyle` answers each of TIDAL's own values as they are inside
/// its page's app box, whose class sets some of them.
#[test]
fn scripts_read_tidals_values() {
    let names = serde_json::to_string(&page(true).keys().collect::<Vec<_>>()).unwrap();
    let (luna, _host, dir) = start(&format!(
        r##"
const names = {names};
const app = document.body.appendChild(document.createElement("div"));
app.className = "is-desktop-app";
const page = getComputedStyle(app);
R.page = Object.fromEntries(names.map((n) => [n, page.getPropertyValue(n)]));
R.none = page.getPropertyValue("--no-token-of-tidals");
const box = document.body.appendChild(document.createElement("div"));
box.style.cssText = "width: var(--sidebarWidth); color: var(--market-core-emphasis-fill-color, red); --headerHeight: 5px";
const own = getComputedStyle(box);
R.box = [own.width, own.color, own.getPropertyValue("--headerHeight"), own.getPropertyValue("--miniPlayerHeight")];
R.done = true;
"##
    ));
    let r = results_until(&luna, &dir, 20, |r| r["done"] == true);
    let want = read(true);
    let wrong: Vec<String> = want
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, value)| r["page"][name.as_str()] != **value)
        .map(|(name, value)| format!("{name}: {} for {value}", r["page"][name.as_str()]))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(r["none"], "");
    let emphasis = css::color(want["--market-core-emphasis-fill-color"].as_str().unwrap());
    let [w, c, own, inherited] = [0, 1, 2, 3].map(|i| r["box"][i].as_str().unwrap());
    assert_eq!(w, want["--sidebarWidth"]);
    assert_eq!(css::color(c), emphasis, "{c}");
    assert_eq!((own, inherited), ("5px", "88px"));
    finish(luna, dir);
}

/// In the light look and in a theme a script reads the window's colours, and
/// TIDAL's again once the look is its own.
#[test]
fn scripts_read_the_windows_colours() {
    let (luna, _host, dir) = start(
        r##"
const names = ["--wave-color-solid-base-fill", "--wave-color-solid-accent-fill", "--sidebarWidth"];
const el = document.body.appendChild(document.createElement("div"));
setInterval(() => {
	const cs = getComputedStyle(el);
	R.now = names.map((n) => cs.getPropertyValue(n)).join(" ");
}, 20);
"##,
    );
    let sees = |want: &str| {
        let r = results_until(&luna, &dir, 20, |r| r["now"] == want);
        assert_eq!(r["now"], want);
    };
    let tidals = format!(
        "{} {} 240px",
        page(true)["--wave-color-solid-base-fill"],
        page(true)["--wave-color-solid-accent-fill"]
    );
    sees(&tidals);
    let mut theme = Palette::dark();
    theme.themed = true;
    theme.window = egui::Color32::from_rgb(0x10, 0x14, 0x1c);
    theme.accent = egui::Color32::from_rgb(0xff, 0x44, 0xaa);
    luna.sync_theme_palette(&theme);
    sees("#10141c #ff44aa 240px");
    luna.sync_theme_palette(&Palette::dark());
    sees(&tidals);
    let light = Palette::light();
    let hex = |c: egui::Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    luna.sync_theme_palette(&light);
    sees(&format!(
        "{} {} 240px",
        hex(light.window),
        hex(light.accent)
    ));
    finish(luna, dir);
}

/// A plugin's rules take TIDAL's sizes, layers and gradients, whatever they
/// say for a page that has none, and leave its colours to the window.
#[test]
fn rules_take_tidals_values() {
    let (luna, _host, dir) = start(
        r##"
const style = document.head.appendChild(document.createElement("style"));
style.textContent = `.tok {
	position: fixed;
	width: var(--sidebarWidth, 9px);
	height: calc(100px - var(--headerHeight) + var(--no-token, 1px));
	border-radius: var(--market-button-border-radius);
	z-index: var(--z-index-high);
	background-image: var(--user-profile-linear-gradient);
	color: var(--wave-color-text-main, red);
	border: 1px solid var(--no-token, var(--market-core-divider-20-color));
}`;
const el = document.createElement("div");
el.className = "tok";
el.id = "tok";
el.textContent = "tok";
document.body.append(el);
"##,
    );
    luna.sync_dom(tree());
    let find = |o: &DomOverlay| {
        o.injected
            .iter()
            .flat_map(|i| &i.nodes)
            .find(|n| n.attrs.iter().any(|(k, v)| k == "id" && v == "tok"))
            .cloned()
    };
    let overlay = overlay_until(&luna, 20, |o| {
        find(o).is_some_and(|n| n.style.width.is_some())
    });
    let s = find(&overlay).unwrap().style;
    let page = page(true);
    let as_drawn = |v: &Option<String>| css::resolve_vars(v.as_deref().unwrap_or_default(), page);
    assert_eq!(s.width.as_deref(), Some("240px"));
    assert_eq!(s.border_radius.as_deref(), Some("6px"));
    assert_eq!(s.z_index.as_deref(), Some(page["--z-index-high"].as_str()));
    let height = css::length(&as_drawn(&s.height), 16.0, 0.0, [1400.0, 900.0]);
    assert_eq!(height, Some(100.0 - 56.0 + 1.0));
    let gradient = as_drawn(&s.background_image);
    assert!(css::func(&gradient, "linear-gradient").is_some(), "{s:#?}");
    // The window's, which is TIDAL's white here and not the page's red.
    assert_eq!(s.color.as_deref().map(|c| c.contains("var(")), Some(true));
    assert_eq!(css::color(&as_drawn(&s.color)), Some(egui::Color32::WHITE));
    assert!(as_drawn(&s.border).ends_with(&page["--market-core-divider-20-color"]));
    finish(luna, dir);
}

/// What `node`, in the light or dark look, draws: its shapes, and the pixels
/// of the pictures made for them.
fn drawn(node: &Value) -> String {
    let nodes: Vec<VNode> = serde_json::from_value(json!([node])).unwrap();
    pd::test_viewport([400.0, 300.0]);
    pd::test_overlay(Some(DomOverlay {
        version: 1,
        injected: vec![Injected {
            anchor: "slot".into(),
            position: Position::After,
            nodes,
        }],
        ..DomOverlay::default()
    }));
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut seen = String::new();
    for frame in 0..4 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            time: Some(f64::from(frame) * 0.1),
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            pd::themed_palette(Palette::dark());
            plugin_slots::at(
                ui,
                "slot",
                Position::After,
                egui::pos2(10.0, 100.0),
                Align2::LEFT_CENTER,
            );
        });
        for (id, deltas) in &out.textures_delta.set {
            if *id != egui::TextureId::default() {
                for delta in deltas {
                    let egui::ImageData::Color(image) = &delta.image;
                    seen.push_str(&format!("{id:?} {:?}\n", image.pixels));
                }
            }
        }
        out.textures_delta.clear();
        seen.push_str(&format!("{:?}\n", out.shapes));
    }
    pd::test_overlay(None);
    seen
}

/// Wherever a plugin's style takes a colour, naming TIDAL's token draws what
/// the colour itself does.
#[test]
fn a_token_draws_as_its_colour() {
    let plain = page(true)["--wave-color-solid-accent-fill"].clone();
    let [text, area] = [
        json!({ "width": "120px", "height": "40px", "font-size": "20px" }),
        json!({ "width": "120px", "height": "40px", "background-color": "#202020" }),
    ];
    let mut same = Vec::new();
    let mut unseen = Vec::new();
    let mut check = |what: &str, node: Value| {
        let with = |colour: &str| {
            let s = node.to_string().replace("@", colour);
            drawn(&serde_json::from_str(&s).unwrap())
        };
        let token = with("var(--wave-color-solid-accent-fill)");
        if token != with(&plain) {
            same.push(what.to_string());
        }
        if token == with("#ff8000") {
            unseen.push(what.to_string());
        }
    };
    let boxed = |base: &Value, style: Value| {
        let mut all = base.as_object().unwrap().clone();
        all.extend(style.as_object().unwrap().clone());
        json!({ "id": 1, "tag": "div", "style": all, "children": [
            { "id": 2, "tag": "#text", "text": "Words" },
        ] })
    };
    for (base, style) in [
        (&text, json!({ "color": "@" })),
        (&text, json!({ "background-color": "@" })),
        (
            &text,
            json!({ "background-image": "linear-gradient(90deg, @, transparent)" }),
        ),
        (
            &text,
            json!({ "background-image": "radial-gradient(circle, @, transparent 70%)" }),
        ),
        (
            &text,
            json!({ "background-image": "conic-gradient(@, transparent)" }),
        ),
        (
            &text,
            json!({ "background-image": "linear-gradient(@, #000)", "background-clip": "text", "color": "transparent" }),
        ),
        (&text, json!({ "text-shadow": "1px 1px @" })),
        (&text, json!({ "text-shadow": "0 0 8px @" })),
        (&area, json!({ "border": "2px solid @" })),
        (
            &area,
            json!({ "border": "2px dashed @", "border-radius": "6px" }),
        ),
        (
            &area,
            json!({ "border": "2px solid #000", "border-color": "@ #000 #fff #000" }),
        ),
        (
            &area,
            json!({ "outline": "2px solid @", "outline-offset": "2px" }),
        ),
        (&area, json!({ "box-shadow": "0 0 6px 2px @" })),
        (&area, json!({ "box-shadow": "inset 0 0 6px 2px @" })),
        (&area, json!({ "filter": "drop-shadow(0 0 6px @)" })),
    ] {
        check(&style.to_string(), boxed(base, style));
    }
    let mut hidden = boxed(&text, json!({ "color": "@" }));
    hidden["style"]["animation"] = "none".into();
    check("text with an animation", hidden);
    for (kind, style) in [
        (
            "fill",
            json!({ "fill": "@", "width": "24px", "height": "24px" }),
        ),
        (
            "stroke",
            json!({ "stroke": "@", "stroke-width": "2px", "width": "24px", "height": "24px" }),
        ),
        (
            "current",
            json!({ "color": "@", "width": "24px", "height": "24px" }),
        ),
    ] {
        let paint = if kind == "current" {
            " fill=\"currentColor\""
        } else {
            ""
        };
        check(
            &format!("svg {kind}"),
            json!({ "id": 1, "tag": "svg", "style": style,
                "markup": format!("<svg viewBox=\"0 0 24 24\"{paint}><path d=\"M2 2h20v20z\"/></svg>") }),
        );
    }
    check(
        "svg attribute",
        json!({ "id": 1, "tag": "svg", "style": { "width": "24px", "height": "24px" },
            "markup": "<svg viewBox='0 0 24 24'><path fill='@' d='M2 2h20v20z'/></svg>" }),
    );
    for part in ["track", "thumb"] {
        let mut range = json!({ "id": 1, "tag": "input", "value": "50",
            "attrs": [["type", "range"], ["min", "0"], ["max", "100"]],
            "style": { "width": "120px", "height": "16px" },
            "track": { "height": "4px", "background-color": "#333" },
            "thumb": { "width": "12px", "height": "12px", "background-color": "#eee" } });
        range[part]["background-color"] = "@".into();
        check(&format!("range {part}"), range);
    }
    check(
        "select",
        json!({ "id": 1, "tag": "select", "value": "a",
            "style": { "width": "120px", "height": "30px", "border": "2px solid @", "color": "@" },
            "children": [{ "id": 2, "tag": "option", "text": "a", "value": "a" }] }),
    );
    for tag in ["button", "input", "textarea"] {
        check(
            tag,
            json!({ "id": 1, "tag": tag, "value": "Words",
                "style": { "width": "120px", "height": "30px", "border": "2px solid @", "color": "@" },
                "children": [{ "id": 2, "tag": "#text", "text": "Words" }] }),
        );
    }
    check(
        "scrollbar-color",
        json!({ "id": 1, "tag": "div",
            "style": { "width": "120px", "height": "40px", "overflow": "auto", "scrollbar-color": "@ #000" },
            "children": [{ "id": 2, "tag": "div", "style": { "height": "400px", "width": "20px", "background-color": "#222" } }] }),
    );
    assert!(same.is_empty(), "a token is not its colour in {same:#?}");
    assert!(unseen.is_empty(), "the colour does not show in {unseen:#?}");
}
