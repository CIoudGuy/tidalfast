//! Tree mirroring & underlay stage 9 tests: secondary `Uris` tables
//! (`plugin_dom::row_table`), collection Download / Save as playlist header
//! anchors, equal-rect parent/leaf ink tie-breaking, fill-claimed borders,
//! container shell unblocking, overlay sibling ordering, and popup menu layer
//! scoping.

use std::sync::Arc;

use egui::{Color32, CornerRadius, LayerId, Order, Pos2, Rect};

use crate::ui::plugin_dom::{self, ListHeadings};

use super::dom::{DomOverlay, HostNode, HostOverride, HostTree, Style};
use super::dom_anchors::{self, TrackRow, keys};

/// `plugin_dom::row_table(list, index)` peeks `table_slot`'s predicate so
/// secondary `Uris` tables (`tracks#2`) resolve cleanly before `row()`, inside
/// `row()`, and even when table 1 has only a single row at `index == 0`
/// followed by `list_header`.
#[test]
fn row_table_tracks_secondary_uris_tables_including_single_row_collision() {
    plugin_dom::test_overlay(Some(DomOverlay {
        version: 1,
        ..DomOverlay::default()
    }));
    let _ = plugin_dom::test_frame_reset(Some("row:tracks#2:0"));

    let ctx = egui::Context::default();
    let mut table2_row0_before = String::new();
    let mut table2_row0_during = String::new();
    let mut table1_row0_during = String::new();
    let mut table1_row1_before = String::new();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let r1 = Rect::from_min_size(Pos2::new(20.0, 60.0), egui::vec2(400.0, 48.0));
        let r2 = Rect::from_min_size(Pos2::new(20.0, 140.0), egui::vec2(400.0, 48.0));
        // Table 1 has a single row at index 0.
        assert_eq!(plugin_dom::row_table("tracks", 0), "tracks");
        plugin_dom::row(ui, "tracks", 0, r1, |_tr: &mut TrackRow| {
            table1_row0_during = plugin_dom::row_table("tracks", 0);
        });
        // Peeking index 1 stays in table 1 (1 > 0).
        table1_row1_before = plugin_dom::row_table("tracks", 1);

        // Second table header starts table 2 and invalidates stale row_table.
        plugin_dom::list_header(
            "tracks",
            Rect::from_min_size(Pos2::new(20.0, 110.0), egui::vec2(400.0, 24.0)),
            ListHeadings {
                time: None,
                album: None,
                added: None,
                bpm: None,
                key: None,
            },
        );
        table2_row0_before = plugin_dom::row_table("tracks", 0);
        plugin_dom::row(ui, "tracks", 0, r2, |_tr: &mut TrackRow| {
            table2_row0_during = plugin_dom::row_table("tracks", 0);
        });
    })
    .textures_delta
    .clear();

    assert_eq!(table1_row0_during, "tracks");
    assert_eq!(table1_row1_before, "tracks");
    assert_eq!(table2_row0_before, "tracks#2");
    assert_eq!(table2_row0_during, "tracks#2");
    let frame = plugin_dom::test_frame_reset(None);
    assert_eq!(frame.lists.len(), 2);
    assert_eq!(frame.lists[0].id, "tracks");
    assert_eq!(frame.lists[1].id, "tracks#2");
    plugin_dom::test_overlay(None);
}

