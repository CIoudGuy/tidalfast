//! A theme's declarations against TIDAL's own rules (`js/tidal_cascade.js`):
//! in Chromium a theme's rule wins over TIDAL's sheet only when it is at
//! least as specific (it comes later) or `!important`. Proved with made-up
//! themes over the sample anchors, whose names are TIDAL 2.47.0's.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::dom::DomOverlay;
use super::dom_anchors;
use super::*;

/// Installs `css` as a theme over the sample anchors and returns the
/// overlay once `ready` holds for it.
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
    let _ = std::fs::remove_dir_all(&data);
    o
}

fn theme(name: &str, rules: &str) -> String {
    format!("/* {{\"name\": \"{name}\"}} */\n{rules}\n")
}

/// The colour a theme leaves on the anchor at `key`, `None` for none.
fn color_at(o: &DomOverlay, key: &str) -> Option<String> {
    o.hosts.get(key).and_then(|h| h.style.color.clone())
}

const READY: &str = "html { --casc-ready: 1; }";

fn overlay_of(name: &str, rules: &str) -> Arc<DomOverlay> {
    overlay_in(name, rules, &dom_anchors::sample_frame())
}

fn overlay_in(name: &str, rules: &str, frame: &dom_anchors::Frame) -> Arc<DomOverlay> {
    overlay_when(
        name,
        &theme(name, &format!("{READY}\n{rules}")),
        frame,
        |o| o.vars.contains_key("--casc-ready"),
    )
}

/// The player bar's artist line is TIDAL's `span[data-test=footer-artist-
/// name]._marketText_1lyag_1._paragraph10_1lyag_156._text20_1lyag_291
/// ._artist_20c7124`, whose colour and weight TIDAL's sheet sets by two
/// classes: a theme's rule naming one of them (`[class*="_artist_"]`)
/// loses on both in TIDAL 2.47.0 (measured), one naming two ties and wins
/// as the later sheet, and so does `!important`. Tidalfast gave the line
/// the lighter rule's colour and weight.
#[test]
fn a_themes_lighter_rule_loses_to_tidals_class_rule() {
    use dom_anchors::keys::ARTIST;
    let look = |o: &DomOverlay| {
        o.hosts
            .get(ARTIST)
            .map(|h| (h.style.color.clone(), h.style.font_weight.clone()))
            .unwrap_or_default()
    };
    let ours = (
        Some("rgb(200, 100, 0)".to_string()),
        Some("800".to_string()),
    );
    for (name, rules, want) in [
        (
            "one-class.css",
            "[class*=\"_artist_\"] { color: rgb(200, 100, 0); font-weight: 800; }",
            (None, None),
        ),
        (
            "two-classes.css",
            "[class*=\"_artist_\"][class*=\"_text20_\"] { color: rgb(200, 100, 0); font-weight: 800; }",
            ours.clone(),
        ),
        (
            "one-class-important.css",
            "[class*=\"_artist_\"] { color: rgb(200, 100, 0) !important; font-weight: 800 !important; }",
            ours.clone(),
        ),
    ] {
        let o = overlay_of(name, rules);
        assert_eq!(look(&o), want, "{name}");
    }
}

/// TIDAL's sheet clears a link's fill by its tag (`a { background-color }`,
/// one tag) and fills the open page's navigation row by two classes
/// (`._navigationItem_._selected_`): a theme's `* { background }` loses to
/// the first on a sidebar row, a rule for `a` ties it and wins as the later
/// sheet, and loses to the second on the selected row (TIDAL 2.47.0,
/// measured). Tidalfast filled the rows with the theme's colour.
#[test]
fn a_lighter_fill_loses_to_tidals_rules_for_links() {
    let key = dom_anchors::keys::sidebar_item("sidebar-music");
    let fill = |o: &DomOverlay| {
        o.hosts
            .get(&key)
            .and_then(|h| h.style.background_color.clone())
    };
    let ours = Some("rgb(4, 5, 6)".to_string());
    let mut frame = dom_anchors::sample_frame();
    frame.sidebar.items[0].selected = false;
    let o = overlay_in("all-fill.css", "* { background: rgb(4, 5, 6); }", &frame);
    assert_eq!(fill(&o), None, "a universal fill");
    let o = overlay_in("link-fill.css", "a { background: rgb(4, 5, 6); }", &frame);
    assert_eq!(fill(&o), ours, "a rule for links, on a row not selected");
    frame.sidebar.items[0].selected = true;
    let o = overlay_in(
        "link-fill-selected.css",
        "a { background: rgb(4, 5, 6); }",
        &frame,
    );
    assert_eq!(fill(&o), None, "a rule for links, on the selected row");
    let o = overlay_in(
        "row-fill-selected.css",
        "[class*=\"_navigationItem_\"][class*=\"_selected_\"] { background: rgb(4, 5, 6); }",
        &frame,
    );
    assert_eq!(fill(&o), ours, "as heavy a rule");
}

