//! Round 69: generic theme parity regression tests covering empty-string
//! `content: ""` pseudo-elements, full-box `placed()` covers, context menu and
//! submenu `backdrop-filter`/outer-shadow looks, rotated/translated/SVG/font
//! host labels, live TIDAL 2.47 DOM anchors, companion token CSS discovery,
//! `#main`/page gradient palette detection, and `mix-blend-mode` on anchors.
//! All tests use synthetic made-up themes with zero per-theme runtime hooks.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::Color32;

use super::dom::{DomOverlay, HostNode, HostOverride, HostTree, Style};
use super::dom_anchors::{self, Frame, keys};
use super::*;

fn overlay_when(
    name: &str,
    css: &str,
    tree: &dom::HostTree,
    ready: impl Fn(&DomOverlay) -> bool,
) -> Arc<DomOverlay> {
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

#[test]
fn empty_content_full_box_pseudos_paint_backdrop_and_tint_on_headers_and_menus() {
    use crate::ui::{backdrop, plugin_dom as pd};

    let css = r#"/* {"name": "Glass Deck"} */
:root { --deck-tint: rgba(15, 20, 30, 0.55); }
#mainHeader::before {
    content: "";
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 100%;
    backdrop-filter: blur(12px);
    background-color: var(--deck-tint);
}
[class*="_contextMenu_"] {
    background-color: transparent;
}
[class*="_contextMenu_"]::before {
    content: "";
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 100%;
    backdrop-filter: blur(12px);
    background-color: var(--deck-tint);
}
[class*="_subMenu_"] {
    background-color: transparent;
}
[class*="_subMenu_"]::before {
    content: "";
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 100%;
    backdrop-filter: blur(12px);
    background-color: var(--deck-tint);
}
"#;
    let tree = dom_anchors::build(&dom_anchors::sample_frame());
    let o = overlay_when("glass-deck.css", css, &tree, |o| {
        o.hosts
            .get(keys::HEADER)
            .and_then(|h| h.before.as_ref())
            .is_some()
            && o.hosts
                .get(keys::THEME_MENU)
                .and_then(|h| h.before.as_ref())
                .is_some()
            && o.hosts
                .get(keys::THEME_SUBMENU)
                .and_then(|h| h.before.as_ref())
                .is_some()
    });

    let hdr_before = o.hosts[keys::HEADER]
        .before
        .as_ref()
        .expect("#mainHeader::before");
    assert_eq!(
        hdr_before.content.as_deref(),
        Some(""),
        "empty content: \"\" must be preserved as Some(\"\")"
    );
    assert!(hdr_before.has_content());

    let menu_before = o.hosts[keys::THEME_MENU]
        .before
        .as_ref()
        .expect("_contextMenu_::before");
    assert_eq!(menu_before.content.as_deref(), Some(""));
    assert!(menu_before.has_content());

    let _gpu = backdrop::force(true);
    pd::test_overlay(Some((*o).clone()));

    let hdr_layers = pd::box_layers(&o.hosts[keys::HEADER], &pd::vars(), [1600.0, 900.0]);
    assert!(
        hdr_layers
            .iter()
            .any(|l| matches!(l, pd::BoxLayer::Backdrop(_))),
        "full-box ::before with top:0 left:0 100%x100% must emit Backdrop: {hdr_layers:?}"
    );
    assert!(
        hdr_layers
            .iter()
            .any(|l| matches!(l, pd::BoxLayer::Fill(c, _) if c.a() > 0)),
        "full-box ::before tint fill must not be dropped: {hdr_layers:?}"
    );
    assert!(
        !hdr_layers
            .iter()
            .any(|l| matches!(l, pd::BoxLayer::Frost(_))),
        "GPU backdrop must not fall back to BoxLayer::Frost: {hdr_layers:?}"
    );

    let [_, menu_look] = pd::menu_box_looks().expect("menu_box_looks must activate");
    let menu_look = menu_look.expect("THEME_MENU look");
    assert!(menu_look.backdrop.is_some(), "menu must carry backdrop");
    assert!(menu_look.layers, "menu must carry ::before tint layer");

    let sub_look = pd::submenu_box_look().expect("submenu_box_look must activate");
    assert!(sub_look.backdrop.is_some(), "submenu must carry backdrop");
    assert!(sub_look.layers, "submenu must carry ::before tint layer");

    pd::test_overlay(None);
}