/// Album and playlist header action helpers (`page_action_download` and
/// `page_action_save_as_playlist`) register `[data-test=download-button]` and
/// `[data-test=save-as-playlist-button]` inside `PAGE_OVERFLOW_BUTTONS` before
/// `favorite-button`.
#[test]
fn download_and_save_as_playlist_header_action_anchors_order_before_favorite() {
    plugin_dom::test_overlay(Some(DomOverlay {
        version: 1,
        ..DomOverlay::default()
    }));
    let _ = plugin_dom::test_frame_reset(None);

    let r = |x: f32| {
        Some(Rect::from_min_size(
            Pos2::new(x, 200.0),
            egui::vec2(48.0, 48.0),
        ))
    };
    plugin_dom::note(|f| {
        f.page = Some(dom_anchors::Page {
            rect: Some([240.0, 40.0, 1200.0, 800.0]),
            page_id: Some("album".into()),
            ..Default::default()
        });
    });
    plugin_dom::page_action("favorite-button", "Add", r(420.0), r(432.0), r(420.0), None);
    plugin_dom::page_action_save_as_playlist("Save as playlist", r(360.0), r(372.0), r(360.0));
    plugin_dom::page_action_download("Download", r(300.0), r(312.0), r(300.0));

    let frame = plugin_dom::test_frame_reset(None);
    let tree = dom_anchors::build(&frame);
    let overflow: Vec<&str> = tree
        .nodes
        .iter()
        .filter(|n| n.parent.as_deref() == Some(keys::PAGE_OVERFLOW_BUTTONS))
        .map(|n| n.key.as_str())
        .collect();
    assert_eq!(
        overflow,
        vec![
            keys::page_action_download().as_str(),
            keys::page_action_save_as_playlist().as_str(),
            keys::page_action("favorite-button").as_str(),
        ]
    );
    plugin_dom::test_overlay(None);
}

fn node(key: &str, parent: Option<&str>, tag: &'static str, rect: [f32; 4]) -> HostNode {
    HostNode {
        key: key.into(),
        parent: parent.map(str::to_string),
        tag: tag.into(),
        rect: Some(rect),
        ..HostNode::default()
    }
}

/// When a parent container (`holds == true`, `color: None`) and its leaf child
/// (`holds == false`, `color: pink`) share identical rects, `underlay::flush`
/// must prefer the deeper leaf over the shallower container.
#[test]
fn underlay_inked_prefers_deeper_leaf_when_parent_and_leaf_share_rect() {
    plugin_dom::test_clear_underlay();
    let pink = Color32::from_rgb(255, 0, 200);
    let mut o = DomOverlay {
        version: 101,
        ..DomOverlay::default()
    };
    o.hosts.insert(
        "tie:leaf".into(),
        HostOverride {
            style: Style {
                color: Some("rgb(255, 0, 200)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    plugin_dom::test_overlay(Some(o));

    let shared = [20.0, 20.0, 140.0, 24.0];
    let tree = Arc::new(HostTree {
        nodes: vec![
            node("tie:root", None, "div", [0.0, 0.0, 400.0, 200.0]),
            node("tie:parent", Some("tie:root"), "div", shared),
            node("tie:leaf", Some("tie:parent"), "span", shared),
        ],
        ..HostTree::default()
    });
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.painter().text(
            Pos2::new(24.0, 24.0),
            egui::Align2::LEFT_TOP,
            "Kicker",
            egui::FontId::proportional(14.0),
            Color32::WHITE,
        );
        plugin_dom::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
    });
    output.textures_delta.clear();
    let got = output.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.pos == Pos2::new(24.0, 24.0) => t.override_text_color,
        _ => None,
    });
    assert_eq!(got, Some(pink));
    plugin_dom::test_overlay(None);
    plugin_dom::test_clear_underlay();
}

