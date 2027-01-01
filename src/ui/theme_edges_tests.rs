//! Each region of the window has the outline its theme gives it there, and
//! none where the theme gives it none.

use egui::epaint::ColorMode;
use egui::{Color32, Rect, Shape, vec2};

use super::header_art_tests::Page;
use super::{sticky, widgets};
use crate::native_theme::schema::{BorderStyle, EdgeSpec, EdgesSpec};
use crate::native_theme::{self, RegionKind, ThemeVariant};

/// The border of the theme as a whole.
const THEMES: Color32 = Color32::from_rgb(201, 202, 203);
const CARDS: Color32 = Color32::from_rgb(11, 210, 31);
const QUEUE: Color32 = Color32::from_rgb(12, 32, 222);
const MENU: Color32 = Color32::from_rgb(223, 13, 33);
const TOPBAR: Color32 = Color32::from_rgb(214, 204, 14);
const SIDEBAR: Color32 = Color32::from_rgb(205, 15, 225);
const PLAYER_BAR: Color32 = Color32::from_rgb(16, 206, 216);

/// A theme with a border, and `width` wide outlines of their own for every
/// region.
fn theme(width: f32) -> ThemeVariant {
    let border = BorderStyle::Accent {
        width: 1.0,
        color: Some(THEMES),
    };
    let edge = |color| {
        Some(EdgeSpec {
            width,
            color,
            sides: 15,
        })
    };
    ThemeVariant {
        border,
        edges: Some(EdgesSpec {
            style: border,
            cards: edge(CARDS),
            queue: edge(QUEUE),
            menu: edge(MENU),
            topbar: edge(TOPBAR),
            sidebar: edge(SIDEBAR),
            player_bar: edge(PLAYER_BAR),
            ..EdgesSpec::default()
        }),
        ..ThemeVariant::default()
    }
}

pub(super) fn lines(shape: &Shape, out: &mut Vec<(Rect, Color32)>) {
    match shape {
        Shape::Vec(all) => all.iter().for_each(|s| lines(s, out)),
        Shape::Rect(r) if r.stroke.width > 0.0 => out.push((r.rect, r.stroke.color)),
        Shape::LineSegment { points, stroke } => {
            out.push((Rect::from_two_pos(points[0], points[1]), stroke.color));
        }
        Shape::Path(p) if p.stroke.width > 0.0 => {
            if let ColorMode::Solid(c) = p.stroke.color {
                out.push((Rect::from_points(&p.points), c));
            }
        }
        _ => {}
    }
}

/// The lines in `color` that a window with `set` done to it shows in `at`,
/// at least `least` large.
fn drawn(
    width: f32,
    page: &str,
    set: impl Fn(&mut Page),
    color: Color32,
    (at, least): (Rect, egui::Vec2),
) -> Vec<Rect> {
    let mut page = Page::with(page, theme(width));
    set(&mut page);
    let mut all = Vec::new();
    page.shapes().iter().for_each(|s| lines(&s.shape, &mut all));
    all.into_iter()
        .filter(|(r, c)| *c == color && at.contains_rect(*r))
        .filter(|(r, _)| r.width() >= least.x && r.height() >= least.y)
        .map(|(r, _)| r)
        .collect()
}

/// The page, between the bars and beside the sidebar.
const PAGE: Rect = Rect {
    min: egui::pos2(241.0, 61.0),
    max: egui::pos2(2200.0, 1094.0),
};

/// The cards of a page have the cards' outline. My Activity, Studio, Search
/// and the Plugins page drew the theme's own border round theirs.
#[test]
fn cards_have_the_outline_a_theme_gives_cards() {
    let card = (PAGE, vec2(100.0, 60.0));
    for page in ["home", "my-activity", "studio", "search", "plugins"] {
        let as_is = |p: &mut Page| {
            // A search for a genre offers its page in a card.
            p.app.search.query = "electronic".into();
        };
        let own = drawn(1.0, page, as_is, CARDS, card);
        assert!(!own.is_empty(), "{page}: no card has it");
        let others = drawn(1.0, page, as_is, THEMES, card);
        assert!(others.is_empty(), "{page}: {others:?}");
        for color in [CARDS, THEMES] {
            let none = drawn(0.0, page, as_is, color, card);
            assert!(none.is_empty(), "{page}: {none:?}");
        }
    }
}

