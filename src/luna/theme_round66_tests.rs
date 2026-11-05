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

/// TIDAL 2.47.0's play queue panel with no theme: `#playQueueSidebar`,
/// 334 by 985 `border-box` with its 1-point border inside (captured: its
/// right line on x 2128, its foot on y 1074 in a 2137 by 1183 window).
/// Tidalfast's frame laid its stroke outside the panel's box, a point
/// past it each way, so the panel ended 2 points right and low.
#[test]
fn the_queue_panels_border_lies_inside_its_box() {
    use super::theme_round41_tests as r41;
    let (ctx, mut app) = r41::demo_app("album:alb0", Some("queue"));
    let s = super::theme_round56_tests::shapes(&ctx, &mut app, None);
    let panel = crate::ui::queue::floating_rect(&ctx, ctx.content_rect());
    app.backend.shutdown();
    fn rects(shape: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => out.push(r.clone()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for c in &s {
        rects(&c.shape, &mut all);
    }
    let framed: Vec<_> = all
        .iter()
        .filter(|r| r.stroke.width > 0.0 && r.corner_radius == egui::CornerRadius::same(12))
        .filter(|r| r.rect.width() > 300.0 && r.rect.height() > 600.0)
        .collect();
    assert!(!framed.is_empty(), "the panel's frame");
    for r in framed {
        // The stroke's outer edge, wherever the painter lays it.
        let outer = match r.stroke_kind {
            egui::StrokeKind::Inside => r.rect,
            egui::StrokeKind::Middle => r.rect.expand(r.stroke.width / 2.0),
            egui::StrokeKind::Outside => r.rect.expand(r.stroke.width),
        };
        assert_eq!(outer, panel, "{r:?}");
    }
}

/// TIDAL 2.47.0's playlist filter field is `._container_080b5dc { border:
/// 1px solid var(--wave-color-opacity-contrast-fill-ultra-thin) }`: a light
/// theme that sets the token (Tidal Light's black at 9 %) outlines the field
/// in it. Tidalfast drew TIDAL's dark-root white at 10 %, unseen on white.
/// Without a theme the outline stays that white.
#[test]
fn a_themes_contrast_token_outlines_the_filter_field() {
    use crate::theme::Palette;
    use crate::ui::plugin_dom as pd;
    let css = r#"/* {"name": "Light lines"} */
:root { --wave-color-opacity-contrast-fill-ultra-thin: #00000017; --wave-color-solid-base-fill: rgb(255, 255, 255); }
#main { background-color: rgb(255, 255, 255); }
"#;
    let o = super::theme_round38_tests::overlay(
        "light-lines.css",
        css,
        &dom_anchors::sample_frame(),
        dom_anchors::keys::MAIN,
    );
    let p = pd::themed(&Palette::light(), &o);
    assert!(p.themed);
    pd::test_overlay(Some((*o).clone()));
    assert_eq!(
        crate::ui::collection::filter_outline(&p, false),
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 0x17)
    );
    pd::test_overlay(None);
    assert_eq!(
        crate::ui::collection::filter_outline(&Palette::dark(), false),
        egui::Color32::from_white_alpha(26)
    );
}

/// CSS paints a box's inset `box-shadow` over its own background and
/// under its children: Sugarcoat's sidebar wrapper glows white inside
/// (`inset 0 0 6em`), but its opaque pink `aside#sidebar` fills the wrapper
/// and hides the glow (TIDAL: one flat pink). Tidalfast laid the glow over
/// the sidebar's fill, the stacked pink. A see-through `aside` lets part
/// of it through.
#[test]
fn an_opaque_child_hides_the_sidebars_inset_glow() {
    use crate::ui::plugin_dom as pd;
    let glow_shapes = |name: &str, aside: &str| {
        let css = format!(
            "/* {{\"name\": \"{name}\"}} */\n\
             ._sidebarWrapper_2f256ce {{ background-color: rgba(255, 255, 255, 0.2); box-shadow: inset 0 0 40px rgb(250, 250, 250); }}\n\
             ._sidebar_4927556 {{ background-color: {aside}; }}\n"
        );
        let o = overlay_when(name, &css, &dom_anchors::sample_frame(), |o| {
            o.hosts
                .get(dom_anchors::keys::SIDEBAR_NAV)
                .is_some_and(|h| h.style.background_color.is_some())
                && o.hosts
                    .get(dom_anchors::keys::SIDEBAR)
                    .is_some_and(|h| h.style.box_shadow.is_some())
        });
        pd::test_overlay(Some((*o).clone()));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            pd::paint_glow(
                ui,
                dom_anchors::keys::SIDEBAR,
                egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(240.0, 800.0)),
                egui::CornerRadius::ZERO,
            );
        });
        out.textures_delta.clear();
        pd::test_overlay(None);
        out.shapes.len()
    };
    assert_eq!(glow_shapes("opaque-aside.css", "rgb(255, 96, 157)"), 0);
    assert!(glow_shapes("clear-aside.css", "rgba(255, 96, 157, 0.5)") > 0);
}

/// TIDAL 2.47.0 colours the Collection row's arrow by a rule three classes
/// deep (`._arrowRight_f57b400:is(._navigationItem_4e9deae ._icon_b8b52c1)
/// { color: var(--market-core-text-30-color) }`), which a theme's
/// catch-all (Meteor Night's `* { color: white }`) does not beat: the arrow
/// stays white at 30 %. Tidalfast drew it in the catch-all's white. The
/// row's own words still take it.
#[test]
fn a_catch_all_colour_leaves_the_collection_rows_arrow_alone() {
    let css = r#"/* {"name": "Catch-all arrow"} */
* { color: rgb(200, 100, 0); }
._arrowRight_f57b400 { opacity: 0.9; }
"#;
    let mut frame = dom_anchors::sample_frame();
    frame.sidebar.items.push(dom_anchors::SidebarItem {
        test: "sidebar-collection-menu".into(),
        label: "Collection".into(),
        href: Some("/my-collection".into()),
        selected: false,
        rect: Some([16.0, 248.0, 208.0, 40.0]),
    });
    let arrow = dom_anchors::keys::sidebar_item_arrow("sidebar-collection-menu");
    // The arrow's own `opacity` says the theme reached it.
    let o = overlay_when("catch-all-arrow.css", css, &frame, |o| {
        o.hosts
            .get(&arrow)
            .is_some_and(|h| h.style.opacity.is_some())
    });
    let color = o.hosts.get(&arrow).and_then(|h| h.style.color.clone());
    assert_ne!(color.as_deref(), Some("rgb(200, 100, 0)"), "{color:?}");
}
