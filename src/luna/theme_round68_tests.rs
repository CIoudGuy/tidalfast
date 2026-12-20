//! Round 68: generic parity fixes verified live against TIDAL 2.47.0 captures
//! (letter-spacing on h1/h2/queue/artist headings, full-height play queue
//! positioning, negative-shift topbar clipping, artist profile backdrop fade,
//! Market primary text colour on token-only dark themes, and themed View all
//! boxes), tested with made-up themes using TIDAL's own classes and anchors.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::Color32;

use super::dom::DomOverlay;
use super::dom_anchors::{self, keys};
use super::theme_round41_tests as r41;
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
    o
}

#[test]
fn h1_and_h2_letter_spacing_reach_titles_subheadlines_and_queue() {
    use crate::ui::plugin_dom as pd;
    let css = "/* {\"name\": \"Wide Headings\"} */\n\
        h1 { letter-spacing: 5px !important; }\n\
        h2 { letter-spacing: 7px !important; }\n";
    let (ctx, mut app) = r41::demo_app("album:alb0", Some("queue"));
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    app.backend.shutdown();

    let o = overlay_when("wide-headings.css", css, &plain, |o| {
        o.hosts
            .get(keys::THEME_H2)
            .is_some_and(|h| h.style.letter_spacing.is_some())
            && o.hosts
                .get(keys::QUEUE_TITLE)
                .is_some_and(|h| h.style.letter_spacing.is_some())
    });

    pd::test_overlay(None);
    let mut base_widths = [0.0_f32; 4];
    let font = crate::theme::bold(19.0);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        base_widths[0] = pd::headline_galley(ui, "Tracks".into(), font.clone(), Color32::WHITE)
            .size()
            .x;
        base_widths[1] =
            pd::subheadline_galley(ui, "Top Tracks".into(), font.clone(), Color32::WHITE)
                .size()
                .x;
        base_widths[2] = pd::title_galley(
            ui,
            pd::Title::Header,
            "The Search".into(),
            font.clone(),
            Color32::WHITE,
        )
        .size()
        .x;
        base_widths[3] =
            pd::queue_title_galley(ui, "Play queue".into(), font.clone(), Color32::WHITE)
                .size()
                .x;
    });
    out.textures_delta.clear();

    pd::test_overlay(Some((*o).clone()));
    assert_eq!(pd::headline_spacing(), Some(5.0));
    assert_eq!(pd::subheadline_spacing(), Some(7.0));
    assert_eq!(pd::queue_title_spacing(), Some(7.0));

    let mut spaced_widths = [0.0_f32; 4];
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        spaced_widths[0] = pd::headline_galley(ui, "Tracks".into(), font.clone(), Color32::WHITE)
            .size()
            .x;
        spaced_widths[1] =
            pd::subheadline_galley(ui, "Top Tracks".into(), font.clone(), Color32::WHITE)
                .size()
                .x;
        spaced_widths[2] = pd::title_galley(
            ui,
            pd::Title::Header,
            "The Search".into(),
            font.clone(),
            Color32::WHITE,
        )
        .size()
        .x;
        spaced_widths[3] =
            pd::queue_title_galley(ui, "Play queue".into(), font.clone(), Color32::WHITE)
                .size()
                .x;
    });
    out.textures_delta.clear();
    pd::test_overlay(None);

    assert!(
        spaced_widths[0] > base_widths[0] + 20.0,
        "h1 letter-spacing must widen headline: {} vs {}",
        spaced_widths[0],
        base_widths[0]
    );
    for (idx, label) in [(1, "subheadline"), (2, "header title"), (3, "queue title")] {
        assert!(
            spaced_widths[idx] > base_widths[idx] + 50.0,
            "h2 letter-spacing must widen {label}: {} vs {}",
            spaced_widths[idx],
            base_widths[idx]
        );
    }
}

