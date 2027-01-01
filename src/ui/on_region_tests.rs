//! Every word in the window reads on what it lies on, whatever colours a
//! theme gives the window's regions.

use std::sync::Arc;

use egui::epaint::ClippedShape;
use egui::{Color32, Rect, pos2, vec2};

use crate::app::App;
use crate::model::NowPlayingTab;
use crate::native_theme::{
    self, BackgroundSpec, PaletteSpec, RegionGlassSpec, RegionsSpec, ThemeVariant,
};
use crate::theme::Palette;
use crate::ui::header_art_tests::Page;
use crate::ui::{plugin_dom as pd, widgets};

/// The regions of `variant` in `fill`, against its page.
fn with_regions(page: Color32, text: Color32, fill: Color32) -> ThemeVariant {
    let region = || RegionGlassSpec {
        fill: Some(fill),
        opacity: 1.0,
        ..RegionGlassSpec::default()
    };
    ThemeVariant {
        palette: PaletteSpec {
            window: Some(page),
            text: Some(text),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(page),
        regions: RegionsSpec {
            sidebar: region(),
            topbar: region(),
            titlebar: region(),
            player_bar: region(),
            queue: region(),
            menu: region(),
            dialog: Some(region()),
            cards: region(),
        },
        ..ThemeVariant::default()
    }
}

fn wear(app: &mut App, variant: &ThemeVariant, dark: bool) {
    let look = native_theme::resolve_variant("test:regions".into(), variant, dark, 7);
    app.palette = look.palette;
    app.settings.theme = if dark {
        crate::settings::ThemeChoice::Dark
    } else {
        crate::settings::ThemeChoice::Light
    };
    native_theme::set(Some(Arc::new(look)));
}

pub(super) struct Word {
    pub text: String,
    pub at: Rect,
    pub contrast: f32,
    pub ink: Color32,
    pub under: Color32,
}

fn texts(shape: &egui::Shape, out: &mut Vec<(String, Rect, Color32)>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
        egui::Shape::Text(t) => {
            let own = |c: Color32| {
                if c == Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    c
                }
            };
            let words = t.galley.text();
            for s in &t.galley.job.sections {
                let range = s.byte_range.start.0..s.byte_range.end.0;
                let part = words.get(range).unwrap_or_default().trim();
                if part.is_empty() {
                    continue;
                }
                let ink = t.override_text_color.unwrap_or(own(s.format.color));
                let ink = ink.gamma_multiply(t.opacity_factor);
                out.push((part.to_string(), t.visual_bounding_rect(), ink));
            }
        }
        _ => {}
    }
}

/// The words that can be seen in `shapes`, with their contrast on what is
/// painted under them.
pub(super) fn words(shapes: &[ClippedShape]) -> Vec<Word> {
    let mut out = Vec::new();
    for (i, clipped) in shapes.iter().enumerate() {
        let mut found = Vec::new();
        texts(&clipped.shape, &mut found);
        for (text, rect, ink) in found {
            let at = rect.intersect(clipped.clip_rect);
            // Words fading out, and what is outside the window's part.
            if ink.a() < 30 || at.width() < 4.0 || at.height() < 4.0 {
                continue;
            }
            let p = at.center();
            // Words under a panel, a menu or a dialog's shade.
            let over = pd::test_colour_at(&shapes[i + 1..], p, Color32::TRANSPARENT);
            if over.a() > 0 {
                continue;
            }
            let under = pd::test_colour_at(&shapes[..=i], p, Color32::BLACK);
            let shown = under.blend(ink);
            out.push(Word {
                contrast: pd::contrast(shown, under),
                text,
                at,
                ink: shown,
                under,
            });
        }
    }
    out
}

/// What of the window cannot be read, where `least` is the contrast it takes.
fn unread(page: &mut Page, least: f32) -> Vec<String> {
    let shapes = page.shapes();
    let all = words(&shapes);
    assert!(all.len() > 5, "{} words", all.len());
    all.iter()
        .filter(|w| w.contrast < least)
        .map(|w| {
            format!(
                "{:.2} {:?} at {:.0},{:.0}: {:?} on {:?}",
                w.contrast,
                w.text.chars().take(30).collect::<String>(),
                w.at.left(),
                w.at.top(),
                w.ink,
                w.under
            )
        })
        .collect()
}

