//! The font a theme draws the app's words in, and the faces it brings along
//! for it.

use std::collections::HashSet;

use crate::ui::plugin_slots::css::{self, Family, Generic};

use super::super::fonts::WebFont;
use super::super::schema::{FontStyle, sanitize_font_family};
use super::looks::Looks;
use super::page::View;
use super::parse::parse_declarations;

/// The words the app's font is read from: the font of a single heading or
/// button is not the app's.
const WORDS: &[&str] = &[
    "theme-roles:text",
    "page-title",
    "card-title-text:0",
    "card-subtitle:0",
    "tile-text:0:title",
    "row:album:55:1:title-text",
    "row:album:55:1:artist:0",
    "theme-roles:secondary",
];

/// How many `@font-face` families are looked for in the rules.
const MAX_FAMILIES: usize = 64;

/// One `@font-face` rule for upright Latin text, all the app's own letters
/// are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FontFace {
    pub family: String,
    /// The installed fonts it takes before any address.
    local: Vec<String>,
    address: Option<String>,
    weight: Option<String>,
}

impl FontFace {
    pub(super) fn parse(body: &str) -> Option<Self> {
        let decls = parse_declarations(body);
        let get = |name: &str| {
            let found = decls.iter().rev().find(|(k, ..)| k == name);
            found.map(|(_, v, _)| v.trim())
        };
        let style = get("font-style").unwrap_or("").to_ascii_lowercase();
        if style.starts_with("italic")
            || style.starts_with("oblique")
            || !get("unicode-range").is_none_or(holds_latin)
        {
            return None;
        }
        let mut face = Self {
            family: sanitize_font_family(get("font-family")?)?,
            local: Vec::new(),
            address: None,
            weight: get("font-weight").map(Into::into),
        };
        for source in css::split_top_iter(get("src")?, ',') {
            let mut words = css::words_iter(source);
            let first = words.next().unwrap_or("");
            if let Some(name) = css::func(first, "local") {
                face.local.extend(sanitize_font_family(name));
            } else if let Some(address) = css::func(first, "url")
                && !words.any(is_other_format)
            {
                let quotes = |c| matches!(c, '"' | '\'');
                face.address = Some(address.trim().trim_matches(quotes).into());
                break;
            }
        }
        Some(face)
    }
}

/// Formats no current browser reads either.
fn is_other_format(word: &str) -> bool {
    css::func(word, "format").is_some_and(|f| f.contains("embedded-opentype") || f.contains("svg"))
}

/// Whether a `unicode-range` has the letters of English in it.
fn holds_latin(ranges: &str) -> bool {
    let letter = u32::from('a');
    ranges.split(',').any(|range| {
        let Some(range) = range.trim().get(2..) else {
            return false;
        };
        let (from, to) = match range.split_once('-') {
            Some((from, to)) => (from.to_string(), to.to_string()),
            None => (range.replace('?', "0"), range.replace('?', "F")),
        };
        let at = |hex: &str| u32::from_str_radix(hex.trim(), 16).ok();
        at(&from)
            .zip(at(&to))
            .is_some_and(|(from, to)| (from..=to).contains(&letter))
    })
}

/// Whether a rule names one of `faces` other than those the app's font
/// `takes`.
pub(super) fn others_used(faces: &[FontFace], takes: &[String], rules: &[String]) -> bool {
    let mut seen = HashSet::new();
    faces
        .iter()
        .map(|f| f.family.to_ascii_lowercase())
        .filter(|family| !takes.contains(family) && seen.insert(family.clone()))
        .take(MAX_FAMILIES)
        .any(|family| rules.iter().any(|u| u.contains(&family)))
}

/// TIDAL's own fonts, which are always there on its page.
fn is_tidals(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("nationale") || name.starts_with("square sans text")
}

#[derive(Debug, Default)]
pub(super) struct AppFont {
    pub style: FontStyle,
    pub family: Option<String>,
    pub web_fonts: Vec<WebFont>,
    /// The families the theme's rule names, in lower case.
    pub takes: Vec<String>,
}

