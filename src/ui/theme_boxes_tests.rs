//! The boxes a theme draws round the song list, the search field, the ends of
//! the player bar, the sidebar's entries, tiles and cards, painted in the
//! demo's window.

use std::sync::Arc;

use egui::{Color32, Rect, Shape, vec2};

use super::header_art_tests::Page;
use super::plugin_dom as pd;
use super::theme_boxes;
use crate::luna::dom::{DomOverlay, HostOverride, Style};
use crate::luna::dom_anchors::keys;
use crate::native_theme::boxes::{BoxSpec, BoxesSpec, EntriesSpec, LEAST};
use crate::native_theme::ramp::Ramp;
use crate::native_theme::resolve::{composite_over, contrast_ratio};
use crate::native_theme::{
    self, BackgroundSpec, RegionGlassSpec, RegionsSpec, ThemeVariant, schema::EdgeSpec,
};

const SONGS: Color32 = Color32::from_rgb(11, 22, 33);
const LINE: Color32 = Color32::from_rgb(210, 20, 30);
const FIELD: Color32 = Color32::from_rgb(250, 240, 200);
const TRACK: Color32 = Color32::from_rgb(33, 11, 22);
const BUTTONS: Color32 = Color32::from_rgb(22, 33, 11);

fn filled(fill: Color32) -> Option<BoxSpec> {
    Some(BoxSpec {
        fill: Some(fill),
        radius: Some(9.0),
        border: Some(EdgeSpec {
            width: 3.0,
            color: Color32::from_rgb(200, 200, 200),
            sides: 15,
        }),
        padding: [5.0; 4],
        ..BoxSpec::default()
    })
}

fn page(at: &str) -> Page {
    let boxes = BoxesSpec {
        songs: filled(SONGS),
        song_line: Some(EdgeSpec {
            width: 2.0,
            color: LINE,
            sides: 1,
        }),
        search: filled(FIELD),
        track: filled(TRACK),
        buttons: filled(BUTTONS),
        ..BoxesSpec::default()
    };
    Page::with(
        at,
        ThemeVariant {
            boxes,
            ..ThemeVariant::default()
        },
    )
}

/// A theme's tint covers the player bar as far as the song has played.
#[test]
fn the_played_part_of_the_bar_is_tinted() {
    let tint = Color32::from_rgba_unmultiplied(255, 40, 40, 20);
    let mut page = Page::with(
        "home",
        ThemeVariant {
            progress_tint: Some(tint),
            ..ThemeVariant::default()
        },
    );
    let now = page.app.now_playing().expect("a song");
    let mut ends = Vec::new();
    for at in [None, Some(0.5)] {
        page.app.seek_preview = at;
        let shapes = page.shapes();
        let of_bar =
            |s: &&egui::epaint::ClippedShape| matches!(&s.shape, Shape::Rect(r) if r.fill == tint);
        let bar = shapes.iter().find(of_bar).expect("a tint");
        ends.push(bar.clip_rect.width() / bar.shape.visual_bounding_rect().width());
    }
    let played = now.position_ms as f32 / now.duration_ms as f32;
    assert!((ends[0] - played).abs() < 0.02, "{ends:?}, {played}");
    assert!((ends[1] - 0.5).abs() < 0.01, "{ends:?}");
}

#[derive(Default)]
struct Painted {
    fills: Vec<(Rect, Color32)>,
    words: Vec<(Rect, Color32, String)>,
}

impl Painted {
    fn of(page: &mut Page) -> Self {
        Self::from(&page.shapes())
    }

    fn from(shapes: &[egui::epaint::ClippedShape]) -> Self {
        let mut out = Self::default();
        shapes.iter().for_each(|s| out.add(&s.shape));
        out
    }

    /// The colours of the words in `rect`.
    fn inks(&self, rect: Rect) -> Vec<Color32> {
        let hits = self
            .words
            .iter()
            .filter(|(at, ..)| rect.contains(at.center()));
        hits.map(|(_, c, _)| *c).collect()
    }

