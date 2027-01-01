//! What a theme makes of the cover TIDAL lays behind the header of an album
//! or a playlist.

use crate::ui::plugin_slots::css;

use super::super::schema::HeaderArtSpec;
use super::looks::Looks;
use super::page::View;
use super::parse::REF_VIEWPORT;
use super::selector::{Part, State};

/// What `--img`, which TIDAL sets to the cover's address, stands for in the
/// table of its rules.
const COVER: &str = "tidal:cover";

pub(super) fn header_art(looks: &Looks) -> HeaderArtSpec {
    let mut art = HeaderArtSpec::default();
    let Some(el) = looks.element(View::Browse, "page-data") else {
        return art;
    };
    let at = (View::Browse, el);
    let themed = |prop: &str| {
        looks
            .get(at, Part::Before, State::Rest, prop)
            .filter(|v| v.themed)
            .map(|v| v.text)
    };
    if let Some(image) = themed("background-image") {
        art.hidden = !image.contains(COVER);
        art.plain = !art.hidden && css::split_top_iter(&image, ',').count() == 1;
    }
    if !looks.drawn(at, Part::Before) || looks.opacity(at, Part::Before) == (0.0, true) {
        art.hidden = true;
    }
    if art.hidden {
        art.plain = false;
        return art;
    }
    if let Some(filter) = themed("filter") {
        let of = |name: &str| css::words_iter(&filter).find_map(|w| css::func(w, name));
        let blur = of("blur").and_then(|v| css::length(v, 14.0, 0.0, REF_VIEWPORT));
        art.blur_px = Some(blur.unwrap_or(0.0));
        art.brightness = of("brightness").and_then(|v| {
            let v = v.trim();
            match v.strip_suffix('%') {
                Some(p) => p.trim().parse::<f32>().ok().map(|p| p / 100.0),
                None => v.parse().ok(),
            }
        });
    }
    art.full_height = themed("height").is_some_and(|h| {
        let part = |unit: &str| h.trim().strip_suffix(unit)?.trim().parse::<f32>().ok();
        part("%").or_else(|| part("vh")).is_some_and(|n| n >= 90.0)
    });
    art
}

#[cfg(test)]
mod tests {
    use super::*;

    fn art(css: &str) -> HeaderArtSpec {
        let css = format!(":root {{ --wave-color-solid-base-fill: #101020; }}\n{css}");
        let (theme, _) =
            super::super::import_css("luna:head".into(), "Head".into(), None, None, &css);
        theme.dark.expect("a dark side").header_art
    }

    #[test]
    fn a_theme_says_what_becomes_of_the_headers_cover() {
        let tidals = HeaderArtSpec::default();
        let hidden = HeaderArtSpec {
            hidden: true,
            ..tidals
        };
        for (css, wanted) in [
            (
                "[class^=\"_dataContainer_\"]::after { background-image: none; }",
                tidals,
            ),
            (
                "div._dataContainer_66f4f40::before { background-image: none; }",
                hidden,
            ),
            (
                "[class*=\"dataContainer\"]::before { background: #123; }",
                hidden,
            ),
            ("[class*=\"dataContainer\"] { --img: none; }", hidden),
            (
                "[class*=\"dataContainer\"]::before { display: none; }",
                hidden,
            ),
            (
                "._dataContainer_66f4f40::before {
                     background-image: linear-gradient(0deg, rgba(0, 0, 0, 0), rgba(23, 0, 64, .1));
                 }",
                hidden,
            ),
            (
                "[class^=\"_dataContainer_\"]::before {
                     background-image: var(--img); filter: blur(10px) brightness(0.4);
                 }",
                HeaderArtSpec {
                    plain: true,
                    blur_px: Some(10.0),
                    brightness: Some(0.4),
                    ..tidals
                },
            ),
            (
                "[class*=\"dataContainer\"]:before { height: 100% !important; }",
                HeaderArtSpec {
                    full_height: true,
                    ..tidals
                },
            ),
        ] {
            assert_eq!(art(css), wanted, "{css}");
        }
    }
}
