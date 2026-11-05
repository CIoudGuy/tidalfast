//! Round 65: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only) or with no theme.

use super::dom_anchors::keys;

/// TIDAL 2.47.0's hovered Play pill with no theme: its dark-mode
/// `--market-button-normal-variant-primary-rank-hover-state-background-
/// color`, white at 35 %, the words still #101010. Tidalfast drew a
/// near-white grey (0xd9) there.
#[test]
fn a_hovered_play_pill_is_tidals_white_at_35_percent_without_a_theme() {
    let palette = crate::theme::Palette::dark();
    assert!(!palette.themed);
    let (fill, ink) = crate::ui::collection::native_pill(&palette, true, 1.0);
    assert_eq!(fill, egui::Color32::from_white_alpha(89));
    assert_eq!(ink, egui::Color32::from_rgb(0x10, 0x10, 0x10));
    let (idle, _) = crate::ui::collection::native_pill(&palette, true, 0.0);
    assert_eq!(idle, egui::Color32::WHITE);
}

/// `css` installed as a theme over the sample frame with its list made a
/// playlist's (`playlist:9`): the overlay once `ready` holds.
fn playlist_overlay(
    name: &str,
    css: &str,
    ready: &dyn Fn(&super::dom::DomOverlay) -> bool,
) -> super::dom::DomOverlay {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::*;
    let mut frame = super::dom_anchors::sample_frame();
    frame.lists[0].id = "playlist:9".into();
    let tree = super::dom_anchors::build(&frame);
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
        if (o.css_bytes > 0 && ready(&o)) || Instant::now() > end {
            break o;
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    luna.shutdown();
    (*o).clone()
}

/// TIDAL 2.47.0's playlist (captured): `div._tableContainer_[data-test=
/// media-table] > div[role=table][aria-label=Tracklist] > div[style]` (its
/// virtual list) `> div[style]` (each row's box: the first holds
/// `div._tableHeader_[role=row]` and the first `div[draggable] >
/// div._tableRow_`, the others one row each). Tidalfast labelled the media
/// table itself and kept the heading outside the rows' boxes, so a theme's
/// rule through TIDAL's boxes reached neither the heading nor the rows.
#[test]
fn a_playlists_heading_and_rows_sit_in_tidals_virtual_list_boxes() {
    let css = r#"/* {"name": "Playlist boxes"} */
[data-test="media-table"] > [role="table"][aria-label="Tracklist"] > div > div:first-child > [role="row"] { color: rgb(1, 2, 3); }
[data-test="media-table"] > [role="table"] > div > div:nth-child(2) > [draggable="true"] > div { color: rgb(4, 5, 6); }
"#;
    let header = format!("{}:header", keys::list("playlist:9"));
    let second = keys::row("playlist:9", 1);
    let color = |o: &super::dom::DomOverlay, key: &str| {
        o.hosts.get(key).and_then(|h| h.style.color.clone())
    };
    let o = playlist_overlay("playlist-boxes.css", css, &|o| {
        color(o, &header).is_some() && color(o, &second).is_some()
    });
    assert_eq!(color(&o, &header).as_deref(), Some("rgb(1, 2, 3)"));
    assert_eq!(color(&o, &second).as_deref(), Some("rgb(4, 5, 6)"));
}

/// Abyss Neptune macOS's `[data-test="media-table"] > div > div { border:
/// 1px solid; border-radius: 8px }` is one box round a playlist's heading
/// and rows in TIDAL 2.47.0 (its virtual list's box); Tidalfast boxed each
/// row instead.
#[test]
fn a_border_on_a_playlists_virtual_list_box_goes_round_the_whole_list() {
    use crate::ui::plugin_dom as pd;
    let css = r#"/* {"name": "Playlist box"} */
[data-test="media-table"] > div > div { border: 1px solid rgb(7, 8, 9) !important; border-radius: 8px; }
"#;
    let sizer = format!("{}:sizer", keys::list("playlist:9"));
    let o = playlist_overlay("playlist-box.css", css, &|o| {
        o.hosts
            .get(&sizer)
            .is_some_and(|h| h.style.border.is_some())
    });
    pd::test_overlay(Some(o));
    let whole = pd::box_border(&sizer);
    let row = pd::box_border(&keys::row_cell("playlist:9", 1, "slot"));
    pd::test_overlay(None);
    assert_eq!(
        whole,
        Some(([1.0; 4], egui::Color32::from_rgb(7, 8, 9), 8.0))
    );
    assert_eq!(row, None);
}

/// TIDAL 2.47.0's quality badge takes a theme's `height` (the cotton candy
/// family's `._badge_7b2911e { height: 33px }`: TIDAL's badge is 111 x 33
/// at the bar's right end, centred where the 40-point one was). Tidalfast
/// kept the badge 40 high, so it reached 3 points lower than TIDAL's.
#[test]
fn a_themes_height_for_the_quality_badge_sizes_it() {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::ui::plugin_dom as pd;
    use crate::ui::quality_pill::{self, Parts, PillTone};
    let css = r#"/* {"name": "Short badge"} */
._badge_7b2911e { height: 33px; width: 111px; min-width: 111px; color: rgb(1, 2, 3); }
"#;
    let mut frame = super::dom_anchors::sample_frame();
    frame.player.as_mut().expect("the bar").quality = Some("LOSSLESS".into());
    let tree = super::dom_anchors::build(&frame);
    let files: Files = Arc::default();
    files
        .lock()
        .unwrap()
        .insert("/short-badge.css".into(), css.as_bytes().to_vec());
    let base = serve(files);
    let data = temp_dir("short-badge.css");
    let luna = Luna::start(config(&data), Arc::new(MockHost::default())).unwrap();
    luna.install_theme(&format!("{base}/short-badge.css"));
    let end = Instant::now() + Duration::from_secs(20);
    let o = loop {
        luna.sync_dom(tree.clone());
        luna.sync(Duration::from_secs(5));
        let o = luna.dom_overlay();
        let styled = o
            .hosts
            .get(keys::QUALITY_BADGE)
            .is_some_and(|h| h.style.height.is_some());
        if o.css_bytes > 0 && styled {
            break o;
        }
        assert!(Instant::now() < end, "the badge was never styled");
        std::thread::sleep(Duration::from_millis(30));
    };
    luna.shutdown();
    let size = |overlay: Option<super::dom::DomOverlay>| {
        pd::test_overlay(overlay);
        let ctx = egui::Context::default();
        let mut size = egui::Vec2::ZERO;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let parts = Parts::of_plugins();
            let pill = quality_pill::show(
                ui,
                "16-bit 44.1kHz",
                "16-bit 44.1kHz",
                "",
                PillTone::Lossless,
                None,
                None,
                parts,
            );
            size = pill.rect.size();
        });
        out.textures_delta.clear();
        pd::test_overlay(None);
        size
    };
    assert_eq!(size(Some((*o).clone())), egui::vec2(111.0, 33.0));
    assert_eq!(size(None).y, 40.0);
}