    fn add(&mut self, shape: &Shape) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| self.add(s)),
            Shape::Rect(r) => self.fills.push((r.rect, r.fill)),
            Shape::Text(t) => {
                let color = t.override_text_color.unwrap_or_else(|| {
                    let own = t.galley.job.sections.first().map(|s| s.format.color);
                    own.filter(|c| *c != Color32::PLACEHOLDER)
                        .unwrap_or(t.fallback_color)
                });
                let at = Rect::from_min_size(t.pos, t.galley.size());
                self.words.push((at, color, t.galley.text().to_string()));
            }
            _ => {}
        }
    }

    fn filled(&self, color: Color32) -> Vec<Rect> {
        let hits = self.fills.iter().filter(|(_, c)| *c == color);
        hits.map(|(r, _)| *r).collect()
    }
}

#[test]
fn a_themes_box_lies_round_the_songs_and_their_heading() {
    let got = Painted::of(&mut page("album:alb0"));
    let boxes = got.filled(SONGS);
    let lines = got.filled(LINE);
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    assert!(lines.len() > 3, "{lines:?}");
    let first = lines[0];
    assert!((first.height() - 2.0).abs() < 0.1, "{first:?}");
    // Its border and padding lie outside the songs, whose heading it holds.
    let room = vec2(8.0, 8.0);
    assert!((first.left() - boxes[0].left() - room.x).abs() < 1.0);
    assert!((boxes[0].right() - first.right() - room.x).abs() < 1.0);
    assert!(first.top() - boxes[0].top() > 30.0 + room.y, "{boxes:?}");
    assert!(lines.iter().all(|l| boxes[0].contains_rect(*l)));
}

/// Plugins look the list up in the page: it is there with the theme's box
/// round it, as large as that box.
#[test]
fn plugins_find_the_song_list_in_a_themes_box() {
    let mut page = page("album:alb0");
    pd::test_overlay(Some(DomOverlay::default()));
    pd::test_page_frame();
    let got = Painted::of(&mut page);
    let noted = pd::test_list_panel();
    pd::test_overlay(None);
    let [left, top, width, height] = noted.expect("the list is noted");
    let boxes = got.filled(SONGS);
    let at = Rect::from_min_size(egui::pos2(left, top), vec2(width, height));
    assert!((at.min - boxes[0].min).length() < 1.0, "{at:?} {boxes:?}");
    assert!((at.max - boxes[0].max).length() < 1.0, "{at:?} {boxes:?}");
}

#[test]
fn a_themes_search_field_has_words_that_read() {
    let got = Painted::of(&mut page("home"));
    let fields = got.filled(FIELD);
    assert_eq!(fields.len(), 1, "{fields:?}");
    let (_, color, text) = got
        .words
        .iter()
        .find(|(at, ..)| fields[0].contains(at.center()))
        .expect("the field's hint");
    let ratio = contrast_ratio(*color, FIELD);
    assert!(ratio >= 3.0, "{text:?} at {ratio}");
}

#[test]
fn a_themes_boxes_lie_round_the_playing_song_and_the_buttons() {
    let mut page = page("home");
    let song = page.app.now_playing_item().expect("the demo plays a song");
    let title = song.name().to_string();
    let got = Painted::of(&mut page);
    let track = got.filled(TRACK);
    let buttons = got.filled(BUTTONS);
    assert_eq!((track.len(), buttons.len()), (1, 1));
    let words = got
        .words
        .iter()
        .find(|(at, _, text)| *text == title && at.top() > 1000.0)
        .expect("the song's title in the player bar");
    // The border and the padding move the words in.
    assert!((words.0.left() - track[0].left() - 8.0).abs() < 1.0);
    assert!(track[0].contains_rect(words.0));
    assert!(buttons[0].left() > track[0].right() + 300.0);
}