/// 1) When a native widget only reads `plugin_dom::fill(key)` (not painting
///    borders) and draws an opaque rect, `underlay` must still paint `key`'s
///    theme border *after* the opaque rect so it isn't covered.
/// 2) `MAIN_CONTENT` / `HEADER_BAR` are no longer blocked by `SHELL`, so their
///    theme borders paint.
/// 3) Sibling overlay `div` (`card-overlay:0`) after `<img>` (`card-cover-img:0`)
///    sharing the same rect paints *after* the image shape.
#[test]
fn underlay_paints_fill_claimed_borders_shell_containers_and_card_overlay_after_image() {
    plugin_dom::test_clear_underlay();
    let magenta = Color32::from_rgb(255, 0, 200);
    let overlay_fill = Color32::from_rgba_unmultiplied(12, 200, 90, 255);
    let native_btn = Color32::from_rgb(30, 30, 34);
    let img_fill = Color32::from_rgb(80, 90, 100);

    let mut o = DomOverlay {
        version: 102,
        ..DomOverlay::default()
    };
    let border_host = |bg: Option<&str>| HostOverride {
        style: Style {
            background_color: bg.map(str::to_string),
            border: Some("2px solid rgb(255, 0, 200)".into()),
            ..Style::default()
        },
        ..HostOverride::default()
    };
    o.hosts
        .insert("fill-only-btn".into(), border_host(Some("rgb(30, 30, 34)")));
    o.hosts.insert(keys::MAIN_CONTENT.into(), border_host(None));
    o.hosts.insert(
        keys::card_overlay(0),
        HostOverride {
            style: Style {
                background_color: Some("rgb(12, 200, 90)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    plugin_dom::test_overlay(Some(o));

    // Native part only read `fill` (did not call `paint_layers` / `box_border`).
    assert_eq!(plugin_dom::fill("fill-only-btn"), Some(native_btn));

    let btn_rect = Rect::from_min_size(Pos2::new(20.0, 20.0), egui::vec2(80.0, 32.0));
    let cover_rect = Rect::from_min_size(Pos2::new(20.0, 80.0), egui::vec2(120.0, 120.0));
    let tree = Arc::new(HostTree {
        nodes: vec![
            node(keys::MAIN_CONTENT, None, "div", [0.0, 0.0, 400.0, 300.0]),
            node(
                "fill-only-btn",
                Some(keys::MAIN_CONTENT),
                "button",
                [20.0, 20.0, 80.0, 32.0],
            ),
            node(
                &keys::card_cover_wrapper(0),
                Some(keys::MAIN_CONTENT),
                "div",
                [20.0, 80.0, 120.0, 120.0],
            ),
            node(
                &keys::card_cover_img(0),
                Some(&keys::card_cover_wrapper(0)),
                "img",
                [20.0, 80.0, 120.0, 120.0],
            ),
            node(
                &keys::card_overlay(0),
                Some(&keys::card_cover_wrapper(0)),
                "div",
                [20.0, 80.0, 120.0, 120.0],
            ),
        ],
        ..HostTree::default()
    });

    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.painter()
            .rect_filled(btn_rect, CornerRadius::ZERO, native_btn);
        // Simulate an image mesh/rect at cover_rect.
        let mut mesh = egui::Mesh::with_texture(egui::TextureId::Managed(1));
        mesh.add_rect_with_uv(
            cover_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            img_fill,
        );
        ui.painter().add(egui::Shape::Mesh(Arc::new(mesh)));
        plugin_dom::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
    });
    output.textures_delta.clear();

    fn flatten<'a>(s: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|x| flatten(x, out)),
            other => out.push(other),
        }
    }
    let mut flat = Vec::new();
    for c in &output.shapes {
        flatten(&c.shape, &mut flat);
    }

    // `fill-only-btn` border stroke must appear AFTER its opaque native rect.
    let btn_fill_pos = flat
        .iter()
        .position(
            |s| matches!(s, egui::Shape::Rect(r) if r.rect == btn_rect && r.fill == native_btn),
        )
        .expect("native btn rect");
    let btn_border_pos = flat
        .iter()
        .rposition(|s| matches!(s, egui::Shape::Rect(r) if r.stroke.color == magenta && r.rect.width() <= 80.5))
        .expect("underlay btn border");
    assert!(
        btn_border_pos > btn_fill_pos,
        "border ({btn_border_pos}) must paint after opaque fill ({btn_fill_pos})"
    );

    // `MAIN_CONTENT` border (400x300) must also paint (not blocked by SHELL).
    assert!(
        flat.iter()
            .any(|s| matches!(s, egui::Shape::Rect(r) if r.stroke.color == magenta && r.rect.width() >= 390.0)),
        "MAIN_CONTENT border should paint"
    );

    // `card-overlay:0` fill must appear AFTER the cover image mesh.
    let img_pos = flat
        .iter()
        .position(|s| matches!(s, egui::Shape::Mesh(_)))
        .expect("cover image mesh");
    let overlay_pos = flat
        .iter()
        .rposition(|s| matches!(s, egui::Shape::Rect(r) if r.fill == overlay_fill))
        .expect("card-overlay fill");
    assert!(
        overlay_pos > img_pos,
        "card-overlay ({overlay_pos}) must paint after cover image ({img_pos})"
    );

    plugin_dom::test_overlay(None);
    plugin_dom::test_clear_underlay();
}