/// A card's title link is TIDAL's `a._titleLink_3c0fcd3`, whose own rule
/// is `color: inherit` (one class): a theme's `a { color }` loses to it,
/// and the link takes the colour of the words round it, which a theme's
/// rule for TIDAL's market text gives them (TIDAL 2.47.0, measured).
/// Tidalfast gave the link the colour of the rule for links.
#[test]
fn a_lighter_rule_gives_way_to_tidals_inherit() {
    let mut frame = dom_anchors::sample_frame();
    let page = frame.page.get_or_insert_default();
    page.cards = vec![dom_anchors::GridCard {
        rect: Some([240.0, 120.0, 180.0, 240.0]),
        words: Some(dom_anchors::CardWords {
            title: "Card".into(),
            title_rect: Some([240.0, 310.0, 180.0, 20.0]),
            subtitle: "Artist".into(),
            subtitle_rect: Some([240.0, 330.0, 180.0, 20.0]),
            ..dom_anchors::CardWords::default()
        }),
        ..dom_anchors::GridCard::default()
    }];
    let key = dom_anchors::keys::card_title_link(0);
    let words = Some("rgb(10, 20, 30)".to_string());
    let o = overlay_in(
        "card-link.css",
        "a { color: rgb(200, 100, 0); } [class*=\"_marketText_\"] { color: rgb(10, 20, 30); }",
        &frame,
    );
    assert_eq!(color_at(&o, &key), words);
    let o = overlay_in(
        "card-link-own.css",
        "[class*=\"_titleLink_\"] { color: rgb(200, 100, 0); } [class*=\"_marketText_\"] { color: rgb(10, 20, 30); }",
        &frame,
    );
    assert_eq!(
        color_at(&o, &key),
        Some("rgb(200, 100, 0)".to_string()),
        "as heavy a rule"
    );
}

/// TIDAL's module classes are `_name_<hash>`, one hash per module and build.
/// In TIDAL 2.47.0 an album's details box is `div._detailContainer_
/// 5b36b6c`; `_detailContainer_32ed9f5` is another module of the same name,
/// and the cotton candy family's `._detailContainer_32ed9f5 { transform:
/// translateY(-4em) }` matches nothing on an album there (measured). The
/// anchor carries TIDAL's exact class, so a theme's other hash of the
/// module must not reach it; the anchor's own hash still does.
#[test]
fn another_module_of_the_same_name_does_not_match() {
    let mut frame = dom_anchors::sample_frame();
    if let Some(p) = frame.page.as_mut() {
        p.page_id = Some("album".into());
        p.title = Some("Fragments".into());
        p.title_rect = Some([560.0, 120.0, 300.0, 40.0]);
        p.data = Some([240.0, 92.0, 1040.0, 300.0]);
    }
    let key = dom_anchors::keys::PAGE_DETAIL;
    let bg = |o: &DomOverlay| {
        o.hosts
            .get(key)
            .and_then(|h| h.style.background_color.clone())
    };
    let o = overlay_in(
        "other-module.css",
        "._detailContainer_32ed9f5 { background-color: rgb(1, 2, 3) !important; }",
        &frame,
    );
    assert_eq!(bg(&o), None);
    let o = overlay_in(
        "own-module.css",
        "._detailContainer_5b36b6c { background-color: rgb(1, 2, 3) !important; }",
        &frame,
    );
    assert_eq!(bg(&o), Some("rgb(1, 2, 3)".to_string()));
}

/// A hash of an older TIDAL build (`_artist_3d525c0`, 2.43.2 and 2.46.0)
/// names a module TIDAL 2.47.0 renamed: in TIDAL it matches nothing, and a
/// theme still carrying it no longer styles the player bar's artist line
/// (`_artist_20c7124`), nor by `[class=...]`. A hash in no list (a TIDAL
/// build newer than this app's table) still matches the module's anchor
/// whatever its hash, so a theme updated for the next TIDAL keeps working.
#[test]
fn an_older_builds_hash_matches_nothing_and_an_unknown_one_still_does() {
    use dom_anchors::keys::ARTIST;
    let probe = Some("rgb(1, 2, 3)".to_string());
    let o = overlay_of(
        "old-hash.css",
        "._artist_3d525c0 { color: rgb(1, 2, 3) !important; }",
    );
    assert_eq!(color_at(&o, ARTIST), None);
    let o = overlay_of(
        "old-hash-attr.css",
        "[class*=\"_artist_3d525c0\"] { color: rgb(1, 2, 3) !important; }",
    );
    assert_eq!(color_at(&o, ARTIST), None);
    let o = overlay_of(
        "other-hash-attr.css",
        "[class~=\"_artist_97d91a6\"] { color: rgb(1, 2, 3) !important; }",
    );
    assert_eq!(color_at(&o, ARTIST), None, "another 2.47.0 module");
    let o = overlay_of(
        "new-hash.css",
        "._artist_0ac1d2e { color: rgb(1, 2, 3) !important; }",
    );
    assert_eq!(color_at(&o, ARTIST), probe, "a hash in no list");
    let o = overlay_of(
        "own-hash.css",
        "._artist_20c7124 { color: rgb(1, 2, 3) !important; }",
    );
    assert_eq!(color_at(&o, ARTIST), probe);
}

