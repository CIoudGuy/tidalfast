//! For text a view keeps laid out from one frame to the next.
//!
//! Laid-out text points at its letters' pictures in the font texture. egui
//! makes that texture anew when fonts are set, when letters are smoothed
//! another way (dark against light), and when it is nearly full, and lets go
//! of the texts it keeps itself. A view that keeps its own has to let go of
//! them too: whatever letters lie in those places now would show in place of
//! the words.

use std::sync::Arc;

/// The font texture text was laid out for: a text of egui's own, which is
/// another one once egui let go of its texts.
#[derive(Clone, Debug)]
pub(super) struct FontStamp(Arc<egui::Galley>);

impl FontStamp {
    /// This frame's texture. Ask in every frame the kept text is drawn in:
    /// egui keeps a text for as long as each frame asks for it.
    pub(super) fn current(ctx: &egui::Context) -> Self {
        Self(ctx.fonts_mut(|fonts| {
            fonts.layout_no_wrap(
                String::new(),
                egui::FontId::default(),
                egui::Color32::PLACEHOLDER,
            )
        }))
    }
}

impl PartialEq for FontStamp {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