/// Popup context menu nodes scoped via `part_painted` (`CONTEXT_MENU_BOX`)
/// receive ink on the popup `Order::Foreground` layer rather than defaulting to
/// `LayerId::background()`.
#[test]
fn context_menu_subtitle_is_inked_on_its_popup_layer() {
    plugin_dom::test_clear_underlay();
    let pink = Color32::from_rgb(255, 0, 200);
    let mut o = DomOverlay {
        version: 103,
        ..DomOverlay::default()
    };
    o.hosts.insert(
        "contextmenu-header:subtitle".into(),
        HostOverride {
            style: Style {
                color: Some("rgb(255, 0, 200)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    plugin_dom::test_overlay(Some(o));

    let popup = LayerId::new(Order::Foreground, egui::Id::new("ctx-popup-test"));
    let tree = Arc::new(HostTree {
        nodes: vec![
            node(
                keys::CONTEXT_MENU_BOX,
                None,
                "div",
                [100.0, 100.0, 220.0, 120.0],
            ),
            node(
                "contextmenu-header:subtitle",
                Some(keys::CONTEXT_MENU_BOX),
                "div",
                [140.0, 120.0, 160.0, 18.0],
            ),
        ],
        ..HostTree::default()
    });
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let popup_ui = egui::Ui::new(
            ui.ctx().clone(),
            popup.id,
            egui::UiBuilder::new()
                .layer_id(popup)
                .max_rect(ui.max_rect()),
        );
        popup_ui.painter().text(
            Pos2::new(145.0, 122.0),
            egui::Align2::LEFT_TOP,
            "NF",
            egui::FontId::proportional(12.0),
            Color32::WHITE,
        );
        plugin_dom::test_part_painted(&popup_ui, keys::CONTEXT_MENU_BOX);
        plugin_dom::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
    });
    output.textures_delta.clear();
    let got = output.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.pos == Pos2::new(145.0, 122.0) => t.override_text_color,
        _ => None,
    });
    assert_eq!(got, Some(pink));
    plugin_dom::test_overlay(None);
    plugin_dom::test_clear_underlay();
}

/// `plugin_dom::menu_header` claims `CONTEXT_MENU_TITLE` so `underlay` does
/// not overwrite `menu_header`'s contrast-guarded title color (`WHITE` over
/// `#2d2d2d`) with an unreadable inherited dark body color (`#000`).
#[test]
fn menu_header_claims_context_menu_title_against_unreadable_underlay_ink() {
    plugin_dom::test_clear_underlay();
    let mut o = DomOverlay {
        version: 111,
        ..DomOverlay::default()
    };
    o.hosts.insert(
        keys::CONTEXT_MENU_TITLE.into(),
        HostOverride {
            style: Style {
                color: Some("#000000".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    plugin_dom::test_overlay(Some(o));

    let popup = LayerId::new(Order::Foreground, egui::Id::new("ctx-title-claim-test"));
    let tree = Arc::new(HostTree {
        nodes: vec![
            node(
                keys::CONTEXT_MENU_BOX,
                None,
                "div",
                [100.0, 100.0, 220.0, 120.0],
            ),
            node(
                keys::CONTEXT_MENU_TITLE,
                Some(keys::CONTEXT_MENU_BOX),
                "div",
                [140.0, 105.0, 160.0, 20.0],
            ),
        ],
        ..HostTree::default()
    });
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let _ = plugin_dom::test_frame_reset(None);
        let mut popup_ui = egui::Ui::new(
            ui.ctx().clone(),
            popup.id,
            egui::UiBuilder::new()
                .layer_id(popup)
                .max_rect(ui.max_rect()),
        );
        popup_ui.painter().text(
            Pos2::new(145.0, 108.0),
            egui::Align2::LEFT_TOP,
            "The Search",
            egui::FontId::proportional(14.0),
            Color32::WHITE,
        );
        plugin_dom::menu_header(
            &mut popup_ui,
            crate::luna::dom_anchors::MenuHeader::default(),
        );
        plugin_dom::test_underlay_flush(ui.ctx(), Arc::clone(&tree));
    });
    output.textures_delta.clear();
    let got = output.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.pos == Pos2::new(145.0, 108.0) => t.override_text_color,
        _ => None,
    });
    assert_eq!(
        got, None,
        "claimed CONTEXT_MENU_TITLE must not be re-inked to black over #2d2d2d"
    );
    plugin_dom::test_overlay(None);
    plugin_dom::test_clear_underlay();
}

