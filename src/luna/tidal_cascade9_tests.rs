//! A theme's declarations against TIDAL's own rules and 2.47.0 live captures,
//! stage 9: credits 24 px `_notCircleIcon_` play button, owned vs followed
//! playlist hero artwork (`_editable_28a13bc` + `_overlay_e10407a`), and shelf
//! card explicit badge leaf elements.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::dom::{DomOverlay, HostTree};
use super::dom_anchors::{
    self, CardItem, CardKind, CardWords, CreditsCard, CreditsPage, Frame, GridCard, HeaderAction,
    Page,
};
use super::tidal_pseudo::{self, TidalPseudo};
use super::*;

fn themed(name: &str, css: &str, tree: &HostTree) -> DomOverlay {
    let css = format!("/* {{\"name\": \"{name}\"}} */\nhtml {{ --casc9-ready: 1; }}\n{css}\n");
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
        if o.css_bytes > 0 && o.vars.contains_key("--casc9-ready") {
            break o;
        }
        assert!(Instant::now() < end, "{name} never took");
        std::thread::sleep(Duration::from_millis(30));
    };
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&data);
    (*o).clone()
}

fn key_with(tree: &HostTree, classes: &[&str]) -> String {
    tree.nodes
        .iter()
        .find(|n| {
            n.attrs
                .iter()
                .any(|(k, v)| k == "class" && classes.iter().all(|c| v.split(' ').any(|x| x == *c)))
        })
        .unwrap_or_else(|| panic!("no anchor with {classes:?}"))
        .key
        .clone()
}

