//! Round 64: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only), drawn by the app on the demo's album page.

use std::collections::BTreeMap;

use super::dom::DomOverlay;
use super::dom_anchors::keys;
use super::theme_round41_tests as r41;
use crate::ui::plugin_slots::css;

/// The album page drawn with Luna on and no theme, then under `css` once
/// it styles `key`: the second overlay and the boxes drawn under it.
fn themed_album(
    name: &str,
    css: &str,
    key: &str,
) -> (
    egui::Context,
    crate::app::App,
    DomOverlay,
    BTreeMap<String, [f32; 4]>,
) {
    let (ctx, mut app) = r41::demo_app("album:alb0", Some("queue"));
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    let mut o = r41::styled(name, css, &plain, key);
    o.version = 2;
    let boxes = r41::boxes(&r41::drawn(&ctx, &mut app, o.clone()));
    (ctx, app, o, boxes)
}

/// Chromium draws a border in whole device pixels: a width of one pixel or
/// more is rounded down, a thinner one is left as it is (TIDAL 2.47.0 under
/// Sugarcoat: the player bar's `border-width: 1.5px` is one pixel row; the
/// cotton candy family's `.14em` of 14 points is 1). Tidalfast drew the
/// width as written, so those lines were two pixels, the second faint.
#[test]
fn a_border_width_is_whole_device_pixels() {
    css::set_device_scale(1.0);
    assert_eq!(css::border("1.5px solid red").map(|b| b.0), Some(1.0));
    assert_eq!(css::border(".14em solid red").map(|b| b.0), Some(1.0));
    assert_eq!(css::border(".2em solid red").map(|b| b.0), Some(2.0));
    assert_eq!(css::border("0.5px solid red").map(|b| b.0), Some(0.5));
    assert_eq!(css::border("0 solid red").map(|b| b.0), Some(0.0));
    css::set_device_scale(2.0);
    assert_eq!(css::border("1.5px solid red").map(|b| b.0), Some(1.5));
    assert_eq!(css::border("0.25px solid red").map(|b| b.0), Some(0.25));
    assert_eq!(css::border("1.2px solid red").map(|b| b.0), Some(1.0));
    css::set_device_scale(1.0);

    // Drawn: a `.1em` (1.4-point) box round the first row ends in the same
    // pixels as a `1px` one: nothing of it shows on the pixel row above
    // its last.
    let slot_key = keys::row_cell("album:alb0", 0, "slot");
    let shot = |name: &str, width: &str| {
        let theme = format!(
            "/* {{\"name\": \"{name}\"}} */\n\
             [data-test=\"media-table\"] > div > div {{ border: {width} solid rgb(250, 7, 9) !important; }}\n"
        );
        let (ctx, mut app, o, _) = themed_album(&format!("{name}.css"), &theme, &slot_key);
        // Drawn again: an album's rows take a border's room from the frame
        // after it is first seen.
        let boxes = r41::boxes(&r41::drawn(&ctx, &mut app, o.clone()));
        let slot = boxes
            .iter()
            .find(|(k, _)| k.starts_with("row:album:") && k.ends_with(":0:slot"))
            .map(|(_, r)| *r)
            .expect("the first row's wrapper");
        let x = slot[0] + slot[2] / 2.0;
        let foot = slot[1] + slot[3];
        r41::painted_at(&ctx, &mut app, o, &[[x, foot - 0.5], [x, foot - 1.5]])
    };
    let thin = shot("whole-pixel-a", ".1em");
    let one = shot("whole-pixel-b", "1px");
    assert_eq!(
        thin[0],
        egui::Color32::from_rgb(250, 7, 9),
        "the line itself"
    );
    assert_eq!(thin, one, "a 1.4-point border is one pixel, as 1px");
}

/// TIDAL 2.47.0 labels the box inside an album's media table, not the
/// table itself, `div[aria-label=Tracklist][role=table]`
/// (`div._tableContainer_[data-test=media-table] > div[role=table] >
/// div._nativeRowWrapper_`): a theme's `[data-test="media-table"] >
/// [role="table"] > div` reaches the row wrappers there. Tidalfast had the
/// role on the media table, so the rule found nothing.
#[test]
fn an_albums_tracklist_role_is_inside_its_media_table() {
    let frame = super::dom_anchors::sample_frame();
    let list = frame.lists[0].id.clone();
    assert!(list.starts_with("album:"), "{list}");
    let css = r#"/* {"name": "Tracklist role"} */
[data-test="media-table"] > [role="table"][aria-label="Tracklist"] > div { border: 1px solid rgb(7, 8, 9) !important; }
"#;
    let o = super::theme_round38_tests::overlay(
        "tracklist-role.css",
        css,
        &frame,
        &keys::row_cell(&list, 1, "slot"),
    );
    crate::ui::plugin_dom::test_overlay(Some((*o).clone()));
    let ink = egui::Color32::from_rgb(7, 8, 9);
    let second = crate::ui::widgets::row_wrapper_borders(&list, 1);
    crate::ui::plugin_dom::test_overlay(None);
    assert!(second.contains(&([1.0; 4], ink, 0.0, true)), "{second:?}");
}