/// TIDAL gives the player bar's title box (`div._titleContainer_` holding
/// the title link) no colour of its own and the artist line its own by two
/// classes (TIDAL 2.47.0, measured): a theme's colour on `#footerPlayer`
/// shows on the title box's words, and the artist's links, which inherit,
/// show TIDAL's artist colour, not the theme's from further out.
/// Tidalfast's painter colours words by their element's own style, so the
/// inherited colour is said on the element. Tidalfast left the title box
/// without it and gave an `inherit` under the artist line the theme's
/// colour.
#[test]
fn an_inherited_colour_stops_at_tidals_own() {
    use dom_anchors::keys::{ARTIST, TITLE};
    let o = overlay_of(
        "inherit.css",
        "#footerPlayer { color: rgb(1, 2, 3); } [data-test=\"grid-item-detail-text-title-artist\"] { color: inherit; }",
    );
    assert_eq!(color_at(&o, TITLE), Some("rgb(1, 2, 3)".to_string()));
    assert_eq!(color_at(&o, ARTIST), None);
    assert_eq!(color_at(&o, &format!("{ARTIST}:0")), None);
}

/// A navigation row's label (`span._marketText_1lyag_1._semibold20_1lyag_246
/// ._title_f46b277` in the row's `a._navigationItem_`): TIDAL colours it by
/// `color: inherit` two classes deep, so a theme's colour for the row
/// shows on the label of a row that is not the open page (TIDAL 2.47.0,
/// measured; the open page's row keeps TIDAL's own colour by two classes).
/// A hand-written `color: revert` for the label, older than the generated
/// facts, kept it TIDAL's grey.
#[test]
fn a_rows_colour_reaches_its_label_through_tidals_inherit() {
    use dom_anchors::{SidebarItem, keys::sidebar_item_label};
    let mut frame = dom_anchors::sample_frame();
    frame.sidebar.items.push(SidebarItem {
        test: "sidebar-explore".into(),
        label: "Explore".into(),
        href: Some("/explore".into()),
        selected: false,
        rect: Some([0.0, 120.0, 200.0, 40.0]),
    });
    let o = overlay_in(
        "nav-label.css",
        "[class*=\"_navigationItem_\"] { color: rgb(1, 2, 3); }",
        &frame,
    );
    assert_eq!(
        color_at(&o, &sidebar_item_label("sidebar-explore")),
        Some("rgb(1, 2, 3)".to_string())
    );
    assert_eq!(color_at(&o, &sidebar_item_label("sidebar-music")), None);
}

/// TIDAL's sheet sizes the player bar's artist line's words by two
/// classes and pads it by one (TIDAL 2.47.0, measured): a theme's
/// `font-size` by one of its classes and its `padding` by the tag lose
/// there, as `padding-left` alone does (TIDAL's rule holds on each side);
/// as heavy a rule or `!important` wins. Tidalfast gave the line the
/// lighter rules' size and padding.
#[test]
fn a_lighter_size_and_padding_lose_to_tidals() {
    use dom_anchors::keys::ARTIST;
    let look = |o: &DomOverlay| {
        o.hosts
            .get(ARTIST)
            .map(|h| {
                (
                    h.style.font_size.clone(),
                    h.style.padding.clone().or(h.style.padding_left.clone()),
                )
            })
            .unwrap_or_default()
    };
    let ours = (Some("19px".to_string()), Some("5px".to_string()));
    for (name, rules, want) in [
        (
            "light.css",
            "._artist_20c7124 { font-size: 19px; } span { padding: 5px; }",
            (None, None),
        ),
        ("side.css", "span { padding-left: 5px; }", (None, None)),
        (
            "heavy.css",
            "._artist_20c7124._text20_1lyag_291 { font-size: 19px; } ._artist_20c7124 { padding: 5px; }",
            ours.clone(),
        ),
        (
            "important.css",
            "._artist_20c7124 { font-size: 19px !important; } span { padding: 5px !important; }",
            ours.clone(),
        ),
    ] {
        let o = overlay_of(name, rules);
        assert_eq!(look(&o), want, "{name}");
    }
}