/// Live TIDAL 2.47.0 credits header play button (`button._playPauseButton_c23e0f2
/// ._noPadding_9cb3eea._iconButton_4b3ed40._notCircleIcon_dad7d82`) carries
/// `height: 24px; width: 24px;` inline: an ordinary theme rule loses to those
/// 24 points, and an `!important` rule overrides them.
#[test]
fn credits_not_circle_play_button_keeps_24px_inline_size() {
    let frame = Frame {
        viewport: [1600.0, 900.0],
        page: Some(Page {
            rect: Some([240.0, 40.0, 1360.0, 800.0]),
            page_id: Some("album".into()),
            credits: Some(CreditsPage {
                tabs: Some([280.0, 320.0, 1280.0, 40.0]),
                tab: [
                    ("Credits".into(), Some([280.0, 320.0, 80.0, 40.0]), true),
                    ("Info".into(), Some([370.0, 320.0, 60.0, 40.0]), false),
                ],
                grid: Some([280.0, 380.0, 1280.0, 300.0]),
                cards: vec![CreditsCard {
                    index: 0,
                    rect: Some([280.0, 380.0, 600.0, 180.0]),
                    band: Some([280.0, 380.0, 600.0, 48.0]),
                    number: ("1".into(), Some([292.0, 394.0, 16.0, 20.0])),
                    title_line: Some([320.0, 386.0, 200.0, 18.0]),
                    title: ("Track One".into(), Some([320.0, 386.0, 80.0, 18.0])),
                    artists: ("Artist".into(), Some([320.0, 406.0, 60.0, 16.0])),
                    ..Default::default()
                }],
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let tree = dom_anchors::build(&frame);
    let key = key_with(
        &tree,
        &["_playPauseButton_c23e0f2", "_notCircleIcon_dad7d82"],
    );
    let node = tree.nodes.iter().find(|n| n.key == key).unwrap();
    let inline = node
        .attrs
        .iter()
        .find(|(k, _)| k == "style")
        .map(|(_, v)| v.as_str());
    assert_eq!(inline, Some("height: 24px; width: 24px;"));

    let o = themed(
        "credits-play-ordinary.css",
        "button._notCircleIcon_dad7d82 { width: 52px; height: 52px; }",
        &tree,
    );
    let s = &o.hosts[&key].style;
    assert_eq!(
        [s.width.as_deref(), s.height.as_deref()],
        [Some("24px"), Some("24px")]
    );

    let o = themed(
        "credits-play-important.css",
        "button._notCircleIcon_dad7d82 { width: 52px !important; }",
        &tree,
    );
    assert_eq!(o.hosts[&key].style.width.as_deref(), Some("52px"));
}

/// Live TIDAL 2.47.0 gives an owned playlist's hero cover button
/// `_editable_28a13bc` and a `div._overlay_e10407a` child (`"Change image"`),
/// while a followed playlist omits both.
#[test]
fn owned_playlist_hero_cover_is_editable_and_followed_is_not() {
    let make_tree = |owned: bool| {
        let actions = if owned {
            vec![HeaderAction {
                test: "edit-button".into(),
                label: "Edit".into(),
                rect: Some([600.0, 260.0, 60.0, 48.0]),
                ..Default::default()
            }]
        } else {
            vec![HeaderAction {
                test: "favorite-button".into(),
                label: "Add".into(),
                rect: Some([600.0, 260.0, 60.0, 48.0]),
                ..Default::default()
            }]
        };
        let frame = Frame {
            viewport: [1600.0, 900.0],
            page: Some(Page {
                rect: Some([240.0, 40.0, 1360.0, 800.0]),
                page_id: Some("playlist".into()),
                hero: Some([280.0, 80.0, 240.0, 240.0]),
                actions,
                ..Default::default()
            }),
            ..Default::default()
        };
        dom_anchors::build(&frame)
    };

    let owned_tree = make_tree(true);
    let hero = owned_tree
        .nodes
        .iter()
        .find(|n| n.key == dom_anchors::keys::HERO_COVER)
        .unwrap();
    let cls = hero
        .attrs
        .iter()
        .find(|(k, _)| k == "class")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    assert!(cls.split(' ').any(|c| c == "_editable_28a13bc"), "{cls}");
    assert_eq!(tidal_pseudo::of(hero, false), Some(TidalPseudo::None));
    assert_eq!(tidal_pseudo::of(hero, true), Some(TidalPseudo::None));

    let overlay = owned_tree
        .nodes
        .iter()
        .find(|n| {
            n.attrs
                .iter()
                .any(|(k, v)| k == "class" && v.split(' ').any(|c| c == "_overlay_e10407a"))
        })
        .expect("owned playlist should emit _overlay_e10407a");
    assert_eq!(
        overlay.parent.as_deref(),
        Some(dom_anchors::keys::HERO_COVER)
    );
    assert_eq!(tidal_pseudo::of(overlay, false), Some(TidalPseudo::None));
    assert_eq!(tidal_pseudo::of(overlay, true), Some(TidalPseudo::None));
    assert!(
        owned_tree
            .nodes
            .iter()
            .any(|n| n.parent.as_deref() == Some(overlay.key.as_str())
                && n.text.as_deref() == Some("Change image")),
        "overlay should carry Change image span"
    );

    let followed_tree = make_tree(false);
    let fhero = followed_tree
        .nodes
        .iter()
        .find(|n| n.key == dom_anchors::keys::HERO_COVER)
        .unwrap();
    let fcls = fhero
        .attrs
        .iter()
        .find(|(k, _)| k == "class")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    assert!(!fcls.split(' ').any(|c| c == "_editable_28a13bc"), "{fcls}");
    assert!(
        !followed_tree.nodes.iter().any(|n| {
            n.attrs
                .iter()
                .any(|(k, v)| k == "class" && v.split(' ').any(|c| c == "_overlay_e10407a"))
        }),
        "followed playlist must not emit _overlay_e10407a"
    );
}

/// Shelf cards (`card_word_nodes`) with an explicit badge emit a dedicated
/// `[data-test=explicit-badge]` > `svg` leaf so themes colouring `svg` reach it.
#[test]
fn shelf_card_explicit_badge_emits_leaf_svg_node() {
    let frame = Frame {
        viewport: [1600.0, 900.0],
        page: Some(Page {
            rect: Some([240.0, 40.0, 1360.0, 800.0]),
            page_id: Some("home".into()),
            feed: true,
            shelves: vec![Some([280.0, 120.0, 1200.0, 280.0])],
            cards: vec![GridCard {
                rect: Some([280.0, 120.0, 192.0, 260.0]),
                cover: Some([280.0, 120.0, 192.0, 192.0]),
                shelf: Some(0),
                item: Some(CardItem {
                    kind: CardKind::Album,
                    id: "42".into(),
                    ..Default::default()
                }),
                words: Some(CardWords {
                    title: "Album".into(),
                    title_rect: Some([280.0, 320.0, 120.0, 20.0]),
                    subtitle: "Artist".into(),
                    subtitle_rect: Some([280.0, 344.0, 120.0, 18.0]),
                    ..Default::default()
                }),
                explicit: Some([406.0, 322.0, 16.0, 16.0]),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let tree = dom_anchors::build(&frame);
    let badge = tree
        .nodes
        .iter()
        .find(|n| {
            n.attrs
                .iter()
                .any(|(k, v)| k == "data-test" && v == "explicit-badge")
        })
        .expect("explicit badge node");
    let svg = tree
        .nodes
        .iter()
        .find(|n| n.parent.as_deref() == Some(badge.key.as_str()) && n.tag == "svg")
        .expect("explicit badge svg leaf");
    let o = themed(
        "explicit-ink.css",
        "svg { color: rgb(255, 0, 200) !important; }",
        &tree,
    );
    assert_eq!(
        o.hosts[&svg.key].style.color.as_deref(),
        Some("rgb(255, 0, 200)")
    );
}

/// Partial-side `margin` composition in `loses()`: when TIDAL's lost side
/// carries a known value (`div._actionContainer_334aa3b`, `margin-top: 48px`),
/// `margin` composes with that value (`48px 6px 6px 6px`); when a lost side's
/// TIDAL value is unknown (`a._button_11682af`, `0.1.0` on `margin-right`),
/// `margin` must NOT be synthesized with `0` on the lost side.
#[test]
fn partial_side_margin_composes_known_tidal_sides_and_never_zeroes_unknown_ones() {
    let mut tree = dom_anchors::build(&Frame {
        viewport: [1600.0, 900.0],
        page: Some(Page {
            rect: Some([240.0, 40.0, 1360.0, 800.0]),
            page_id: Some("home".into()),
            ..Default::default()
        }),
        ..Default::default()
    });
    tree.nodes.push(super::dom::HostNode {
        key: "test-action-container".into(),
        parent: Some(dom_anchors::keys::PAGE.into()),
        tag: "div".into(),
        attrs: vec![("class".into(), "_actionContainer_334aa3b".into())],
        rect: Some([280.0, 200.0, 400.0, 40.0]),
        ..Default::default()
    });
    tree.nodes.push(super::dom::HostNode {
        key: "test-link-button".into(),
        parent: Some(dom_anchors::keys::PAGE.into()),
        tag: "a".into(),
        attrs: vec![("class".into(), "_button_11682af".into())],
        rect: Some([300.0, 200.0, 80.0, 32.0]),
        ..Default::default()
    });

    let o = themed(
        "partial-margin.css",
        "div { margin: 6px; }\na { margin: 6px; }",
        &tree,
    );
    let action_s = &o.hosts["test-action-container"].style;
    assert_eq!(action_s.margin.as_deref(), Some("48px 6px 6px 6px"));

    let link_s = &o.hosts["test-link-button"].style;
    assert_eq!(
        link_s.margin.as_deref(),
        None,
        "lost unknown margin-right must not be fabricated as 0 in shorthand"
    );
    assert_eq!(link_s.margin_top.as_deref(), Some("6px"));
    assert_eq!(link_s.margin_right.as_deref(), None);
    assert_eq!(link_s.margin_bottom.as_deref(), Some("6px"));
    assert_eq!(link_s.margin_left.as_deref(), Some("6px"));
}

/// Single-side `margin-left`/`margin-right` on a host anchor must not
/// synthesize `st.margin = "0 0 0 8px"` (which would clobber native
/// `margin-top` with `0`), and an `!important` `margin` shorthand must clear
/// `_partialMargin` set by an earlier partial normal `margin` rule.
#[test]
fn single_side_host_margin_and_important_shorthand_preserve_partial_margin() {
    let mut tree = dom_anchors::build(&Frame {
        viewport: [1600.0, 900.0],
        page: Some(Page {
            rect: Some([240.0, 40.0, 1360.0, 800.0]),
            page_id: Some("home".into()),
            ..Default::default()
        }),
        ..Default::default()
    });
    tree.nodes.push(super::dom::HostNode {
        key: "test-btn".into(),
        parent: Some(dom_anchors::keys::PAGE.into()),
        tag: "button".into(),
        attrs: vec![("class".into(), "_plain_btn".into())],
        rect: Some([300.0, 150.0, 40.0, 32.0]),
        ..Default::default()
    });
    tree.nodes.push(super::dom::HostNode {
        key: "test-link-button".into(),
        parent: Some(dom_anchors::keys::PAGE.into()),
        tag: "a".into(),
        attrs: vec![("class".into(), "_button_11682af hit".into())],
        rect: Some([300.0, 200.0, 80.0, 32.0]),
        ..Default::default()
    });

    let o = themed(
        "single-side-and-imp-margin.css",
        "button { margin-left: 8px; }\na { margin: 6px; }\na.hit { margin: 12px !important; }",
        &tree,
    );
    let fav = &o.hosts["test-btn"].style;
    assert_eq!(fav.margin_left.as_deref(), Some("8px"));
    assert_eq!(
        fav.margin.as_deref(),
        None,
        "single-side host margin-left must not fabricate shorthand 0s"
    );
    assert_eq!(fav.margin_top.as_deref(), None);

    let hit = &o.hosts["test-link-button"].style;
    assert_eq!(
        hit.margin.as_deref(),
        Some("12px"),
        "!important margin shorthand must clear _partialMargin"
    );
}
