//! Plugins beside a native theme. The theme stands where TIDAL's own look
//! does: what a plugin's rules give a part takes the place of what the theme
//! gives it, what they leave alone stays the theme's, and with the plugin
//! gone the theme's picture is back.

use std::{collections::BTreeMap, sync::Arc};

use egui::{Color32, Pos2, Rect, epaint::ClippedShape, pos2, vec2};

use crate::app::{App, AppOptions};
use crate::luna::dom::{DomOverlay, HostOverride, HostTree, Style};
use crate::luna::dom_anchors::keys;
use crate::native_theme::{
    self, BackgroundSpec, BorderStyle, PlayerBarStyle, RegionGlassSpec, RegionsSpec, ThemeVariant,
};
use crate::theme::Palette;
use crate::ui::plugin_dom as pd;

const SCREEN: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1400.0, 900.0),
};
const PAGE: Color32 = Color32::from_rgb(10, 60, 90);
const REGION: Color32 = Color32::from_rgb(70, 30, 100);
const LINE: Color32 = Color32::from_rgb(250, 0, 250);
const RULE: Color32 = Color32::from_rgb(150, 20, 30);
const RULE_CSS: &str = "rgb(150, 20, 30)";

struct Page {
    ctx: egui::Context,
    app: App,
    root: std::path::PathBuf,
    versions: u64,
    /// TIDAL's look, where no theme is on.
    stock: Palette,
}

impl Drop for Page {
    fn drop(&mut self) {
        pd::test_overlay(None);
        pd::test_clear_underlay();
        native_theme::clear();
        self.app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A window as it was drawn.
struct Drawn {
    shapes: Vec<ClippedShape>,
    tree: HostTree,
}

impl Drawn {
    fn at(&self, p: Pos2) -> Color32 {
        pd::test_colour_at(&self.shapes, p, Color32::BLACK)
    }

    /// How much of `rect` shows `colour`, with nothing drawn over it.
    fn share(&self, rect: Rect, colour: Color32) -> f32 {
        const N: usize = 24;
        let step = |i: usize| (i as f32 + 0.5) / N as f32;
        let hits = (0..N * N)
            .filter(|i| self.at(rect.lerp_inside(vec2(step(i % N), step(i / N)))) == colour)
            .count();
        hits as f32 / (N * N) as f32
    }

    fn rect(&self, key: &str) -> Option<Rect> {
        let [x, y, w, h] = self.tree.nodes.iter().find(|n| n.key == key)?.rect?;
        Some(Rect::from_min_size(pos2(x, y), vec2(w, h)))
    }
}

impl Page {
    /// The demo's `page` with `show`, in TIDAL's own look.
    fn new(page: &str, show: &str) -> Self {
        let root = crate::paths::unique_test_dir("plugins-over-native");
        let mut app = App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            crate::settings::Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.reveal_theme_changes = false;
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        app.attach(&ctx);
        app.motion.force(true);
        crate::motion::apply(&ctx, true);
        crate::demo::populate(&mut app);
        crate::demo::apply_flags(&mut app, Some(page), Some(show));
        Self {
            ctx,
            app,
            root,
            versions: 0,
            stock: Palette::dark(),
        }
    }

    /// In the light look.
    fn light(mut self) -> Self {
        self.stock = Palette::light();
        self.ctx.set_theme(egui::Theme::Light);
        self
    }

    fn themed(self, theme: native_theme::ResolvedTheme) -> Self {
        native_theme::set(Some(Arc::new(theme)));
        self
    }

    /// Under the theme `id` that comes with the app.
    fn preset(self, id: &str, dark: bool) -> Self {
        let theme = native_theme::presets::by_id(id).expect("a theme of the app");
        self.themed(native_theme::resolve(theme, dark, 1).expect("resolved"))
    }

    /// Under a theme of plain colours: one for the page, one for its bars and
    /// panels, one for the lines round them.
    fn plain(self, player_bar: PlayerBarStyle) -> Self {
        let region = RegionGlassSpec {
            fill: Some(REGION),
            ..RegionGlassSpec::default()
        };
        let variant = ThemeVariant {
            background: BackgroundSpec::Solid(PAGE),
            regions: RegionsSpec {
                sidebar: region,
                player_bar: region,
                topbar: region,
                titlebar: region,
                queue: region,
                ..RegionsSpec::default()
            },
            player_bar,
            border: BorderStyle::Accent {
                width: 1.0,
                color: Some(LINE),
            },
            ..ThemeVariant::default()
        };
        self.themed(native_theme::resolve_variant(
            "test:plain".into(),
            &variant,
            true,
            1,
        ))
    }

    /// The window with Luna off (`None`) or a plugin's overlay on it.
    fn draw(&mut self, overlay: Option<DomOverlay>) -> Drawn {
        self.versions += 1;
        let version = self.versions;
        pd::test_overlay(None);
        pd::test_overlay(overlay.map(|o| DomOverlay { version, ..o }));
        let palette = native_theme::active().map_or(self.stock, |t| t.palette);
        self.app.palette = pd::themed_palette(palette);
        native_theme::set_page_palette(self.app.palette);
        crate::theme::apply(&self.ctx, &self.app.palette);
        crate::motion::apply(&self.ctx, true);
        let light = !self.stock.dark;
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let app = &mut self.app;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(SCREEN),
                    ..Default::default()
                },
                |ui| {
                    app.refresh_frame_now();
                    pd::test_viewport([SCREEN.width(), SCREEN.height()]);
                    pd::test_page_frame_for(&app.page().clone());
                    pd::test_light(light);
                    crate::ui::show(app, ui);
                    pd::end_frame(ui.ctx());
                    app.clear_frame_now();
                },
            );
            output.textures_delta.clear();
            shapes = output.shapes;
        }
        let tree = pd::test_sent_tree().unwrap_or_default();
        Drawn { shapes, tree }
    }

    /// The window with a plugin running that styles nothing.
    fn quiet(&mut self) -> Drawn {
        self.draw(Some(DomOverlay::default()))
    }

    /// The window with one rule for the box `key`.
    fn rule(&mut self, key: &str, style: Style) -> Drawn {
        let mut o = DomOverlay::default();
        o.hosts.insert(
            key.into(),
            HostOverride {
                style,
                ..HostOverride::default()
            },
        );
        self.draw(Some(o))
    }
}