/// Under a theme, TIDAL 2.47.0's own `:hover` rule for its Play pill
/// (`._primary_1d16h_6:not(._disabledFunctionally_1d16h_1):hover {
/// background-color: <hover token> }`, white at 35 % in dark mode) beats a
/// theme's lighter fill for the pill, while an `!important` one stays
/// (Catppuccin Mocha Blue's blue Play stays blue under the pointer).
/// Tidalfast darkened the theme's fill by 15 % instead, and drew its own
/// near-white hover where the theme left the pill alone.
#[test]
fn a_hovered_play_pill_takes_tidals_hover_rule_under_a_theme() {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::dom::{DomEvent, DomTarget};
    use super::*;
    use crate::ui::plugin_dom as pd;
    let play = keys::PAGE_PLAY;
    let hovered_fill = |name: &str, css: &str| {
        let files: Files = Arc::default();
        files
            .lock()
            .unwrap()
            .insert(format!("/{name}"), css.as_bytes().to_vec());
        let base = serve(files);
        let data = temp_dir(name);
        let luna = Luna::start(config(&data), Arc::new(MockHost::default())).unwrap();
        luna.install_theme(&format!("{base}/{name}"));
        let tree = super::dom_anchors::build(&super::dom_anchors::sample_frame());
        let wait = |want: &dyn Fn(&DomOverlay) -> bool| {
            let end = Instant::now() + Duration::from_secs(20);
            loop {
                luna.sync_dom(tree.clone());
                luna.sync(Duration::from_secs(5));
                let o = luna.dom_overlay();
                if o.css_bytes > 0 && want(&o) {
                    return o;
                }
                assert!(Instant::now() < end, "the overlay never got there");
                std::thread::sleep(Duration::from_millis(30));
            }
        };
        let idle = wait(&|o| o.hosts.contains_key(play));
        pd::test_overlay(Some((*idle).clone()));
        let before = pd::header_pill(true).and_then(|p| p.fill);
        luna.dom_event(DomEvent {
            target: DomTarget::Host(play.to_string()),
            kind: "hover".into(),
            data: serde_json::Value::Null,
        });
        let start = Instant::now();
        let mut after = before;
        while start.elapsed() < Duration::from_secs(5) {
            let o = wait(&|_| true);
            pd::test_overlay(Some((*o).clone()));
            after = pd::header_pill(true).and_then(|p| p.fill);
            if after != before {
                break;
            }
        }
        pd::test_overlay(None);
        luna.shutdown();
        (before, after)
    };
    let green = egui::Color32::from_rgb(10, 200, 30);
    let light = r#"/* {"name": "Light pill"} */
[data-test="play-all"] { background-color: rgb(10, 200, 30); }
"#;
    assert_eq!(
        hovered_fill("light-pill.css", light),
        (Some(green), Some(egui::Color32::from_white_alpha(89)))
    );
    let important = r#"/* {"name": "Important pill"} */
[class*="marketButton"] { background-color: rgb(10, 200, 30) !important; }
"#;
    assert_eq!(
        hovered_fill("important-pill.css", important),
        (Some(green), Some(green))
    );
}

/// A theme's border on the box TIDAL holds an album's row in takes its
/// room inside that box: TIDAL 2.47.0 under Abyss Neptune macOS's
/// `[data-test="media-table"] > div > div { border: 1px solid }` has each
/// `div._nativeRowWrapper_` 50 high and its `div[data-type=mediaItem]` and
/// `div._tableRow_` 48, one point in. Tidalfast gave all three the 50-point
/// box, so a plugin measuring a row read the border as part of it.
#[test]
fn a_bordered_rows_box_holds_the_row_inside_its_border() {
    let slot_key = keys::row_cell("album:alb0", 1, "slot");
    let css = r#"/* {"name": "Row boxes"} */
[data-test="media-table"] > div > div { border: 1px solid rgb(7, 8, 9) !important; }
"#;
    let (ctx, mut app, o, _) = themed_album("row-boxes.css", css, &slot_key);
    let boxes = r41::boxes(&r41::drawn(&ctx, &mut app, o));
    let at = |part: &str| {
        let key = if part.is_empty() {
            super::dom_anchors::keys::row("album:alb0", 1)
        } else {
            keys::row_cell("album:alb0", 1, part)
        };
        *boxes.get(&key).unwrap_or_else(|| panic!("{key}"))
    };
    let slot = at("slot");
    assert_eq!(slot[3], 50.0, "the box with its border: {slot:?}");
    let inside = [slot[0] + 1.0, slot[1] + 1.0, slot[2] - 2.0, 48.0];
    assert_eq!(at("inner"), inside);
    assert_eq!(at(""), inside);
}
