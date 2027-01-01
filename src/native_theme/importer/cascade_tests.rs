//! The cascade over TIDAL's page: which rule wins, where a token reaches, and
//! what comes out of colours, shapes and gradients.

use serde_json::Value;

use super::import_css;
use crate::native_theme::resolve::resolve;

/// The compiled theme as saved, dark and light.
pub(super) fn saved(css: &str) -> Value {
    let (theme, _) = import_css("t".into(), "T".into(), None, None, css);
    serde_json::to_value(&theme).unwrap()
}

fn rgb(v: &Value) -> [i32; 3] {
    let s = v.as_str().unwrap_or("#000000");
    std::array::from_fn(|i| i32::from_str_radix(&s[1 + i * 2..3 + i * 2], 16).unwrap())
}

#[track_caller]
pub(super) fn near(v: &Value, want: [i32; 3]) {
    let got = rgb(v);
    assert!(
        v.is_string() && got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 3),
        "got {v}, wanted {want:?}"
    );
}

pub(super) const DARK: &str = "body { background: #101010; } #main { background: #101010; }\n";

#[test]
fn a_heavier_selector_wins_over_a_later_one() {
    let t = saved(&format!(
        "{DARK}#sidebar {{ background: #203040; }}
         ._sidebarWrapper_2f256ce {{ background: #400000; }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
}

#[test]
fn a_bracket_in_quotes_does_not_end_a_selector() {
    let t = saved(&format!(
        "{DARK}#sidebar {{ background: #400000; }}
         #sidebar:not([style*=\"translate(\"]) {{ background: #203040; }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
}

#[test]
fn a_repeated_rule_wins_again() {
    let t = saved(&format!(
        "{DARK}#sidebar {{ background: #203040; }}
         #sidebar {{ background: #400000; }}
         #sidebar {{ background: #203040; }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
}

#[test]
fn rules_outside_layers_win_and_later_layers_beat_earlier_ones() {
    let t = saved(&format!(
        "@layer base, theme;
         #sidebar {{ background: #203040; }}
         @layer theme {{ #sidebar {{ background: #400000; }} :root {{ --bar: #102030; }} }}
         @layer base {{ :root {{ --bar: #400000; }} }}
         #footerPlayer {{ background: var(--bar); }}
         #footerPlayer::before, #footerPlayer::after {{ display: none; }}
         {DARK}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
    near(
        &t["dark"]["regions"]["player_bar"]["fill"],
        [0x10, 0x20, 0x30],
    );
}

#[test]
fn a_rule_scoped_to_one_mode_stays_out_of_the_other() {
    let t = saved(
        r#":root { --bg: #101418; }
           [data-theme="light"] { --bg: #f0f2f4; }
           @media (prefers-color-scheme: light) { :root { --unused: 1; } }
           body, #main { background: var(--bg); }"#,
    );
    near(&t["dark"]["palette"]["window"], [0x10, 0x14, 0x18]);
    near(&t["light"]["palette"]["window"], [0xf0, 0xf2, 0xf4]);
}

#[test]
fn a_piece_of_a_modes_class_tells_the_modes_apart() {
    let t = saved(
        "@media (prefers-color-scheme: light) { :root { --unused: 1; } }
         body, #main { background: #101418; }
         .light body, .light #main { background: #f0f2f4; }
         #sidebar { background: #f0d0d0; }
         [class^='da'] #sidebar { background: #203040; }",
    );
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
    near(
        &t["light"]["regions"]["sidebar"]["fill"],
        [0xf0, 0xd0, 0xd0],
    );
}

#[test]
fn conditions_that_do_not_hold_leave_their_rules_out() {
    let t = saved(&format!(
        "{DARK}#sidebar {{ background: #203040; }}
         @media (max-width: 500px) or (max-height: 300px) {{ #sidebar {{ background: #400000; }} }}
         @media not all and (min-width: 600px) {{ #sidebar {{ background: #400000; }} }}
         @media (400px <= width <= 900px) {{ #sidebar {{ background: #400000; }} }}
         @supports not (backdrop-filter: blur(2px)) {{ #sidebar {{ background: #400000; }} }}
         @supports (-moz-appearance: none) {{ #sidebar {{ background: #400000; }} }}
         @container (max-width: 300px) {{ #sidebar {{ background: #400000; }} }}
         @container style(--mode: loud) {{ #sidebar {{ background: #400000; }} }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
}

#[test]
fn conditions_that_hold_keep_their_rules() {
    let t = saved(&format!(
        "{DARK}:root {{ --mode: loud; }} #sidebar {{ background: #400000; }}
         @container style(--mode: loud) {{ #sidebar {{ background: #203040; }} }}
         @supports not (-moz-appearance: none) {{
             @media (max-width: 500px) or (min-width: 900px) {{
                 #footerPlayer {{ background: #102030; }}
                 #footerPlayer::before, #footerPlayer::after {{ content: none; }}
             }}
         }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
    near(
        &t["dark"]["regions"]["player_bar"]["fill"],
        [0x10, 0x20, 0x30],
    );
}

#[test]
fn a_box_and_what_lies_over_it_are_one_surface() {
    // Half white over #204060 is what the eye sees.
    let t = saved(&format!(
        "{DARK}#sidebar {{ background: #204060; }}
         #sidebar::before {{ content: ''; position: absolute; inset: 0; background: #ffffff; opacity: 0.5; }}
         #sidebar > * {{ background: transparent; }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x90, 0xa0, 0xb0]);
}

#[test]
fn tidals_own_glass_stays_over_a_player_bar_that_is_only_recoloured() {
    let t = saved(&format!("{DARK}#footerPlayer {{ background: #000000; }}"));
    let bar = &t["dark"]["regions"]["player_bar"];
    near(&bar["fill"], [0x1e, 0x1e, 0x1e]);
    assert!(bar["blur_px"].as_f64().unwrap() > 10.0, "{bar}");
}

#[test]
fn a_faded_background_layer_is_faded() {
    let t = saved(
        "body { background: #000000; }
         body::before { content: ''; position: fixed; inset: 0; opacity: 0.25;
             background: linear-gradient(#ffffff, #ffffff); }",
    );
    let layer = &t["dark"]["background"]["value"]["layers"][0];
    assert_eq!(
        layer["stops"][0][1], "#FFFFFF40",
        "{}",
        t["dark"]["background"]
    );
}

#[test]
fn an_opaque_page_hides_what_lies_under_it() {
    let t = saved(
        "body { background: linear-gradient(#ff0000, #00ff00); }
         #main { background: #101820; }",
    );
    near(&t["dark"]["palette"]["window"], [0x10, 0x18, 0x20]);
    assert!(
        !t["dark"]["background"].to_string().contains("FF0000"),
        "{}",
        t["dark"]["background"]
    );
}

#[test]
fn a_token_reaches_the_parts_that_read_it_and_no_others() {
    // TIDAL declares its market tokens on its theme box, inside the root.
    let root = saved(&format!(
        "{DARK}:root {{ --market-core-radius-33: 20px; }}
         #sidebar {{ background: var(--market-core-fill-black-color, #400000); }}"
    ));
    assert_eq!(root["dark"]["radii"]["card"], Value::Null);
    let shell = saved(&format!(
        "{DARK}[data-market-theme] {{ --market-core-radius-33: 20px; }}"
    ));
    assert_eq!(shell["dark"]["radii"]["card"], 20.0);
}

#[test]
fn a_token_a_part_overrides_is_its_own() {
    let t = saved(&format!(
        "{DARK}:root {{ --tint: #400000; }} #sidebar {{ --tint: #203040; }}
         [data-test='sidebar'], #sidebar {{ background: var(--tint); }}
         #footerPlayer {{ background: var(--tint); }}
         #footerPlayer::before, #footerPlayer::after {{ display: none; }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
    near(&t["dark"]["regions"]["player_bar"]["fill"], [0x40, 0, 0]);
}

#[test]
fn exact_corners_borders_and_the_play_button_are_kept() {
    let css = format!(
        "{DARK}#contextMenu, [class*='_contextMenu_'] {{ border-radius: 5px; border: 1px solid #ff8800; }}
         [class*='_imageWrapper_'] {{ border-radius: 14px; }}
         button[class*='_primary_'] {{ background: #c04020; color: #fff0e0; border-radius: 3px; }}
         #sidebar {{ border-right: 2px solid #3366cc; }}"
    );
    let t = saved(&css);
    let v = &t["dark"];
    assert_eq!(v["radii"]["card"], 14.0);
    assert_eq!(v["radii"]["button"], 3.0);
    assert_eq!(v["radii"]["popup"], 5.0);
    near(&v["edges"]["menu"]["color"], [0xff, 0x88, 0]);
    near(&v["edges"]["sidebar"]["color"], [0x33, 0x66, 0xcc]);
    assert_eq!(v["edges"]["sidebar"]["sides"], 2);
    assert_eq!(v["edges"]["player_bar"]["width"], 0.0);
    near(&v["button"]["fill"], [0xc0, 0x40, 0x20]);
    near(&v["button"]["ink"], [0xff, 0xf0, 0xe0]);
    let (theme, _) = import_css("t".into(), "T".into(), None, None, &css);
    let r = resolve(&theme, true, 1).unwrap();
    assert_eq!((r.corners.card, r.corners.popup), (14.0, 5.0));
}

#[test]
fn the_play_buttons_label_has_its_own_colour() {
    let t = saved(&format!(
        "{DARK}button[class*='_primary_'] {{ background: #b6b6b6 !important; color: #fff !important; }}
         [class*='_primary_'] [class*='_label_'] {{ color: #000 !important; }}"
    ));
    near(&t["dark"]["button"]["fill"], [0xb6, 0xb6, 0xb6]);
    near(&t["dark"]["button"]["ink"], [0, 0, 0]);
}

#[test]
fn hover_and_pressed_rows_keep_their_colours() {
    let t = saved(&format!(
        "{DARK}[data-test='tracklist-row']:hover {{ background: #283848; }}
         [data-test='tracklist-row']:active {{ background: #405060; }}"
    ));
    near(&t["dark"]["palette"]["surface_hover"], [0x28, 0x38, 0x48]);
    near(&t["dark"]["palette"]["surface_active"], [0x40, 0x50, 0x60]);
}

#[test]
fn words_take_the_colour_the_page_gives_them() {
    let t = saved(&format!(
        "{DARK}:root {{ --wave-color-solid-contrast-fill: #ffe0c0; }}
         [data-wave-color='textSecondary'] {{ color: #c0a080; }}"
    ));
    near(&t["dark"]["palette"]["text"], [0xff, 0xe0, 0xc0]);
    near(&t["dark"]["palette"]["secondary"], [0xc0, 0xa0, 0x80]);
}

#[test]
fn a_colour_only_titles_have_stays_on_the_titles() {
    let t = saved(&format!("{DARK}h1, h2 {{ color: #7eff9a !important; }}"));
    let dark = &t["dark"];
    for title in ["page", "header", "artist", "section"] {
        near(&dark["titles"][title], [0x7e, 0xff, 0x9a]);
    }
    assert_ne!(dark["palette"]["text"], dark["titles"]["header"]);

    // Titles in the colour of the other words are nothing of their own.
    let t = saved(&format!("{DARK}* {{ color: #7eff9a !important; }}"));
    near(&t["dark"]["palette"]["text"], [0x7e, 0xff, 0x9a]);
    assert!(t["dark"]["titles"].is_null());
}

#[test]
fn modern_colours_and_nested_fallbacks_are_read() {
    for (value, want) in [
        ("color-mix(in srgb, #ff0000 25%, #0000ff)", [64, 0, 191]),
        ("color-mix(in oklab, #ffffff, #000000)", [99, 99, 99]),
        ("oklch(0.4 0.1 250)", [18, 74, 123]),
        ("oklab(0.5 0 0)", [99, 99, 99]),
        ("#123f", [0x11, 0x22, 0x33]),
        ("var(--none, var(--nor-this, rgb(20 40 60)))", [20, 40, 60]),
        ("rgb(calc(10 * 4) 20 calc(100 - 40))", [40, 20, 60]),
        ("hsl(from #336699 h s calc(l - 10))", [0x26, 0x4d, 0x73]),
        ("light-dark(#ffffff, #203040)", [0x20, 0x30, 0x40]),
    ] {
        let t = saved(&format!(
            "{DARK}#sidebar {{ background: {value}; }} #sidebar > * {{ background: none; }}"
        ));
        near(&t["dark"]["regions"]["sidebar"]["fill"], want);
    }
}

#[test]
fn radial_stops_without_a_place_spread_between_their_neighbours() {
    let t = saved(
        "body { background: #000 radial-gradient(circle 700px at 120% -10%, #400000 20%, #004000, #000040 60%, #101010); }",
    );
    let bg = &t["dark"]["background"]["value"];
    let layer = if bg["layers"].is_array() {
        &bg["layers"][0]
    } else {
        bg
    };
    let at = |i: usize| layer["stops"][i][0].as_f64().unwrap();
    assert!((at(1) - 0.4).abs() < 0.01, "{layer}");
    assert!((at(3) - 1.0).abs() < 0.01, "{layer}");
    assert!(
        (layer["center"][0].as_f64().unwrap() - 1.2).abs() < 0.01,
        "{layer}"
    );
    assert!(
        (layer["center"][1].as_f64().unwrap() + 0.1).abs() < 0.01,
        "{layer}"
    );
    assert!(
        (layer["radius"][0].as_f64().unwrap() - 0.5).abs() < 0.01,
        "{layer}"
    );
}

#[test]
fn a_short_hex_colour_with_alpha_loads() {
    let raw = r##"{"id":"x","name":"X","mode":"dark","dark":{"palette":{"window":"#1238"}}}"##;
    let theme = crate::native_theme::schema::NativeTheme::from_json_str(raw).unwrap();
    let c = theme.dark.unwrap().palette.window.unwrap();
    assert_eq!(c.to_srgba_unmultiplied()[3], 0x88);
}

#[test]
fn a_theme_saved_before_exact_shapes_still_loads() {
    let raw = r##"{"schema":1,"importer_rev":3,"id":"luna:x","name":"X","mode":"dark",
        "dark":{"palette":{"window":"#101010"},"corners":"rounded","border":{"kind":"crisp"}}}"##;
    let theme = crate::native_theme::schema::NativeTheme::from_json_str(raw).unwrap();
    assert!(theme.needs_recompile());
    let r = resolve(&theme, true, 1).unwrap();
    assert_eq!(r.corners.card, 16.0);
    assert_eq!(r.border.map(|b| b.width), Some(1.0));
}

#[test]
fn a_part_that_is_left_alone_keeps_the_usual_corners() {
    let css = format!("{DARK}:root {{ --wave-border-radius--regular: 20px; }} #footerPlayer {{ border-radius: 20px; }}
         [class*='_contextMenu_'] {{ border-radius: 3px; }}");
    let (theme, _) = import_css("t".into(), "T".into(), None, None, &css);
    let r = resolve(&theme, true, 1).unwrap();
    assert_eq!((r.corners.popup, r.corners.card), (3.0, 10.0));
}

#[test]
fn a_dialog_the_theme_colours_apart_from_menus_is_its_own() {
    let t = saved(&format!(
        "{DARK}:root {{ --wave-color-solid-base-bright: #313244; }}"
    ));
    let regions = &t["dark"]["regions"];
    near(&regions["dialog"]["fill"], [0x31, 0x32, 0x44]);
    assert_ne!(regions["menu"]["fill"], regions["dialog"]["fill"]);
}

#[test]
fn a_dialog_a_dark_theme_leaves_alone_keeps_tidals_grey() {
    let menu = "[data-test=\"contextmenu\"] { background: #7a86ab; }";
    let t = saved(&format!("{DARK}{menu}"));
    let regions = &t["dark"]["regions"];
    near(&regions["menu"]["fill"], [0x7a, 0x86, 0xab]);
    near(&regions["dialog"]["fill"], [0x18, 0x18, 0x1b]);

    // On a light page it goes with the menus.
    let light = "body, #main { background: #f4eef8; } body { color: #221133; }";
    let t = saved(&format!("{light}{menu}"));
    assert!(t["light"]["regions"]["dialog"].is_null());
}

#[test]
fn a_menu_the_theme_leaves_alone_keeps_tidals_grey() {
    let t = saved(DARK);
    near(&t["dark"]["regions"]["menu"]["fill"], [0x2d, 0x2d, 0x2d]);
}

#[test]
fn a_play_button_without_a_fill_stays_clear() {
    let t = saved(&format!(
        "{DARK}button[class*='_primary_'] {{ background: transparent; color: #f0e0d0; }}"
    ));
    assert_eq!(t["dark"]["button"]["fill"], "#00000000", "{}", t["dark"]);
    near(&t["dark"]["button"]["ink"], [0xf0, 0xe0, 0xd0]);
}

#[test]
fn a_border_shows_before_the_outline_around_it() {
    let t = saved(&format!(
        "{DARK}#footerPlayer {{ border: 1px solid #8090a0; outline: 3px solid #400000; }}"
    ));
    near(
        &t["dark"]["edges"]["player_bar"]["color"],
        [0x80, 0x90, 0xa0],
    );
}

#[test]
fn a_now_playing_backdrop_is_darkened_as_tidal_does() {
    let t = saved(&format!(
        "{DARK}#nowPlaying > div[class^='_background'] {{ background: #f0c0d0; }}"
    ));
    let bg = &t["dark"]["now_playing_bg"]["value"];
    near(&bg["base"], [0xf0, 0xc0, 0xd0]);
    assert_eq!(bg["layers"].as_array().map(Vec::len), Some(2), "{bg}");
}

#[test]
fn a_page_of_a_middling_grey_with_white_words_is_dark() {
    let t = saved("body, #main { background: #8a8c90; }");
    assert_eq!(t["mode"], "dark", "{t}");
}

#[test]
fn gradient_stops_at_lengths_are_placed_along_the_line() {
    let t =
        saved("body, #main { background: linear-gradient(90deg, #400000 700px, #004000 1400px); }");
    let bg = t["dark"]["background"].to_string();
    assert!(bg.contains(r##"[0.5,"#400000"]"##), "{bg}");
}

#[test]
fn stripes_too_fine_to_keep_come_out_as_their_mix() {
    // One light point in forty.
    let t = saved(
        "body, #main {
            background: repeating-linear-gradient(90deg, #ffffff 0 1px, #000000 1px 40px);
        }",
    );
    near(&t["dark"]["background"]["value"], [6, 6, 6]);
}

#[test]
fn the_same_stylesheet_always_gives_the_same_theme() {
    let rules: String = (0..60)
        .map(|i| {
            let (c, el) = (
                i * 4,
                ["#sidebar", "#main", ":root", "#footerPlayer"][i % 4],
            );
            format!(
                "{el} {{ --a{i}: rgb({c} 9 9); --a{}: var(--a{i}); background: var(--a{}); }}
                 @container (min-width: {i}px) {{ {el} {{ color: rgb(9 {c} 9); }} }}
                 @layer l{i} {{ {el} {{ border: {i}px solid rgb(9 9 {c}); }} }}\n",
                (i + 7) % 60,
                (i + 3) % 60
            )
        })
        .collect();
    let first = saved(&rules);
    for _ in 0..4 {
        assert_eq!(saved(&rules), first);
    }
}

#[test]
fn a_glass_overlay_that_tints_some_words_stays_an_overlay() {
    let t = saved(
        "#mainHeader { backdrop-filter: blur(12px); background: rgba(40, 40, 40, 0.3); }
         [data-test='tracklist-row'] * { color: #eeeeee; }",
    );
    assert_eq!(t["mode"], "adaptive", "{t}");
    assert_eq!(t["light"]["palette"], serde_json::json!({}));
}

#[test]
fn a_light_theme_with_a_dark_now_playing_page_has_white_title_words() {
    let page = "body, #main { background: #f0f0f4; } body { color: #101014; }";
    let light = |css: &str| {
        let (theme, _) = import_css("t".into(), "T".into(), None, None, css);
        let r = resolve(&theme, false, 1).unwrap();
        assert!(!r.dark && r.override_now_playing_bg);
        r.now_playing_top.is_some()
    };
    let backdrop = "#nowPlaying > div[class^='_background']";
    assert!(!light(&format!(
        "{page}{backdrop} {{ background: #181420; }}"
    )));
    assert!(light(&format!(
        "{page}{backdrop} {{ background: #ffffff; }}"
    )));
}

#[test]
fn a_menu_too_light_for_its_words_keeps_its_hue() {
    let css = format!(
        "{DARK}body, .wave-text-title {{ color: #ffffff; }}
         [class*='_contextMenu_'] {{ background: #e07090; backdrop-filter: none; }}"
    );
    let (theme, _) = import_css("t".into(), "T".into(), None, None, &css);
    let r = resolve(&theme, true, 1).unwrap();
    let [red, green, blue, _] = r
        .region(super::super::resolve::RegionKind::Menu)
        .fill
        .to_srgba_unmultiplied();
    assert!(red > green + 40 && red > blue + 20, "{red} {green} {blue}");
}

/// Boxes themes draw round parts TIDAL leaves without one.
#[test]
fn boxes_round_the_songs_the_search_field_and_the_bars_ends_are_read() {
    let t = saved(&format!(
        "{DARK}.is-intersecting._defaultStyles_a1b9da9.ALBUM_ITEMS {{
            background-image: linear-gradient(144deg, rgba(6, 1, 20, .5), rgba(6, 1, 20, .5));
            border-style: solid; border-width: 2px; border-color: #09041a; border-radius: 1.1em;
            padding: 1.4em 1em 0; box-shadow: 0 0 2em rgba(7, 0, 21, .7); }}
         ._tableRow_299a426 {{ border-style: solid none none; border-width: 2px;
            border-color: #bebebe; }}
         div._searchField_b2eb7f7 {{ background-color: #fff1c7 !important; }}
         div._searchField_b2eb7f7 input {{ color: #201010; }}
         ._trackContent_7b758a9 {{ border: 3px solid #ff9fc4; background: rgba(0, 0, 0, .2);
            border-radius: .67em; padding: .28em; box-shadow: inset 0 0 1em #ffffff20; }}
         ._utilityButtons_4d7aaf9 {{ background: #203040; }}"
    ));
    let boxes = &t["dark"]["boxes"];
    let close = |v: &Value, want: f64| {
        let got = v.as_f64().unwrap_or(f64::NAN);
        assert!((got - want).abs() < 0.6, "got {v}, wanted {want}");
    };
    let songs = &boxes["songs"];
    near(&songs["fill"], [6, 1, 20]);
    near(&songs["border"]["color"], [9, 4, 26]);
    close(&songs["border"]["width"], 2.0);
    close(&songs["radius"], 15.4);
    close(&songs["padding"][0], 19.6);
    close(&songs["padding"][1], 14.0);
    close(&songs["shadow"]["blur"], 28.0);
    near(&boxes["song_line"]["color"], [0xbe, 0xbe, 0xbe]);
    assert_eq!(boxes["song_line"]["sides"], 1);
    near(&boxes["search"]["fill"], [0xff, 0xf1, 0xc7]);
    near(&boxes["search"]["ink"], [0x20, 0x10, 0x10]);
    near(&boxes["track"]["border"]["color"], [0xff, 0x9f, 0xc4]);
    close(&boxes["track"]["glow"]["blur"], 14.0);
    near(&boxes["buttons"]["fill"], [0x20, 0x30, 0x40]);
    assert!(saved(DARK)["dark"]["boxes"].is_null());
    // TIDAL's own rule for the field weighs more than a class alone.
    let t = saved(&format!(
        "{DARK}div._searchField_b2eb7f7 {{ background-color: #fff1c7; }}"
    ));
    assert!(t["dark"]["boxes"].is_null(), "{}", t["dark"]["boxes"]);
}

/// TIDAL's search field is a pill without an outline, whatever a theme gives
/// the panels and the buttons.
#[test]
fn the_search_field_keeps_its_own_shape_under_outlined_panels() {
    let t = saved(&format!(
        "{DARK}#sidebar, #footerPlayer, #main {{ border: 1px solid #ff00aa; }}
         button {{ border-radius: 3px !important; }}"
    ));
    let search = &t["dark"]["boxes"]["search"];
    assert_eq!(search["border"]["width"], 0.0, "{search}");
    assert_eq!(search["radius"], 18.0, "{search}");
}

#[test]
fn a_token_in_a_ring_is_void_and_its_fallback_is_taken() {
    let t = saved(&format!(
        "{DARK}:root {{ --a: var(--b, #400000); --b: var(--a, #004000); --c: var(--c, #000040); }}
         #sidebar {{ background: var(--a, #203040); }}
         #footerPlayer {{ background: var(--c, #102030); }}
         #footerPlayer::before, #footerPlayer::after {{ display: none; }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
    near(
        &t["dark"]["regions"]["player_bar"]["fill"],
        [0x10, 0x20, 0x30],
    );
}

#[test]
fn a_value_no_browser_reads_leaves_the_one_before_it() {
    for bad in [
        "background: #12345",
        "background: tint(#400000)",
        "background: rgb(64, 0, 0, 0, 1)",
        "background: #400000 color: red",
    ] {
        let t = saved(&format!(
            "{DARK}#sidebar {{ background: #203040; }} #sidebar {{ {bad}; }}"
        ));
        assert_eq!(t["dark"]["regions"]["sidebar"]["fill"], "#203040", "{bad}");
    }
    for good in [
        "background: no-repeat center / cover fixed #203040",
        "background: url(x.png) 0 0, #203040",
        "background: border-box #203040 !important",
    ] {
        let t = saved(&format!("{DARK}#sidebar {{ {good}; }}"));
        assert_eq!(t["dark"]["regions"]["sidebar"]["fill"], "#203040", "{good}");
    }
}

#[test]
fn the_words_colour_can_be_mixed_into_a_fill() {
    let t = saved(&format!(
        "{DARK}#sidebar {{ color: #ff0000;
             background: color-mix(in srgb, currentColor 50%, #0000ff); }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [128, 0, 128]);
}

#[test]
fn an_inherited_fill_is_laid_over_the_one_it_comes_from() {
    let t = saved(&format!(
        "{DARK}#sidebar {{ background: rgba(32, 48, 64, 0.5); }}
         #sidebar-content {{ background: inherit; }}"
    ));
    // Three quarters of it over TIDAL's black.
    near(&t["dark"]["regions"]["sidebar"]["fill"], [24, 36, 48]);
}

#[test]
fn a_reset_colour_is_black() {
    let t = saved(&format!(
        "{DARK}button[class*='_primary_'] {{ background: #d8ff90; color: initial; }}"
    ));
    near(&t["dark"]["button"]["ink"], [0, 0, 0]);
}

#[test]
fn logical_sides_and_corners_are_the_physical_ones() {
    let t = saved(&format!(
        "{DARK}#footerPlayer {{ border-block-start: 2px solid #cc0000; }}
         [data-test=\"contextmenu\"] {{ border-start-start-radius: 7px;
             border-start-end-radius: 7px; border-end-start-radius: 7px;
             border-end-end-radius: 7px; border-inline: 1px solid #00cc00; }}"
    ));
    let edges = &t["dark"]["edges"];
    near(&edges["player_bar"]["color"], [0xcc, 0, 0]);
    assert_eq!(edges["player_bar"]["sides"], 1, "{edges}");
    assert_eq!(edges["menu"]["sides"], 0b1010, "{edges}");
    assert_eq!(t["dark"]["radii"]["popup"], 7.0);
}

#[test]
fn an_empty_token_is_a_value() {
    let t = saved(&format!(
        "{DARK}:root {{ --off: ; }}
         #sidebar {{ background: var(--off) #203040; }}
         #sidebar-content {{ background: var(--off, #400000) transparent; }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
}

#[test]
fn a_registered_token_that_does_not_inherit_starts_anew_on_each_part() {
    let t = saved(&format!(
        "@property --tone {{ syntax: \"<color>\"; inherits: false; initial-value: #203040; }}
         {DARK}:root {{ --tone: #400000; }} #sidebar {{ background: var(--tone); }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
}

#[test]
fn hover_and_active_are_case_insensitive_and_not_hover_never_leaks_into_hover() {
    let t = saved(&format!(
        "{DARK}
         ._card_38c6c04:not(:hover) {{ background: #400000 !important; }}
         ._card_38c6c04:HOVER {{ background: #203040; }}
         ._tableRow_299a426:not(:hover) {{ background: #400000 !important; }}
         ._tableRow_299a426:HOVER {{ background: #102030; }}"
    ));
    near(
        &t["dark"]["boxes"]["card_hover"]["fill"],
        [0x20, 0x30, 0x40],
    );
    near(
        &t["dark"]["boxes"]["song_hover"]["fill"],
        [0x10, 0x20, 0x30],
    );

    let t_act = saved(&format!(
        "{DARK}
         ._tableRow_299a426:not(:active) {{ background: #400000 !important; }}
         ._tableRow_299a426:ACTIVE {{ background: #304050; }}"
    ));
    near(
        &t_act["dark"]["palette"]["surface_active"],
        [0x30, 0x40, 0x50],
    );
}

#[test]
fn stray_closing_delimiters_do_not_swallow_following_declarations() {
    let t = saved(&format!(
        "{DARK}:root {{ --bad: ))]; --ok: #203040; }}
         #sidebar {{ background: var(--ok); }}"
    ));
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
}

#[test]
fn trailing_garbage_and_unclosed_parens_are_rejected_in_values_and_supports() {
    for bad in [
        "background-color: rgb(64, 0, 0) junk",
        "background-color: rgb(64, 0, 0",
        "background-color: light-dark(#400000, #400000) junk",
        "background-color: light-dark(#400000, #400000",
    ] {
        let t = saved(&format!(
            "{DARK}#sidebar {{ background-color: #203040; }} #sidebar {{ {bad}; }}"
        ));
        assert_eq!(t["dark"]["regions"]["sidebar"]["fill"], "#203040", "{bad}");
    }
    for cond in [
        "@supports selector(a) junk",
        "@supports selector(a",
        "@supports (color: rgb(255, 0, 0) junk)",
        "@supports (color: light-dark(red, blue) junk)",
    ] {
        let t = saved(&format!(
            "{DARK}#sidebar {{ background: #203040; }}
             {cond} {{ #sidebar {{ background: #400000; }} }}"
        ));
        assert_eq!(t["dark"]["regions"]["sidebar"]["fill"], "#203040", "{cond}");
    }
    // Valid CSS custom properties with underscores and non-ASCII ident chars stay supported.
    for cond in ["@supports (--my_var: 1)", "@supports (--thème_1: red)"] {
        let t = saved(&format!(
            "{DARK}#sidebar {{ background: #203040; }}
             {cond} {{ #sidebar {{ background: #104060; }} }}"
        ));
        assert_eq!(t["dark"]["regions"]["sidebar"]["fill"], "#104060", "{cond}");
    }
}

#[test]
fn unparseable_media_units_evaluate_to_unknown_not_true() {
    for cond in [
        "@media (max-width: 60ch)",
        "@media (min-width: 60ch)",
        "@media (min-resolution: 2dpcm)",
        "@media (max-resolution: 2dpcm)",
        "@media not (max-width: 60ch)",
    ] {
        let t = saved(&format!(
            "{DARK}#sidebar {{ background: #203040; }}
             {cond} {{ #sidebar {{ background: #400000; }} }}"
        ));
        assert_eq!(t["dark"]["regions"]["sidebar"]["fill"], "#203040", "{cond}");
    }
}

#[test]
fn layer_statement_is_case_and_whitespace_insensitive() {
    for stmt in [
        "@LAYER base, theme;",
        "@Layer\tbase, theme;",
        "@layer\nbase, theme;",
    ] {
        let t = saved(&format!(
            "{stmt}
             @layer theme {{ :root {{ --bar: #203040; }} }}
             @layer base {{ :root {{ --bar: #400000; }} }}
             #sidebar {{ background: var(--bar); }}
             {DARK}"
        ));
        near(&t["dark"]["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
    }
}

#[test]
fn coincident_repeating_gradient_stops_do_not_produce_transparent_nan() {
    let stops: String = (0..40).map(|_| ", #305070 0%").collect();
    let t = saved(&format!(
        "body, #main {{ background: repeating-linear-gradient(90deg, #305070 0%{stops}); }}"
    ));
    let bg = &t["dark"]["background"];
    assert!(
        bg.to_string().contains("#305070"),
        "coincident repeating stops must preserve stop color instead of NaN/TRANSPARENT: {bg}"
    );
}