const LIGHT: Color32 = Color32::from_rgb(0xf2, 0xf0, 0xec);
const DARK: Color32 = Color32::from_rgb(0x16, 0x18, 0x1c);

#[test]
fn words_read_on_regions_of_the_other_lightness() {
    let looks = [
        (true, with_regions(DARK, Color32::WHITE, LIGHT)),
        (
            false,
            with_regions(LIGHT, Color32::from_rgb(20, 20, 24), DARK),
        ),
    ];
    let mut missed = Vec::new();
    for (dark, look) in &looks {
        for (page, show) in [
            ("home", ""),
            ("home", "queue"),
            ("home", "lyrics"),
            ("home", "search"),
            ("home", "search-recent"),
            ("home", "shortcuts"),
            ("home", "create"),
            ("home", "update-dialog"),
            ("home", "permission-credentials"),
            ("home", "program-prompt"),
            ("home", "theme-studio"),
            ("home", "toast"),
            ("home", "eq"),
            ("album:alb0", ""),
            ("album:alb0", "row-menu"),
            ("playlist:pl1", "scrolled-far"),
            ("artist:art0", ""),
            ("artist:art0", "scrolled-far"),
            ("settings", ""),
            ("plugins", ""),
        ] {
            let mut shown = Page::with(page, look.clone());
            wear(&mut shown.app, look, *dark);
            if show == "toast" {
                shown.app.toast("Playlist created");
            } else {
                crate::demo::apply_flags(&mut shown.app, None, Some(show));
            }
            let side = if *dark { "dark" } else { "light" };
            missed.extend(
                unread(&mut shown, 2.0)
                    .into_iter()
                    .map(|w| format!("{side} {page} {show}: {w}")),
            );
        }
    }
    assert!(missed.is_empty(), "{}\n{}", missed.len(), missed.join("\n"));
}