#[test]
fn negative_header_shift_stays_unclipped_above_central_panel() {
    use crate::ui::plugin_dom as pd;
    let css = "/* {\"name\": \"Zero Header Bar\"} */\n\
        div._container_cb5cbe4 { height: 0px !important; }\n\
        [data-type=\"search-field\"] { background-color: rgb(250, 20, 120) !important; }\n";
    let (ctx, mut app) = r41::demo_app("home", None);
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    let mut o = r41::styled("zero-header.css", css, &plain, keys::HEADER_BAR);
    o.version = 2;

    pd::test_overlay(None);
    pd::test_overlay(Some(o));
    let mut pill_shape: Option<(egui::Rect, egui::Rect)> = None;
    let mut top_color = Color32::BLACK;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0));
    for _ in 0..4 {
        let mut raw = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        // Keep `titlebar_inset` at 0 on macOS so the simulated 28px titlebar
        // panel alone supplies the top offset, matching Windows and Linux.
        raw.viewports.entry(raw.viewport_id).or_default().fullscreen = Some(true);
        let mut out = ctx.run_ui(raw, |ui| {
            // Reserve a 28px top strip so CentralPanel starts at y=28, matching Windows.
            egui::Panel::top("sim-titlebar")
                .exact_size(28.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(Color32::from_gray(12)))
                .show(ui, |_| {});
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK))
                .show(ui, |ui| {
                    app.refresh_frame_now();
                    pd::test_viewport([1280.0, 900.0]);
                    pd::test_page_frame_for(&app.page().clone());
                    crate::ui::topbar::show(&mut app, ui);
                    pd::end_frame(ui.ctx());
                    app.clear_frame_now();
                });
        });
        pill_shape = out.shapes.iter().find_map(|cs| match &cs.shape {
            egui::Shape::Rect(r) if r.fill == Color32::from_rgb(250, 20, 120) => {
                Some((cs.clip_rect, r.rect))
            }
            _ => None,
        });
        if let Some((_, rect)) = pill_shape {
            top_color = pd::test_colour_at(
                &out.shapes,
                egui::pos2(rect.center().x, rect.top() + 2.0),
                Color32::BLACK,
            );
        }
        out.textures_delta.clear();
    }
    app.backend.shutdown();
    pd::test_overlay(None);

    let (clip, rect) = pill_shape.expect("pink lifted search pill shape");
    assert!(
        rect.top() < 28.0 && clip.top() <= rect.top(),
        "negative header shift must lift search pill above y=28 without clipping: rect={rect:?} clip={clip:?}"
    );
    assert_eq!(
        top_color,
        Color32::from_rgb(250, 20, 120),
        "top of lifted search pill above CentralPanel must not be clipped: rect={rect:?} clip={clip:?}"
    );
}

#[test]
fn artist_profile_background_after_replaces_black_wash_and_filters_backdrop() {
    use crate::ui::plugin_dom as pd;
    let css = "/* {\"name\": \"Pastel Artist\"} */\n\
        #wimp { background: rgb(255, 220, 235) !important; }\n\
        #main { background: transparent !important; }\n\
        ._profileBackground_87495fe::after { \
            filter: brightness(.8) !important; \
            background: linear-gradient(180deg, transparent 20%, rgb(240, 160, 210) 100%) !important; \
        }\n\
        ._profileBackdrop_1f536e8 { filter: opacity(.3) !important; }\n";
    let (ctx, mut app) = r41::demo_app("artist:art0", None);
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    assert!(
        plain.nodes.iter().any(|n| n.key == keys::ARTIST_BACKDROP
            && n.parent.as_deref() == Some(keys::ARTIST_BACKGROUND)),
        "artist page DOM must expose _profileBackdrop_ under _profileBackground_"
    );

    let o = overlay_when("pastel-artist.css", css, &plain, |o| {
        o.hosts
            .get(keys::ARTIST_BACKGROUND)
            .is_some_and(|h| h.after.is_some())
            && o.hosts
                .get(keys::ARTIST_BACKDROP)
                .is_some_and(|h| h.style.filter.is_some())
    });
    let mut ov = (*o).clone();
    ov.version = 2;
    let _themed = r41::drawn(&ctx, &mut app, ov.clone());
    pd::test_overlay(Some(ov.clone()));
    assert!(pd::has_paint_layers(keys::ARTIST_BACKGROUND));
    let (_, alpha) = pd::host_filter(keys::ARTIST_BACKDROP).expect("backdrop filter");
    assert!(
        (alpha - 0.3).abs() < 0.01,
        "expected 0.3 opacity, got {alpha}"
    );
    pd::test_overlay(None);

    // Sample near the bottom-left of the 480px artist header (inside the main column).
    let at = [320.0, 440.0];
    let c = r41::painted_at(&ctx, &mut app, ov, &[at])[0];
    app.backend.shutdown();
    pd::test_overlay(None);

    assert!(
        c.r() > 140 && c.b() > 120,
        "artist header foot must fade into themed pastel instead of solid black: got {c:?}"
    );
}

