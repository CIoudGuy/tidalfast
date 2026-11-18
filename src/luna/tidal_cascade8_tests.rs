//! A theme's declarations against TIDAL's own rules, stage 8: TIDAL's
//! inline sizes and classes on the demo's pages, and TIDAL's own value on a
//! side the theme loses. Proved with made-up themes (their own values,
//! TIDAL's classes and anchors only).

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::dom::{DomOverlay, HostTree};
use super::theme_round41_tests as r41;
use super::*;

/// The overlay a theme's `css` gives `tree`, once the theme is in (it sets
/// `--casc8-ready`).
fn themed(name: &str, css: &str, tree: &HostTree) -> DomOverlay {
    let css = format!("/* {{\"name\": \"{name}\"}} */\nhtml {{ --casc8-ready: 1; }}\n{css}\n");
    let files: Files = Arc::default();
    files
        .lock()
        .unwrap()
        .insert(format!("/{name}"), css.into_bytes());
    let base = serve(files);
    let data = temp_dir(name);
    let luna = Luna::start(config(&data), Arc::new(MockHost::default())).unwrap();
    luna.install_theme(&format!("{base}/{name}"));
    let end = Instant::now() + Duration::from_secs(20);
    let o = loop {
        luna.sync_dom(tree.clone());
        luna.sync(Duration::from_secs(5));
        let o = luna.dom_overlay();
        if o.css_bytes > 0 && o.vars.contains_key("--casc8-ready") {
            break o;
        }
        assert!(Instant::now() < end, "{name} never took");
        std::thread::sleep(Duration::from_millis(30));
    };
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&data);
    (*o).clone()
}

/// The tree the demo's `page` sends.
fn page_tree(page: &str) -> HostTree {
    let (ctx, mut app) = r41::demo_app(page, None);
    let tree = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    app.backend.shutdown();
    tree
}

/// The key of the first anchor in `tree` whose class list holds all of
/// `classes` and none of `not`.
fn key_with(tree: &HostTree, classes: &[&str], not: &[&str]) -> String {
    tree.nodes
        .iter()
        .find(|n| {
            n.attrs.iter().any(|(k, v)| {
                k == "class"
                    && classes.iter().all(|c| v.split(' ').any(|x| x == *c))
                    && !not.iter().any(|c| v.split(' ').any(|x| x == *c))
            })
        })
        .unwrap_or_else(|| panic!("no anchor with {classes:?}"))
        .key
        .clone()
}

/// TIDAL 2.47.0's own script writes an icon button's size inline where it
/// is not a circle (`button._notCircleIcon_dad7d82`, `style: {height,
/// width}`, 40 points unless the call gives another; captured 40 by 40 on
/// song rows, 16 by 16 in the queue's hover controls): a theme's ordinary
/// width or height loses there, as in TIDAL, and an `!important` one wins.
/// Tidalfast gave the ordinary rule.
#[test]
fn a_themes_size_loses_to_a_play_buttons_inline_size() {
    let tree = page_tree("album:alb0");
    let key = key_with(
        &tree,
        &["_playButton_4942431", "_notCircleIcon_dad7d82"],
        &["_invisiblePlayButton_53eb685"],
    );
    let o = themed(
        "play-size.css",
        "[data-test=\"play-button\"] { width: 50px; height: 50px; }",
        &tree,
    );
    let s = &o.hosts[&key].style;
    assert_eq!(
        [s.width.as_deref(), s.height.as_deref()],
        [Some("40px"), Some("40px")]
    );
    let o = themed(
        "play-size-imp.css",
        "[data-test=\"play-button\"] { width: 50px !important; }",
        &tree,
    );
    assert_eq!(o.hosts[&key].style.width.as_deref(), Some("50px"));
}

