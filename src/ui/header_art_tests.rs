//! What lies behind a page's header under a native theme, whose page may be
//! a gradient or a picture.

use std::sync::Arc;

use egui::{Color32, Rect, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::{App, AppOptions};
use crate::native_theme::{self, BackgroundSpec, HeaderArtSpec, ThemeVariant, TitlesSpec};
use crate::ui::plugin_dom as pd;

pub(super) struct Page {
    pub(super) ctx: egui::Context,
    pub(super) app: App,
    root: std::path::PathBuf,
}

impl Drop for Page {
    fn drop(&mut self) {
        native_theme::clear();
        self.app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Page {
    /// The demo's `page` under a dark theme with a gradient for its page
    /// and `header_art`.
    fn new(page: &str, header_art: HeaderArtSpec) -> Self {
        Self::with_titles(page, header_art, TitlesSpec::default())
    }

    fn with_titles(page: &str, header_art: HeaderArtSpec, titles: TitlesSpec) -> Self {
        Self::with(
            page,
            ThemeVariant {
                background: BackgroundSpec::LinearGradient {
                    angle_deg: 180.0,
                    stops: vec![
                        (0.0, Color32::from_rgb(90, 20, 80)),
                        (1.0, Color32::from_rgb(20, 60, 110)),
                    ],
                    oklab: false,
                },
                header_art,
                titles,
                ..ThemeVariant::default()
            },
        )
    }

    /// The demo's `page` under the dark theme `variant`.
    pub(super) fn with(page: &str, variant: ThemeVariant) -> Self {
        let root = crate::paths::unique_test_dir("header-art");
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
        crate::demo::apply_flags(&mut app, Some(page), None);
        let resolved = native_theme::resolve_variant("test:page".into(), &variant, true, 1);
        app.palette = resolved.palette;
        native_theme::set(Some(Arc::new(resolved)));
        Self { ctx, app, root }
    }

    pub(super) fn shapes(&mut self) -> Vec<egui::epaint::ClippedShape> {
        self.shapes_in(vec2(2137.0, 1183.0))
    }

    pub(super) fn shapes_in(&mut self, window: egui::Vec2) -> Vec<egui::epaint::ClippedShape> {
        self.drawn(window, None)
    }

    /// With the pointer at `at`.
    pub(super) fn shapes_under(&mut self, at: egui::Pos2) -> Vec<egui::epaint::ClippedShape> {
        self.drawn(vec2(2137.0, 1183.0), Some(at))
    }

    fn drawn(
        &mut self,
        window: egui::Vec2,
        pointer: Option<egui::Pos2>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, window);
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let app = &mut self.app;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                    ..Default::default()
                },
                |ui| crate::ui::show(app, ui),
            );
            output.textures_delta.clear();
            shapes = output.shapes;
        }
        shapes
    }

    /// The colours painted down the page at `x`, a picture counted as white.
    fn down(&mut self, x: f32) -> Vec<(f32, Color32)> {
        let shapes = self.shapes();
        (0..150)
            .map(|i| 150.0 + 4.0 * i as f32)
            .map(|y| (y, pd::test_colour_at(&shapes, pos2(x, y), Color32::BLACK)))
            .collect()
    }
}

/// The words painted in `color`.
fn words_in(shape: &egui::Shape, color: Color32, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| words_in(s, color, out)),
        egui::Shape::Text(t) => {
            let painted = |c: Color32| {
                let own = if c == Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    c
                };
                t.override_text_color.unwrap_or(own)
            };
            if t.galley
                .job
                .sections
                .iter()
                .any(|s| painted(s.format.color) == color)
            {
                out.push(t.galley.text().to_string());
            }
        }
        _ => {}
    }
}