/// The now-playing view's words are white on TIDAL's dark backdrop. "Theme"
/// in Customize gives the view a theme's page, which may be light.
#[test]
fn now_playing_words_read_on_a_themes_light_page() {
    let page = Color32::from_rgb(244, 238, 230);
    let look = ThemeVariant {
        palette: PaletteSpec {
            window: Some(page),
            text: Some(Color32::from_rgb(40, 30, 20)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(page),
        override_now_playing_bg: true,
        ..ThemeVariant::default()
    };
    // A theme of glass alone (Blur) has no page colour of its own.
    let glass = ThemeVariant {
        background: BackgroundSpec::Solid(Color32::TRANSPARENT),
        override_now_playing_bg: true,
        ..ThemeVariant::default()
    };
    let mut missed = Vec::new();
    // The first and last of the lyrics fade out, the more the closer to the
    // edge, and where that falls differs with the height macOS leaves for its
    // traffic lights. White words here would still be under 1.2. The radio
    // cards' white words lie on their art, a light placeholder in a test.
    for (tab, least) in [
        (None, 2.5),
        (Some(NowPlayingTab::SimilarTracks), 2.2),
        (Some(NowPlayingTab::Credits), 2.5),
        (Some(NowPlayingTab::Lyrics), 1.2),
    ] {
        for (name, look) in [("page", &look), ("glass", &glass)] {
            let mut shown = Page::with("home", look.clone());
            wear(&mut shown.app, look, false);
            crate::demo::apply_flags(&mut shown.app, None, Some("lyrics"));
            shown.app.show_lyrics_panel = false;
            shown.app.now_playing_view = true;
            shown.app.now_playing_tab = tab;
            let unread = unread(&mut shown, least);
            missed.extend(unread.into_iter().map(|w| format!("{name} {tab:?}: {w}")));
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

/// A page colour with an alpha (typed in Customize as `#RRGGBBAA`) lies on
/// the look's own ground, as its words are chosen for, not on the window's
/// black.
#[test]
fn a_see_through_page_colour_lies_on_the_looks_ground() {
    let page = Color32::from_rgba_unmultiplied(255, 240, 220, 90);
    let look = ThemeVariant {
        palette: PaletteSpec {
            window: Some(page),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(page),
        ..ThemeVariant::default()
    };
    let mut shown = Page::with("home", look.clone());
    wear(&mut shown.app, &look, false);
    let missed = unread(&mut shown, 2.5);
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

/// The player bar's words are white on the darkened cover of the now-playing
/// view. A theme's light boxes round the bar's ends (17 community themes have
/// them) stayed as light there as under the bar's own dark words.
#[test]
fn a_light_bars_boxes_leave_the_now_playing_views_words_readable() {
    use crate::native_theme::boxes::{BoxSpec, BoxesSpec};
    let page = Color32::from_rgb(255, 214, 250);
    let mut look = with_regions(page, Color32::from_rgb(30, 20, 30), page);
    let around = Some(BoxSpec {
        fill: Some(Color32::from_rgba_unmultiplied(255, 251, 224, 170)),
        radius: Some(10.0),
        padding: [6.0; 4],
        ..BoxSpec::default()
    });
    look.boxes = BoxesSpec {
        track: around,
        buttons: around,
        ..BoxesSpec::default()
    };
    let fill = |shown: &mut Page| {
        let title = words(&shown.shapes())
            .into_iter()
            .filter(|w| w.at.top() > 1183.0 - 88.0)
            .min_by(|a, b| a.at.left().total_cmp(&b.at.left()))
            .expect("the song's title in the bar");
        title.under
    };
    let mut shown = Page::with("home", look.clone());
    wear(&mut shown.app, &look, false);
    crate::demo::apply_flags(&mut shown.app, None, Some("lyrics"));
    shown.app.show_lyrics_panel = false;
    let beside_page = fill(&mut shown);
    assert!(beside_page.r() > 240, "{beside_page:?}");
    shown.app.now_playing_view = true;
    let missed = unread(&mut shown, 2.9);
    assert!(missed.is_empty(), "{}", missed.join("\n"));
    let over_view = fill(&mut shown);
    assert!(over_view.r() > 20, "there is still a box: {over_view:?}");
}

/// The play queue floats over the now-playing view too. A light theme's glass
/// (29 community themes have a see-through one) let the view's dark cover
/// through under the panel's dark words.
#[test]
fn a_light_glass_queue_can_be_read_over_the_now_playing_view() {
    let (page, text) = (
        Color32::from_rgb(235, 235, 239),
        Color32::from_rgb(20, 20, 24),
    );
    let mut look = with_regions(page, text, page);
    look.regions.queue.opacity = 0.25;
    let title = |shown: &mut Page| {
        words(&shown.shapes())
            .into_iter()
            .find(|w| w.text == "Play queue")
            .expect("the panel's title")
    };
    let mut shown = Page::with("home", look.clone());
    wear(&mut shown.app, &look, false);
    crate::demo::apply_flags(&mut shown.app, None, Some("queue"));
    let beside_page = title(&mut shown);
    assert_eq!(beside_page.under, page);
    shown.app.now_playing_view = true;
    let missed = unread(&mut shown, 2.5);
    assert!(missed.is_empty(), "{}", missed.join("\n"));
    let over_view = title(&mut shown);
    assert!(over_view.under.r() > 120, "{:?}", over_view.under);
}

/// The played part of the seek bar is in the theme's colour for it, which on
/// a light bar is a dark one (17 community themes): over the now-playing
/// view it could not be told from the backdrop.
#[test]
fn a_light_bars_played_part_shows_over_the_now_playing_view() {
    let page = Color32::from_rgb(255, 214, 250);
    let mut look = with_regions(page, Color32::from_rgb(30, 20, 30), page);
    let played = Color32::from_rgb(3, 0, 18);
    look.progress = Some(played);
    let mut shown = Page::with("home", look.clone());
    wear(&mut shown.app, &look, false);
    crate::demo::apply_flags(&mut shown.app, None, Some("lyrics"));
    shown.app.show_lyrics_panel = false;
    shown.app.seek_preview = Some(0.9);
    // Down through the bar, left of its middle and clear of its buttons.
    let column = |shown: &mut Page| -> Vec<Color32> {
        let shapes = shown.shapes();
        let at = |y| pd::test_colour_at(&shapes, pos2(950.0, y as f32), Color32::BLACK);
        (1183 - 88..1183).map(at).collect()
    };
    assert!(column(&mut shown).contains(&played), "its own on its bar");
    shown.app.now_playing_view = true;
    let colours = column(&mut shown);
    let ground = colours[0];
    let most = colours.iter().map(|c| pd::contrast(*c, ground));
    let most = most.fold(1.0, f32::max);
    assert!(most >= 3.0, "{most} on {ground:?}");
}

/// Second lines are drawn in the theme's own colour for them, not in the
/// grey of TIDAL's own look.
#[test]
fn a_dark_themes_second_lines_have_its_colour() {
    let look = ThemeVariant {
        palette: PaletteSpec {
            window: Some(DARK),
            secondary: Some(Color32::from_rgb(200, 140, 255)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(DARK),
        ..ThemeVariant::default()
    };
    let grey = Color32::from_rgb(0xaf, 0xaf, 0xb6);
    let mut stock = Vec::new();
    for page in [
        "home",
        "search",
        "playlists",
        "videos",
        "uploads",
        "settings",
        "album:alb0",
    ] {
        let mut shown = Page::with(page, look.clone());
        shown.app.search.query = "electronic".into();
        let mut all = Vec::new();
        for s in shown.shapes() {
            texts(&s.shape, &mut all);
        }
        all.retain(|(_, _, ink)| *ink == grey);
        stock.extend(all.into_iter().map(|(t, _, _)| format!("{page}: {t}")));
    }
    assert!(stock.is_empty(), "{stock:?}");
}

/// Explore's pills run past their page. On a page of many colours the end of
/// the row was a block in the palette's one page colour.
#[test]
fn a_row_fades_into_what_its_page_shows() {
    let night = Color32::from_rgb(8, 10, 24);
    let look = ThemeVariant {
        palette: PaletteSpec {
            window: Some(night),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::LinearGradient {
            angle_deg: 90.0,
            stops: vec![(0.0, night), (1.0, Color32::from_rgb(40, 90, 200))],
            oklab: false,
        },
        ..ThemeVariant::default()
    };
    let mut page = Page::with("shelf:pages/explore", look);
    let shapes = page.shapes_in(vec2(1400.0, 900.0));
    let all = words(&shapes);
    let genre = all.iter().find(|w| w.text == "Hip-Hop");
    let y = genre.expect("Explore's first genre").at.center().y;
    // The last points of the row, and the page over them. Pictures count as
    // white here, a page of many colours too.
    let at = |x: i32, y: f32| pd::test_colour_at(&shapes, pos2(x as f32, y), Color32::BLACK);
    for x in 1340..1352 {
        assert_eq!(at(x, y - 32.0), Color32::WHITE);
        assert_eq!(at(x, y - 14.0), Color32::WHITE, "a block at {x}");
    }
    // The words there are fainter the closer they are to the end.
    let mut inks = Vec::new();
    for s in &shapes {
        let part = s.clip_rect;
        if part.width() < 8.0 && part.y_range().contains(y) {
            let mut all = Vec::new();
            texts(&s.shape, &mut all);
            let left = part.left() as i32;
            inks.extend(all.iter().map(|(_, _, ink)| (left, ink.a())));
        }
    }
    inks.sort_unstable();
    assert!(inks.len() > 10, "{inks:?}");
    let falls = |w: &[(i32, u8)]| w[1].1 <= w[0].1;
    assert!(inks.windows(2).all(falls), "{inks:?}");
}

/// The greys TIDAL lays on its black page are for that page. On a dark
/// theme's page the pills of Explore, Insights, uploads and My Activity had
/// them all the same.
#[test]
fn a_dark_themes_pills_are_not_in_tidals_greys() {
    let page = Color32::from_rgb(20, 44, 92);
    let look = ThemeVariant {
        palette: PaletteSpec {
            window: Some(page),
            surface: Some(Color32::from_rgb(30, 60, 120)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(page),
        ..ThemeVariant::default()
    };
    let greys = [
        Color32::from_gray(50),
        Color32::from_rgb(0x1b, 0x1b, 0x1e),
        Color32::from_rgb(0x1a, 0x1a, 0x1d),
        Color32::from_rgb(0x1c, 0x1c, 0x1e),
        Color32::from_rgb(0x18, 0x18, 0x1b),
        Color32::from_rgb(0x2b, 0x2b, 0x30),
    ];
    let mut stock = Vec::new();
    for page in ["shelf:pages/explore", "insights", "uploads", "my-activity"] {
        let mut shown = Page::with(page, look.clone());
        let mut fills = Vec::new();
        for s in shown.shapes_in(egui::vec2(1400.0, 2400.0)) {
            let mut all = Vec::new();
            rects(&s.shape, &mut all);
            fills.extend(all.iter().map(|r| r.fill));
            if let egui::Shape::Circle(c) = s.shape {
                fills.push(c.fill);
            }
        }
        assert!(fills.len() > 20, "{page}: {}", fills.len());
        let kept = greys.iter().filter(|g| fills.contains(g));
        stock.extend(kept.map(|g| format!("{page}: {g:?}")));
    }
    assert!(stock.is_empty(), "{stock:?}");
}

fn rects(shape: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| rects(s, out)),
        egui::Shape::Rect(r) => out.push(r.clone()),
        _ => {}
    }
}

/// The boxes of a menu and of the submenu opened out of it, and where their
/// rows are.
fn menu_and_submenu(palette: &Palette) -> Vec<egui::epaint::RectShape> {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    crate::theme::apply(&ctx, palette);
    let button = |pressed| egui::Event::PointerButton {
        pos: pos2(60.0, 60.0),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut boxes = Vec::new();
    for frame in 0..14 {
        let events = match frame {
            3 => vec![egui::Event::PointerMoved(pos2(60.0, 60.0))],
            4 => vec![button(true)],
            5 => vec![button(false)],
            _ => Vec::new(),
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0))),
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
                        crate::ui::menus::fixed_width(ui, 200.0);
                        widgets::menu_submenu(ui, palette, None, "Share", |ui| {
                            crate::ui::menus::fixed_width(ui, 200.0);
                            widgets::menu_item(ui, palette, None, "Copy link");
                        });
                        widgets::menu_item(ui, palette, None, "Remove");
                    });
            },
        );
        out.textures_delta.clear();
        boxes.clear();
        out.shapes.iter().for_each(|s| rects(&s.shape, &mut boxes));
    }
    let fill = widgets::menu_box(palette).fill;
    boxes.retain(|b| b.fill == fill && b.rect.width() > 150.0);
    boxes
}

/// TIDAL's submenu is the box its menu is: `#2d2d2d`, round by 12, no line.
#[test]
fn a_submenu_has_the_box_of_its_menu() {
    let boxes = menu_and_submenu(&Palette::dark());
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    assert_eq!(boxes[0].fill, Palette::TIDAL_MENU);
    let look = |b: &egui::epaint::RectShape| (b.corner_radius, b.stroke.width);
    assert_eq!(look(&boxes[1]), look(&boxes[0]));
    // One row of 28 and a menu of two rows, with the same room round them.
    let row = boxes[0].rect.height() - boxes[1].rect.height();
    let margin = widgets::menu_frame(&Palette::dark()).inner_margin.sum().y;
    assert_eq!(boxes[1].rect.height(), row + margin);

    let red = Color32::from_rgb(0x70, 0x10, 0x18);
    let look = with_regions(DARK, Color32::WHITE, red);
    let look = native_theme::resolve_variant("test:red".into(), &look, true, 1);
    let palette = look.palette;
    native_theme::set(Some(Arc::new(look)));
    let boxes = menu_and_submenu(&palette);
    native_theme::clear();
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    assert_eq!(boxes[1].fill, red);
}

/// A theme's scroll bars are of its width in dialogs too.
#[test]
fn a_dialog_keeps_a_themes_scroll_bars() {
    let mut shown = Page::with("home", ThemeVariant::default());
    crate::demo::apply_flags(&mut shown.app, None, Some("shortcuts"));
    shown.ctx.global_style_mut(|s| {
        s.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 13.0,
            ..egui::style::ScrollStyle::solid()
        };
    });
    let mut all = Vec::new();
    // Too low a window to show all of the dialog, which is in its middle.
    for s in shown.shapes_in(vec2(1300.0, 520.0)) {
        rects(&s.shape, &mut all);
    }
    let bar = |r: &egui::epaint::RectShape| {
        (12.0..=13.5).contains(&r.rect.width())
            && r.rect.height() > 40.0
            && (400.0..1250.0).contains(&r.rect.left())
    };
    assert!(all.iter().any(bar));
}