/// What a plugin's own rules make of a part goes before the theme.
#[test]
fn a_plugins_box_replaces_the_themes() {
    let _page = page("home");
    let fill = |key: &str| pd::part_card(key).and_then(|l| l.fill);
    assert_eq!(fill(keys::TRACK_CONTENT), Some(TRACK));
    let mut overlay = DomOverlay::default();
    overlay.hosts.insert(
        keys::TRACK_CONTENT.into(),
        HostOverride {
            style: Style {
                background_color: Some("rgb(1, 2, 3)".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        },
    );
    pd::test_overlay(Some(overlay));
    let both = (fill(keys::TRACK_CONTENT), fill(keys::UTILITY_BUTTONS));
    pd::test_overlay(None);
    let own = Color32::from_rgb(1, 2, 3);
    assert_eq!(both, (Some(own), Some(BUTTONS)));
}

fn plain(fill: Color32, ink: Color32) -> BoxSpec {
    BoxSpec {
        fill: Some(fill),
        ink: Some(ink),
        radius: Some(20.0),
        ..BoxSpec::default()
    }
}

/// A theme's pills in the sidebar: each entry in its own, further apart, one
/// for the open page and one under the pointer.
#[test]
fn a_themes_pills_are_the_sidebars_entries() {
    const IDLE: Color32 = Color32::from_rgb(61, 21, 41);
    const LIT: Color32 = Color32::from_rgb(121, 41, 81);
    const OPEN: Color32 = Color32::from_rgb(241, 161, 221);
    let entries = EntriesSpec {
        idle: plain(IDLE, Color32::from_rgb(250, 230, 240)),
        hover: plain(LIT, Color32::WHITE),
        open: plain(OPEN, Color32::BLACK),
        gap: 8.0,
    };
    let boxes = BoxesSpec {
        entries: Some(entries),
        ..BoxesSpec::default()
    };
    let mut page = Page::with(
        "home",
        ThemeVariant {
            boxes,
            ..ThemeVariant::default()
        },
    );
    let got = Painted::of(&mut page);
    let (open, idle) = (got.filled(OPEN), got.filled(IDLE));
    assert_eq!((open.len(), idle.len()), (1, 4), "{open:?} {idle:?}");
    let mut last = open[0];
    for pill in &idle {
        assert_eq!(pill.size(), vec2(208.0, 40.0));
        assert_eq!(pill.top() - last.top(), 48.0);
        last = *pill;
    }
    assert_eq!(got.inks(open[0]), [Color32::BLACK]);
    assert_eq!(got.inks(idle[1]), [Color32::from_rgb(250, 230, 240)]);
    let got = Painted::from(&page.shapes_under(idle[1].center()));
    assert_eq!(got.filled(LIT), [idle[1]]);
    assert_eq!(got.inks(idle[1]), [Color32::WHITE]);
    // The narrowed sidebar has the same.
    page.app.settings.sidebar_visible = false;
    let got = Painted::of(&mut page);
    let (open, idle) = (got.filled(OPEN), got.filled(IDLE));
    assert_eq!((open.len(), idle.len()), (1, 4), "{open:?} {idle:?}");
    assert_eq!(idle[0].top() - open[0].top(), 48.0);
}

#[test]
fn a_tiles_gradient_runs_across_it() {
    let (from, to) = (
        Color32::from_rgb(200, 20, 90),
        Color32::from_rgb(20, 60, 200),
    );
    let ramp = Ramp {
        angle: 90.0,
        colors: std::array::from_fn(|i| from.lerp_to_gamma(to, i as f32 / 5.0)),
    };
    let tile = BoxSpec {
        ramp: Some(ramp),
        ..plain(from.lerp_to_gamma(to, 0.5), Color32::WHITE)
    };
    let boxes = BoxesSpec {
        tiles: Some(tile),
        ..BoxesSpec::default()
    };
    let mut page = Page::with(
        "home",
        ThemeVariant {
            boxes,
            ..ThemeVariant::default()
        },
    );
    let shapes = page.shapes();
    let tiles: Vec<Rect> = shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Mesh(m) => Some(m.calc_bounds()),
            _ => None,
        })
        .filter(|r| r.width() > 200.0 && (50.0..80.0).contains(&r.height()))
        .collect();
    assert!(tiles.len() >= 3, "{tiles:?}");
    let at = |x: f32| {
        let under =
            pd::test_colour_at(&shapes, egui::pos2(x, tiles[0].top() + 3.0), Color32::BLACK);
        [under.r(), under.g(), under.b()].map(i32::from)
    };
    let close = |got: [i32; 3], want: Color32| {
        let want = [want.r(), want.g(), want.b()].map(i32::from);
        got.iter().zip(want).all(|(a, b)| (a - b).abs() < 25)
    };
    assert!(
        close(at(tiles[0].left() + 12.0), from),
        "{:?}",
        at(tiles[0].left() + 12.0)
    );
    assert!(
        close(at(tiles[0].right() - 12.0), to),
        "{:?}",
        at(tiles[0].right() - 12.0)
    );
}

