//! `@media`, `@supports` and `@container` conditions, evaluated for the
//! desktop window the theme is compiled for.

use crate::ui::plugin_slots::css;

use super::looks::accepts;
use super::parse::REF_VIEWPORT;
use super::selector;

/// The width of TIDAL's content beside the sidebar in the reference window.
const CONTENT_WIDTH: f32 = 1160.0;

/// Evaluates `not`, `and`, `or` and parentheses; `leaf` answers for a single
/// feature, with `None` for one no browser knows, which `not` does not turn
/// into a yes.
fn holds(expr: &str, leaf: &dyn Fn(&str) -> Option<bool>) -> Option<bool> {
    if css::too_deep(expr) {
        return None;
    }
    evaluate(expr, leaf)
}

/// What a condition that starts with `not` turns round.
fn negated(e: &str) -> Option<&str> {
    css::strip_prefix_ignore_ascii_case(e, "not")
        .filter(|rest| rest.starts_with([' ', '\t', '\n', '\r', '(']))
        .map(str::trim)
}

fn evaluate(expr: &str, leaf: &dyn Fn(&str) -> Option<bool>) -> Option<bool> {
    let e = expr.trim();
    if let Some(rest) = negated(e) {
        // `not not (a)` is no condition.
        if negated(rest).is_some() {
            return None;
        }
        return evaluate(rest, leaf).map(|h| !h);
    }
    // One yes settles an `or`, one no an `and`; else one unknown does.
    for (word, settles) in [("or", true), ("and", false)] {
        let parts = split_word(e, word);
        if parts.len() > 1 {
            let found: Vec<_> = parts.iter().map(|p| evaluate(p, leaf)).collect();
            return if found.contains(&Some(settles)) {
                Some(settles)
            } else if found.contains(&None) {
                None
            } else {
                Some(!settles)
            };
        }
    }
    if e.starts_with('(') && css::matching_paren(e, 0) == Some(e.len() - 1) {
        let inner = e[1..e.len() - 1].trim();
        let grouped = inner.starts_with('(')
            || css::starts_with_ignore_ascii_case(inner, "not ")
            || css::starts_with_ignore_ascii_case(inner, "not(")
            || split_word(inner, "or").len() > 1
            || split_word(inner, "and").len() > 1;
        return if grouped {
            evaluate(inner, leaf)
        } else {
            leaf(inner)
        };
    }
    leaf(e)
}

/// Splits at a keyword that stands alone outside parentheses.
fn split_word<'a>(s: &'a str, word: &str) -> Vec<&'a str> {
    let (mut out, mut start, mut depth) = (Vec::new(), 0, 0usize);
    let bytes = s.as_bytes();
    let edge =
        |b: Option<&u8>| b.is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'(' | b')'));
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if depth == 0
                && bytes.len() >= i + word.len()
                && bytes[i..i + word.len()].eq_ignore_ascii_case(word.as_bytes())
                && i > 0
                && edge(bytes.get(i - 1))
                && edge(bytes.get(i + word.len())) =>
            {
                out.push(s[start..i].trim());
                i += word.len();
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(s[start..].trim());
    out
}

/// Strictly extracts `name(...)` requiring a matching `)` and no trailing text.
fn whole_func_ci<'a>(v: &'a str, name: &str) -> Option<&'a str> {
    let rest = css::strip_prefix_ignore_ascii_case(v.trim(), name)?;
    if !rest.starts_with('(') {
        return None;
    }
    let end = css::matching_paren(rest, 0)?;
    rest[end + 1..].trim().is_empty().then_some(&rest[1..end])
}

/// Returns whether a `@media` prelude branches on `prefers-color-scheme`.
pub(super) fn media_uses_color_scheme(cond: &str) -> bool {
    cond.to_ascii_lowercase().contains("prefers-color-scheme")
}

/// Evaluates a CSS `@media` condition list against the desktop reference
/// viewport (`1400x900`, `hover: hover`, `pointer: fine`) and
/// `prefers-color-scheme`.
pub(super) fn media_holds(cond: &str, light: bool) -> bool {
    let lower = cond.trim().to_ascii_lowercase();
    lower.is_empty()
        || css::split_top_iter(&lower, ',').any(|branch| {
            let branch = branch.trim();
            let branch = branch.strip_prefix("only ").unwrap_or(branch);
            holds(branch, &|e| feature_holds(e, light, REF_VIEWPORT)) == Some(true)
        })
}