/// Pseudo-element `content` holding an unwrapped CSS image URL (`data:image/...`,
/// `http(s)://...`, `blob:...`, gradient functions) must never be painted as
/// literal text labels.
#[test]
fn host_labels_ignore_data_image_and_gradient_content_urls() {
    let mut o = DomOverlay {
        version: 104,
        ..DomOverlay::default()
    };
    o.hosts.insert(
        "main-header".into(),
        HostOverride {
            before: Some(Style {
                content: Some("data:image/svg+xml,%3Csvg%3E%3C/svg%3E".into()),
                ..Style::default()
            }),
            after: Some(Style {
                content: Some("Tabs".into()),
                ..Style::default()
            }),
            ..HostOverride::default()
        },
    );
    o.hosts.insert(
        "sidebar-nav".into(),
        HostOverride {
            before: Some(Style {
                content: Some("https://example.com/icon.svg".into()),
                ..Style::default()
            }),
            after: Some(Style {
                content: Some("linear-gradient(red, blue)".into()),
                ..Style::default()
            }),
            ..HostOverride::default()
        },
    );

    let main = plugin_dom::test_host_labels_for(&o, "main-header", "header");
    assert_eq!(main, vec!["Tabs".to_string()]);
    let nav = plugin_dom::test_host_labels_for(&o, "sidebar-nav", "nav");
    assert!(nav.is_empty(), "non-text content must not render: {nav:?}");
}

/// When a theme sets `--wave-color-text-main` dark (for a light/pastel page)
/// without overriding `--wave-color-solid-contrast-fill` and leaves TIDAL's
/// dark `#2d2d2d` context menu, `menu_words`/`menu_row_words` keep TIDAL's
/// white contrast fill instead of returning `None` (black text on `#2d2d2d`).
#[test]
fn menu_words_stays_readable_when_body_ink_is_darkened_over_dark_menu() {
    let dark_menu = Color32::from_rgb(0x2d, 0x2d, 0x2d);
    let mut o = DomOverlay {
        version: 105,
        ..DomOverlay::default()
    };
    o.vars
        .insert("--wave-color-text-main".into(), "rgb(0, 0, 0)".into());
    plugin_dom::test_overlay(Some(o));
    assert_eq!(
        plugin_dom::token_contrast_text(dark_menu),
        Some(Color32::WHITE)
    );
    assert_eq!(plugin_dom::menu_words(dark_menu), Some(Color32::WHITE));
    assert_eq!(plugin_dom::menu_row_words(dark_menu), Some(Color32::WHITE));

    // Empty overlay still returns None so default dark palette keeps its text color.
    plugin_dom::test_overlay(Some(DomOverlay {
        version: 106,
        ..DomOverlay::default()
    }));
    assert_eq!(plugin_dom::token_contrast_text(dark_menu), None);
    assert_eq!(plugin_dom::menu_words(dark_menu), None);
    plugin_dom::test_overlay(None);
}