#[test]
fn menu_direct_backdrop_and_outer_shadow_activate_menu_box_looks() {
    use crate::ui::{backdrop, plugin_dom as pd};

    // Case 1: translucent menu with direct backdrop-filter (no ::before).
    let mut o_blur = DomOverlay {
        version: 691,
        ..DomOverlay::default()
    };
    o_blur.hosts.insert(
        keys::THEME_MENU.into(),
        HostOverride {
            style: Style {
                background_color: Some("rgba(20, 24, 32, 0.5)".into()),
                backdrop_filter: Some("blur(10px)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    let _gpu = backdrop::force(true);
    pd::test_overlay(Some(o_blur.clone()));
    let layers = pd::box_layers(
        &o_blur.hosts[keys::THEME_MENU],
        &pd::vars(),
        [1280.0, 800.0],
    );
    assert!(
        !layers.iter().any(|l| matches!(l, pd::BoxLayer::Frost(_))),
        "translucent GPU-backed box must not emit BoxLayer::Frost: {layers:?}"
    );
    let [_, menu] = pd::menu_box_looks().expect("direct backdrop must activate menu_box_looks");
    assert!(menu.expect("menu look").backdrop.is_some());

    // Case 2: menu with outer box-shadow only (no inset glow, no border, no layers).
    let mut o_shadow = DomOverlay {
        version: 692,
        ..DomOverlay::default()
    };
    o_shadow.hosts.insert(
        keys::THEME_MENU.into(),
        HostOverride {
            style: Style {
                box_shadow: Some("0 8px 24px rgba(0, 200, 255, 0.5)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    pd::test_overlay(Some(o_shadow));
    let [_, menu] = pd::menu_box_looks().expect("outer shadow must activate menu_box_looks");
    assert!(menu.expect("menu look").has_outer_shadow());
    pd::test_overlay(None);
}

#[test]
fn content_url_svg_and_rotated_translated_icon_button_pseudos() {
    let css = r#"/* {"name": "Mono Controls"} */
html { --ctrl-ready: 1; }
button[data-test="play"]::before {
    content: "▶";
    position: absolute;
    transform: translate(3px, -3px);
    font-family: monospace;
}
button[data-test="volume"]:has([data-test="icon--player__volume-mid"])::before {
    content: "V";
    position: absolute;
    transform: translateX(-2px) rotate(180deg);
}
#mainHeader::before {
    content: url("data:image/svg+xml,%3Csvg%20xmlns%3D'http://www.w3.org/2000/svg'%20width%3D'240'%20height%3D'160'%3E%3C/svg%3E");
    transform: translateX(-40px) scale(0.13);
}
"#;
    let mut frame = dom_anchors::sample_frame();
    if let Some(p) = frame.player.as_mut() {
        p.playing = false;
        p.muted = false;
        p.volume = 0.4;
    }
    let tree = dom_anchors::build(&frame);
    let o = overlay_when("mono-controls.css", css, &tree, |o| {
        o.vars.contains_key("--ctrl-ready")
    });

    let play_before = o.hosts[keys::PLAY].before.as_ref().expect("play::before");
    assert_eq!(play_before.content.as_deref(), Some("▶"));
    assert_eq!(play_before.font_family.as_deref(), Some("monospace"));

    let vol_before = o.hosts[keys::MUTE]
        .before
        .as_ref()
        .expect("volume:has(icon--player__volume-mid)::before must match");
    assert_eq!(vol_before.content.as_deref(), Some("V"));

    let hdr_before = o.hosts[keys::HEADER]
        .before
        .as_ref()
        .expect("header content: url(...)");
    assert_eq!(
        hdr_before.content, None,
        "content: url(...) must stay out of Style.content"
    );
    assert!(
        hdr_before
            .content_image
            .as_deref()
            .is_some_and(|u| u.starts_with("data:image/svg+xml,")),
        "content: url(...) must populate Style.content_image: {:?}",
        hdr_before.content_image
    );
    assert!(hdr_before.has_content());
}

#[test]
fn live_tidal_247_dom_anchors_emit_updated_classes_and_attrs() {
    fn find<'a>(tree: &'a dom::HostTree, key: &str) -> &'a dom::HostNode {
        tree.nodes
            .iter()
            .find(|n| n.key == key)
            .unwrap_or_else(|| panic!("missing anchor {key}"))
    }
    let has_class = |n: &dom::HostNode, needle: &str| {
        dom_anchors::attr(n, "class")
            .unwrap_or("")
            .split_whitespace()
            .any(|c| c == needle)
    };

    // 1. Shell, header scroll state, search popover, player bar volume & repeat-one.
    let mut frame = dom_anchors::sample_frame();
    frame.main_scroll = Some([120.0, 2000.0]);
    if let Some(p) = frame.player.as_mut() {
        p.repeat = "one".into();
        p.muted = false;
        p.volume = 0.4;
    }
    let tree = dom_anchors::build(&frame);
    assert!(has_class(
        find(&tree, keys::NOW_PLAYING),
        "_nowPlayingContainer_88d37df"
    ));
    assert!(has_class(find(&tree, keys::HEADER), "_header_3fe665f"));
    assert!(has_class(find(&tree, keys::HEADER), "_scrolled_38d655a"));
    assert!(has_class(find(&tree, keys::HEADER_LOGO), "_logo_be7e755"));
    assert!(has_class(find(&tree, keys::SEARCH), "_container_5116191"));
    assert!(has_class(find(&tree, keys::SEARCH), "_isLoggedIn_9399dce"));
    assert_eq!(
        dom_anchors::attr(find(&tree, keys::REPEAT), "aria-label"),
        Some("Repeat one")
    );
    assert_eq!(
        dom_anchors::attr(find(&tree, "mute:icon"), "data-test"),
        Some("icon--player__volume-mid")
    );
    assert!(has_class(
        find(&tree, keys::PROGRESS_TOOLTIP),
        "_toolTip_01e988e"
    ));

    // Unscrolled header and muted/high volume + repeat-all checks.
    frame.main_scroll = Some([0.0, 2000.0]);
    if let Some(p) = frame.player.as_mut() {
        p.repeat = "all".into();
        p.muted = true;
    }
    let tree_muted = dom_anchors::build(&frame);
    assert!(!has_class(
        find(&tree_muted, keys::HEADER),
        "_scrolled_38d655a"
    ));
    assert_eq!(
        dom_anchors::attr(find(&tree_muted, keys::REPEAT), "aria-label"),
        Some("Repeat")
    );
    assert_eq!(
        dom_anchors::attr(find(&tree_muted, "mute:icon"), "data-test"),
        Some("icon--player__volume-mute")
    );
    if let Some(p) = frame.player.as_mut() {
        p.muted = false;
        p.volume = 0.85;
    }
    let tree_high = dom_anchors::build(&frame);
    assert_eq!(
        dom_anchors::attr(find(&tree_high, "mute:icon"), "data-test"),
        Some("icon--player__volume")
    );

    // 2. Artist profile DOM: _theme_4041340, <img profile-backdrop>, profile-biography.
    let mut artist_frame = dom_anchors::sample_frame();
    artist_frame.page = Some(dom_anchors::Page {
        rect: Some([240.0, 64.0, 1000.0, 800.0]),
        page_id: Some("artist".into()),
        artist_header: Some([240.0, 64.0, 1000.0, 400.0]),
        artist_name: Some([280.0, 200.0, 300.0, 48.0]),
        artist_meta: Some(dom_anchors::ArtistMeta {
            biography: Some((Some([280.0, 280.0, 600.0, 80.0]), vec!["Bio text".into()])),
            ..Default::default()
        }),
        ..Default::default()
    });
    let atree = dom_anchors::build(&artist_frame);
    assert_eq!(
        dom_anchors::attr(find(&atree, keys::PAGE), "data-test"),
        Some("artist-profile")
    );
    assert!(has_class(find(&atree, keys::PAGE), "_theme_4041340"));
    let backdrop = find(&atree, keys::ARTIST_BACKDROP);
    assert_eq!(backdrop.tag, "img");
    assert_eq!(
        dom_anchors::attr(backdrop, "data-test"),
        Some("profile-backdrop")
    );
    assert!(has_class(backdrop, "_artwork_1c05848"));
    assert!(has_class(backdrop, "_profilePoster_95d5b58"));
    assert!(has_class(backdrop, "_profileBackdrop_1f536e8"));
    let bio = find(&atree, keys::PAGE_PROFILE_BIOGRAPHY);
    assert_eq!(bio.tag, "section");
    assert_eq!(
        dom_anchors::attr(bio, "data-test"),
        Some("profile-biography")
    );
    assert!(has_class(bio, "_container_800b403"));
    assert!(has_class(
        find(&atree, keys::PAGE_PROFILE_BIOGRAPHY_TEXT),
        "_clamped_c59e908"
    ));

    // 3. Playlist header container, pinned smallHeader, filter icon, cards, playing row, credits.
    let mut pl_frame = dom_anchors::sample_frame();
    pl_frame.page = Some(dom_anchors::Page {
        rect: Some([240.0, 64.0, 1000.0, 800.0]),
        page_id: Some("playlist".into()),
        data: Some([240.0, 80.0, 1000.0, 220.0]),
        small_header: Some([240.0, 64.0, 1000.0, 56.0]),
        filter: Some(dom_anchors::FilterInput {
            rect: Some([900.0, 310.0, 200.0, 32.0]),
            value: String::new(),
        }),
        actions: vec![dom_anchors::HeaderAction {
            test: "credits-button".into(),
            label: "Credits".into(),
            rect: Some([500.0, 240.0, 80.0, 40.0]),
            ..Default::default()
        }],
        cards: [false, true]
            .map(|artist| dom_anchors::GridCard {
                rect: Some([260.0, 400.0, 180.0, 240.0]),
                cover: Some([260.0, 400.0, 180.0, 180.0]),
                artist,
                ..Default::default()
            })
            .into(),
        ..Default::default()
    });
    pl_frame.lists = vec![dom_anchors::TrackList {
        id: "playlist:pl1".into(),
        rect: Some([240.0, 360.0, 1000.0, 300.0]),
        rows: vec![dom_anchors::TrackRow {
            index: 0,
            track_id: "t1".into(),
            title: "Song One".into(),
            playing: true,
            explicit: true,
            rect: Some([240.0, 360.0, 1000.0, 56.0]),
            image_rect: Some([256.0, 368.0, 40.0, 40.0]),
            title_rect: Some([310.0, 368.0, 200.0, 20.0]),
            explicit_rect: Some([516.0, 370.0, 16.0, 16.0]),
            ..Default::default()
        }],
        ..Default::default()
    }];
    let ptree = dom_anchors::build(&pl_frame);
    assert_eq!(
        dom_anchors::attr(find(&ptree, keys::PLAYLIST_HEADER_CONTAINER), "data-test"),
        Some("playlist-header-container")
    );
    let small = find(&ptree, keys::PAGE_SMALL_HEADER);
    assert_eq!(dom_anchors::attr(small, "data-test"), Some("small-header"));
    assert!(has_class(small, "_smallHeader_224566f"));
    assert!(has_class(
        find(&ptree, keys::PAGE_SMALL_HEADER_BAR),
        "_bar_21140dc"
    ));
    assert!(has_class(
        find(&ptree, keys::PAGE_FILTER_ICON),
        "_icon_74fb190"
    ));
    // TIDAL rounds the picture of its cards' `artist` variant only.
    for (card, round) in [(0, false), (1, true)] {
        let wrapper = find(&ptree, &keys::card_cover_wrapper(card));
        assert_eq!(has_class(wrapper, "_rounded_cc3b823"), round, "{card}");
    }
    assert!(has_class(
        find(&ptree, &keys::page_action("credits-button")),
        "_creditsOverlay_b234d8c"
    ));
    let playing_ind = ptree
        .nodes
        .iter()
        .find(|n| dom_anchors::attr(n, "data-test") == Some("current-playing-indicator"))
        .expect("playing row must emit current-playing-indicator");
    assert!(has_class(playing_ind, "_soundbarIcon_a5393b4"));
    assert!(
        ptree
            .nodes
            .iter()
            .any(|n| n.tag == "span" && has_class(n, "_badges_109b255")),
        "explicit row must wrap badge in span._badges_109b255"
    );
}

#[test]
fn companion_defaults_discovery_and_catalog_pairing() {
    use super::themes;

    // Synthetic theme reading 10 undeclared custom tokens (plus TIDAL --wave-*).
    let mut theme_css = String::from(
        "/* {\"name\": \"Synthetic Grid\"} */\n\
         body { color: var(--wave-color-text-main); }\n",
    );
    let mut settings_css = String::from(":root {\n");
    for i in 0..10 {
        theme_css.push_str(&format!(".box-{i} {{ color: var(--grid-tok-{i}); }}\n"));
        settings_css.push_str(&format!("  --grid-tok-{i}: #112233;\n"));
    }
    // Pad theme so companion is < 1/3 its length (matching real theme + settings ratio).
    for i in 0..40 {
        theme_css.push_str(&format!(
            ".rule-{i} {{ margin: 0; padding: 0; border: none; }}\n"
        ));
    }
    settings_css.push_str("}\n");

    let missing = themes::missing_vars(&theme_css);
    assert_eq!(
        missing.len(),
        10,
        "TIDAL --wave-* must be excluded: {missing:?}"
    );

    let url = "https://raw.githubusercontent.com/example/grid-theme/HEAD/theme.css";
    let paths = vec![
        "README.md".to_string(),
        "grid-settings.css".to_string(),
        "theme.css".to_string(),
    ];
    let found = themes::discover_companion(
        url,
        &theme_css,
        &["windows", "win"],
        &mut |_| Some(paths.clone()),
        &mut |u| {
            assert_eq!(
                u,
                "https://raw.githubusercontent.com/example/grid-theme/HEAD/grid-settings.css"
            );
            Some(settings_css.clone())
        },
    );
    assert_eq!(
        found,
        Some((
            "https://raw.githubusercontent.com/example/grid-theme/HEAD/grid-settings.css".into(),
            settings_css.clone()
        ))
    );
    let combined = themes::with_base(&settings_css, &theme_css);
    assert!(combined.starts_with(":root {"));
    assert!(combined.contains("--grid-tok-0: #112233;"));

    // Catalog entry with companion settings pairs automatically.
    let tui_base = crate::plugins::store_index::catalog_base(
        "https://raw.githubusercontent.com/InterstellarOne/Tidal-TUI/HEAD/tidaluna.css",
    );
    assert_eq!(
        tui_base.as_deref(),
        Some("https://raw.githubusercontent.com/InterstellarOne/Tidal-TUI/HEAD/tui-settings.css")
    );
}

#[test]
fn palette_detects_main_and_page_gradients_and_mix_blend_mode() {
    use crate::theme::Palette;
    use crate::ui::plugin_dom as pd;

    // Light opaque gradient on `#main` (not `_mainContainer_`) flips dark base to light.
    let mut o_main = DomOverlay {
        version: 693,
        ..DomOverlay::default()
    };
    o_main.hosts.insert(
        keys::MAIN.into(),
        HostOverride {
            style: Style {
                background_image: Some("linear-gradient(180deg, #f4f6fa 0%, #e8ecf4 100%)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    let p_main = pd::themed(&Palette::dark(), &o_main);
    assert!(
        !p_main.dark,
        "#main light gradient must yield light palette"
    );

    // Light opaque gradient on page (`body`/`#wimp`) also flips dark base to light.
    let mut o_page = DomOverlay {
        version: 694,
        ..DomOverlay::default()
    };
    o_page.page.background_image = Some("linear-gradient(90deg, #ffffff 0%, #f0f2f5 100%)".into());
    let p_page = pd::themed(&Palette::dark(), &o_page);
    assert!(!p_page.dark, "page light gradient must yield light palette");

    // CSS mix-blend-mode compositing math + anchor lookup.
    assert_eq!(
        pd::blend_css_mode("difference", Color32::WHITE, Color32::WHITE),
        Color32::BLACK
    );
    assert_eq!(
        pd::blend_css_mode("difference", Color32::WHITE, Color32::BLACK),
        Color32::WHITE
    );
    let mut o_blend = DomOverlay {
        version: 695,
        ..DomOverlay::default()
    };
    o_blend.hosts.insert(
        keys::CURRENT_TIME.into(),
        HostOverride {
            style: Style {
                mix_blend_mode: Some("difference".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    pd::test_overlay(Some(o_blend));
    assert_eq!(
        pd::blend_over(&[keys::CURRENT_TIME], Color32::WHITE, Color32::WHITE),
        Color32::BLACK
    );
    assert_eq!(
        pd::blend_over(&[keys::CURRENT_TIME], Color32::WHITE, Color32::BLACK),
        Color32::WHITE
    );
    pd::test_overlay(None);
}

#[test]
fn sidebar_outline_is_occluded_while_now_playing_is_open() {
    use crate::ui::plugin_dom as pd;

    let mut frame = Frame {
        viewport: [1280.0, 720.0],
        path: "/".into(),
        ..Frame::default()
    };
    frame.shell.rect = Some([0.0, 0.0, 1280.0, 720.0]);
    frame.shell.main = Some([0.0, 32.0, 1280.0, 600.0]);
    frame.sidebar.rect = Some([0.0, 32.0, 240.0, 600.0]);
    frame.now_playing = Some(dom_anchors::NowPlaying {
        rect: Some([0.0, 32.0, 1280.0, 600.0]),
        ..Default::default()
    });
    let tree = dom_anchors::build(&frame);
    let np_rect = Some(egui::Rect::from_min_size(
        egui::pos2(0.0, 32.0),
        egui::vec2(1280.0, 600.0),
    ));

    assert!(
        pd::test_node_occluded(&tree, keys::SIDEBAR, false, true, np_rect, None),
        "sidebar outline must be occluded while docked Now Playing is open"
    );
    assert!(
        !pd::test_node_occluded(&tree, keys::SIDEBAR, false, false, None, None),
        "sidebar outline must paint normally when Now Playing is closed"
    );
    assert!(
        !pd::test_node_occluded(&tree, keys::NOW_PLAYING, false, true, np_rect, None),
        "Now Playing itself must not be occluded while open"
    );
}

#[test]
fn page_transform_moves_unanchored_children_when_page_exceeds_main_content() {
    use crate::ui::plugin_dom as pd;

    // Real full Home anchor tree with a floating player bar: `shell.main`
    // (MAIN / MAIN_CONTENT / SCROLL_SLOT) stops above the bar (h=600) while
    // `PAGE` extends underneath it (h=690), with `CONTENT_AREA` + `HEADER`
    // covering only the top header strip. Un-anchored shapes inside `PAGE`
    // (e.g. Home's compact "Recently played" shelf) must still move with
    // `PAGE`'s `translateY(-50px)` while header shapes stay fixed.
    let mut frame = Frame {
        viewport: [1280.0, 720.0],
        path: "/".into(),
        ..Frame::default()
    };
    frame.shell.rect = Some([0.0, 0.0, 1280.0, 720.0]);
    frame.shell.main = Some([0.0, 32.0, 1280.0, 600.0]);
    frame.shell.header = Some([240.0, 32.0, 1040.0, 64.0]);
    frame.sidebar.rect = Some([0.0, 32.0, 240.0, 600.0]);
    frame.page = Some(dom_anchors::Page {
        page_id: Some("home".into()),
        feed: true,
        rect: Some([240.0, 32.0, 1040.0, 690.0]),
        ..dom_anchors::Page::default()
    });
    let tree = dom_anchors::build(&frame);
    let content_area = tree
        .nodes
        .iter()
        .find(|n| n.key == keys::CONTENT_AREA)
        .expect("CONTENT_AREA anchor");
    assert_eq!(
        content_area.rect, frame.shell.header,
        "CONTENT_AREA must cover only the header strip, not the full main column"
    );

    let mut o = DomOverlay {
        version: 696,
        ..DomOverlay::default()
    };
    o.hosts.insert(
        keys::PAGE.into(),
        HostOverride {
            style: Style {
                transform: Some("translateY(-50px)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    pd::test_clear_underlay();
    pd::test_overlay(Some(o));
    let ctx = egui::Context::default();
    let compact_orig = egui::Rect::from_min_size(egui::pos2(300.0, 400.0), egui::vec2(200.0, 60.0));
    let header_orig = egui::Rect::from_min_size(egui::pos2(300.0, 40.0), egui::vec2(120.0, 32.0));
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            ..Default::default()
        },
        |ui| {
            ui.painter()
                .rect_filled(header_orig, 0.0, Color32::from_rgb(78, 90, 12));
            ui.painter()
                .rect_filled(compact_orig, 0.0, Color32::from_rgb(12, 34, 56));
            pd::test_underlay_flush(ui.ctx(), Arc::new(tree.clone()));
        },
    );
    out.textures_delta.clear();
    pd::test_overlay(None);
    pd::test_clear_underlay();

    fn find_rect(shape: &egui::Shape, target: Color32) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Rect(r) if r.fill == target => Some(r.rect),
            egui::Shape::Vec(v) => v.iter().find_map(|s| find_rect(s, target)),
            _ => None,
        }
    }
    let moved = out
        .shapes
        .iter()
        .find_map(|s| find_rect(&s.shape, Color32::from_rgb(12, 34, 56)))
        .expect("un-anchored compact shelf shape must remain painted");
    assert!(
        (moved.min.y - 350.0).abs() < 1.0,
        "un-anchored shape inside PAGE must shift by -50px in full Home tree, got {moved:?}"
    );
    let header = out
        .shapes
        .iter()
        .find_map(|s| find_rect(&s.shape, Color32::from_rgb(78, 90, 12)))
        .expect("header shape must remain painted");
    assert!(
        (header.min.y - 40.0).abs() < 1.0,
        "header shape must NOT move with PAGE transform, got {header:?}"
    );
}

#[test]
fn now_playing_backdrop_filter_and_light_detection_are_generic() {
    use crate::ui::plugin_dom as pd;

    let ctx = egui::Context::default();
    let mut o = DomOverlay {
        version: 697,
        ..DomOverlay::default()
    };
    o.hosts.insert(
        keys::NP_BACKGROUND.into(),
        HostOverride {
            style: Style {
                filter: Some("brightness(200%) saturate(80%)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    pd::test_overlay(Some(o));
    let (gpu, cpu) = pd::now_playing_backdrop_filter().expect("backdrop filter parsed");
    assert!(
        !gpu.rows.is_empty(),
        "brightness/saturate must produce GPU color rows"
    );
    let [r, g, b] = cpu.apply_color([96, 96, 96]);
    assert!(
        r > 180 && g > 180 && b > 180,
        "brightness(200%) must brighten mid-dark cover"
    );
    assert!(
        pd::now_playing_is_light_themed(&ctx),
        "brightened Now Playing backdrop must signal light theme"
    );

    // Darkening filter stays dark.
    let mut o_dark = DomOverlay {
        version: 698,
        ..DomOverlay::default()
    };
    o_dark.hosts.insert(
        keys::NP_BACKGROUND.into(),
        HostOverride {
            style: Style {
                filter: Some("brightness(50%)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    pd::test_overlay(Some(o_dark));
    assert!(
        !pd::now_playing_is_light_themed(&ctx),
        "darkened backdrop must stay dark"
    );

    // Light footer bar alone (with default dark cover intact) must NOT flip
    // Now Playing to light mode, and unhandled opacity-only filter returns None.
    let mut o_light_bar = DomOverlay {
        version: 699,
        ..DomOverlay::default()
    };
    o_light_bar.hosts.insert(
        keys::FOOTER.into(),
        HostOverride {
            style: Style {
                background_color: Some("rgba(255, 255, 255, 0.25)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    o_light_bar.hosts.insert(
        keys::NP_BACKGROUND.into(),
        HostOverride {
            style: Style {
                filter: Some("opacity(0.5)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    pd::test_overlay(Some(o_light_bar));
    assert!(
        !pd::now_playing_is_light_themed(&ctx),
        "light footer bar over dark cover must not trigger light Now Playing"
    );
    assert!(
        pd::now_playing_backdrop_filter().is_none(),
        "opacity-only filter must not be consumed by now_playing_backdrop_filter"
    );
    pd::test_overlay(None);
}

#[test]
fn content_var_resolving_to_none_does_not_create_empty_pseudo() {
    let tree = HostTree {
        viewport: [1280.0, 800.0],
        path: "/".into(),
        nodes: vec![
            HostNode {
                key: "box".into(),
                parent: None,
                tag: "div".into(),
                attrs: vec![("class".into(), "target".into())],
                text: None,
                rect: Some([0.0, 0.0, 100.0, 40.0]),
                value: None,
                scroll: None,
                stand_in: false,
            },
            HostNode {
                key: "sentinel".into(),
                parent: None,
                tag: "div".into(),
                attrs: vec![("class".into(), "sentinel".into())],
                text: None,
                rect: Some([0.0, 40.0, 100.0, 20.0]),
                value: None,
                scroll: None,
                stand_in: false,
            },
        ],
        ..HostTree::default()
    };
    let css = ":root { --no-content: none; }\n\
               .target::before { content: var(--no-content); background: red; }\n\
               .sentinel { color: #123456; }\n";
    let overlay = overlay_when("var_none.css", css, &tree, |o| {
        o.hosts.contains_key("sentinel")
    });
    assert!(
        overlay
            .hosts
            .get("box")
            .and_then(|h| h.before.as_ref())
            .is_none(),
        "content: var(--no-content) resolving to none must not create a pseudo box: {:?}",
        overlay.hosts.get("box")
    );
}

#[test]
fn svg_intrinsic_size_reads_width_height_and_viewbox() {
    use crate::ui::plugin_slots::svg_intrinsic_size;

    let explicit = br#"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="80" viewBox="0 0 640 160"></svg>"#;
    assert_eq!(svg_intrinsic_size(explicit), Some(egui::vec2(320.0, 80.0)));

    let viewbox_only = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 100"></svg>"#;
    assert_eq!(
        svg_intrinsic_size(viewbox_only),
        Some(egui::vec2(400.0, 100.0))
    );

    let width_and_vb = br#"<svg width="200px" viewBox="0,0,400,100"></svg>"#;
    assert_eq!(
        svg_intrinsic_size(width_and_vb),
        Some(egui::vec2(200.0, 50.0))
    );
}

#[test]
fn monochrome_key_css_selectors_and_market_pill_vars_flow_through_luna_cascade() {
    let frame = Frame {
        lists: vec![dom_anchors::TrackList {
            id: "playlist:pl1".into(),
            rect: Some([240.0, 360.0, 1000.0, 300.0]),
            rows: vec![dom_anchors::TrackRow {
                index: 0,
                track_id: "t1".into(),
                title: "Song One".into(),
                rect: Some([240.0, 360.0, 1000.0, 48.0]),
                bpm_rect: Some([1090.0, 360.0, 50.0, 48.0]),
                bpm_text: Some("128".into()),
                key_rect: Some([1140.0, 360.0, 40.0, 48.0]),
                key_text: Some("10A".into()),
                key_pill_rect: Some([1140.0, 374.0, 34.0, 20.0]),
                key_pill_status: Some("insight"),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let tree = dom_anchors::build(&frame);
    let key_anchor = keys::row_cell("playlist:pl1", 0, "key");
    let pill_anchor = keys::row_cell("playlist:pl1", 0, "key-pill");

    let css = r#"/* {"name": "Mono Keys"} */
:root {
    --market-pill-insight-variant-background-color: #222224;
    --market-pill-insight-variant-text-color: #f0f0f2;
}
[data-test="track-row-key"] {
    filter: grayscale(1);
}
[data-test="track-row-key"] [class*="marketPill"] {
    background-color: #28282a;
    color: #e4e4e7;
    border-radius: 6px;
}
"#;
    let overlay = overlay_when("mono_keys.css", css, &tree, |o| {
        o.hosts.contains_key(&key_anchor) && o.hosts.contains_key(&pill_anchor)
    });
    assert_eq!(
        overlay
            .hosts
            .get(&key_anchor)
            .and_then(|h| h.style.filter.as_deref()),
        Some("grayscale(1)")
    );
    let pill = overlay
        .hosts
        .get(&pill_anchor)
        .expect("key-pill host style");
    assert!(pill.style.background_color.is_some(), "{:?}", pill.style);
    assert!(pill.style.color.is_some(), "{:?}", pill.style);
    assert_eq!(pill.style.border_radius.as_deref(), Some("6px"));
    assert_eq!(
        overlay
            .vars
            .get("--market-pill-insight-variant-background-color")
            .map(String::as_str),
        Some("#222224")
    );
    assert_eq!(
        overlay
            .vars
            .get("--market-pill-insight-variant-text-color")
            .map(String::as_str),
        Some("#f0f0f2")
    );
}