/// Whether the app can be said to support what an `@supports` rule asks for:
/// everything Chromium does, which leaves out what only other engines know
/// (Safari is told apart by such a name or value).
pub(super) fn supports_holds(cond: &str) -> bool {
    let supported = |e: &str| {
        let e = e.trim().to_ascii_lowercase();
        if e.is_empty() {
            return false;
        }
        if e.starts_with("selector(") {
            return whole_func_ci(&e, "selector").is_some_and(|s| selector::parse(s).is_some());
        }
        if e.starts_with("font-tech(") || e.starts_with("font-format(") {
            return whole_func_ci(&e, "font-tech").is_some()
                || whole_func_ci(&e, "font-format").is_some();
        }
        let foreign = e
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|w| {
                ["-moz-", "-ms-", "-o-", "-apple-"]
                    .iter()
                    .any(|p| w.starts_with(p))
                    || matches!(w, "-webkit-touch-callout" | "-webkit-backdrop-filter")
            });
        !foreign
            && e.split_once(':').is_some_and(|(name, value)| {
                let name = name.trim();
                let value = value.trim();
                !name.is_empty()
                    && !value.is_empty()
                    && is_valid_supports_prop(name)
                    && accepts(name, value)
            })
    };
    holds(cond, &|e| Some(supported(e))) == Some(true)
}

fn is_valid_supports_prop(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("--") {
        !rest.is_empty()
            && rest.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || c == '-'
                    || c == '_'
                    || (!c.is_ascii() && !c.is_control() && !c.is_whitespace())
            })
    } else {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }
}

/// A `@container` condition: sizes are asked of TIDAL's content column,
/// `style(--name: value)` of the page's own custom properties.
pub(super) fn container_holds(cond: &str, var: &dyn Fn(&str) -> Option<String>) -> bool {
    let c = cond.trim();
    // An optional container name comes before the condition.
    let head = c.split([' ', '\t', '\r', '\n', '(']).next().unwrap_or("");
    let c = match head.to_ascii_lowercase().as_str() {
        "" | "not" | "style" | "scroll-state" => c,
        _ => c[head.len()..].trim_start(),
    };
    if c.is_empty() {
        return true;
    }
    let answer = holds(c, &|e| {
        let e = e.trim();
        if css::starts_with_ignore_ascii_case(e, "style(") {
            let query = whole_func_ci(e, "style")?;
            return Some(match query.split_once(':') {
                Some((name, want)) => {
                    var(name.trim()).is_some_and(|v| v.trim().eq_ignore_ascii_case(want.trim()))
                }
                None => var(query.trim()).is_some(),
            });
        }
        feature_holds(
            &e.to_ascii_lowercase(),
            false,
            [CONTENT_WIDTH, REF_VIEWPORT[1]],
        )
    });
    answer == Some(true)
}

