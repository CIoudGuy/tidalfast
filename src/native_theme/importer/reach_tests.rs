//! Which rules make up a theme's look: the ones a browser applies, in the
//! mode, the state and the place they are written for.

use super::cascade_tests::{DARK, near, saved};

/// The dark look of `rule` on top of a plain dark page.
fn dark(rule: &str) -> serde_json::Value {
    saved(&format!("{DARK}{rule}"))["dark"].clone()
}

#[track_caller]
fn says_nothing(rule: &str) {
    let (with, without) = (dark(rule), dark(""));
    for part in ["regions", "palette", "player_bar", "sidebar", "background"] {
        assert_eq!(with[part], without[part], "{part} of {rule}");
    }
}

#[test]
fn a_rule_for_a_state_a_part_is_not_in_is_not_guessed_by_name() {
    for selector in [
        "#footerPlayer.is-fullscreen",
        ".is-fullscreen #footerPlayer",
        r#"[data-test="footer-player"][data-test-playback-state="PAUSED"]"#,
        r#"#sidebar[aria-hidden="true"]"#,
        r#"[class*="_sidebar_"][class*="_collapsed_"]"#,
        "body.fullscreen #sidebar",
        r#"#main[data-page="settings"]"#,
        "#playQueueSidebar[data-empty]",
        r#"[data-test="contextmenu"][aria-disabled="true"]"#,
        "#mainHeader.scrolled",
    ] {
        says_nothing(&format!("{selector} {{ background: #7a1f3d; }}"));
    }
}

#[test]
fn a_class_of_an_older_build_is_still_guessed_by_name() {
    let t = dark(".sidebar { background: #7a1f3d; }");
    near(&t["regions"]["sidebar"]["fill"], [0x7a, 0x1f, 0x3d]);
}