fn fill(value: &str) -> Style {
    Style {
        background_color: Some(value.into()),
        ..Style::default()
    }
}

/// Every colour drawn, a word's and a picture's tint included, and where.
fn colours(shapes: &[ClippedShape]) -> Vec<String> {
    fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
        let at = shape.visual_bounding_rect();
        let mut put = |kind: &str, colour: Color32| {
            if colour.a() > 0 && at.is_positive() {
                out.push(format!("{kind} {colour:?} at {at:.0?}"));
            }
        };
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Rect(r) => {
                put("box", r.fill);
                if r.stroke.width > 0.0 {
                    put("line", r.stroke.color);
                }
            }
            egui::Shape::Circle(c) => put("dot", c.fill),
            egui::Shape::Mesh(m) => put("mesh", m.vertices.first().map_or(PAGE, |v| v.color)),
            egui::Shape::Text(t) => {
                let ink = t.galley.job.sections.first().map(|s| s.format.color);
                put(
                    "words",
                    t.override_text_color.or(ink).unwrap_or(t.fallback_color),
                );
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|c| walk(&c.shape, &mut out));
    out.sort();
    out
}

/// A plugin that styles nothing changed the look of a native theme by merely
/// running: the header's icons and the seek bar went white, the explicit
/// badge and Explore's pills took TIDAL's greys.
#[test]
fn a_plugin_that_styles_nothing_leaves_a_themes_look() {
    let mut lost = Vec::new();
    for (name, dark) in [
        ("album:alb0", false),
        ("album:alb0", true),
        ("shelf:pages/explore", false),
    ] {
        let mut page = Page::new(name, "paused").preset("builtin:nord", dark);
        let without = colours(&page.draw(None).shapes);
        let with = colours(&page.quiet().shapes);
        let gone = without.iter().filter(|c| !with.contains(c));
        lost.extend(gone.map(|c| format!("{name}, dark {dark}: {c}")));
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// A plugin's `background-color` on TIDAL's bars and panels fills them in
/// place of the theme's own colour, solid or glass.
#[test]
fn a_plugins_fill_takes_the_place_of_a_themes() {
    for name in ["plain", "glass"] {
        let page = Page::new("album:alb0", "paused,queue,titlebar");
        let mut page = match name {
            "plain" => page.plain(PlayerBarStyle::Docked),
            _ => page.preset("builtin:cotton-candy", true),
        };
        let queue = crate::ui::queue::floating_rect(&page.ctx, SCREEN);
        let before = page.quiet();
        for key in [
            keys::FOOTER,
            keys::SIDEBAR,
            keys::SIDEBAR_NAV,
            keys::HEADER,
            keys::BAR,
            keys::QUEUE_PANEL,
        ] {
            if key == keys::BAR && !crate::ui::titlebar::visible(&page.ctx) {
                continue;
            }
            let rect = if key == keys::QUEUE_PANEL {
                queue
            } else {
                before
                    .rect(key)
                    .unwrap_or_else(|| panic!("no box for {key}"))
            };
            let filled = page.rule(key, fill(RULE_CSS)).share(rect, RULE);
            assert!(filled > 0.6, "{name}: {key} filled {filled}");
            let left = page.quiet();
            assert_eq!(
                colours(&left.shapes),
                colours(&before.shapes),
                "{name}: {key} afterwards"
            );
        }
    }
}

/// The words on what a plugin fills are chosen for its colour: a light panel
/// in a dark theme has dark ones.
#[test]
fn words_read_on_what_a_plugin_fills() {
    let light = Color32::from_rgb(244, 228, 196);
    // A rule for the menu is on the open one and on the one its colours are
    // read off.
    let menu: &[&str] = &[keys::CONTEXT_MENU, keys::THEME_MENU];
    for (show, boxes, least) in [
        ("paused,queue,titlebar", &[keys::SIDEBAR][..], 5),
        ("paused,queue,titlebar", &[keys::FOOTER], 3),
        ("paused,queue,titlebar", &[keys::QUEUE_PANEL], 5),
        ("paused,row-menu", menu, 5),
    ] {
        let mut page = Page::new("album:alb0", show).plain(PlayerBarStyle::Docked);
        page.quiet();
        let filled = HostOverride {
            style: fill("rgb(244, 228, 196)"),
            ..HostOverride::default()
        };
        let hosts = boxes.iter().map(|k| (k.to_string(), filled.clone()));
        let drawn = page.draw(Some(DomOverlay {
            hosts: hosts.collect(),
            ..DomOverlay::default()
        }));
        let words = crate::ui::on_region_tests::words(&drawn.shapes);
        let on_it: Vec<_> = words.iter().filter(|w| w.under == light).collect();
        let key = boxes[0];
        assert!(on_it.len() >= least, "{key}: {} words on it", on_it.len());
        for w in on_it {
            assert!(w.contrast > 2.0, "{key}: {:.2} {:?}", w.contrast, w.text);
        }
    }
}

/// A plugin that colours every word of TIDAL's (cover-colored-ui) fills no
/// button with that colour: a theme's Play stays as it was, so the label in
/// the plugin's colour can be read on it.
#[test]
fn a_plugins_colour_for_words_fills_no_button() {
    let mut page = Page::new("album:alb0", "paused").preset("builtin:nord", true);
    let before = page.quiet();
    let play = before.rect(keys::PAGE_PLAY).expect("Play");
    let at = pos2(play.left() + 12.0, play.center().y);
    let mut o = DomOverlay::default();
    for key in [keys::THEME_TEXT, keys::PAGE_PLAY_LABEL] {
        let words = Style {
            color: Some("rgb(220, 130, 200)".into()),
            ..Style::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: words,
                ..HostOverride::default()
            },
        );
    }
    let drawn = page.draw(Some(o));
    assert_eq!(page.app.palette.text, Color32::from_rgb(220, 130, 200));
    assert_eq!(drawn.at(at), before.at(at));
}

/// `background: unset` on them (CoverTheme, StarryNight, radiant-lyrics)
/// shows the page behind, and on `main` it leaves the open play queue alone.
#[test]
fn a_plugin_clears_a_themes_bars() {
    let mut page = Page::new("album:alb0", "paused,queue").plain(PlayerBarStyle::Docked);
    let before = page.quiet();
    for key in [keys::FOOTER, keys::SIDEBAR, keys::SIDEBAR_NAV] {
        let rect = before
            .rect(key)
            .unwrap_or_else(|| panic!("no box for {key}"));
        let (themed, page_shown) = (
            before.share(rect, REGION),
            page.rule(key, fill("transparent")).share(rect, PAGE),
        );
        assert!(themed > 0.6, "{key} {themed}");
        assert!(page_shown > 0.6, "{key} cleared {page_shown}");
    }
    let mut page = Page::new("album:alb0", "paused,queue").preset("builtin:nord", true);
    let queue = crate::ui::queue::floating_rect(&page.ctx, SCREEN);
    let at = pos2(queue.left() + 8.0, queue.bottom() - 24.0);
    let before = page.quiet().at(at);
    let cleared = page.rule(keys::MAIN, fill("transparent"));
    assert_eq!(cleared.at(at), before, "the play queue under main's rule");
}

/// `main { background }` paints the page of a theme whose page is
/// see-through, too.
#[test]
fn a_plugins_page_colour_covers_a_see_through_page() {
    let mut page = Page::new("album:alb0", "paused").preset("builtin:cotton-candy", true);
    let at = pos2(SCREEN.right() - 4.0, 600.0);
    let filled = page.rule(keys::MAIN, fill(RULE_CSS));
    assert_eq!(filled.at(at), RULE);
}

/// DownloadManager lifts the bar by `bottom: 51px`; radiant-lyrics lays it
/// square on the window's edges or floats it by a width and a `bottom` of its
/// own. A theme's floating bar moves by them as TIDAL's does, its other
/// measures kept.
#[test]
fn a_plugin_moves_a_themes_player_bar() {
    let floating = PlayerBarStyle::Floating {
        margin_x: 12.0,
        margin_bottom: 10.0,
        radius: 16,
        shadow: true,
    };
    let set = |values: &[(&str, &str)]| {
        let mut style = Style::default();
        for (name, value) in values {
            let slot = match *name {
                "bottom" => &mut style.bottom,
                "width" => &mut style.width,
                "margin" => &mut style.margin,
                "border-radius" => &mut style.border_radius,
                _ => unreachable!("{name}"),
            };
            *slot = Some((*value).into());
        }
        style
    };
    let square = [
        ("bottom", "0"),
        ("width", "100%"),
        ("margin", "0"),
        ("border-radius", "0"),
    ];
    let own = [
        ("bottom", "30px"),
        ("width", "calc(100% - 60px)"),
        ("border-radius", "5px"),
    ];
    for (bar, values, left, bottom) in [
        (floating, &[][..], 12.0, 10.0),
        (floating, &[("bottom", "51px")][..], 12.0, 51.0),
        (floating, &square[..], 0.0, 0.0),
        (floating, &own[..], 30.0, 30.0),
        (PlayerBarStyle::Docked, &[("bottom", "51px")][..], 0.0, 51.0),
        (PlayerBarStyle::Docked, &square[..], 0.0, 0.0),
    ] {
        let mut page = Page::new("album:alb0", "paused").plain(bar);
        let drawn = page.rule(keys::FOOTER, set(values));
        let rect = drawn.rect(keys::FOOTER).expect("the bar");
        let gaps = (
            rect.left(),
            SCREEN.right() - rect.right(),
            SCREEN.bottom() - rect.bottom(),
        );
        assert_eq!(gaps, (left, left, bottom), "{bar:?} under {values:?}");
        // The bar's colour is where the bar is.
        assert_eq!(drawn.at(pos2(rect.center().x, rect.bottom() - 4.0)), REGION);
    }
}

/// `border: none` takes a theme's line round the box away, and a border on
/// one side is drawn whole, not under the theme's.
#[test]
fn a_plugins_border_takes_the_place_of_a_themes_line() {
    let mut page = Page::new("album:alb0", "paused,queue").plain(PlayerBarStyle::Docked);
    let before = page.quiet();
    let queue = crate::ui::queue::floating_rect(&page.ctx, SCREEN);
    let none = || Style {
        border: Some("none".into()),
        ..Style::default()
    };
    for key in [keys::FOOTER, keys::SIDEBAR, keys::QUEUE_PANEL] {
        let rect = if key == keys::QUEUE_PANEL {
            queue
        } else {
            before
                .rect(key)
                .unwrap_or_else(|| panic!("no box for {key}"))
        };
        let at = pos2(rect.left() + 0.5, rect.center().y);
        assert_eq!(before.at(at), LINE, "{key}");
        assert_eq!(page.rule(key, none()).at(at), REGION, "{key}");
    }
    let green = page.rule(
        keys::QUEUE_PANEL,
        Style {
            border: Some("3px solid rgb(0, 200, 0)".into()),
            ..Style::default()
        },
    );
    for x in [0.5, 1.5, 2.5] {
        let at = pos2(queue.left() + x, queue.center().y);
        assert_eq!(green.at(at), Color32::from_rgb(0, 200, 0), "{x}");
    }
    // Without a line of its own the theme draws a divider beside the page.
    let mut page = Page::new("album:alb0", "paused").preset("builtin:monospace-terminal", true);
    let edge = page.quiet().rect(keys::SIDEBAR).expect("the sidebar");
    let bordered = page.rule(
        keys::SIDEBAR_NAV,
        Style {
            border: Some("4px solid rgb(0, 200, 0)".into()),
            border_width: Some("0 4px 0 0".into()),
            ..Style::default()
        },
    );
    for x in [0.5, 1.5, 2.5, 3.5] {
        let at = pos2(edge.right() - x, edge.center().y);
        assert_eq!(bordered.at(at), Color32::from_rgb(0, 200, 0), "{x}");
    }
}

/// A gradient on the played part of the seek bar (color-matched-bar) is drawn
/// on that part, not in its first colour there and as a line behind the rest;
/// one on the rail is drawn along the whole bar.
#[test]
fn a_plugins_gradient_colours_the_seek_bar() {
    let gradient = || Style {
        background_image: Some("linear-gradient(to right, rgb(200, 0, 0), rgb(0, 0, 200))".into()),
        ..fill("transparent")
    };
    for themed in [false, true] {
        let mut page = Page::new("album:alb0", "paused");
        if themed {
            page = page.preset("builtin:nord", false);
        }
        let before = page.quiet();
        let rail = before.rect(keys::PROGRESS_RANGE).expect("the seek bar");
        let at = |x: f32| pos2(rail.left() + rail.width() * x, rail.center().y);
        let played = (0..100)
            .map(|i| i as f32 / 100.0)
            .find(|x| before.at(at(*x)) == before.at(at(0.97)))
            .expect("a part not played");
        let is_red = |c: Color32| c.r() > 170 && c.b() < 30;
        let is_blue = |c: Color32| c.b() > 170 && c.r() < 30;

        let drawn = page.rule(keys::PROGRESS_INDICATOR, gradient());
        let ends = [drawn.at(at(0.02)), drawn.at(at(played - 0.03))];
        assert!(
            is_red(ends[0]) && is_blue(ends[1]),
            "themed {themed}: {ends:?}"
        );
        for x in [played + 0.02, 0.97] {
            assert_eq!(drawn.at(at(x)), before.at(at(x)), "themed {themed}: {x}");
        }

        let drawn = page.rule(keys::PROGRESS_RANGE, gradient());
        let end = drawn.at(at(0.97));
        assert!(is_blue(end), "themed {themed}: the rail's end {end:?}");
    }
}

/// What a plugin's `transform` moves after the layout is told to plugins,
/// for the boxes they read next; a bar that is laid out by it is not.
#[test]
fn a_row_a_plugin_lifts_is_told_to_plugins() {
    let lift = |values: &str| Style {
        transform: Some(values.into()),
        ..Style::default()
    };
    for themed in [false, true] {
        let mut page = Page::new("album:alb0", "paused");
        if themed {
            page = page.preset("builtin:nord", true);
        }
        let row = page.rule(keys::CONTROLS, lift("translateY(-10px)"));
        assert_eq!(row.tree.moved, [(keys::CONTROLS.into(), [0.0, -10.0, 1.0])]);
        let bar = page.rule(keys::FOOTER, lift("translateY(-10px)"));
        assert_eq!(bar.tree.moved, []);
        assert_eq!(page.quiet().tree.moved, []);
    }
}

/// The open play queue is in a plugin's document under a native theme as it
/// is without one: its panel, title and rows with their boxes.
#[test]
fn the_play_queue_is_mirrored_under_a_native_theme() {
    let mut page = Page::new("album:alb0", "paused,queue");
    let listed = |drawn: &Drawn| -> Vec<String> {
        let of_queue = |n: &&crate::luna::dom::HostNode| {
            n.rect.is_some() && (n.key.starts_with("queue-") || n.key.starts_with("queue_"))
        };
        let mut keys: Vec<_> = drawn.tree.nodes.iter().filter(of_queue).collect();
        keys.sort_by(|a, b| a.key.cmp(&b.key));
        keys.into_iter().map(|n| n.key.clone()).collect()
    };
    let without = listed(&page.quiet());
    assert!(
        without.contains(&keys::QUEUE_PANEL.to_string()),
        "{without:?}"
    );
    assert!(without.len() > 10, "{without:?}");
    let mut page = page.preset("builtin:nord", true);
    assert_eq!(listed(&page.quiet()), without);
}

/// Glass menus (`background: transparent` or a part-transparent colour) show
/// the page. Words stayed those of the theme's own menu fill, dark ones on a
/// dark page where the theme's menus are light.
#[test]
fn a_plugins_see_through_menu_has_words_for_the_page() {
    let dark = Color32::from_rgb(16, 24, 32);
    let region = RegionGlassSpec {
        fill: Some(Color32::from_rgb(232, 224, 208)),
        opacity: 1.0,
        ..RegionGlassSpec::default()
    };
    let look = ThemeVariant {
        background: BackgroundSpec::Solid(dark),
        regions: RegionsSpec {
            menu: region,
            ..RegionsSpec::default()
        },
        ..ThemeVariant::default()
    };
    let unread = |d: &Drawn| -> Vec<String> {
        crate::ui::on_region_tests::words(&d.shapes)
            .iter()
            .filter(|w| w.contrast < 2.0)
            .map(|w| format!("{:.2} {:?}", w.contrast, w.text))
            .collect()
    };
    let mut page = Page::new("album:alb0", "paused,row-menu").themed(
        native_theme::resolve_variant("test:light-menus".into(), &look, true, 1),
    );
    let before = page.quiet();
    assert_eq!(unread(&before), Vec::<String>::new());
    for value in ["transparent", "rgba(128, 128, 128, 0.3)"] {
        let rule = HostOverride {
            style: fill(value),
            ..HostOverride::default()
        };
        let drawn = page.draw(Some(DomOverlay {
            hosts: [keys::CONTEXT_MENU, keys::THEME_MENU]
                .into_iter()
                .map(|k| (k.to_string(), rule.clone()))
                .collect(),
            ..DomOverlay::default()
        }));
        assert_eq!(unread(&drawn), Vec::<String>::new(), "{value}");
        assert_eq!(colours(&page.quiet().shapes), colours(&before.shapes));
    }
}

/// What of `drawn` cannot be read, within `part` if given.
fn faint(drawn: &Drawn, part: Option<Rect>, least: f32) -> Vec<String> {
    let words = crate::ui::on_region_tests::words(&drawn.shapes);
    let mut seen = 0;
    let faint = words
        .iter()
        .filter(|w| part.is_none_or(|r| r.contains(w.at.center())))
        .inspect(|_| seen += 1)
        .filter(|w| w.contrast < least)
        .map(|w| format!("{:.2} {:?} on {:?}", w.contrast, w.text, w.under))
        .collect();
    assert!(seen >= 3, "{seen} words");
    faint
}

/// TIDAL lays its bar's glass, a dark grey, over what a plugin paints the bar
/// with (CoverTheme and spinny-cover tint it). The light look's bar is white
/// under dark words, and they could not be read on that grey.
#[test]
fn a_tinted_bar_keeps_its_words_in_the_light_look() {
    for glass in [false, true] {
        let _drawn = crate::ui::backdrop::force(glass);
        for tint in [
            "color-mix(in srgb, var(--wave-color-solid-base-brighter), transparent 70%)",
            "rgba(120, 60, 60, 0.3)",
        ] {
            let mut page = Page::new("home", "paused").light();
            let bar = page.quiet().rect(keys::FOOTER).expect("the bar");
            assert_eq!(faint(&page.quiet(), Some(bar), 2.0), Vec::<String>::new());
            let drawn = page.rule(keys::FOOTER, fill(tint));
            assert_eq!(
                faint(&drawn, Some(bar), 2.0),
                Vec::<String>::new(),
                "{tint}, glass drawn: {glass}"
            );
        }
    }
}

/// `p, span, a, div, button … { color }`: one colour for all of TIDAL's words
/// (and, with `svg { color }`, its icons).
fn every_word(colour: &str, tree: &HostTree) -> DomOverlay {
    let rule = HostOverride {
        style: Style {
            color: Some(colour.into()),
            ..Style::default()
        },
        ..HostOverride::default()
    };
    // The `i` of a badge is named by no such rule: only its `svg` is.
    let named = tree.nodes.iter().filter(|n| n.tag != "i");
    let mut hosts: BTreeMap<_, _> = named
        .map(|n| n.key.as_str())
        .chain([keys::THEME_TEXT])
        .map(|k| (k.to_string(), rule.clone()))
        .collect();
    // TIDAL fills the played part of its seek bar with `currentColor`.
    let played = hosts.entry(keys::PROGRESS_INDICATOR.into()).or_default();
    played.style.background_color = Some(colour.into());
    DomOverlay {
        theme_version: 1,
        hosts: hosts.into_iter().collect(),
        // `div { color }` reaches TIDAL's root element too.
        page: rule.style.clone(),
        ..DomOverlay::default()
    }
}

/// A plugin that colours every word of TIDAL's (cover-colored-ui, by the
/// cover's colour) picks one for a dark window. Where the look is light and
/// the colour cannot be read, the look's own stay.
#[test]
fn a_colour_for_every_word_that_cannot_be_read_is_left_out() {
    let pale = "rgb(211, 207, 204)";
    type Wear = fn(Page) -> Page;
    let looks: [(&str, Wear); 3] = [
        ("the light look", Page::light),
        ("a light theme", |p| p.preset("builtin:cotton-candy", false)),
        ("a flat light theme", |p| p.preset("builtin:nord", false)),
    ];
    for (name, look) in looks {
        let mut page = look(Page::new("home", "paused"));
        let quiet = page.quiet();
        let drawn = page.draw(Some(every_word(pale, &quiet.tree)));
        assert_eq!(
            colours(&drawn.shapes),
            colours(&quiet.shapes),
            "{name}: as without the plugin"
        );
        // One that can be read is taken.
        let blue = Color32::from_rgb(20, 40, 160);
        let drawn = page.draw(Some(every_word("rgb(20, 40, 160)", &quiet.tree)));
        let words = crate::ui::on_region_tests::words(&drawn.shapes);
        let taken = words.iter().filter(|w| w.ink == blue).count();
        assert!(taken > 20, "{name}: {taken} words in the plugin's colour");
    }
}

/// The icons of `drawn` that can hardly be seen, by where they are.
fn faint_icons(drawn: &Drawn, least: f32) -> Vec<String> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Rect(r) if r.brush.is_some() => out.push((r.rect, r.fill)),
            _ => {}
        }
    }
    let shapes = &drawn.shapes;
    let mut faint = Vec::new();
    for (i, clipped) in shapes.iter().enumerate() {
        let mut found = Vec::new();
        walk(&clipped.shape, &mut found);
        for (rect, ink) in found {
            let p = rect.center();
            let seen = clipped.clip_rect.contains(p)
                && pd::test_colour_at(&shapes[i + 1..], p, Color32::TRANSPARENT).a() == 0;
            // Covers and portraits are larger, a picture's own colours white.
            if !seen || rect.width() > 26.0 || ink.a() < 60 {
                continue;
            }
            let under = pd::test_colour_at(&shapes[..i], p, Color32::BLACK);
            let contrast = pd::contrast(under.blend(ink), under);
            if contrast < least {
                faint.push(format!(
                    "{contrast:.2} {ink:?} on {under:?} at {:.0?}",
                    rect.min
                ));
            }
        }
    }
    faint
}