/// The app's font: what most of [`WORDS`] are written in. An installed font
/// is told by its name, so that the list means the same on every computer.
pub(super) fn app_font(looks: &Looks, faces: &[FontFace]) -> AppFont {
    let mut lists: Vec<(Option<String>, usize)> = Vec::new();
    for key in WORDS {
        let Some(el) = looks.element(View::Browse, key) else {
            continue;
        };
        let list = looks
            .family(View::Browse, el)
            .filter(|v| v.themed)
            .map(|v| v.text);
        match lists.iter_mut().find(|(l, _)| *l == list) {
            Some((_, n)) => *n += 1,
            None => lists.push((list, 1)),
        }
    }
    let most = lists.iter().map(|(_, n)| *n).max();
    let list = lists
        .into_iter()
        .find(|(_, n)| Some(*n) == most)
        .and_then(|(list, _)| list)
        .unwrap_or_default();

    let mut font = AppFont::default();
    let mut names: Vec<String> = Vec::new();
    for entry in css::split_top_iter(&list, ',') {
        let Some(name) = sanitize_font_family(entry) else {
            continue;
        };
        if is_tidals(&name) {
            break;
        }
        font.takes.push(name.to_ascii_lowercase());
        let mine = || {
            faces
                .iter()
                .filter(|f| f.family.eq_ignore_ascii_case(&name))
        };
        names.extend(mine().flat_map(|f| f.local.iter().cloned()));
        let before = font.web_fonts.len();
        font.web_fonts.extend(mine().filter_map(|f| {
            Some(WebFont {
                family: name.clone(),
                src: f.address.clone()?,
                weight: f.weight.clone(),
            })
        }));
        if font.web_fonts.len() > before || mine().next().is_none() {
            names.push(name);
        }
    }
    let mut seen = HashSet::new();
    names.retain(|n| seen.insert(n.to_ascii_lowercase()));
    let list = names.join(", ");
    font.style = match css::family_list(&list).first() {
        None => FontStyle::Default,
        Some(Family::Generic(Generic::Monospace)) => FontStyle::Monospace,
        Some(Family::Generic(Generic::SystemUi)) => FontStyle::System,
        Some(_) => FontStyle::Custom,
    };
    if font.style == FontStyle::Custom {
        font.family = Some(list);
    } else {
        font.web_fonts.clear();
    }
    font
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_theme::schema::{CompatBadge, ThemeVariant};

    fn dark(css: &str) -> (ThemeVariant, CompatBadge) {
        let css = format!(":root {{ --wave-color-solid-base-fill: #101020; }}\n{css}");
        let (theme, report) =
            super::super::import_css("luna:font".into(), "Font".into(), None, None, &css);
        (theme.dark.expect("a dark side"), report.badge)
    }

    fn font(css: &str) -> (FontStyle, Option<String>) {
        let v = dark(css).0;
        (v.font, v.font_family)
    }

    #[test]
    fn the_apps_font_is_the_one_of_most_words() {
        let custom = |list: &str| (FontStyle::Custom, Some(list.to_string()));
        let default = (FontStyle::Default, None);
        for (css, wanted) in [
            (
                "* { font-family: \"Doto\", system-ui, sans-serif !important; }",
                custom("Doto, system-ui, sans-serif"),
            ),
            (
                ":root { --font: \"JetBrains Mono\", monospace; }
                 [class*=\"wave-text\"], [class*=\"title\"], [class*=\"subtitle\"], button {
                     font-family: var(--font) !important;
                 }",
                custom("JetBrains Mono, monospace"),
            ),
            (
                "* { font: italic 700 14px/1.4 \"Fira Sans\", sans-serif; }",
                custom("Fira Sans, sans-serif"),
            ),
            (
                "* { font-family: monospace; }",
                (FontStyle::Monospace, None),
            ),
            (
                "* { font-family: system-ui, \"Segoe UI\"; }",
                (FontStyle::System, None),
            ),
            // TIDAL's page box has a font of its own, so the body's reaches
            // no words; one heading's or a button's is not the app's.
            ("html, body { font-family: \"Refinery\"; }", default.clone()),
            (
                "button, input { font-family: \"Grotesk\"; }",
                default.clone(),
            ),
            (
                "* { font-family: nationale, \"Helvetica\", sans-serif; }",
                default.clone(),
            ),
            ("* { font-family: sans-serif !important; }", default),
        ] {
            assert_eq!(font(css), wanted, "{css}");
        }
    }

    #[test]
    fn a_theme_brings_the_faces_of_its_font() {
        let css = "
            @font-face { font-family: \"Body\"; src: local(\"Body Local\"),
                url(old.eot) format(\"embedded-opentype\"),
                url(\"https://a.example/400.woff2\") format(\"woff2\"),
                url(\"https://a.example/400.ttf\"); font-weight: 400; }
            @font-face { font-family: Body; font-weight: 700;
                src: url(data:application/font-woff;charset=utf-8;base64,d09GRg==) format('woff'); }
            @font-face { font-family: Body; font-style: italic;
                src: url(https://a.example/italic.woff2); }
            @font-face { font-family: Body; unicode-range: U+0400-04FF, U+20??;
                src: url(https://a.example/cyrillic.woff2); }
            @font-face { font-family: Installed; src: local('One'), local('Two'); }
            @font-face { font-family: Unused; src: url(https://a.example/unused.woff2); }
            * { font-family: \"body\", Installed, monospace !important; }";
        let (v, badge) = dark(css);
        assert_eq!(v.font, FontStyle::Custom);
        assert_eq!(
            v.font_family.as_deref(),
            Some("Body Local, body, One, Two, monospace")
        );
        let face = |src: &str, weight: &str| WebFont {
            family: "body".into(),
            src: src.into(),
            weight: Some(weight.into()),
        };
        assert_eq!(
            v.web_fonts,
            [
                face("https://a.example/400.woff2", "400"),
                face(
                    "data:application/font-woff;charset=utf-8;base64,d09GRg==",
                    "700"
                ),
            ]
        );
        assert_eq!(badge, CompatBadge::ExactCssImport);

        let (v, badge) = dark(
            "@font-face { font-family: Big; src: url(https://a.example/big.woff2); }
             h1 { font-family: Big; }",
        );
        assert_eq!((v.font, v.web_fonts.len()), (FontStyle::Default, 0));
        assert!(
            matches!(&badge, CompatBadge::VisualImportSimplified { notes } if notes.len() == 1),
            "{badge:?}"
        );
    }
}