/// A theme may write its titles in another colour than its other words.
#[test]
fn titles_take_the_colour_a_theme_has_for_them() {
    let [page, header, artist, section] = [
        Color32::from_rgb(255, 230, 90),
        Color32::from_rgb(120, 255, 150),
        Color32::from_rgb(255, 170, 240),
        Color32::from_rgb(140, 220, 255),
    ];
    let titles = TitlesSpec {
        page: Some(page),
        header: Some(header),
        artist: Some(artist),
        section: Some(section),
    };
    let words = |at: &str, color: Color32| {
        let mut page = Page::with_titles(at, HeaderArtSpec::default(), titles);
        let mut out = Vec::new();
        for s in page.shapes() {
            words_in(&s.shape, color, &mut out);
        }
        out
    };
    let album = words("album:alb0", header);
    let name = words("artist:art0", artist);
    let settings = words("settings", page);
    let shelves = words("home", section);
    assert_eq!(album.len(), 1, "{album:?}");
    assert_eq!(name.len(), 1, "{name:?}");
    assert_eq!(settings, ["Settings"]);
    assert!(shelves.len() > 1, "{shelves:?}");
}

/// The biggest step from one colour to the next, and where.
fn biggest_step(down: &[(f32, Color32)]) -> (u8, f32) {
    down.windows(2)
        .map(|w| {
            let (a, b) = (w[0].1.to_array(), w[1].1.to_array());
            let step = a.iter().zip(b).map(|(a, b)| a.abs_diff(b)).max();
            (step.unwrap_or(0), w[1].0)
        })
        .max_by_key(|(step, _)| *step)
        .expect("colours")
}

/// TIDAL's header pictures end in its page's black. Over a page that is a
/// gradient or a picture that foot showed as a black band with a hard edge.
#[test]
fn an_albums_cover_fades_into_a_themes_page() {
    for page in ["album:alb0", "playlist:pl0"] {
        let down = header(page, HeaderArtSpec::default());
        assert!(down[0].1.r() < 200, "{page}: no picture at {:?}", down[0]);
        let (step, at) = biggest_step(&down);
        assert!(step <= 12, "{page}: an edge of {step} at {at}");
    }
}

/// The colours down `page`'s header under a theme with `art`.
fn header(page: &str, art: HeaderArtSpec) -> Vec<(f32, Color32)> {
    let mut page = Page::new(page, art);
    crate::ui::hold_cover_backdrop_for_test(&mut page.app, &page.ctx);
    page.down(1000.0)
}

/// A theme may take the cover away, leave out the veil over it, dim and
/// blur it, and let it reach down the page.
#[test]
fn a_theme_says_what_becomes_of_the_cover() {
    for page in ["album:alb0", "playlist:pl0"] {
        let none = header(
            page,
            HeaderArtSpec {
                hidden: true,
                ..HeaderArtSpec::default()
            },
        );
        assert!(
            none.iter().all(|(_, c)| *c == Color32::WHITE),
            "{page}: {none:?}"
        );
        let dim = header(
            page,
            HeaderArtSpec {
                plain: true,
                brightness: Some(0.4),
                blur_px: Some(10.0),
                ..HeaderArtSpec::default()
            },
        );
        // As dim at the top as further down: no veil.
        for y in [200.0, 300.0, 400.0] {
            let at = dim.iter().find(|(at, _)| *at >= y).expect("in the header");
            assert!(at.1.r().abs_diff(102) <= 3, "{page}: {at:?}");
        }
        let long = header(
            page,
            HeaderArtSpec {
                full_height: true,
                ..HeaderArtSpec::default()
            },
        );
        let at = long.iter().find(|(at, _)| *at >= 620.0).expect("below");
        assert!(at.1.r() < 230, "{page}: {at:?}");
    }
}

/// The artist's portrait and its blurred copies beside it fade out too,
/// where they ended in the theme's plain page colour.
#[test]
fn an_artists_portrait_fades_into_a_themes_page() {
    let mut page = Page::new("artist:art0", HeaderArtSpec::default());
    let url = page
        .app
        .artist_pages
        .get("art0")
        .and_then(|p| p.artist.get())
        .and_then(|a| pick_image(&a.images, page.app.art_px(575.0)))
        .expect("the demo artist has a portrait")
        .to_string();
    page.app.softened_covers.hold_wash_for_test(&page.ctx, &url);
    for x in [700.0, 1300.0] {
        let down = page.down(x);
        assert!(down[0].1.r() < 250, "no portrait at {x}: {:?}", down[0]);
        let (step, at) = biggest_step(&down);
        assert!(step <= 12, "an edge of {step} at {x}, {at}: {down:?}");
    }
}