/// A plugin that gives the light look's page another light colour kept the
/// page's words dark, but the sidebar's, the play queue's and the header's
/// turned to the white ones of TIDAL's dark mode on it, and the back button's
/// pill to its dark grey.
#[test]
fn a_light_look_stays_one_on_a_plugins_light_page() {
    let cream = "rgb(240, 228, 210)";
    let painted = || DomOverlay {
        page: fill(cream),
        ..DomOverlay::default()
    };
    let token = |name: &str, value: &str| {
        let vars: std::collections::BTreeMap<_, _> = [(name.to_string(), value.to_string())].into();
        DomOverlay {
            vars: vars.into(),
            ..DomOverlay::default()
        }
    };
    let mut lost = Vec::new();
    for (at, show) in [
        ("home", "paused"),
        ("home", "paused,rail"),
        ("album:alb0", "paused,queue"),
        ("album:alb0", "paused,row-menu"),
        ("playlist:pl1", "paused"),
        ("playlist:pl1", "scrolled-far"),
        ("artist:art0", "paused"),
        ("liked", "paused,lyrics"),
        ("explore", "paused"),
        ("my-activity", "paused"),
        ("feed", "paused"),
        ("uploads", "paused"),
        ("studio", "paused"),
        ("plugins", "paused"),
        ("settings", "paused"),
        ("home", "search"),
    ] {
        let mut page = Page::new(at, show).light();
        let stock = page.quiet();
        assert_eq!(
            faint(&stock, None, 2.0),
            Vec::<String>::new(),
            "{at} {show}"
        );
        let icons = faint_icons(&stock, 1.3).len();
        for (how, overlay) in [
            ("painted", painted()),
            ("window token", token("--wave-color-solid-base-fill", cream)),
            (
                "accent token",
                token("--wave-color-solid-accent-fill", "rgb(150, 40, 90)"),
            ),
        ] {
            let drawn = page.draw(Some(overlay));
            let mut faint: Vec<String> = faint(&drawn, None, 2.0);
            let now = faint_icons(&drawn, 1.3);
            if now.len() > icons {
                faint.extend(now.iter().map(|i| format!("icon {i}")));
            }
            let pill = drawn
                .rect(keys::NAV_ARROWS)
                .expect("the back button's pill");
            let pill = drawn.at(pos2(pill.center().x, pill.top() + 3.0));
            if pd::contrast(pill, Color32::BLACK) < 10.0 {
                faint.push(format!("pill {pill:?}"));
            }
            lost.extend(faint.iter().map(|f| format!("{at} {show} {how}: {f}")));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// The row under the pointer in a menu of the light look: a white veil as in
/// TIDAL's dark mode could not be seen on a plugin's light one.
#[test]
fn a_light_looks_menu_rows_show_the_pointer_on_a_plugins_light_page() {
    let mut page = Page::new("album:alb0", "paused,row-menu").light();
    page.draw(Some(DomOverlay {
        page: fill("rgb(240, 228, 210)"),
        ..DomOverlay::default()
    }));
    let palette = page.app.palette;
    let menu = crate::ui::widgets::effective_menu_bg(&palette);
    let lit = pd::opaque_over(crate::ui::widgets::action_hover(&palette), menu);
    assert!(pd::contrast(lit, menu) > 1.08, "{lit:?} on {menu:?}");
}

/// A plugin's picture behind the page (radiant-lyrics' blurred cover) shows
/// through TIDAL's quieter words, which are white at 55 %. The grey that
/// makes on TIDAL's black was lost on a picture of about that grey.
#[test]
fn quiet_words_show_over_a_plugins_picture() {
    use crate::luna::dom::{Injected, Position, VNode};
    let style = |v: &str| Some(v.to_string());
    let sheet = |colour: &str| {
        let clear = HostOverride {
            style: fill("transparent"),
            ..HostOverride::default()
        };
        DomOverlay {
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![VNode {
                    id: 1,
                    tag: "div".into(),
                    style: Style {
                        position: style("fixed"),
                        left: style("0px"),
                        top: style("0px"),
                        width: style("100vw"),
                        height: style("100vh"),
                        z_index: style("-1"),
                        background_color: style(colour),
                        ..Style::default()
                    },
                    ..VNode::default()
                }],
            }],
            page: fill("transparent"),
            hosts: [keys::MAIN, keys::MAIN_CONTAINER, keys::SIDEBAR]
                .into_iter()
                .map(|k| (k.to_string(), clear.clone()))
                .collect(),
            ..DomOverlay::default()
        }
    };
    let mut lost = Vec::new();
    for (at, show) in [
        ("home", "paused"),
        ("album:alb0", "paused"),
        ("playlist:pl1", "paused,scrolled-far"),
        ("my-activity", "paused"),
        ("explore", "paused"),
        ("settings", "paused"),
    ] {
        let mut page = Page::new(at, show);
        for colour in ["rgb(128, 128, 128)", "rgb(110, 116, 124)"] {
            let drawn = page.draw(Some(sheet(colour)));
            let faint = faint(&drawn, None, 1.7);
            lost.extend(faint.iter().map(|f| format!("{at} {show} {colour}: {f}")));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// The same plugin over the dark look: its pale words read on the page, but
/// not on what is light there, the Play button and the explicit badge.
#[test]
fn a_colour_for_every_word_is_left_out_on_light_buttons() {
    let mut lost = Vec::new();
    for (at, show) in [
        ("home", "paused"),
        ("album:alb0", "paused,queue"),
        ("album:alb0", "paused,row-menu"),
        ("playlist:pl1", "paused"),
        ("playlist:pl1", "scrolled-far"),
        ("artist:art0", "paused"),
        ("liked", "paused,lyrics"),
        ("explore", "paused"),
        ("my-activity", "paused"),
        ("feed", "paused"),
        ("uploads", "paused"),
        ("studio", "paused"),
        ("plugins", "paused"),
        ("settings", "paused"),
        ("home", "search"),
        ("home", "create"),
        ("home", "edit"),
        ("home", "update-dialog"),
        ("home", "permission-credentials"),
        ("home", "shortcuts"),
        ("home", "eq"),
    ] {
        let mut page = Page::new(at, show);
        let quiet = page.quiet();
        assert_eq!(
            faint(&quiet, None, 2.0),
            Vec::<String>::new(),
            "{at} {show}"
        );
        for colour in ["rgb(211, 207, 204)", "rgb(255, 255, 255)"] {
            let drawn = page.draw(Some(every_word(colour, &quiet.tree)));
            let faint = faint(&drawn, None, 2.0);
            lost.extend(faint.iter().map(|f| format!("{at} {show} {colour}: {f}")));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}