#[test]
fn a_song_lights_up_in_its_themes_colour() {
    const LIT: Color32 = Color32::from_rgb(91, 11, 61);
    let mut page = page("album:alb0");
    let rows = Painted::of(&mut page).filled(LINE);
    drop(page);
    let boxes = BoxesSpec {
        song_hover: Some(plain(LIT, Color32::WHITE)),
        ..BoxesSpec::default()
    };
    let mut page = Page::with(
        "album:alb0",
        ThemeVariant {
            boxes,
            ..ThemeVariant::default()
        },
    );
    assert!(Painted::of(&mut page).filled(LIT).is_empty());
    let at = rows[2].center() + vec2(0.0, 20.0);
    let lit = Painted::from(&page.shapes_under(at)).filled(LIT);
    assert_eq!(lit.len(), 1, "{lit:?}");
    assert!(lit[0].contains(at));
}

#[test]
fn a_card_lights_up_with_words_that_read_on_it() {
    const REST: Color32 = Color32::from_rgb(31, 21, 71);
    const LIT: Color32 = Color32::from_rgb(201, 191, 251);
    let card = RegionGlassSpec {
        fill: Some(REST),
        opacity: 1.0,
        ..RegionGlassSpec::default()
    };
    let boxes = BoxesSpec {
        card_hover: Some(plain(LIT, Color32::from_rgb(40, 20, 60))),
        ..BoxesSpec::default()
    };
    let mut page = Page::with(
        "home",
        ThemeVariant {
            boxes,
            regions: RegionsSpec {
                cards: card,
                ..RegionsSpec::default()
            },
            ..ThemeVariant::default()
        },
    );
    let rest = Painted::of(&mut page);
    let cards = rest.filled(REST);
    let card = cards.iter().find(|c| rest.inks(**c).len() == 2);
    let card = *card.expect("a card with a title and a second line");
    let got = Painted::from(&page.shapes_under(card.center()));
    assert_eq!(got.filled(LIT), [card]);
    let inks = got.inks(card);
    assert!(inks.len() >= 2, "{inks:?}");
    for ink in inks {
        let shown = LIT.blend(ink);
        assert!(contrast_ratio(shown, LIT) >= 3.0, "{ink:?}");
    }
}

#[test]
fn over_view_fades_light_ramp_stops_and_skips_clone_when_readable() {
    struct Clean;
    impl Drop for Clean {
        fn drop(&mut self) {
            native_theme::clear();
        }
    }
    let _clean = Clean;
    const LIGHT_A: Color32 = Color32::from_rgb(245, 235, 250);
    const LIGHT_B: Color32 = Color32::from_rgb(225, 240, 255);
    let light_ramp = Ramp {
        angle: 90.0,
        colors: std::array::from_fn(|i| LIGHT_A.lerp_to_gamma(LIGHT_B, i as f32 / 5.0)),
    };
    let variant = ThemeVariant {
        background: BackgroundSpec::Solid(Color32::from_rgb(240, 240, 244)),
        boxes: BoxesSpec {
            track: Some(BoxSpec {
                ramp: Some(light_ramp),
                ..BoxSpec::default()
            }),
            ..BoxesSpec::default()
        },
        ..ThemeVariant::default()
    };
    let resolved = native_theme::resolve_variant("test:over-view-ramp".into(), &variant, false, 1);
    native_theme::set(Some(Arc::new(resolved)));
    let card = theme_boxes::of(keys::TRACK_CONTENT).expect("track box");
    assert!(card.fill.is_none());
    assert!(card.ramp.is_some());
    let ground = Color32::from_gray(70);
    let faded = theme_boxes::over_view(
        Arc::clone(&card),
        keys::TRACK_CONTENT,
        (Color32::WHITE, ground),
        1.0,
    );
    let ramp = faded.ramp.as_ref().expect("faded ramp");
    for &(_, stop) in &ramp.stops {
        assert!(stop.a() < 255, "light ramp stop must fade: {stop:?}");
        let shown = composite_over(stop, ground);
        assert!(
            contrast_ratio(composite_over(Color32::WHITE, shown), shown) >= LEAST,
            "white ink must read over faded ramp stop {stop:?} -> {shown:?}"
        );
    }
    let half = theme_boxes::over_view(
        Arc::clone(&card),
        keys::TRACK_CONTENT,
        (Color32::WHITE, ground),
        0.5,
    );
    let full_a = faded.ramp.as_ref().unwrap().stops[0].1.a();
    let half_a = half.ramp.as_ref().unwrap().stops[0].1.a();
    assert!(
        half_a > full_a && half_a < 255,
        "half={half_a}, full={full_a}"
    );

    // A dark card already readable at share == 1.0 returns the same Arc without cloning.
    let dark_ramp = Ramp {
        angle: 90.0,
        colors: [Color32::from_rgb(18, 20, 32); 6],
    };
    let dark_variant = ThemeVariant {
        boxes: BoxesSpec {
            track: Some(BoxSpec {
                fill: Some(Color32::from_rgb(18, 20, 32)),
                ramp: Some(dark_ramp),
                ..BoxSpec::default()
            }),
            ..BoxesSpec::default()
        },
        ..ThemeVariant::default()
    };
    let resolved =
        native_theme::resolve_variant("test:over-view-dark".into(), &dark_variant, true, 2);
    native_theme::set(Some(Arc::new(resolved)));
    let card = theme_boxes::of(keys::TRACK_CONTENT).expect("dark track box");
    let same = theme_boxes::over_view(
        Arc::clone(&card),
        keys::TRACK_CONTENT,
        (Color32::WHITE, ground),
        1.0,
    );
    assert!(
        Arc::ptr_eq(&card, &same),
        "readable card must return original Arc without cloning"
    );
}

