use super::*;
use crate::native_theme::boxes::{BoxShadowSpec, BoxSpec, EntriesSpec};
use crate::native_theme::ramp::{Ramp, STEPS};
use crate::native_theme::resolve::{RegionKind, ResolvedTheme, resolve_variant};
use crate::native_theme::schema::{ButtonSpec, EdgeSpec, EdgesSpec, RegionGlassSpec};

const OLD: Color32 = Color32::from_rgb(0x90, 0x10, 0x68);
const NEW: Color32 = Color32::from_rgb(0x10, 0x30, 0x20);

fn shown(v: &ThemeVariant) -> ResolvedTheme {
    resolve_variant("t".into(), v, true, 1)
}

/// A theme that has every part in one colour of its own.
fn painted() -> ThemeVariant {
    let old = Some(OLD);
    let region = RegionGlassSpec {
        fill: old,
        ..RegionGlassSpec::default()
    };
    let edge = Some(EdgeSpec {
        width: 1.0,
        color: OLD,
        sides: 15,
    });
    let shadow = Some(BoxShadowSpec {
        blur: 9.0,
        color: Color32::from_rgba_unmultiplied(0x90, 0x10, 0x68, 77),
        ..BoxShadowSpec::default()
    });
    let one = BoxSpec {
        fill: Some(Color32::from_rgba_unmultiplied(0x90, 0x10, 0x68, 40)),
        ink: old,
        border: edge,
        shadow,
        glow: shadow,
        ..BoxSpec::default()
    };
    let part = Some(one);
    let ramp = Some(Ramp {
        angle: 90.0,
        colors: [OLD; STEPS],
    });
    let entry = BoxSpec {
        radius: Some(20.0),
        ..one
    };
    let border = BorderStyle::Accent {
        width: 1.0,
        color: old,
    };
    let mut v = ThemeVariant {
        palette: PaletteSpec {
            window: old,
            sidebar: old,
            main: old,
            panel: old,
            surface: old,
            surface_hover: old,
            surface_active: old,
            card: old,
            player_bar: old,
            overlay: old,
            text: old,
            secondary: old,
            dim: old,
            hairline: old,
            accent: old,
            playing_lossless: old,
            playing_max: old,
            danger: old,
        },
        background: BackgroundSpec::Solid(OLD),
        border,
        edges: Some(EdgesSpec {
            style: border,
            hairline: old,
            sidebar: edge,
            player_bar: edge,
            topbar: edge,
            queue: Some(EdgeSpec::default()),
            cards: edge,
            menu: edge,
        }),
        button: Some(ButtonSpec {
            fill: OLD,
            ink: OLD,
        }),
        progress: old,
        progress_tint: Some(Color32::from_rgba_unmultiplied(0x90, 0x10, 0x68, 20)),
        titles: TitlesSpec {
            page: old,
            header: old,
            artist: old,
            section: old,
        },
        boxes: BoxesSpec {
            border,
            hairline: old,
            songs: part,
            song_line: edge,
            search: part,
            track: part,
            buttons: part,
            tiles: Some(BoxSpec { ramp, ..one }),
            entries: Some(EntriesSpec {
                idle: entry,
                hover: entry,
                open: entry,
                gap: 8.0,
            }),
            song_hover: part,
            card_hover: Some(BoxSpec { ramp, ..one }),
            menu: ramp,
            ..BoxesSpec::default()
        },
        read_text: old,
        ..ThemeVariant::default()
    };
    v.scrollbar.thumb = old;
    v.scrollbar.thumb_hover = old;
    v.scrollbar.track = old;
    let r = &mut v.regions;
    for reg in [
        &mut r.sidebar,
        &mut r.player_bar,
        &mut r.topbar,
        &mut r.titlebar,
        &mut r.queue,
        &mut r.cards,
        &mut r.menu,
    ] {
        *reg = region;
    }
    r.dialog = Some(region);
    v
}