#[test]
fn a_rule_for_the_light_mode_stays_out_of_the_dark_look() {
    for selector in [
        r#"[data-theme="light"] #sidebar"#,
        r#":root[data-theme="light"] #sidebar"#,
        ".light #sidebar",
        ".light ._sidebar_1a2b3c4",
        // A class no page has any more, under the mark of the other mode.
        ".light-mode .sidebar",
    ] {
        says_nothing(&format!("{selector} {{ background: #f4efe6; }}"));
    }
    says_nothing(r#":root[data-theme="light"] { --wave-color-solid-base-fill: #f4efe6; }"#);
    says_nothing("html.light { background: #f4efe6; color: #101010; }");
}

#[test]
fn a_theme_that_marks_its_modes_on_the_page_has_both() {
    const LIGHT: &str = "--wave-color-solid-base-fill: #f4efe6;
        --wave-color-solid-contrast-fill: #221a10;";
    for mark in [
        r#"[data-theme="light"]"#,
        ":root.light",
        ".light-mode",
        r#":root:not([data-theme="dark"])"#,
    ] {
        let t = saved(&format!(
            ":root {{ --wave-color-solid-base-fill: #14181d;
                --wave-color-solid-contrast-fill: #e8eef4; }}
             {mark} {{ {LIGHT} }}"
        ));
        assert_eq!(t["mode"], "adaptive", "{mark}");
        near(&t["dark"]["palette"]["window"], [0x14, 0x18, 0x1d]);
        near(&t["light"]["palette"]["window"], [0xf4, 0xef, 0xe6]);
        near(&t["light"]["palette"]["text"], [0x22, 0x1a, 0x10]);
    }
}

#[test]
fn a_part_guessed_by_name_in_one_mode_has_two_looks() {
    let t = saved(&format!(
        "{DARK}.sidebar {{ background: #7a1f3d; }}
         [data-theme=\"light\"] .sidebar {{ background: #f4efe6; }}"
    ));
    assert_eq!(t["mode"], "adaptive");
    near(&t["dark"]["regions"]["sidebar"]["fill"], [0x7a, 0x1f, 0x3d]);
    near(
        &t["light"]["regions"]["sidebar"]["fill"],
        [0xf4, 0xef, 0xe6],
    );
}

#[test]
fn a_rule_for_the_other_mode_that_reaches_no_part_changes_no_mode() {
    let t = saved(&format!("{DARK}.light .badge {{ color: red; }}"));
    assert_eq!(t["mode"], "dark");
}

#[test]
fn a_guess_by_name_never_overrides_a_rule_that_matched() {
    let t = dark(
        "#footerPlayer { inset: auto 0 0 0; border-radius: 0; margin: 0; }
         .player--gAOQG { bottom: 20px; left: 20px; right: 20px;
             border-top-left-radius: 20px; border-top-right-radius: 20px; }",
    );
    assert_eq!(t["player_bar"]["kind"], "docked", "{}", t["player_bar"]);
}

#[test]
fn a_scoped_rule_stays_in_its_scope() {
    let t = dark(
        "@scope (#footerPlayer) {
             :scope { background: #203040; }
             :scope::before, :scope::after { display: none; }
             #sidebar { background: #400000; }
         }
         @scope (._sidebarWrapper_2f256ce) { #sidebar { background: #102030; } }",
    );
    near(&t["regions"]["player_bar"]["fill"], [0x20, 0x30, 0x40]);
    near(&t["regions"]["sidebar"]["fill"], [0x10, 0x20, 0x30]);
    assert!(t["regions"]["topbar"]["fill"].is_null(), "{t}");
}

#[test]
fn a_test_for_another_engine_or_window_fails() {
    for condition in [
        "@supports (font: -apple-system-body)",
        "@supports (-webkit-backdrop-filter: none)",
        "@supports (color: no-colour)",
        "@supports selector(:no-such-state)",
        "@media (display-mode: fullscreen)",
        "@media (min-resolution: 2dppx)",
        "@media (width: 500px)",
        "@media (no-such-feature: 1)",
        "@media not (no-such-feature: 1)",
        "@media (color-gamut: p3)",
    ] {
        says_nothing(&format!(
            "{condition} {{ #sidebar {{ background: #400000; }} }}"
        ));
    }
    for condition in [
        "@supports (color: color-mix(in srgb, red, blue)) and (backdrop-filter: blur(1px))",
        "@supports selector(:has(a))",
        "@media (min-resolution: 1dppx) and (color)",
        "@media screen and (scripting: enabled)",
        "@media not print",
        "@media (no-such-feature) or (hover)",
        "@container not style(--compact: on)",
        "@container page (min-width: 300px)",
    ] {
        let t = dark(&format!(
            "{condition} {{ #sidebar {{ background: #203040; }} }}"
        ));
        assert_eq!(t["regions"]["sidebar"]["fill"], "#203040", "{condition}");
    }
}

#[test]
fn a_rule_with_a_selector_no_browser_reads_is_dropped_whole() {
    for selector in [
        "#sidebar, #main:no-such-state",
        "#sidebar, ::-moz-selection",
        "#sidebar,",
        "#sidebar:not(:no-such-state)",
        "#sidebar:hoverd",
    ] {
        says_nothing(&format!("{selector} {{ background: #400000; }}"));
    }
    // Lists inside `:is()` forgive, and Chromium takes any `::-webkit-` name.
    for selector in [
        "#sidebar, a::-webkit-any-name",
        ":is(#sidebar, :no-such-state)",
        r#"#sidebar:not([style*="translate(-"])"#,
    ] {
        let t = dark(&format!("{selector} {{ background: #203040; }}"));
        assert_eq!(t["regions"]["sidebar"]["fill"], "#203040", "{selector}");
    }
}

#[test]
fn a_rule_after_a_stray_brace_or_semicolon_is_lost() {
    says_nothing(".x { color: red; } } #sidebar { background: #400000; }");
    says_nothing(".x { color: red; }; #sidebar { background: #400000; }");
    let t = dark(r#"@charset "utf-8"; @import url(x.css); #sidebar { background: #203040; }"#);
    near(&t["regions"]["sidebar"]["fill"], [0x20, 0x30, 0x40]);
}

#[test]
fn a_bracket_or_a_semicolon_in_a_string_ends_nothing() {
    for content in [r#"":)""#, r#""(;""#, r#""\"(""#] {
        let t = dark(&format!(
            "#sidebar {{ --face: {content}; background: #203040; }}"
        ));
        assert_eq!(t["regions"]["sidebar"]["fill"], "#203040", "{content}");
    }
    let t = dark(r#"body { #sidebar:not([title="a, b"]) { background: #203040; } }"#);
    assert_eq!(t["regions"]["sidebar"]["fill"], "#203040");
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_rule() {
    let t = saved("\u{feff}:root { --bg: #203040; } body, #main { background: var(--bg); }");
    near(&t["dark"]["palette"]["window"], [0x20, 0x30, 0x40]);
}

#[test]
fn a_round_player_bar_leaves_the_corners_of_cards_alone() {
    let t = dark("#footerPlayer { border-radius: 20px; bottom: 12px; left: 12px; right: 12px; }");
    assert_eq!(t["corners"], "default");
}

#[test]
fn a_play_button_whose_glass_or_opacity_alone_is_set_keeps_its_fill() {
    for rule in [
        "* { backdrop-filter: none !important; }",
        "button { opacity: 0.9; background-image: none; }",
    ] {
        let t = dark(rule);
        assert!(t["button"].is_null(), "{rule}: {}", t["button"]);
    }
}

#[test]
fn a_faint_tint_does_not_hide_the_progress_line() {
    // Some themes stretch the line over the whole bar; the app's stays thin.
    let t = dark(r#"[data-test="progress-indicator"] { background: rgba(255, 255, 255, 0.08); }"#);
    assert!(t["progress"].is_null(), "{}", t["progress"]);
    let t = dark(r#"[data-test="progress-indicator"] { background: rgba(200, 40, 40, 0.8); }"#);
    assert!(t["progress"].is_string());
    assert!(t["progress_tint"].is_null());
}

/// The slider taken out of its row and laid over the bar, as several themes
/// do it: its faint tint is the bar's, up to where the song is.
#[test]
fn a_line_stretched_over_the_player_bar_tints_it() {
    let line = r#"[data-test="progress-indicator"] { background: rgba(255, 255, 255, 0.08); }"#;
    for bar in [
        "position: fixed; top: -75px; width: 98vw; height: 100px;",
        "position: absolute; top: 0; width: 100%; height: var(--miniPlayerHeight);",
        "position: fixed; inset: 0; width: auto; height: auto;",
    ] {
        let t = dark(&format!(
            r#"[aria-label="Progress bar"] {{ {bar} }} {line}"#
        ));
        near(&t["progress_tint"], [255; 3]);
        assert!(t["progress"].is_null(), "{bar}");
    }
    for bar in [
        "height: 100px;",
        "position: relative; top: 2px; height: 6px;",
    ] {
        let t = dark(&format!("#progressBar {{ {bar} }} {line}"));
        assert!(t["progress_tint"].is_null(), "{bar}");
    }
}

#[test]
fn a_heading_does_not_colour_every_word() {
    let t = dark(r#"h1, [class*="_pageTitle_"], [data-test="title"] { color: #d8ff90; }"#);
    assert!(t["palette"]["text"].is_null(), "{}", t["palette"]);
}

#[test]
fn a_row_in_one_colour_says_nothing_of_the_second_rank() {
    let t = dark(r#"[data-test="tracklist-row"] * { color: #d3d3d3; }"#);
    near(&t["palette"]["text"], [0xd3; 3]);
    assert!(t["palette"]["secondary"].is_null(), "{}", t["palette"]);
    let t = dark(
        r#"[data-test="tracklist-row"] * { color: #d3d3d3; }
           [data-test="tracklist-row"] a { color: #90a0b0 !important; }"#,
    );
    near(&t["palette"]["secondary"], [0x90, 0xa0, 0xb0]);
}

#[test]
fn tidals_own_dark_colours_stay_off_a_light_page() {
    const LIGHT: &str = "body, #main { background: #fafafa; color: #101010; }\n";
    for (selector, part) in [
        (r#"[data-test="contextmenu"]"#, "menu"),
        ("#playQueueSidebar", "queue"),
        ("#footerPlayer", "player_bar"),
    ] {
        // Another glass, and no word on the colour.
        let rule = format!("{selector} {{ backdrop-filter: blur(5px); }}");
        for page in ["", LIGHT] {
            let t = saved(&format!("{page}{rule}"));
            let region = &t["light"]["regions"][part];
            assert!(region["fill"].is_null(), "{page}{rule}: {region}");
            assert_eq!(region["blur_px"], 5.0);
        }
        assert!(dark(&rule)["regions"][part]["fill"].is_string(), "{rule}");
    }
    let t = saved("#playQueueSidebar { background-color: rgba(230, 230, 240, 0.25); }");
    near(&t["light"]["regions"]["queue"]["fill"], [230, 230, 240]);
}

#[test]
fn a_rule_that_changes_no_colour_leaves_both_looks() {
    for rule in [
        "border-radius: 20px;",
        "backdrop-filter: none;",
        // What lies under it is as black.
        "background: transparent;",
    ] {
        let t = saved(&format!("#sidebar {{ {rule} }}"));
        assert_eq!(t["mode"], "adaptive", "{rule}");
    }
    assert_eq!(saved("#sidebar { background: #000; }")["mode"], "dark");
}

#[test]
fn a_rule_that_shows_nothing_makes_no_box_of_a_card() {
    for rule in [
        "* { backdrop-filter: none !important; }",
        "a, button { background: none !important; }",
    ] {
        assert_eq!(
            dark(rule)["regions"]["cards"],
            dark("")["regions"]["cards"],
            "{rule}"
        );
    }
}

#[test]
fn a_menu_that_shows_the_page_has_its_colour() {
    let menu = |rule: &str| {
        let t = dark(&format!(r#"[data-test="contextmenu"] {{ {rule} }}"#));
        t["regions"]["menu"].clone()
    };
    let clear = menu("background: transparent;");
    near(&clear["fill"], [0x10; 3]);
    assert_eq!(clear["opacity"], 1.0);
    let half = menu("background: rgba(90, 120, 200, 0.5);");
    near(&half["fill"], [53, 68, 108]);
    assert_eq!(half["opacity"], 1.0);
    let glass = menu("background: transparent; backdrop-filter: blur(20px);");
    assert_eq!(glass["opacity"], 0.0);
}

#[test]
fn the_outermost_glass_is_the_one_that_blurs_the_page() {
    let t =
        dark("#footerPlayer { background: rgba(20, 20, 40, 0.4); backdrop-filter: blur(9px); }");
    assert_eq!(t["regions"]["player_bar"]["blur_px"], 9.0);
    // No browser TIDAL runs in takes the old name.
    let t =
        dark("#sidebar { background: rgba(20, 20, 40, 0.4); -webkit-backdrop-filter: blur(9px); }");
    assert_eq!(t["regions"]["sidebar"]["blur_px"], 0.0);
}

#[test]
fn glass_in_a_box_with_glass_lays_the_boxs_colour_over_it_again() {
    let t = dark(
        "#footerPlayer { background: rgba(122, 31, 61, 0.5); backdrop-filter: blur(4px); }
         #footerPlayer::before { display: none; }
         #footerPlayer::after { background: none; }",
    );
    let bar = &t["regions"]["player_bar"];
    near(&bar["fill"], [159, 20, 66]);
    let opacity = bar["opacity"].as_f64().unwrap();
    assert!((opacity - 0.75).abs() < 0.02, "{bar}");
}

#[test]
fn tidals_glass_brightens_the_colour_under_it_as_in_a_browser() {
    let t = dark("#footerPlayer { background: #7a1f3d; }");
    near(&t["regions"]["player_bar"]["fill"], [0x47, 0x21, 0x2e]);
}

#[test]
fn words_of_another_colour_on_one_part_are_that_parts() {
    let css = "body { color: #f0f0ff; }
        [data-test=\"contextmenu\"] { background: #ff8fa0; }
        [data-test=\"contextmenu\"] span { color: black !important; }";
    let t = dark(css);
    assert_eq!(t["words"]["menu"]["text"], "#000000", "{}", t["words"]);
    assert!(t["words"].get("queue").is_none(), "{}", t["words"]);

    // One colour for all words is the page's.
    let t = dark("*, span { color: #e8d8ff !important; }");
    near(&t["palette"]["text"], [0xe8, 0xd8, 0xff]);
    let own = t["words"].as_object();
    let texts = own.map(|w| w.values().filter(|w| w.get("text").is_some()).count());
    assert_eq!(texts.unwrap_or(0), 0, "{}", t["words"]);
}
