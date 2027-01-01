//! TIDAL's own custom properties and their values (`tidal_tokens.json`, read
//! off TIDAL 2.49.0's style sheets; see docs/_reference/luna-compat.md,
//! "TIDAL's own rules and values"), which plugins and themes name in their CSS
//! with `var()` and read back from its page. One table for all who answer them:
//! the page's scripts (`js/tokens.js`), what the window draws
//! ([`crate::ui::plugin_dom::wave_tokens`]) and the theme importer.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(untagged)]
enum Color {
    Same(String),
    /// One in dark and one in light mode.
    ByMode([String; 2]),
}

impl Color {
    fn value(&self, dark: bool) -> &str {
        match self {
            Self::Same(v) => v,
            Self::ByMode(v) => &v[usize::from(!dark)],
        }
    }
}

#[derive(Deserialize)]
struct Table {
    colors: BTreeMap<String, Color>,
    /// Sizes, radii, fonts, times and layers.
    other: BTreeMap<String, String>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        serde_json::from_str(include_str!("tidal_tokens.json"))
            .expect("tidal_tokens.json is the generator's JSON")
    })
}

/// The `<name>` of a market colour that has a value for each mode,
/// `--market-core-<name>-color`.
fn market_name(token: &str) -> Option<&str> {
    token
        .strip_prefix("--market-core-")?
        .strip_suffix("-color")
        .filter(|name| !name.starts_with("constant-"))
}

/// Every token of a dark or a light page with its value.
pub fn page(dark: bool) -> &'static BTreeMap<String, String> {
    static PAGES: [OnceLock<BTreeMap<String, String>>; 2] = [const { OnceLock::new() }; 2];
    PAGES[usize::from(dark)].get_or_init(|| {
        let mut out = table().other.clone();
        for (token, color) in &table().colors {
            out.insert(token.clone(), color.value(dark).into());
            if let Some(name) = market_name(token) {
                for (mode, dark) in [("dark", true), ("light", false)] {
                    out.insert(
                        format!("--market-core-{name}-{mode}-mode-color"),
                        color.value(dark).into(),
                    );
                }
            }
        }
        out
    })
}

/// How TIDAL writes a token whose value is another one's, on its dark page:
/// `--market-core-fill-10-color` is `var(--market-core-fill-10-dark-mode-color)`.
/// A theme that sets the other one changes both.
pub fn link(token: &str) -> Option<&'static str> {
    static LINKS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    LINKS
        .get_or_init(|| {
            let market = table().colors.keys().filter_map(|token| {
                let name = market_name(token)?;
                let link = format!("var(--market-core-{name}-dark-mode-color)");
                Some((token.clone(), link))
            });
            let written = page(true)
                .iter()
                .filter(|(_, value)| value.starts_with("var("))
                .map(|(token, value)| (token.clone(), value.clone()));
            written.chain(market).collect()
        })
        .get(token)
        .map(String::as_str)
}