/// The parts of `v` still in the old colour.
fn left(v: &ThemeVariant) -> Vec<String> {
    fn walk(at: &serde_json::Value, path: &str, out: &mut Vec<String>) {
        match at {
            serde_json::Value::Object(m) => {
                m.iter()
                    .for_each(|(k, v)| walk(v, &format!("{path}.{k}"), out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, path, out)),
            serde_json::Value::String(s) if s.starts_with("#901068") => out.push(path.into()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&serde_json::to_value(v).unwrap(), "", &mut out);
    out
}

/// A palette picked as a whole leaves no colour of the theme it is laid over.
#[test]
fn a_whole_palette_leaves_nothing_of_the_old_one() {
    let before = painted();
    assert!(left(&before).len() > 50, "{:?}", left(&before));
    let line = Color32::from_rgb(0x43, 0x4c, 0x5e);
    let mut v = before;
    v.repaint(PaletteSpec {
        window: Some(NEW),
        panel: Some(NEW),
        surface: Some(NEW),
        overlay: Some(NEW),
        hairline: Some(line),
        accent: Some(Color32::from_rgb(0x88, 0xc0, 0xd0)),
        text: Some(Color32::from_rgb(0xec, 0xef, 0xf4)),
        ..PaletteSpec::default()
    });
    // The lines of single parts are recoloured as they are drawn.
    let rest: Vec<String> = left(&v)
        .into_iter()
        .filter(|p| !p.starts_with(".edges") && !p.starts_with(".boxes"))
        .collect();
    assert!(rest.is_empty(), "{rest:?}");
    let r = shown(&v);
    for kind in [RegionKind::Sidebar, RegionKind::Cards, RegionKind::Menu] {
        assert_eq!(r.border_of(kind).map(|b| b.color), Some(line), "{kind:?}");
    }
    assert!(r.border_of(RegionKind::Queue).is_none(), "it had none");
    assert_eq!(r.boxes.song_line.map(|e| e.color), Some(line));
    let old = |c: Color32| c.to_srgba_unmultiplied()[..3] == [0x90, 0x10, 0x68];
    for b in [
        r.boxes.songs,
        r.boxes.search,
        r.boxes.track,
        r.boxes.buttons,
    ] {
        let b = b.unwrap();
        assert_eq!(b.border.map(|e| e.color), Some(line));
        assert_eq!(b.fill.unwrap().a(), 40, "as see-through as before");
        let parts = [
            b.fill,
            b.ink,
            b.shadow.map(|s| s.color),
            b.glow.map(|s| s.color),
        ];
        assert!(!parts.into_iter().flatten().any(old), "{b:?}");
    }
    assert_eq!(r.boxes.tiles.unwrap().ramp, None);
    assert_eq!(r.boxes.menu, None);
    assert_eq!((v.boxes.song_hover, v.boxes.card_hover), (None, None));
    // The sidebar's entries keep the shape the theme gave them.
    let mut entries = v.boxes.entries.unwrap();
    assert_eq!(entries.gap, 8.0);
    for b in entries.each() {
        let shape = BoxSpec {
            radius: Some(20.0),
            ..BoxSpec::default()
        };
        assert_eq!(*b, shape);
    }
}

/// Behind a palette's page a gradient or a picture would be out of sight.
#[test]
fn a_whole_palette_keeps_the_pages_gradient_in_sight() {
    let stops = vec![(0.0, OLD), (1.0, Color32::BLACK)];
    let mut v = ThemeVariant {
        background: BackgroundSpec::LinearGradient {
            angle_deg: 180.0,
            stops,
            oklab: false,
        },
        ..painted()
    };
    let before = v.background.clone();
    v.repaint(PaletteSpec {
        window: Some(NEW),
        ..PaletteSpec::default()
    });
    assert_eq!(v.background, before);
    assert_eq!(shown(&v).main_fill.a(), 0);
}

/// One colour takes along what stands for it, and only that.
#[test]
fn a_picked_colour_takes_its_parts_along() {
    let own = Color32::from_rgb(1, 2, 3);
    let with = |change: fn(&mut ThemeVariant, Color32)| {
        let mut v = painted();
        // Parts in colours of their own.
        v.progress = Some(own);
        v.regions.cards.fill = Some(own);
        change(&mut v, NEW);
        v
    };
    let v = with(ThemeVariant::recolour_window);
    assert_eq!(v.palette.main, Some(NEW));
    assert_eq!(v.regions.titlebar.fill, Some(NEW));
    assert_eq!(shown(&v).main_fill, NEW);
    let v = with(ThemeVariant::recolour_surfaces);
    assert_eq!(v.regions.cards.fill, Some(NEW));
    let hover = shown(&v).palette.surface_hover;
    assert!(hover.g() > hover.r(), "a shade of the new one: {hover:?}");
    assert_eq!((v.boxes.song_hover, v.boxes.card_hover), (None, None));
    assert_eq!(v.boxes.tiles.unwrap().ramp, None);
    assert!(v.boxes.menu.is_some(), "menus are no surface");
    assert_eq!(v.boxes.entries, painted().boxes.entries);
    let v = with(ThemeVariant::recolour_menus);
    assert_eq!(v.boxes.menu, None);
    assert!(v.boxes.card_hover.is_some(), "cards are no menu");
    let v = with(ThemeVariant::recolour_accent);
    assert_eq!(v.palette.playing_lossless, Some(NEW));
    assert_eq!(v.button.unwrap().fill, NEW);
    assert_eq!(v.progress, Some(own));
    let [r, g, b, _] = NEW.to_array();
    let tint = Color32::from_rgba_unmultiplied(r, g, b, 20);
    assert_eq!(v.progress_tint, Some(tint));
    assert_eq!(v.titles.page, Some(OLD));
    let v = with(ThemeVariant::recolour_text);
    assert_eq!(v.boxes.search.unwrap().ink, Some(NEW));
    let v = with(ThemeVariant::recolour_lines);
    let r = shown(&v);
    assert_eq!(r.border_of(RegionKind::Cards).unwrap().color, NEW);
    assert!(r.border_of(RegionKind::Queue).is_none());
    assert_eq!(r.boxes.songs.unwrap().border.unwrap().color, NEW);
    assert_eq!(r.boxes.song_line.unwrap().color, NEW);
}

/// A plugin's page of the other lightness turns a theme without that side
/// into its bare shapes: what it had in its own colours cannot be read there.
#[test]
fn a_plain_theme_has_none_of_its_own_colours() {
    let plain = painted().plain(NEW);
    let json = serde_json::to_string(&plain).unwrap().to_lowercase();
    assert!(!json.contains("901068"), "{json}");
    assert_eq!(plain.boxes, BoxesSpec::default());
    let look = shown(&plain);
    for kind in RegionKind::ALL {
        let ink = look.ink_of(kind);
        let text = ink.palette(&look.palette).text;
        let contrast = crate::native_theme::contrast_ratio(text, ink.shown);
        assert!(contrast >= 4.5, "{kind:?}: {contrast}");
    }
}
