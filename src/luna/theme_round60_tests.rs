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