/// `contentText` in `css.js` strips `url(...)` before scanning quoted inner
/// strings so raw CSS image/data URLs never reach `Style.content`, while
/// genuine quoted strings beside `url(...)` still render.
#[test]
fn css_content_text_strips_url_functions_before_scanning_quoted_strings() {
    use std::time::{Duration, Instant};
    let css = r#"/* {"name": "content-url"} */
html { --c-ready: 1; }
header::before { content: url("data:image/svg+xml,%3Csvg%3E%3C/svg%3E"); }
header::after { content: url('https://example.com/icon.png') "Tabs"; }
"#;
    let files: super::Files = Arc::default();
    files
        .lock()
        .unwrap()
        .insert("/content-url.css".into(), css.as_bytes().to_vec());
    let base = super::serve(files);
    let data = super::temp_dir("content-url");
    let luna =
        super::Luna::start(super::config(&data), Arc::new(super::MockHost::default())).unwrap();
    luna.install_theme(&format!("{base}/content-url.css"));
    let tree = HostTree {
        nodes: vec![node(
            "main-header",
            None,
            "header",
            [20.0, 20.0, 400.0, 40.0],
        )],
        ..HostTree::default()
    };
    let end = Instant::now() + Duration::from_secs(20);
    let o = loop {
        luna.sync_dom(tree.clone());
        luna.sync(Duration::from_secs(5));
        let o = luna.dom_overlay();
        if o.css_bytes > 0 && o.vars.contains_key("--c-ready") {
            break o;
        }
        assert!(Instant::now() < end, "content-url theme never took");
        std::thread::sleep(Duration::from_millis(30));
    };
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&data);

    let hdr = &o.hosts["main-header"];
    assert_eq!(
        hdr.before.as_ref().and_then(|s| s.content.as_deref()),
        None,
        "url(\"...\") must not leak into Style.content"
    );
    assert_eq!(
        hdr.after.as_ref().and_then(|s| s.content.as_deref()),
        Some("Tabs")
    );
}

/// When a dark theme darkens body ink (`--wave-color-text-main: black` and
/// `--wave-color-solid-contrast-fill: #000` or `palette.secondary` dark)
/// without styling context menus (`own_menu: false`), `menu_header` title
/// and subtitle stay readable over `palette.menu_bg()` (`#2d2d2d`).
#[test]
fn menu_header_title_and_subtitle_stay_readable_on_dark_unstyled_menu() {
    let mut palette = crate::theme::Palette::dark();
    palette.themed = true;
    palette.own_menu = false;
    palette.text = Color32::BLACK;
    palette.secondary = Color32::from_rgba_unmultiplied(0, 0, 0, 187);

    let mut o = DomOverlay {
        version: 107,
        ..DomOverlay::default()
    };
    o.vars
        .insert("--wave-color-text-main".into(), "#000".into());
    o.vars
        .insert("--wave-color-solid-contrast-fill".into(), "#000".into());
    plugin_dom::test_overlay(Some(o));

    assert_eq!(
        plugin_dom::token_contrast_text(palette.menu_bg()),
        Some(Color32::WHITE)
    );
    assert!(
        plugin_dom::readable_text(
            palette.menu_secondary(),
            Color32::TRANSPARENT,
            palette.menu_bg()
        )
        .is_some(),
        "menu_secondary must remain readable over dark unstyled menu_bg"
    );
    plugin_dom::test_overlay(None);
}