#[test]
fn glass_card_keeps_resting_ink_when_gpu_backdrop_is_unavailable() {
    let _no_gpu = super::backdrop::force(false);
    const REST: Color32 = Color32::from_rgb(24, 20, 48);
    const LIT: Color32 = Color32::from_rgb(235, 232, 248);
    let card = RegionGlassSpec {
        fill: Some(REST),
        opacity: 0.7,
        blur_px: 12.0,
        ..RegionGlassSpec::default()
    };
    let boxes = BoxesSpec {
        card_hover: Some(plain(LIT, Color32::BLACK)),
        ..BoxesSpec::default()
    };
    let mut page = Page::with(
        "home",
        ThemeVariant {
            boxes,
            regions: RegionsSpec {
                cards: card,
                ..RegionsSpec::default()
            },
            ..ThemeVariant::default()
        },
    );
    let rest = Painted::of(&mut page);
    let card_rect = rest
        .fills
        .iter()
        .find_map(|(r, c)| {
            ((120.0..320.0).contains(&r.width())
                && (160.0..380.0).contains(&r.height())
                && c.a() >= 235
                && c.r() < 80
                && rest.inks(*r).len() == 2)
                .then_some(*r)
        })
        .expect("resting dark glass card");
    let got = Painted::from(&page.shapes_under(card_rect.center()));
    assert!(
        got.filled(LIT).is_empty(),
        "without GPU backdrop, glass card hover fill is skipped"
    );
    let inks = got.inks(card_rect);
    assert!(inks.len() >= 2, "{inks:?}");
    for ink in inks {
        let shown = composite_over(ink, REST);
        assert!(
            contrast_ratio(shown, REST) >= 3.0,
            "hovered card ink {ink:?} must stay readable on dark resting card {REST:?}"
        );
    }
}

#[test]
fn song_hover_box_does_not_stack_default_hover_wash() {
    const LIT: Color32 = Color32::from_rgb(91, 11, 61);
    let mut p = page("album:alb0");
    let rows = Painted::of(&mut p).filled(LINE);
    drop(p);
    let boxes = BoxesSpec {
        song_hover: Some(plain(LIT, Color32::WHITE)),
        ..BoxesSpec::default()
    };
    let mut p = Page::with(
        "album:alb0",
        ThemeVariant {
            boxes,
            ..ThemeVariant::default()
        },
    );
    let at = rows[2].center() + vec2(0.0, 20.0);
    let got = Painted::from(&p.shapes_under(at));
    let lit = got.filled(LIT);
    assert_eq!(lit.len(), 1, "{lit:?}");
    let same_rect_fills: Vec<Color32> = got
        .fills
        .iter()
        .filter(|(r, c)| *r == lit[0] && c.a() > 0)
        .map(|(_, c)| *c)
        .collect();
    assert_eq!(
        same_rect_fills,
        vec![LIT],
        "hovered row with boxes.song_hover must not double-paint default hover wash"
    );
}