/// TIDAL 2.47.0 marks a playlist's header art up as
/// `div._image_d7a36dc._shadow_32a27bc > img._artworkImage_5bde5a4
/// ._coverImage_2169055[data-test=cover-art]` (captured): a theme's rule
/// for those classes reaches it. Tidalfast's art had TIDAL 2.46.0's
/// `_resourceImage_4beb8bc` instead.
#[test]
fn a_themes_rule_for_the_playlist_covers_classes_reaches_it() {
    use super::dom_anchors::keys::HERO_COVER_IMG;
    let tree = page_tree("playlist:pl0");
    let o = themed(
        "cover-classes.css",
        "._shadow_32a27bc > img._coverImage_2169055 { box-shadow: 0 4px 9px 0 rgb(20, 200, 40); }",
        &tree,
    );
    let shadow = o
        .hosts
        .get(HERO_COVER_IMG)
        .and_then(|h| h.style.box_shadow.clone());
    assert!(
        shadow
            .as_deref()
            .is_some_and(|s| s.contains("rgb(20, 200, 40)")),
        "the playlist's header art has {shadow:?}"
    );
}

/// TIDAL 2.47.0 shades a playlist's header art by
/// `._shadow_32a27bc ._coverImage_2169055 { box-shadow }` (two classes): a
/// theme's lighter `._shadow_32a27bc img` loses there, as in TIDAL, and a
/// rule as heavy wins. The facts had no row for the art's classes (the
/// anchors gained them after the facts' names were taken), so the lighter
/// rule won.
#[test]
fn a_lighter_shadow_loses_to_tidals_on_the_playlist_cover() {
    use super::dom_anchors::keys::HERO_COVER_IMG;
    let tree = page_tree("playlist:pl0");
    let shadow = |o: &DomOverlay| {
        o.hosts
            .get(HERO_COVER_IMG)
            .and_then(|h| h.style.box_shadow.clone())
    };
    let o = themed(
        "cover-light.css",
        "._shadow_32a27bc img { box-shadow: 0 4px 9px 0 rgb(20, 200, 40); }",
        &tree,
    );
    assert_eq!(shadow(&o), None);
    let o = themed(
        "cover-heavy.css",
        "._shadow_32a27bc img._coverImage_2169055 { box-shadow: 0 4px 9px 0 rgb(20, 200, 40); }",
        &tree,
    );
    assert!(shadow(&o).is_some_and(|s| s.contains("rgb(20, 200, 40)")));
}

/// The key of the first anchor in `tree` with `data-test` `test`.
fn key_of_test(tree: &HostTree, test: &str) -> String {
    tree.nodes
        .iter()
        .find(|n| n.attrs.iter().any(|(k, v)| k == "data-test" && v == test))
        .unwrap_or_else(|| panic!("no anchor with data-test {test}"))
        .key
        .clone()
}

/// Where a theme's `padding` or `margin` wins on some sides only, the
/// sides TIDAL keeps have TIDAL's own value, as in Chromium: a settings
/// tab keeps TIDAL's 14-point bottom padding (`._tab_8819e3e`, one class)
/// under a theme's `a { padding }`, and a song row's heart its 4-point
/// left margin (`._contextColumn_e03c0a9 ._favoriteButton_499c518`) in the
/// margin a theme's `button { margin }` composes. Tidalfast left those
/// sides empty, so the box had none there.
#[test]
fn a_side_tidal_keeps_has_tidals_own_value() {
    let tree = page_tree("settings");
    let tab = key_of_test(&tree, "settings-tab--general");
    let o = themed("tab-pad.css", "a { padding: 5px; }", &tree);
    let s = &o.hosts[&tab].style;
    assert_eq!(
        [
            s.padding_top.as_deref(),
            s.padding_right.as_deref(),
            s.padding_bottom.as_deref(),
            s.padding_left.as_deref()
        ],
        [Some("5px"), Some("5px"), Some("14px"), Some("5px")]
    );
    let tree = page_tree("album:alb0");
    let heart = key_of_test(&tree, "add-to-favorites-button");
    let o = themed("heart-margin.css", "button { margin: 6px; }", &tree);
    assert_eq!(
        o.hosts[&heart].style.margin.as_deref(),
        Some("6px 6px 6px 4px")
    );
}