/// A `::before` rule without a `content` makes no box where TIDAL's own
/// sheet makes none (`tidal_pseudo.json`): Chromium has no box for the rule
/// to restyle. On the player's artist line (TIDAL gives spans none) the
/// rule draws nothing, with `content: ''` it draws its box, and on the
/// player bar, which has TIDAL's own `::before`, the same rule restyles it.
#[test]
fn a_pseudo_rule_without_content_restyles_only_tidals_own_box() {
    use dom_anchors::keys::{ARTIST, FOOTER};
    let o = overlay_of(
        "pseudo-none.css",
        "[data-test=\"footer-artist-name\"]::before { background-color: rgb(1, 2, 3); }\n\
         [data-test=\"footer-artist-name\"]::after { content: ''; background-color: rgb(4, 5, 6); }\n\
         #footerPlayer::before { background-color: rgb(7, 8, 9); }",
    );
    let artist = &o.hosts[ARTIST];
    assert!(artist.before.is_none(), "{:?}", artist.before);
    assert!(artist.after.is_some(), "a content makes the box");
    assert!(
        o.hosts[FOOTER].before.is_some(),
        "TIDAL's own box takes the fill"
    );
}

/// TIDAL writes many of its sides and corners as a shorthand with a
/// variable (`._badge_7b2911e { padding: 0 var(--x) }`), which the
/// stylesheet's object model leaves without longhands; the facts now have
/// them. A theme's `a { padding }` loses on the quality badge, as in
/// TIDAL 2.47.0; a rule as heavy as TIDAL's wins.
#[test]
fn a_lighter_padding_loses_to_tidals_shorthand_with_a_variable() {
    use dom_anchors::keys::QUALITY_BADGE;
    let pad = |o: &DomOverlay| {
        o.hosts
            .get(QUALITY_BADGE)
            .and_then(|h| h.style.padding.clone())
    };
    let o = overlay_of("pad-tag.css", "a { padding: 9px; }");
    assert_eq!(pad(&o), None);
    let o = overlay_of("pad-class.css", "a[class] { padding: 9px; }");
    assert_eq!(pad(&o).as_deref(), Some("9px"));
}

/// TIDAL pads its main area at the top only (`._main_a5d9f44 {
/// padding-top: var(--headerHeight) }`, one class): a theme's `main {
/// padding }` loses there and wins on the other three sides, as in TIDAL
/// 2.47.0; `padding-right` alone wins. Tidalfast gave the theme all four.
#[test]
fn a_lighter_padding_loses_only_on_the_side_tidal_pads() {
    use dom_anchors::keys::MAIN;
    let sides = |o: &DomOverlay| {
        let s = &o.hosts[MAIN].style;
        [
            s.padding.clone(),
            s.padding_top.clone(),
            s.padding_right.clone(),
            s.padding_bottom.clone(),
            s.padding_left.clone(),
        ]
    };
    let six = Some("6px".to_string());
    let o = overlay_of("main-pad.css", "main { padding: 6px 7px 6px; }");
    assert_eq!(
        sides(&o),
        [
            None,
            None,
            Some("7px".to_string()),
            six.clone(),
            Some("7px".to_string())
        ]
    );
    let o = overlay_of(
        "main-side.css",
        "main { padding-right: 6px; padding-top: 6px; }",
    );
    assert_eq!(sides(&o), [None, None, six.clone(), None, None]);
    let o = overlay_of("main-var.css", "main { --p: 6px; padding: var(--p); }");
    assert_eq!(sides(&o)[0], six, "a value with a variable is not split");
}

/// TIDAL spaces a song row's heart from the left by a rule that names the
/// row's actions column (`._contextColumn_e03c0a9 ._favoriteButton_499c518
/// { margin-left }`): the player's heart, which keeps that class for older
/// themes but is in no such column, has only the button rule's margin, so
/// a theme's `button { margin-left }` moves it, as in TIDAL 2.47.0.
/// Tidalfast held the row's margin for every element with the class.
#[test]
fn a_rule_of_tidals_under_a_column_holds_only_there() {
    use dom_anchors::keys::FAVORITE;
    let o = overlay_of("heart-margin.css", "button { margin-left: 5px; }");
    let left = o
        .hosts
        .get(FAVORITE)
        .and_then(|h| h.style.margin_left.clone());
    assert_eq!(left.as_deref(), Some("5px"));
}

