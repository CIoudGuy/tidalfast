//! Round 65: what the parity checker showed against TIDAL 2.47.0's captures,
//! proved with made-up themes (their own colours, TIDAL's classes and
//! anchors only) or with no theme.

/// TIDAL 2.47.0's hovered Play pill with no theme: its dark-mode
/// `--market-button-normal-variant-primary-rank-hover-state-background-
/// color`, white at 35 %, the words still #101010. Tidalfast drew a
/// near-white grey (0xd9) there.
#[test]
fn a_hovered_play_pill_is_tidals_white_at_35_percent_without_a_theme() {
    let palette = crate::theme::Palette::dark();
    assert!(!palette.themed);
    let (fill, ink) = crate::ui::collection::native_pill(&palette, true, 1.0);
    assert_eq!(fill, egui::Color32::from_white_alpha(89));
    assert_eq!(ink, egui::Color32::from_rgb(0x10, 0x10, 0x10));
    let (idle, _) = crate::ui::collection::native_pill(&palette, true, 0.0);
    assert_eq!(idle, egui::Color32::WHITE);
}