#[test]
fn menu_box_fades_solid_fallback_and_draws_unsaid_menu_border() {
    struct Clean;
    impl Drop for Clean {
        fn drop(&mut self) {
            native_theme::clear();
        }
    }
    let _clean = Clean;
    let _no_gpu = super::backdrop::force(false);
    let ramp = Ramp {
        angle: 90.0,
        colors: [Color32::from_rgb(230, 232, 240); 6],
    };
    let light_glass_menu = RegionGlassSpec {
        fill: Some(Color32::from_rgb(245, 245, 248)),
        opacity: 0.7,
        blur_px: 14.0,
        ..RegionGlassSpec::default()
    };
    let variant = ThemeVariant {
        background: BackgroundSpec::Solid(Color32::from_rgb(248, 248, 250)),
        regions: RegionsSpec {
            menu: light_glass_menu,
            ..RegionsSpec::default()
        },
        boxes: BoxesSpec {
            menu: Some(ramp),
            ..BoxesSpec::default()
        },
        ..ThemeVariant::default()
    };
    let nt = native_theme::resolve_variant("test:menu-fade".into(), &variant, false, 1);
    let rect = Rect::from_min_size(egui::pos2(20.0, 20.0), vec2(200.0, 120.0));
    let corners = egui::CornerRadius::same(10);
    let shapes = theme_boxes::test_menu_box(&nt, rect, corners, 0.5);

    let expected_solid = nt
        .ink_of(native_theme::RegionKind::Menu)
        .shown
        .gamma_multiply(0.5);
    let has_faded_solid = shapes.iter().any(|s| {
        matches!(
            s,
            Shape::Rect(r) if r.rect == rect && r.blur_width == 0.0 && r.fill == expected_solid
        )
    });
    assert!(
        has_faded_solid,
        "solid fallback fill must be scaled by opacity ({expected_solid:?}): {shapes:?}"
    );

    let expected_border = nt
        .palette_on(native_theme::RegionKind::Menu, &nt.palette, None)
        .menu_border();
    assert!(expected_border.width > 0.0 && expected_border.color.a() > 0);
    let expected_stroke_color = expected_border.color.gamma_multiply(0.5);
    let has_unsaid_border = shapes.iter().any(|s| {
        matches!(
            s,
            Shape::Rect(r)
                if r.rect == rect
                    && r.stroke.width == expected_border.width
                    && r.stroke.color == expected_stroke_color
        )
    });
    assert!(
        has_unsaid_border,
        "RegionEdge::Unsaid menu must draw menu_border scaled by opacity ({expected_stroke_color:?})"
    );
}

#[test]
fn player_bar_paints_edge_after_progress_tint_and_honors_sides_without_fill() {
    use crate::native_theme::schema::{BorderStyle, EdgesSpec};
    let tint = Color32::from_rgba_unmultiplied(255, 40, 40, 60);
    const EDGE: Color32 = Color32::from_rgb(16, 206, 216);

    fn flatten(shape: &Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
            other => out.push(other.clone()),
        }
    }

    let border = BorderStyle::Accent {
        width: 2.0,
        color: Some(EDGE),
    };
    let mut p = Page::with(
        "home",
        ThemeVariant {
            border,
            progress_tint: Some(tint),
            regions: RegionsSpec {
                player_bar: RegionGlassSpec {
                    fill: Some(Color32::from_rgb(20, 20, 28)),
                    opacity: 1.0,
                    ..RegionGlassSpec::default()
                },
                ..RegionsSpec::default()
            },
            edges: Some(EdgesSpec {
                style: border,
                player_bar: Some(EdgeSpec {
                    width: 2.0,
                    color: EDGE,
                    sides: 15,
                }),
                ..EdgesSpec::default()
            }),
            ..ThemeVariant::default()
        },
    );
    p.app.seek_preview = Some(0.5);
    let shapes = p.shapes();
    let mut flat = Vec::new();
    for s in &shapes {
        flatten(&s.shape, &mut flat);
    }
    let tint_idx = flat
        .iter()
        .position(|s| matches!(s, Shape::Rect(r) if r.fill == tint))
        .expect("progress_tint rect");
    let edge_idx = flat
        .iter()
        .position(|s| {
            matches!(
                s,
                Shape::Rect(r)
                    if r.stroke.color == EDGE && r.rect.top() > 1000.0 && r.rect.width() > 600.0
            )
        })
        .expect("player bar border");
    assert!(
        edge_idx > tint_idx,
        "player bar border (idx {edge_idx}) must paint after progress_tint (idx {tint_idx})"
    );
    drop(p);

    // Docked player bar with `!has_fill` still honors `border.sides` (bottom-only `sides = 4`).
    let mut p = Page::with(
        "home",
        ThemeVariant {
            border,
            regions: RegionsSpec {
                player_bar: RegionGlassSpec::default(),
                ..RegionsSpec::default()
            },
            edges: Some(EdgesSpec {
                style: border,
                player_bar: Some(EdgeSpec {
                    width: 2.0,
                    color: EDGE,
                    sides: 4,
                }),
                ..EdgesSpec::default()
            }),
            ..ThemeVariant::default()
        },
    );
    let mut lines = Vec::new();
    for s in &p.shapes() {
        super::theme_edges_tests::lines(&s.shape, &mut lines);
    }
    let bar_edges: Vec<Rect> = lines
        .into_iter()
        .filter(|(r, c)| *c == EDGE && r.top() > 1000.0 && r.width() > 600.0)
        .map(|(r, _)| r)
        .collect();
    assert!(
        !bar_edges.is_empty(),
        "bottom-only player bar border must be painted when !has_fill"
    );
    assert!(
        bar_edges.iter().all(|r| r.top() > 1170.0),
        "bottom-only border (sides=4) must sit at bar bottom, not top hline: {bar_edges:?}"
    );
}