#[test]
fn market_text_stays_white_on_token_dark_themes_and_honors_override() {
    use crate::theme::Palette;
    use crate::ui::plugin_dom as pd;

    let css = "/* {\"name\": \"Token Neon\"} */\n\
        :root {\n\
            --wave-color-solid-base-fill: #12141f;\n\
            --wave-color-solid-contrast-fill: #e100ff;\n\
        }\n\
        html, body { color: var(--wave-color-solid-contrast-fill); }\n";
    let tree = dom_anchors::sample_tree();
    let o = overlay_when("token-neon.css", css, &tree, |o| {
        o.vars.contains_key("--wave-color-solid-contrast-fill")
    });
    let palette = pd::themed(&Palette::dark(), &o);
    assert!(
        palette.tidal_dark(),
        "token-only dark theme keeps TIDAL dark surfaces"
    );
    assert_eq!(palette.text, Color32::from_rgb(0xe1, 0x00, 0xff));

    pd::test_overlay(Some((*o).clone()));
    assert_eq!(
        pd::market_text(&palette),
        Color32::WHITE,
        "Market headings and transport icons stay white when --market-core-text-10-color is unset"
    );

    let mut overridden = (*o).clone();
    overridden.version += 1;
    overridden.vars.insert(
        "--market-core-text-10-color".into(),
        "rgb(10, 210, 240)".into(),
    );
    pd::test_overlay(Some(overridden));
    assert_eq!(
        pd::market_text(&palette),
        Color32::from_rgb(10, 210, 240),
        "explicit --market-core-text-10-color token must be honoured on TIDAL dark surfaces"
    );

    // A painted dark theme (!tidal_dark) whose base stylesheet sets a dark
    // :root --market-core-text-10-color must keep its readable palette.text.
    let mut painted_dark = Palette::dark();
    painted_dark.themed = true;
    painted_dark.own_surfaces = false;
    assert!(!painted_dark.tidal_dark());
    let mut dark_root = (*o).clone();
    dark_root.version += 2;
    dark_root
        .vars
        .insert("--market-core-text-10-color".into(), "black".into());
    pd::test_overlay(Some(dark_root));
    assert_eq!(
        pd::market_text(&painted_dark),
        painted_dark.text,
        "painted dark theme must not turn headings black from a dark root token"
    );
    assert_eq!(
        pd::market_text(&palette),
        Color32::WHITE,
        "unreadable black root token on TIDAL dark surface falls back to white"
    );
    pd::test_overlay(None);
}

#[test]
fn view_all_paints_themed_pill_box_and_padding() {
    use crate::theme::Palette;
    use crate::ui::plugin_dom as pd;
    let css = "/* {\"name\": \"Pill ViewAll\"} */\n\
        [data-test=\"view-all-link\"] {\n\
            background-color: rgb(255, 110, 170) !important;\n\
            padding: 6px 12px !important;\n\
            border-radius: 9999px !important;\n\
            color: rgb(20, 20, 25) !important;\n\
        }\n";
    let (ctx, mut app) = r41::demo_app("artist:art0", None);
    let tree = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    app.backend.shutdown();
    let key = keys::PAGE_SECTION_ALL.to_string();
    assert!(
        tree.nodes.iter().any(|n| n.key == key),
        "demo artist page must have Top Tracks View all anchor"
    );
    let o = overlay_when("pill-view-all.css", css, &tree, |o| {
        o.hosts
            .get(&key)
            .is_some_and(|h| h.style.background_color.is_some())
    });

    // Map the styled host onto module header 0's View all key so section_header_link reads it.
    let mut ov = (*o).clone();
    if let Some(h) = ov.hosts.get(&key).cloned() {
        ov.hosts.insert(keys::module_header_part(0, "view-all"), h);
    }
    pd::test_overlay(Some(ov));
    let palette = Palette::dark();
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 200.0),
            )),
            ..Default::default()
        },
        |ui| {
            pd::test_viewport([800.0, 200.0]);
            pd::test_page_frame_for(&crate::model::Page::Home);
            crate::ui::widgets::section_header_link(
                ui,
                &palette,
                "Recently played",
                Some("View all"),
            );
        },
    );
    out.textures_delta.clear();
    // Sample inside the right-hand padding of the View all pill.
    let pill_pixel = pd::test_colour_at(&out.shapes, egui::pos2(794.0, 13.0), Color32::BLACK);
    pd::test_overlay(None);

    assert_eq!(
        pill_pixel,
        Color32::from_rgb(255, 110, 170),
        "View all link must paint its themed background box and horizontal padding"
    );
}

#[test]
fn underlay_flush_clears_part_seen_across_passes() {
    use crate::luna::dom::{HostOverride, Style};
    use crate::ui::plugin_dom as pd;
    let (ctx, mut app) = r41::demo_app("album:alb0", Some("queue"));
    let plain = DomOverlay {
        version: 1,
        ..DomOverlay::default()
    };
    let run = |ctx: &egui::Context, app: &mut crate::app::App, o: DomOverlay| {
        pd::test_overlay(Some(o));
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    pd::test_page_frame();
                    crate::ui::show(app, ui);
                    pd::end_frame(ui.ctx());
                },
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        pd::test_overlay(None);
        shapes
    };
    let _ = run(&ctx, &mut app, plain.clone());
    let mut ov = plain;
    ov.hosts.insert(
        keys::QUEUE_TITLE.into(),
        HostOverride {
            style: Style {
                visibility: Some("hidden".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    let shapes = run(&ctx, &mut app, ov);
    app.backend.shutdown();
    let remaining: Vec<_> = shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().contains("Play queue") => {
                Some(t.galley.text().to_string())
            }
            _ => None,
        })
        .collect();
    assert!(
        remaining.is_empty(),
        "hiding playqueue-title must erase its text on every pass: {remaining:?}"
    );
}