/// The bars and the queue have the lines the theme gives each of them.
#[test]
fn bars_and_panels_have_outlines_of_their_own() {
    let at = |x: [f32; 2], y: [f32; 2]| Rect::from_x_y_ranges(x[0]..=x[1], y[0]..=y[1]);
    let (tall, wide) = (vec2(0.0, 500.0), vec2(600.0, 0.0));
    let open = |p: &mut Page| p.app.show_queue_panel = true;
    for (name, color, place) in [
        (
            "sidebar",
            SIDEBAR,
            (at([-5.0, 300.0], [-5.0, 1190.0]), tall),
        ),
        (
            "player bar",
            PLAYER_BAR,
            (at([-5.0, 2140.0], [1000.0, 1190.0]), wide),
        ),
        ("top bar", TOPBAR, (at([-5.0, 2140.0], [-5.0, 120.0]), wide)),
        ("queue", QUEUE, (at([1200.0, 2140.0], [-5.0, 1190.0]), tall)),
    ] {
        assert!(!drawn(1.0, "home", open, color, place).is_empty(), "{name}");
        for (width, color) in [(0.0, color), (0.0, THEMES), (1.0, THEMES)] {
            let others = drawn(width, "home", open, color, place);
            assert!(others.is_empty(), "{name}: {others:?}");
        }
    }
}

/// Lyrics and Customize stand where the queue does, and have its outline.
#[test]
fn side_panels_have_the_queues_outline() {
    type Open = fn(&mut Page);
    let panels: [(&str, Open); 2] = [
        ("lyrics", |p| p.app.show_lyrics_panel = true),
        ("customize", |p| {
            let theme = native_theme::presets::by_id("builtin:nord").unwrap();
            p.app.theme_studio.open(theme.clone());
        }),
    ];
    let right = Rect::from_min_max(egui::pos2(1200.0, 0.0), egui::pos2(2200.0, 1200.0));
    let tall = (right, vec2(0.0, 600.0));
    for (name, open) in panels {
        assert!(!drawn(1.0, "home", open, QUEUE, tall).is_empty(), "{name}");
        for width in [0.0, 1.0] {
            let others = drawn(width, "home", open, THEMES, tall);
            assert!(others.is_empty(), "{name}: {others:?}");
        }
        let none = drawn(0.0, "home", open, QUEUE, tall);
        assert!(none.is_empty(), "{name}: {none:?}");
    }
}

/// Menus, and the messages that lie over the page like them.
#[test]
fn menus_and_messages_have_the_menus_outline() {
    let toast = |p: &mut Page| p.app.toast("Saved");
    let size = (PAGE, vec2(60.0, 24.0));
    assert!(!drawn(1.0, "home", toast, MENU, size).is_empty());
    for color in [MENU, THEMES] {
        let none = drawn(0.0, "home", toast, color, size);
        assert!(none.is_empty(), "{color:?}: {none:?}");
    }
    for (width, color) in [(1.0, MENU), (0.0, Color32::TRANSPARENT)] {
        let page = Page::with("home", theme(width));
        let stroke = widgets::menu_frame(&page.app.palette).stroke;
        assert_eq!((stroke.width, stroke.color), (width, color));
    }
}

/// A theme's preview draws the lines its window has.
#[test]
fn a_preview_has_the_lines_of_its_window() {
    use super::theme_preview::from_native;
    let of = |dark: ThemeVariant| {
        from_native(
            &native_theme::NativeTheme {
                dark: Some(dark),
                ..native_theme::presets::by_id("builtin:nord")
                    .unwrap()
                    .clone()
            },
            true,
        )
    };
    let own = [Some(SIDEBAR), Some(PLAYER_BAR), Some(CARDS)];
    assert_eq!(of(theme(1.0)).lines, own);
    assert_eq!(of(theme(0.0)).lines, [Some(Color32::TRANSPARENT); 3]);
    // Where it says nothing of a region, that has the theme's.
    let mut some = theme(1.0);
    let edges = some.edges.as_mut().unwrap();
    (edges.sidebar, edges.player_bar) = (None, None);
    assert_eq!(of(some).lines, [Some(THEMES), Some(THEMES), Some(CARDS)]);
}

/// The bar pinned over a scrolled page is a top bar.
#[test]
fn a_pinned_bar_has_the_top_bars_line() {
    let line = |width: f32| {
        let variant = theme(width);
        let nt = native_theme::resolve_variant("test:bar".into(), &variant, true, 1);
        assert_eq!(nt.border_of(RegionKind::Topbar).is_some(), width > 0.0);
        let ctx = egui::Context::default();
        let bar = Rect::from_min_size(egui::pos2(0.0, 40.0), vec2(600.0, 64.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            sticky::paint_native_bar(ui, bar, &nt, &nt.palette);
        });
        out.textures_delta.clear();
        let mut all = Vec::new();
        out.shapes.iter().for_each(|s| lines(&s.shape, &mut all));
        all.retain(|(_, c)| c.a() > 0);
        all.into_iter().map(|(_, c)| c).collect::<Vec<_>>()
    };
    assert_eq!(line(1.0), [TOPBAR]);
    assert_eq!(line(0.0), []);
}