/// On a light-page theme whose context menu remains TIDAL's unstyled `#2d2d2d`
/// (`own_menu == false`), inherited dark `THEME_MENU_TITLE` / `THEME_MENU_TEXT`
/// must not make `menu_words` / `menu_row_words` unreadable, and `menu_secondary`
/// / `menu_chevron` must stay readable over `menu_bg()`.
#[test]
fn light_page_with_unstyled_dark_menu_keeps_header_submenu_and_chevron_readable() {
    let mut palette = crate::theme::Palette::light();
    palette.themed = true;
    palette.own_menu = false;
    palette.overlay = crate::theme::Palette::TIDAL_MENU;
    palette.text = Color32::BLACK;
    palette.secondary = Color32::from_rgba_unmultiplied(0, 0, 0, 187);

    let mut o = DomOverlay {
        version: 108,
        ..DomOverlay::default()
    };
    o.vars
        .insert("--wave-color-text-main".into(), "#000".into());
    for key in [
        crate::luna::dom_anchors::keys::THEME_MENU_TITLE,
        crate::luna::dom_anchors::keys::THEME_MENU_TEXT,
    ] {
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    color: Some("#000".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
    }
    plugin_dom::test_overlay(Some(o));

    let bg = palette.menu_bg();
    assert_eq!(bg, crate::theme::Palette::TIDAL_MENU);
    assert_eq!(plugin_dom::menu_words(bg), Some(Color32::WHITE));
    assert_eq!(plugin_dom::menu_row_words(bg), Some(Color32::WHITE));
    assert!(
        plugin_dom::readable_text(palette.menu_secondary(), Color32::TRANSPARENT, bg).is_some(),
        "menu_secondary must stay readable on unstyled dark menu"
    );
    assert!(
        plugin_dom::readable_text(palette.menu_chevron(), Color32::TRANSPARENT, bg).is_some(),
        "menu_chevron must stay readable on unstyled dark menu"
    );
    plugin_dom::test_overlay(None);
}

/// `search_field` placeholder text must use the pill's themed `secondary`
/// color rather than leaking the page's global `override_text_color` (`BLACK`
/// on light-page themes with dark search pills).
#[test]
fn search_field_hint_text_uses_pill_ink_instead_of_global_override() {
    let mut palette = crate::theme::Palette::light();
    palette.themed = true;
    palette.text = Color32::BLACK;
    palette.secondary = Color32::from_rgb(40, 40, 40);

    let mut o = DomOverlay {
        version: 109,
        ..DomOverlay::default()
    };
    o.hosts.insert(
        crate::luna::dom_anchors::keys::SEARCH_FIELD.into(),
        HostOverride {
            style: Style {
                background_color: Some("#4b4546".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    o.hosts.insert(
        crate::luna::dom_anchors::keys::SEARCH_INPUT.into(),
        HostOverride {
            style: Style {
                color: Some("#ffffff".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    plugin_dom::test_overlay(Some(o));

    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    crate::theme::apply(&ctx, &palette);
    let mut query = String::new();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        crate::ui::widgets::search_field(
            ui,
            &palette,
            crate::i18n::Locale::English,
            egui::Id::new("test-search-hint-contrast"),
            &mut query,
            "Search settings",
            240.0,
        );
    });
    out.textures_delta.clear();
    plugin_dom::test_overlay(None);

    let hint_color = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Search settings" => {
                Some(t.galley.job.sections[0].format.color)
            }
            _ => None,
        })
        .expect("Search settings placeholder text must be drawn");
    assert_eq!(hint_color, Color32::WHITE);
}

/// When a theme paints the settings dropdown (`select._select_ef84104`) in
/// `underlay`, `tidal_combo_style` leaves `weak_bg_fill` transparent so the
/// themed background shows behind the dropdown text and chevron.
#[test]
fn tidal_combo_style_leaves_fill_transparent_when_settings_select_painted_by_underlay() {
    let mut palette = crate::theme::Palette::dark();
    palette.themed = true;
    palette.text = Color32::WHITE;

    let mut o = DomOverlay {
        version: 110,
        ..DomOverlay::default()
    };
    o.hosts.insert(
        "settings:row:0:0:control:0:select".into(),
        HostOverride {
            style: Style {
                background_color: Some("rgb(200, 200, 200)".into()),
                color: Some("rgb(0, 0, 0)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    plugin_dom::test_overlay(Some(o));

    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut fill = Color32::BLACK;
    let mut fg = Color32::WHITE;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let _ = plugin_dom::test_frame_reset(None);
        plugin_dom::note(|f| {
            let mut page = crate::luna::dom_anchors::Page::default();
            let mut s = crate::luna::dom_anchors::SettingsPage::default();
            s.section("Appearance".into(), None);
            s.row(None);
            page.settings = Some(s);
            f.page = Some(page);
        });
        crate::ui::widgets::tidal_combo_style(ui, &palette);
        fill = ui.style().visuals.widgets.inactive.weak_bg_fill;
        fg = ui.style().visuals.widgets.inactive.fg_stroke.color;
    });
    out.textures_delta.clear();
    plugin_dom::test_overlay(None);

    assert_eq!(fill, Color32::TRANSPARENT);
    assert!(
        plugin_dom::readable_text(fg, Color32::TRANSPARENT, Color32::from_rgb(200, 200, 200))
            .is_some(),
        "combo foreground {fg:?} must be readable over themed select fill"
    );
}
