//! Round 66: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only) or with no theme.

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

/// TIDAL 2.47.0's track list heading is `._tableHeader_ebaf366 { height:
/// 36px }` under `*, ::before, ::after { box-sizing: border-box }`: a
/// theme's border on it (`[data-test=media-table] > div > div > div`
/// reaches the heading and each row) lies inside the 36, so the rows under
/// it stay where TIDAL has them. Tidalfast made the heading 38 high, every
/// row line 2 points low. A theme's `box-sizing: content-box` adds it.
#[test]
fn a_border_on_the_track_list_heading_lies_inside_its_36_points() {
    use crate::ui::plugin_dom as pd;
    let frame = dom_anchors::sample_frame();
    let list = frame.lists[0].id.clone();
    assert!(list.starts_with("album:"), "{list}");
    let header = format!("{}:header", dom_anchors::keys::list(&list));
    for (name, sizing, height) in [
        ("lined-heading.css", "", 36.0),
        ("content-heading.css", "box-sizing: content-box;", 38.0),
    ] {
        let css = format!(
            "/* {{\"name\": \"{name}\"}} */\n\
             [data-test=\"media-table\"] > div > div > div {{ border: 1px solid rgb(7, 8, 9); {sizing} }}\n"
        );
        let o = overlay_when(name, &css, &frame, |o| {
            o.hosts
                .get(&header)
                .is_some_and(|h| h.style.border.is_some())
        });
        pd::test_overlay(Some((*o).clone()));
        assert!(crate::ui::widgets::table_header_border(Some(&list)).is_some());
        assert_eq!(
            crate::ui::widgets::table_header_height(Some(&list)),
            height,
            "{name}"
        );
        pd::test_overlay(None);
    }
    assert_eq!(crate::ui::widgets::table_header_height(Some(&list)), 36.0);
}
