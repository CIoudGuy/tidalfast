//! What the theme editor changes in a compiled theme has to show, whatever the
//! stylesheet said of single parts.

use egui::Color32;

use super::import_css;
use crate::native_theme::resolve::{RegionKind, ResolvedTheme, resolve_variant};
use crate::native_theme::schema::{BackgroundSpec, BorderStyle, CornerStyle, ThemeVariant};

fn dark(css: &str) -> ThemeVariant {
    let css = format!("body {{ background: #101010; }} #main {{ background: #101010; }}\n{css}");
    import_css("t".into(), "T".into(), None, None, &css)
        .0
        .dark
        .expect("a dark look")
}

fn shown(v: &ThemeVariant) -> ResolvedTheme {
    resolve_variant("t".into(), v, true, 1)
}

#[test]
fn another_text_colour_takes_the_play_button_and_the_progress_line_along() {
    let v = dark(
        "button[class*='_primary_'] { background: #c04020; color: #fff0e0; }
         [data-test='progress-indicator'] { background: #fff4e8; }",
    );
    let own = shown(&v);
    assert_eq!(own.progress, Some(Color32::from_rgb(0xff, 0xf4, 0xe8)));
    assert!(own.button.is_some());

    let mut picked = v.clone();
    picked.palette.text = Some(Color32::from_rgb(0x80, 0xe0, 0xff));
    let r = shown(&picked);
    assert_eq!((r.button, r.progress), (None, None));

    // On a page made light the words turn dark, and a light line would be lost.
    for text in [None, v.read_text] {
        let mut light = v.clone();
        light.palette.text = text;
        light.palette.window = Some(Color32::WHITE);
        light.palette.main = Some(Color32::WHITE);
        light.background = BackgroundSpec::Solid(Color32::WHITE);
        assert_eq!(shown(&light).progress, None, "{text:?}");
    }
}

/// Words that are lightened for the brightest corner of the page are still the
/// theme's own.
#[test]
fn words_made_readable_on_a_gradient_leave_the_play_button_alone() {
    let css = "body { background: linear-gradient(#000, #606060); color: #8a8a8a; }
         #main, #sidebar, #footerPlayer { background: transparent; }
         button[class*='_primary_'] { background: #30a0c0; color: #101010; }
         [data-test='progress-indicator'] { background: #30a0c0; }";
    let v = import_css("t".into(), "T".into(), None, None, css)
        .0
        .dark
        .expect("a dark look");
    let r = shown(&v);
    assert_ne!(Some(r.palette.text), v.palette.text);
    assert_eq!(r.progress, Some(Color32::from_rgb(0x30, 0xa0, 0xc0)));
    assert!(r.button.is_some());
}

#[test]
fn another_border_colour_recolours_the_lines_where_they_are() {
    let mut v = dark(
        "#sidebar { border-right: 1px solid #334455; }
         [class*='_contextMenu_'] { border: 1px solid #334455; }",
    );
    let sides = shown(&v).border_of(RegionKind::Sidebar).unwrap().sides;
    v.palette.hairline = Some(Color32::RED);
    let r = shown(&v);
    for kind in [RegionKind::Sidebar, RegionKind::Menu] {
        assert_eq!(r.border_of(kind).unwrap().color, Color32::RED, "{kind:?}");
    }
    assert_eq!(r.border_of(RegionKind::Sidebar).unwrap().sides, sides);
    assert!(r.border_of(RegionKind::Queue).is_none());
}

#[test]
fn another_corner_or_border_style_takes_over() {
    let mut v = dark(
        "[class*='_card_'] { border-radius: 13px; }
         [class*='_contextMenu_'] { border: 1px solid #334455; }",
    );
    assert_eq!(shown(&v).corners.card, 13.0);
    assert!(shown(&v).border_of(RegionKind::Queue).is_none());
    v.corners = CornerStyle::Sharp;
    v.border = BorderStyle::Crisp;
    let r = shown(&v);
    assert_eq!(r.corners.card, 0.0);
    assert!(r.border_of(RegionKind::Queue).is_some());
}
