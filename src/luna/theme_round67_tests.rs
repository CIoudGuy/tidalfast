//! Round 67: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only).

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::dom::DomOverlay;
use super::dom_anchors;
use super::*;

/// Installs `css` as a theme over `frame`'s anchors and returns the overlay
/// once `ready` holds for it.
fn overlay_when(
    name: &str,
    css: &str,
    frame: &dom_anchors::Frame,
    ready: impl Fn(&DomOverlay) -> bool,
) -> Arc<DomOverlay> {
    let tree = dom_anchors::build(frame);
    let files: Files = Arc::default();
    files
        .lock()
        .unwrap()
        .insert(format!("/{name}"), css.as_bytes().to_vec());
    let base = serve(files);
    let data = temp_dir(name);
    let luna = Luna::start(config(&data), Arc::new(MockHost::default())).unwrap();
    luna.install_theme(&format!("{base}/{name}"));
    let end = Instant::now() + Duration::from_secs(20);
    let o = loop {
        luna.sync_dom(tree.clone());
        luna.sync(Duration::from_secs(5));
        let o = luna.dom_overlay();
        if o.css_bytes > 0 && ready(&o) {
            break o;
        }
        assert!(Instant::now() < end, "{name} never took");
        std::thread::sleep(Duration::from_millis(30));
    };
    luna.shutdown();
    o
}

/// TIDAL 2.47.0's row buttons are `button > svg._icon_77f3f89`: its class
/// rules colour the button, and a theme's lighter catch-all (`* { color }`)
/// reaches the glyph in it, which has no colour of its own, so the add,
/// heart and "..." glyphs take the theme's colour (Meteor Night's white
/// over TIDAL's 60 % grey), hovered or not. A theme's rule for the button
/// that beats TIDAL's class (Sugarcoat's `button` nested in the table)
/// colours the glyph through it. Tidalfast kept its own grey for both.
#[test]
fn a_themes_colour_reaches_the_row_buttons_glyphs() {
    use crate::ui::plugin_dom as pd;
    use egui::Color32;
    let frame = dom_anchors::sample_frame();
    let list = frame.lists[0].id.clone();
    let (own, own_hover) = (Color32::from_gray(150), Color32::WHITE);
    let theme = Color32::from_rgb(200, 100, 0);
    for (name, css, ready, want) in [
        (
            "catch-all-glyphs.css",
            "* { color: rgb(200, 100, 0); }",
            "favorite-icon",
            (theme, theme),
        ),
        (
            "row-buttons.css",
            "[data-test=\"tracklist-row\"] button { color: rgb(200, 100, 0); }",
            "favorite",
            (theme, own_hover),
        ),
    ] {
        let css = format!(
            "/* {{\"name\": \"{name}\"}} */
{css}
"
        );
        let key = dom_anchors::keys::row_cell(&list, 0, ready);
        let o = overlay_when(name, &css, &frame, |o| {
            o.hosts.get(&key).is_some_and(|h| h.style.color.is_some())
        });
        pd::test_overlay(Some((*o).clone()));
        let got: Vec<_> = ["menu", "add", "favorite"]
            .iter()
            .map(|n| crate::ui::widgets::row_glyph_colors(&list, 0, n, own, own_hover))
            .collect();
        pd::test_overlay(None);
        assert_eq!(got, vec![want; 3], "{name}");
    }
}

/// TIDAL 2.47.0's liked row heart is `button._button_c372e89.
/// _favoriteButton_499c518`, with no liked class: a rule for the player
/// bar's liked heart (`._favorite_e54272d`, which TIDAL's sheet colours in
/// the accent, Tidalify's red) does not reach it, and the row's heart stays
/// white, as TIDAL draws it. Tidalfast gave liked rows that class.
#[test]
fn a_liked_rows_heart_takes_no_accent() {
    use crate::ui::plugin_dom as pd;
    use egui::Color32;
    let css = r#"/* {"name": "Red accent"} */
:root { --wave-color-solid-accent-fill: rgb(255, 1, 1); }
._favorite_e54272d { color: var(--wave-color-solid-accent-fill); }
._player_8c80ae6 { color: rgb(1, 2, 3); }
"#;
    let frame = dom_anchors::sample_frame();
    let list = frame.lists[0].id.clone();
    let liked = frame.lists[0]
        .rows
        .iter()
        .position(|r| r.saved == Some(true))
        .expect("a liked row");
    let o = overlay_when("red-accent.css", css, &frame, |o| {
        o.hosts.contains_key(dom_anchors::keys::FOOTER)
    });
    pd::test_overlay(Some((*o).clone()));
    let (own, hover) = (Color32::WHITE, Color32::WHITE);
    let got = crate::ui::widgets::row_glyph_colors(&list, liked, "favorite", own, hover);
    pd::test_overlay(None);
    assert_eq!(got, (own, hover));
}
