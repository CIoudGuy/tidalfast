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

/// TIDAL's `#main` clips at its padding box, and the header art box
/// (`._dataContainer_::before`, `position: absolute; left: 0` of `main`)
/// lies over its left padding too: a theme that pulls `main` under the
/// sidebar and pads its content clear of it (Lunallena's visible sidebar
/// build, `left: calc(var(--sidebarWidth) * -1); padding-left: 50px`) shows
/// the cover from the window's left edge, under the floating sidebar.
/// Tidalfast cut the box at the content's left, 50 points in.
#[test]
fn a_pages_left_padding_shows_its_header_art() {
    use super::theme_round41_tests as r41;
    let css = r#"/* {"name": "Padded main"} */
#main { min-width: 100vw; left: calc(var(--sidebarWidth) * -1); padding-left: 50px; --playQueueWidth: 0px; }
[class*="playQueueWrapper"] { margin-left: calc(var(--playQueueWidth) * -1 - 480px); }
[class^="_dataContainer_"]::before { height: 100%; }
"#;
    let (ctx, mut app) = r41::demo_app("album:alb0", Some("queue"));
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    let mut o = r41::styled("padded-main.css", css, &plain, dom_anchors::keys::MAIN);
    o.version = 2;
    crate::ui::hold_cover_backdrop_for_test(&mut app, &ctx);
    let s = super::theme_round56_tests::shapes(&ctx, &mut app, Some(o));
    app.backend.shutdown();
    fn meshes<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Mesh>) {
        match shape {
            egui::Shape::Mesh(m) => out.push(m),
            egui::Shape::Vec(v) => v.iter().for_each(|s| meshes(s, out)),
            _ => {}
        }
    }
    let art = s
        .iter()
        .flat_map(|c| {
            let mut all = Vec::new();
            meshes(&c.shape, &mut all);
            all.into_iter()
                .filter(|m| m.texture_id != egui::TextureId::default() && !m.vertices.is_empty())
                .map(|m| {
                    let r = egui::Rect::from_points(
                        &m.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(),
                    );
                    (r, c.clip_rect)
                })
                .filter(|(r, _)| r.width() >= 1000.0 && r.height() >= 300.0)
                .collect::<Vec<_>>()
        })
        .max_by(|a, b| a.0.width().total_cmp(&b.0.width()));
    let (rect, clip) = art.expect("the header art");
    assert_eq!(rect.left().round(), 0.0, "{rect:?}");
    assert_eq!(
        clip.left().round(),
        0.0,
        "shown from the window's edge: {clip:?}"
    );
}
