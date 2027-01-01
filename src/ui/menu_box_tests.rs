//! The boxes of menus and of the submenus out of them, as themes and plugins
//! have them drawn.

use std::sync::Arc;

use egui::{Color32, Pos2, Rect, Shape, epaint::ClippedShape, pos2, vec2};

use crate::luna::dom::{DomOverlay, HostOverride, Style};
use crate::luna::dom_anchors::keys;
use crate::native_theme::boxes::BoxesSpec;
use crate::native_theme::ramp::Ramp;
use crate::native_theme::{self, BackgroundSpec, RegionGlassSpec, RegionsSpec, ThemeVariant};
use crate::theme::Palette;
use crate::ui::{backdrop, menus, plugin_dom as pd, widgets};

const PAGE: Color32 = Color32::from_rgb(12, 14, 40);
/// Where the menu's button is.
const BUTTON: Pos2 = pos2(60.0, 60.0);

/// Takes the plugin's overlay and the theme away again.
struct Clean;

impl Drop for Clean {
    fn drop(&mut self) {
        pd::test_overlay(None);
        native_theme::clear();
    }
}

/// A dark theme with menus of `menu` and `boxes`, worn. Returns the palette of
/// its page.
fn wear(menu: RegionGlassSpec, boxes: BoxesSpec) -> Palette {
    let look = ThemeVariant {
        background: BackgroundSpec::Solid(PAGE),
        regions: RegionsSpec {
            menu,
            ..RegionsSpec::default()
        },
        boxes,
        ..ThemeVariant::default()
    };
    let theme = native_theme::resolve_variant("test:menus".into(), &look, true, 1);
    let palette = theme.palette;
    native_theme::set(Some(Arc::new(theme)));
    palette
}

/// The window once a menu is open and, out of its first row, a submenu with a
/// list of `rows` that shows six.
fn opened(palette: &Palette, rows: usize) -> Vec<Shape> {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    crate::theme::apply(&ctx, palette);
    let button = |pressed| egui::Event::PointerButton {
        pos: BUTTON,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut shown = Vec::new();
    for frame in 0..14 {
        let events = match frame {
            3 => vec![egui::Event::PointerMoved(BUTTON)],
            4 => vec![button(true)],
            5 => vec![button(false)],
            _ => Vec::new(),
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                events,
                ..Default::default()
            },
            |ui| {
                let at = ui.allocate_response(vec2(100.0, 30.0), egui::Sense::click());
                widgets::menu_popup(&at)
                    .open(true)
                    .gap(4.0)
                    .frame(widgets::menu_frame(palette))
                    .show(|ui| {
                        menus::fixed_width(ui, 200.0);
                        widgets::menu_submenu(ui, palette, None, "Share", |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(168.0)
                                .show(ui, |ui| {
                                    menus::fixed_width(ui, 200.0);
                                    for _ in 0..rows {
                                        widgets::menu_item(ui, palette, None, "Copy");
                                    }
                                });
                        });
                        widgets::menu_item(ui, palette, None, "Remove");
                    });
                pd::end_frame(ui.ctx());
            },
        );
        out.textures_delta.clear();
        shown = out.shapes;
    }
    fn flat(shape: Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.into_iter().for_each(|s| flat(s, out)),
            other => out.push(other),
        }
    }
    let mut out = Vec::new();
    shown.into_iter().for_each(|c| flat(c.shape, &mut out));
    out
}

/// What shows at `at`, on black.
fn at(shapes: &[Shape], at: Pos2) -> Color32 {
    let clipped: Vec<_> = shapes
        .iter()
        .map(|s| ClippedShape {
            clip_rect: Rect::EVERYTHING,
            shape: s.clone(),
        })
        .collect();
    pd::test_colour_at(&clipped, at, Color32::BLACK)
}

/// The boxes as large as a menu, without the shadows round them.
fn boxes(shapes: &[Shape]) -> Vec<&egui::epaint::RectShape> {
    shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Rect(r) => Some(r),
            _ => None,
        })
        .filter(|r| a_menus(r.rect) && r.blur_width == 0.0)
        .collect()
}

fn a_menus(r: Rect) -> bool {
    (205.0..215.0).contains(&r.width()) && r.height() > 50.0
}

/// Where the page is seen through glass.
fn panes(shapes: &[Shape]) -> Vec<Rect> {
    let of = |s: &Shape| match s {
        Shape::Callback(c) if a_menus(c.rect) => Some(c.rect),
        _ => None,
    };
    shapes.iter().filter_map(of).collect()
}

const GLASS: RegionGlassSpec = RegionGlassSpec {
    fill: Some(Color32::from_rgb(40, 20, 60)),
    opacity: 0.7,
    blur_px: 18.0,
    saturate: 1.0,
    brightness: 1.0,
};

/// A plugin's `style` on TIDAL's `key`.
fn plugin(key: &str, style: Style) {
    let mut overlay = DomOverlay {
        version: 1,
        ..DomOverlay::default()
    };
    overlay.hosts.insert(
        key.into(),
        HostOverride {
            style,
            ..HostOverride::default()
        },
    );
    pd::test_overlay(Some(overlay));
}

