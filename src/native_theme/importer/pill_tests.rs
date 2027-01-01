//! The looks a theme gives single entries, tiles, rows and cards: at rest,
//! under the pointer and for the page that is open.

use super::cascade_tests::{DARK, near, saved};

/// The boxes of `rules` on top of a plain dark page.
fn boxes(rules: &str) -> serde_json::Value {
    saved(&format!("{DARK}{rules}"))["dark"]["boxes"].clone()
}

#[test]
fn the_sidebars_entries_have_a_themes_pills() {
    let entries = &boxes(
        "._navigationItem_4e9deae { border-radius: 14px; background: #301020; margin-bottom: 8px; }
         ._navigationItem_4e9deae ._title_f46b277 { color: #ffe0f0; }
         ._navigationItem_4e9deae:hover { background-color: #502040; }
         ._navigationItem_4e9deae:hover ._title_f46b277 { color: #fff0ff; }
         ._navigationItem_4e9deae._selected_29027d1 {
             background: #f0a0e0; box-shadow: inset 0 0 14px #ff60c0; }
         ._selected_29027d1 ._title_f46b277._title_f46b277 { color: #301020; }",
    )["entries"];
    for (state, fill, ink) in [
        ("idle", [0x30, 0x10, 0x20], [0xff, 0xe0, 0xf0]),
        ("hover", [0x50, 0x20, 0x40], [0xff, 0xf0, 0xff]),
        ("open", [0xf0, 0xa0, 0xe0], [0x30, 0x10, 0x20]),
    ] {
        near(&entries[state]["fill"], fill);
        near(&entries[state]["ink"], ink);
        assert_eq!(entries[state]["radius"], 14.0, "{state}");
    }
    assert_eq!(entries["gap"], 8.0);
    assert_eq!(entries["open"]["glow"]["blur"], 14.0);
    assert!(entries["idle"]["glow"].is_null());
}

/// TIDAL's own entries keep what a theme does not name.
#[test]
fn entries_a_theme_only_rounds_keep_tidals_colours() {
    let entries = &boxes("._navigationItem_4e9deae { border-radius: 4px; }")["entries"];
    for state in ["idle", "hover", "open"] {
        assert_eq!(entries[state]["radius"], 4.0, "{state}");
        assert!(entries[state]["fill"].is_null(), "{state}");
        assert!(entries[state]["ink"].is_null(), "{state}");
    }
    assert!(boxes("#sidebar { background: #203040; }")["entries"].is_null());
}

#[test]
fn a_wide_gradient_keeps_its_colours() {
    let tile = |image: &str| {
        boxes(&format!(
            "._shortcutItem_6c8e7b4 {{ background-image: linear-gradient({image}); }}"
        ))["tiles"]
            .clone()
    };
    let wide = tile("90deg, #ff2080, #2060ff");
    assert_eq!(wide["ramp"]["angle"], 90.0);
    let colours = &wide["ramp"]["colors"];
    near(&colours[0], [0xff, 0x20, 0x80]);
    near(&colours[5], [0x20, 0x60, 0xff]);
    near(&wide["fill"], [0x90, 0x40, 0xc0]);
    // One colour does for these.
    let narrow = tile("90deg, #402050, #482858");
    assert!(narrow["ramp"].is_null());
    near(&narrow["fill"], [0x44, 0x24, 0x54]);
    let menu = boxes(
        r#"[data-test="contextmenu"] { background: linear-gradient(200deg, #ff80d0, #80c0ff); }"#,
    );
    assert_eq!(menu["menu"]["angle"], 200.0);
}

#[test]
fn rows_and_cards_change_under_the_pointer() {
    let rests = boxes(
        "._tableRow_299a426 { background: #202830; }
         ._tableRow_299a426:hover { background: #202830; }
         ._card_38c6c04 { background: #202830; }",
    );
    assert!(rests["song_hover"].is_null() && rests["card_hover"].is_null());
    let lit = boxes(
        "._tableRow_299a426:hover { background: #702050; border-radius: 11px; }
         ._card_38c6c04 { background: #202830; }
         ._card_38c6c04:hover { background: linear-gradient(90deg, #f0c0ff, #80e0ff); }
         ._card_38c6c04:hover ._titleText_9e9bb51 { color: #201030; }",
    );
    near(&lit["song_hover"]["fill"], [0x70, 0x20, 0x50]);
    assert_eq!(lit["song_hover"]["radius"], 11.0);
    let card = &lit["card_hover"];
    near(&card["ramp"]["colors"][0], [0xf0, 0xc0, 0xff]);
    near(&card["fill"], [0xb8, 0xd0, 0xff]);
    near(&card["ink"], [0x20, 0x10, 0x30]);
}