#[test]
fn animated_entry_and_card_gradients_bypass_mesh_cache() {
    struct Clean;
    impl Drop for Clean {
        fn drop(&mut self) {
            native_theme::clear();
            super::theme_gradient::clear_mesh_cache();
        }
    }
    let _clean = Clean;
    super::theme_gradient::clear_mesh_cache();
    let (from, to) = (
        Color32::from_rgb(200, 20, 90),
        Color32::from_rgb(20, 60, 200),
    );
    let ramp_a = Ramp {
        angle: 90.0,
        colors: std::array::from_fn(|i| from.lerp_to_gamma(to, i as f32 / 5.0)),
    };
    let ramp_b = Ramp {
        angle: 90.0,
        colors: std::array::from_fn(|i| to.lerp_to_gamma(from, i as f32 / 5.0)),
    };
    let entries = EntriesSpec {
        idle: BoxSpec {
            ramp: Some(ramp_a),
            ..plain(from, Color32::WHITE)
        },
        hover: BoxSpec {
            ramp: Some(ramp_b),
            ..plain(to, Color32::WHITE)
        },
        open: BoxSpec {
            ramp: Some(ramp_b),
            ..plain(to, Color32::WHITE)
        },
        gap: 4.0,
    };
    let card_hover = BoxSpec {
        ramp: Some(ramp_b),
        ..plain(to, Color32::WHITE)
    };
    let variant = ThemeVariant {
        boxes: BoxesSpec {
            entries: Some(entries),
            card_hover: Some(card_hover),
            ..BoxesSpec::default()
        },
        regions: RegionsSpec {
            cards: RegionGlassSpec {
                fill: Some(Color32::from_rgb(30, 30, 40)),
                opacity: 1.0,
                ..RegionGlassSpec::default()
            },
            ..RegionsSpec::default()
        },
        ..ThemeVariant::default()
    };
    let nt = Arc::new(native_theme::resolve_variant(
        "test:anim-cache".into(),
        &variant,
        true,
        1,
    ));
    native_theme::set(Some(Arc::clone(&nt)));

    let ctx = egui::Context::default();
    let rect = Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(200.0, 40.0));
    let corners = egui::CornerRadius::same(8);
    let sidebar_bg = nt.ink_of(native_theme::RegionKind::Sidebar).shown;

    let settled = theme_boxes::entry(&nt.palette, sidebar_bg, 0.0, 0.0).expect("entry");
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        settled.paint(ui, "sidebar-music", rect, corners);
    });
    out.textures_delta.clear();
    assert_eq!(super::theme_gradient::mesh_cache_len(), 1);

    for step in 1..20 {
        let t = step as f32 / 20.0;
        let moving_entry = theme_boxes::entry(&nt.palette, sidebar_bg, t, 0.0).expect("entry");
        let moving_card = theme_boxes::Card::with_lit_for_test(t);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            moving_entry.paint(ui, "sidebar-music", rect, corners);
            theme_boxes::paint_card(ui, rect, &nt, Some(moving_card));
        });
        out.textures_delta.clear();
    }
    assert_eq!(
        super::theme_gradient::mesh_cache_len(),
        1,
        "animated entry/card gradients must bypass ANGLED_MESH_CACHE"
    );
}