/// A list longer than its submenu fades into the submenu's colour at its end,
/// not into the one that marks the box for the look a plugin gives it.
#[test]
fn a_long_list_fades_into_its_submenu() {
    let _clean = Clean;
    let palette = Palette::dark();
    let grey = |c: Color32| c.r().abs_diff(c.g()) <= 2 && c.g().abs_diff(c.b()) <= 2;
    for styled in [false, true] {
        if styled {
            plugin(
                keys::THEME_SUBMENU,
                Style {
                    border: Some("2px solid rgb(240, 200, 20)".into()),
                    ..Style::default()
                },
            );
        }
        let shapes = opened(&palette, 20);
        let fades: Vec<Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                Shape::Mesh(m) => Some(m.calc_bounds()),
                _ => None,
            })
            .filter(|r| r.width() >= 200.0 && (r.height() - 20.0).abs() < 0.5)
            .collect();
        assert_eq!(fades.len(), 1, "{fades:?}");
        let end = pos2(fades[0].right() - 6.0, fades[0].bottom() - 1.0);
        let shown = at(&shapes, end);
        assert!(grey(shown), "a plugin's look {styled}: {shown:?}");
    }
}

/// A theme's menus of glass, and the submenus out of them, show the page
/// through it.
#[test]
fn menus_of_glass_show_the_page() {
    let _clean = Clean;
    let _glass = backdrop::force(true);
    let palette = wear(GLASS, BoxesSpec::default());
    let shapes = opened(&palette, 2);
    let panes = panes(&shapes);
    assert_eq!(panes.len(), 2, "{panes:?}");
    let boxes = boxes(&shapes);
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    for (pane, over) in panes.iter().zip(boxes) {
        assert_eq!(over.rect, *pane);
        assert!((100..230).contains(&over.fill.a()), "{:?}", over.fill);
    }
}

#[test]
fn a_menus_gradient_is_on_its_submenu_too() {
    let _clean = Clean;
    let (from, to) = (
        Color32::from_rgb(120, 10, 70),
        Color32::from_rgb(10, 40, 130),
    );
    let ramp = Ramp {
        angle: 90.0,
        colors: std::array::from_fn(|i| from.lerp_to_gamma(to, i as f32 / 5.0)),
    };
    let menu = RegionGlassSpec {
        fill: Some(from.lerp_to_gamma(to, 0.5)),
        opacity: 1.0,
        ..RegionGlassSpec::default()
    };
    let palette = wear(
        menu,
        BoxesSpec {
            menu: Some(ramp),
            ..BoxesSpec::default()
        },
    );
    let shapes = opened(&palette, 2);
    let across: Vec<Rect> = shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Mesh(m) => Some(m.calc_bounds()),
            _ => None,
        })
        .filter(|r| a_menus(*r))
        .collect();
    assert_eq!(across.len(), 2, "{across:?}");
    for r in across {
        for (x, want) in [(r.left() + 14.0, from), (r.right() - 14.0, to)] {
            let got = at(&shapes, pos2(x, r.top() + 2.0));
            let near = (0..3).all(|i| got[i].abs_diff(want[i]) < 20);
            assert!(near, "{got:?}, wanted {want:?}");
        }
    }
}

/// A plugin's rules for TIDAL's menus count over what a theme gives them: the
/// corners, a line round them, a background taken away.
#[test]
fn a_plugins_rules_reach_a_themes_menus() {
    let _clean = Clean;
    let solid = Color32::from_rgb(40, 20, 60);
    let palette = wear(
        RegionGlassSpec {
            fill: Some(solid),
            opacity: 1.0,
            ..RegionGlassSpec::default()
        },
        BoxesSpec::default(),
    );
    let menu = |style: Style| {
        plugin(keys::THEME_MENU, style);
        let shapes = opened(&palette, 2);
        let all = boxes(&shapes).into_iter().cloned().collect::<Vec<_>>();
        (all, at(&shapes, pos2(BUTTON.x + 100.0, 104.0)))
    };
    let (all, _) = menu(Style::default());
    assert_eq!(all[0].fill, solid);
    let own = all[0].corner_radius;
    let (all, _) = menu(Style {
        border_radius: Some("3px".into()),
        ..Style::default()
    });
    assert_eq!(all[0].fill, solid);
    assert_ne!(own, egui::CornerRadius::same(3));
    assert_eq!(all[0].corner_radius, egui::CornerRadius::same(3));
    let (all, _) = menu(Style {
        border: Some("2px solid rgb(240, 200, 20)".into()),
        ..Style::default()
    });
    let line = Color32::from_rgb(240, 200, 20);
    let lined = |b: &egui::epaint::RectShape| b.stroke.width == 2.0 && b.stroke.color == line;
    assert!(all.iter().any(lined), "{all:?}");
    let (all, shown) = menu(Style {
        background_color: Some("transparent".into()),
        ..Style::default()
    });
    assert_ne!(shown, solid, "{all:?}");
}

/// One that only rounds them leaves the theme's glass.
#[test]
fn a_menu_a_plugin_rounds_is_still_of_glass() {
    let _clean = Clean;
    let _glass = backdrop::force(true);
    let palette = wear(GLASS, BoxesSpec::default());
    plugin(
        keys::THEME_MENU,
        Style {
            border_radius: Some("3px".into()),
            ..Style::default()
        },
    );
    let shapes = opened(&palette, 2);
    assert_eq!(panes(&shapes).len(), 2);
    let boxes = boxes(&shapes);
    assert_eq!(boxes[0].corner_radius, egui::CornerRadius::same(3));
    assert!(boxes[0].fill.a() < 230, "{:?}", boxes[0].fill);
}