/// TIDAL pads the header's search box by a rule that names its header
/// (`:is(._container_cb5cbe4 ._searchFieldWithPopover_267e090)
/// .searchFieldWithinSearchFieldWithPopover`, three classes), which the
/// search page's own box is not under: a theme's one-class `padding` loses
/// in the header, as in TIDAL 2.47.0, and a heavier rule wins. Tidalfast
/// gave the header's box the lighter rule's padding.
#[test]
fn a_lighter_padding_loses_to_tidals_rule_under_the_header() {
    use dom_anchors::keys::SEARCH_FIELD;
    let pad = |o: &DomOverlay| o.hosts[SEARCH_FIELD].style.padding.clone();
    let o = overlay_of(
        "search-pad.css",
        ".searchFieldWithinSearchFieldWithPopover { padding: 4px; }",
    );
    assert_eq!(pad(&o), None);
    let o = overlay_of(
        "search-pad-heavy.css",
        "div._container_f1be359.searchFieldWithinSearchFieldWithPopover._searchField_b2eb7f7 { padding: 4px; }",
    );
    assert_eq!(pad(&o).as_deref(), Some("4px"));
}

/// TIDAL's player cover button is animated by framer-motion (its own
/// script: `animate: {filter, opacity, scale, y}`), which writes those
/// properties inline: a theme's ordinary rule for its opacity, filter or
/// transform loses there, as the captured probe's opacity did in TIDAL
/// 2.47.0, and an `!important` one wins. Tidalfast gave the ordinary rule.
#[test]
fn a_themes_rule_loses_to_the_cover_buttons_animated_style() {
    use dom_anchors::keys::NOW_PLAYING_TOGGLE;
    let look = |o: &DomOverlay| {
        let s = &o.hosts[NOW_PLAYING_TOGGLE].style;
        [s.opacity.clone(), s.filter.clone(), s.transform.clone()]
    };
    let sel = "[data-test=\"player-details-toggle-now-playing\"]";
    let o = overlay_of(
        "toggle.css",
        &format!("{sel} {{ opacity: 0.5; filter: blur(2px); transform: scale(2); }}"),
    );
    assert_eq!(
        look(&o),
        [
            Some("1".to_string()),
            Some("blur(0px)".to_string()),
            Some("none".to_string())
        ]
    );
    let o = overlay_of(
        "toggle-imp.css",
        &format!("{sel} {{ opacity: 0.5 !important; }}"),
    );
    assert_eq!(look(&o)[0].as_deref(), Some("0.5"));
}

/// TIDAL rounds the player bar only while the now playing panel is open
/// (`._player_8c80ae6.nowPlayingVisible`); at rest a theme's
/// `* { border-radius }` reaches it in TIDAL 2.47.0 (measured). A part
/// TIDAL rounds by a class of its own (the quality badge) keeps TIDAL's
/// corners, now by the facts.
#[test]
fn a_themes_corners_reach_the_player_bar_tidal_leaves_square() {
    use dom_anchors::keys::{FOOTER, QUALITY_BADGE};
    let o = overlay_of("corners.css", "* { border-radius: 7px; }");
    let radius = |k: &str| o.hosts.get(k).and_then(|h| h.style.border_radius.clone());
    assert_eq!(radius(FOOTER).as_deref(), Some("7px"));
    assert_eq!(radius(QUALITY_BADGE), None);
}

