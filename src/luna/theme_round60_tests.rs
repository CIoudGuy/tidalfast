//! Round 60: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only).

use super::dom_anchors;

/// TIDAL lays an album's header in its `ALBUM_HEADER` module, 48 above the
/// songs' `ALBUM_ITEMS` module (`margin-bottom: var(--pageBottomMargin)`).
/// A theme's bottom margin on the module moves the songs (Tidalify's
/// `._defaultStyles_a1b9da9 { margin-bottom: 65px !important }`: the list's
/// header 17 lower in the parity checker's replay). The module had no
/// stand-in, so the songs stayed where they were. The header stays.
#[test]
fn an_albums_header_modules_bottom_margin_moves_the_songs() {
    use super::theme_round41_tests as r41;
    use dom_anchors::keys::{PAGE_DATA, PAGE_HEADER_MODULE};
    let css = r#"/* {"name": "Roomy header"} */
.tidal-ui__occlusion.ALBUM_HEADER { margin-bottom: 70px; outline-color: rgb(1, 2, 3); }
"#;
    let (plain, themed) = r41::plain_and_themed("roomy-header.css", css, PAGE_HEADER_MODULE);
    let header = "list:album:alb0:header";
    let (was, now) = (r41::top(&plain, header), r41::top(&themed, header));
    assert!(
        r41::near(now, was + 22.0),
        "the songs 22 down: {was} -> {now}"
    );
    assert!(
        r41::near(r41::top(&themed, PAGE_DATA), r41::top(&plain, PAGE_DATA)),
        "the header stays"
    );
    // The module wraps the header box, as TIDAL's does.
    assert!(
        r41::near(
            r41::top(&themed, PAGE_HEADER_MODULE),
            r41::top(&themed, dom_anchors::keys::PAGE_HEADER_BOX)
        ),
        "the module round the header box"
    );
}

/// TIDAL's context menu is a fixed `rgb(45, 45, 45)` (`._contextMenu_8606b2d
/// { background-color: rgb(45, 45, 45) }`): a dark theme that paints the
/// page and sets the root surface tokens (Tidalify's black
/// `--wave-color-solid-base-brighter`) leaves it grey in TIDAL (the parity
/// checker's replay). Tidalfast drew the menu in the token's black. A rule
/// for the menu still colours it.
#[test]
fn a_dark_themes_tokens_leave_tidals_menu_grey() {
    use crate::theme::Palette;
    use crate::ui::plugin_dom as pd;
    let tokens = r#"/* {"name": "Inky tokens"} */
:root { --wave-color-solid-base-fill: rgb(20, 22, 24); --wave-color-solid-base-brighter: rgb(2, 3, 4); --wave-color-solid-base-brightest: rgb(6, 7, 8); }
#main { background-color: var(--wave-color-solid-base-fill); }
"#;
    let o = super::theme_round38_tests::overlay(
        "inky-tokens.css",
        tokens,
        &dom_anchors::sample_frame(),
        dom_anchors::keys::MAIN,
    );
    let p = pd::themed(&Palette::dark(), &o);
    assert!(
        p.dark && p.themed && !p.tidal_dark(),
        "a painted dark theme"
    );
    assert_eq!(p.menu_bg(), Palette::TIDAL_MENU, "TIDAL's grey menu");
    let ruled = format!("{tokens}._contextMenu_8606b2d {{ background-color: rgb(60, 20, 90); }}\n");
    let o = super::theme_round38_tests::overlay(
        "inky-menu.css",
        &ruled,
        &dom_anchors::sample_frame(),
        dom_anchors::keys::THEME_MENU,
    );
    let p = pd::themed(&Palette::dark(), &o);
    assert_eq!(
        p.menu_bg(),
        egui::Color32::from_rgb(60, 20, 90),
        "the rule's colour"
    );
}

/// TIDAL blurs a playlist's header art box 50 points at the size the box
/// shows the cover: a theme that makes the box larger (Lunallena's
/// `[class*="dataContainer"]::before { height: 100% }` on its 2377-wide
/// page, 1153 high) shows the cover larger, so its shapes (the mountains,
/// the tree) stay where Tidalfast's fixed wash, made for a cover about 1280
/// wide, smeared them. The cover is now blurred by 50 at the box's size, as
/// a theme's own blur already was.
#[test]
fn a_playlists_header_art_is_blurred_at_the_size_its_box_shows_it() {
    use super::dom::DomOverlay;
    use super::theme_round41_tests as r41;
    let css = "/* {\"name\": \"Tall list art\"} */ [class*=\"dataContainer\"]::before { height: 100% !important; } [class^=\"_dataContainer_\"] { scrollbar-width: none; }";
    let (ctx, mut app) = r41::demo_app("playlist:pl0", None);
    let plain = r41::drawn(
        &ctx,
        &mut app,
        DomOverlay {
            version: 1,
            ..DomOverlay::default()
        },
    );
    let mut o = r41::styled(
        "tall-list-art.css",
        css,
        &plain,
        dom_anchors::keys::PAGE_DATA,
    );
    o.version = 2;
    crate::ui::hold_cover_backdrop_for_test(&mut app, &ctx);
    let _ = super::theme_round56_tests::shapes(&ctx, &mut app, Some(o.clone()));
    let held = app.softened_covers.hold_pending_blurs_for_test(&ctx);
    app.backend.shutdown();
    assert_eq!(held.len(), 1, "one blurred copy asked for: {held:?}");
    let sigma: f32 = held[0]
        .strip_prefix("blur:")
        .and_then(|k| k.split_once(':'))
        .and_then(|(s, _)| s.parse().ok())
        .expect("the sigma in the key");
    // 50 of a box about 1900 wide, on the 256-point copy.
    assert!((5.0..=8.0).contains(&sigma), "{}", held[0]);
}
