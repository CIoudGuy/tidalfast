//! The faces a native theme draws the app's text in, for the font loader
//! ([`super::fonts_tick`]).

use std::hash::{DefaultHasher, Hash, Hasher};

use super::{css, pick_family};
use crate::luna::dom::FontSource;
use crate::native_theme::{ResolvedTheme, WebFont};

/// The active theme's own faces that its `font-family` list names, with a
/// hash of them, worked out once per theme: a face can be a `data:` font of
/// some megabytes.
#[derive(Default)]
pub(super) struct ThemeFaces {
    version: u64,
    pub(super) faces: Vec<FontSource>,
    pub(super) hash: u64,
}

impl ThemeFaces {
    pub(super) fn update(&mut self, theme: Option<&ResolvedTheme>) {
        let version = crate::native_theme::version();
        if std::mem::replace(&mut self.version, version) == version {
            return;
        }
        let listed = theme
            .and_then(ResolvedTheme::font_list)
            .map(css::family_list)
            .unwrap_or_default();
        // By the list's own spelling, which the loader goes by.
        let named = |family: &str| {
            listed.iter().find_map(|f| match f {
                css::Family::Named(n) if n.eq_ignore_ascii_case(family) => Some(n.clone()),
                _ => None,
            })
        };
        let mut hasher = DefaultHasher::new();
        self.faces.clear();
        for face in theme.iter().flat_map(|t| &t.web_fonts) {
            if let Some(family) = named(&face.family) {
                face.hash(&mut hasher);
                self.faces.push(FontSource {
                    family,
                    src: face.src.clone(),
                    weight: face.weight.clone(),
                });
            }
        }
        self.hash = hasher.finish();
    }
}

/// Whether this computer has a face for a `font-family` list; none until the
/// installed families are known (the first font a theme names has them read,
/// off the UI thread), or where the theme brings one of its own (`brought`).
pub(in crate::ui) fn list_installed(list: &str, brought: &[WebFont]) -> Option<bool> {
    let list = css::family_list(list);
    let brings = |name: &str| brought.iter().any(|f| f.family.eq_ignore_ascii_case(name));
    if list
        .iter()
        .any(|f| matches!(f, css::Family::Named(name) if brings(name)))
    {
        return None;
    }
    crate::fonts::known_family("")?;
    let has = &mut |name: &str| crate::fonts::known_family(name) == Some(true);
    Some(pick_family(&list, has).is_some())
}

#[cfg(test)]
#[path = "theme_faces_tests.rs"]
mod tests;
