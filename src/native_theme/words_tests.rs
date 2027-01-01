//! Words that can be read on every region of a theme.

use super::super::resolve::{ResolvedTheme, resolve_variant};
use super::super::schema::{
    BackgroundSpec, PaletteSpec, RegionGlassSpec, RegionsSpec, ThemeVariant,
};
use super::*;

fn region(fill: Color32, opacity: f32) -> RegionGlassSpec {
    RegionGlassSpec {
        fill: Some(fill),
        opacity,
        ..RegionGlassSpec::default()
    }
}

/// A dark blue page with white words.
fn theme(regions: RegionsSpec, words: RegionWords) -> ResolvedTheme {
    let page = Color32::from_rgb(20, 24, 48);
    let variant = ThemeVariant {
        palette: PaletteSpec {
            window: Some(page),
            text: Some(Color32::WHITE),
            secondary: Some(Color32::from_rgb(170, 176, 210)),
            accent: Some(Color32::from_rgb(255, 120, 200)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(page),
        regions,
        words,
        ..ThemeVariant::default()
    };
    resolve_variant("words".into(), &variant, true, 1)
}

/// What cannot be read of the words on `kind`, with its contrast.
fn unread(theme: &ResolvedTheme, kind: RegionKind) -> Vec<(&'static str, f32)> {
    let ink = theme.ink_of(kind);
    let p = ink.palette(&theme.palette);
    let mut out = Vec::new();
    let row = composite_over(p.surface_hover, ink.shown);
    for (name, c, least) in [
        ("text", p.text, 4.5),
        ("secondary", p.secondary, 3.0),
        ("dim", p.dim, 2.6),
        ("accent", p.accent, 3.0),
        ("danger", p.danger, 3.0),
        ("warning", p.warning, 3.0),
    ] {
        for fill in [ink.shown, row] {
            let contrast = contrast_ratio(composite_over(c, fill), fill);
            if contrast < least - 0.05 {
                out.push((name, contrast));
            }
        }
    }
    for (name, fill) in [
        ("on surface", p.surface),
        ("on hover", p.surface_hover),
        ("on active", p.surface_active),
        ("on overlay", p.overlay),
    ] {
        let fill = composite_over(fill, ink.shown);
        let contrast = contrast_ratio(p.text, fill);
        if contrast < 4.45 {
            out.push((name, contrast));
        }
    }
    out
}

/// A light card on a dark page keeps its colour: its words are its own. Pages
/// that write on cards in their own words get one those can be read on.
#[test]
fn a_cards_colour_is_kept_where_its_words_are_its_own() {
    let light = Color32::from_rgb(240, 236, 226);
    let cards = RegionsSpec {
        cards: region(light, 1.0),
        ..RegionsSpec::default()
    };
    let t = theme(cards, RegionWords::default());
    assert_eq!(t.region(RegionKind::Cards).fill, light);
    assert!(unread(&t, RegionKind::Cards).is_empty());

    let on = composite_over(t.regions.page_cards.fill, t.palette.window);
    for (ink, least) in [
        (t.palette.text, 4.5),
        (t.palette.secondary, 3.0),
        (t.palette.dim, 2.6),
    ] {
        let contrast = contrast_ratio(ink, on);
        assert!(contrast >= least - 0.05, "{contrast} on {on:?}");
    }
    // One they can be read on stays as it is.
    let dark = Color32::from_rgb(30, 34, 60);
    let cards = RegionsSpec {
        cards: region(dark, 1.0),
        ..RegionsSpec::default()
    };
    let t = theme(cards, RegionWords::default());
    assert_eq!(t.regions.page_cards.fill, dark);
}

#[test]
fn words_read_on_a_region_of_any_colour() {
    let mut missed = Vec::new();
    for r in (0..=255u8).step_by(51) {
        for g in (0..=255u8).step_by(51) {
            for b in (0..=255u8).step_by(51) {
                for opacity in [1.0, 0.6] {
                    let fill = region(Color32::from_rgb(r, g, b), opacity);
                    let t = theme(
                        RegionsSpec {
                            sidebar: fill,
                            player_bar: fill,
                            topbar: fill,
                            titlebar: fill,
                            queue: fill,
                            menu: fill,
                            dialog: Some(fill),
                            ..RegionsSpec::default()
                        },
                        RegionWords::default(),
                    );
                    for kind in RegionKind::ALL {
                        let bad = unread(&t, kind);
                        if !bad.is_empty() {
                            missed.push((r, g, b, opacity, kind, bad));
                        }
                    }
                }
            }
        }
    }
    assert!(
        missed.is_empty(),
        "{}: {:?}",
        missed.len(),
        &missed[..3.min(missed.len())]
    );
}

/// Cotton Candy's "Hot Tamales" writes black on its red menus and white in
/// its queue.
#[test]
fn a_region_keeps_its_fill_under_the_words_the_theme_writes_there() {
    let red = Color32::from_rgb(0xff, 0x47, 0x47);
    let black = Some(Color32::BLACK);
    let words = RegionWords {
        menu: WordsSpec {
            text: black,
            ..WordsSpec::default()
        },
        ..RegionWords::default()
    };
    let regions = RegionsSpec {
        menu: region(red, 1.0),
        ..RegionsSpec::default()
    };
    let t = theme(regions, words);
    assert_eq!(t.region(RegionKind::Menu).fill, red);
    let on_menu = t.ink_of(RegionKind::Menu).palette(&t.palette);
    assert_eq!(on_menu.text, Color32::BLACK);
    assert!(
        !on_menu.dark,
        "a hovered row is a darker shade under black words"
    );
    // A dialog without a look of its own is a menu's.
    let on_dialog = t.ink_of(RegionKind::Dialog).palette(&t.palette);
    assert_eq!(on_dialog.text, Color32::BLACK);
    let on_page = t.ink_of(RegionKind::Sidebar).palette(&t.palette);
    assert_eq!(on_page.text, Color32::WHITE);
}

/// Cotton Candy writes its whole queue in white on a pink where white has a
/// contrast of 2.3.
#[test]
fn words_that_cannot_be_read_keep_their_ranks() {
    let pink = Color32::from_rgb(0xe2, 0x91, 0xbe);
    let white = Some(Color32::WHITE);
    let words = RegionWords {
        queue: WordsSpec {
            text: None,
            secondary: white,
            playing: white,
        },
        ..RegionWords::default()
    };
    let regions = RegionsSpec {
        queue: region(pink, 1.0),
        ..RegionsSpec::default()
    };
    let t = theme(regions, words);
    let on = t.ink_of(RegionKind::Queue).palette(&t.palette);
    assert_eq!(t.region(RegionKind::Queue).fill, pink);
    assert_eq!(on.text, Color32::BLACK);
    // What plays is written like the other words there.
    assert_eq!(on.accent, Color32::BLACK);
    let [title, artist, note] =
        [on.text, on.secondary, on.dim].map(|c| contrast_ratio(composite_over(c, pink), pink));
    assert!(
        title > artist && artist > 4.5 && artist > note,
        "{title} {artist} {note}"
    );
}

#[test]
fn a_fill_moves_only_for_words_that_nearly_read() {
    // White reads at 3.6 : 1 on this pink, and at 1.1 : 1 on this cream.
    let pink = Color32::from_rgb(0xe0, 0x40, 0x90);
    let cream = Color32::from_rgb(0xf4, 0xee, 0xe0);
    let t = theme(
        RegionsSpec {
            queue: region(pink, 1.0),
            menu: region(cream, 1.0),
            ..RegionsSpec::default()
        },
        RegionWords::default(),
    );
    let queue = t.region(RegionKind::Queue).fill;
    assert_ne!(queue, pink);
    assert!((0..3).all(|i| queue[i].abs_diff(pink[i]) < 40), "{queue:?}");
    let on = |kind| t.ink_of(kind).palette(&t.palette).text;
    assert_eq!(on(RegionKind::Queue), Color32::WHITE);
    assert_eq!(t.region(RegionKind::Menu).fill, cream);
    assert_eq!(on(RegionKind::Menu), Color32::BLACK);
}

#[test]
fn tidals_own_look_is_the_same_on_every_region() {
    for dark in [true, false] {
        let t = resolve_variant("plain".into(), &ThemeVariant::default(), dark, 1);
        for kind in RegionKind::ALL {
            let on = t.ink_of(kind).palette(&t.palette);
            assert_eq!(on, t.palette, "{kind:?}, dark {dark}");
        }
    }
}

/// Picking another text colour in Customize is for every word.
#[test]
fn a_picked_text_colour_takes_the_place_of_a_regions_own() {
    let mut v = ThemeVariant {
        words: RegionWords {
            queue: WordsSpec {
                text: Some(Color32::from_rgb(255, 200, 220)),
                playing: Some(Color32::from_rgb(255, 90, 160)),
                ..WordsSpec::default()
            },
            ..RegionWords::default()
        },
        read_text: Some(Color32::WHITE),
        ..ThemeVariant::default()
    };
    let queue = |v: &ThemeVariant| {
        let t = resolve_variant("picked".into(), v, true, 1);
        t.ink_of(RegionKind::Queue).palette(&t.palette)
    };
    assert_eq!(queue(&v).text, Color32::from_rgb(255, 200, 220));
    assert_eq!(queue(&v).accent, Color32::from_rgb(255, 90, 160));
    v.recolour_accent(Color32::from_rgb(120, 220, 120));
    assert_eq!(queue(&v).accent, Color32::from_rgb(120, 220, 120));
    let picked = Color32::from_rgb(200, 240, 200);
    v.recolour_text(picked);
    assert_eq!(queue(&v).text, picked);
}