/// TIDAL's rules for a state are heavier than its resting ones: the shuffle
/// switch takes TIDAL's colour by `[aria-checked=true]` (two classes'
/// weight), a sidebar row its fill and colour by `:hover`. A theme's
/// one-class rule wins at rest and loses in the state, as in TIDAL 2.47.0
/// (its own stylesheets).
#[test]
fn a_lighter_rule_loses_to_tidals_rules_for_a_state() {
    use dom_anchors::keys::SHUFFLE;
    let rules = "[data-test=\"shuffle\"] { color: rgb(1, 2, 3); }";
    let mut frame = dom_anchors::sample_frame();
    frame.player.as_mut().unwrap().shuffle = false;
    let off = overlay_in("state-off.css", rules, &frame);
    assert_eq!(color_at(&off, SHUFFLE).as_deref(), Some("rgb(1, 2, 3)"));
    frame.player.as_mut().unwrap().shuffle = true;
    let on = overlay_in("state-on.css", rules, &frame);
    assert_eq!(
        color_at(&on, SHUFFLE),
        None,
        "TIDAL's colour for a switch that is on"
    );

    // Under the pointer: a sidebar row that is not the open page's.
    let mut frame = dom_anchors::sample_frame();
    frame.sidebar.items.push(dom_anchors::SidebarItem {
        test: "sidebar-explore".into(),
        label: "Explore".into(),
        href: Some("/explore".into()),
        selected: false,
        rect: Some([0.0, 120.0, 200.0, 40.0]),
    });
    let tree = dom_anchors::build(&frame);
    let row = dom_anchors::keys::sidebar_item("sidebar-explore");
    let css = theme(
        "state-hover.css",
        &format!("{READY}\n[class*=\"_navigationItem_\"] {{ background-color: rgb(4, 5, 6); }}"),
    );
    let files: Files = Arc::default();
    files
        .lock()
        .unwrap()
        .insert("/state-hover.css".into(), css.as_bytes().to_vec());
    let base = serve(files);
    let data = temp_dir("state-hover.css");
    let luna = Luna::start(config(&data), Arc::new(MockHost::default())).unwrap();
    luna.install_theme(&format!("{base}/state-hover.css"));
    let fill = |o: &DomOverlay| {
        o.hosts
            .get(&row)
            .and_then(|h| h.style.background_color.clone())
    };
    let wait = |want: Option<&str>| {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            luna.sync_dom(tree.clone());
            luna.sync(Duration::from_secs(5));
            let o = luna.dom_overlay();
            if o.vars.contains_key("--casc-ready") && fill(&o).as_deref() == want {
                return;
            }
            assert!(
                Instant::now() < end,
                "the row's fill never became {want:?}: {:?}",
                fill(&o)
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    wait(Some("rgb(4, 5, 6)"));
    luna.dom_event(super::dom::DomEvent {
        target: super::dom::DomTarget::Host(row.clone()),
        kind: "hover".into(),
        data: serde_json::Value::Null,
    });
    wait(None);
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&data);
}

/// A step of [`state_case`]: the event to send first (its kind and the
/// anchor), the anchor to read and the value it must come to.
type Step<'a> = (Option<(&'a str, &'a str)>, &'a str, Option<&'a str>);

/// Runs a made-up theme over `frame`'s anchors and waits until `got`
/// reads `want` for `key`, sending `event` (`hover`, `focus`, `active`) to `at`
/// first when given.
fn state_case(
    name: &str,
    css: &str,
    frame: &dom_anchors::Frame,
    steps: &[Step],
    got: impl Fn(&super::dom::Style) -> Option<String>,
) {
    let tree = dom_anchors::build(frame);
    let files: Files = Arc::default();
    files
        .lock()
        .unwrap()
        .insert(format!("/{name}"), format!("{READY}\n{css}").into_bytes());
    let base = serve(files);
    let data = temp_dir(name);
    let luna = Luna::start(config(&data), Arc::new(MockHost::default())).unwrap();
    luna.install_theme(&format!("{base}/{name}"));
    for (event, key, want) in steps {
        if let Some((kind, at)) = event {
            luna.dom_event(super::dom::DomEvent {
                target: super::dom::DomTarget::Host((*at).to_string()),
                kind: (*kind).into(),
                // A press held (`active`) names the button's state.
                data: if *kind == "active" {
                    serde_json::json!({ "down": true })
                } else {
                    serde_json::Value::Null
                },
            });
        }
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            luna.sync_dom(tree.clone());
            luna.sync(Duration::from_secs(5));
            let o = luna.dom_overlay();
            let now = o.hosts.get(*key).and_then(|h| got(&h.style));
            if o.vars.contains_key("--casc-ready") && now.as_deref() == *want {
                break;
            }
            assert!(
                Instant::now() < end,
                "{name}: {key} never read {want:?} after {event:?}: {now:?}"
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&data);
}

/// TIDAL's rules that hold inside an element in a state: a track row's
/// cells take TIDAL's fill while the pointer is on the row
/// (`[role=row]:hover ._indexColumn_`, the cell itself not hovered) and
/// while the row is selected (`._tableRowSelected_ ._indexColumn_`), so a
/// theme's one-class fill for the cell wins only otherwise; the search
/// field takes TIDAL's colour while focused, so a theme's rule heavier
/// than TIDAL's resting one loses then, as in TIDAL 2.47.0 (its own
/// stylesheets).
#[test]
fn a_lighter_rule_loses_to_tidals_rules_inside_a_state() {
    use dom_anchors::keys::{SEARCH_INPUT, row, row_cell};
    let fill = |s: &super::dom::Style| s.background_color.clone();
    let cell = row_cell("album:55", 1, "index-col");
    let css = "[class*=\"_indexColumn_\"] { background-color: rgb(4, 5, 6); }";
    let mut frame = dom_anchors::sample_frame();
    state_case(
        "anc-hover.css",
        css,
        &frame,
        &[
            (None, &cell, Some("rgb(4, 5, 6)")),
            (Some(("hover", &row("album:55", 1))), &cell, None),
        ],
        fill,
    );
    frame.lists[0].rows[1].selected = true;
    state_case(
        "anc-selected.css",
        css,
        &frame,
        &[(None, &cell, None)],
        fill,
    );

    let colour = |s: &super::dom::Style| s.color.clone();
    state_case(
        "focus.css",
        "input[data-test=\"search-popover-search-field\"][type=\"search\"] { color: rgb(1, 2, 3); }",
        &dom_anchors::sample_frame(),
        &[
            (None, SEARCH_INPUT, Some("rgb(1, 2, 3)")),
            (Some(("focus", SEARCH_INPUT)), SEARCH_INPUT, None),
        ],
        colour,
    );
}

/// A theme's type on an element reaches the words inside it where TIDAL
/// gives them none of their own, as in TIDAL: Explore's page link carries
/// a theme's font to its words (`span._text_`, which TIDAL leaves to
/// inherit), the painter reading the words' own style; a sidebar row's
/// words keep TIDAL's own font (`._marketText_` sets one), so the row's
/// font from a theme does not reach them.
#[test]
fn a_themes_font_reaches_words_tidal_leaves_to_inherit() {
    use dom_anchors::keys::{page_link_text, sidebar_item_label};
    let mut frame = dom_anchors::sample_frame();
    frame
        .page
        .get_or_insert_with(Default::default)
        .page_links
        .push((
            Some([300.0, 100.0, 200.0, 40.0]),
            Some([340.0, 110.0, 100.0, 20.0]),
            "New".into(),
        ));
    let o = overlay_in(
        "inherit-font.css",
        "[data-test=\"page-link-New\"], [class*=\"_navigationItem_\"] { font-family: \"Probe Sans\"; }",
        &frame,
    );
    let font = |k: &str| o.hosts.get(k).and_then(|h| h.style.font_family.clone());
    assert_eq!(font(&page_link_text(0)).as_deref(), Some("\"Probe Sans\""));
    assert_eq!(font(&sidebar_item_label("sidebar-music")), None);
}

/// A theme's `:active` rule holds while the primary button is held on
/// the element (Chromium's `:active`); it never held in Tidalfast.
#[test]
fn a_themes_active_rule_holds_while_the_press_is_held() {
    use dom_anchors::keys::MINI_PLAYER;
    state_case(
        "active.css",
        "[data-test=\"enter-compact-mode\"]:active { opacity: 0.5; }",
        &dom_anchors::sample_frame(),
        &[
            (None, MINI_PLAYER, None),
            (Some(("active", MINI_PLAYER)), MINI_PLAYER, Some("0.5")),
        ],
        |s| s.opacity.clone(),
    );
}

/// TIDAL's rules while a press is held: the compact mode button's
/// `transform` comes from a three-class `:active` rule then (TIDAL 2.47.0's
/// own stylesheets), so a theme's one-attribute transform for it holds at
/// rest and loses while the button is held, as in TIDAL.
#[test]
fn a_lighter_rule_loses_to_tidals_rule_while_pressed() {
    use dom_anchors::keys::MINI_PLAYER;
    state_case(
        "active-tidal.css",
        "[data-test=\"enter-compact-mode\"] { transform: translate(3px, 4px); }",
        &dom_anchors::sample_frame(),
        &[
            (None, MINI_PLAYER, Some("translate(3px, 4px)")),
            (Some(("active", MINI_PLAYER)), MINI_PLAYER, None),
        ],
        |s| s.transform.clone(),
    );
}

/// A theme's `button` rule sets the player's utility buttons' padding and
/// fill, as in TIDAL 2.47.0, whose compact mode button has the browser's
/// padding and no fill heavier than one tag. Tidalfast's stand-in for the
/// bare button held them at two classes' weight.
#[test]
fn a_themes_button_rule_pads_and_fills_a_utility_button() {
    use dom_anchors::keys::MINI_PLAYER;
    let frame = dom_anchors::sample_frame();
    let o = overlay_in(
        "utility-button.css",
        "button { padding: 3px; background-color: rgb(4, 5, 6); }",
        &frame,
    );
    let style = &o
        .hosts
        .get(MINI_PLAYER)
        .expect("the compact mode button")
        .style;
    assert_eq!(style.padding.as_deref(), Some("3px"));
    assert_eq!(style.background_color.as_deref(), Some("rgb(4, 5, 6)"));
}

/// A theme's type on a song row's duration cell reaches the time's words
/// (TIDAL's bare `time`, which no rule of TIDAL's gives a font, size or
/// weight), the painter reading the words' own style.
#[test]
fn a_themes_font_reaches_a_rows_time() {
    use dom_anchors::keys::row_cell;
    let frame = dom_anchors::sample_frame();
    let o = overlay_in(
        "inherit-time.css",
        "[data-test=\"duration\"] { font-family: \"Probe Sans\"; font-size: 17px; }",
        &frame,
    );
    let words = row_cell("album:55", 0, "duration-time");
    let style = &o.hosts.get(&words).expect("the duration's words").style;
    assert_eq!(style.font_family.as_deref(), Some("\"Probe Sans\""));
    assert_eq!(style.font_size.as_deref(), Some("17px"));
}

/// The cascade looks up an element's TIDAL rules (and works out its
/// states) once per element, not once for each inherited property: with
/// nine of them it took the artist page longer than five seconds to take a
/// theme's styles.
#[test]
fn an_elements_tidal_rules_are_looked_up_once() {
    use super::dom_tests::{finish, results_until, start};
    let (luna, _host, dir) = start(
        r#"
const st = document.createElement("style");
st.textContent = `body { color: red; font-family: Probe; letter-spacing: 1px; cursor: pointer; }`;
document.head.append(st);
let at = document.body;
for (let i = 0; i < 200; i++) {
	const d = document.createElement("div");
	d.className = "row" + (i % 7);
	at.append(d);
	at = d;
}
const L = globalThis.__lunaTestDom;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
(async () => {
	await pause(400);
	const before = L.cssStatesRead ?? 0;
	st.textContent += ` .row3 { color: blue; }`;
	await pause(600);
	R.log = String((L.cssStatesRead ?? 0) - before);
})();
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["log"].is_null());
    finish(luna, dir);
    let reads: u64 = r["log"].as_str().unwrap_or("0").parse().unwrap_or(u64::MAX);
    assert!(
        reads <= 3 * 201,
        "states worked out {reads} times for 201 elements"
    );
}

/// A `background` shorthand without an image reads back the colour it
/// names in `getComputedStyle`, as in Chromium: none for `0 0` (TIDAL's
/// own sheets and plugins write it to clear a fill) or `none`, the colour
/// for `center / cover #111`. It came back as written: `0 0`.
#[test]
fn a_background_shorthand_reads_back_its_colour() {
    use super::dom_tests::{finish, results_until, start};
    let (luna, _host, dir) = start(
        r#"
const st = document.createElement("style");
st.textContent = `.z { background: 0 0; } .n { background: none; } .c { background: center / cover #111; } .r { background: red; }`;
document.head.append(st);
const els = ["z", "n", "c", "r"].map((c) => {
	const e = document.createElement("div");
	e.className = c;
	document.body.append(e);
	return e;
});
R.log = els.map((e) => getComputedStyle(e).backgroundColor).join("|");
"#,
    );
    let r = results_until(&luna, &dir, 10, |r| !r["log"].is_null());
    finish(luna, dir);
    assert_eq!(
        r["log"], "rgba(0, 0, 0, 0)|rgba(0, 0, 0, 0)|rgb(17, 17, 17)|rgb(255, 0, 0)",
        "{r}"
    );
}

/// A box that paints no background shows the one round it: StarryNight and
/// CoverTheme paint `body` and clear `#wimp`, which took their sky and glows
/// off the page. A colour `#wimp` has of its own covers `body`'s.
#[test]
fn a_cleared_root_shows_what_body_paints() {
    let sky = "linear-gradient(180deg, rgb(0, 0, 0) 0, rgb(20, 43, 68) 100%)";
    for (name, rules, colour, picture) in [
        (
            "sky.css",
            format!("body {{ background: {sky} fixed !important; }} #wimp {{ background: unset !important; }}"),
            "transparent",
            true,
        ),
        (
            "plain.css",
            "body { background: rgb(1, 2, 3) !important; } #wimp { background: unset !important; }".into(),
            "rgb(1, 2, 3)",
            false,
        ),
        (
            "covered.css",
            "body { background: rgb(1, 2, 3) !important; } #wimp { background: rgb(4, 5, 6) !important; }".into(),
            "rgb(4, 5, 6)",
            false,
        ),
        (
            "bare.css",
            "body, #wimp { background: unset !important; }".into(),
            "transparent",
            false,
        ),
    ] {
        let page = overlay_of(name, &rules).page.clone();
        assert_eq!(page.background_color.as_deref(), Some(colour), "{name}");
        let shown = page.background_image.is_some_and(|i| i.contains("20, 43, 68"));
        assert_eq!(shown, picture, "{name}");
    }
}