/// One media or size feature in an ordinary window on a plain screen.
fn feature_holds(expr: &str, light: bool, size: [f32; 2]) -> Option<bool> {
    let e = expr.trim();
    let px = |val: &str| css::length(val.trim(), 16.0, 0.0, size).filter(|n| n.is_finite());
    let [w, h] = size;
    let near = |a: f32, b: f32| (a - b).abs() < 0.01 * b.max(0.01);
    if let Some((feat, val)) = e.split_once(':') {
        let (feat, val) = (feat.trim(), val.trim());
        return Some(match feat {
            "prefers-color-scheme" => match val {
                "light" => light,
                "dark" => !light,
                _ => return None,
            },
            "prefers-reduced-motion" | "prefers-reduced-transparency" | "prefers-reduced-data" => {
                val != "reduce"
            }
            "prefers-contrast" => val == "no-preference",
            "forced-colors" | "inverted-colors" => val == "none",
            "hover" | "any-hover" => val != "none",
            "pointer" | "any-pointer" => val == "fine",
            "orientation" => (val == "landscape") == (w >= h),
            "width" | "inline-size" | "device-width" => return px(val).map(|v| near(w, v)),
            "height" | "block-size" | "device-height" => return px(val).map(|v| near(h, v)),
            "aspect-ratio" | "device-aspect-ratio" => return ratio(val).map(|r| near(w / h, r)),
            "min-width" | "min-inline-size" | "min-device-width" => return px(val).map(|v| w >= v),
            "max-width" | "max-inline-size" | "max-device-width" => return px(val).map(|v| w <= v),
            "min-height" | "min-block-size" | "min-device-height" => {
                return px(val).map(|v| h >= v);
            }
            "max-height" | "max-block-size" | "max-device-height" => {
                return px(val).map(|v| h <= v);
            }
            "min-aspect-ratio" | "min-device-aspect-ratio" => {
                return ratio(val).map(|r| w / h >= r);
            }
            "max-aspect-ratio" | "max-device-aspect-ratio" => {
                return ratio(val).map(|r| w / h <= r);
            }
            "resolution" | "-webkit-device-pixel-ratio" => {
                return density(val).map(|v| near(1.0, v));
            }
            "min-resolution" | "-webkit-min-device-pixel-ratio" => {
                return density(val).map(|v| v <= 1.0);
            }
            "max-resolution" | "-webkit-max-device-pixel-ratio" => {
                return density(val).map(|v| v >= 1.0);
            }
            "min-color" => val.parse::<u8>().is_ok_and(|bits| bits <= 8),
            "color-gamut" => val == "srgb",
            "dynamic-range" | "video-dynamic-range" => val == "standard",
            "display-mode" => val == "browser",
            "scripting" => val == "enabled",
            "update" => val == "fast",
            "overflow-block" | "overflow-inline" => val == "scroll",
            _ => return None,
        });
    }
    if let Some(ok) = range_holds(
        e,
        |name| match name {
            "width" | "inline-size" => Some(w),
            "height" | "block-size" => Some(h),
            _ => None,
        },
        px,
    ) {
        return Some(ok);
    }
    Some(match e {
        ""
        | "all"
        | "screen"
        | "color"
        | "width"
        | "height"
        | "aspect-ratio"
        | "resolution"
        | "orientation"
        | "hover"
        | "any-hover"
        | "pointer"
        | "any-pointer"
        | "color-gamut"
        | "dynamic-range"
        | "display-mode"
        | "scripting"
        | "update"
        | "prefers-color-scheme" => true,
        "print"
        | "speech"
        | "tty"
        | "tv"
        | "handheld"
        | "projection"
        | "grid"
        | "monochrome"
        | "forced-colors"
        | "inverted-colors"
        | "prefers-contrast"
        | "prefers-reduced-motion"
        | "prefers-reduced-transparency"
        | "prefers-reduced-data" => false,
        _ => return None,
    })
}

/// `2dppx`, `192dpi` or a bare pixel ratio.
fn density(val: &str) -> Option<f32> {
    let (n, per) = match (val.strip_suffix("dppx"), val.strip_suffix("dpi")) {
        (Some(n), _) => (n, 1.0),
        (_, Some(n)) => (n, 96.0),
        _ => (val.strip_suffix('x').unwrap_or(val), 1.0),
    };
    n.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|n| n / per)
}

/// `width >= 700px`, `700px < width <= 1200px`.
fn range_holds(
    e: &str,
    dim: impl Fn(&str) -> Option<f32>,
    px: impl Fn(&str) -> Option<f32>,
) -> Option<bool> {
    let value = |t: &str| dim(t.trim()).or_else(|| px(t));
    let (mut left, mut op) = (None::<f32>, "");
    let mut rest = e;
    let mut seen = false;
    loop {
        let at = rest.find(['<', '>', '=']).unwrap_or(rest.len());
        let v = value(&rest[..at])?;
        if let Some(l) = left {
            seen = true;
            let ok = match op {
                "<" => l < v,
                "<=" => l <= v,
                ">" => l > v,
                ">=" => l >= v,
                _ => (l - v).abs() < 0.5,
            };
            if !ok {
                return Some(false);
            }
        }
        if at == rest.len() {
            return seen.then_some(true);
        }
        let n = if rest[at + 1..].starts_with('=') {
            2
        } else {
            1
        };
        op = &rest[at..at + n];
        rest = &rest[at + n..];
        left = Some(v);
    }
}

fn ratio(val: &str) -> Option<f32> {
    let (num, den) = val.split_once('/').unwrap_or((val, "1"));
    let num = num.trim().parse::<f32>().ok()?;
    let den = den.trim().parse::<f32>().ok()?;
    (num.is_finite() && num > 0.0 && den.is_finite() && den > 0.0).then_some(num / den)
}
