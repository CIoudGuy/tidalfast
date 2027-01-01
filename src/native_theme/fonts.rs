//! The fonts a theme draws the app in: a `font-family` list, whose installed
//! families and generic ones (`system-ui`) the app looks up as a browser
//! does, and the faces the theme brings along itself.

use serde::{Deserialize, Serialize};

use super::resolve::ResolvedTheme;
use super::schema::{FontStyle, sanitize_font_family};

/// Two families at the interface's four weights.
const MAX_WEB_FONTS: usize = 8;
const MAX_FONT_FAMILIES: usize = 16;
const MAX_FONT_DATA_CHARS: usize = 2 * 1024 * 1024;

/// A face a theme brings along, as `@font-face` declares it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct WebFont {
    pub family: String,
    /// An `https://` address or a `data:` font.
    pub src: String,
    /// Its `font-weight` as written; the regular weight when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<String>,
}

impl WebFont {
    fn is_safe(&self) -> bool {
        let src = self.src.as_str();
        let plain = |c: char| !c.is_whitespace() && !c.is_control() && !"\"'()\\".contains(c);
        let source = if src.starts_with("data:") {
            src.len() <= MAX_FONT_DATA_CHARS && src.contains(";base64,")
        } else {
            src.len() <= 2048 && crate::luna::themes::is_safe_remote_https_url(src)
        };
        let weight = |w: &String| {
            w.len() <= 32
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || " .".contains(c))
        };
        source && src.chars().all(plain) && self.weight.as_ref().is_none_or(weight)
    }
}

/// A `font-family` list with every name [`sanitize_font_family`] lets pass.
pub(crate) fn sanitize_font_list(raw: &str) -> Option<String> {
    let names: Vec<String> = raw
        .split(',')
        .filter_map(sanitize_font_family)
        .take(MAX_FONT_FAMILIES)
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

pub(super) fn sanitize_web_fonts(fonts: &mut Vec<WebFont>) {
    for font in fonts.iter_mut() {
        font.family = sanitize_font_family(&font.family).unwrap_or_default();
        font.src = font.src.trim().to_string();
    }
    fonts.retain(|f| !f.family.is_empty() && f.is_safe());
    fonts.truncate(MAX_WEB_FONTS);
}

impl ResolvedTheme {
    /// The `font-family` list the app's text is drawn in, when the theme
    /// names one (its monospace look is the app's own face, set elsewhere).
    pub fn font_list(&self) -> Option<&str> {
        match self.font {
            FontStyle::Custom => self.font_family.as_deref(),
            FontStyle::System => Some("system-ui"),
            FontStyle::Default | FontStyle::Monospace => None,
        }
    }

    /// Whether the app's text is in a monospaced face, as far as the theme's
    /// list tells.
    pub fn is_monospaced(&self) -> bool {
        self.font == FontStyle::Monospace
            || self
                .font_list()
                .is_some_and(|l| l.split(',').any(|f| f.trim() == "monospace"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_font_list_keeps_its_order_and_only_plain_names() {
        let list = |raw: &str| sanitize_font_list(raw);
        assert_eq!(list(" \"Inter\" ").as_deref(), Some("Inter"));
        assert_eq!(
            list("\"JetBrains Mono\", 'Fira Code', monospace").as_deref(),
            Some("JetBrains Mono, Fira Code, monospace")
        );
        assert_eq!(
            list("../evil.ttf, C:\\Windows\\Fonts\\arial.ttf, Arial").as_deref(),
            Some("Arial")
        );
        assert_eq!(list(" , "), None);
    }

    #[test]
    fn a_themes_faces_come_from_the_web_over_https_or_along_with_it() {
        let face = |family: &str, src: &str, weight: Option<&str>| WebFont {
            family: family.into(),
            src: src.into(),
            weight: weight.map(Into::into),
        };
        let mut fonts = vec![
            face("\"Body\"", " https://a.example/b.woff2 ", Some("400 900")),
            face("Data", "data:font/woff2;base64,AAAA", None),
            face("Plain", "http://a.example/b.woff2", None),
            face("File", "file:///C:/Windows/Fonts/arial.ttf", None),
            face("Share", "\\\\server\\share\\a.ttf", None),
            face("Two", "https://a.example/a) url(https://b.example/", None),
            face("Weight", "https://a.example/b.woff2", Some("1;2")),
            face("", "https://a.example/b.woff2", None),
        ];
        sanitize_web_fonts(&mut fonts);
        assert_eq!(
            fonts,
            [
                face("Body", "https://a.example/b.woff2", Some("400 900")),
                face("Data", "data:font/woff2;base64,AAAA", None),
            ]
        );
        let mut many = vec![face("Many", "https://a.example/b.woff2", None); 40];
        sanitize_web_fonts(&mut many);
        assert_eq!(many.len(), MAX_WEB_FONTS);
    }

    #[test]
    fn web_fonts_reject_loopback_private_ipv6_and_credential_https_urls() {
        let face = |src: &str| WebFont {
            family: "Body".into(),
            src: src.into(),
            weight: None,
        };
        let mut fonts = vec![
            face("https://cdn.example/ok.woff2"),
            face("https://127.0.0.1/a.woff2"),
            face("https://localhost/a.woff2"),
            face("https://localhost./a.woff2"),
            face("https://sub.localhost/a.woff2"),
            face("https://10.0.0.1/a.woff2"),
            face("https://192.168.1.1/a.woff2"),
            face("https://100.64.0.1/a.woff2"),
            face("https://169.254.169.254/a.woff2"),
            face("https://[::1]/a.woff2"),
            face("https://[::ffff:127.0.0.1]/a.woff2"),
            face("https://[fc00::1]/a.woff2"),
            face("https://[fe80::1]/a.woff2"),
            face("https://user:pass@cdn.example/a.woff2"),
        ];
        sanitize_web_fonts(&mut fonts);
        assert_eq!(fonts, [face("https://cdn.example/ok.woff2")]);
    }
}
